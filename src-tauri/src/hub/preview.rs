//! One explicit, short-lived phone request. No histories, prompts, files
//! or worker output enter the shared device snapshot by discovery.
use super::*;
use crate::{
    policy::{Operation, Policy},
    store::{Tx, hash, s, yes},
};
use rusqlite::params;

const CHANGED: &str = "Preview request or local assignment changed. Refresh and review again.";
const NO_RUN: &str =
    "Open the trusted project and original conversation for this supervised assignment.";
const CAP: &str = "phone-preview-v1";
static LAST: Mutex<Option<sync::Review>> = Mutex::new(None);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Action {
    request: String,
    device: String,
    project: String,
    chat: String,
    proof: Option<String>,
}

fn excerpt(text: &str, a: &Account, root: &Path, profile: &Path) -> String {
    // Reject whole lines before bounding the excerpt. Partial credentials
    // must not escape just because a line straddles the visible cutoff.
    let safe = |line: &str| {
        if line.trim().is_empty() {
            return String::new();
        }
        if sync::safe_text(line, &a.token, root, profile).is_err()
            || line.contains(":\\")
            || line.contains("\\\\")
            || line.contains("://")
            || line.contains(":/")
            || line.contains("/Users/")
            || line.contains("/mnt/")
        {
            "[private line omitted]".into()
        } else {
            line.into()
        }
    };
    if crate::secrets::inspect(text.as_bytes()).is_err() || text.contains(&a.token) {
        return "[private message omitted]".into();
    }
    let mut output = String::new();
    for line in text.lines() {
        if !output.is_empty() {
            output.push('\n')
        }
        output.push_str(&safe(line));
        if output.len() > 1000 {
            output.truncate(output.floor_char_boundary(995));
            output.push('…');
            break;
        }
    }
    output
}

fn capture(
    tx: &Tx,
    a: &Account,
    action: &Action,
    job: &Value,
    mode: &str,
) -> Result<(String, String)> {
    let project = tx.get("projects", &action.project)?;
    let policy = Policy::load(tx, &project, None)?;
    policy.require(Operation::Read, true)?;
    policy.require(Operation::ConnectorWrite, true)?;
    ensure!(policy.trusted && !yes(&project, "personal"), NO_RUN);
    let _pin = crate::projects::identity::pin(&project)?;
    let root = Path::new(s(&project, "root"));
    let chat = tx.get("chats", &action.chat)?;
    ensure!(
        chat["project"] == action.project
            && !yes(&chat, "archived")
            && !yes(&chat, "background")
            && chat["side"].is_null()
            && chat["branch"].is_string(),
        NO_RUN
    );
    let mut matches=tx.0.prepare(
        "SELECT body FROM records WHERE collection='runs' AND project=?1 AND chat=?2
         AND json_extract(body,'$.options.hub.work')=?3 AND json_extract(body,'$.options.hub.fence')=?4
         AND json_extract(body,'$.branch')=?5 AND json_type(body,'$.hubSession')='text' LIMIT 2")?;
    let runs = matches
        .query_map(
            params![
                action.project,
                action.chat,
                s(job, "id"),
                job["fence"].as_i64().context(CHANGED)?,
                s(&chat, "branch")
            ],
            |row| row.get::<_, Value>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(runs.len() == 1, NO_RUN);
    let run = &runs[0];
    let editing = job["access"] == "write";
    ensure!(
        project["permission"].is_i64()
            && run["permission"] == project["permission"]
            && if editing {
                run["hubStages"].is_object()
                    && run["options"]["hub"]["edit"]["project"] == action.project
                    && run["options"]["hub"]["edit"]["alias"] == job["project"]
            } else {
                run["hubTask"].is_string() && run["options"]["access"] == "read"
            },
        NO_RUN
    );
    let mut lines = Vec::new();
    if mode == "conversation" {
        let mut messages=tx.0.prepare("SELECT body FROM records WHERE collection='messages'
            AND project=?1 AND chat=?2 AND json_extract(body,'$.run')=?3 AND json_extract(body,'$.branch')=?4
            AND (id=?5 OR json_extract(body,'$.role')='assistant') ORDER BY rowid LIMIT 3")?;
        for row in messages.query_map(
            params![
                action.project,
                action.chat,
                s(run, "id"),
                s(&chat, "branch"),
                s(run, "message")
            ],
            |row| row.get::<_, Value>(0),
        )? {
            let row = row?;
            let role = match s(&row, "role") {
                "user" if row["id"] == run["message"] => "Request",
                "assistant" if row["connectorSource"].is_null() => "Reply",
                _ => continue,
            };
            let text = excerpt(s(&row, "text"), a, root, tx.1);
            if !text.trim().is_empty() {
                lines.push(format!("{role}\n{text}"))
            }
        }
        ensure!(!lines.is_empty() && lines.len() <= 2, NO_RUN);
    } else {
        let tasks = crate::plan::for_run(tx, run)?;
        ensure!(!tasks.is_empty() && tasks.len() <= 8, NO_RUN);
        for task in tasks {
            let role = s(&task, "role");
            ensure!(
                task["project"] == action.project
                    && task["chat"] == action.chat
                    && task["branch"] == chat["branch"]
                    && (run["hubTask"] == task["id"]
                        || run["hubStages"]
                            .get(role)
                            .is_some_and(|id| id == &task["id"])),
                NO_RUN
            );
            let status = s(&task, "status");
            ensure!(
                [role, status].iter().all(|v| !v.is_empty()
                    && v.len() <= 32
                    && v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')),
                NO_RUN
            );
            let total:Option<i64>=tx.0.query_row(
                "SELECT sum(json_extract(body,'$.usage.total_tokens')) FROM records WHERE collection='attempts'
                  AND project=? AND chat=? AND json_extract(body,'$.run')=? AND json_extract(body,'$.task')=?
                  AND json_type(body,'$.usage.total_tokens')='integer' AND json_extract(body,'$.usage.total_tokens')>=0",
                params![action.project,action.chat,s(run,"id"),s(&task,"id")],|row|row.get(0))?;
            let usage = total.map_or_else(
                || "usage unavailable".into(),
                |n| format!("{n} reported tokens"),
            );
            lines.push(format!("{role} · {status} · {usage}"));
        }
    }
    let content = lines.join("\n\n");
    sync::safe_text(&content, &a.token, root, tx.1)?;
    ensure!(content.len() <= 2400, NO_RUN);
    let identity = hash(serde_json::to_vec(&(
        &project["folderId"],
        &project["permission"],
        &run["id"],
        &chat["branch"],
        &run["revision"],
    ))?);
    Ok((content, identity))
}

pub(super) fn process(
    h: &crate::Harness,
    a: &Account,
    action: Action,
    slot: &Mutex<Option<sync::Review>>,
    post: impl Fn(&str, Value) -> Result<Value>,
) -> Result<Value> {
    ensure!(a.id == action.device && key(&action.request), CHANGED);
    let snapshot = post("state", json!({}))?;
    let device = &snapshot["self"];
    ensure!(
        snapshot["previewProtocol"] == 1
            && device["id"] == a.id
            && device["role"] == "worker"
            && device["capabilities"]
                .as_array()
                .is_some_and(|v| v.iter().any(|c| c == CAP)),
        CHANGED
    );
    let item = snapshot["requests"]
        .as_array()
        .context(CHANGED)?
        .iter()
        .find(|r| {
            r["id"] == action.request
                && r["status"] == "pending"
                && r["kind"] == "preview"
                && r["target"] == a.id
        })
        .context(CHANGED)?;
    let work = s(item, "work");
    let mode = s(item, "outcome");
    let fence = item["fence"].as_u64().context(CHANGED)?;
    let recipient = s(item, "recipientLabel");
    ensure!(
        key(work)
            && fence > 0
            && key(s(item, "sender"))
            && !recipient.is_empty()
            && matches!(mode, "conversation" | "swarm"),
        CHANGED
    );
    let job = snapshot["work"]
        .as_array()
        .context(CHANGED)?
        .iter()
        .find(|w| {
            w["id"] == work && w["owner"] == a.id && w["fence"] == fence && w["needsRecovery"] == 0
        })
        .context(CHANGED)?;
    let valid = || match s(job, "status") {
        "working" | "paused" => lease_valid(h.profile(), work, fence),
        "complete" | "review" => true,
        _ => false,
    };
    ensure!(valid(), CHANGED);
    let (text, identity) = h.write(|tx| capture(tx, a, &action, job, mode))?;
    let binding = hash(serde_json::to_vec(&(
        &a.token,
        &action.project,
        &action.chat,
        &action.request,
        &item["sender"],
        recipient,
        work,
        fence,
        mode,
        &identity,
        &text,
    ))?);
    if let Some(proof) = sync::approval(slot, action.proof, binding)? {
        return Ok(json!({"proof":proof,"text":text,"recipient":recipient,"mode":mode}));
    }
    ensure!(valid(), CHANGED);
    let response = post(
        "respond",
        json!({"request":action.request,"decision":"accept","excerpt":text}),
    )?;
    ensure!(
        response["status"] == "accepted"
            && response["id"] == action.request
            && response["work"] == work,
        CHANGED
    );
    Ok(json!({"shared":true}))
}

pub(super) fn run(h: &crate::Harness, action: Action) -> Result<Value> {
    let _operation = h.operating(true)?;
    let _gate = GATE.lock().map_err(|_| anyhow::anyhow!(CHANGED))?;
    let a = Native.load(h.profile())?.context(CHANGED)?;
    a.validate()?;
    let url = endpoint(&a.origin, a.tunnel)?;
    let mut result = process(h, &a, action, &LAST, |op, body| {
        Native.post(&url, op, Some(&a.token), &body)
    })?;
    safe_output(&mut result, &a.token);
    Ok(result)
}
