use crate::{
    integration,
    intent::{Action, Options, Request, handle},
    plan,
    policy::{Operation, Policy},
    projects, secrets,
    store::*,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

fn target(
    tx: &Tx,
    project: &str,
    run: &Value,
    path: &str,
    hunk: Option<usize>,
    digest: &str,
) -> Result<Value> {
    ensure!(
        run["project"] == project && integration::is_sha(s(run, "commit")),
        "Select a completed Harness commit."
    );
    let receipts = tx.scoped("receipts", project, Some(s(run, "chat")))?;
    ensure!(
        receipts.iter().any(|v| v["kind"] == "integration"
            && v["run"] == run["id"]
            && v["commit"] == run["commit"]),
        "No verified ownership receipt for this revision."
    );
    let tasks = plan::for_run(tx, run)?;
    let review = tasks
        .iter()
        .find(|t| t["role"] == "verification" && t["candidate"]["tree"] == run["testedTree"])
        .context("The verified inventory is unavailable.")?;
    let inventory = review["candidate"]["touched"]
        .as_array()
        .context("Missing verified files.")?;
    ensure!(!inventory.is_empty(), "No verified files in this revision.");
    if !path.is_empty() {
        projects::validate_relative(path)?;
        ensure!(
            inventory.iter().any(|v| v == path) && !digest.is_empty(),
            "Reload the file from the original commit."
        );
    } else {
        ensure!(hunk.is_none(), "Select a file to restore one hunk.");
    }
    Ok(
        json!({"commit":run["commit"],"run":run["id"],"paths":if path.is_empty(){json!(inventory)}else{json!([path])},"path":path,"hunk":hunk,"digest":digest}),
    )
}
fn restore(
    tx: &Tx,
    req: &Request,
    profile: &Path,
    targets: Vec<Value>,
    branch_point: Option<(&str, bool)>,
) -> Result<Value> {
    ensure!(
        !targets.is_empty(),
        "No subsequent Harness commits need restoration. Choose Keep current changes."
    );
    let p = tx.get("projects", &req.project)?;
    Policy::load(tx, &p, None)?.require(Operation::IsolatedEdit, false)?;
    let owned = targets
        .iter()
        .flat_map(plan::paths)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let message = if let Some((point, _)) = branch_point {
        point.to_owned()
    } else {
        let chat = tx.scoped("messages", &req.project, Some(&req.chat))?;
        s(
            chat.last().context("Original conversation unavailable.")?,
            "id",
        )
        .to_owned()
    };
    let mut fork = req.clone();
    fork.action = Action::Fork {
        message,
        include: branch_point.is_none_or(|(_, include)| include),
    };
    let mut result = handle(tx, &fork, profile, false)?;
    let chat = s(&result, "chat").to_owned();
    let mut c = tx.get("chats", &chat)?;
    c["revision"] = json!(1);
    tx.put("chats", &c)?;
    let text = format!(
        "Restore the selected Harness changes from {} with a new commit. Preserve every unrelated edit and the original history.",
        targets
            .iter()
            .map(|v| &s(v, "commit")[..10])
            .collect::<Vec<_>>()
            .join(", ")
    );
    let op = id();
    let message = id();
    let opts = Options {
        mode: "solo".into(),
        count: 1,
        paths: owned,
        access: "write".into(),
        astra: crate::execution::Mode::Standard,
        ..Default::default()
    };
    let run = json!({"id":op,"message":message,"project":req.project,"chat":chat,"branch":c["branch"],"objective":text,"options":opts,"status":"queued","permission":p["permission"],"at":now(),"revision":1,"turn":1,"technical":"pending","user":"pending","writing":"none","publication":"none","reverse":targets,"reason":"Preparing restoration in an isolated tree."});
    tx.put("messages",&json!({"id":message,"project":req.project,"chat":chat,"branch":c["branch"],"revision":1,"run":op,"role":"user","text":text,"at":now()}))?;
    plan::enqueue(tx, &run, &opts)?;
    result["run"] = json!(op);
    result["revision"] = json!(1);
    Ok(result)
}
// Branch creation and the edited draft (or retry) must commit atomically.
// Re-resolve all references under present permissions, never replay stale grants.
pub fn replay_message(
    tx: &Tx,
    req: &Request,
    profile: &Path,
    message: &str,
    edit: bool,
    restore: bool,
) -> Result<Value> {
    let original = tx.get("messages", message)?;
    ensure!(
        original["project"] == req.project
            && original["chat"] == req.chat
            && original["role"] == "user",
        "Choose a request from this chat."
    );
    ensure!(
        edit || !yes(&original, "local"),
        "Send a fresh local request. There is no model run to retry."
    );
    let mut next = req.clone();
    next.action = if restore {
        Action::Rewind {
            message: message.into(),
            include: false,
        }
    } else {
        Action::Fork {
            message: message.into(),
            include: false,
        }
    };
    let mut fork = handle(tx, &next, profile, false)?;
    next.chat = s(&fork, "chat").into();
    next.branch = s(&fork, "branch").into();
    next.expected = n(&fork, "revision");
    let mut attachments = original["attachments"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for chip in &mut attachments {
        if let Some(c) = chip.as_object_mut() {
            for k in ["snapshot", "preview", "digest", "revision"] {
                c.remove(k);
            }
        }
    }
    let text = s(&original, "text").to_string();
    if edit {
        let pos = text.encode_utf16().count();
        let prior = tx
            .find("runs", s(&original, "run"))?
            .filter(|r| r["chat"] == req.chat && r["project"] == req.project);
        let permission = prior.as_ref().and_then(|r| r["permission"].as_i64());
        let mut choices = prior
            .as_ref()
            .and_then(|r| serde_json::from_value::<Options>(r["options"].clone()).ok())
            .unwrap_or_default();
        choices.after = None;
        if choices.roblox_team {
            // A copied draft needs its own explicit team selection.
            choices.roblox_team = false;
            choices.mode = "auto".into();
            choices.count = 3;
            choices.worker_modes.clear();
        }
        choices.target.clear();
        choices.paths.clear();
        choices.assignments.clear();
        choices.checks.clear();
        choices.route = "auto".into();
        next.action = Action::Draft {
            text,
            selection: [pos, pos],
            stamp: now(),
            attachments,
            options: Some(Box::new(choices)),
            permission,
        };
        handle(tx, &next, profile, false)?;
        fork["draft"] = json!(true);
        return Ok(fork);
    }
    let prior = tx.find("runs", s(&original, "run"))?;
    let mut options = Options::default();
    if let Some(r) = prior {
        ensure!(
            r["chat"] == req.chat && r["project"] == req.project,
            "Choose a request from this chat."
        );
        ensure!(
            !crate::intent::active(s(&r, "status")),
            "Wait for the first attempt to stop or use its worker controls."
        );
        ensure!(
            r["reverse"].is_null() && r["writerChange"].is_null() && !yes(&r, "background"),
            "Use the original workflow to retry this action."
        );
        ensure!(
            r["permission"] == tx.get("projects", &req.project)?["permission"],
            "Project access changed. Edit in a new branch and review the new permissions."
        );
        options = serde_json::from_value(r["options"].clone())?;
        ensure!(
            !options.roblox_team,
            "Edit the request in a new branch and select the Roblox team again before sending."
        );
    }
    options.target.clear();
    options.route = "queue".into();
    next.action = Action::Send {
        text,
        attachments,
        options,
    };
    let answer = handle(tx, &next, profile, false)?;
    let mut r = tx.get("runs", s(&answer, "run"))?;
    if restore {
        let prior = tx.get("runs", s(&fork, "run"))?;
        plan::dependency::bind_restoration(&mut r, &prior)?;
    }
    r["retriedMessage"] = json!(message);
    tx.put("runs", &r)?;
    Ok(answer)
}
pub fn rewind(
    tx: &Tx,
    req: &Request,
    profile: &Path,
    message: &str,
    include: bool,
) -> Result<Value> {
    let messages = tx.scoped("messages", &req.project, Some(&req.chat))?;
    let selected = messages
        .iter()
        .position(|v| v["id"] == message)
        .context("Unknown checkpoint.")?;
    let mut targets = vec![];
    let mut seen = BTreeSet::new();
    for m in messages.iter().skip(selected + usize::from(include)).rev() {
        if m["role"] != "assistant" || !m["run"].is_string() || !seen.insert(s(m, "run")) {
            continue;
        }
        let r = tx.get("runs", s(m, "run"))?;
        if r["commit"].is_string() {
            targets.push(target(tx, &req.project, &r, "", None, "")?);
        }
    }
    restore(tx, req, profile, targets, Some((message, include)))
}
pub fn revert(
    tx: &Tx,
    req: &Request,
    profile: &Path,
    run: &str,
    path: &str,
    hunk: Option<usize>,
    digest: &str,
) -> Result<Value> {
    let r = tx.get("runs", run)?;
    ensure!(
        r["chat"] == req.chat && r["branch"] == req.branch,
        "Choose the originating branch."
    );
    restore(
        tx,
        req,
        profile,
        vec![target(tx, &req.project, &r, path, hunk, digest)?],
        None,
    )
}

pub fn comment(
    tx: &Tx,
    req: &Request,
    path: &str,
    line: u32,
    revision: &str,
    body: &str,
    task: &str,
) -> Result<Value> {
    projects::validate_relative(path)?;
    ensure!(
        line > 0
            && line < 100_000_000
            && revision.len() <= 128
            && !body.trim().is_empty()
            && body.len() <= 16000,
        "Select a line and enter a comment."
    );
    let mut row = json!({"id":id(),"project":req.project,"chat":req.chat,"branch":req.branch,"path":path,"line":line,"revision":revision,"text":secrets::redact(body.trim()),"at":now()});
    if !task.is_empty() {
        let owner = tx.get("tasks", task)?;
        ensure!(
            owner["project"] == req.project
                && plan::paths(&owner)
                    .iter()
                    .any(|p| integration::matches_path(p, path)),
            "Worker does not own this file."
        );
        row["task"] = json!(task);
        row["worker"] = owner["worker"].clone();
        row["run"] = owner["run"].clone();
    }
    tx.put("comments", &row)?;
    Ok(row)
}
