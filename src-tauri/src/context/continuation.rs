use crate::{codex, store::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

// Assistant replies and manual compaction share a continuation. Specialist
// workers always have a different identity, even within one conversation.
pub(crate) fn scope(
    tx: &Tx,
    project: &Value,
    task: &Value,
    run: &Value,
    mode: &Value,
) -> Result<String> {
    let role = crate::plan::role(task);
    let kind = if matches!(role, "assistant" | "compact") {
        "main"
    } else {
        s(task, "worker")
    };
    Ok(hash(serde_json::to_vec(&json!([
        project["id"],
        task["chat"],
        task["branch"],
        project["permission"],
        run["pluginPin"],
        crate::connector::reader_scope(tx, project, task)?,
        run["sessionReads"],
        kind,
        role == "implementer",
        codex::MODEL,
        mode
    ]))?))
}

pub(crate) fn for_compaction(tx: &Tx, task: &Value, run: &Value) -> Result<Value> {
    let project = tx.get("projects", s(task, "project"))?;
    let previous = tx
        .scoped("attempts", s(task, "project"), Some(s(task, "chat")))?
        .into_iter()
        .rev()
        .find(|a| {
            a["branch"] == task["branch"]
                && a["status"] == "completed"
                && matches!(s(a, "role"), "assistant" | "compact")
        })
        .context("Send a read-only solo message on this branch before compacting.")?;
    let mode = &previous["resolvedMode"];
    let packet = super::continuity(tx, task, run)?;
    ensure!(
        matches!(mode.as_str(), Some("standard" | "persistent"))
            && previous["scope"] == scope(tx, &project, task, run, mode)?
            && previous["runtimeModel"] == codex::MODEL
            && previous["runtimeSandbox"] == "read-only"
            && previous["continuityValid"] != false
            && codex::Continuation::recorded(&previous).is_some()
            && super::covers_history(&previous, &packet)
            && super::valid_for(tx, &previous, &packet)?,
        "This branch no longer has a matching conversation thread. Send a read-only solo message to rebuild its context."
    );
    Ok(previous)
}

pub(crate) fn recheck(tx: &Tx, task: &Value, run: &Value) -> Result<()> {
    if task["role"] == "compact" {
        let prior = for_compaction(tx, task, run)?;
        ensure!(
            task["compactFrom"] == prior["id"] && task["resolvedMode"] == prior["resolvedMode"],
            "The conversation changed. Recheck this branch before compacting."
        );
    }
    Ok(())
}

#[cfg(test)]
mod continuation_tests {
    use super::*;
    #[test]
    fn regression_compaction_needs_a_main_attempt_on_the_current_branch() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let h = crate::Harness::open(folder.path())?;
        let project = h.snapshot()?["projects"][0]["id"].clone();
        for (i, (role, branch)) in [
            ("planner", "current"),
            ("researcher", "current"),
            ("lead", "current"),
            ("assistant", "fork"),
            ("assistant", "current"),
        ]
        .into_iter()
        .enumerate()
        {
            let chat = format!("story-{i}");
            let branch = format!("{branch}-{i}");
            h.write(|tx|tx.put("attempts",&json!({"id":id(),"project":project,"chat":chat,"branch":branch,"status":"completed","role":role,"thread":id(),"at":now()})))?;
            let request = serde_json::from_value(
                json!({"id":id(),"project":project,"chat":chat,"branch":format!("current-{i}"),"expected":0,"action":{"kind":"send","text":"/compact"}}),
            )?;
            assert!(
                h.apply(request).is_err(),
                "Unrelated attempt {role} enabled compaction"
            );
        }
        let state = h.snapshot()?;
        for kind in ["runs", "tasks", "messages"] {
            assert!(state[kind].as_array().unwrap().is_empty());
        }
        Ok(())
    }
}
