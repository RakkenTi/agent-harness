use super::*;
const HIGH: &str = "chatgpt-astra-high";
const PERSISTENT: &str = "chatgpt-astra-persistent";
const ULTRA: &str = "chatgpt-astra-ultra";

fn team_policy() -> Value {
    let mut p = policy(&["native"]);
    p["teams"] = json!([{
        "id":"code","name":"Development",
        "roles":[{"role":"implementer","order":["google-neon",HIGH]}],
        "workers":[{"worker":"art","order":[PERSISTENT,"native"]},{"worker":"tools","order":[ULTRA]}]
    }]);
    p["defaultTeam"] = json!("code");
    p["overrides"] = json!([{"project":"project","order":["chatgpt-astra-max"]}]);
    p
}

fn member(id: &str, worker: &str) -> Job {
    Job {
        worker: Some(worker.into()),
        revision: Some(1),
        ..job(id)
    }
}

#[test]
fn presets_reload_rename_duplicate_delete_and_never_copy_authority() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("teams.sqlite");
    let db = Connection::open(&path)?;
    let p = team_policy();
    for field in [
        "allowPrivate",
        "allowOverage",
        "project",
        "token",
        "apiKey",
        "capabilities",
    ] {
        let mut invalid = p.clone();
        invalid["teams"][0][field] = json!("invalid");
        assert!(save(&db, &invalid).is_err());
    }
    let mut invalid = p.clone();
    invalid["teams"][0]["workers"][1]["worker"] = json!("art");
    assert!(save(&db, &invalid).is_err());
    save(&db, &p)?;
    drop(db);
    let db = Connection::open(&path)?;
    let saved = settings(&db, json!({"op":"get"}))?;
    assert_eq!(saved["policy"], p);
    let mut other = member("other", "art");
    other.project = "second".into();
    let offers = [free(PERSISTENT, NOW), free("native", NOW)];
    ticket(reserve(&db, &other, &offers, NOW)?, PERSISTENT);
    other.id = "private".into();
    other.private = true;
    paused(reserve(&db, &other, &offers, NOW)?);

    let mut edit = saved["policy"].clone();
    let mut duplicate = edit["teams"][0].clone();
    duplicate["id"] = json!("two");
    edit["teams"].as_array_mut().unwrap().push(duplicate);
    assert!(save(&db, &edit).is_err());
    edit["teams"][1]["name"] = json!("Graphics");
    edit["teams"][0]["name"] = json!("Coding");
    edit["teams"][1]["workers"][0]["order"] = json!([ULTRA]);
    edit["defaultTeam"] = json!("two");
    save(&db, &edit)?;
    assert!(settings(&db, json!({"op":"save","expected":1,"policy":p})).is_err());
    paused(reserve(&db, &member("stale", "art"), &offers, NOW)?);
    let mut current = member("current", "art");
    current.revision = Some(2);
    ticket(reserve(&db, &current, &[free(ULTRA, NOW)], NOW)?, ULTRA);
    current.team = Some("code".into());
    current.id = "original".into();
    ticket(reserve(&db, &current, &offers, NOW)?, PERSISTENT);
    edit["teams"].as_array_mut().unwrap().pop();
    assert!(save(&db, &edit).is_err());
    edit.as_object_mut().unwrap().remove("defaultTeam");
    save(&db, &edit)?;
    drop(db);
    let db = Connection::open(&path)?;
    let saved = settings(&db, json!({"op":"get"}))?;
    assert_eq!(saved["policy"], edit);
    assert_eq!(saved["revision"], 3);
    assert_eq!(saved["policy"]["allowPrivate"], json!([]));
    assert_eq!(saved["policy"]["allowOverage"], json!([]));
    Ok(())
}

#[test]
fn preview_and_execution_share_precedence_evidence_and_native_selectors() -> Result<()> {
    let db = Connection::open_in_memory()?;
    save(&db, &team_policy())?;
    let offers = astra_lanes()
        .map(|(id, _)| free(id, NOW))
        .chain([free("native", NOW)])
        .collect::<Vec<_>>();
    assert_eq!(
        astra_lanes().map(|(_, e)| e).collect::<Vec<_>>(),
        ["medium", "high", "xhigh", "max", "ultra", "persistent"]
    );
    assert!(astra_effort("native").is_none() && astra_effort("openai-astra").is_none());
    let preview = |j: &Job| {
        settings_with_evidence(
            &db,
            json!({"op":"preview","expected":1,"role":j.role,
        "project":j.project,"worker":j.worker,"team":j.team,"order":j.order,"job":j.job,
        "private":j.private,"capabilities":j.capabilities}),
            &offers,
            NOW,
        )
    };
    let mut j = member("worker", "art");
    j.order = Some(vec!["chatgpt-astra-xhigh".into()]);
    for (source, id) in [
        ("worker", "chatgpt-astra-xhigh"),
        ("team-worker", PERSISTENT),
        ("team-role", HIGH),
        ("rule", "chatgpt-astra-max"),
        ("default", "native"),
    ] {
        j.id = source.into();
        let before = settings(&db, json!({"op":"get"}))?["recent"].clone();
        let result = preview(&j)?;
        assert_eq!(result["source"], source);
        assert_eq!(result["lane"], id);
        assert_eq!(result["revision"], 1);
        assert_eq!(result["team"], "code");
        if source == "team-role" {
            assert_eq!(result["checks"][0]["status"], "skipped");
            assert_eq!(result["checks"][1]["status"], "ready");
        }
        assert_eq!(settings(&db, json!({"op":"get"}))?["recent"], before);
        let key = ticket(reserve(&db, &j, &offers, NOW)?, id);
        settle(&db, &key, Outcome::Success, &Usage::default(), NOW)?;
        let row = &settings(&db, json!({"op":"get"}))?["recent"][0];
        assert_eq!(row["lane"], id);
        assert_eq!(row["revision"], 1);
        assert_eq!(row["team"], "code");
        assert_eq!(row["worker"], json!(j.worker));
        match source {
            "worker" => j.order = None,
            "team-worker" => j.worker = None,
            "team-role" => j.role = "critic".into(),
            "rule" => j.project = "another".into(),
            _ => {}
        }
    }
    j.order = Some(vec![]);
    assert!(preview(&j)?.get("lane").is_none());
    j.id = "stop".into();
    paused(reserve(&db, &j, &offers, NOW)?);
    j.order = None;
    j.private = true;
    assert!(preview(&j)?.get("lane").is_none());
    assert!(
        settings(
            &db,
            json!({"op":"preview","expected":0,"role":"editor","project":"p"})
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn concurrent_workers_keep_their_own_lanes_during_failover() -> Result<()> {
    use std::{sync::mpsc, time::Duration};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("concurrent.sqlite");
    let db = Connection::open(&path)?;
    save(&db, &team_policy())?;
    let offers = [
        free("google-neon", NOW),
        free(HIGH, NOW),
        free(PERSISTENT, NOW),
        free(ULTRA, NOW),
    ];
    std::thread::scope(|scope| -> Result<()> {
        let mut waiting = Vec::new();
        for (worker, lane) in [("art", PERSISTENT), ("tools", ULTRA)] {
            let (ready, started) = mpsc::channel();
            let (finish, done) = mpsc::channel();
            let path = &path;
            let offers = &offers;
            let thread = scope.spawn(move || -> Result<()> {
                let c = Connection::open(path)?;
                let key = ticket(reserve(&c, &member(worker, worker), offers, NOW)?, lane);
                ready.send(())?;
                done.recv_timeout(Duration::from_secs(15))?;
                assert!(!settle(
                    &c,
                    &key,
                    Outcome::Success,
                    &Usage::default(),
                    NOW + 3
                )?);
                Ok(())
            });
            waiting.push((started, finish, thread));
        }
        let j = member("code", "code");
        let first = ticket(reserve(&db, &j, &offers, NOW)?, "google-neon");
        for (ready, _, _) in &waiting {
            ready.recv_timeout(Duration::from_secs(15))?;
        }
        assert!(settle(
            &db,
            &first,
            Outcome::Exhausted { reset_at: None },
            &Usage::default(),
            NOW + 1
        )?);
        let second = ticket(reserve(&db, &j, &offers, NOW + 1)?, HIGH);
        let rows = settings(&db, json!({"op":"get"}))?["recent"].clone();
        for (worker, lane) in [("art", PERSISTENT), ("tools", ULTRA), ("code", HIGH)] {
            assert!(
                rows.as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["worker"] == worker
                        && r["lane"] == lane
                        && r["status"] == "reserved")
            );
        }
        settle(&db, &second, Outcome::Success, &Usage::default(), NOW + 2)?;
        for (_, finish, thread) in waiting {
            finish.send(())?;
            thread.join().unwrap()?;
        }
        Ok(())
    })?;
    let rows = settings(&db, json!({"op":"get"}))?["recent"].clone();
    assert_eq!(
        rows.as_array()
            .unwrap()
            .iter()
            .filter(|r| r["status"] == "success")
            .count(),
        3
    );
    Ok(())
}

#[test]
fn concurrent_preset_edits_keep_the_original_receipt_and_pause_stale_retries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("revisions.sqlite");
    let db = Connection::open(&path)?;
    save(&db, &team_policy())?;
    let j = member("active", "art");
    let offers = [free(PERSISTENT, NOW), free("native", NOW)];
    let key = ticket(reserve(&db, &j, &offers, NOW)?, PERSISTENT);
    let barrier = std::sync::Barrier::new(2);
    let results = std::thread::scope(|scope| {
        let barrier = &barrier;
        let path = &path;
        let handles = ["Tools", "Graphics"].map(|name| {
            scope.spawn(move || -> Result<Value> {
                let mut policy = team_policy();
                policy["teams"][0]["name"] = json!(name);
                barrier.wait();
                let c = Connection::open(path)?;
                settings(&c, json!({"op":"save","expected":1,"policy":policy}))
            })
        });
        handles.map(|h| h.join().unwrap())
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    let stale = results.iter().find_map(|r| r.as_ref().err()).unwrap();
    assert!(
        stale.to_string().contains("Routing settings changed"),
        "{stale}"
    );
    let usage = Usage {
        output_tokens: Some(36),
        ..Default::default()
    };
    assert!(!settle(&db, &key, Outcome::Unavailable, &usage, NOW + 1)?);
    paused(reserve(&db, &j, &offers, NOW + 1)?);
    let saved = settings(&db, json!({"op":"get"}))?;
    assert_eq!(saved["revision"], 2);
    assert_eq!(saved["recent"][0]["revision"], 1);
    assert_eq!(saved["recent"][0]["outputTokens"], 36);
    Ok(())
}

#[test]
fn native_job_pins_scope_and_policy_and_accepts_stable_worker_aliases() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let mut run = json!({"id":"build","project":"p","options":{}});
    let mut task =
        json!({"project":"p","role":"implementer","worker":"uuid","number":2,"run":"build"});
    let make =
        |id: &str, r: &Value, t: &Value| crate::providers::job(&db, id, r, t, vec!["edit".into()]);
    assert!(make("native", &run, &task)?.is_none());
    run["options"]["provider"] = json!({"team":"code","revision":1});
    assert!(make("disabled", &run, &task).is_err());
    let mut p = team_policy();
    p["teams"][0]["workers"] = json!([
        {"worker":"uuid","order":["native"]},
        {"worker":"implementer-2","order":[HIGH]},
        {"worker":"2","order":[PERSISTENT]}
    ]);
    p["allowPrivate"] = json!(["native", HIGH, PERSISTENT, ULTRA]);
    save(&db, &p)?;
    let offers = [
        free("native", NOW),
        free(HIGH, NOW),
        free(PERSISTENT, NOW),
        free(ULTRA, NOW),
    ];
    for (id, worker, role, lane) in [
        ("exact", "uuid", "implementer", "native"),
        ("replacement", "other", "implementer", HIGH),
        ("generic", "different", "researcher", PERSISTENT),
    ] {
        task["role"] = json!(role);
        task["worker"] = json!(worker);
        let j = make(id, &run, &task)?.unwrap();
        assert!(j.private);
        assert_eq!(j.id, id);
        assert_eq!(j.job, "build");
        assert_eq!(j.worker.as_deref(), Some(worker));
        assert_eq!(crate::providers::order(&db, &j)?, vec![lane]);
        assert_eq!(j.revision, Some(1));
        let preview = settings_with_evidence(
            &db,
            json!({"op":"preview","expected":1,"project":"p",
            "role":role,"worker":worker,"slot":2,"capabilities":["edit"]}),
            &offers,
            NOW,
        )?;
        assert_eq!(preview["lane"], lane);
        ticket(reserve(&db, &j, &offers, NOW)?, lane);
    }
    task["provider"] = json!({"revision":1,"order":[ULTRA]});
    let j = make("override", &run, &task)?.unwrap();
    ticket(reserve(&db, &j, &offers, NOW)?, ULTRA);
    task["project"] = json!("other");
    assert!(make("cross", &run, &task).is_err());
    task["project"] = json!("p");
    let pending = make("stale", &run, &task)?.unwrap();
    save(&db, &p)?;
    paused(reserve(&db, &pending, &offers, NOW)?);
    assert!(crate::providers::order(&db, &pending).is_err());
    assert!(make("fresh", &run, &task).is_err());
    Ok(())
}

#[test]
fn local_lane_requires_zero_bound_and_private_consent_even_with_paid_caps() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let id = "local-gguf";
    let mut p = policy(&[id]);
    let mut j = job("local");
    j.private = true;
    save(&db, &p)?;
    paused(reserve(&db, &j, &[free(id, NOW)], NOW)?);
    p["allowPrivate"] = json!([id]);
    save(&db, &p)?;
    j.id = "granted".into();
    ticket(reserve(&db, &j, &[free(id, NOW)], NOW)?, id);
    let lanes = settings(&db, json!({"op":"get"}))?["lanes"].clone();
    let local = lanes
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id)
        .unwrap();
    assert_eq!(local["billing"], "local");
    assert_eq!(local["available"], false);
    p["jobMicros"] = json!(100);
    p["dayMicros"] = json!(100);
    p["monthMicros"] = json!(100);
    save(&db, &p)?;
    j.id = "misclassified".into();
    paused(reserve(&db, &j, &[paid(id, NOW, 2, 100)], NOW)?);
    p["allowOverage"] = json!([id]);
    assert!(save(&db, &p).is_err());
    Ok(())
}

#[test]
fn independent_fallbacks_share_caps_and_keep_uncertain_costs_across_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("workers.sqlite");
    let db = Connection::open(&path)?;
    let mut p = capped(&["native"], 120, 120, 120);
    p["creditsAfterLimit"] = json!(true);
    p["teams"] = json!([{
        "id":"pair","name":"Pair","roles":[],
        "workers":[
            {"worker":"code","order":["google-neon","openai-astra"]},
            {"worker":"tools","order":[HIGH,"deepseek-api"]}
        ]
    }]);
    p["defaultTeam"] = json!("pair");
    save(&db, &p)?;
    let mut offers = [
        free("google-neon", NOW),
        free(HIGH, NOW),
        paid("openai-astra", NOW, 60, 500),
        paid("deepseek-api", NOW, 60, 500),
    ];
    offers[3].pool = "second".into();
    let workers = [
        (member("first", "code"), "google-neon", "openai-astra"),
        (member("second", "tools"), HIGH, "deepseek-api"),
    ];
    let mut tickets = Vec::new();
    for (job, first, _) in &workers {
        tickets.push(ticket(reserve(&db, job, &offers, NOW)?, first));
    }
    drop(db);
    let start = std::sync::Barrier::new(2);
    let next = std::thread::scope(|scope| {
        let handles = [0, 1].map(|i| {
            let (job, _, fallback) = &workers[i];
            let (path, start, offers, prior) = (&path, &start, &offers, &tickets[i]);
            scope.spawn(move || -> Result<String> {
                start.wait();
                let db = Connection::open(path)?;
                let outcome = if i == 0 {
                    Outcome::Exhausted {
                        reset_at: Some(NOW + 500),
                    }
                } else {
                    Outcome::Unavailable
                };
                assert!(settle(&db, prior, outcome, &Usage::default(), NOW + 1)?);
                Ok(ticket(reserve(&db, job, offers, NOW + 2)?, fallback))
            })
        });
        handles.map(|h| h.join().unwrap())
    });
    let [code, tools] = next;
    let (code, tools) = (code?, tools?);
    let budget = |db: &Connection| {
        settings_with_evidence(
            db,
            json!({"op":"budget","expected":1,"job":"build"}),
            &[],
            NOW + 5,
        )
    };
    let db = Connection::open(&path)?;
    assert_eq!(budget(&db)?["openMicros"], 120);
    let usage = Usage {
        cost_micros: Some(25),
        ..Default::default()
    };
    assert!(!settle(&db, &code, Outcome::Success, &usage, NOW + 3)?);
    assert!(!settle(
        &db,
        &tools,
        Outcome::Network,
        &Usage::default(),
        NOW + 4
    )?);
    drop(db);
    let db = Connection::open(&path)?;
    for (job, _, _) in &workers {
        paused(reserve(&db, job, &offers, NOW + 5)?);
    }
    let report = budget(&db)?;
    assert_eq!(report["unresolvedMicros"], 60);
    for key in ["task", "day", "month"] {
        assert_eq!(report[key]["remainingMicros"], 35);
    }
    let mut peer = member("third", "third");
    peer.order = Some(vec!["openai-astra".into()]);
    paused(reserve(&db, &peer, &offers, NOW + 5)?);
    Ok(())
}

#[test]
fn separate_provider_balances_still_race_for_one_shared_job_cap() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("budget.sqlite");
    let db = Connection::open(&path)?;
    save(&db, &capped(&["native"], 100, 500, 500))?;
    let barrier = std::sync::Barrier::new(2);
    let decisions = std::thread::scope(|scope| {
        let barrier = &barrier;
        let path = &path;
        let handles = ["openai-astra", "deepseek-api"].map(|lane| {
            scope.spawn(move || -> Result<Decision> {
                barrier.wait();
                let c = Connection::open(path)?;
                let mut j = member(lane, lane);
                j.order = Some(vec![lane.into()]);
                let mut e = paid(lane, NOW, 60, 500);
                e.pool = lane.into();
                reserve(&c, &j, &[e], NOW)
            })
        });
        handles.map(|h| h.join().unwrap().unwrap())
    });
    assert_eq!(
        decisions
            .iter()
            .filter(|d| matches!(d, Decision::Reserved { .. }))
            .count(),
        1
    );
    assert_eq!(
        decisions
            .iter()
            .filter(|d| matches!(d, Decision::Paused(_)))
            .count(),
        1
    );
    Ok(())
}
