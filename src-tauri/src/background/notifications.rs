//! Status transitions only. Worker text and provider details stay out of alerts.
use super::*;

fn category(task: &Value) -> Option<&'static str> {
    match s(task, "status") {
        "interrupted" => Some("decision"),
        "queued" | "paused"
            if matches!(s(&task["usageWait"], "kind"), "subscription" | "credits") =>
        {
            Some("limit")
        }
        _ => None,
    }
}

pub(super) fn routes_pending(tx: &Tx, run: &Value) -> Result<bool> {
    Ok(yes(&run["options"], "reviewRoutes")
        && yes(run, "editing")
        && run["commit"].is_null()
        && !matches!(s(run, "status"), "completed" | "cancelled" | "stopping" | "ready_to_test")
        && crate::plan::for_run(tx, run)?.iter().any(|t| {
            yes(t, "routeReview") && t["status"] == "paused"
                && t["branch"] == run["branch"] && n(t, "attempts") == 0
        }))
}

pub(super) fn current(tx: &Tx, row: &Value) -> Result<bool> {
    let Some(run) = tx.find("runs", s(row, "run"))? else {
        return Ok(false);
    };
    if run["revision"] != row["revision"]
        || run["project"] != row["project"]
        || run["chat"] != row["chat"]
        || (!row["branch"].is_null() && row["branch"] != run["branch"])
    {
        return Ok(false);
    }
    Ok(match s(row, "kind") {
        "milestone" => run["status"] == "completed",
        "ready" => run["status"] == "ready_to_test",
        "routes" => routes_pending(tx, &run)?,
        "blocked" => run["status"] == "blocked",
        "decision" | "limit" => {
            let Some(task) = tx.find("tasks", s(row, "task"))? else {
                return Ok(false);
            };
            category(&task) == Some(s(row, "kind"))
                && task["run"] == run["id"]
                && task["project"] == run["project"]
                && task["chat"] == run["chat"]
                && (task["branch"].is_null() || task["branch"] == run["branch"])
                && task["revision"] == row["taskRevision"]
                && task["attempts"] == row["attempts"]
                && task["usageWait"]["since"] == row["since"]
                && !matches!(
                    s(&run, "status"),
                    "completed" | "cancelled" | "ready_to_test"
                )
        }
        _ => false,
    })
}

pub(crate) fn worker(tx: &Tx, task: &Value) -> Result<()> {
    let Some(kind) = category(task) else {
        return Ok(());
    };
    let Some(settings) = tx.find("settings", "global")? else {
        return Ok(());
    };
    if !yes(&settings, "notify")
        || !Environment::load(&settings)
            .alerts
            .iter()
            .any(|k| k == kind)
    {
        return Ok(());
    }
    let Some(run) = tx.find("runs", s(task, "run"))? else {
        return Ok(());
    };
    if task["project"] != run["project"] || task["chat"] != run["chat"]
        || (!task["branch"].is_null() && task["branch"] != run["branch"]) {
        return Ok(());
    }
    let since = &task["usageWait"]["since"];
    let key = hash(serde_json::to_vec(&json!([
        kind,
        run["id"],
        run["revision"],
        task["id"],
        task["revision"],
        task["attempts"],
        since
    ]))?);
    if tx.find("notifications", &key)?.is_none() {
        tx.put(
            "notifications",
            &json!({
                "id":key, "kind":kind, "project":run["project"], "chat":run["chat"], "branch":run["branch"],
                "run":run["id"], "revision":run["revision"], "task":task["id"],
                "taskRevision":task["revision"], "attempts":task["attempts"], "since":since,
                "at":now(), "status":"pending"
            }),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_deduplicates_live_holds_and_interruptions_and_drops_resolved_rows() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let h = Harness::open(dir.path())?;
        h.write(|tx| {
            let mut g = tx.get("settings", "global")?;
            let r = json!({"id":"run","project":"private-project","chat":"private-chat","revision":2,
                           "status":"working","objective":"private-text"});
            tx.put("runs", &r)?;
            let mut held = json!({"id":"held","project":"private-project","chat":"private-chat","run":"run",
                "revision":1,"attempts":2,"status":"queued","reason":"private-reason",
                "usageWait":{"kind":"credits","since":100,"automatic":true}});
            tx.put("tasks", &held)?;
            assert!(tx.list("notifications")?.is_empty());
            g["environment"] = json!({"alerts":["limit","decision","ready"],"quiet":true,"start":100,"end":200});
            assert!(limits::validate("environment", &g["environment"], true)?);
            g["notify"] = json!(false);
            tx.put("settings", &g)?;
            held["status"] = json!("paused");
            tx.put("tasks", &held)?;
            assert!(tx.list("notifications")?.is_empty());
            g["notify"] = json!(true);
            tx.put("settings", &g)?;
            held["status"] = json!("queued");
            let mut foreign = held.clone();
            foreign["id"] = json!("different-branch");
            foreign["branch"] = json!("other");
            tx.put("tasks", &foreign)?;
            assert!(tx.list("notifications")?.is_empty());
            tx.put("tasks", &held)?;
            held["usageWait"]["resetAt"] = json!(999999);
            tx.put("tasks", &held)?;
            let mut interrupted = held.clone();
            interrupted["id"] = json!("other");
            interrupted["usageWait"] = Value::Null;
            interrupted["status"] = json!("interrupted");
            tx.put("tasks", &interrupted)?;
            let mut resolved = held.clone();
            resolved["id"] = json!("resolved");
            resolved["usageWait"]["kind"] = json!("subscription");
            tx.put("tasks", &resolved)?;
            assert_eq!(tx.list("notifications")?.len(), 3);
            let mut sample = Sample { at: now()+10000, minute: 101, ..Default::default() };
            assert!(alerts(tx, &sample)?.is_none());
            resolved["status"] = json!("working");
            tx.put("tasks", &resolved)?;
            sample.minute = 200;
            let batch = alerts(tx, &sample)?.unwrap();
            assert_eq!(batch["counts"]["limit"], 1);
            assert_eq!(batch["counts"]["decision"], 1);
            assert!(!batch.to_string().contains("private-"));
            assert!(alerts(tx, &sample)?.is_none());
            assert_eq!(tx.list("notifications")?.iter().filter(|n| n["status"]=="superseded").count(), 1);
            assert!(tx.list("attempts")?.is_empty());
            Ok(())
        })
    }
}
