//! Crash and contention cases use persisted tasks and the real scheduler.
//! Only planner and author responses are supplied by the test.
use super::*;
use mixed::{finish_edits, reopen};

fn submit(f: &Lab, p: &Value, chat: &str, opts: Value) -> Result<Value> {
    Ok(f.h.apply(serde_json::from_value(
        json!({"id":id(),"project":p,"chat":chat,"branch":format!("branch-{chat}"),"expected":0,
        "action":{"kind":"send","text":"Update the assigned notes.","options":opts}}),
    )?)?["run"]
        .clone())
}

fn resume_on_open(f: &Lab, auto: bool) -> Result<()> {
    f.h.write(|tx| {
        let mut settings = tx.get("settings", "global")?;
        settings["resumeAssigned"] = json!(auto);
        tx.put("settings", &settings)
    })
}

fn resume(f: &Lab, job: &Job) -> Result<()> {
    f.h.write(|tx| {
        let mut r = tx.get("runs", s(&job.run, "id"))?;
        plan::control(tx, &job.project, &mut r, None, "resume")
    })
}

#[test]
fn busy_parent_keeps_both_worktrees_and_side_reply_rechecks_access_at_commit() -> Result<()> {
    use std::{sync::mpsc, time::Duration};
    let (f, p) = Lab::project()?;
    f.h.write(|tx| {
        let mut settings = tx.get("settings", "global")?;
        settings["workers"] = json!(2);
        tx.put("settings", &settings)
    })?;
    let run = submit(&f, &p, "notes", json!({
        "mode":"swarm", "count":2, "access":"write", "assignments":[
            {"objective":"Write the first note","paths":["first.md"]},
            {"objective":"Write the second note","paths":["second.md"]}
        ]
    }))?;
    let first = f.claim("implementer")?;
    let second = f.h.write(|tx| queue::claim(tx, 1))?.context("second worker")?;
    assert_eq!(second.task["role"], "implementer");
    let ask = |model: bool, expected: i64| -> Result<()> {
        f.h.apply(serde_json::from_value(json!({
            "id":id(), "project":p, "chat":"notes", "branch":"branch-notes", "expected":1,
            "action":{"kind":"askSide","question":{
                "chat":"aside", "run":run, "revision":first.run["revision"], "expected":expected,
                "text":"Which notes are in progress?", "model":model
            }}
        }))?)?;
        Ok(())
    };
    let base = baseline(&f.repo)?;
    f.h.write(|tx| {
        let mut parent = tx.get("runs", s(&first.run, "id"))?;
        parent["base"] = json!(base);
        tx.put("runs", &parent)
    })?;
    // Two real checkouts and file writes. Rendezvous while both leases are
    // active, then release one worker at a time. No external provider.
    let (ready, active) = mpsc::channel();
    let (end_a, hold_a) = mpsc::channel();
    let (end_b, hold_b) = mpsc::channel();
    let timeout = Duration::from_secs(30);
    let write = |job: &Job, hold: mpsc::Receiver<()>| -> Result<()> {
        let files = plan::paths(&job.task);
        let mut copy = isolate(&f.repo, &f.trees, &id(), &base, &files)?;
        fs::write(copy.path.join(&files[0]), "Test note\n")?;
        f.h.progress(job, Progress::Output("Writing a note".to_owned()))?;
        ready.send(copy.path.clone())?;
        hold.recv_timeout(timeout)?;
        let patch = collect(&mut copy)?;
        f.h.finish(job, Ok(json!({"text":"Note written","patch":patch})))
    };
    std::thread::scope(|scope| -> Result<()> {
        let a = scope.spawn(|| write(&first, hold_a));
        let b = scope.spawn(|| write(&second, hold_b));
        let paths = [active.recv_timeout(timeout)?, active.recv_timeout(timeout)?];
        assert_ne!(paths[0], paths[1]);
        assert!(paths.iter().all(|path| path.join("first.md").exists() ^ path.join("second.md").exists()));
        let before = f.h.write(|tx| tx.get("runs", s(&first.run, "id")))?;
        ask(true, 0)?;
        assert!(f.h.write(|tx| queue::claim(tx, 2))?.is_none());
        ask(false, 1)?;
        f.h.write(|tx| {
            for job in [&first, &second] {
                job.check(tx)?;
            }
            assert_eq!(tx.get("runs", s(&first.run, "id"))?, before);
            assert_eq!(tx.list("attempts")?.len(), 2);
            assert!(tx.scoped("messages", p.as_str().unwrap(), Some("aside"))?
                .iter().any(|m| yes(m, "local") && s(m, "text").contains("working")));
            Ok(())
        })?;
        end_a.send(())?;
        a.join().unwrap()?;
        let side = f.h.write(|tx| queue::claim(tx, 1))?.context("spare slot")?;
        assert_eq!(side.run["chat"], "aside");
        assert_eq!(side.run["options"]["access"], "read");
        f.h.progress(&side, Progress::Output("in-flight text".into()))?;
        f.h.write(|tx| crate::side::check_reply(tx, &side.run, &side.run))?;
        // Permission changes after the last worker poll and before the
        // response is committed. The late answer must never enter history.
        f.h.write(|tx| {
            let mut completed = tx.get("tasks", s(&first.task, "id"))?;
            assert_eq!(completed["status"], "completed");
            completed["denied"] = json!(["read"]);
            tx.put("tasks", &completed)
        })?;
        f.h.finish(&side, Ok(json!({"text":"stale response"})))?;
        end_b.send(())?;
        b.join().unwrap()?;
        f.h.write(|tx| {
            assert_eq!(tx.get("tasks", s(&side.task, "id"))?["status"], "blocked");
            assert!(!tx.list("messages")?.iter().any(|m| m["text"] == "stale response"));
            assert!(!tx.list("attempts")?.iter().any(|a| a["text"] == "stale response"));
            assert!(tx.get("attempts", s(&side.attempt, "id"))?["text"].is_null());
            assert_eq!(tx.0.query_row("SELECT count(*) FROM leases", [], |r| r.get::<_, i64>(0))?, 0);
            Ok(())
        })
    })?;
    let f = reopen(f)?;
    f.h.write(|tx| {
        for job in [&first, &second] {
            let task = tx.get("tasks", s(&job.task, "id"))?;
            assert_eq!(task["status"], "completed");
            assert!(task["patch"].is_object());
            assert_eq!(task["attempts"], 1);
        }
        assert_eq!(tx.list("attempts")?.len(), 3);
        Ok(())
    })?;
    assert_eq!(baseline(&f.repo)?.sha, base.sha);
    Ok(())
}

fn proposal(last: &str) -> Value {
    json!({"text":json!({"tasks":[
        {"objective":"Write the first note","paths":["first.md"]},
        {"objective":"Write the second note","paths":[last],"after":[1]}
    ]}).to_string()})
}

#[test]
fn restart_preserves_partial_work_without_replaying_it_or_stopping_siblings() -> Result<()> {
    for output in [true,false] {
        let (f,p) = Lab::project()?;
        resume_on_open(&f,true)?;
        submit(&f,&p,"partial",json!({"mode":"swarm","access":"read","count":2,"route":"queue"}))?;
        let first = f.claim("researcher")?;
        let event = if output {
            Progress::Output("Initial findings".into())
        } else {
            Progress::Metrics(json!({"groups":{"inspect":[1,0,0,2]},"recent":[]}))
        };
        f.h.progress(&first,event)?;
        let f = reopen(f)?;
        f.h.write(|tx| {
            let task = tx.get("tasks",s(&first.task,"id"))?;
            assert_eq!(task["status"],"paused");
            assert_ne!(task["trayPaused"],true);
            assert!(s(&task,"reason").contains("Automatic retry stopped"));
            Ok(())
        })?;
        let other = f.claim("researcher")?;
        assert_ne!(other.task["id"],first.task["id"]);
        assert!(f.h.write(|tx|queue::claim(tx,0))?.is_none());
    }
    Ok(())
}

#[test]
fn planner_graph_and_completion_are_one_recoverable_commit() -> Result<()> {
    for (auto, last) in [
        (true, "second.md"),
        (true, "changed.md"),
        (false, "second.md"),
        (false, "changed.md"),
    ] {
        let (f, p) = Lab::project()?;
        resume_on_open(&f, auto)?;
        submit(
            &f,
            &p,
            "planning",
            json!({"mode":"swarm","count":2,"access":"write"}),
        )?;
        let original = f.claim("planner")?;
        // Abort the final task write only if child rows already exist. An
        // independent transaction could otherwise expose those rows on reopen.
        f.h.write(|tx| {
            tx.0.execute_batch(
                "CREATE TEMP TRIGGER stop_finish BEFORE UPDATE ON records
                WHEN NEW.collection='tasks' AND json_extract(NEW.body,'$.role')='planner'
                AND json_extract(NEW.body,'$.status')='completed'
                AND (SELECT COUNT(*) FROM records WHERE collection='tasks')=6
                BEGIN SELECT RAISE(ABORT,'interrupted after graph'); END;",
            )?;
            Ok(())
        })?;
        let failure =
            f.h.finish(&original, Ok(proposal("second.md")))
                .expect_err("graph and planner completion were not committed together");
        assert!(format!("{failure:#}").contains("interrupted after graph"));
        let f = reopen(f)?;
        let before = f.h.write(|tx| plan::for_run(tx, &original.run))?;
        assert_eq!(before.len(), 1);
        assert_eq!(
            before[0]["status"],
            if auto { "queued" } else { "interrupted" }
        );
        if !auto {
            assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
            resume(&f, &original)?;
        }
        let retry = f.claim("planner")?;
        assert_ne!(original.attempt["id"], retry.attempt["id"]);
        f.h.finish(&original, Ok(proposal("stale.md")))?;
        f.h.finish(&retry, Ok(proposal(last)))?;
        f.h.finish(&retry, Ok(proposal("duplicate.md")))?;
        let f = reopen(f)?;
        if !auto {
            resume(&f, &retry)?;
        }
        f.h.write(|tx| {
            let rows = plan::for_run(tx, &retry.run)?;
            let roles: Vec<_> = rows.iter().map(plan::role).collect();
            assert_eq!(
                roles,
                [
                    "planner",
                    "implementer",
                    "implementer",
                    "verification",
                    "critic",
                    "coordinator"
                ]
            );
            assert_eq!(rows[0]["status"], "completed");
            assert_eq!(
                tx.get("attempts", s(&retry.attempt, "id"))?["status"],
                "completed"
            );
            assert_eq!(rows[1]["paths"], json!(["first.md"]));
            assert_eq!(rows[2]["paths"], json!([last]));
            assert_eq!(
                rows[2]["dependencies"],
                json!([rows[0]["id"], rows[1]["id"]])
            );
            assert_eq!(
                rows[3]["dependencies"],
                json!([rows[1]["id"], rows[2]["id"]])
            );
            assert_eq!(rows[4]["dependencies"], json!([rows[3]["id"]]));
            assert_eq!(rows[5]["dependencies"], json!([rows[4]["id"]]));
            assert_eq!(
                tx.0.query_row("SELECT count(*) FROM leases", [], |row| row
                    .get::<_, i64>(0))?,
                0
            );
            Ok(())
        })?;
        let first = f.claim("implementer")?;
        assert!(f.h.write(|tx| queue::claim(tx, 1))?.is_none());
        finish_edits(&f, &first, &[("first.md", "one\n")])?;
        let second = f.claim("implementer")?;
        finish_edits(&f, &second, &[(last, "two\n")])?;
        let verify = f.claim("verification")?;
        assert!(f.h.write(|tx| queue::claim(tx, 1))?.is_none());
        if auto && last == "changed.md" {
            mixed::remote(&f)?;
            let measured = f.h.verify_candidate(&verify)?;
            let decision = mixed::reviewed(&f, verify, measured)?;
            let accepted = f.h.accept(&decision)?;
            f.h.finish(&decision, Ok(accepted))?;
            let f = reopen(f)?;
            let receipts = f.h.write(|tx| tx.list("receipts"))?;
            assert_eq!(
                receipts
                    .iter()
                    .filter(|v| v["kind"] == "integration")
                    .count(),
                1
            );
            assert_eq!(receipts.iter().filter(|v| v["kind"] == "push").count(), 1);
            assert_eq!(mixed::tip(&f)?, baseline(&f.repo)?.sha);
            assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
        }
    }
    Ok(())
}

#[test]
fn invalid_last_assignment_does_not_leave_a_partial_graph() -> Result<()> {
    let (f, p) = Lab::project()?;
    submit(
        &f,
        &p,
        "bad",
        json!({"mode":"swarm","count":2,"access":"write"}),
    )?;
    let job = f.claim("planner")?;
    f.h.finish(&job, Ok(proposal("first.md")))?;
    let tasks = f.h.write(|tx| plan::for_run(tx, &job.run))?;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["status"], "blocked");
    assert!(s(&tasks[0], "reason").contains("Conflicting ownership"));
    assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
    Ok(())
}

fn sequence(first: &str, second: &str, mode: &str) -> Value {
    json!({"mode":"swarm","count":2,"access":"write","workerModes":{"1":mode},"assignments":[
        {"objective":"Write the first note","paths":[first]},
        {"objective":"Review and write the other note","paths":[second],"after":[1]}]})
}

#[test]
fn interrupted_mode_changes_require_explicit_resume_even_for_dependents() -> Result<()> {
    for (before, after) in [("standard", "persistent"), ("persistent", "standard")] {
        let (f, p) = Lab::project()?;
        resume_on_open(&f, false)?;
        submit(&f, &p, "config", sequence("one.md", "two.md", before))?;
        let job = f.claim("implementer")?;
        assert_eq!(job.task["resolvedMode"], before);
        let f = reopen(f)?;
        f.h.apply(serde_json::from_value(
            json!({"id":id(),"project":p,"chat":"config","branch":"branch-config","expected":1,
            "action":{"kind":"setMode","task":job.task["id"],"revision":1,"mode":after}}),
        )?)?;
        for pass in 0..2 {
            assert!(
                f.h.write(|tx| queue::claim(tx, 0))?.is_none(),
                "mode change started a worker"
            );
            f.h.write(|tx| {
                let tasks = plan::for_run(tx, &job.run)?;
                assert_eq!(tasks.len(), 5);
                assert!(tasks.iter().all(|t| t["status"] == "interrupted"));
                assert_eq!(tx.list("attempts")?.len(), 1);
                Ok(())
            })?;
            if pass == 0 {
                f.h.recover()?;
            }
        }
        resume(&f, &job)?;
        let next = f.claim("implementer")?;
        assert_eq!(next.task["id"], job.task["id"]);
        assert_eq!(next.attempt["resolvedMode"], after);
        assert_eq!(next.attempt["effort"].is_null(), after == "persistent");
        assert!(f.h.write(|tx| queue::claim(tx, 1))?.is_none());
    }
    Ok(())
}

#[test]
fn opposite_file_dependencies_retain_both_contributions_and_bound_the_wait() -> Result<()> {
    for reverse in [false, true] {
        let (f, p) = Lab::project()?;
        resume_on_open(&f, true)?;
        let mut work = [("east", "a.txt", "b.txt"), ("west", "b.txt", "a.txt")];
        if reverse {
            work.reverse();
        }
        for (chat, a, b) in work {
            submit(&f, &p, chat, sequence(a, b, "standard"))?;
        }
        let left = f.claim("implementer")?;
        let right = f.claim("implementer")?;
        assert_ne!(left.task["run"], right.task["run"]);
        assert_eq!((n(&left.task, "number"), n(&right.task, "number")), (1, 1));
        for j in [&right, &left] {
            let file = plan::paths(&j.task);
            finish_edits(&f, j, &[(&file[0], "retained contribution\n")])?;
        }
        let f = reopen(f)?;
        submit(
            &f,
            &p,
            "other",
            json!({"mode":"solo","access":"write","paths":["independent.md"]}),
        )?;
        let mut claimed = Vec::new();
        for _ in 0..3 {
            if let Some(next) = f.h.write(|tx| queue::claim(tx, claimed.len()))? {
                claimed.push(next);
            }
        }
        assert!(claimed.iter().any(|j| j.task["chat"] == "other"));
        assert_eq!(
            claimed.len(),
            2,
            "one run should progress alongside unrelated work"
        );
        let next = claimed.iter().find(|j| j.task["chat"] != "other").unwrap();
        assert_eq!(next.task["number"], 2);
        f.h.write(|tx| {
            let mut holds = 0;
            for j in [&left, &right] {
                let all = plan::for_run(tx, &j.run)?;
                assert_eq!(all[0]["status"], "completed");
                assert_eq!(all[0]["attempts"], 1);
                let patch: integration::Patch = serde_json::from_value(all[0]["patch"].clone())?;
                assert_eq!(crate::artifacts::digest(&patch.file)?, patch.digest);
                if all[1]["status"] == "blocked" {
                    assert_eq!(all[1]["attempts"], 0);
                    assert!(s(&all[1], "reason").contains("Retry"));
                    assert_eq!(tx.get("runs", s(&j.run, "id"))?["status"], "blocked");
                    holds += 1;
                }
            }
            assert_eq!(holds, 1);
            assert_eq!(tx.list("attempts")?.len(), 4);
            Ok(())
        })?;
    }
    Ok(())
}

// Inject host samples and rolling-usage time only. SQLite transactions, claims,
// reply reconstruction, lease recovery and profile reopens are real.
#[test]
fn five_day_assigned_workload_obeys_resource_holds_and_recovers_once() -> Result<()> {
    use crate::background::{host::Sample, limits};
    let (mut f, p) = Lab::project()?;
    resume_on_open(&f, true)?;
    let start = now();
    const DAY: i64 = 86_400_000;
    let cap = json!({"usagePlan":{"mode":"custom","assigned":{"dailyTokens":100}}});
    for day in 0..5i64 {
        let stamp = start + day * DAY;
        let chat = format!("daily-{day}");
        submit(
            &f,
            &p,
            &chat,
            json!({"mode":"solo","access":"read","astra":"standard"}),
        )?;
        let mut sample = Sample {
            at: stamp,
            available: Some(512 * 1024 * 1024),
            ac: Some(true),
            ..Default::default()
        };
        assert!(
            f.h.write(|tx| queue::claim_available(tx, 0, &sample))?
                .is_none()
        );
        sample.available = Some(4 * 1024 * 1024 * 1024);
        sample.free = Some(128 * 1024 * 1024);
        assert!(
            f.h.write(|tx| queue::claim_available(tx, 0, &sample))?
                .is_none()
        );
        sample.free = Some(1024 * 1024 * 1024);
        let mut worker =
            f.h.write(|tx| queue::claim_available(tx, 0, &sample))?
                .context("capacity did not release")?;
        assert_eq!(worker.task["chat"], chat);
        let restored = day == 2;
        if restored {
            f.h.turn(&worker, None, false)?;
            let lost = worker;
            f = reopen(f)?;
            worker = f.claim("assistant")?;
            assert_eq!(lost.task["id"], worker.task["id"]);
            assert_ne!(lost.attempt["id"], worker.attempt["id"]);
            f.h.finish(&lost, Ok(json!({"text":"obsolete result"})))?;
        }
        f.h.turn(&worker, None, false)?;
        f.h.finish(
            &worker,
            Ok(json!({"text":format!("Day {day} complete"),"usage":{"total_tokens":100}})),
        )?;
        f.h.write(|tx| {
            let mut attempt = tx.get("attempts", s(&worker.attempt, "id"))?;
            // Place the fixture usage in its simulated daily window.
            attempt["ended"] = json!(stamp);
            tx.put("attempts", &attempt)?;
            let budget =
                |at| limits::usage(tx, &cap, &worker.project, &worker.task, &worker.run, at);
            assert_eq!(
                budget(stamp + DAY - 1)?.context("early release")?.until,
                stamp + DAY
            );
            assert!(budget(stamp + DAY)?.is_none());
            assert_eq!(
                tx.scoped("messages", p.as_str().unwrap(), Some(&chat))?
                    .len(),
                2
            );
            assert_eq!(
                tx.0.query_row("SELECT COUNT(*) FROM leases", [], |row| row
                    .get::<_, i64>(0))?,
                0
            );
            assert_eq!(
                tx.0.query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0))?,
                "ok"
            );
            Ok(())
        })?;
        f.h.shutdown()?;
        f = reopen(f)?;
        assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
        let state = f.h.snapshot()?;
        let attempts = state["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), (day + 1 + i64::from(day >= 2)) as usize);
        assert_eq!(
            attempts
                .iter()
                .filter(|a| a["status"] == "interrupted")
                .count(),
            usize::from(day >= 2)
        );
        assert!(
            state["runs"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["status"] == "completed")
        );
        println!(
            "Daily replay {}",
            json!({"hour":(day+1)*24,"interruption":restored,"holds":2,"attempts":attempts.len(),"runs":day+1,"replies":day+1,"leases":0,"budgetExpiryMs":DAY})
        );
    }
    Ok(())
}

#[test]
fn failed_completion_recovers_on_the_running_supervisor() -> Result<()> {
    let (f, p) = Lab::project()?;
    submit(
        &f,
        &p,
        "planning",
        json!({"mode":"swarm","count":2,"access":"write"}),
    )?;
    let job = f.claim("planner")?;
    f.h.write(|tx| {
        tx.0.execute_batch(
            "CREATE TEMP TRIGGER fail_graph BEFORE UPDATE ON records
       WHEN NEW.collection='tasks' AND json_extract(NEW.body,'$.role')='planner'
       AND json_extract(NEW.body,'$.status')='completed'
       AND (SELECT COUNT(*) FROM records WHERE collection='tasks')=6
       BEGIN SELECT RAISE(ABORT,'hold completion'); END;",
        )?;
        Ok(())
    })?;
    let err = f.h.finish(&job, Ok(proposal("second.md"))).unwrap_err();
    assert!(format!("{err:#}").contains("hold completion"));
    let notice = f.h.tick().expect_err("Missing live recovery notice");
    assert!(notice.to_string().contains("Saving a finished worker"));
    f.h.write(|tx| {
        assert_eq!(plan::for_run(tx, &job.run)?.len(), 1);
        assert!(
            tx.0.query_row(
                "SELECT count(*) FROM leases WHERE token=?",
                [s(&job.attempt, "id")],
                |r| r.get::<_, i64>(0)
            )? > 0
        );
        assert!(
            s(&tx.get("tasks", s(&job.task, "id"))?, "reason").contains("Saving a finished worker")
        );
        Ok(())
    })?;
    // Independent work can still finish while this transaction is unavailable.
    submit(&f, &p, "parallel", json!({"access":"read"}))?;
    let peer = f.claim("assistant")?;
    f.h.finish(&peer, Ok(json!({"text":"Independent reply"})))?;
    f.h.write(|tx| {
        tx.0.execute_batch("DROP TRIGGER fail_graph")?;
        // Hold new work during this tick. Never dispatch a real worker from this test.
        tx.put(
            "captures",
            &json!({"id":"busy","status":"running","request":{"performance":true}}),
        )
    })?;
    std::thread::sleep(std::time::Duration::from_millis(1150));
    f.h.tick()?;
    f.h.tick()?;
    f.h.write(|tx| {
        let rows = plan::for_run(tx, &job.run)?;
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0]["status"], "completed");
        assert_eq!(rows[1]["paths"], json!(["first.md"]));
        assert_eq!(rows[2]["paths"], json!(["second.md"]));
        assert_eq!(
            tx.get("attempts", s(&job.attempt, "id"))?["status"],
            "completed"
        );
        assert_eq!(tx.list("attempts")?.len(), 2);
        assert_eq!(
            tx.0.query_row("SELECT count(*) FROM leases", [], |r| r.get::<_, i64>(0))?,
            0
        );
        tx.put("captures", &json!({"id":"busy","status":"completed"}))
    })?;
    let first = f.claim("implementer")?;
    assert_eq!(first.task["paths"], json!(["first.md"]));
    assert!(f.h.write(|tx| queue::claim(tx, 1))?.is_none());
    Ok(())
}

#[test]
fn persistent_result_failure_releases_only_the_affected_reservation() -> Result<()> {
    let (f, p) = Lab::project()?;
    submit(
        &f,
        &p,
        "reject",
        json!({"mode":"swarm","count":2,"access":"write"}),
    )?;
    let job = f.claim("planner")?;
    submit(&f, &p, "separate", json!({"access":"read"}))?;
    let other = f.claim("assistant")?;
    f.h.write(|tx| {
        tx.0.execute_batch(
            "CREATE TEMP TRIGGER reject_completion BEFORE UPDATE ON records
       WHEN NEW.collection='tasks' AND json_extract(NEW.body,'$.role')='planner'
       AND json_extract(NEW.body,'$.status')='completed'
       BEGIN SELECT RAISE(ABORT,'blocked completion'); END;",
        )?;
        Ok(())
    })?;
    let result = proposal("second.md");
    assert!(f.h.finish(&job, Ok(result.clone())).is_err());
    // Force the five save opportunities without sleeping through backoff.
    for _ in 0..4 {
        assert!(f.h.retry_completions(true).is_err());
    }
    f.h.retry_completions(true)?;
    f.h.write(|tx| {
        let rows = plan::for_run(tx, &job.run)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["status"], "blocked");
        assert!(s(&rows[0], "reason").contains("Retry"));
        let attempt = tx.get("attempts", s(&job.attempt, "id"))?;
        assert_eq!(attempt["text"], result["text"]);
        assert_eq!(attempt["status"], "blocked");
        assert_eq!(
            tx.0.query_row(
                "SELECT count(*) FROM leases WHERE token=?",
                [s(&attempt, "id")],
                |r| r.get::<_, i64>(0)
            )?,
            0
        );
        other.check(tx)?;
        Ok(())
    })?;
    f.h.finish(&other, Ok(json!({"text":"unaffected"})))?;
    let f = reopen(f)?;
    assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
    assert_eq!(f.h.write(|tx| tx.list("attempts"))?.len(), 2);
    Ok(())
}
