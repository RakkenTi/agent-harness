use super::*;
use crate::{
    integration,
    plan::{self, role},
};
use std::collections::{HashMap, HashSet};

pub fn aggregate(tx: &Tx, r: &mut Value) -> Result<()> {
    let tasks = plan::for_run(tx, r)?;
    let any = |key: &str| tasks.iter().any(|t| s(t, "status") == key);
    let runnable = tasks.iter().any(|t| {
        t["status"] == "queued"
            && t["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .all(|dep| {
                    tasks
                        .iter()
                        .any(|p| p["id"] == *dep && p["status"] == "completed")
                })
    });
    let failed = tasks.iter().find(|t| t["status"] == "blocked");
    let state = if any("stopping") {
        "stopping"
    } else if any("pausing") {
        "pausing"
    } else if any("redirecting") {
        "redirecting"
    } else if tasks.iter().any(|t| {
        t["status"] == "working" && matches!(role(t), "critic" | "verification" | "coordinator")
    }) {
        "verifying"
    } else if any("working") {
        "working"
    } else if runnable {
        "queued"
    } else if failed.is_some() {
        "blocked"
    } else if any("interrupted") {
        "interrupted"
    } else if any("paused") {
        "paused"
    } else if any("cancelled") {
        "cancelled"
    } else if any("queued") {
        "queued"
    } else if r["user"] == "required" {
        "ready_to_test"
    } else {
        "completed"
    };
    let reason = match state {
        "blocked" => s(failed.unwrap(), "reason"),
        "queued" => "Waiting for dependencies or capacity",
        "working" => "Workers are active",
        "verifying" => "Checking the candidate and independent review",
        "cancelled" => "Cancelled. Completed work is retained.",
        "ready_to_test" => "Technical checks passed. Waiting for your feedback.",
        "completed" if r["commit"].is_string() && r["technical"] != "verified" => {
            "Local commit recovered. Check the current workspace and permissions before delivery."
        }
        "completed" if yes(r, "editing") && r["commit"].is_string() => "Verified and integrated",
        "completed" => "Reply received",
        "redirecting" => "Applying correction at the next checkpoint",
        "paused" if tasks.iter().any(|t| t["status"] == "paused" && yes(t, "routeReview")) =>
            plan::provider::review::REASON,
        "paused" => "Paused at a checkpoint",
        "interrupted" => "Inspect retained work before resuming",
        _ => "Saving progress",
    };
    r["status"] = json!(state);
    if state == "blocked" && let Some(failed) = failed {
        r["blockedKind"] = failed["blockedKind"].clone();
    } else if let Some(fields) = r.as_object_mut() {
        fields.remove("blockedKind");
    }
    r["reason"] = json!(reason);
    r["updated"] = json!(now());
    tx.put("runs", r)?;
    crate::background::notify(tx, r)
}

fn priority(t: &Value, at: i64) -> i64 {
    let base = match s(t, "priority") {
        "urgent" => 6,
        "high" => 4,
        "low" => 0,
        _ => 2,
    };
    base + (at - n(t, "at")).max(0) / 60000
}
fn resources(t: &Value) -> Vec<String> {
    let pid = s(t, "project");
    let mut list = vec![format!("task:{}", s(t, "id"))];
    if role(t) == "coordinator" {
        list.push(format!("integration:{pid}"));
    }
    if role(t) == "verification" {
        let objective = s(t, "objective").to_lowercase();
        if yes(t, "timingPending")
            || ["benchmark", "performance", "fps", "frame time", "stutter"]
                .iter()
                .any(|k| objective.contains(k))
        {
            list.push("benchmark".into());
        }
    }
    for p in plan::paths(t) {
        list.push(format!("file:{pid}:{}", p.to_lowercase()));
    }
    list
}
fn conflicts(a: &str, b: &str) -> bool {
    if a.starts_with("file:") && b.starts_with("file:") {
        return integration::overlap(a, b);
    }
    a == b || a == "benchmark" || b == "benchmark"
}
fn choose(tx: &Tx, settings: &Value, headroom: &Headroom) -> Result<Option<Value>> {
    let sample = &headroom.sample;
    let mut waiting=tx.0.prepare_cached("SELECT body FROM records WHERE collection='tasks' AND json_extract(body,'$.status')='queued' ORDER BY rowid")?;
    let mut queue = waiting
        .query_map([], |r| r.get::<_, Value>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if queue.is_empty() {
        return Ok(None);
    }
    if tx.0.query_row("SELECT EXISTS(SELECT 1 FROM records WHERE collection='captures' AND json_extract(body,'$.status') IN ('running','stopping') AND json_extract(body,'$.request.performance')=1)",[],|r|r.get::<_,bool>(0))?{return Ok(None);}
    let tasks = tx.list("tasks")?;
    let statuses: HashMap<_, _> = tasks.iter().map(|t| (s(t, "id"), s(t, "status"))).collect();
    let runs = tx.list("runs")?;
    let run = |id: &str| runs.iter().find(|r| s(r, "id") == id);
    let mut locks = tx.0.prepare_cached("SELECT resource FROM leases")?;
    let mut active: HashSet<_> = runs
        .iter()
        .filter(|r| crate::intent::active(s(r, "status")))
        .map(|r| s(r, "id"))
        .collect();
    let workers: Vec<_> = tasks
        .iter()
        .filter(|t| role(t) == "implementer" && active.contains(s(t, "run")))
        .collect();
    let taken = locks
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut last = HashMap::new();
    for t in &tasks {
        if t["started"].is_i64() {
            for key in ["project", "chat"] {
                let time = last.entry(s(t, key)).or_insert(0i64);
                *time = (*time).max(n(t, "started"));
            }
        }
    }
    let at = now();
    queue.sort_by_key(|t| {
        let bg = run(s(t, "run")).is_some_and(crate::background::limits::proactive);
        (
            run(s(t, "run")).is_some_and(|v| v["side"].is_object()),
            bg,
            -priority(t, at),
            *last.get(s(t, "project")).unwrap_or(&0),
            *last.get(s(t, "chat")).unwrap_or(&0),
            n(t, "at"),
        )
    });
    let env = crate::background::limits::Environment::load(settings);
    let rendering = tasks
        .iter()
        .filter(|t| {
            budget::render(t)
                && matches!(
                    s(t, "status"),
                    "working" | "pausing" | "stopping" | "redirecting"
                )
        })
        .collect::<Vec<_>>();
    let max_renders = settings["renderSlots"].as_u64().unwrap_or(1).clamp(1, 4) as usize;
    for mut t in queue {
        let Some(r) = run(s(&t, "run")) else {
            continue;
        };
        if yes(&t, "routeReview") {
            plan::provider::review::hold(&mut t);
            tx.put("tasks", &t)?;
            aggregate(tx, &mut r.clone())?;
            continue;
        }
        if yes(r,"editing") && runs.iter().any(|other|
            other["project"]==r["project"] && other["id"]!=r["id"] &&
            other["hubStages"].is_object() && matches!(s(other,"status"),"queued"|"working"|"verifying"|"pausing"|"stopping"|"redirecting")
        ) {
            continue;
        }
        if r["status"] == "paused"
            || r["status"] == "cancelled"
            || r["status"] == "interrupted"
            || n(&t, "retryAt") > at
        {
            continue;
        }
        if crate::background::limits::proactive(r)
            && (yes(settings, "pauseProactive")
                || yes(settings, "maintenancePending")
                || r["windowUntil"]
                    .as_i64()
                    .is_some_and(|deadline| deadline <= at))
        {
            continue;
        }
        let project = tx.get("projects", s(&t, "project"))?;
        let strategy_limit = crate::strategy::concurrency(r);
        if strategy_limit < 32
            && tasks
                .iter()
                .filter(|p| {
                    p["run"] == t["run"]
                        && matches!(
                            s(p, "status"),
                            "working" | "pausing" | "redirecting" | "stopping"
                        )
                })
                .count()
                >= strategy_limit
        {
            continue;
        }
        if let Some(limit) = project["workers"].as_u64() {
            let current = tasks
                .iter()
                .filter(|p| {
                    p["project"] == t["project"]
                        && matches!(
                            s(p, "status"),
                            "working" | "pausing" | "redirecting" | "stopping"
                        )
                })
                .count();
            if current >= limit as usize {
                continue;
            }
        }
        if t["waitRun"].is_string()
            && run(s(&t, "waitRun")).is_some_and(|r| crate::intent::active(s(r, "status")))
            && r["restoreFirst"]["run"] != t["waitRun"]
        {
            continue;
        }
        if t["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|dep| statuses.get(dep.as_str().unwrap_or_default()) != Some(&"completed"))
        {
            continue;
        }
        match crate::plan::dependency::observe(tx, r) {
            Ok(None) => (),
            Ok(Some(reason)) => {
                if t["reason"] != reason {
                    t["reason"] = json!(reason);
                    tx.put("tasks", &t)?;
                }
                if r["reason"] != reason {
                    let mut waiting = r.clone();
                    waiting["reason"] = json!(reason);
                    tx.put("runs", &waiting)?;
                }
                continue;
            }
            Err(e) => {
                t["status"] = json!("blocked");
                t["reason"] = json!(e.to_string());
                tx.put("tasks", &t)?;
                aggregate(tx, &mut r.clone())?;
                continue;
            }
        }
        if env.constrained(sample)
            && (crate::background::limits::proactive(r)
                || resources(&t).iter().any(|v| v == "benchmark"))
        {
            continue;
        }
        if yes(&t, "timingPending") && sample.at > 0 && sample.interference().is_some() {
            continue;
        }
        if budget::render(&t)
            && (headroom.render_wait()
                || (sample.at > 0 && (env.constrained(sample) || env.gpu_busy(sample))))
        {
            let reason = "Waiting for stable machine headroom before starting a render.";
            if t["reason"] != reason {
                t["reason"] = json!(reason);
                tx.put("tasks", &t)?;
            }
            continue;
        }
        if budget::render(&t) && rendering.len() >= max_renders {
            // Name only owners already visible under this exact assignment.
            let owners = rendering.iter()
                .filter(|other| other["run"] == t["run"] && other["project"] == t["project"] && other["chat"] == t["chat"] && other["branch"] == t["branch"])
                .filter_map(|other| other["number"].as_u64())
                .map(|number| format!("Worker {number}"))
                .collect::<Vec<_>>();
            let reason = if owners.is_empty() {
                "Waiting for a render slot. Independent non-rendering workers can still run.".to_owned()
            } else {
                format!("Waiting for a render slot. Active in this run · {}. Independent non-rendering workers can still run.",owners.join(", "))
            };
            if t["reason"] != reason {
                t["reason"] = json!(reason);
                tx.put("tasks", &t)?;
            }
            continue;
        }
        if let Some(reason) = budget::hold(tx, settings, &t, r)? {
            t["status"] = json!("blocked");
            t["reason"] = json!(reason);
            tx.put("tasks", &t)?;
            aggregate(tx, &mut r.clone())?;
            continue;
        }
        if !allowance::gate(tx, &mut t, r, env.muted(sample), at)? {
            continue;
        }
        let gpu_task = t["resolvedMode"] == "persistent" || role(&t) == "verification";
        let wait = if budget::local_collection(&t) {
            None
        } else if gpu_task && env.gpu_busy(sample) {
            Some(crate::background::limits::Hold {
                reason: "Waiting for GPU headroom".into(),
                subscription: false,
                reset: None,
                until: 0,
            })
        } else {
            let wait = crate::background::limits::usage(tx, settings, &project, &t, r, at)?;
            if let Some(held) = wait.as_ref().filter(|h| h.subscription)
                && allowance::local_candidate(tx, &t, r, held.reset)?
            {
                t["localDuringHold"] = json!(true);
                t["localHoldReset"] = json!(held.reset);
                crate::background::limits::daily(tx, settings, &project, r, at)?
            } else {
                t["localDuringHold"] = Value::Null;
                t["localHoldReset"] = Value::Null;
                wait
            }
        };
        if let Some(wait) = wait {
            if t["reason"] != wait.reason || n(&t, "capacityAt") != wait.until {
                if wait.subscription {
                    allowance::native(tx, &mut t, wait.reset, at)?;
                }
                t["capacityAt"] = json!(wait.until);
                t["reason"] = json!(wait.reason);
                tx.put("tasks", &t)?;
                if r["status"] == "queued" {
                    let mut run = r.clone();
                    run["reason"] = t["reason"].clone();
                    run["capacityAt"] = t["capacityAt"].clone();
                    tx.put("runs", &run)?;
                }
            }
            continue;
        }
        let resources = resources(&t);
        if resources
            .iter()
            .any(|requested| taken.iter().any(|held| conflicts(requested, held)))
        {
            continue;
        }
        if role(&t) == "implementer" {
            match ownership(&t, &workers, &active) {
                Ownership::Free => (),
                Ownership::Waiting => continue,
                Ownership::Cycle => {
                    // One bounded hold breaks the cycle without discarding
                    // completed patches or dispatching a second file owner.
                    t["status"] = json!("blocked");
                    t["reason"] = json!(format!(
                        "Two or more runs need each other's files ({}). Finished edits are retained. Retry this worker after the other run finishes.",
                        plan::paths(&t).join(", ")
                    ));
                    tx.put("tasks", &t)?;
                    let mut updated = r.clone();
                    aggregate(tx, &mut updated)?;
                    if !crate::intent::active(s(&updated, "status")) {
                        active.remove(s(r, "id"));
                    }
                    tx.audit(&t, "File ownership conflict", s(&t, "reason"))?;
                    continue;
                }
            }
        }
        return Ok(Some(t));
    }
    Ok(None)
}
enum Ownership {
    Free,
    Waiting,
    Cycle,
}

// Completed authors reserve their files until the run finishes or is held.
// Follow only wait edges involving those reservations. Live leases are checked
// separately and never released here.
fn ownership(task: &Value, workers: &[&Value], active: &HashSet<&str>) -> Ownership {
    let blockers = |wanted: &Value| {
        let paths = plan::paths(wanted);
        workers
            .iter()
            .filter(|other| {
                other["project"] == task["project"]
                    && other["run"] != wanted["run"]
                    && other["status"] == "completed"
                    && active.contains(s(other, "run"))
                    && plan::paths(other)
                        .iter()
                        .any(|held| paths.iter().any(|p| integration::overlap(p, held)))
            })
            .map(|other| s(other, "run"))
            .collect::<Vec<_>>()
    };
    let mut pending = blockers(task);
    if pending.is_empty() {
        return Ownership::Free;
    }
    let mut seen = HashSet::new();
    while let Some(owner) = pending.pop() {
        if task["run"] == owner {
            return Ownership::Cycle;
        }
        if !seen.insert(owner) {
            continue;
        }
        for next in workers
            .iter()
            .filter(|t| t["run"] == owner && t["status"] == "queued")
        {
            pending.extend(blockers(next));
        }
    }
    Ownership::Waiting
}

#[cfg(test)]
pub fn claim(tx: &Tx, in_flight: usize) -> Result<Option<Job>> {
    claim_scheduled(tx, in_flight, &Headroom::default())
}
#[cfg(test)]
pub(super) fn claim_available(
    tx: &Tx,
    in_flight: usize,
    sample: &crate::background::host::Sample,
) -> Result<Option<Job>> {
    let settings = tx.get("settings", "global")?;
    let mut headroom = Headroom::default();
    headroom.observe(
        sample,
        &crate::background::limits::Environment::load(&settings),
        n(&settings, "workers").clamp(1, 32) as usize,
    );
    claim_scheduled(tx, in_flight, &headroom)
}
pub(super) fn claim_scheduled(
    tx: &Tx,
    in_flight: usize,
    headroom: &Headroom,
) -> Result<Option<Job>> {
    let settings = tx.get("settings", "global")?;
    let environment = crate::background::limits::Environment::load(&settings);
    if in_flight >= headroom.slots(&environment, n(&settings, "workers").clamp(1, 32) as usize) {
        return Ok(None);
    }
    let Some(mut task) = choose(tx, &settings, headroom)? else {
        return Ok(None);
    };
    let mut run = tx.get("runs", s(&task, "run"))?;
    let project = tx.get("projects", s(&task, "project"))?;
    let access = supervised::eligible(tx, &run, &task)
        .and_then(|_| plan::require_worker(tx, &project, &run, &task))
        .and_then(|_| {
            if run["side"].is_object() {
                crate::side::recheck(tx, &run, &project)?;
            }
            Ok(())
        })
        .and_then(|_| crate::plugins::recheck(tx, &project, &run))
        .and_then(|_| crate::background::goals::valid(tx, &project, &run))
        .and_then(|_| crate::context::continuation::recheck(tx, &task, &run))
        .and_then(|_| {
            if run["boardRevision"].is_null() || run["permission"] != project["permission"] {
                return Ok(());
            }
            let _held = crate::projects::identity::pin(&project)?;
            let files = (task["role"] == "implementer").then(|| plan::paths(&task));
            crate::board::revision::recheck(
                &run, std::path::Path::new(s(&project,"root")), None, files.as_deref(),
            )
        });
    if access.is_err() || run["permission"] != project["permission"] {
        task["status"] = json!("blocked");
        task["reason"] = json!(
            access
                .err()
                .map(|e| e.to_string())
                .unwrap_or_else(|| "Permission changed. Review the project and retry.".into())
        );
        tx.put("tasks", &task)?;
        aggregate(tx, &mut run)?;
        return Ok(None);
    }
    if plan::provider::review::needs_review(tx, &project, &run, &task) {
        plan::provider::review::hold(&mut task);
        task["reason"] = json!("The assignment or provider order changed. Preview routes again in Activity.");
        tx.put("tasks", &task)?;
        aggregate(tx, &mut run)?;
        plan::checkpoint(tx, &run)?;
        tx.audit(&task, "Route review needed", s(&task, "reason"))?;
        return Ok(None);
    }
    task["nativeMissing"] = Value::Null;
    task["capacityAt"] = Value::Null;
    // The lease consumes the proof once, never the requirement. Persist the
    // next hold in the same transaction so a crash or transient requeue cannot
    // fall through to the default CLI with the previous funding decision.
    let recovery = task["usageWait"].clone();
    if recovery.is_object() {
        task["usageWait"]["since"] = json!(now());
        for field in ["verifiedUntil", "verifiedLane", "checkedAt", "manual", "resetAt", "checkAt"] {
            task["usageWait"][field] = Value::Null;
        }
    }
    let local_only = task["localDuringHold"].take();
    run["capacityAt"] = Value::Null;
    let token = id();
    for resource in resources(&task) {
        tx.0.execute(
            "INSERT INTO leases VALUES(?,?,?,?)",
            params![resource, s(&task, "id"), token, now()],
        )?;
    }
    let role = role(&task).to_owned();
    if task["resolvedMode"].is_null() || (role == "implementer" && task["astra"] == "auto") {
        crate::execution::assign(tx, &mut task, &run)?;
    }
    let scope =
        crate::context::continuation::scope(tx, &project, &task, &run, &task["resolvedMode"])?;
    let settings = crate::settings::effective(&settings, &project);
    let selector = crate::settings::worker_selector(&run, &task, &settings);
    let effort = (selector != "persistent").then_some(selector);
    let mut attempt = json!({"id":token,"rate":"openai-astra-standard-2026-12-30","proactive":crate::background::limits::proactive(&run),"scope":scope,"project":project["id"],"branch":task["branch"],"chat":task["chat"],"task":task["id"],"worker":task["worker"],"revision":task["revision"],"run":run["id"],"at":now(),"status":"working","astra":task["astra"],"resolvedMode":task["resolvedMode"],"modeReason":task["modeReason"],"effort":effort,"model":codex::MODEL,"role":role});
    attempt["ownedPaths"] = task["paths"].clone();
    if recovery.is_object() {
        attempt["usageRecovery"] = recovery;
    }
    if local_only == true {
        attempt["localDuringHold"] = json!(true);
        attempt["localHoldReset"] = task["localHoldReset"].take();
    }
    if routing::local_step(&task, &run) {
        attempt["model"] = json!("local");
        attempt["localStep"] = json!(true);
        if budget::local_collection(&task) {
            attempt["localCollection"] = json!(true);
        }
        for k in ["rate", "effort", "astra", "resolvedMode", "modeReason"] {
            attempt[k] = Value::Null;
        }
    }
    task["attempt"] = json!(token);
    if let Some(fields) = task.as_object_mut() {
        fields.remove("blockedKind");
    }
    task["attempts"] = json!(n(&task, "attempts") + 1);
    task["started"] = json!(now());
    task["status"] = json!("working");
    task["reason"] = json!(format!("Running {role}"));
    tx.put("tasks", &task)?;
    tx.put("attempts", &attempt)?;
    aggregate(tx, &mut run)?;
    Ok(Some(Job {
        task,
        run,
        project,
        attempt,
        settings,
    }))
}

#[test]
fn side_waits_for_capacity_and_lost_source_never_leases() -> Result<()> {
    let d = tempfile::tempdir()?;
    let h = Harness::open(d.path())?;
    let p = h.snapshot()?["projects"][0].clone();
    h.write(|tx| {
        tx.put("chats", &json!({"id":"parent","project":p["id"],"branch":"b","revision":1}))?;
        tx.put("runs", &json!({"id":"source","project":p["id"],"chat":"parent","branch":"b","permission":p["permission"],"revision":1,"status":"working"}))?;
        tx.put("tasks", &json!({"id":"owner","project":p["id"],"chat":"parent","branch":"b","run":"source","status":"working","role":"assistant"}))?;
        tx.0.execute("INSERT INTO leases VALUES('task:owner','owner','parent-token',?)", [now()])?;
        Ok(())
    })?;
    let ask = |model: bool, expected: i64| -> crate::Request {
        serde_json::from_value(json!({"id": id(), "project":p["id"],"chat":"parent","branch":"b","expected":1,
          "action":{"kind":"askSide","question":{"chat":"child","run":"source","text":"Status?","revision":1,"model":model,"expected":expected}}})).unwrap()
    };
    h.apply(ask(true, 0))?;
    h.write(|tx| {
        assert!(claim(tx, 32)?.is_none());
        assert!(tx.list("attempts")?.is_empty());
        Ok(())
    })?;
    h.apply(ask(false, 1))?;
    h.write(|tx| {
        assert!(tx.scoped("messages",s(&p,"id"),Some("child"))?.iter().any(|m| yes(m,"local")));
        let mut parent = tx.get("runs","source")?;
        parent["revision"] = json!(2);
        tx.put("runs",&parent)?;
        assert!(claim(tx, 0)?.is_none());
        assert!(tx.list("attempts")?.is_empty());
        assert_eq!(tx.scoped("tasks",s(&p,"id"),Some("child"))?[0]["status"], "blocked");
        assert_eq!(tx.get("runs","source")?, parent);
        assert_eq!(tx.0.query_row("SELECT count(*) FROM leases", [], |r| r.get::<_,i64>(0))?, 1);
        Ok(())
    })
}

#[test]
fn headroom_recovery_starts_light_work_first_even_when_a_full_queue_missed_pressure() -> Result<()>
{
    use crate::background::{host::Sample, limits::Environment};
    let d = tempfile::tempdir()?;
    let h = Harness::open(&d.path().join("profile"))?;
    let root = d.path().join("Project");
    std::fs::create_dir(&root)?;
    let p = h.write(|tx| crate::projects::add(tx, root.to_str().unwrap(), h.profile()))?;
    let project = p.as_str().unwrap();
    h.set_trust(project, 1, true)?;
    h.write(|tx| {
        let proj = tx.get("projects", project)?;
        tx.put("runs",&json!({"id":"run","project":p,"chat":"chat","branch":"b","permission":proj["permission"],"mode":"swarm","editing":true,"status":"queued"}))?;
        for (i, (task, file)) in [("scene","scene.blend"), ("icon","icon.png")].iter().enumerate() {
            tx.put("tasks",&json!({"id":task,"chat":"chat","project":p,"branch":"b","run":"run","worker":task,"number":i+1,"objective":"create media","role":"implementer","paths":[file],"at":now(),"revision":1,"status":"queued","dependencies":[]}))?;
        }
        Ok(())
    })?;
    let observe = |at, gpu| {
        let sample = Sample {
            at,
            gpu: Some(gpu),
            ..Sample::default()
        };
        h.0.resources
            .lock()
            .unwrap()
            .observe(&sample, &Environment::default(), 4);
    };
    let next = |active| h.write(|tx| claim_scheduled(tx, active, &h.headroom()));
    observe(1_000, 99.);
    assert!(next(1)?.is_none());
    observe(3_000, 10.);
    let status = h.operating_status(project)?;
    assert_eq!(status["slots"], 1);
    assert!(s(&status, "pressure").contains("stable machine headroom"));
    assert_eq!(next(0)?.context("Missing light worker")?.task["id"], "icon");
    assert!(next(1)?.is_none());
    h.write(|tx| {
        let scene = tx.get("tasks", "scene")?;
        assert!(s(&scene, "reason").contains("headroom"));
        assert!(scene["headroomAfter"].is_null());
        assert_eq!(tx.list("attempts")?.len(), 1);
        Ok(())
    })?;
    observe(16_000, 10.);
    assert_eq!(h.operating_status(project)?["slots"], 4);
    assert_eq!(
        next(1)?.context("Render remained held")?.task["id"],
        "scene"
    );
    Ok(())
}

#[test]
fn render_capacity_skips_second_render_but_starts_sound_and_icon() -> Result<()> {
    let d = tempfile::tempdir()?;
    let h = Harness::open(&d.path().join("profile"))?;
    let root = d.path().join("Project");
    std::fs::create_dir(&root)?;
    let p = h.write(|tx| crate::projects::add(tx, root.to_str().unwrap(), h.profile()))?;
    h.set_trust(p.as_str().unwrap(), 1, true)?;
    h.write(|tx|{
        let mut settings=tx.get("settings","global")?;
        settings["workers"]=json!(4);
        tx.put("settings",&settings)?;
        let proj=tx.get("projects",p.as_str().unwrap())?;
        tx.put("runs",&json!({"id":"run","project":p,"chat":"chat","branch":"b","permission":proj["permission"],"mode":"swarm","editing":true,"status":"queued"}))?;
        for (i,file) in ["scene.blend","film.mp4","sound.wav","icon.png","assembly.txt"].iter().enumerate(){
            let deps=if i==4{json!(["scene-blend","sound-wav"])}else{json!([])};
            tx.put("tasks",&json!({"id":file.replace(".","-"),"chat":"chat","project":p,"branch":"b","run":"run","worker":file.replace(".","-"),"number":i+1,"objective":"create media","role":"implementer","paths":[file],"at":now(),"revision":1,"status":"queued","dependencies":deps}))?;
        }
        for (i,file) in ["scene.blend","sound.wav","icon.png"].iter().enumerate(){
            let j=claim(tx,i)?.context("Missing parallel worker")?;
            assert_eq!(j.task["id"],file.replace(".","-"));
        }
        assert!(claim(tx,3)?.is_none());
        assert!(s(&tx.get("tasks","film-mp4")?,"reason").contains("render slot"));
        assert!(s(&tx.get("tasks","film-mp4")?,"reason").contains("Worker 1"));
        assert_eq!(tx.get("tasks","assembly-txt")?["status"],"queued");
        // A retained local collection has no GPU, model or render demand.
        let mut retained=tx.get("tasks","film-mp4")?;
        retained["retryCollection"]=json!({"revision":1,"files":["film.py"]});
        retained["headroomAfter"]=json!(now()+30_000);
        tx.put("tasks",&retained)?;
        settings["runTokens"]=json!(50);
        tx.put("settings",&settings)?;
        tx.put("attempts",&json!({"id":"old","run":"run","chat":"chat","task":"film-mp4","project":p,"usage":{"total_tokens":100}}))?;
        tx.put("capacity",&json!({"id":"account","until":now()+60_000,"reason":"Provider busy"}))?;
        let local=claim(tx,3)?.context("Local collection was held by a model or render limit")?;
        assert_eq!(local.attempt["model"],"local");
        assert_eq!(local.attempt["ownedPaths"],json!(["film.mp4"]));
        assert!(!budget::render(&local.task));
        Ok(())
    })
}
