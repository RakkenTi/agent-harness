use super::*;

#[test]
fn claimed_recovery_requires_another_fresh_check_after_interruption_or_transient_failure()
-> Result<()> {
    for interrupted in [true, false] {
        let home = tempfile::tempdir()?;
        let h = Harness::open(home.path())?;
        let project = h.snapshot()?["projects"][0]["id"].clone();
        h.apply(serde_json::from_value(json!({"id":id(),"project":project,"chat":"one","branch":"branch","expected":0,
            "action":{"kind":"send","text":"Explain the proposal","options":{"mode":"solo","access":"read"}}}))?)?;
        let recovered = h.write(|tx| {
            let mut g = tx.get("settings", "global")?;
            g["resumeAssigned"] = json!(true);
            tx.put("settings", &g)?;
            let mut task = tx.list("tasks")?.remove(0);
            let at = now();
            allowance::native(tx, &mut task, None, at - 1000)?;
            tx.put("tasks", &task)?;
            let ready =
                crate::providers::Evidence::subscription("chatgpt-astra", at, true, vec!["tools".into()]);
            let summary =
                json!({"checkedAt":at,"windows":[{"key":"primary","used":2,"reset":at+60_000}]});
            assert_eq!(allowance::observe(tx, &[ready], &summary, at)?, 1);
            queue::claim(tx, 0)?.context("First recovery missing")
        })?;
        assert!(recovered.restricted_login());
        let tid = s(&recovered.task, "id");
        let h = if interrupted {
            drop(h);
            Harness::open(home.path())?
        } else {
            h.finish(&recovered, Err(codex::provider_error("connection reset")))?;
            h
        };
        h.write(|tx| {
            let mut task = tx.get("tasks", tid)?;
            assert_eq!(task["status"], "queued");
            assert_eq!(task["usageWait"]["kind"], "subscription");
            assert!(task["usageWait"]["verifiedUntil"].is_null());
            task["retryAt"] = Value::Null;
            tx.put("tasks", &task)?;
            assert!(queue::claim(tx, 0)?.is_none());
            let stale = crate::providers::Evidence::subscription(
                "chatgpt-astra",
                n(&recovered.attempt["usageRecovery"], "checkedAt"),
                true,
                vec!["tools".into()],
            );
            let at = now();
            let summary =
                json!({"checkedAt":at,"windows":[{"key":"primary","used":3,"reset":at+60_000}]});
            assert_eq!(allowance::observe(tx, &[stale], &summary, at)?, 0);
            assert!(queue::claim(tx, 0)?.is_none());
            let ready =
                crate::providers::Evidence::subscription("chatgpt-astra", at, true, vec!["tools".into()]);
            assert_eq!(allowance::observe(tx, &[ready], &summary, at)?, 1);
            let next = queue::claim(tx, 0)?.context("Second recovery missing")?;
            assert_eq!(next.task["id"], tid);
            assert!(next.restricted_login());
            assert_eq!(next.attempt["usageRecovery"]["checkedAt"], at);
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn auto_resume_off_retains_the_checkpoint_and_cancel_wins() -> Result<()> {
    let home = tempfile::tempdir()?;
    let h = Harness::open(home.path())?;
    h.write(|tx| {
        let mut p = crate::providers::settings(&tx.0, json!({"op":"get"}))?["policy"].clone();
        p["resumeAllowance"] = json!(false);
        crate::providers::settings(&tx.0, json!({"op":"save","expected":0,"policy":p}))?;
        Ok(())
    })?;
    let project = swarm(&h)?;
    h.write(|tx| {
        crate::background::limits::observe(
            tx,
            &json!({"limits":{"primary":{"used_percent":100}}}),
        )?;
        assert!(queue::claim(tx, 0)?.is_none());
        assert!(queue::claim(tx, 0)?.is_none());
        let id = tx.list("runs")?[0]["id"].clone();
        let mut run = tx.get("runs", id.as_str().unwrap())?;
        let held = plan::for_run(tx, &run)?;
        assert!(held.iter().filter(|t| t["usageWait"].is_object()).count() >= 3);
        for t in held.iter().filter(|t| t["usageWait"].is_object()) {
            assert_eq!(t["status"], "paused");
            assert_eq!(t["usageWait"]["automatic"], false);
            assert!(t["usageWait"]["resetAt"].is_null());
        }
        plan::control(tx, &tx.get("projects", &project)?, &mut run, None, "cancel")?;
        assert!(queue::claim(tx, 0)?.is_none());
        assert_eq!(run["status"], "cancelled");
        Ok(())
    })
}

#[test]
fn queued_reset_survives_restart_needs_fresh_evidence_and_keeps_manual_pause() -> Result<()> {
    let home = tempfile::tempdir()?;
    let h = Harness::open(home.path())?;
    let project = swarm(&h)?;
    let one = claim(&h)?;
    h.finish(&one, Ok(json!({"text":"checked"})))?;
    let run = s(&one.run, "id");
    let (paused, queued) = h.write(|tx| {
        let mut g = tx.get("settings", "global")?;
        g["resumeAssigned"] = json!(true);
        tx.put("settings", &g)?;
        let reset = now() + 5_000;
        crate::background::limits::observe(
            tx,
            &json!({"limits":{"primary":{"used_percent":100,"resets_at":reset}}}),
        )?;
        assert!(queue::claim(tx, 0)?.is_none());
        let mut r = tx.get("runs", run)?;
        let tasks = plan::for_run(tx, &r)?;
        let pending = tasks
            .iter()
            .filter(|t| t["usageWait"].is_object())
            .collect::<Vec<_>>();
        assert_eq!(pending.len(), 2);
        let a = s(pending[0], "id").to_owned();
        let b = s(pending[1], "id").to_owned();
        assert_eq!(pending[0]["usageWait"]["resetAt"], reset);
        plan::control(
            tx,
            &tx.get("projects", &project)?,
            &mut r,
            Some(&a),
            "pause",
        )?;
        Ok((a, b))
    })?;
    h.shutdown()?;
    drop(h);
    let h = Harness::open(home.path())?;
    h.write(|tx| {
        let mut target = tx.get("tasks", &queued)?;
        assert_eq!(target["status"], "queued");
        assert!(queue::claim(tx, 0)?.is_none());
        let at = now();
        target["usageWait"]["since"] = json!(at - 1000);
        target["usageWait"]["resetAt"] = json!(at - 100);
        target["capacityAt"] = json!(at - 100);
        tx.put("tasks", &target)?;
        tx.remove("capacity", "windows")?;
        assert!(queue::claim(tx, 0)?.is_none());
        let lane = if target["number"] == 3 { "chatgpt-astra-persistent" } else { "chatgpt-astra" };
        let ready =
            crate::providers::Evidence::subscription(lane, at, true, vec!["tools".into()]);
        let mut stale = ready.clone();
        stale.observed_at = at - 200;
        let summary =
            json!({"checkedAt":at,"windows":[{"key":"primary","used":3,"reset":at+60_000}]});
        assert_eq!(allowance::observe(tx, &[], &summary, at)?, 0);
        assert_eq!(allowance::observe(tx, &[stale], &summary, at)?, 0);
        assert_eq!(allowance::observe(tx, &[ready], &summary, at)?, 1);
        let mut g = tx.get("settings", "global")?;
        g["environment"] = json!({"quiet":true,"start":1320,"end":480});
        tx.put("settings", &g)?;
        assert!(queue::claim(tx, 0)?.is_none());
        g["environment"] = Value::Null;
        tx.put("settings", &g)?;
        let recovered = queue::claim(tx, 0)?.context("worker not recovered")?;
        assert_eq!(recovered.task["id"], queued);
        assert_eq!(tx.get("tasks", &paused)?["status"], "paused");
        assert_eq!(tx.get("tasks", s(&one.task, "id"))?["status"], "completed");
        assert_eq!(tx.get("tasks", s(&one.task, "id"))?["attempts"], 1);
        Ok(())
    })
}

fn swarm(h: &Harness) -> Result<String> {
    let project = h.snapshot()?["projects"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    h.apply(serde_json::from_value(json!({"id":id(),"project":project,"chat":"one","branch":"topic","expected":0,
       "action":{"kind":"send","text":"Three independent checks","options":{"mode":"swarm","count":3,"workerModes":{"1":"persistent","2":"standard","3":"persistent"}}}}))?)?;
    Ok(project)
}
fn claim(h: &Harness) -> Result<Job> {
    h.write(|tx| queue::claim(tx, 0))?
        .context("No eligible worker")
}
#[test]
fn untrusted_reply_cannot_halt_the_account() -> Result<()> {
    let home = tempfile::tempdir()?;
    let h = Harness::open(home.path())?;
    swarm(&h)?;
    let first = claim(&h)?;
    h.finish(
        &first,
        Err(anyhow::anyhow!(
            "BLOCKED: rate limit in documentation. quota exceeded. Try again."
        )),
    )?;
    assert!(h.write(|tx| tx.list("capacity"))?.is_empty());
    assert_eq!(h.snapshot()?["tasks"][0]["status"], "blocked");
    assert_eq!(claim(&h)?.task["number"], 2);
    Ok(())
}
#[test]
fn mode_shortage_survives_restart_and_an_account_quota_stops_both_modes() -> Result<()> {
    let home = tempfile::tempdir()?;
    let h = Harness::open(home.path())?;
    swarm(&h)?;
    let one = claim(&h)?;
    assert_eq!(one.attempt["resolvedMode"], "persistent");
    h.finish(
        &one,
        Err(codex::provider_error(
            "Persistent Astra capacity is temporarily unavailable",
        )),
    )?;
    assert!(h.write(|tx| tx.find("capacity", "persistent"))?.is_some());
    assert!(h.write(|tx| tx.find("capacity", "account"))?.is_none());
    h.shutdown()?;
    drop(h);
    let h = Harness::open(home.path())?;
    let standard = claim(&h)?;
    assert_eq!(standard.attempt["resolvedMode"], "standard");
    assert_eq!(standard.attempt["effort"], "medium");
    assert!(h.write(|tx| queue::claim(tx, 1))?.is_none());
    h.finish(
        &standard,
        Err(codex::provider_error("You have reached your usage limit")),
    )?;
    assert!(h.write(|tx| tx.find("capacity", "account"))?.is_some());
    h.write(|tx| tx.remove("capacity", "persistent"))?;
    assert!(h.write(|tx| queue::claim(tx, 0))?.is_none());
    h.write(|tx| {
        tx.remove("capacity", "account")?;
        // Expiring the old backoff alone cannot resume a held worker.
        let mut t = tx.get("tasks", s(&one.task, "id"))?;
        assert_eq!(t["usageWait"]["kind"], "subscription");
        assert!(t["usageWait"]["resetAt"].is_null());
        let at = now();
        t["capacityAt"] = json!(at - 1);
        t["usageWait"]["since"] = json!(at - 100);
        tx.put("tasks", &t)?;
        assert!(queue::claim(tx, 0)?.is_none());
        let standard =
            crate::providers::Evidence::subscription("chatgpt-astra", at, true, vec!["tools".into()]);
        let evidence =
            crate::providers::Evidence::subscription("chatgpt-astra-persistent", at, true, vec!["tools".into()]);
        let summary =
            json!({"checkedAt":at,"windows":[{"key":"primary","used":3,"reset":at+60_000}]});
        assert_eq!(allowance::observe(tx, &[standard], &summary, at)?, 0);
        assert_eq!(allowance::observe(tx, &[evidence], &summary, at)?, 1);
        Ok(())
    })?;
    let retry = claim(&h)?;
    assert_eq!(retry.task["id"], one.task["id"]);
    assert_eq!(retry.attempt["resolvedMode"], "persistent");
    assert!(retry.attempt["effort"].is_null());
    Ok(())
}
#[test]
fn ultra_hold_requires_ultra_and_preserves_restart_and_hub_consent() -> Result<()> {
    let home = tempfile::tempdir()?;
    let h = Harness::open(home.path())?;
    let project = swarm(&h)?;
    h.write(|tx| {
        for mut t in tx.list("tasks")? {
            t["astra"] = json!("standard");
            t["resolvedMode"] = json!("standard");
            t["ultra"] = json!(true);
            tx.put("tasks", &t)?;
        }
        Ok(())
    })?;
    let first = claim(&h)?;
    assert_eq!(first.attempt["effort"], "ultra");
    h.finish(&first, Err(codex::MissingModel("ultra").into()))?;
    let mut status=json!({"authenticated":true,"supported":true,"available":[codex::MODEL],"persistent":true});
    assert_eq!(h.wake_available(&project,&status)?,0);
    status["ultra"]=json!(true);
    let set_link = |value:Value| h.write(|tx| {
        let mut run=tx.get("runs",s(&first.task,"run"))?;
        run["hubSession"]=value;
        tx.put("runs",&run)
    });
    set_link(json!("expired"))?;
    assert_eq!(h.wake_available(&project,&status)?,0);
    set_link(Value::Null)?;
    assert_eq!(h.wake_available(&project,&status)?,1);
    let retry=claim(&h)?;
    assert_eq!(retry.attempt["effort"],"ultra");
    h.finish(&retry,Err(codex::MissingModel("ultra").into()))?;
    h.write(|tx|{
        let mut g=tx.get("settings","global")?;
        g["resumeAssigned"]=json!(false);
        tx.put("settings",&g)
    })?;
    h.shutdown()?;
    drop(h);
    let h=Harness::open(home.path())?;
    assert_eq!(h.wake_available(&project,&status)?,0);
    assert_eq!(h.write(|tx|tx.get("tasks",s(&retry.task,"id")))?["status"],"interrupted");
    Ok(())
}

#[test]
fn refreshed_model_support_reactivates_only_the_waiting_assignment() -> Result<()> {
    let home = tempfile::tempdir()?;
    let h = Harness::open(home.path())?;
    let project = swarm(&h)?;
    let first = claim(&h)?;
    let normal = claim(&h)?;
    h.finish(&first, Err(codex::check_native(None).unwrap_err()))?;
    h.finish(
        &normal,
        Err(anyhow::anyhow!("Could not verify a requested change")),
    )?;
    let unusable = json!({"authenticated":true,"supported":true,"available":[codex::MODEL],"persistent":false});
    let usable =
        json!({"authenticated":true,"supported":true,"available":[codex::MODEL],"persistent":true});
    assert_eq!(h.wake_available(&project, &unusable)?, 0);
    assert_eq!(h.wake_available("wrong", &usable)?, 0);
    assert_eq!(h.wake_available(&project, &usable)?, 1);
    assert_eq!(h.wake_available(&project, &usable)?, 0);
    let after = h.snapshot()?;
    assert_eq!(after["tasks"][0]["resolvedMode"], "persistent");
    assert_eq!(after["tasks"][0]["status"], "queued");
    assert_eq!(after["tasks"][1]["status"], "blocked");
    assert_eq!(after["tasks"][2]["attempts"], 0);
    Ok(())
}

#[test]
fn restore_option_only_applies_after_a_session_boundary() -> Result<()> {
    let home = tempfile::tempdir()?;
    let h = Harness::open(home.path())?;
    let project = swarm(&h)?;
    let usable =
        json!({"authenticated":true,"supported":true,"available":[codex::MODEL],"persistent":true});
    h.write(|tx| {
        let mut g = tx.get("settings", "global")?;
        g["resumeAssigned"] = json!(false);
        tx.put("settings", &g)
    })?;
    let first = claim(&h)?;
    h.finish(&first, Err(codex::check_native(None).unwrap_err()))?;
    // This is the current session. Editing a restart preference must not
    // disable recovery from a temporary capacity hold.
    assert_eq!(h.wake_available(&project, &usable)?, 1);
    let again = claim(&h)?;
    assert_eq!(again.task["id"], first.task["id"]);
    assert_eq!(again.attempt["resolvedMode"], "persistent");
    h.finish(&again, Err(codex::check_native(None).unwrap_err()))?;
    let unrelated = claim(&h)?;
    h.finish(&unrelated, Err(anyhow::anyhow!("Needs user review.")))?;
    h.shutdown()?;
    drop(h);
    let h = Harness::open(home.path())?;
    assert_eq!(h.wake_available(&project, &usable)?, 0);
    let after = h.snapshot()?;
    assert_eq!(after["tasks"][0]["status"], "interrupted");
    assert_eq!(after["tasks"][1]["status"], "blocked");
    assert_eq!(after["attempts"].as_array().unwrap().len(), 3);
    assert!(h.write(|tx| queue::claim(tx, 0))?.is_none());
    h.write(|tx| {
        let mut run = tx.get("runs", s(&first.task, "run"))?;
        let p = tx.get("projects", &project)?;
        crate::plan::control(tx, &p, &mut run, Some(s(&first.task, "id")), "resume")
    })?;
    let resumed = claim(&h)?;
    assert_eq!(resumed.task["id"], first.task["id"]);
    assert_eq!(resumed.attempt["resolvedMode"], "persistent");
    assert_eq!(resumed.task["worker"], first.task["worker"]);
    Ok(())
}
