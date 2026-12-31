//! Page the existing append-only run journal by sequence, never by wall clock.
//! Mutable worker observations get a bounded, content-free projection in the
//! same transaction. These internal records are absent from snapshot/replay.
use super::*;
use crate::{
    Harness,
    policy::{Operation, Policy},
};
use std::collections::HashMap;
#[cfg(test)]
mod tests;

const SLOTS: i64 = 32_768;
const SCAN: usize = 512;
const MAX_SAFE: i64 = 9_007_199_254_740_991;
const LOAD: &[&str] = &[
    "cpuMs",
    "peakBytes",
    "gpu",
    "vram",
    "written",
    "frame",
    "frames",
];

pub(crate) enum Sample {
    Internal,
    Output,
    Command,
    Usage,
    Load,
}

fn number(row: &Value, field: &str) -> Option<Value> {
    let value = &row[field];
    let n = value.as_f64()?;
    let max = if field == "gpu" {
        100.0
    } else {
        MAX_SAFE as f64
    };
    (n >= 0. && n <= max && (matches!(field, "gpu" | "vram") || value.is_i64()))
        .then(|| value.clone())
}

fn tool(name: &str) -> &str {
    match name {
        "blender" | "ffprobe" | "ffmpeg" | "godot" | "cargo" | "git" | "python" | "node" | "rg"
        | "get-content" | "PowerShell" | "MCP" | "Dynamic tool" => name,
        _ => "Other",
    }
}

fn signal(name: &str) -> &str {
    match name {
        "Assigned output grew" | "File writes" | "CPU activity only" => name,
        _ => "Resource sample",
    }
}

fn projection(source: &Value, fields: &[&str]) -> Value {
    let mut out = json!({});
    for &field in fields {
        if let Some(value) = number(source, field) {
            out[field] = value;
        }
    }
    out
}

pub(super) fn capture(
    tx: &Tx,
    seq: i64,
    collection: &str,
    obj: &Value,
    sample: Option<Sample>,
) -> Result<()> {
    if !matches!(collection, "runs" | "tasks" | "attempts") {
        return Ok(());
    }
    let run = if collection == "runs" {
        s(obj, "id")
    } else {
        s(obj, "run")
    };
    if [run, s(obj, "project"), s(obj, "chat"), s(obj, "branch")]
        .iter()
        .any(|key| valid_id(key).is_err())
    {
        return Ok(());
    }
    let mut record = json!({"id":(seq%SLOTS).to_string(),"seq":seq,"run":run,"source":obj["id"],
        "project":obj["project"],"chat":obj["chat"],"branch":obj["branch"]});
    if let Some(revision) = number(obj, "revision") {
        record["revision"] = revision;
    }
    for field in ["task", "attempt"] {
        if valid_id(s(obj, field)).is_ok() {
            record[field] = obj[field].clone();
        }
    }
    let tag = match sample {
        None => "state",
        Some(Sample::Internal) => "internal",
        Some(Sample::Output) => "output",
        Some(Sample::Command) => {
            let Some(last) = obj["tools"]["recent"]
                .as_array()
                .and_then(|rows| rows.last())
            else {
                return Ok(());
            };
            record["tool"] = json!(tool(s(last, "tool")));
            if let Some(ms) = number(last, "ms") {
                record["ms"] = ms;
            }
            for key in ["failed", "repeated"] {
                if last[key].is_boolean() && (key != "failed" || last["outcomeKnown"] != false) {
                    record[key] = last[key].clone();
                }
            }
            "command"
        }
        Some(Sample::Load) => {
            record["load"] = projection(&obj["workload"], LOAD);
            record["signal"] = json!(signal(s(&obj["workload"], "progress")));
            "load"
        }
        Some(Sample::Usage) => {
            record["tokens"] = json!(number(&obj["usage"], "total_tokens"));
            "usage"
        }
    };
    record["sample"] = json!(tag);
    // A wrapped slot can never describe the old event. Readers also match
    // sequence, run and source. Do not prune the original replay journal.
    tx.put("eventHistory", &record)
}

fn state(value: &str) -> &str {
    match value {
        "queued" | "working" | "running" | "verifying" | "ready_to_test" | "completed"
        | "blocked" | "failed" | "interrupted" | "cancelled" | "stopping" | "paused"
        | "pausing" | "redirecting" | "superseded" | "deferred" | "pending" | "recorded"
        | "obsolete" | "applied" | "saved" | "passed" | "missing" | "stale" | "current"
        | "rejected" | "approved" | "verified" | "skipped" | "waiting" => value,
        _ => "recorded",
    }
}

// An audit label may originate at a CLI boundary. Only known host labels
// cross IPC. No raw shell command, output, reasoning, path or user message.
fn activity(label: &str) -> Option<(&'static str, &str, &'static str)> {
    Some(match label {
        "command_execution · started" => ("command", "Command started", "running"),
        "command_execution · completed" => ("command", "Command finished", "recorded"),
        "file_change · started" => ("file", "File change started", "running"),
        "file_change · completed" => ("file", "File change reported", "completed"),
        "Isolated worktree" | "Retained files checked" => ("file", label, "recorded"),
        "Routing"
        | "Correction received"
        | "Recovery"
        | "Repair requested"
        | "Worker control"
        | "Media setup"
        | "Media job active"
        | "Provider"
        | "File ownership conflict"
        | "Restoring continuity"
        | "Native compaction"
        | "Verification renewed"
        | "Capability restored"
        | "Worker result pending"
        | "Result retained"
        | "Reused verified media"
        | "Integration recovery"
        | "Assistance reviewed"
        | "Linked prerequisite"
        | "Playtest feedback" => ("activity", label, "recorded"),
        _ => return None,
    })
}

fn label(collection: &str, status: &str, info: &Value) -> Option<(&'static str, String, String)> {
    let (kind, text) = match collection {
        "runs" => ("run", "Run"),
        "tasks" => ("task", "Assignment"),
        "inbox" => ("handoff", "Worker handoff"),
        "checkpoints" => ("checkpoint", "Checkpoint"),
        "reviews" => ("verification", "Independent review"),
        "evidence" => (
            "verification",
            match s(info, "check") {
                "visual" => "Visual check",
                "motion" => "Motion check",
                "audio" => "Audio check",
                "runtime" => "Runtime check",
                "workspace" => "Workspace check",
                "parser" => "Parser check",
                "blend-geometry" => "Geometry check",
                _ => "Verification",
            },
        ),
        "activity" => {
            let (kind, text, status) = activity(s(info, "label"))?;
            return Some((kind, text.into(), status.into()));
        }
        "attempts" => match s(info, "sample") {
            "internal" => return None,
            "output" => ("activity", "Worker update"),
            "usage" => ("usage", "Usage sample"),
            "load" => ("activity", signal(s(info, "signal"))),
            "command" => {
                let outcome = match info["failed"].as_bool() {
                    Some(true) => "failed",
                    Some(false) => "completed",
                    None => "recorded",
                };
                return Some((
                    "command",
                    format!("{} command", tool(s(info, "tool"))),
                    outcome.into(),
                ));
            }
            _ => ("attempt", "Worker attempt"),
        },
        _ => return None,
    };
    Some((kind, text.into(), state(status).into()))
}

struct Access<'a> {
    tx: &'a Tx<'a>,
    project: &'a str,
    chat: &'a str,
    branch: &'a str,
    run: &'a str,
    policy: Policy,
    tasks: HashMap<String, bool>,
    attempts: HashMap<String, String>,
}

impl Access<'_> {
    fn task(&mut self, id: &str) -> Result<bool> {
        if let Some(allowed) = self.tasks.get(id) {
            return Ok(*allowed);
        }
        let mut q=self.tx.0.prepare_cached("SELECT json_extract(body,'$.denied') FROM records
            WHERE collection='tasks' AND id=? AND project=? AND chat=? AND json_extract(body,'$.branch')=? AND json_extract(body,'$.run')=?")?;
        let denied = q
            .query_row(
                params![id, self.project, self.chat, self.branch, self.run],
                |r| r.get::<_, Option<Value>>(0),
            )
            .optional()?;
        let allowed = if let Some(denied) = denied {
            let mut policy = self.policy.clone();
            if let Some(denied) = denied {
                policy
                    .denied
                    .extend(serde_json::from_value::<Vec<Operation>>(denied)?);
            }
            policy.require(Operation::Read, false).is_ok()
        } else {
            false
        };
        self.tasks.insert(id.into(), allowed);
        Ok(allowed)
    }
    fn attempt(&mut self, id: &str, task: &str) -> Result<bool> {
        if let Some(parent) = self.attempts.get(id) {
            return Ok(parent == task);
        }
        let parent=self.tx.0.prepare_cached("SELECT json_extract(body,'$.task') FROM records
            WHERE collection='attempts' AND id=? AND project=? AND chat=? AND json_extract(body,'$.branch')=? AND json_extract(body,'$.run')=?")?
            .query_row(params![id,self.project,self.chat,self.branch,self.run],|r|r.get::<_,String>(0)).optional()?.unwrap_or_default();
        let matched = parent == task;
        self.attempts.insert(id.into(), parent);
        Ok(matched)
    }
}

fn source_policy(tx: &Tx, r: &Value, allow_archived: bool) -> Result<Policy> {
    let p = tx.get("projects", s(r, "project"))?;
    let c = tx.get("chats", s(r, "chat"))?;
    ensure!(
        c["project"] == r["project"]
            && c["branch"] == r["branch"]
            && (allow_archived || !yes(&c, "archived"))
            && p["permission"].is_i64()
            && r["permission"] == p["permission"],
        "History is unavailable for that conversation or permission revision."
    );
    let policy = Policy::load(tx, &p, None)?;
    policy.require(Operation::Read, false)?;
    crate::projects::sessions::require(tx, r)?;
    if r["side"].is_object() {
        crate::side::recheck(tx, r, &p)?;
    }
    Ok(policy)
}

pub(crate) fn swarm(h: &Harness, run: &str) -> Result<Value> {
    valid_id(run)?;
    let mut db = h.db()?;
    let tx = Tx(db.transaction()?, h.profile());
    let r = tx.get("runs", run)?;
    let mut policy = source_policy(&tx, &r, true)?;
    // A replay joins task states to the whole plan. Filtering out a single
    // denied worker would still expose its dependencies and handoffs.
    for task in crate::plan::for_run(&tx, &r)? {
        if !task["denied"].is_null() {
            policy.denied.extend(serde_json::from_value::<Vec<Operation>>(task["denied"].clone())?);
        }
    }
    policy.require(Operation::Read, false)?;
    super::swarm_history(&tx.0, run)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn page(
    h: &Harness,
    project: &str,
    chat: &str,
    branch: &str,
    run: &str,
    task: Option<&str>,
    before: Option<i64>,
    limit: usize,
) -> Result<Value> {
    for key in [project, chat, branch, run].into_iter().chain(task) {
        valid_id(key)?;
    }
    ensure!(
        (1..=100).contains(&limit) && before.is_none_or(|n| (1..=MAX_SAFE).contains(&n)),
        "Invalid history page."
    );
    // A single read transaction binds permission checks and pagination to
    // the same revision. No audit, read receipt or worker is created here.
    let mut db = h.db()?;
    let tx = Tx(db.transaction()?, h.profile());
    let r = tx.get("runs", run)?;
    ensure!(
        r["project"] == project
            && r["chat"] == chat
            && r["branch"] == branch,
        "History is unavailable for that conversation or permission revision."
    );
    let policy = source_policy(&tx, &r, false)?;
    let mut access = Access {
        tx: &tx,
        project,
        chat,
        branch,
        run,
        policy,
        tasks: HashMap::new(),
        attempts: HashMap::new(),
    };
    if let Some(key) = task {
        ensure!(access.task(key)?, "Worker history is unavailable.");
    }

    // Keep the first query on by_run even if an account has years of data.
    // Older profiles have no projections. Use only immutable identity fields
    // in that case, never today's status, tool tail, costs or task revision.
    let mut q=tx.0.prepare_cached(
        "WITH recent AS MATERIALIZED (
            SELECT seq,collection,id,status,at,event FROM events
            WHERE run=?1 AND seq<?2 ORDER BY seq DESC LIMIT ?3
        )
        SELECT e.seq,e.collection,e.id,e.status,e.at,
        CASE WHEN e.event='put' AND r.id IS NOT NULL AND e.collection IN
            ('runs','tasks','attempts','activity','checkpoints','inbox','reviews','evidence')
        THEN COALESCE(m.body, json_object(
            'branch',json_extract(r.body,'$.branch'),
            'task',json_extract(r.body,'$.task'),
            'attempt',CASE WHEN e.collection='activity' THEN json_extract(r.body,'$.attempt') END,
            'label',CASE WHEN e.collection='activity' AND json_extract(r.body,'$.measuredCommand') IS NOT 1
                THEN substr(json_extract(r.body,'$.label'),1,80) END,
            'check',CASE WHEN e.collection='evidence' THEN json_extract(r.body,'$.kind') END,
            'revision',CASE WHEN e.collection IN ('attempts','checkpoints','evidence','activity') THEN json_extract(r.body,'$.revision') END
        )) END
        FROM recent e
        LEFT JOIN records m ON m.collection='eventHistory' AND m.id=CAST(e.seq % ?6 AS TEXT)
           AND m.project=?4 AND m.chat=?5 AND json_extract(m.body,'$.seq')=e.seq
           AND json_extract(m.body,'$.source')=e.id AND json_extract(m.body,'$.run')=?1
        LEFT JOIN records r ON r.collection=e.collection AND r.id=e.id
           AND r.project=?4 AND r.chat=?5
           AND (e.collection='runs' OR m.id IS NOT NULL OR json_extract(r.body,'$.run')=?1)
        ORDER BY e.seq DESC")?;
    let mut rows = q.query(params![
        run,
        before.unwrap_or(i64::MAX),
        SCAN as i64 + 1,
        project,
        chat,
        SLOTS
    ])?;
    let mut events = Vec::with_capacity(limit);
    let mut cursor = None;
    let mut scanned = 0;
    let mut last = 0;
    while let Some(row) = rows.next()? {
        if scanned == SCAN {
            cursor = Some(last);
            break;
        }
        let seq = row.get::<_, i64>(0)?;
        scanned += 1;
        last = seq;
        let Some(info) = row.get::<_, Option<Value>>(5)? else {
            continue;
        };
        let collection = row.get::<_, String>(1)?;
        let key = row.get::<_, String>(2)?;
        let status = row.get::<_, String>(3)?;
        let at = row.get::<_, i64>(4)?;
        let Some((kind, label, status)) = label(&collection, &status, &info) else {
            continue;
        };
        if valid_id(&key).is_err() || info["branch"].is_string() && info["branch"] != branch {
            continue;
        }
        let actor = if collection == "tasks" {
            key.as_str()
        } else {
            s(&info, "task")
        };
        if task.is_some_and(|filter| filter != actor) {
            continue;
        }
        if (!actor.is_empty() && (valid_id(actor).is_err() || !access.task(actor)?))
            || (collection == "attempts" && actor.is_empty())
        {
            continue;
        }
        if events.len() == limit {
            cursor = events.last().map(|event| n(event, "seq"));
            break;
        }
        let mut out = json!({"seq":seq,"at":at,"kind":kind,"id":key,"label":label,"status":status});
        if !actor.is_empty() {
            out["task"] = json!(actor);
            let attempt = if collection == "attempts" {
                key.as_str()
            } else {
                s(&info, "attempt")
            };
            if valid_id(attempt).is_ok() && access.attempt(attempt, actor)? {
                out["attempt"] = json!(attempt);
            } else if collection == "attempts" {
                continue;
            }
        }
        if let Some(revision) = number(&info, "revision") {
            out["revision"] = revision;
        }
        match s(&info, "sample") {
            "command" => {
                out["tool"] = json!(tool(s(&info, "tool")));
                if let Some(ms) = number(&info, "ms") {
                    out["ms"] = ms;
                }
                for field in ["failed", "repeated"] {
                    if info[field].is_boolean() {
                        out[field] = info[field].clone();
                    }
                }
            }
            "usage" => {
                if let Some(tokens) = number(&info, "tokens") {
                    out["tokens"] = tokens;
                }
            }
            "load" => {
                for &field in LOAD {
                    if let Some(value) = number(&info["load"], field) {
                        out[field] = value;
                    }
                }
            }
            _ => (),
        }
        events.push(out);
    }
    Ok(
        json!({"project":project,"chat":chat,"branch":branch,"run":run,"before":cursor,"events":events}),
    )
}
