use super::*;
mod team_tests;
const NOW: i64 = 1_735_689_600_000; // Jan 1 2025 UTC
const DAY: i64 = 86_400_000;

#[cfg(windows)]
#[test]
fn direct_opt_in_is_model_specific_private_text_only_and_never_proves_credits() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let id = "deepseek-api";
    let q = crate::direct_api::Quote {
        model: "deepseek-flash".into(), ceiling_micros: 70, max_output_tokens: 256,
    };
    let offer = direct::offer(id, q.clone(), NOW);
    let mut p = capped(&[id], 75, 75, 75);
    p["allowPrivate"] = json!([id]);
    let mut j = job("private");
    j.role = "assistant".into();
    j.private = true;
    j.capabilities = vec!["text".into()];
    let preview = |rev, role:&str, cap:&str| {
        settings_with_evidence(&db, json!({"op":"preview","project":"p","expected":rev,
            "role":role,"capabilities":[cap]}),std::slice::from_ref(&offer),NOW)
    };
    save(&db,&p)?;
    assert!(preview(1,"assistant","text")?["lane"].is_null());
    p["allowOverage"] = json!([id]);
    save(&db,&p)?;
    assert!(preview(2,"assistant","text")?["lane"].is_null());
    p["directModels"] = json!({"deepseek-api":"deepseek-v4-pro"});
    save(&db,&p)?;
    assert!(preview(3,"assistant","text")?["lane"].is_null());
    p["directModels"][id] = json!(q.model);
    save(&db,&p)?;
    assert_eq!(preview(4,"researcher","text")?["checks"][0]["localReservationMicros"],70);
    for (role,cap) in [("assistant","tools"),("critic","text"),("planner","text")] {
        assert!(preview(4,role,cap)?["lane"].is_null());
    }
    p["creditsAfterLimit"] = json!(true);
    p["order"] = json!(["chatgpt-astra",id]);
    save(&db,&p)?;
    let mut expired = free("chatgpt-astra", NOW);
    expired.status = Availability::Exhausted;
    expired.reset_at = Some(NOW+10);
    paused(reserve(&db,&j,&[expired,offer.clone()],NOW)?);
    j.id = "fresh".into();
    j.revision = Some(5);
    j.order = Some(vec![id.into()]);
    let ticket = ticket(reserve(&db,&j,std::slice::from_ref(&offer),NOW)?,id);
    direct::recheck(&db,&j,id,&q,None,NOW)?;
    let mut changed = q.clone();
    changed.ceiling_micros = 71;
    assert!(direct::recheck(&db,&j,id,&changed,None,NOW).is_err());
    let mut peer = j.clone();
    peer.id = "peer".into();
    paused(reserve(&db,&peer,&[offer],NOW)?);
    p["directModels"] = json!({});
    save(&db,&p)?;
    assert!(direct::recheck(&db,&j,id,&q,None,NOW).is_err());
    assert!(!settle(&db,&ticket,Outcome::Network,&Usage::default(),NOW+1)?);
    let report = settings_with_evidence(&db,json!({"op":"budget","expected":6}),&[],NOW+32*DAY)?;
    assert_eq!(report["unresolvedMicros"],70);
    Ok(())
}

#[test]
fn refill_needs_same_pool_new_verified_balance_and_explicit_recovery() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let mut p = capped(&["deepseek-api"], 100, 100, 100);
    save(&db, &p)?;
    let empty = paid("deepseek-api", NOW, 50, 30);
    let mut j = job("waiting");
    j.revision = Some(1);
    paused(reserve(&db, &j, &[empty.clone()], NOW)?);
    let w = recovery::wait_for(&db, &j.id, &[empty], NOW)?.unwrap();
    assert_eq!(w["automatic"], false);
    let mut refill = paid("deepseek-api", NOW + 5, 50, 80);
    let check = |j: &Job, e: &Evidence| {
        recovery::verified(&db, &w, Some(j), std::slice::from_ref(e), NOW + 6)
    };
    assert!(!check(&j, &refill)?);
    p["resumeCredits"] = json!(true);
    save(&db, &p)?;
    assert!(!check(&j, &refill)?);
    j.revision = Some(2);
    assert!(check(&j, &refill)?);
    let mut reassigned = j.clone();
    reassigned.order = Some(vec!["native".into()]);
    assert!(!check(&reassigned,&refill)?);
    refill.pool = "unrelated".into();
    assert!(!check(&j, &refill)?);
    refill.pool = "shared".into();
    refill.observed_at = NOW;
    assert!(!check(&j, &refill)?);
    refill.observed_at = NOW + 5;
    refill.balance_micros = None;
    assert!(!check(&j, &refill)?);
    refill.balance_micros = Some(30);
    assert!(!check(&j, &refill)?);
    refill.balance_micros = Some(80);
    ticket(
        reserve(&db, &job("other"), &[refill.clone()], NOW + 6)?,
        "deepseek-api",
    );
    assert!(!check(&j, &refill)?);
    Ok(())
}

#[test]
fn typed_subscription_exhaustion_needs_fresh_matching_evidence() -> Result<()> {
    let db = Connection::open_in_memory()?;
    save(&db, &policy(&["chatgpt-astra-high"]))?;
    let mut j = job("held");
    j.revision = Some(1);
    let offers = [free("chatgpt-astra-high", NOW)];
    let t = ticket(reserve(&db,&j,&offers,NOW)?, "chatgpt-astra-high");
    assert!(!settle(&db, &t, Outcome::Exhausted{reset_at:Some(NOW+100)},&Usage::default(),NOW+1)?);
    let wait = recovery::wait_for(&db, &j.id, &offers, NOW+1)?.unwrap();
    assert_eq!(wait["resetAt"],NOW+100);
    assert!(!recovery::verified(&db,&wait,Some(&j),&offers,NOW+110)?);
    let fresh = [free("chatgpt-astra-high", NOW+110)];
    assert!(recovery::verified(&db,&wait,Some(&j),&fresh,NOW+111)?);
    let mut proof = wait;
    proof["lastProbe"] = json!(NOW+110);
    assert!(recovery::verified(&db,&proof,Some(&j),&fresh,NOW+111)?);
    let older = [free("chatgpt-astra-high", NOW+109)];
    assert!(!recovery::verified(&db,&proof,Some(&j),&older,NOW+111)?);
    Ok(())
}

#[test]
fn automatic_recovery_requires_explicit_covered_credit_and_fresh_refill() -> Result<()> {
    let c = Connection::open_in_memory()?;
    let mut p = capped(&["native", "openai-astra"], 100, 100, 100);
    for key in ["resumeAllowance", "resumeCredits", "creditsAfterLimit"] {
        p.as_object_mut().unwrap().remove(key);
    }
    p["preferPrimary"] = json!(false);
    save(&c, &p)?;
    let current = settings(&c, json!({"op":"get"}))?;
    assert_eq!(current["policy"]["resumeAllowance"], true);
    for key in ["resumeCredits", "creditsAfterLimit", "preferPrimary"] {
        assert_eq!(current["policy"][key], false);
    }
    let mut exhausted = free("native", NOW);
    exhausted.status = Availability::Exhausted;
    exhausted.reset_at = Some(NOW + 100);
    let offers = [exhausted.clone(), paid("openai-astra", NOW, 45, 100)];
    let preview = |rev| {
        settings_with_evidence(
            &c,
            json!({"op":"preview","expected":rev,"project":"project","role":"implementer","private":false,"capabilities":["edit"]}),
            &offers,
            NOW,
        )
    };
    assert!(preview(1)?["lane"].is_null());
    paused(reserve(&c, &job("off"), &offers, NOW)?);
    p["creditsAfterLimit"] = json!(true);
    p["allowOverage"] = json!(["openai-astra"]);
    save(&c, &p)?;
    assert_eq!(preview(2)?["lane"], "openai-astra");
    let mut bad = offers.clone();
    bad[1].balance_micros = None;
    paused(reserve(&c, &job("unknown"), &bad, NOW)?);
    bad[1].balance_micros = Some(100);
    bad[1].coverage_enforced = false;
    paused(reserve(&c, &job("unenforced"), &bad, NOW)?);
    ticket(reserve(&c, &job("on"), &offers, NOW)?, "openai-astra");
    paused(reserve(
        &c,
        &job("race"),
        &[exhausted, paid("openai-astra", NOW, 56, 100)],
        NOW,
    )?);
    Ok(())
}

fn job(id: &str) -> Job {
    Job {
        id: id.into(),
        job: "build".into(),
        role: "implementer".into(),
        project: "project".into(),
        capabilities: vec!["edit".into()],
        private: false,
        ..Default::default()
    }
}
fn policy(order: &[&str]) -> Value {
    let mut p = json!(Policy::default());
    p["enabled"] = json!(true);
    p["order"] = json!(order);
    p
}
fn save(db: &Connection, p: &Value) -> Result<()> {
    let revision = settings(db, json!({"op":"get"}))?["revision"].clone();
    settings(db, json!({"op":"save","expected":revision,"policy":p}))?;
    Ok(())
}
fn capped(order: &[&str], job: i64, day: i64, month: i64) -> Value {
    let mut p = policy(order);
    p["jobMicros"] = json!(job);
    p["dayMicros"] = json!(day);
    p["monthMicros"] = json!(month);
    p
}
fn free(lane: &str, now: i64) -> Evidence {
    Evidence::subscription(lane, now, true, vec!["edit".into()])
}
fn paid(lane: &str, now: i64, limit: i64, balance: i64) -> Evidence {
    Evidence {
        ceiling_micros: Some(limit),
        pool: "shared".into(),
        balance_micros: Some(balance),
        coverage_enforced: true,
        ..free(lane, now)
    }
}
fn ticket(d: Decision, want: &str) -> String {
    let Decision::Reserved { ticket, lane, .. } = d else {
        panic!("Expected reservation, got {d:?}");
    };
    assert_eq!(lane, want);
    ticket
}
fn paused(d: Decision) {
    assert!(matches!(d, Decision::Paused(_)), "{d:?}");
}

#[test]
fn budget_report_follows_shared_reservations_and_settlement_across_utc_boundaries() -> Result<()> {
    let c = Connection::open_in_memory()?;
    let report = |expected: i64, task: Option<&str>, at: i64| {
        settings_with_evidence(
            &c,
            json!({"op":"budget","expected":expected,"job":task}),
            &[],
            at,
        )
    };
    assert_eq!(report(0, None, NOW)?["day"]["remainingMicros"], 0);
    assert!(!ledger::configured(&c)?);
    save(&c, &capped(&["openai-astra"], 100, 120, 140))?;
    let request = |id: &str, name: &str, limit| {
        let mut j = job(id);
        j.job = name.into();
        j.worker = Some(id.into());
        reserve(&c, &j, &[paid("openai-astra", NOW, limit, 1000)], NOW)
    };
    let settled = ticket(request("first", "build", 50)?, "openai-astra");
    let uncertain = ticket(request("second", "build", 40)?, "openai-astra");
    ticket(request("third", "other", 30)?, "openai-astra");
    let spent = Usage {
        cost_micros: Some(25),
        ..Default::default()
    };
    settle(&c, &settled, Outcome::Success, &spent, NOW)?;
    settle(&c, &uncertain, Outcome::Network, &Usage::default(), NOW)?;
    // These newer skips push the first charges out of the 50 visible routes.
    for i in 0..55 {
        paused(request(&format!("held-{i}"), "build", 26)?);
    }
    let view = report(1, Some("build"), NOW)?;
    assert_eq!(view["openMicros"], 30);
    assert_eq!(view["unresolvedMicros"], 40);
    assert_eq!(view["task"]["recordedMicros"], 25);
    assert_eq!(view["task"]["heldMicros"], 40);
    assert_eq!(view["task"]["remainingMicros"], 35);
    assert_eq!(view["day"]["remainingMicros"], 25);
    assert_eq!(view["month"]["remainingMicros"], 45);
    assert_eq!(view["holds"].as_array().unwrap().len(), 1);
    assert_eq!(view["holds"][0]["status"], "network");
    assert_eq!(view["holds"][0]["worker"], "second");
    assert_eq!(view["holds"][0]["reservedMicros"], 40);
    let old = report(1, Some("other"), NOW)?;
    assert_eq!(old["holds"][0]["worker"], "third");
    assert_eq!(old["task"]["heldMicros"], 30);
    assert_eq!(old["day"], view["day"]);
    assert!(!view.to_string().contains("shared"));
    assert!(report(1, Some("unknown"), NOW).is_err());
    assert!(report(0, None, NOW).is_err());
    let tomorrow = report(1, Some("build"), NOW + DAY)?;
    assert_eq!(tomorrow["task"], view["task"]);
    assert_eq!(tomorrow["day"]["remainingMicros"], 50);
    assert_eq!(tomorrow["month"]["remainingMicros"], 45);
    assert_eq!(
        report(1, None, NOW + 31 * DAY)?["month"]["remainingMicros"],
        70
    );
    save(&c, &capped(&["openai-astra"], 50, 80, 120))?;
    let reduced = report(2, Some("build"), NOW)?;
    assert_eq!(reduced["day"]["remainingMicros"], 0);
    assert_eq!(reduced["day"]["overMicros"], 15);
    assert_eq!(reduced["task"]["overMicros"], 15);
    assert_eq!(ledger::recent(&c)?.len(), 50);
    Ok(())
}

#[test]
fn budget_holds_page_across_restart_and_concurrent_reservations_without_exposing_tickets() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("budget.sqlite");
    let db = Connection::open(&path)?;
    save(&db, &capped(&["openai-astra"], 1000, 1000, 1000))?;
    let add = |db: &Connection, i: i64| -> Result<String> {
        let mut j = job(&format!("private-request-{i}"));
        j.worker = Some(format!("worker-{i}"));
        let decision = reserve(db, &j, &[paid("openai-astra", NOW, 2, 1000)], NOW)?;
        Ok(ticket(decision, "openai-astra"))
    };
    let mut tickets = vec![];
    for i in 1..=12 {
        tickets.push(add(&db, i)?);
    }
    let page = |db: &Connection, cursor: Value| {
        settings_with_evidence(db, json!({"op":"budget","expected":1,"before":cursor}), &[], NOW + DAY)
    };
    let first = page(&db, Value::Null)?;
    let rows = first["holds"].as_array().unwrap();
    assert_eq!(rows.len(), 10);
    assert_eq!(rows[0]["worker"], "worker-12");
    assert_eq!(rows[9]["worker"], "worker-3");
    assert_eq!(first["openMicros"], 24);
    for private in ["private-request", "shared", "pool", "scope", "ticket", &tickets[11]] {
        assert!(!first.to_string().contains(private));
    }
    drop(db);
    let db = Connection::open(&path)?;
    add(&db, 13)?;
    settle(&db, &tickets[11], Outcome::Success, &Usage { cost_micros: Some(1), ..Default::default() }, NOW)?;
    settle(&db, &tickets[10], Outcome::Success, &Usage { cost_micros: Some(0), ..Default::default() }, NOW)?;
    let next = page(&db, first["older"].clone())?;
    assert_eq!(next["openMicros"], 22);
    assert_eq!(next["holds"].as_array().unwrap().len(), 2);
    assert_eq!(next["holds"][0]["worker"], "worker-2");
    assert_eq!(next["holds"][1]["worker"], "worker-1");
    assert_eq!(next["older"], Value::Null);
    for bad in [json!(0), json!(-1), json!(MAX + 1), json!("2")] {
        assert!(page(&db, bad).is_err());
    }
    Ok(())
}

#[test]
fn existing_profiles_untouched_until_opt_in_and_settings_reject_spoofed_routes() -> Result<()> {
    let c = Connection::open_in_memory()?;
    let snapshot = settings_with_evidence(&c, json!({"op":"get"}), &[free("native", NOW)], NOW)?;
    assert_eq!(snapshot["policy"]["enabled"], false);
    assert_eq!(
        snapshot["preset"],
        json!([
            "google-neon",
            "chatgpt-astra",
            "openai-astra",
            "deepseek-api"
        ])
    );
    assert!(
        snapshot["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["available"] == (v["id"] == "native"))
    );
    assert_eq!(reserve(&c, &job("a"), &[], NOW)?, Decision::Disabled);
    assert_eq!(
        c.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r
            .get::<_, i64>(0))?,
        0
    );
    for invalid in [
        policy(&["native", "native"]),
        policy(&["fake"]),
        capped(&["native"], -1, 0, 0),
    ] {
        assert!(save(&c, &invalid).is_err());
    }
    let mut p = policy(&["native"]);
    p["entitled"] = json!(true);
    assert!(save(&c, &p).is_err());
    let p = policy(&["native"]);
    save(&c, &p)?;
    assert!(settings(&c, json!({"op":"save","expected":0,"policy":p})).is_err());
    let mut denied = free("native", NOW);
    denied.entitled = false;
    paused(reserve(&c, &job("denied"), &[denied], NOW)?);
    paused(reserve(
        &c,
        &job("expired"),
        &[free("native", NOW)],
        NOW + 60001,
    )?);
    let key = ticket(
        reserve(&c, &job("run"), &[free("native", NOW)], NOW)?,
        "native",
    );
    assert!(!settle(&c, &key, Outcome::Success, &Usage::default(), NOW)?);
    Ok(())
}

#[test]
fn scope_priority_and_private_work_need_policy_and_adapter_consent() -> Result<()> {
    let c = Connection::open_in_memory()?;
    let mut p = policy(&[]);
    p["overrides"] = json!([
        {"role":"implementer","order":["google-neon"]},
        {"project":"project","order":["chatgpt-astra"]},
        {"project":"project","role":"implementer","order":["native"]}]);
    p["allowPrivate"] = json!(["native"]);
    save(&c, &p)?;
    let offers = [
        free("google-neon", NOW),
        free("chatgpt-astra", NOW),
        free("native", NOW),
    ];
    let mut private = job("private");
    private.private = true;
    ticket(reserve(&c, &private, &offers, NOW)?, "native");
    let mut project = job("project");
    project.role = "other".into();
    ticket(reserve(&c, &project, &offers, NOW)?, "chatgpt-astra");
    project.id = "denied".into();
    project.private = true;
    paused(reserve(&c, &project, &offers, NOW)?);
    let mut role = job("role");
    role.project = "other".into();
    ticket(reserve(&c, &role, &offers, NOW)?, "google-neon");
    let mut denied = offers[2].clone();
    denied.private = false;
    private.id = "adapter".into();
    paused(reserve(&c, &private, &[denied], NOW)?);
    private.id = "missingCapability".into();
    private.capabilities.push("image".into());
    paused(reserve(&c, &private, &offers, NOW)?);
    Ok(())
}

#[test]
#[cfg(windows)]
fn refusal_keeps_the_full_post_send_hold_and_cannot_start_an_alternate_route() -> Result<()> {
    let db = Connection::open_in_memory()?;
    save(&db, &capped(&["openai-astra", "deepseek-api"], 100, 100, 100))?;
    let j = job("declined");
    let offers = [paid("openai-astra", NOW, 60, 200), paid("deepseek-api", NOW, 25, 200)];
    let key = ticket(reserve(&db, &j, &offers, NOW)?, "openai-astra");
    let reason = crate::direct_api::Refusal::ProjectSpend;
    assert!(!settle(&db, &key, Outcome::Refused(reason), &Usage::default(), NOW + 1)?);
    paused(reserve(&db, &j, &offers, NOW + 2)?);
    let rows = settings(&db, json!({"op":"get"}))?["recent"].clone();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["status"], "failed");
    assert_eq!(rows[0]["reason"], reason.reason());
    let view = settings_with_evidence(&db, json!({"op":"budget","expected":1}), &[], NOW + DAY)?;
    assert_eq!(view["unresolvedMicros"], 60);
    assert_eq!(view["day"]["remainingMicros"], 40);
    Ok(())
}

#[test]
fn only_confirmed_exhaustion_and_unavailability_allow_next_distinct_attempt() -> Result<()> {
    let c = Connection::open_in_memory()?;
    let mut enabled = capped(PRESET, 1000, 1000, 1000);
    enabled["creditsAfterLimit"] = json!(true);
    save(&c, &enabled)?;
    let offers = [
        free("google-neon", NOW),
        free("chatgpt-astra", NOW),
        paid("openai-astra", NOW, 50, 500),
        paid("deepseek-api", NOW, 50, 500),
    ];
    for (id, reason) in [
        ("network", Outcome::Network),
        ("ordinary", Outcome::Failed),
        ("cancel", Outcome::Cancelled),
    ] {
        let j = job(id);
        let k = ticket(reserve(&c, &j, &offers, NOW)?, "google-neon");
        assert!(!settle(&c, &k, reason, &Usage::default(), NOW)?);
        paused(reserve(&c, &j, &offers, NOW)?);
        assert!(settle(&c, &k, Outcome::Unavailable, &Usage::default(), NOW).is_err());
    }
    let j = job("chain");
    for (i, lane) in PRESET.iter().enumerate() {
        let k = ticket(reserve(&c, &j, &offers, NOW)?, lane);
        paused(reserve(&c, &j, &offers, NOW)?);
        let outcome = if i == 0 {
            Outcome::Exhausted {
                reset_at: Some(NOW + 100),
            }
        } else {
            Outcome::Unavailable
        };
        assert_eq!(settle(&c, &k, outcome, &Usage::default(), NOW)?, i < 3);
    }
    paused(reserve(&c, &j, &offers, NOW)?);
    let mut unknown = offers[0].clone();
    unknown.status = Availability::Unknown;
    paused(reserve(
        &c,
        &job("unknown"),
        &[unknown, free("chatgpt-astra", NOW + 1)],
        NOW + 1,
    )?);
    Ok(())
}

#[test]
fn shared_credit_pool_is_atomic_under_concurrent_workers_and_survives_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("accounts.sqlite");
    let c = Connection::open(&path)?;
    let mut p = capped(&["openai-astra"], 500, 500, 500);
    p["overrides"] = json!([{"role":"critic","order":["deepseek-api"]}]);
    save(&c, &p)?;
    let barrier = std::sync::Barrier::new(2);
    let calls = std::thread::scope(|scope| {
        let path = &path;
        let barrier = &barrier;
        let handles = ["one", "two"].map(|id| {
            scope.spawn(move || -> Result<Decision> {
                let db = Connection::open(path)?;
                db.busy_timeout(std::time::Duration::from_secs(5))?;
                let mut j = job(id);
                if id == "two" {
                    j.role = "critic".into();
                    j.job = "separate".into();
                }
                barrier.wait();
                reserve(
                    &db,
                    &j,
                    &[
                        paid("openai-astra", NOW, 60, 100),
                        paid("deepseek-api", NOW, 60, 100),
                    ],
                    NOW,
                )
            })
        });
        handles.map(|h| h.join().unwrap().unwrap())
    });
    let tickets = calls
        .iter()
        .filter_map(|d| {
            if let Decision::Reserved { ticket, .. } = d {
                Some(ticket)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(tickets.len(), 1);
    drop(c);
    let c = Connection::open(&path)?;
    paused(reserve(
        &c,
        &job("restart"),
        &[paid("openai-astra", NOW, 60, 100)],
        NOW,
    )?);
    let usage = Usage {
        cost_micros: Some(45),
        input_tokens: Some(190),
        output_tokens: Some(80),
    };
    settle(&c, tickets[0], Outcome::Success, &usage, NOW + 1)?;
    paused(reserve(
        &c,
        &job("oldQuote"),
        &[paid("openai-astra", NOW, 60, 100)],
        NOW + 2,
    )?);
    ticket(
        reserve(
            &c,
            &job("newQuote"),
            &[paid("openai-astra", NOW + 2, 60, 100)],
            NOW + 2,
        )?,
        "openai-astra",
    );
    let records = settings(&c, json!({"op":"get"}))?;
    assert!(
        records["recent"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["costMicros"] == 45 && r["inputTokens"] == 190)
    );
    Ok(())
}

#[test]
fn enforceable_credit_caps_and_utc_rollovers_respect_unresolved_spend() -> Result<()> {
    let c = Connection::open_in_memory()?;
    let mut p = capped(&["openai-astra"], 100, 100, 150);
    save(&c, &p)?;
    let mut unknown = paid("openai-astra", NOW, 80, 200);
    unknown.balance_micros = None;
    paused(reserve(&c, &job("noCoverage"), &[unknown.clone()], NOW)?);
    let mut unenforced = paid("openai-astra", NOW, 80, 200);
    unenforced.coverage_enforced = false;
    paused(reserve(&c, &job("noGuarantee"), &[unenforced], NOW)?);
    p["allowOverage"] = json!(["openai-astra"]);
    save(&c, &p)?;
    let mut unbounded = unknown.clone();
    unbounded.hard_limit = false;
    paused(reserve(&c, &job("unbounded"), &[unbounded], NOW)?);
    let k = ticket(reserve(&c, &job("one"), &[unknown], NOW)?, "openai-astra");
    let usage = Usage {
        cost_micros: Some(75),
        ..Default::default()
    };
    settle(&c, &k, Outcome::Success, &usage, NOW)?;
    let call = |id: &str, group: &str, time: i64, amount: i64| {
        let mut j = job(id);
        j.job = group.into();
        reserve(&c, &j, &[paid("openai-astra", time, amount, 0)], time)
    };
    paused(call("daily", "second", NOW + 1, 26)?);
    paused(call("job", "build", NOW + DAY, 26)?);
    paused(call("monthly", "second", NOW + DAY, 76)?);
    let k = ticket(call("month2", "new", NOW + 31 * DAY, 80)?, "openai-astra");
    settle(&c, &k, Outcome::Network, &Usage::default(), NOW + 31 * DAY)?;
    paused(call("month3", "other", NOW + 59 * DAY, 21)?);
    Ok(())
}

#[test]
#[cfg(windows)]
fn late_route_usage_is_scoped_and_never_reprices_the_settlement() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("../schema.sql"))?;
    save(&db, &policy(&["google-neon", "native"]))?;
    let key = ticket(reserve(&db, &job("attempt"), &[free("native", NOW)], NOW)?, "native");
    settle(&db, &key, Outcome::Failed, &Usage::default(), NOW + 1)?;
    let mut a = json!({"id":"attempt","project":"project","run":"build","role":"implementer",
        "providerLane":"native","status":"failed","usageStatus":"complete","usage":{
            "input_tokens":123,"output_tokens":12,"total_tokens":135,
            "cached_input_tokens":42,"reasoning_output_tokens":0},"text":"private output"});
    let report = |body: &Value| -> Result<Value> {
        db.execute("INSERT OR REPLACE INTO records VALUES ('attempts','attempt','project','chat',?)", [body])?;
        Ok(settings(&db, json!({"op":"get"}))?["recent"].clone())
    };
    let rows = report(&a)?;
    assert_eq!(rows[0]["inputTokens"], 123);
    assert_eq!(rows[0]["cachedInputTokens"], 42);
    assert_eq!(rows[0]["reasoningOutputTokens"], 0);
    assert!(rows[0]["costMicros"].is_null());
    assert!(rows[1]["inputTokens"].is_null());
    assert!(!rows.to_string().contains("private output"));
    for (key, value) in [("worker","other"), ("providerLane","other"), ("project","other"),
                         ("run","other"), ("role","other"), ("usageStatus","reset")] {
        let mut mismatched = a.clone();
        mismatched[key] = json!(value);
        assert!(report(&mismatched)?[0]["inputTokens"].is_null());
    }
    a["usage"]["cached_input_tokens"] = json!(124);
    a["usage"]["reasoning_output_tokens"] = Value::Null;
    let rows = report(&a)?;
    assert!(rows[0]["cachedInputTokens"].is_null());
    assert!(rows[0]["reasoningOutputTokens"].is_null());
    Ok(())
}

#[test]
fn one_allowance_hold_follows_astra_aliases_without_restarting_the_clock() -> Result<()> {
    let db = Connection::open_in_memory()?;
    save(&db, &policy(&["native"]))?;
    let mut first = free("native", NOW);
    first.status = Availability::Exhausted;
    first.reset_at = Some(NOW + 100);
    paused(reserve(&db, &job("first"), &[first], NOW)?);
    let mut second = job("second");
    second.order = Some(vec!["chatgpt-astra-high".into()]);
    let stale = [free("chatgpt-astra-high", NOW + 10)];
    paused(reserve(&db, &second, &stale, NOW + 10)?);
    let wait = recovery::wait_for(&db, "second", &stale, NOW + 10)?.unwrap();
    assert_eq!(wait["resetAt"], NOW + 100);
    assert_eq!(wait["lane"], "chatgpt-astra-high");
    let mut missing = stale[0].clone();
    missing.status = Availability::Unavailable;
    second.id = "missing".into();
    paused(reserve(&db, &second, &[missing.clone()], NOW + 10)?);
    assert_eq!(recovery::wait_for(&db, "missing", &[missing], NOW + 10)?.unwrap()["resetAt"], NOW + 100);
    second.id = "expired".into();
    paused(reserve(&db, &second, &stale, NOW + 102)?);
    second.id = "fresh".into();
    ticket(reserve(&db, &second, &[free("chatgpt-astra-high", NOW + 101)], NOW + 103)?, "chatgpt-astra-high");
    Ok(())
}

#[test]
fn a_model_outage_does_not_create_an_account_reset_wait() -> Result<()> {
    let db = Connection::open_in_memory()?;
    save(&db, &policy(&["chatgpt-astra-high"]))?;
    let mut outage = free("chatgpt-astra-high", NOW);
    outage.status = Availability::Unavailable;
    outage.reset_at = Some(NOW + 100);
    paused(reserve(&db, &job("first"), &[outage], NOW)?);
    let offers = [free("chatgpt-astra-high", NOW + 1), free("native", NOW + 1)];
    paused(reserve(&db, &job("second"), &offers, NOW + 1)?);
    assert!(recovery::wait_for(&db, "second", &offers, NOW + 1)?.is_none());
    let mut third = job("third");
    third.order = Some(vec!["native".into()]);
    ticket(reserve(&db, &third, &offers, NOW + 1)?, "native");
    Ok(())
}

#[test]
fn a_skipped_subscription_hold_cannot_be_forgotten_on_a_second_fallback() -> Result<()> {
    let db = Connection::open_in_memory()?;
    save(&db, &capped(&["native", "google-neon", "openai-astra"], 500, 500, 500))?;
    let mut exhausted = free("native", NOW);
    exhausted.status = Availability::Exhausted;
    exhausted.reset_at = Some(NOW + 100);
    paused(reserve(&db, &job("first"), &[exhausted], NOW)?);
    let offers = [free("native", NOW + 1), free("google-neon", NOW + 1), paid("openai-astra", NOW + 1, 10, 100)];
    let j = job("second");
    let key = ticket(reserve(&db, &j, &offers, NOW + 1)?, "google-neon");
    assert!(settle(&db, &key, Outcome::Unavailable, &Usage::default(), NOW + 2)?);
    paused(reserve(&db, &j, &offers, NOW + 3)?);
    assert_eq!(settings(&db, json!({"op":"get"}))?["recent"][0]["reason"],
        "Credit fallback after allowance exhaustion is off");
    Ok(())
}

#[test]
fn preflight_cooldown_needs_new_evidence_after_reset() -> Result<()> {
    let db = Connection::open_in_memory()?;
    save(&db, &policy(&["google-neon", "native"]))?;
    let mut missing = free("google-neon", NOW);
    missing.status = Availability::Exhausted;
    missing.reset_at = Some(NOW + 100);
    ticket(
        reserve(&db, &job("first"), &[missing, free("native", NOW)], NOW)?,
        "native",
    );
    let ready = [free("google-neon", NOW + 1), free("native", NOW + 1)];
    ticket(reserve(&db, &job("early"), &ready, NOW + 1)?, "native");
    ticket(reserve(&db, &job("stale"), &ready, NOW + 101)?, "native");
    ticket(
        reserve(
            &db,
            &job("fresh"),
            &[free("google-neon", NOW + 102)],
            NOW + 102,
        )?,
        "google-neon",
    );
    Ok(())
}

#[test]
fn subscription_overage_needs_grant_and_all_caps_and_broken_guarantees_stop() -> Result<()> {
    let db = Connection::open_in_memory()?;
    let offers = [paid("chatgpt-astra", NOW, 1, 1000), free("native", NOW)];
    let mut p = capped(&["chatgpt-astra", "native"], 100, 100, 100);
    save(&db, &p)?;
    paused(reserve(&db, &job("disabled"), &offers, NOW)?);
    p["allowOverage"] = json!(["chatgpt-astra"]);
    for cap in ["jobMicros", "dayMicros", "monthMicros"] {
        p[cap] = json!(0);
        save(&db, &p)?;
        paused(reserve(&db, &job(cap), &offers, NOW)?);
        p[cap] = json!(100);
    }
    save(&db, &p)?;
    let key = ticket(
        reserve(&db, &job("granted"), &offers, NOW)?,
        "chatgpt-astra",
    );
    let usage = Usage {
        cost_micros: Some(2),
        ..Default::default()
    };
    assert!(!settle(&db, &key, Outcome::Unavailable, &usage, NOW)?);
    assert_eq!(
        settings(&db, json!({"op":"get"}))?["recent"][0]["costMicros"],
        2
    );
    paused(reserve(&db, &job("quarantined"), &offers, NOW)?);
    Ok(())
}

#[test]
fn reset_policy_can_restore_primary_or_keep_successful_fallback() -> Result<()> {
    for primary in [true, false] {
        let mut c = Connection::open_in_memory()?;
        let mut p = policy(&["google-neon", "chatgpt-astra"]);
        p["preferPrimary"] = json!(primary);
        save(&c, &p)?;
        let evidence = |at| [free("google-neon", at), free("chatgpt-astra", at)];
        let a = ticket(
            reserve(&c, &job("one"), &evidence(NOW), NOW)?,
            "google-neon",
        );
        assert!(settle(
            &c,
            &a,
            Outcome::Exhausted {
                reset_at: Some(NOW + 50)
            },
            &Usage::default(),
            NOW
        )?);
        let b = ticket(
            reserve(&c, &job("two"), &evidence(NOW + 10), NOW + 10)?,
            "chatgpt-astra",
        );
        settle(&c, &b, Outcome::Success, &Usage::default(), NOW + 11)?;
        let tx = c.transaction()?;
        ticket(
            reserve(&tx, &job("three"), &evidence(NOW + 51), NOW + 51)?,
            if primary {
                "google-neon"
            } else {
                "chatgpt-astra"
            },
        );
        tx.rollback()?;
        ticket(
            reserve(&c, &job("three"), &evidence(NOW + 51), NOW + 51)?,
            if primary {
                "google-neon"
            } else {
                "chatgpt-astra"
            },
        );
    }
    Ok(())
}
