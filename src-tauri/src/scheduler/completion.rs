use super::*;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

// Keep the provider result (including its typed error) until the transaction
// commits. Retrying a save must never execute the work or its effects again.
pub(super) type Outcome = Result<Value, Arc<anyhow::Error>>;
pub(crate) struct Pending {
    job: Job,
    output: Outcome,
    next: Instant,
    failures: u32,
}

const NOTICE: &str = "Saving a finished worker. The result is retained. Check free space and workspace access if this continues.";

impl Harness {
    pub(super) fn finish(&self, j: &Job, result: Result<Value>) -> Result<()> {
        let result = result.map_err(Arc::new);
        let error = match self.persist_completion(j, &result) {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        // Record the pending outcome before any further database access.
        {
            let mut pending = self.0.completions.lock().unwrap_or_else(|e| e.into_inner());
            if !pending
                .iter()
                .any(|p| p.job.attempt["id"] == j.attempt["id"])
            {
                pending.push(Pending {
                    job: j.clone(),
                    output: result,
                    next: Instant::now(),
                    failures: 0,
                });
            }
        }
        let _ = self.completion_notice(j);
        Err(error)
    }

    fn completion_notice(&self, j: &Job) -> Result<()> {
        self.write(|tx| {
            let mut task = tx.get("tasks", s(&j.task, "id"))?;
            if task["attempt"] != j.attempt["id"]
                || task["status"] != "working"
                || task["reason"] == NOTICE
            {
                return Ok(());
            }
            task["reason"] = json!(NOTICE);
            let mut run = tx.get("runs", s(&j.run, "id"))?;
            run["reason"] = json!(NOTICE);
            tx.put("tasks", &task)?;
            tx.put("runs", &run)?;
            tx.audit(&task, "Worker result pending", NOTICE)
        })
    }

    // A row-specific fault may outlive the normal retry window even though
    // the rest of SQLite is writable. Store a durable, manual hold instead of
    // keeping that worker's reservation indefinitely. If a transfer started,
    // its journal and result must be reconciled, never demoted to new work.
    fn park_completion(&self, item: &Pending) -> Result<()> {
        let j = &item.job;
        self.write(|tx|{
            let mut task=j.check(tx)?;
            let mut run=tx.get("runs",s(&j.run,"id"))?;
            let mut attempt=tx.get("attempts",s(&j.attempt,"id"))?;
            ensure!(attempt["status"]=="working"&&!yes(&task,"committing"),"Result requires reconciliation.");
            ensure!(!tx.scoped("effects",s(&j.project,"id"),Some(s(&j.run,"chat")))?.iter()
                .any(|e|e["task"]==task["id"] && e["revision"]==run["revision"] && e["status"]!="rolled_back"),
                "A transfer needs its receipt.");
            let reason="The result could not be saved as complete. Inspect the retained attempt and workspace storage before selecting Retry.";
            if let Ok(data)=&item.output {
                for key in ["usage","context","cumulative","window","thread","text","patch"]{
                    if !data[key].is_null(){attempt[key]=data[key].clone();}
                }
            }
            attempt["ended"]=json!(now());
            attempt["status"]=json!("blocked");
            attempt["reason"]=json!(reason);
            task["status"]=json!("blocked");
            task["reason"]=json!(reason);
            tx.0.execute("DELETE FROM leases WHERE token=? AND owner=?",params![s(&attempt,"id"),s(&task,"id")])?;
            tx.put("attempts",&attempt)?;
            tx.put("tasks",&task)?;
            queue::aggregate(tx,&mut run)?;
            tx.audit(&task,"Result retained",reason)
        })
    }

    // Called by the supervisor, even when no work is queued. Keep leases
    // through the transaction and check the attempt again on every save.
    pub(super) fn retry_completions(&self, closing: bool) -> Result<()> {
        let now = Instant::now();
        let mut pending = self.0.completions.lock().unwrap_or_else(|e| e.into_inner());
        let mut budget = if closing { usize::MAX } else { 4 };
        pending.retain_mut(|item| {
            if budget == 0 || (!closing && now < item.next) {
                return true;
            }
            budget -= 1;
            if self.persist_completion(&item.job, &item.output).is_ok() {
                return false;
            }
            let _ = self.completion_notice(&item.job);
            item.failures = item.failures.saturating_add(1);
            if item.failures >= 5 && self.park_completion(item).is_ok() {
                return false;
            }
            item.next = now + Duration::from_secs((1u64 << (item.failures - 1).min(5)).min(30));
            true
        });
        ensure!(pending.is_empty(), NOTICE);
        Ok(())
    }
}
