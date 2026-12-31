use super::*;
use crate::{Request, projects};
use goals::GoalChange;
mod overnight;
fn setup() -> Result<(tempfile::TempDir, Harness, String)> {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("Test Folder");
    std::fs::create_dir_all(&project)?;
    crate::integration::ensure_edit_base(&project)?;
    let h = Harness::open(&dir.path().join("profile"))?;
    let id = h
        .write(|tx| projects::add(tx, project.to_str().unwrap(), h.profile()))?
        .as_str()
        .unwrap()
        .to_string();
    h.set_trust(&id, 1, true)?;
    Ok((dir, h, id))
}
fn configure() -> GoalChange {
    GoalChange {
        op: "configure".into(),
        enabled: true,
        allowed: vec!["backlog".into(), "tests".into(), "bugs".into()],
        within: vec!["src".into()],
        exclude: vec!["src/protected".into()],
        boundaries: "No changes to published content.".into(),
        ..Default::default()
    }
}
fn goal(category: &str, path: &str) -> GoalChange {
    GoalChange {
        op: "save".into(),
        objective: format!("Check the {category} fixture."),
        category: category.into(),
        paths: vec![path.into()],
        priority: "normal".into(),
        ..Default::default()
    }
}
fn apply(h: &Harness, p: &str, change: &GoalChange, consent: bool) -> Result<Value> {
    let req: Request = serde_json::from_value(
        json!({"id":id(),"project":p,"chat":"local","branch":"main","expected":0,"action":{"kind":"goal","change":change}}),
    )?;
    h.apply_checked(req, consent)
}
#[test]
fn only_explicit_enabled_scoped_objectives_start_and_then_stop() -> Result<()> {
    let (_dir, h, p) = setup()?;
    let seed = goal("tests", "src/light.gd");
    assert!(apply(&h, &p, &seed, false).is_err());
    apply(&h, &p, &seed, true)?;
    let dispatch = |at| h.write(|tx| goals::dispatch(tx, at));
    assert_eq!(dispatch(now())?, 0);
    assert!(apply(&h, &p, &configure(), false).is_err());
    apply(&h, &p, &configure(), true)?;
    for bad in [
        goal("tests", "src/protected/run.gd"),
        goal("bugs", "src"),
        goal("tests", "outside/do.txt"),
        goal("creative", "src/shape.gd"),
        goal("tests", "src/../private"),
    ] {
        assert!(apply(&h, &p, &bad, true).is_err());
    }
    let mut bug = goal("bugs", "src/input.gd");
    bug.priority = "urgent".into();
    apply(&h, &p, &bug, true)?;
    assert!(apply(&h, &p, &bug, true).is_err());
    assert_eq!(dispatch(now())?, 1);
    assert_eq!(dispatch(now())?, 0);
    let data = h.snapshot()?;
    let first = &data["runs"][0];
    let rid = s(first, "id");
    assert!(s(first, "objective").contains("bugs") && yes(&data["chats"][0], "background"));
    assert!(
        data["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["priority"] == "urgent")
    );
    h.write(|tx| goals::valid(tx, &tx.get("projects", &p)?, first))?;
    h.write(|tx| pause(tx, true))?;
    assert_eq!(h.snapshot()?["runs"][0]["status"], "paused");
    h.write(|tx| pause(tx, false))?;
    assert_eq!(h.snapshot()?["runs"][0]["status"], "queued");
    // Simulated completion. No code or provider request is run by this test.
    let complete = |id: &str| {
        h.write(|tx| {
            let mut r = tx.get("runs", id)?;
            for mut t in plan::for_run(tx, &r)? {
                t["status"] = json!("completed");
                tx.put("tasks", &t)?;
            }
            crate::scheduler::aggregate(tx, &mut r)
        })
    };
    complete(rid)?;
    assert_eq!(dispatch(now())?, 1);
    let second = h.snapshot()?["runs"][1].clone();
    complete(s(&second, "id"))?;
    assert_eq!(dispatch(now() + 86400000 * 4)?, 0);
    assert_eq!(h.snapshot()?["runs"].as_array().unwrap().len(), 2);
    assert_eq!(h.snapshot()?["notifications"].as_array().unwrap().len(), 2);
    let mut sample = Sample {
        at: now() + 8000,
        suppressed: true,
        ..Default::default()
    };
    assert!(h.write(|tx| alerts(tx, &sample))?.is_none());
    sample.suppressed = false;
    assert_eq!(
        h.write(|tx| alerts(tx, &sample))?.unwrap()["counts"]["milestone"],
        2
    );
    assert!(h.write(|tx| alerts(tx, &sample))?.is_none());
    Ok(())
}
#[test]
fn trust_revocation_and_disable_do_not_broaden_ownership() -> Result<()> {
    let (_dir, h, p) = setup()?;
    apply(&h, &p, &configure(), true)?;
    apply(&h, &p, &goal("tests", "src/a"), true)?;
    h.write(|tx| goals::dispatch(tx, now()))?;
    let data = h.snapshot()?;
    let run = &data["runs"][0];
    let mut outside = data["tasks"][0].clone();
    outside["paths"] = json!(["src/protected/other"]);
    h.write(|tx| tx.put("tasks", &outside))?;
    assert!(
        h.write(|tx| goals::valid(tx, &tx.get("projects", &p)?, run))
            .is_err()
    );
    let disable = GoalChange {
        op: "configure".into(),
        version: 1,
        enabled: false,
        ..Default::default()
    };
    apply(&h, &p, &disable, false)?;
    assert_eq!(h.snapshot()?["runs"][0]["status"], "cancelled");
    h.set_trust(&p, 2, false)?;
    let mut cfg = configure();
    cfg.version = 2;
    assert!(apply(&h, &p, &cfg, true).is_err());
    assert_eq!(h.write(|tx| goals::dispatch(tx, now()))?, 0);
    Ok(())
}
#[test]
fn restart_pauses_only_the_disabled_lane_and_power_requires_active_ac() -> Result<()> {
    let (dir, h, p) = setup()?;
    apply(&h, &p, &configure(), true)?;
    apply(&h, &p, &goal("tests", "src/a"), true)?;
    h.write(|tx| {
        goals::dispatch(tx, now())?;
        let project = tx.get("projects", &p)?;
        plan::internal(
            tx,
            &project,
            "Read-only assignment",
            &crate::Options::default(),
            "assigned",
        )?;
        Ok(())
    })?;
    drop(h);
    let h = Harness::open(&dir.path().join("profile"))?;
    let snap = h.snapshot()?;
    assert_eq!(snap["runs"][0]["status"], "paused");
    assert_eq!(snap["runs"][1]["status"], "queued");
    let g = &snap["settings"][0];
    let mut sample = Sample {
        ac: Some(true),
        ..Default::default()
    };
    assert!(!h.write(|tx| allowed_power(tx, g, &sample))?);
    let mut t = snap["tasks"].as_array().unwrap().last().unwrap().clone();
    t["status"] = json!("working");
    h.write(|tx| tx.put("tasks", &t))?;
    assert!(h.write(|tx| allowed_power(tx, g, &sample))?);
    for ac in [None, Some(false)] {
        sample.ac = ac;
        assert!(!h.write(|tx| allowed_power(tx, g, &sample))?);
    }
    sample.ac = Some(true);
    assert!(!h.write(|tx| allowed_power(
        tx,
        &json!({"keepAwake":true,"environment":{"awake":["media"]}}),
        &sample
    ))?);
    Ok(())
}
#[test]
fn quota_checkpoints_and_releases_exactly_at_the_reset_and_rolling_budget() -> Result<()> {
    let (_dir, h, p) = setup()?;
    let start = now();
    let (mut task, r) = h.write(|tx| {
        let project = tx.get("projects", &p)?;
        let r = plan::internal(
            tx,
            &project,
            "Inspect test data",
            &crate::Options::default(),
            "assigned",
        )?;
        Ok((plan::for_run(tx, &r)?[0].clone(), r))
    })?;
    let reset = start + 12_000;
    let project = h.project(&p)?;
    let g = json!({"usagePlan":{"mode":"custom","assigned":{"dailyTokens":50}}});
    h.write(|tx|{
        limits::observe(tx,&json!({"limits":{"primary":{"used_percent":100,"resets_at":reset}}}))?;
        assert_eq!(limits::exhausted(tx,&mut task,&r,"usage limit reached",start)?.unwrap().until,reset);
        assert_eq!(limits::usage(tx,&g,&project,&task,&r,reset-1)?.unwrap().until,reset);
        assert!(limits::usage(tx,&g,&project,&task,&r,reset)?.is_none());
        assert_eq!(tx.list("plans")?.len(),2);
        tx.put("attempts",&json!({"id":id(),"project":p,"usage":{"total_tokens":50},"ended":reset,"proactive":false}))?;
        assert_eq!(limits::usage(tx,&g,&project,&task,&r,reset)?.unwrap().until,reset+86_400_000);
        assert!(limits::usage(tx,&g,&project,&task,&r,reset+86_400_000)?.is_none());
        assert!(limits::usage(tx,&g,&project,&task,&json!({"origin":"proactive"}),reset)?.is_none());
        assert!(limits::exhausted(tx,&mut task,&r,"role error",start)?.is_none());
        Ok(())
    })
}

#[test]
fn five_days_of_quiet_hours_and_suspension_do_not_duplicate_goals_or_notifications() -> Result<()> {
    let (dir, h, p) = setup()?;
    let mut goal = goal("tests", "src/probe.gd");
    goal.objective = "Verify the retained fixture.".into();
    apply(&h, &p, &configure(), true)?;
    apply(&h, &p, &goal, true)?;
    let start = now();
    let day = 86_400_000i64;
    h.write(|tx| {
        let mut g = tx.get("settings", "global")?;
        g["environment"] = json!({"quiet":true,"start":1320,"end":480});
        tx.put("settings", &g)?;
        assert_eq!(goals::dispatch(tx, start)?, 1);
        let mut r = tx.list("runs")?.remove(0);
        for mut t in plan::for_run(tx, &r)? {
            t["status"] = json!("completed");
            tx.put("tasks", &t)?;
        }
        crate::scheduler::aggregate(tx, &mut r)?;
        notify(tx, &r)?;
        assert_eq!(tx.list("notifications")?.len(), 1);
        Ok(())
    })?;
    h.shutdown()?;
    drop(h);
    let root = dir.path().join("profile");
    // Elapsed time, foreground app and power signals are supplied. Durable
    // state and actual startup recovery use the normal SQLite implementation.
    for cycle in 1..=5 {
        let h = Harness::open(&root)?;
        h.write(|tx| {
            let g = tx.get("settings", "global")?;
            assert!(yes(&g, "pauseProactive"));
            let mut sample = Sample {
                at: start + day * cycle,
                minute: 1320,
                ac: Some(true),
                ..Default::default()
            };
            assert!(!allowed_power(tx, &g, &sample)?);
            assert!(alerts(tx, &sample)?.is_none());
            sample.at += 10 * 60 * 60 * 1000;
            sample.minute = 479;
            assert!(alerts(tx, &sample)?.is_none());
            sample.minute = 480;
            sample.suppressed = true;
            assert!(alerts(tx, &sample)?.is_none());
            sample.suppressed = false;
            sample.ac = Some(false);
            let notice = alerts(tx, &sample)?;
            if cycle == 1 {
                assert_eq!(notice.unwrap()["counts"]["milestone"], 1);
            } else {
                assert!(notice.is_none());
            }
            assert!(alerts(tx, &sample)?.is_none());
            assert!(!allowed_power(tx, &g, &sample)?);
            assert_eq!(goals::dispatch(tx, sample.at)?, 0);
            let mut resume = g;
            resume["pauseProactive"] = json!(false);
            tx.put("settings", &resume)?;
            assert_eq!(goals::dispatch(tx, sample.at)?, 0);
            assert_eq!(tx.list("runs")?.len(), 1);
            assert_eq!(tx.list("goals")?[0]["status"], "completed");
            assert_eq!(tx.list("notifications")?.len(), 1);
            assert!(tx.list("attempts")?.is_empty());
            Ok(())
        })?;
        h.shutdown()?;
    }
    Ok(())
}

#[test]
fn live_capability_wake_obeys_proactive_pause_and_revocation() -> Result<()> {
    let (_dir, h, p) = setup()?;
    apply(&h, &p, &configure(), true)?;
    apply(&h, &p, &goal("tests", "src/timing"), true)?;
    let key = h.write(|tx| {
        assert_eq!(goals::dispatch(tx, now())?, 1);
        let task = tx
            .list("tasks")?
            .into_iter()
            .find(|t| t["role"] == "implementer")
            .unwrap();
        Ok(s(&task, "id").to_owned())
    })?;
    let hold = |paused: bool| {
        h.write(|tx| {
            let mut g = tx.get("settings", "global")?;
            assert!(!yes(&g, "resumeProactive"));
            g["pauseProactive"] = json!(paused);
            tx.put("settings", &g)?;
            let mut task = tx.get("tasks", &key)?;
            task["status"] = json!("blocked");
            task["nativeMissing"] = json!("astra");
            tx.put("tasks", &task)?;
            crate::scheduler::aggregate(tx, &mut tx.get("runs", s(&task, "run"))?)
        })
    };
    let available = json!({"authenticated":true,"supported":true,"available":[crate::codex::MODEL],"persistent":true});
    hold(true)?;
    assert_eq!(h.wake_available(&p, &available)?, 0);
    hold(false)?;
    assert_eq!(h.wake_available(&p, &available)?, 1);
    hold(false)?;
    let disable = GoalChange {
        op: "configure".into(),
        version: 1,
        enabled: false,
        ..Default::default()
    };
    apply(&h, &p, &disable, false)?;
    assert_eq!(h.wake_available(&p, &available)?, 0);
    assert!(h.snapshot()?["attempts"].as_array().unwrap().is_empty());
    Ok(())
}

#[test]
fn batch_reserve_survives_project_override_and_late_worker_receipts() -> Result<()> {
    let (_dir, h, p) = setup()?;
    let start = now();
    let reset = start + 60000;
    let weekly = start + 8 * 60000;
    let mut project = h.project(&p)?;
    project["usagePlan"] = json!({"mode":"unrestricted"});
    let g = json!({"usagePlan":{"mode":"custom","assigned":{"reserve":15}}});
    h.write(|tx| {
        let r=json!({"origin":"assigned"});
        let task=json!({"role":"implementer"});
        limits::observe(tx, &json!({"limits":{"primary":{"used_percent":86,"resets_at":reset},"secondary":{"used_percent":87,"resets_at":weekly}}}))?;
        assert_eq!(limits::usage(tx,&g,&project,&task,&r,start)?.map(|h|h.until),Some(weekly));
        limits::observe(tx, &json!({"limits":{"primary":{"used_percent":26,"resets_at":reset}}}))?;
        assert_eq!(limits::usage(tx,&g,&project,&task,&r,start)?.map(|h|h.until),Some(weekly));
        assert_eq!(limits::summary(tx,&p)?["provider"]["limits"]["primary"]["used_percent"],86);
        assert!(limits::usage(tx,&g,&project,&task,&r,weekly)?.is_none());
        assert!(limits::usage(tx,&g,&project,&json!({"role":"coordinator"}),&r,start)?.is_none());
        assert!(limits::usage(tx,&g,&project,&json!({"role":"verification"}),&r,start)?.is_none());
        assert!(limits::usage(tx,&g,&project,&task,&json!({"origin":"proactive"}),start)?.is_none());
        limits::observe(tx, &json!({"limits":{"primary":{"used_percent":4,"resets_at":weekly+9000}}}))?;
        assert_eq!(limits::summary(tx,&p)?["provider"]["limits"]["primary"]["used_percent"],4);
        Ok(())
    })
}

#[test]
fn repeat_is_bounded_and_only_success_can_schedule_a_new_run() -> Result<()> {
    let (dir, h, p) = setup()?;
    apply(&h, &p, &configure(), true)?;
    let mut spec = serde_json::to_value(goal("tests", "src/test.gd"))?;
    spec["schedule"] = json!({"afterHours":2,"intervalHours":24,"total":2});
    let request: GoalChange = serde_json::from_value(spec)?;
    let prompt = request.prompt("fixture").unwrap();
    assert!(prompt.contains("2 runs") && prompt.contains("24 hours"));
    assert!(apply(&h, &p, &request, false).is_err());
    apply(&h, &p, &request, true)?;
    let first = h.snapshot()?["goals"][0].clone();
    let due = n(&first, "nextAt");
    assert!(due > now() + 7_000_000);
    assert_eq!(h.write(|tx| goals::dispatch(tx, due - 1))?, 0);
    assert_eq!(h.write(|tx| goals::dispatch(tx, due))?, 1);
    let day = 86_400_000;
    assert_eq!(h.write(|tx| goals::dispatch(tx, due + 10 * day))?, 0);
    let finish = |h: &Harness, status: &str| {
        h.write(|tx| {
            let g = tx.get("goals", s(&first, "id"))?;
            let mut r = tx.get("runs", s(&g, "run"))?;
            r["status"] = json!(status);
            if status == "completed" {
                r["technical"] = json!("verified");
                for mut t in plan::for_run(tx, &r)? {
                    t["status"] = json!("completed");
                    tx.put("tasks", &t)?;
                }
            }
            tx.put("runs", &r)
        })
    };
    finish(&h, "blocked")?;
    assert_eq!(h.write(|tx| goals::dispatch(tx, due + 11 * day))?, 0);
    finish(&h, "completed")?;
    assert_eq!(h.write(|tx| goals::dispatch(tx, due + 12 * day))?, 0);
    let next = h.snapshot()?["goals"][0].clone();
    assert_eq!(n(&next, "nextAt"), due + 13 * day);
    assert_eq!(next["status"], "pending");
    drop(h);
    let h = Harness::open(&dir.path().join("profile"))?;
    assert_eq!(h.write(|tx| goals::dispatch(tx, due + 20 * day))?, 0);
    h.write(|tx| {
        let mut settings = tx.get("settings", "global")?;
        assert!(yes(&settings, "pauseProactive"));
        settings["pauseProactive"] = json!(false);
        tx.put("settings", &settings)
    })?;
    assert_eq!(h.write(|tx| goals::dispatch(tx, due + 13 * day - 1))?, 0);
    assert_eq!(h.write(|tx| goals::dispatch(tx, due + 20 * day))?, 1);
    let second = h.snapshot()?["goals"][0].clone();
    assert_ne!(second["run"], next["previous"]);
    assert_eq!(second["started"], 2);
    finish(&h, "completed")?;
    assert_eq!(h.write(|tx| goals::dispatch(tx, due + 50 * day))?, 0);
    assert_eq!(h.snapshot()?["goals"][0]["status"], "completed");
    Ok(())
}

#[test]
fn recurring_goals_need_a_fixed_scope_and_stop_on_cancel_or_policy_change() -> Result<()> {
    let (_dir, h, p) = setup()?;
    let mut spec = serde_json::to_value(goal("tests", "src/test.gd"))?;
    spec["schedule"] = json!({"afterHours":0,"intervalHours":1,"total":3});
    let request: GoalChange = serde_json::from_value(spec.clone())?;
    assert!(apply(&h, &p, &request, true).is_err());
    apply(&h, &p, &configure(), true)?;
    for (delay, interval, count) in [(0, 0, 2), (0, 1, 32), (0, 1, 0), (0, 1, 1), (721, 0, 1)] {
        spec["schedule"] = json!({"afterHours":delay,"intervalHours":interval,"total":count});
        assert!(apply(&h, &p, &serde_json::from_value(spec.clone())?, true).is_err());
    }
    apply(&h, &p, &request, true)?;
    let start = now();
    assert_eq!(h.write(|tx| goals::dispatch(tx, start))?, 1);
    let mut r = h.snapshot()?["runs"][0].clone();
    r["status"] = json!("cancelled");
    h.write(|tx| tx.put("runs", &r))?;
    assert_eq!(h.write(|tx| goals::dispatch(tx, start + 86_400_000))?, 0);
    assert_eq!(h.snapshot()?["goals"][0]["status"], "cancelled");
    apply(&h, &p, &request, true)?;
    apply(
        &h,
        &p,
        &GoalChange {
            version: 1,
            ..configure()
        },
        true,
    )?;
    assert_eq!(h.write(|tx| goals::dispatch(tx, start + 86_400_000))?, 0);
    assert!(
        h.snapshot()?["goals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["status"] == "paused")
    );
    Ok(())
}

fn window_request(total: u8, hours: u16) -> Result<GoalChange> {
    let mut spec = serde_json::to_value(goal("tests", "src/timed"))?;
    spec["schedule"] = json!({"afterHours":0,"intervalHours":if total==1 {0} else {1},"total":total,"windowHours":hours});
    Ok(serde_json::from_value(spec)?)
}

#[test]
fn window_expired_during_sleep_never_starts_or_accumulates_runs() -> Result<()> {
    let (_dir, h, p) = setup()?;
    apply(&h, &p, &configure(), true)?;
    for hours in [0, 721] {
        assert!(apply(&h, &p, &window_request(1, hours)?, true).is_err());
    }
    let request = window_request(1, 8)?;
    assert!(
        request
            .prompt("fixture")
            .unwrap()
            .contains("8 hours after eligibility")
    );
    apply(&h, &p, &request, true)?;
    let due = n(&h.snapshot()?["goals"][0], "nextAt");
    assert_eq!(h.write(|tx| goals::dispatch(tx, due + 8 * 3_600_000))?, 0);
    assert_eq!(h.write(|tx| goals::dispatch(tx, due + 72 * 3_600_000))?, 0);
    let snap = h.snapshot()?;
    assert_eq!(snap["goals"][0]["started"], 0);
    assert_eq!(snap["goals"][0]["status"], "paused");
    assert!(snap["runs"].as_array().unwrap().is_empty());
    Ok(())
}

#[test]
fn window_renewal_retains_checkpoint_attempts_manual_pause_and_quota_on_restart() -> Result<()> {
    let (dir, h, p) = setup()?;
    apply(&h, &p, &configure(), true)?;
    let mut request = window_request(2, 2)?;
    apply(&h, &p, &request, true)?;
    let due = n(&h.snapshot()?["goals"][0], "nextAt");
    let end = due + 2 * 3_600_000;
    assert_eq!(h.write(|tx| goals::dispatch(tx, due + 1))?, 1);
    let assigned = h.snapshot()?["goals"][0].clone();
    assert_eq!(n(&assigned, "windowUntil"), end);
    let key = h.write(|tx| {
        let run = tx.get("runs", s(&assigned, "run"))?;
        let mut t = plan::for_run(tx, &run)?[0].clone();
        let key = s(&t, "id").to_owned();
        t["usageWait"] = json!({"since":due,"verifiedUntil":end+9999});
        t["attempts"] = json!(2);
        tx.put("tasks", &t)?;
        for (id, status) in [("manual", "paused"), ("finished", "completed")] {
            t["id"] = json!(id);
            t["status"] = json!(status);
            t["usageWait"] = Value::Null;
            tx.put("tasks", &t)?;
        }
        assert_eq!(goals::dispatch(tx, end - 1)?, 0);
        assert_eq!(tx.get("tasks", &key)?["status"], "queued");
        assert_eq!(goals::dispatch(tx, end)?, 0);
        assert_eq!(tx.get("tasks", &key)?["status"], "paused");
        assert!(goals::valid(tx, &tx.get("projects", &p)?, &run).is_err());
        Ok(key)
    })?;
    drop(h);
    let h = Harness::open(&dir.path().join("profile"))?;
    request.op = "renew".into();
    request.entry = s(&assigned, "id").to_owned();
    request.version = n(&assigned, "version");
    assert!(apply(&h, &p, &request, false).is_err());
    let mut altered = request.clone();
    altered.paths = vec!["src/other".into()];
    assert!(apply(&h, &p, &altered, true).is_err());
    apply(&h, &p, &request, true)?;
    assert!(apply(&h, &p, &request, true).is_err());
    h.write(|tx| {
        let goal = tx.get("goals", &request.entry)?;
        assert_eq!(goal["started"], 1);
        assert_eq!(goal["run"], assigned["run"]);
        assert!(!yes(&goal, "windowExpired"));
        let run = tx.get("runs", s(&goal, "run"))?;
        goals::valid(tx, &tx.get("projects", &p)?, &run)?;
        let t = tx.get("tasks", &key)?;
        assert_eq!(t["status"], "queued");
        assert_eq!(t["attempts"], 2);
        assert_eq!(t["usageWait"]["since"], due);
        assert!(t["usageWait"]["verifiedUntil"].is_null());
        assert_eq!(tx.get("tasks", "manual")?["status"], "paused");
        assert_eq!(tx.get("tasks", "finished")?["status"], "completed");
        assert_eq!(tx.list("runs")?.len(), 1);
        assert!(tx.list("attempts")?.is_empty());
        Ok(())
    })
}

#[test]
fn held_goals_reserve_only_overlapping_paths() -> Result<()> {
    for state in ["paused", "interrupted", "blocked", "ready_to_test"] {
        let (_dir, h, p) = setup()?;
        apply(&h, &p, &configure(), true)?;
        apply(&h, &p, &goal("tests", "src/model"), true)?;
        assert_eq!(h.write(|tx| goals::dispatch(tx, now()))?, 1);
        h.write(|tx| {
            let mut run = tx.list("runs")?.remove(0);
            for mut t in plan::for_run(tx, &run)? {
                t["status"] = json!(state);
                tx.put("tasks", &t)?;
            }
            if state == "ready_to_test" {
                run["status"] = json!(state);
                tx.put("runs", &run)
            } else {
                crate::scheduler::aggregate(tx, &mut run)
            }
        })?;
        apply(&h, &p, &goal("bugs", "src/model/overlap"), true)?;
        apply(&h, &p, &goal("tests", "src/other"), true)?;
        assert_eq!(h.write(|tx| goals::dispatch(tx, now()))?, 1);
        let snap = h.snapshot()?;
        let goals = snap["goals"].as_array().unwrap();
        assert!(
            goals
                .iter()
                .any(|g| g["paths"][0] == "src/model/overlap" && g["status"] == "pending")
        );
        assert!(
            goals
                .iter()
                .any(|g| g["paths"][0] == "src/other" && g["status"] == "assigned")
        );
    }
    Ok(())
}

#[test]
fn changed_previous_occurrence_cannot_authorize_a_late_repeat() -> Result<()> {
    for (field, value) in [
        ("status", json!("reopened")),
        ("technical", json!("superseded")),
        ("commit", json!("replacement")),
        ("revision", json!(2)),
        ("goalVersion", json!(99)),
    ] {
        let (_dir, h, p) = setup()?;
        apply(&h, &p, &configure(), true)?;
        apply(&h, &p, &window_request(2, 2)?, true)?;
        h.write(|tx| {
            let at = now();
            assert_eq!(goals::dispatch(tx, at)?, 1);
            let mut run = tx.list("runs")?.remove(0);
            run["status"] = json!("completed");
            run["technical"] = json!("verified");
            run["commit"] = json!("original");
            for mut t in plan::for_run(tx, &run)? {
                t["status"] = json!("completed");
                tx.put("tasks", &t)?;
            }
            tx.put("runs", &run)?;
            assert_eq!(goals::dispatch(tx, at)?, 0);
            let queued = tx.list("goals")?.remove(0);
            assert_eq!(queued["status"], "pending");
            run[field] = value;
            tx.put("runs", &run)?;
            assert_eq!(goals::dispatch(tx, n(&queued, "nextAt"))?, 0);
            let paused = tx.list("goals")?.remove(0);
            assert_eq!(paused["status"], "paused", "{field}");
            assert_eq!(paused["started"], 1);
            assert!(s(&paused, "reason").contains("previous occurrence"));
            assert_eq!(tx.list("runs")?.len(), 1);
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn reordered_windows_paths_do_not_duplicate_an_active_goal() -> Result<()> {
    let (_dir, h, p) = setup()?;
    apply(&h, &p, &configure(), true)?;
    let mut request = goal("tests", "src/one");
    request.paths.push("src/two".into());
    apply(&h, &p, &request, true)?;
    request.paths = vec!["src/TWO".into(), "src/one".into()];
    assert!(
        apply(&h, &p, &request, true)
            .unwrap_err()
            .to_string()
            .contains("already active")
    );
    assert_eq!(h.snapshot()?["goals"].as_array().unwrap().len(), 1);
    Ok(())
}

#[test]
fn recovered_commit_without_verification_cannot_repeat() -> Result<()> {
    let (_dir, h, p) = setup()?;
    apply(&h, &p, &configure(), true)?;
    apply(&h, &p, &window_request(2, 2)?, true)?;
    h.write(|tx| {
        assert_eq!(goals::dispatch(tx, now())?, 1);
        let mut run = tx.list("runs")?.remove(0);
        run["status"] = json!("completed");
        run["commit"] = json!("recovered");
        run["technical"] = json!("stale");
        tx.put("runs", &run)?;
        assert_eq!(goals::dispatch(tx, now())?, 0);
        let g = tx.list("goals")?.remove(0);
        assert_eq!(g["status"], "paused");
        assert_eq!(g["started"], 1);
        assert!(s(&g, "reason").contains("verification"));
        Ok(())
    })
}
