//! Write project guidance only from successful built-in checks. User text,
//! worker messages, test logs and Connector records are never copied into it.
//! It is part of the candidate and goes through the same checks and critic.
use super::*;
use crate::{
    integration::{self, Candidate},
    policy::{Operation, Policy},
    projects, verification,
};
use std::{collections::BTreeSet, fs, path::Path};
const RULES: &str = "AGENTS.md";
const GUIDE: &str = "docs/verified-checks.md";
const INTRO: &str = "# Verified project checks\n\nThese checks ran successfully in isolated Windows worktrees for this project. Use the file’s Git history to find the changes they accompanied.\n";
const POINTER: &str = "## Project verification\n\n[Verified project checks](docs/verified-checks.md) lists the procedures that passed for this repository.";
const FACTS: [(&str, &str); 6] = [
    (
        "cargo",
        "From the project root, run `cargo test --offline --locked` with the locked dependencies available locally.",
    ),
    (
        "node",
        "Run the project’s JavaScript checks with `node --test` in an isolated copy. Harness uses a single test process and checks individual test results.",
    ),
    (
        "python",
        "Use Python unittest discovery in `tests` from an isolated project copy. Require a successful test body.",
    ),
    (
        "godot",
        "The Godot project passed an isolated import and a rendered scene check.",
    ),
    (
        "writing",
        "The configured writing scenarios passed, including both seats of the paired scenario.",
    ),
    (
        "multiplayer",
        "The multiplayer check passed with separate Godot host and guest processes.",
    ),
];

fn facts(records: &[Value], job: &Job, c: &Candidate) -> Result<Vec<usize>> {
    let fingerprint = verification::fingerprint(c)?;
    let mut found = BTreeSet::new();
    for e in records.iter().filter(|e| {
        e["run"] == job.run["id"]
            && e["task"] == job.task["id"]
            && e["tree"] == c.tree
            && e["revision"] == job.run["revision"]
            && e["status"] == "passed"
            && yes(e, "accessible")
            && e["fingerprint"] == fingerprint
    }) {
        match s(e, "kind") {
            kind if verification::runtime::tool(kind).is_some() && e["capture"].is_null() => {
                static VERIFIED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(
                    || {
                        regex::Regex::new(
                    r"^Isolated (cargo|node|python) runtime\. [1-9][0-9]* passed, [0-9]+ skipped or inconclusive\. Output digest [a-f0-9]{64}\.$"
                ).unwrap()
                    },
                );
                if let Some(found_check) = VERIFIED.captures(s(e, "observed"))
                    && verification::runtime::tool(kind) == Some(&found_check[1])
                    && let Some(index) = FACTS.iter().position(|(tool, _)| *tool == &found_check[1])
                {
                    found.insert(index);
                }
            }
            "parser" if e["capture"].is_string() => {
                found.insert(3);
            }
            "writing-tests" if e["capture"].is_string() => {
                found.insert(4);
            }
            "multiplayer" if e["capture"].is_string() => {
                found.insert(5);
            }
            _ => {}
        }
    }
    Ok(found.into_iter().collect())
}

fn restricted(text: &str) -> bool {
    let v = text.to_lowercase().replace('’', "'");
    [
        "only ",
        "strictly ",
        "do not edit",
        "do not change",
        "don't change",
        "don't edit",
        "without changing",
        "no other",
        "no docs",
        "no documentation",
        "don't document",
        "avoid editing",
        "leave untouched",
        "never modify",
        "never change",
        "no additional files",
        "exclude ",
        "exactly these",
        "read-only",
    ]
    .iter()
    .any(|s| v.contains(s))
}

fn source(root: &Path, path: &str) -> Result<String> {
    let location = projects::within(root, path, false)?;
    if !location.exists() {
        return Ok(String::new());
    }
    ensure!(
        location.is_file() && location.metadata()?.len() <= 256 * 1024,
        "Guidance is not a short text file."
    );
    let text = fs::read_to_string(location)?;
    ensure!(!text.contains('\0'), "Expected a UTF-8 source.");
    Ok(text)
}
fn append(original: &str, extra: &str) -> String {
    let nl = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let gap = if original.is_empty() || original.ends_with(&format!("{nl}{nl}")) {
        ""
    } else if original.ends_with('\n') {
        nl
    } else if nl == "\r\n" {
        "\r\n\r\n"
    } else {
        "\n\n"
    };
    format!("{original}{gap}{}{nl}", extra.trim_end().replace('\n', nl))
}
fn documentation(c: &Candidate, codes: &[usize]) -> Result<Vec<(&'static str, String)>> {
    let targets = [RULES, GUIDE];
    if codes.is_empty()
        || targets.iter().any(|file| {
            c.touched
                .iter()
                .chain(c.base.dirty.iter())
                .any(|p| integration::overlap(file, p))
        })
    {
        return Ok(vec![]);
    }
    let rules = source(&c.path, RULES)?;
    let guide = source(&c.path, GUIDE)?;
    if rules.lines().any(|line| {
        let s = line.to_lowercase();
        (s.contains("agents.md") || s.contains("this file") || s.contains("documentation"))
            && restricted(&s)
    }) || (!guide.is_empty() && !guide.replace("\r\n", "\n").starts_with(INTRO))
    {
        return Ok(vec![]);
    }
    let mut edits = vec![];
    let lines = codes
        .iter()
        .map(|i| FACTS[*i].1)
        .filter(|fact| !guide.contains(fact))
        .map(|fact| format!("- {fact}"))
        .collect::<Vec<_>>();
    if !lines.is_empty() {
        edits.push((
            GUIDE,
            append(
                if guide.is_empty() { INTRO } else { &guide },
                &lines.join("\n"),
            ),
        ));
    }
    if !rules.contains(GUIDE) {
        edits.push((RULES, append(&rules, POINTER)));
    }
    Ok(edits)
}

fn eligible(tx: &Tx, j: &Job, c: &Candidate) -> Result<bool> {
    let t = j.check(tx)?;
    let run = &j.run;
    if !yes(&j.project, "trusted")
        || plan::assistance::explicit_limit(run)
        || !yes(run, "editing")
        || restricted(&format!("{} {}", s(run, "objective"), run["corrections"]))
        || !run["writerChange"].is_null()
        || c.patches
            .iter()
            .any(|p| p.base.instructions != c.base.instructions)
    {
        return Ok(false);
    }
    let policy = Policy::load(tx, &j.project, Some(&t))?;
    if policy.require(Operation::IsolatedEdit, false).is_err() {
        return Ok(false);
    }
    let all = tx.scoped("tasks", s(run, "project"), None)?;
    for task in &all {
        if !matches!(
            s(task, "status"),
            "queued" | "working" | "redirecting" | "paused"
        ) && task["run"] != run["id"]
        {
            continue;
        }
        if plan::paths(task).iter().any(|path| {
            [RULES, GUIDE]
                .iter()
                .any(|name| integration::overlap(path, name))
        }) {
            return Ok(false);
        }
    }
    Ok(true)
}

impl Harness {
    pub(super) fn learned_candidate(&self, j: &Job, c: &Candidate) -> Result<Option<Candidate>> {
        let selected = self.write(|tx| {
            if !eligible(tx, j, c)? {
                return Ok(Vec::new());
            }
            facts(
                &tx.scoped("evidence", s(&j.project, "id"), Some(s(&j.run, "chat")))?,
                j,
                c,
            )
        })?;
        if selected.is_empty() {
            return Ok(None);
        }
        let edits = match documentation(c, &selected) {
            Ok(v) => v,
            Err(e) => {
                self.write(|tx| {
                    tx.audit(
                        &j.run,
                        "Project guidance preserved",
                        &secrets::redact(&e.to_string()),
                    )
                })?;
                return Ok(None);
            }
        };
        if edits.is_empty() {
            return Ok(None);
        }
        let paths = edits
            .iter()
            .map(|(name, _)| name.to_string())
            .collect::<Vec<_>>();
        let reserved = self.write(|tx| {
            if !eligible(tx, j, c)? {
                return Ok(false);
            }
            let keys = paths
                .iter()
                .map(|p| format!("file:{}:{}", s(&j.project, "id"), p.to_lowercase()))
                .collect::<Vec<_>>();
            let mut q = tx.0.prepare_cached("SELECT resource FROM leases")?;
            for held in q.query_map([], |row| row.get::<_, String>(0))? {
                let resource = held?;
                if keys.iter().any(|k| integration::overlap(k, &resource)) {
                    return Ok(false);
                }
            }
            for key in keys {
                tx.0.execute(
                    "INSERT INTO leases VALUES(?,?,?,?)",
                    params![key, s(&j.task, "id"), s(&j.attempt, "id"), now()],
                )?;
            }
            Ok(true)
        })?;
        if !reserved {
            return Ok(None);
        }
        let lab = self.storage_path(s(&j.project, "id"), "worktrees", 1024 * 1024)?;
        let repo = &c.base.repo;
        let mut work = integration::isolate(repo, &lab, &id(), &c.base, &paths)?;
        for (name, body) in edits {
            let path = projects::within(&work.path, name, false)?;
            fs::create_dir_all(path.parent().context("Missing guidance folder.")?)?;
            ensure!(
                source(&work.path, name)? == source(&c.path, name)?,
                "The proposed documentation changed before verification."
            );
            fs::write(path, body)?;
        }
        let ignored = integration::git(
            &work.path,
            &[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "-z",
                "--",
                RULES,
                GUIDE,
            ],
        )?;
        if !ignored.is_empty() {
            self.write(|tx| {
                tx.audit(
                    &j.run,
                    "Project guidance preserved",
                    "These documentation paths are ignored by the repository.",
                )
            })?;
            return Ok(None);
        }
        let patch = integration::collect(&mut work)?;
        ensure!(
            patch.touched.len() == paths.len() && paths.iter().all(|p| patch.touched.contains(p)),
            "Project ignores one of the documentation paths. Preserve its existing policy."
        );
        let mut combined = c.patches.clone();
        combined.push(patch);
        let updated = integration::prepare(repo, &lab, &id(), &combined)?;
        ensure!(
            updated.base.sha == c.base.sha,
            "The branch advanced during documentation. Rebuild checks on the updated branch."
        );
        let source_hash = crate::artifacts::digest(&projects::within(&updated.path, GUIDE, true)?)?;
        let proposal = json!({"paths":paths,"facts":selected,"target":updated.tree,"source":GUIDE,"sourceHash":source_hash,"basis":c.tree});
        self.write(|tx| {
            let mut t = j.check(tx)?;
            t["guidance"] = proposal;
            tx.put("tasks", &t)?;
            plan::checkpoint(tx, &j.run)?;
            tx.audit(
                &j.run,
                "Verified project procedures",
                &format!(
                    "Added {} to the candidate. Repeating checks and independent review.",
                    paths.join(", ")
                ),
            )
        })?;
        Ok(Some(updated))
    }
}

pub(super) fn remember(tx: &Tx, run: &Value, c: &Candidate) -> Result<()> {
    const LABEL: &str = "Verified project checks";
    const PROVENANCE: &str = "Harness verification";
    let Some(task) = plan::for_run(tx, run)?
        .into_iter()
        .find(|task| task["role"] == "verification" && task["guidance"]["target"] == c.tree)
    else {
        return Ok(());
    };
    let guide = &task["guidance"];
    let project = s(run, "project");
    let previous = tx
        .scoped("memory", project, None)?
        .into_iter()
        .rev()
        .find(|v| s(v, "key").eq_ignore_ascii_case(LABEL) && v["layer"] == "project");
    let mut names = BTreeSet::new();
    if let Some(mut prior) = previous.clone() {
        if prior["status"] != "active" || prior["provenance"] != PROVENANCE {
            return Ok(());
        }
        for name in prior["checks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            names.insert(name.to_owned());
        }
        prior["status"] = json!("superseded");
        tx.put("memory", &prior)?;
    }
    for index in guide["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
    {
        if let Some((name, _)) = FACTS.get(index as usize) {
            names.insert(name.to_string());
        }
    }
    let text = FACTS
        .iter()
        .filter(|(name, _)| names.contains(*name))
        .map(|(_, fact)| *fact)
        .collect::<Vec<_>>()
        .join("\n");
    let version = previous.as_ref().map(|p| n(p, "version") + 1).unwrap_or(1);
    tx.put("memory",&json!({"id":id(),"project":project,"chat":"","layer":"project","target":project,"key":LABEL,
        "text":text,"source":GUIDE,"sourceHash":guide["sourceHash"],"provenance":PROVENANCE,"checks":names,
        "previous":previous.as_ref().map(|p|&p["id"]),"pinned":previous.as_ref().is_some_and(|p|yes(p,"pinned")),"status":"active",
        "version":version,"confirmed":true,"at":now(),"commit":run["commit"],"tree":c.tree}))
}

#[cfg(test)]
mod tests;
