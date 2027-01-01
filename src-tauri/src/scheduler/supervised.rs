//! A link is valid for one read-only request or one locally scoped edit pipeline.
//! A stored link never confers a lease and cannot restart a prior assignment.
use super::*;
use crate::hub::{Link, supervisor};
use std::sync::{Arc, LazyLock, atomic::AtomicBool};
pub(super) mod edit;

static SESSION: LazyLock<String> = LazyLock::new(id);
const RESET: &str = "This Hub request needs a fresh claim and local review. Start a new request.";
fn link(run: &Value) -> Result<Option<Link>> {
    let raw = &run["options"]["hub"];
    if raw.is_null() && run["hubSession"].is_null() {
        return Ok(None);
    }
    ensure!(run["hubSession"] == *SESSION && !raw.is_null(), RESET);
    Ok(Some(serde_json::from_value(raw.clone()).context(RESET)?))
}

pub(crate) fn bind_hub(tx: &Tx, key: &str) -> Result<()> {
    let mut run = tx.get("runs", key)?;
    let tasks = plan::for_run(tx, &run)?;
    if !run["options"]["hub"]["edit"].is_null() {
        return edit::bind(tx,&mut run,&tasks);
    }
    ensure!(
        tasks.len() == 1 && run["waitRun"].is_null() && run["hubSession"].is_null(),
        "A Hub request needs a free conversation and one read-only worker."
    );
    run["hubSession"] = json!(*SESSION);
    run["hubTask"] = tasks[0]["id"].clone();
    eligible(tx, &run, &tasks[0])?;
    tx.put("runs", &run)
}
pub(super) fn eligible(tx: &Tx, run: &Value, task: &Value) -> Result<()> {
    let Some(link) = link(run)? else {
        return Ok(());
    };
    if link.edit.is_some() {
        return edit::eligible(tx,run,task,&link);
    }
    ensure!(
        run["hubTask"] == task["id"]
            && run["options"]["access"] == "read"
            && !yes(run, "editing")
            && n(run, "revision") == 1
            && n(task, "attempts") == 0
            && n(task, "revision") == 1
            && plan::role(task) == "assistant"
            && task["objective"] == run["objective"],
        RESET
    );
    link.require(tx.1)
}
pub(super) fn check(tx: &Tx, j: &Job) -> Result<()> {
    if let Some(link) = link(&j.run)? {
        supervisor::check_running(&link.work, link.fence, tx.1)?;
    }
    Ok(())
}
impl Harness {
    pub(super) fn perform_supervised(&self, j: &Job) -> Result<Value> {
        let Some(link) = link(&j.run)? else {
            return self.perform(j);
        };
        if link.edit.is_some() {
            return edit::perform(self,j,&link,supervisor::start,|job|self.perform(job));
        }
        self.run_assignment(j, link, |job| self.perform(job), supervisor::start)
    }

    fn run_assignment(
        &self,
        j: &Job,
        link: Link,
        perform: impl FnOnce(&Job) -> Result<Value>,
        start: impl FnOnce(
            &std::path::Path,
            &str,
            u64,
            Arc<AtomicBool>,
        ) -> Result<supervisor::Assignment>,
    ) -> Result<Value> {
        let stop = Arc::new(AtomicBool::new(false));
        let assignment = start(self.profile(), &link.work, link.fence, stop.clone())?;
        assignment.check()?;
        let result = perform(j);
        let (tokens, active) = self.write(|tx| {
            let a = tx.get("attempts", s(&j.attempt, "id"))?;
            Ok((a["usage"]["total_tokens"].as_u64(), j.check(tx).is_ok()))
        })?;
        if let Some(total) = tokens {
            assignment.tokens(total)?;
        }
        let outcome = if !active || stop.load(Ordering::Acquire) {
            supervisor::Outcome::Stopped
        } else if result.as_ref().is_ok_and(|data| blocked::text(s(data, "text")).is_ok()) {
            supervisor::Outcome::Review
        } else {
            supervisor::Outcome::Failed
        };
        // Do not expose an answer on a failed, stale or interrupted handoff.
        assignment.finish(outcome)?;
        ensure!(outcome != supervisor::Outcome::Stopped, RESET);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_restart_or_missing_link_cannot_turn_held_work_into_an_ordinary_job() {
        for run in [
            json!({"hubSession":"old","options":{"hub":{"work":"item","fence":1}}}),
            json!({"options":{"hub":{"work":"item","fence":1}}}),
            json!({"hubSession":*SESSION}),
        ] {
            assert!(link(&run).is_err());
        }
        assert!(link(&json!({"options":{}})).unwrap().is_none());
    }
}

#[cfg(test)]
#[test]
fn desktop_claim_is_consumed_once_and_rejects_unapproved_or_broader_work() -> Result<()> {
    check_handoff("Local-only answer", "completed", "review")?;
    check_handoff("BLOCKED: Connection unavailable.", "blocked", "failed")
}

#[cfg(test)]
fn check_handoff(reply: &str, expected_status: &str, expected_event: &str) -> Result<()> {
    use crate::{Request, hub::supervisor::fixture};
    let dir = tempfile::tempdir()?;
    let h = Harness::open(&dir.path().join("test"))?;
    let project = h.snapshot()?["projects"][0].clone();
    let work = uuid::Uuid::new_v4().simple().to_string();
    let marker = json!({"work":work,"fence":3});
    let message = |mode: &str, access: &str| -> Result<Request> {
        Ok(serde_json::from_value(
            json!({"id":"local","chat":"test","branch":"branch",
            "expected":0,"project":project["id"],"action":{"kind":"send","text":"Describe this project.",
            "options":{"mode":mode,"access":access,"route":"queue","permission":project["permission"],"hub":marker}}}),
        )?)
    };
    assert!(h.apply_checked(message("solo", "read")?, true).is_err());
    fixture::grant(h.profile(), &work);
    assert!(h.apply_checked(message("solo", "read")?, false).is_err());
    assert!(h.apply_checked(message("swarm", "read")?, true).is_err());
    assert!(h.apply_checked(message("solo", "write")?, true).is_err());
    let receipt = h.apply_checked(message("solo", "read")?, true)?;
    let job = h
        .write(|tx| queue::claim(tx, 0))?
        .context("No assigned task")?;
    assert_eq!(job.run["id"], receipt["run"]);
    assert_eq!(job.run["options"]["hub"], marker);
    assert!(h.write(|tx| job.check(tx)).is_err());
    let (send, read) = std::sync::mpsc::channel();
    let output = h.run_assignment(
        &job,
        link(&job.run)?.unwrap(),
        |j| {
            h.progress(j, Progress::Poll)?;
            assert!(h.write(|tx| eligible(tx, &j.run, &j.task)).is_err());
            Ok(json!({"text":reply}))
        },
        |root, key, fence, stop| fixture::start(root, key, fence, stop, send),
    )?;
    assert_eq!(output["text"], reply);
    h.finish(&job, Ok(output))?;
    assert_eq!(
        h.write(|tx| tx.get("runs", s(&job.run, "id")))?["status"],
        expected_status
    );
    assert_eq!(
        read.recv_timeout(std::time::Duration::from_secs(1))?,
        expected_event
    );
    assert!(!crate::hub::lease_valid(h.profile(), &work, 3));
    assert!(h.perform_supervised(&job).is_err());
    Ok(())
}
