//! An explicit revision submission is separate from saving a human review.
//! Each item starts with a fresh conversation, one bounded assignment and
//! the normal independent verification graph. Parent messages stay private.
use super::*;
use crate::{integration, intent, plan, projects, providers};
use std::path::Path;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    permission: i64,
    items: Vec<Target>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Target {
    entry: String,
    version: i64,
    task: String,
    revision: i64,
    commit: String,
    text: String,
    paths: Vec<String>,
}

impl Batch {
    pub(crate) fn confirmation(&self, project: &Value) -> Result<String> {
        ensure!(
            project["permission"] == self.permission && (1..=32).contains(&self.items.len()),
            "Check permission and the selected cards again."
        );
        let mut scopes = String::new();
        for (i, item) in self.items.iter().enumerate() {
            ensure!(
                integration::is_sha(&item.commit) && (1..=64).contains(&item.paths.len()),
                "Select delivered files."
            );
            scopes.push_str(&format!(
                "\n\n{}. From {} · card v{}",
                i + 1,
                &item.commit[..10],
                item.version
            ));
            for path in &item.paths {
                projects::validate_relative(path)?;
                ensure!(
                    !path.chars().any(|c| c.is_control()
                        || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
                        && redact(path) == *path,
                    "Review the selected filenames."
                );
                scopes.push_str(&format!("\n  {path}"));
            }
        }
        ensure!(
            scopes.len() <= 2600,
            "Select fewer files so all paths can be reviewed."
        );
        Ok(format!(
            "Start {} revision branch(es) in {}?\n\nEach uses the reviewed card instructions, project context, one assigned editor and independent verification under current usage limits. Working copies are outside the project in Harness storage. Verified changes can be integrated under existing permissions. Original chats and drafts stay in place.{scopes}",
            self.items.len(),
            crate::process::display(Path::new(s(project, "root")))
        ))
    }
}

fn routes(tx: &Tx, run: &Value, task: &Value) -> Result<Option<Vec<String>>> {
    providers::job(&tx.0, &id(), run, task, vec!["tools".into()])?
        .map(|job| providers::order(&tx.0, &job))
        .transpose()
}

// The conversation branch is unrelated to the Git ref. A revision may wait
// for capacity or resume after restart, so pin the actual delivery and bytes.
#[derive(Serialize, Deserialize)]
struct Origin {
    source: String,
    revision: i64,
    branch: String,
    commit: String,
    files: std::collections::BTreeMap<String, String>,
}

impl Origin {
    fn check_commit(&self, root: &Path, head: &str) -> Result<()> {
        ensure!(
            integration::is_sha(head) && integration::is_sha(&self.commit),
            "The revision is missing its original commit."
        );
        if head == self.commit {
            return Ok(());
        }
        integration::git(root, &["merge-base", "--is-ancestor", &self.commit, head]).context(
            "The original board commit is outside this history. Review the selected files again.",
        )?;
        // Check the index-independent committed objects too. A dirty copy
        // matching the old bytes cannot authorize a newer committed version.
        let mut args = vec![
            "diff",
            "--quiet",
            "--no-ext-diff",
            "--no-textconv",
            &self.commit,
            head,
            "--",
        ];
        args.extend(self.files.keys().map(String::as_str));
        integration::git(root, &args)
            .context("A selected board file changed in Git. Review the new version before requesting a revision.")?;
        Ok(())
    }

    fn check(&self, root: &Path, base: Option<&integration::Baseline>) -> Result<()> {
        ensure!(
            self.branch.starts_with("refs/heads/")
                && integration::git(root, &["symbolic-ref", "--quiet", "HEAD"])?.trim()
                    == self.branch,
            "Return to the original Git branch to continue this board revision."
        );
        let head = integration::git(root, &["rev-parse", "--verify", "HEAD"])?;
        self.check_commit(root, head.trim())?;
        if let Some(base) = base {
            ensure!(
                base.branch == self.branch && base.repo == projects::canonical_root(root)?,
                "The board revision worktree belongs to a different project or branch."
            );
            if base.sha != head.trim() {
                self.check_commit(root, &base.sha)?;
            }
        }
        for (path, digest) in &self.files {
            let file = projects::within(root, path, true)?;
            ensure!(
                file.is_file() && crate::artifacts::digest(&file)? == *digest,
                "A selected board file changed since verification. Review the newer version."
            );
        }
        Ok(())
    }
}

pub(crate) fn recheck(
    run: &Value,
    root: &Path,
    base: Option<&integration::Baseline>,
    paths: Option<&[String]>,
) -> Result<()> {
    if run["boardRevision"].is_null() {
        return Ok(());
    }
    let origin: Origin = serde_json::from_value(run["boardRevision"].clone())
        .context("The saved board revision scope is incomplete.")?;
    let assigned = plan::paths(&run["options"]);
    ensure!(
        (1..=64).contains(&origin.files.len())
            && origin.files.len() == assigned.len()
            && assigned.iter().all(|path| origin.files.contains_key(path))
            && paths.is_none_or(|files| !files.is_empty()
                && files.iter().all(|path| origin.files.contains_key(path))),
        "Only the exact files approved for this board revision may change."
    );
    origin.check(root, base)
}

fn source(tx: &Tx, project: &Value, item: &Target, card: &Value) -> Result<(Value, Value, Origin)> {
    let pid = s(project, "id");
    let run = local(tx, pid, "runs", s(card, "run"))?;
    let chat = local(tx, pid, "chats", s(&run, "chat"))?;
    ensure!(
        card["status"] == "backlog"
            && card["decision"] == "incomplete"
            && card["version"] == item.version
            && card["sourceVersion"] == run["revision"]
            && run["permission"] == project["permission"]
            && run["branch"] == chat["branch"]
            && !yes(&chat, "archived")
            && chat["side"].is_null()
            && yes(&run, "editing")
            && !yes(&run, "background")
            && run["side"].is_null()
            && run["options"]["hub"].is_null()
            && run["hubSession"].is_null()
            && run["recovery"].is_null()
            && run["writerChange"].is_null()
            && run["reverse"].is_null()
            && run["connectorSource"].is_null()
            && run["sessionReads"].as_array().is_none_or(Vec::is_empty)
            && !yes(&run, "numbered")
            && run["technical"] == "verified"
            && ((run["status"] == "ready_to_test" && run["user"] == "required")
                || (run["status"] == "completed" && run["user"] == "not_required"))
            && run["commit"] == item.commit
            && integration::is_sha(&item.commit)
            && integration::is_sha(s(&run, "testedTree"))
            && run["providerRevision"] == providers::revision(&tx.0)?,
        "The source, review or access changed. Inspect the current result and routing."
    );
    let event = card["history"]
        .as_array()
        .and_then(|events| {
            events.iter().rev().find(|e| {
                e["op"] == "revise"
                    || e["from"] != e["to"]
                    || e["op"] == "sync"
                    || (e["op"] == "edit"
                        && e["previous"].is_object()
                        && e["previous"]["run"] != run["id"])
            })
        })
        .context("Request a revision first.")?;
    ensure!(
        event["op"] == "revise"
            && event["sourceVersion"] == run["revision"]
            && event["sourceRun"] == run["id"]
            && !s(event, "note").is_empty()
            && item.text.contains(s(event, "note"))
            && item.text.len() <= 24000,
        "Review the saved request for this exact version before sending."
    );
    let task = local(tx, pid, "tasks", &item.task)?;
    ensure!(
        task["run"] == run["id"]
            && task["chat"] == chat["id"]
            && task["branch"] == run["branch"]
            && task["role"] == "implementer"
            && task["revision"] == item.revision
            && task["status"] == "completed"
            && task["request"]["connectorSource"].is_null()
            && (1..=64).contains(&item.paths.len()),
        "Choose a completed assignment and its delivered files."
    );
    let graph = plan::for_run(tx, &run)?;
    ensure!(
        graph
            .iter()
            .all(|t| t["denied"].as_array().is_none_or(Vec::is_empty)),
        "A worker restriction is active. Review the original permissions first."
    );
    plan::require_worker(tx, project, &run, &task)?;
    let owned = plan::paths(&task);
    let scoped: Vec<_> = owned
        .iter()
        .filter(|p| {
            item.paths
                .iter()
                .any(|file| integration::matches_path(p, file))
        })
        .cloned()
        .collect();
    let proof = plan::regression::authorize(tx, &run, &scoped, &id())?;
    let tree = plan::paths(&proof);
    let root = Path::new(s(project, "root"));
    plan::regression::repository(&json!({"recovery":proof}), root)?;
    let mut origin = Origin {
        source: s(&run, "id").to_owned(),
        revision: n(&run, "revision"),
        branch: s(&proof, "branch").to_owned(),
        commit: item.commit.clone(),
        files: Default::default(),
    };
    for path in &item.paths {
        projects::validate_relative(path)?;
        ensure!(
            tree.contains(path)
                && owned.iter().any(|p| integration::matches_path(p, path))
                && !graph.iter().any(|t| t["role"] == "implementer"
                    && t["id"] != task["id"]
                    && plan::paths(t).iter().any(|p| integration::overlap(p, path))),
            "Choose files owned by this assignment only."
        );
        origin
            .files
            .insert(path.clone(), s(&run["reviewedAssets"], path).to_owned());
    }
    origin.check(root, None)?;
    Ok((run, task, origin))
}

pub(crate) fn queue(
    tx: &Tx,
    project: &Value,
    chat: &Value,
    batch: &Batch,
    profile: &Path,
) -> Result<Value> {
    let pid = s(project, "id");
    tx.authorize(pid, s(chat, "id"), Some(batch.permission))?;
    ensure!(
        yes(project, "trusted") && yes(project, "git") && (1..=32).contains(&batch.items.len()),
        "Select up to 32 requests in a trusted Git project."
    );
    let _pin = projects::identity::pin(project)?;
    let rows: HashMap<_, _> = tx
        .cards(pid)?
        .into_iter()
        .map(|c| (s(&c, "id").to_owned(), c))
        .collect();
    let keys: HashSet<_> = batch.items.iter().map(|i| i.entry.clone()).collect();
    ensure!(
        keys.len() == batch.items.len() && keys.iter().all(|key| rows.contains_key(key)),
        "Select each pending card once."
    );
    validate(tx, pid, &rows, &keys)?;
    let protected: HashSet<_> = rows
        .values()
        .filter(|c| c["decision"] == "approve" && !s(c, "run").is_empty())
        .map(|c| s(c, "run"))
        .collect();
    let busy: HashSet<_> = tx
        .scoped("runs", pid, None)?
        .into_iter()
        .filter(|r| yes(r, "editing") && intent::active(s(r, "status")))
        .map(|r| s(&r, "id").to_owned())
        .collect();
    let mut reserved: Vec<_> = tx
        .scoped("tasks", pid, None)?
        .iter()
        .filter(|t| {
            t["role"] == "implementer"
                && (protected.contains(s(t, "run")) || busy.contains(s(t, "run")))
        })
        .flat_map(plan::paths)
        .collect();
    let mut ready = Vec::new();
    for item in &batch.items {
        let card = &rows[&item.entry];
        ensure!(
            !protected.contains(s(card, "run")),
            "An approved card protects this result."
        );
        for path in &item.paths {
            ensure!(
                !reserved.iter().any(|p| integration::overlap(p, path)),
                "An approved, active or selected assignment already owns a selected file."
            );
            reserved.push(path.clone());
        }
        let (run, owner, origin) = source(tx, project, item, card)?;
        ready.push((item, card, run, owner, origin));
    }
    let group = id();
    let mut created = Vec::new();
    for (item, card, run, owner, origin) in ready {
        let mut options: intent::Options = serde_json::from_value(run["options"].clone())?;
        let text = format!(
            "Revise selected files from {} in the current project. Preserve all other work.\n{}",
            item.commit, item.text
        );
        options.mode = "solo".into();
        options.count = 1;
        options.access = "write".into();
        options.route = "queue".into();
        options.permission = Some(batch.permission);
        options.target.clear();
        options.worker_modes.clear();
        if let Some(mode) =
            serde_json::from_value::<Option<crate::execution::Mode>>(owner["astra"].clone())?
        {
            options.worker_modes.insert("1".into(), mode);
        }
        options.after = None;
        options.paths = item.paths.clone();
        options.assignments = vec![plan::Assignment {
            paths: item.paths.clone(),
            objective: text.clone(),
            specialty: s(&owner, "specialty").to_owned(),
            checks: serde_json::from_value(owner["criteria"].clone())?,
            after: vec![],
            outputs: serde_json::from_value::<Option<Vec<crate::execution::Medium>>>(
                owner["outputs"].clone(),
            )?
            .unwrap_or_default(),
        }];
        let req = intent::Request {
            id: id(),
            project: pid.into(),
            chat: id(),
            branch: id(),
            expected: 0,
            action: intent::Action::Send {
                text,
                options,
                attachments: vec![],
            },
        };
        let receipt = intent::handle(tx, &req, profile, false)?;
        let mut next = tx.get("runs", s(&receipt, "run"))?;
        next["boardRevision"] = json!(origin);
        tx.put("runs", &next)?;
        let mut branch = tx.get("chats", &req.chat)?;
        branch["parent"] = run["chat"].clone();
        branch["title"] = json!(format!("Revision · {}", s(card, "title")));
        tx.put("chats", &branch)?;
        let tasks = plan::for_run(tx, &next)?;
        let mut worker = tasks
            .into_iter()
            .find(|t| t["role"] == "implementer")
            .context("Missing revision worker.")?;
        worker["provider"] = owner["provider"].clone();
        ensure!(
            plan::paths(&worker) == item.paths
                && routes(tx, &run, &owner)? == routes(tx, &next, &worker)?,
            "The revision changes provider routing. Review settings before dispatch."
        );
        plan::require_worker(tx, project, &next, &worker)?;
        tx.put("tasks", &worker)?;
        plan::checkpoint(tx, &next)?;
        let mut updated = card.clone();
        updated["run"] = next["id"].clone();
        if updated["source"] == "run" {
            updated["reference"] = next["id"].clone();
        }
        updated["sourceVersion"] = next["revision"].clone();
        updated["status"] = json!("working");
        updated["decision"] = json!("");
        updated["version"] = json!(item.version + 1);
        updated["at"] = json!(now());
        updated.as_object_mut().unwrap().remove("draftReview");
        let event = json!({"op":"dispatch","from":"backlog","to":"working","batch":group,
            "at":updated["at"],"version":updated["version"],"note":"","sourceVersion":next["revision"],
            "revisionRun":next["id"],"revisionOrigin":{"run":run["id"],"revision":run["revision"],"commit":item.commit}});
        updated["history"]
            .as_array_mut()
            .context("Missing history.")?
            .push(event);
        tx.store_card(&updated)?;
        tx.audit(
            &next,
            "Board revision",
            "Confirmed a scoped follow-up in a separate conversation.",
        )?;
        created.push(next["id"].clone());
    }
    Ok(json!({"batch":group,"runs":created}))
}
