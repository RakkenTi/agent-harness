//! A quoted conversation carries its source links even when copied through a
//! local chat or fork. The stored identifiers describe requirements, never grants.
use super::{identity, linked};
use crate::{
    policy::{Operation, Policy},
    store::*,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const CHANGED: &str = "A referenced project changed access. Review the project and retry, or start a new chat without that reference.";

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd, serde::Serialize, serde::Deserialize)]
struct Origin {
    from: String,
    project: String,
    chat: String,
}

type Origins = BTreeSet<Origin>;

fn inherit(set: &mut Origins, local: &str, row: &Value) -> Result<()> {
    if row["sessionOrigins"].is_null() {
        return Ok(());
    }
    let origins: Origins =
        serde_json::from_value(row["sessionOrigins"].clone()).context(CHANGED)?;
    for origin in origins {
        // C quoting A's answer about B needs C -> B as well as the
        // original A -> B. Revoking either link invalidates the copy.
        if origin.project != local && origin.from != local {
            set.insert(Origin {
                from: local.into(),
                ..origin.clone()
            });
        }
        set.insert(origin);
    }
    Ok(())
}

fn sources(tx: &Tx, run: &Value) -> Result<Origins> {
    let mut reads = Origins::new();
    let local = s(run, "project");
    let chat = s(run, "chat");
    if local.is_empty() || chat.is_empty() {
        return Ok(reads);
    }
    let messages = tx.scoped("messages", local, Some(chat))?;
    for message in messages.iter().filter(|m| {
        m["branch"] == run["branch"]
            && (m["run"] == run["id"] || n(m, "revision") <= n(run, "turn"))
    }) {
        inherit(&mut reads, local, message)?;
        for chip in message["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v["type"] == "session")
        {
            ensure!(chip["sessionSeal"] == seal(chip)?, "{CHANGED}");
            if chip["project"] != local {
                reads.insert(Origin {
                    from: local.into(),
                    project: s(chip, "project").into(),
                    chat: s(chip, "id").into(),
                });
            }
            inherit(&mut reads, local, chip)?;
        }
    }
    Ok(reads)
}

// Keep the application's existing text snapshot while binding the provenance
// to the exact saved excerpt and source, including an empty dependency list.
fn seal(chip: &Value) -> Result<String> {
    Ok(hash(serde_json::to_vec(&json!([
        chip["project"],
        chip["id"],
        chip["label"],
        chip["preview"],
        chip["connectorSource"],
        chip["sessionOrigins"]
    ]))?))
}

pub(super) fn excerpt(tx: &Tx, local: &str, chip: &mut Value, messages: &[&Value]) -> Result<()> {
    let mut origins = Origins::new();
    for message in messages {
        inherit(&mut origins, local, message)?;
    }
    for origin in &origins {
        current(tx, origin)?;
    }
    chip["sessionOrigins"] = json!(origins);
    chip["sessionSeal"] = json!(seal(chip)?);
    Ok(())
}

/// Replies, review-derived decisions and their forks must retain each edge.
/// A retry always binds fresh permission versions from these identifiers.
pub(crate) fn derive(run: &Value, row: &mut Value) -> Result<()> {
    let mut origins: Origins = if row["sessionOrigins"].is_null() {
        Origins::new()
    } else {
        serde_json::from_value(row["sessionOrigins"].clone())?
    };
    for read in run["sessionReads"].as_array().into_iter().flatten() {
        origins.insert(serde_json::from_value(read.clone()).context(CHANGED)?);
    }
    if !origins.is_empty() {
        row["sessionOrigins"] = json!(origins);
    }
    Ok(())
}

// A path match alone cannot import a decision from an unrelated conversation.
pub(crate) fn covered(run: &Value, row: &Value) -> bool {
    row["sessionOrigins"].is_null()
        || row["sessionOrigins"].as_array().is_some_and(|origins| {
            origins.iter().all(|edge| {
                run["sessionReads"].as_array().is_some_and(|reads| {
                    reads.iter().any(|read| {
                        read["project"] == edge["project"]
                            && read["chat"] == edge["chat"]
                            && read["from"] == edge["from"]
                    })
                })
            })
        })
}

fn current(tx: &Tx, origin: &Origin) -> Result<Value> {
    let Origin {
        from,
        project,
        chat,
    } = origin;
    ensure!(
        !from.is_empty() && !project.is_empty() && !chat.is_empty() && linked(tx, from, project)?,
        "Project link revoked. Reconnect the referenced project or start a new chat."
    );
    let p = tx.get("projects", project)?;
    Policy::load(tx, &p, None)?.require(Operation::Read, true)?;
    let _held = identity::pin(&p)?;
    ensure!(
        tx.get("chats", chat)?["project"] == *project,
        "Referenced chat is no longer in its original project."
    );
    let mut grant = json!(origin);
    grant["permission"] = p["permission"].clone();
    Ok(grant)
}

fn bindings(tx: &Tx, run: &Value) -> Result<Vec<Value>> {
    sources(tx, run)?
        .iter()
        .map(|origin| current(tx, origin))
        .collect()
}

/// Bind only when accepting a request or explicitly retrying it. In particular,
/// a quick block followed by an unblock cannot revive the old queued attempt.
pub(crate) fn bind(tx: &Tx, run: &mut Value) -> Result<bool> {
    let granted = Value::Array(bindings(tx, run)?);
    let changed = !run["sessionReads"].is_null() && run["sessionReads"] != granted;
    run["sessionReads"] = granted;
    Ok(changed)
}

pub(crate) fn uses(tx: &Tx, run: &Value, source: &str) -> Result<bool> {
    if let Some(reads) = run["sessionReads"].as_array() {
        return Ok(reads.iter().any(|r| r["project"] == source));
    }
    Ok(sources(tx, run)?.iter().any(|o| o.project == source))
}

pub(crate) fn require(tx: &Tx, run: &Value) -> Result<()> {
    let Some(reads) = run["sessionReads"].as_array() else {
        // Unversioned work cannot use a previous worker's source permissions.
        ensure!(
            run["sessionReads"].is_null() && sources(tx, run)?.is_empty(),
            "{CHANGED}"
        );
        return Ok(());
    };
    for read in reads {
        let origin: Origin = serde_json::from_value(read.clone()).context(CHANGED)?;
        let actual = current(tx, &origin)?;
        ensure!(actual == *read, "{CHANGED}");
    }
    Ok(())
}

/// Verify the persisted message and its exact authorized reference set again
/// just before converting a stored excerpt to worker input.
pub(crate) fn check_prompt(tx: &Tx, run: &Value) -> Result<()> {
    let reads = bindings(tx, run)?;
    ensure!(
        (reads.is_empty() && run["sessionReads"].is_null())
            || run["sessionReads"] == Value::Array(reads),
        "{CHANGED}"
    );
    Ok(())
}

pub(crate) fn check_note(tx: &Tx, local: &str, chip: &Value) -> Result<()> {
    current(
        tx,
        &Origin {
            from: local.into(),
            project: s(chip, "project").into(),
            chat: s(chip, "id").into(),
        },
    )?;
    ensure!(chip["sessionSeal"] == seal(chip)?, "{CHANGED}");
    let mut origins = Origins::new();
    inherit(&mut origins, local, chip)?;
    for origin in &origins {
        current(tx, origin)?;
    }
    ensure!(
        chip["snapshot"] == hash(s(chip, "preview")),
        "The saved chat excerpt changed. Attach the original session again."
    );
    Ok(())
}
