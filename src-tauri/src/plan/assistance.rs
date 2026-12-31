//! A worker may stop at a checkpoint and ask for read-only investigation.
//! A separate reviewer examines sources. Only the durable coordinator can
//! change an assignment and only within the user's original scope.
use crate::{
    integration, plan,
    policy::{Operation, Policy},
    projects, secrets,
    store::*,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    question: String,
    #[serde(default)]
    paths: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Advice {
    recommend: bool,
    reason: String,
    evidence: Vec<Evidence>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    path: String,
    line: usize,
}

pub fn requested(reply: &str) -> Result<Option<Request>> {
    let Some(body) = reply.trim().strip_prefix("REQUEST_HELP ") else {
        return Ok(None);
    };
    ensure!(
        body.len() <= 5000 && !body.contains('\n'),
        "Use one short structured assistance request."
    );
    Ok(Some(serde_json::from_str(body)?))
}
pub(crate) fn explicit_limit(r: &Value) -> bool {
    let opts = &r["options"];
    ["assignments", "paths"]
        .iter()
        .any(|k| opts[*k].as_array().is_some_and(|items| !items.is_empty()))
        || yes(r, "numbered")
        || r["reverse"].is_array()
        || r["writerChange"].is_string()
        || yes(r, "background")
}
fn scope(tx: &Tx, source: &Value, run: &Value, extra: &[String]) -> Result<()> {
    ensure!(
        source["project"] == run["project"]
            && source["run"] == run["id"]
            && source["branch"] == run["branch"]
            && source["chat"] == run["chat"],
        "The requesting worker is outside this assignment."
    );
    let project = tx.get("projects", s(run, "project"))?;
    ensure!(
        project["permission"] == run["permission"],
        "Permissions changed during consultation."
    );
    let perm = Policy::load(tx, &project, Some(source))?;
    perm.require(Operation::Read, false)?;
    if extra.is_empty() {
        return Ok(());
    }
    perm.require(Operation::IsolatedEdit, false)?;
    ensure!(
        plan::role(source) == "implementer" && yes(run, "editing") && !explicit_limit(run),
        "Keep this assignment inside its explicit file list."
    );
    let own = plan::paths(source);
    ensure!(
        extra.len() <= 3 && own.len() + extra.len() <= 64,
        "Request at most three specific, necessary files."
    );
    let mut taken = plan::for_run(tx, run)?
        .iter()
        .filter(|v| v["role"] == "implementer")
        .flat_map(plan::paths)
        .collect::<Vec<_>>();
    let instructions = format!("{} {}", s(run, "objective"), run["corrections"]).to_lowercase();
    let bounded = [
        "only ",
        "strictly ",
        "do not edit",
        "do not change",
        "don't change",
        "without changing",
        "except ",
        "exclude ",
        "leave ",
        "avoid editing",
        "no other",
    ]
    .iter()
    .any(|tag| instructions.contains(tag));
    for path in extra {
        projects::validate_relative(path)?;
        let lower = path.to_ascii_lowercase();
        ensure!(
            !path.contains('\\')
                && !path.split('/').any(|p| p.starts_with('.'))
                && path.len() <= 240,
            "Only ordinary relative file paths may be added."
        );
        let file = Path::new(path);
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let ext = file
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        ensure!(
            !matches!(
                name.as_str(),
                "agents.md"
                    | "claude.md"
                    | "policy.json"
                    | "package.json"
                    | "settings.json"
                    | "build.rs"
                    | "project.godot"
                    | "launch.json"
                    | "tsconfig.json"
                    | "package-lock.json"
                    | "deno.json"
                    | "cargo.lock"
                    | "manifest.json"
                    | "setup.py"
                    | "service-worker.js"
            ) && matches!(
                ext.as_str(),
                "md" | "txt"
                    | "rs"
                    | "gd"
                    | "gdshader"
                    | "tscn"
                    | "tres"
                    | "css"
                    | "ts"
                    | "tsx"
                    | "js"
                    | "cpp"
                    | "h"
                    | "hpp"
                    | "py"
                    | "json"
                    | "svg"
            ),
            "That file needs separate assignment."
        );
        ensure!(
            !taken.iter().any(|p| integration::overlap(path, p)),
            "Another worker owns {path}. Send a targeted handoff instead."
        );
        let named = mentions(&instructions, &lower);
        let sibling = own.iter().any(|p| {
            let folder = Path::new(p).parent();
            folder.is_some_and(|p| !p.as_os_str().is_empty()) && folder == file.parent()
        });
        ensure!(
            !bounded && (named || sibling),
            "The requested file falls outside the current objective. Keep the checkpoint and ask the user."
        );
        ensure!(
            run["base"]["dirty"].as_array().is_none_or(|paths| paths
                .iter()
                .all(|v| !integration::overlap(v.as_str().unwrap_or_default(), path))),
            "New ownership would overlap user changes."
        );
        let original = projects::within(Path::new(s(&project, "root")), path, false)?;
        ensure!(
            !original.exists() || original.is_file(),
            "A scope request cannot claim a whole folder."
        );
        taken.push(path.clone());
    }
    Ok(())
}
pub fn ask(tx: &Tx, source: &Value, req: &Request) -> Result<Value> {
    let source = tx.get("tasks", s(source, "id"))?;
    ensure!(
        matches!(plan::role(&source), "implementer" | "researcher")
            && source["status"] == "working",
        "Only an assigned worker can request help."
    );
    let mut run = tx.get("runs", s(&source, "run"))?;
    let question = secrets::redact(req.question.trim());
    ensure!(
        (12..=1600).contains(&question.chars().count()) && !question.chars().any(char::is_control),
        "Explain the blocker in one short question."
    );
    scope(tx, &source, &run, &req.paths)?;
    let request = json!({"question":question,"paths":req.paths});
    let fingerprint = hash(serde_json::to_vec(&request)?);
    let tasks = plan::for_run(tx, &run)?;
    let past = tasks
        .iter()
        .filter(|t| t["role"] == "advisor" && t["requester"] == source["id"])
        .collect::<Vec<_>>();
    ensure!(
        past.len() < 2 && past.iter().all(|t| t["questionHash"] != fingerprint),
        "The same blocker remains after investigation. Review the retained worker tree."
    );
    let key = s(&source, "id");
    let roots = HashSet::from([key.to_owned()]);
    run["technical"] = json!("pending");
    run["revision"] = json!(n(&run, "revision") + 1);
    plan::invalidate(
        tx,
        &run,
        &roots,
        "Waiting for an independent read-only investigation.",
    )?;
    let mut parent = tx.get("tasks", key)?;
    let parent_deps = parent["dependencies"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut advisor = plan::task(&run, "advisor", 0, parent_deps);
    advisor["requester"] = source["id"].clone();
    advisor["requestRevision"] = parent["revision"].clone();
    advisor["questionHash"] = json!(fingerprint);
    advisor["request"] = request;
    if let Some(attempt) = tx.find("attempts", s(&source, "attempt"))? {
        advisor["request"]["connectorSource"] = attempt["connectorSource"].clone();
    }
    advisor["priority"] = source["priority"].clone();
    advisor["team"] = source["team"].clone();
    advisor["denied"] = source["denied"].clone();
    advisor["objective"] = json!(question);
    advisor["specialty"] = json!("Read-only investigation");
    crate::execution::assign(tx, &mut advisor, &run)?;
    parent["dependencies"]
        .as_array_mut()
        .context("Missing dependencies.")?
        .push(advisor["id"].clone());
    tx.put("tasks", &advisor)?;
    tx.put("tasks", &parent)?;
    tx.put("runs", &run)?;
    plan::checkpoint(tx, &run)?;
    tx.audit(
        &source,
        "Assistance requested",
        &format!("{} · {}", question, advisor["request"]["paths"]),
    )?;
    Ok(advisor)
}

pub struct Sources {
    references: String,
    links: Vec<(String, String)>,
}
impl Sources {
    fn supports(&self, extra: &[String], assigned: &[String], run: &Value) -> bool {
        let instructions = format!("{} {}", s(run, "objective"), run["corrections"]).to_lowercase();
        extra.iter().all(|p| {
            let path = p.to_lowercase();
            let basename = path.rsplit('/').next().unwrap_or_default();
            let named = mentions(&instructions, &path);
            self.links.iter().any(|(source, line)| {
                let owned = assigned
                    .iter()
                    .any(|file| integration::overlap(file, source));
                let same_folder =
                    source.rsplit_once('/').map(|v| v.0) == path.rsplit_once('/').map(|v| v.0);
                source == &path
                    || mentions(line, &path)
                    || (owned && (named || (same_folder && mentions(line, basename))))
            })
        })
    }
}
fn mentions(line: &str, target: &str) -> bool {
    line.split(|ch: char| !(ch.is_alphanumeric() || "_./-".contains(ch)))
        .any(|p| p.trim_start_matches("./").trim_end_matches('.') == target)
}
pub fn evidence(root: &Path, advice: &Advice) -> Result<Sources> {
    ensure!(
        (1..=5).contains(&advice.evidence.len()) && (12..=3200).contains(&advice.reason.len()),
        "A read-only investigation needs concrete source references and a short explanation."
    );
    let mut refs = vec![];
    let mut links = vec![];
    for source in &advice.evidence {
        let file = projects::within(root, &source.path, true)?;
        ensure!(
            file.is_file() && file.metadata()?.len() <= 4 * 1024 * 1024 && source.line > 0,
            "Reference a short, readable project file and line."
        );
        let bytes = std::fs::read(file)?;
        let text = std::str::from_utf8(&bytes)?;
        let line = text
            .lines()
            .nth(source.line - 1)
            .context("Source evidence line is missing.")?;
        ensure!(
            !line.trim().is_empty(),
            "An empty line cannot support this recommendation."
        );
        links.push((source.path.to_lowercase(), line.to_lowercase()));
        refs.push(format!(
            "{}:{} ({})",
            source.path,
            source.line,
            &hash(bytes)[..12]
        ));
    }
    Ok(Sources {
        references: refs.join(", "),
        links,
    })
}

pub fn answer(tx: &Tx, advisor: &Value, advice: &Advice, sources: &Sources) -> Result<()> {
    let original = tx.get("tasks", s(advisor, "id"))?;
    ensure!(
        original["role"] == "advisor"
            && original["requester"] == advisor["requester"]
            && original["request"] == advisor["request"],
        "Assistance request changed."
    );
    let mut parent = tx.get("tasks", s(&original, "requester"))?;
    let run = tx.get("runs", s(&original, "run"))?;
    if parent["revision"] != original["requestRevision"]
        || !matches!(s(&parent, "status"), "queued" | "redirecting" | "paused")
    {
        return tx.audit(
            advisor,
            "Superseded assistance",
            "New instructions took precedence.",
        );
    }
    let extra = plan::paths(&original["request"]);
    let add = advice.recommend && !extra.is_empty();
    let permitted = scope(tx, &parent, &run, if add { &extra } else { &[] }).and_then(|_| {
        ensure!(
            !add || sources.supports(&extra, &plan::paths(&parent), &run),
            "The evidence does not link every proposed file to the assignment."
        );
        Ok(())
    });
    let lead = if let Err(error) = permitted {
        format!("Keep the original assignment. {error}")
    } else if add {
        let mut ownership = plan::paths(&parent);
        ownership.extend(extra.iter().cloned());
        parent["paths"] = json!(ownership);
        if parent["worktree"].is_object() {
            parent["worktree"]["paths"] = json!(ownership);
        }
        parent["criteria"]
            .as_array_mut()
            .context("Missing acceptance criteria.")?
            .push(json!(format!(
                "Verify the necessary supporting files {} against the original request.",
                extra.join(", ")
            )));
        crate::execution::assign(tx, &mut parent, &run)?;
        format!(
            "Coordinator assigned {} within the current objective.",
            extra.join(", ")
        )
    } else {
        "Keep the original ownership.".into()
    };
    let message = secrets::redact(&format!(
        "{} Read-only findings from {}. {}",
        lead, sources.references, advice.reason
    ));
    let key = hash(format!(
        "assistance/{}/{}",
        s(&original, "id"),
        n(&original, "revision")
    ));
    if tx.find("inbox", &key)?.is_some() {
        return Ok(());
    }
    parent["reason"] = json!("Investigation finished. Resuming from the retained checkpoint.");
    tx.put("tasks", &parent)?;
    let origin = tx
        .find("attempts", s(advisor, "attempt"))?
        .unwrap_or_default();
    tx.put("inbox",&json!({"id":key,"connectorSource":origin["connectorSource"],"project":run["project"],"run":run["id"],"chat":run["chat"],"task":parent["id"],
        "revision":parent["revision"],"from":advisor["worker"],"status":"pending","at":now(),"text":message}))?;
    plan::checkpoint(tx, &run)?;
    tx.audit(&parent, "Assistance reviewed", &message)
}
#[cfg(test)]
mod tests;
