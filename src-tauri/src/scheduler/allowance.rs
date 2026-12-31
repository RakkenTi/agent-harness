//! Usage recovery never marks a worker runnable. It records short-lived
//! evidence for the existing queue to evaluate with ordinary dispatch gates.
use super::*;
use crate::{
    background::limits,
    providers::{self, Availability, Evidence},
};

#[derive(Debug)]
pub(super) struct Wait(pub Value);
impl std::fmt::Display for Wait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            self.0["reason"]
                .as_str()
                .unwrap_or_else(|| message(&self.0)),
        )
    }
}
impl std::error::Error for Wait {}
pub(super) fn message(wait: &Value) -> &'static str {
    if wait["kind"] == "credits" {
        "Waiting for a verified prepaid credit refill."
    } else {
        "Waiting for a verified subscription allowance reset."
    }
}

pub(crate) fn native(tx: &Tx, task: &mut Value, reset: Option<i64>, at: i64) -> Result<()> {
    if !task["usageWait"].is_object() {
        let automatic = providers::recovery::automatic(&tx.0, "subscription")?;
        task["usageWait"] = json!({"kind":"subscription","lane":"native","since":at,"automatic":automatic,"resetAt":reset});
    } else if reset.is_some() && task["usageWait"]["kind"] == "subscription" {
        task["usageWait"]["resetAt"] = json!(reset);
    }
    Ok(())
}

// An account hold before selection can use any approved Astra route. Once
// selected, retain that specific route across a late limit or restart.
pub(super) fn bind_selected(task: &mut Value, attempt: &Value) {
    let lane = s(attempt, "providerLane");
    let wait = &mut task["usageWait"];
    if wait["kind"] == "subscription"
        && (lane == "native" || providers::astra_effort(lane).is_some())
        && matches!(s(attempt, "providerCapability"), "text" | "tools")
    {
        wait["routed"] = json!(true);
        wait["lane"] = json!(lane);
        wait["capability"] = attempt["providerCapability"].clone();
    }
}

pub(super) fn local_candidate(tx: &Tx, task: &Value, run: &Value, reset:Option<i64>) -> Result<bool> {
    if !matches!(plan::role(task), "assistant" | "planner")
        && !(plan::role(task) == "researcher" && yes(&run["options"], "textResearch"))
    {
        return Ok(false);
    }
    let Ok(Some(j)) = providers::job(&tx.0, "local-check", run, task, vec!["text".into()]) else {
        return Ok(false);
    };
    let fresh = reset.is_some() && task["attempts"]==0 && task["usageWait"].is_null()
        && task["worktree"].is_null() && run["side"].is_null() && run["hubSession"].is_null()
        && run["background"]!=true && run["attachments"].as_array().is_none_or(Vec::is_empty)
        && (task["role"]!="researcher" || (task["briefRevision"].is_i64()
            && task["briefRevision"]==task["revision"] && task["objective"]==run["objective"]
            && run["revision"]==1));
    providers::recovery::local_route(&tx.0, &j, fresh)
}

pub(super) fn gate(tx: &Tx, task: &mut Value, run: &Value, muted: bool, at: i64) -> Result<bool> {
    let wait = &task["usageWait"];
    if !wait.is_object() {
        return Ok(true);
    }
    if !yes(wait, "manual") && !providers::recovery::automatic(&tx.0, s(wait, "kind"))? {
        task["status"] = json!("paused");
        task["usageWait"]["automatic"] = json!(false);
        task["reason"] = json!("Automatic recovery is off. Resume when ready to check coverage.");
        tx.put("tasks", task)?;
        queue::aggregate(tx, &mut run.clone())?;
        return Ok(false);
    }
    Ok(!muted && n(wait, "verifiedUntil") > at && n(wait, "checkedAt") <= at)
}

fn pending(tx: &Tx, at: i64) -> Result<Vec<Value>> {
    let mut q = tx.0.prepare_cached(
        "SELECT body FROM records WHERE collection='tasks'
        AND json_extract(body,'$.status')='queued' AND json_type(body,'$.usageWait')='object'
        AND coalesce(json_extract(body,'$.capacityAt'),0)<=?1
        AND coalesce(json_extract(body,'$.usageWait.resetAt'),0)<=?1
        AND coalesce(json_extract(body,'$.usageWait.verifiedUntil'),0)<=?1",
    )?;
    let rows = q
        .query_map([at], |r| r.get::<_, Value>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

// More account reads cannot repair a changed permission, route or assignment.
// Keep the original funding requirement and checkpoint for explicit recovery.
fn review(tx: &Tx, mut task: Value, mut run: Value, reason: &str) -> Result<()> {
    task["status"] = json!("paused");
    task["reason"] = json!(reason);
    task["usageWait"]["automatic"] = json!(false);
    for key in ["verifiedUntil", "verifiedLane", "checkedAt", "manual"] {
        task["usageWait"][key] = Value::Null;
    }
    tx.put("tasks", &task)?;
    queue::aggregate(tx, &mut run)?;
    plan::checkpoint(tx, &run)?;
    tx.audit(&task, "Usage recovery paused", reason)
}

fn active(run: &Value) -> bool {
    matches!(s(run, "status"), "working" | "queued" | "verifying")
        && !run["hubSession"].is_string()
}

// Avoid contacting an account for a stale assignment. Recheck after the
// metadata read too, since its source can change while the CLI is running.
fn current_scope(tx: &Tx, task: &Value, run: &Value) -> Result<Option<Value>> {
    let project = tx.get("projects", s(run, "project"))?;
    let chat = tx.find("chats", s(run, "chat"))?;
    let current = run["permission"].is_i64()
        && project["permission"] == run["permission"]
        && task["project"] == run["project"]
        && task["chat"] == run["chat"]
        && task["branch"] == run["branch"]
        && chat.is_some_and(|c| c["project"] == run["project"]
            && c["branch"] == run["branch"] && !yes(&c, "archived"));
    if !current {
        review(tx, task.clone(), run.clone(),
            "The conversation or project permissions changed during the usage hold. Review access before resuming.")?;
    }
    Ok(current.then_some(project))
}

pub(super) fn subscription_due(tx: &Tx, at: i64) -> Result<bool> {
    let automatic = providers::recovery::automatic(&tx.0, "subscription")?;
    for task in pending(tx, at)? {
        let w = &task["usageWait"];
        let lane = s(w, "lane");
        if w["kind"] == "subscription"
            && (lane == "native" || providers::astra_effort(lane).is_some())
            && (yes(w, "manual") || automatic)
        {
            let run = tx.get("runs", s(&task, "run"))?;
            if active(&run) && current_scope(tx, &task, &run)?.is_some() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(super) fn observe(tx: &Tx, offers: &[Evidence], summary: &Value, at: i64) -> Result<usize> {
    let mut count = 0;
    for mut task in pending(tx, at)? {
        let run = tx.get("runs", s(&task, "run"))?;
        if !active(&run) {
            continue;
        }
        let Some(project) = current_scope(tx, &task, &run)? else {
            continue;
        };
        let wait = &task["usageWait"];
        if !yes(wait, "manual") && !providers::recovery::automatic(&tx.0, s(wait, "kind"))? {
            continue;
        }
        // Reconstruct the next lease's capability and provider selection.
        // A hold can precede routing, when the account limit is observed at
        // queue time, or follow a typed failure on one particular lane.
        let mut pending_task = task.clone();
        pending_task["attempts"] = json!(n(&task, "attempts").saturating_add(1));
        let Ok(job) = routing::request(
            &tx.0,
            &Job {
                task: pending_task,
                run: run.clone(),
                project: project.clone(),
                attempt: json!({"id":"recovery"}),
                settings: Value::Null,
            },
        ) else {
            review(
                tx,
                task,
                run,
                "Provider settings changed during the usage hold. Apply a current worker route and resume to recheck coverage.",
            )?;
            continue;
        };
        if yes(wait, "routed")
            && !job.as_ref().is_some_and(|j| {
                j.capabilities
                    .first()
                    .is_some_and(|c| c == s(wait, "capability"))
            })
        {
            review(
                tx,
                task,
                run,
                "The held route no longer matches this assignment. Review the worker's capabilities before resuming.",
            )?;
            continue;
        }
        if yes(wait, "routed")
            && let Some(j) = job.as_ref()
            && !providers::order(&tx.0, j)?
                .iter()
                .any(|lane| lane == s(wait, "lane"))
        {
            review(
                tx,
                task,
                run,
                "The waiting provider was removed. Restore the original route and resume to recheck its coverage.",
            )?;
            continue;
        }
        let scoped;
        let offers = if wait["lane"] == "native" {
            let Ok(selector) =
                crate::provider_host::native::pending_selector(tx, &task, &run, &project)
            else {
                review(
                    tx,
                    task,
                    run,
                    "The assigned Astra mode cannot be confirmed. Review the worker mode before resuming.",
                )?;
                continue;
            };
            scoped = crate::provider_host::native::bind(offers, &selector);
            scoped.as_slice()
        } else {
            offers
        };
        let candidates = match job.as_ref() {
            Some(j) if !yes(wait, "routed") && wait["lane"] == "native" => {
                providers::order(&tx.0, j)?
                    .into_iter()
                    .filter(|id| id == "native" || providers::astra_effort(id).is_some())
                    .collect()
            }
            _ => vec![s(wait, "lane").to_owned()],
        };
        let mut checked = wait.clone();
        // A revoked proof (for example after route review) needs a new
        // observation even if the account cache has not yet expired.
        if let Some(since) = wait["since"].as_i64() {
            checked["since"] = json!(since.max(n(wait, "lastProbe")));
        }
        let mut verified = None;
        let mut next_reset = None;
        let mut checked_at = 0;
        for lane in candidates {
            checked["lane"] = json!(lane);
            if providers::recovery::verified(&tx.0, &checked, job.as_ref(), offers, at)? {
                verified = offers.iter().find(|e| e.lane == lane);
                break;
            }
            // A new limit window can already be exhausted when the previous
            // one resets. Only a fresh, unambiguous account sample can move
            // the next check. A stale or missing offer changes nothing.
            let mut samples = offers.iter().filter(|e| e.lane == lane);
            if wait["kind"] == "subscription"
                && (lane == "native" || providers::astra_effort(&lane).is_some())
                && let Some(e) = samples.next()
                && samples.next().is_none()
                && e.observed_at == n(summary, "checkedAt")
                && e.observed_at > n(wait, "since").max(n(wait, "lastProbe"))
                && e.observed_at >= n(wait, "resetAt")
                && e.observed_at <= at && at < e.valid_until
            {
                checked_at = e.observed_at;
                if e.status == Availability::Exhausted
                    && let Some(reset) = e.reset_at.filter(|r| *r > at)
                {
                    next_reset = Some(reset.max(next_reset.unwrap_or_default()));
                }
            }
        }
        let Some(e) = verified else {
            if checked_at > 0 {
                task["usageWait"]["lastProbe"] = json!(checked_at);
                if let Some(reset) = next_reset {
                    task["capacityAt"] = json!(reset);
                    task["usageWait"]["resetAt"] = json!(reset);
                    task["reason"] = json!("The account still reports an exhausted allowance. Waiting for the next reset.");
                } else {
                    task["reason"] = json!("Coverage for this worker remains unconfirmed. Check sign-in, provider permissions and model availability.");
                }
                tx.put("tasks", &task)?;
            }
            continue;
        };
        if wait["kind"] == "subscription" {
            let mut limits = json!({});
            for window in summary["windows"].as_array().into_iter().flatten() {
                if matches!(s(window, "key"), "primary" | "secondary") {
                    limits[s(window, "key")] = json!({"used_percent":window["used"],"resets_at":window["reset"],"window_minutes":window["minutes"]});
                }
            }
            if !limits["primary"].is_object() || n(summary, "checkedAt") != e.observed_at {
                continue;
            }
            limits::observe(tx, &json!({"limits":limits}))?;
        }
        task["usageWait"]["verifiedUntil"] = json!(e.valid_until.min(at + 60000));
        task["usageWait"]["verifiedLane"] = json!(e.lane);
        task["usageWait"]["checkedAt"] = json!(at);
        task["usageWait"]["lastProbe"] = json!(e.observed_at);
        task["reason"] = json!("Coverage verified. Waiting for dispatch checks.");
        tx.put("tasks", &task)?;
        count += 1;
    }
    Ok(count)
}

impl Harness {
    pub(crate) fn monitor_usage(&self) -> Result<()> {
        let sample = self.resources();
        let due = self.write(|tx| {
            let settings = tx.get("settings", "global")?;
            if limits::Environment::load(&settings).muted(&sample) {
                return Ok(false);
            }
            subscription_due(tx, now())
        })?;
        // Current desktop adapters supply subscription evidence only. There
        // is no credit polling without a registered prepaid-only adapter.
        if !due || self.0.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        let summary = crate::provider_host::refresh(self.profile(), false)?;
        let offers = crate::provider_host::subscription_offers(self.profile(), now());
        let sample = self.resources();
        self.write(|tx| {
            let settings = tx.get("settings", "global")?;
            if !self.0.stopping.load(Ordering::Acquire) && !limits::Environment::load(&settings).muted(&sample) {
                observe(tx, &offers, &summary, now())?;
            }
            Ok(())
        })?;
        Ok(())
    }
}
