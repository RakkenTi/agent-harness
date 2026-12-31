use super::*;
pub(crate) mod research;
pub(crate) mod review;

fn continuation(tx:&Tx, run:&Value, task:&Value) -> Result<Value> {
    let source = tx.get("attempts",s(task,"apiCheckpoint"))?;
    let choice = serde_json::from_value::<crate::providers::Selection>(task["provider"].clone())?;
    let lane = crate::providers::direct::continuation_lane(&tx.0,&choice)?;
    let tree: crate::integration::WorkerTree = serde_json::from_value(task["worktree"].clone())?;
    ensure!(role(task)=="implementer" && source["directEdit"]==true
        && source["task"]==task["id"] && source["run"]==run["id"]
        && source["project"]==run["project"] && source["ownedPaths"]==task["paths"]
        && source["status"]!="working" && tree.paths==paths(task) && task["tree"]==json!(tree.path)
        && run["base"]["sha"] == tree.base.sha && task["merge"].is_null()
        && run["hubSession"].is_null() && run["side"].is_null() && run["background"]!=true
        && crate::storage::known_workspace(tx,tx.1,s(run,"project"),&tree.path)?,
        "The retained edit no longer matches the isolated assignment.");
    let receipt = crate::direct_api::EditScope::checkpoint(&tree)?;
    Ok(json!({"from":source["id"],"previous":source["providerLane"],"lane":lane,
        "permission":run["permission"],"runRevision":run["revision"],"revision":task["revision"],
        "providerRevision":choice.revision,"receipt":receipt}))
}

pub(crate) fn verify_continuation(tx:&Tx,run:&Value,task:&Value,lane:&str)->Result<()> {
    ensure!(task["apiContinuation"]["lane"]==lane && task["apiContinuation"]==continuation(tx,run,task)?,
        "The retained edit or approval changed. Inspect the files and apply one signed-in Astra effort again.");
    Ok(())
}

/// Changing a future model destination must not retry a blocked worker,
/// discard retained output or interrupt peer assignments.
pub(crate) fn set(
    tx: &Tx,
    project: &Value,
    chat: &Value,
    key: &str,
    revision: i64,
    provider: &crate::providers::Selection,
) -> Result<()> {
    valid_id(key)?;
    let mut task = tx.get("tasks", key)?;
    ensure!(
        task["project"] == project["id"]
            && task["chat"] == chat["id"]
            && task["branch"] == chat["branch"]
            && task["revision"] == revision
            && !yes(chat, "archived"),
        "Worker changed. Refresh its provider settings."
    );
    ensure!(
        matches!(
            role(&task),
            "implementer"
                | "assistant"
                | "researcher"
                | "advisor"
                | "planner"
                | "lead"
                | "teamLead"
                | "critic"
        ),
        "This task does not support provider routing."
    );
    ensure!(
        matches!(
            s(&task, "status"),
            "queued" | "paused" | "blocked" | "interrupted" | "cancelled"
        ) && !yes(&task, "committing")
            && task["retryCollection"].is_null()
            && !tx.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM leases WHERE owner=?)",
                [key],
                |r| r.get::<_, bool>(0)
            )?,
        "Only an inactive model worker can change provider."
    );
    let run = tx.get("runs", s(&task, "run"))?;
    ensure!(
        run["project"] == project["id"]
            && run["chat"] == chat["id"]
            && run["branch"] == chat["branch"]
            && run["permission"] == project["permission"]
            && run["hubSession"].is_null()
            && run["commit"].is_null()
            && run["side"].is_null(),
        "This run is out of scope, its permission changed or it already committed."
    );
    require_worker(tx, project, &run, &task)?;
    provider.require_current(&tx.0)?;
    let next = json!(provider);
    let retained = task["apiCheckpoint"].is_string();
    if task["provider"] == next && !retained {
        return Ok(());
    }
    task["provider"] = next;
    task["researchReceipt"] = Value::Null;
    // The plan and file ownership are unchanged. Advancing the run's
    // revision would invalidate a peer's in-flight verification.
    if task["briefRevision"] == revision && n(&task, "attempts") == 0 {
        task["briefRevision"] = json!(revision + 1);
    }
    task["revision"] = json!(revision + 1);
    if retained {
        task["apiContinuation"] = continuation(tx,&run,&task)?;
    }
    tx.put("tasks", &task)?;
    checkpoint(tx, &run)?;
    tx.audit(
        &json!({"project":project["id"],"chat":chat["id"],"run":run["id"],"task":key}),
        "Worker provider",
        if retained { "Approved one signed-in Astra route for the retained checkout. Resume separately." }
        else { "Provider preference changed for the next attempt." },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Harness, providers};

    #[test]
    fn draft_to_task_preserves_selection_stale_choices_stop_and_active_tasks_reject_changes()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let h = Harness::open(dir.path())?;
        let p = h.snapshot()?["projects"][0]["id"].clone();
        let apply = |expected: i64, action: Value| {
            h.apply(serde_json::from_value(json!({
            "id":id(),"project":p,"chat":"provider-chat","branch":"branch","expected":expected,"action":action
        }))?)
        };
        let selection = json!({"revision":1,"team":"dev"});
        let options = json!({"provider":selection,"mode":"solo","access":"read","route":"queue"});
        let draft = |stamp: i64| {
            apply(
                0,
                json!({"kind":"draft","text":"Read this","selection":[0,0],
            "attachments":[],"stamp":stamp,"options":options}),
            )
        };
        let send = || {
            apply(
                0,
                json!({"kind":"send","text":"Read this","options":options}),
            )
        };
        draft(1)?;
        assert!(send().is_err());
        h.write(|tx| {
            assert_eq!(
                tx.get("drafts", "provider-chat")?["options"]["provider"],
                selection
            );
            let mut policy = providers::settings(&tx.0, json!({"op":"get"}))?["policy"].clone();
            policy["enabled"] = json!(true);
            policy["teams"] = json!([{"id":"dev","name":"Dev","workers":[],"roles":[]}]);
            providers::settings(&tx.0, json!({"op":"save","expected":0,"policy":policy}))?;
            Ok(())
        })?;
        drop(h);
        let h = Harness::open(dir.path())?;
        let apply = |expected: i64, action: Value| {
            h.apply(serde_json::from_value(json!({
            "id":id(),"project":p,"chat":"provider-chat","branch":"branch","expected":expected,"action":action
        }))?)
        };
        let receipt = apply(
            0,
            json!({"kind":"send","text":"Read this","options":options}),
        )?;
        let task = h.write(|tx| {
            let run = tx.get("runs", s(&receipt, "run"))?;
            assert_eq!(run["options"]["provider"], selection);
            Ok(for_run(tx, &run)?[0]["id"].clone())
        })?;
        let update = |revision: i64, provider: Value| {
            apply(
                1,
                json!({"kind":"setProvider","task":task,"revision":revision,"provider":provider}),
            )
        };
        let next = json!({"revision":1,"order":["native"]});
        assert!(update(1, json!({"revision":2,"order":["native"]})).is_err());
        assert!(update(1, json!({"revision":1,"order":["fake"]})).is_err());
        assert!(update(1, json!({"revision":1,"team":"missing"})).is_err());
        assert!(update(1, json!({"revision":1,"allowPrivate":["native"]})).is_err());
        update(1, next.clone())?;
        assert!(update(1, selection.clone()).is_err());
        let key = task.as_str().unwrap();
        h.write(|tx| {
            let t = tx.get("tasks", key)?;
            assert_eq!(t["revision"], 2);
            assert_eq!(t["provider"], next);
            assert_eq!(t["status"], "queued");
            let run = tx.get("runs", s(&t, "run"))?;
            assert_eq!(run["revision"], 1);
            assert_eq!(run["options"]["provider"], selection);
            let j = providers::job(&tx.0, "new-attempt", &run, &t, vec!["text".into()])?.unwrap();
            assert_eq!(j.team, None);
            assert_eq!(j.order, Some(vec!["native".to_string()]));
            tx.0.execute("INSERT INTO leases VALUES ('fixture',?,'token',1)", [key])?;
            Ok(())
        })?;
        assert!(update(2, selection.clone()).is_err());
        h.write(|tx| {
            tx.0.execute("DELETE FROM leases WHERE owner=?", [key])?;
            Ok(())
        })?;
        for status in [
            "working",
            "verifying",
            "redirecting",
            "pausing",
            "stopping",
            "completed",
            "blocked",
        ] {
            h.write(|tx| {
                let mut t = tx.get("tasks", key)?;
                t["status"] = json!(status);
                tx.put("tasks", &t)
            })?;
            if status == "blocked" {
                update(2, selection.clone())?;
                h.write(|tx| {
                    assert_eq!(tx.get("tasks", key)?["status"], "blocked");
                    Ok(())
                })?;
            } else {
                assert!(update(2, selection.clone()).is_err());
            }
        }
        Ok(())
    }
}
