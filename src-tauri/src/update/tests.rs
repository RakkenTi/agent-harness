use super::*;

#[test]
fn automatic_notify_manual_defer_and_quarantine_are_distinct() -> Result<()> {
    let stamp = now();
    let mut row = json!({"id":"app","pending":{"version":"1.1.0","artifact":{"sha256":"digest"}}});
    for mode in ["auto", "notify", "manual"] {
        let g = json!({"updates":mode});
        assert_eq!(should_check(&row, &g, stamp), mode != "manual");
        assert_eq!(requested(&row, &g, stamp), mode == "auto");
        row["approved"] = json!("1.1.0");
        row["approvedDigest"] = json!("different");
        assert!(!requested(&row, &g, stamp));
        row["approvedDigest"] = json!("digest");
        assert!(requested(&row, &g, stamp));
        row["until"] = json!(stamp + 1);
        assert!(!requested(&row, &g, stamp));
        assert!(requested(&row, &g, stamp + 1));
        row["quarantined"] = json!(["1.1.0"]);
        assert!(!requested(&row, &g, stamp + 1));
        row["quarantined"] = json!([]);
        row["approved"] = Value::Null;
        row["until"] = Value::Null;
    }
    let p = tempfile::tempdir()?;
    let h = Harness::open(p.path())?;
    assert_eq!(
        h.write(|tx| tx.get("settings", "global"))?["updates"],
        "auto"
    );
    h.write(|tx| {
        tx.put("updates", &row)?;
        pending(tx, true)
    })?;
    h.0.maintenance.ready.store(true, Ordering::Release);
    let _edit = h.operating(true)?;
    assert!(!h.write(|tx| Ok(yes(&tx.get("settings", "global")?, "maintenancePending")))?);
    assert!(n(&h.write(status)?, "until") > stamp);
    Ok(())
}
#[test]
fn refreshed_catalog_holds_withdrawn_or_changed_releases_and_rechecks_missing_downloads() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let h = Harness::open(temp.path())?;
    let release = json!({"version":"1.1.0","artifact":{"sha256":"target"}});
    let folder = json!(id());
    let staged = json!({"id":"app","pending":release,"folder":folder,"staged":now(),
        "approved":"1.1.0","approvedDigest":"target","after":{"run":id()}});
    h.write(|tx| {
        pending(tx, true)?;
        let mut row = staged.clone();
        reconcile_candidate(tx, &mut row, release.clone(), folder.clone())?;
        assert_eq!(row, staged);
        assert!(yes(&tx.get("settings", "global")?, "maintenancePending"));

        reconcile_candidate(tx, &mut row, release.clone(), json!(id()))?;
        assert!(row["staged"].is_null());
        assert_eq!(row["approved"], "1.1.0");
        assert_eq!(row["after"], staged["after"]);
        assert!(!yes(&tx.get("settings", "global")?, "maintenancePending"));

        for changed in [Value::Null, json!({"version":"1.1.0","artifact":{"sha256":"different"}})] {
            pending(tx, true)?;
            let mut row = staged.clone();
            reconcile_candidate(tx, &mut row, changed, Value::Null)?;
            assert!(row["staged"].is_null() && row["after"].is_null() && row["approved"].is_null());
            assert!(yes(&row, "paused") && !requested(&row, &json!({"updates":"auto"}), now()));
            assert!(!yes(&tx.get("settings", "global")?, "maintenancePending"));
        }
        Ok(())
    })
}
#[test]
fn exclusive_handoff_blocks_background_work_and_cancels_on_interactive_input() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let h = Harness::open(temp.path())?;
    let gate = &h.0.maintenance;
    assert!(h.busy_reason()?.is_none());
    for (collection, state) in [
        ("tasks", "working"),
        ("runs", "queued"),
        ("runs", "verifying"),
        ("restores", "undoing"),
        ("captures", "running"),
        ("releases", "reconciling"),
        ("effects", "sending"),
        ("transfers", "copying"),
    ] {
        h.write(|tx| tx.put(collection, &json!({"id":"busy","status":state})))?;
        assert!(h.busy_reason()?.is_some(), "{collection}");
        h.write(|tx| tx.remove(collection, "busy"))?;
    }
    h.write(|tx| {
        tx.0.execute(
            "INSERT INTO leases VALUES('benchmark','owner','token',1)",
            [],
        )?;
        Ok(())
    })?;
    assert!(h.busy_reason()?.is_some());
    h.write(|tx| {
        tx.0.execute("DELETE FROM leases", [])?;
        Ok(())
    })?;
    let epoch = gate.epoch()?;
    let ask = gate.offer(epoch)?;
    assert!(gate.freeze(&ask, epoch).is_err());
    assert!(gate.reply("stale", true).is_err());
    gate.reply(&ask, true)?;
    let edit = h.operating(true)?;
    assert!(gate.freeze(&ask, epoch).is_err());
    assert!(h.busy_reason()?.is_some());
    drop(edit);
    let epoch = gate.epoch()?;
    let ask = gate.offer(epoch)?;
    gate.reply(&ask, false)?;
    assert!(gate.freeze(&ask, epoch).is_err());
    let ask = gate.offer(epoch)?;
    gate.reply(&ask, true)?;
    gate.freeze(&ask, epoch)?;
    assert!(
        h.write(|tx| tx.put("chats", &json!({"id":"never"})))
            .is_err()
    );
    assert!(h.operating(false).is_err());
    gate.release();
    assert!(h.busy_reason()?.is_none());
    Ok(())
}

#[test]
fn handover_requires_the_exact_successful_run_and_is_revocable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(dir.path())?;
    let mut run = json!({"id":"r","project":"p","chat":"c","branch":"b","revision":7,
        "permission":1,"editing":true,"technical":"verified","user":"not_required","status":"completed"});
    let row = json!({"id":"app","approved":"2.0.0","approvedDigest":"digest",
        "pending":{"version":"2.0.0","artifact":{"sha256":"digest"}},
        "after":{"run":"r","project":"p","chat":"c","branch":"b","revision":7,"permission":1}});
    assert_eq!(selected(&row)?, Channel::Stable);
    h.write(|tx| {
        tx.put("updates", &row)?;
        assert!(after_wait(tx, &row)?.is_some());
        tx.put("projects", &json!({"id":"p","permission":1}))?;
        tx.put("chats", &json!({"id":"c","project":"p","branch":"b"}))?;
        tx.put("runs", &run)?;
        assert!(after_wait(tx, &row)?.is_some());
        let mut task = json!({"id":"t","project":"p","chat":"c","run":"r","status":"blocked"});
        tx.put("tasks", &task)?;
        assert!(after_wait(tx, &row)?.is_some());
        task["status"] = json!("completed");
        tx.put("tasks", &task)?;
        assert!(after_wait(tx, &row)?.is_none());
        let mut prior = row.clone();
        prior["after"].as_object_mut().unwrap().remove("permission");
        assert!(after_wait(tx, &prior)?.is_some());
        tx.put("projects", &json!({"id":"p","permission":2}))?;
        assert!(after_wait(tx, &row)?.is_some());
        tx.put("projects", &json!({"id":"p","permission":1}))?;
        let mut read = run.clone();
        read["editing"] = json!(false);
        for (technical, held) in [("pending",false), ("verified",false), ("failed",true), ("superseded",true)] {
            read["technical"] = json!(technical);
            tx.put("runs", &read)?;
            assert_eq!(after_wait(tx, &row)?.is_some(), held);
        }
        for field in ["project", "branch", "chat", "revision", "permission", "technical", "user"] {
            let mut other = run.clone();
            other[field] = json!("changed");
            tx.put("runs", &other)?;
            assert!(after_wait(tx, &row)?.is_some(), "{field}");
        }
        for state in [
            "queued",
            "working",
            "verifying",
            "blocked",
            "cancelled",
            "interrupted",
            "ready_to_test",
        ] {
            run["status"] = json!(state);
            tx.put("runs", &run)?;
            assert!(after_wait(tx, &row)?.is_some(), "{state}");
        }
        pending(tx, true)
    })?;
    for op in ["channel", "rollback", "install"] {
        let request = serde_json::from_value(json!({"id":id(),"op":op,"channel":"experimental"}))?;
        assert!(h.update_command(&request).is_err());
    }
    assert!(
        h.write(|tx| change_mode(tx, &mut tx.get("settings", "global")?))
            .is_err()
    );
    assert_eq!(h.write(status)?["after"], row["after"]);
    let cmd = serde_json::from_value(json!({"id":id(),"op":"cancel"}))?;
    let cancelled = h.update_command(&cmd)?;
    assert!(cancelled["after"].is_null());
    assert!(!requested(&cancelled, &json!({"updates":"auto"}), now()));
    assert!(!h.write(|tx| Ok(yes(&tx.get("settings", "global")?, "maintenancePending")))?);
    let change =
        serde_json::from_value(json!({"id":id(),"op":"channel","channel":"experimental"}))?;
    let changed = h.update_command(&change)?;
    assert_eq!(selected(&changed)?, Channel::Experimental);
    assert!(changed["pending"].is_null() && changed["approved"].is_null());
    assert!(selected(&json!({"channel":"unknown"})).is_err());
    Ok(())
}
#[test]
fn protected_backup_restores_one_compatible_profile_and_fails_closed_on_tampering() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let h = Harness::open(temp.path())?;
    let profile = h.profile().to_owned();
    let key = id();
    let dir = files::root(&profile)?.join(&key);
    fs::create_dir(&dir)?;
    let backup = dir.join("profile.sqlite");
    let launcher = dir.join("Agent Harness Desktop.exe");
    fs::write(&launcher, b"known good")?;
    h.write(|tx| tx.put("receipts", &json!({"id":"once","hash":"original"})))?;
    let sequence = n(&h.snapshot()?, "seq");
    h.backup(&backup)?;
    let mut j = Journal {
        channel: Channel::Stable,
        from_series: 1,
        to_series: 1,
        id: key.clone(),
        profile: profile.clone(),
        launcher: launcher.clone(),
        phase: Phase::Prepared,
        tray: true,
        protocol: 1,
        schema: 1,
        helper: false,
        sequence,
        backup: digest(&backup)?,
        from: "1.0.0".into(),
        to: "1.1.0".into(),
        original: digest(&launcher)?,
        target: hash("new"),
        rollback: None,
        result: String::new(),
        at: now(),
    };
    files::write_journal(&profile, &j)?;
    assert!(files::active(&profile)?.unwrap().tray);
    h.write(|tx| tx.put("receipts", &json!({"id":"once","hash":"trial"})))?;
    h.shutdown()?;
    drop(h);
    assert!(j.step(Phase::Testing).is_err());
    assert!(files::write_journal(&profile, &j).is_err());
    let mut stale = j.clone();
    j.step(Phase::Replacing)?;
    assert!(stale.step(Phase::Restoring).is_err());
    j.step(Phase::Testing)?;
    let mut success = j.clone();
    // The ticket is the sole commit point once the worker starts. A reader
    // can keep current.state open without allowing it to be replaced.
    {
        use std::os::windows::fs::OpenOptionsExt;
        let pointer = files::root(&profile)?.join("current.state");
        let _reader = fs::OpenOptions::new().read(true).share_mode(1).open(&pointer)?;
        success.step(Phase::Healthy)?;
        assert!(success.step(Phase::Restoring).is_err());
        assert!(j.step(Phase::Restoring).is_err());
        assert_eq!(files::active(&profile)?.unwrap().phase, Phase::Healthy);
    }
    files::restore_profile(&j)?;
    files::restore_profile(&j)?;
    {
        let h = Harness::open(&profile)?;
        assert_eq!(n(&h.snapshot()?, "seq"), sequence);
        assert_eq!(h.snapshot()?["receipts"].as_array().unwrap().len(), 1);
        assert_eq!(h.snapshot()?["receipts"][0]["hash"], "original");
    }
    fs::write(&backup, b"tampered")?;
    assert!(files::restore_profile(&j).is_err());
    let other = dir.join("other.image");
    fs::write(&other, b"altered")?;
    assert!(files::copy(&other, &launcher, &j.target).is_err());
    assert_eq!(digest(&launcher)?, j.original);
    fs::write(dir.join("ticket.state"), b"tampered")?;
    assert!(files::active(&profile).is_err());
    Ok(())
}
#[test]
fn app_update_notifications_obey_quiet_periods_and_deduplicate_after_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(dir.path())?;
    let stamp = now();
    let mut row = json!({"id":"app","pending":{"version":"1.1.0","notes":"do not project this text onto the desktop"}});
    h.write(|tx| {
        let mut g = tx.get("settings", "global")?;
        g["notify"] = json!(true);
        g["updates"] = json!("notify");
        g["tray"] = json!(true);
        tx.put("settings", &g)?;
        tx.put("updates", &row)
    })?;
    let mut sample = crate::background::host::Sample {
        at: stamp,
        suppressed: true,
        ..Default::default()
    };
    assert!(
        h.write(|tx| crate::background::alerts(tx, &sample))?
            .is_none()
    );
    sample.suppressed = false;
    let signal = h
        .write(|tx| crate::background::alerts(tx, &sample))?
        .context("No alert")?;
    assert_eq!(signal["counts"]["appUpdate"], 1);
    assert!(!signal.to_string().contains("project this"));
    drop(h);
    let h = Harness::open(dir.path())?;
    let check = |row: &Value, when: i64| {
        h.write(|tx| {
            tx.put("updates", row)?;
            notification(tx, &tx.get("settings", "global")?, when)
        })
    };
    assert!(check(&row, stamp + 1)?.is_none());
    row["until"] = json!(stamp + 24 * 60 * 60 * 1000);
    assert!(check(&row, stamp + 1000)?.is_none());
    assert!(check(&row, n(&row, "until"))?.is_some());
    row["pending"]["version"] = json!("1.2.0");
    row["quarantined"] = json!(["1.2.0"]);
    assert!(check(&row, n(&row, "until"))?.is_none());
    row["pending"]["version"] = json!("1.3.0");
    row["approved"] = json!("1.3.0");
    assert!(check(&row, n(&row, "until"))?.is_none());
    Ok(())
}

#[test]
fn trial_requires_a_contended_regular_verifier_lock() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("maintenance.lock");
    assert!(files::verifier_running(&path).is_err());
    assert!(files::verifier_running(dir.path()).is_err());
    let owner = files::lock(&path)?;
    assert!(files::verifier_running(&path)?);
    drop(owner);
    assert!(!files::verifier_running(&path)?);
    Ok(())
}

#[test]
fn recovery_waits_for_a_closing_owner_and_distinguishes_bad_lock_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("maintenance.lock");
    let previous = files::lock(&path)?;
    assert!(runner::wait_for_owner(&path, Duration::ZERO)?.is_none());
    let release = thread::spawn(move || {
        thread::sleep(Duration::from_millis(180));
        drop(previous);
    });
    let ours = runner::wait_for_owner(&path, Duration::from_secs(3))?;
    release.join().unwrap();
    assert!(ours.is_some());
    assert!(files::verifier_running(&path)?);
    drop(ours);
    assert!(!files::verifier_running(&path)?);
    assert!(runner::wait_for_owner(dir.path(), Duration::ZERO).is_err());
    Ok(())
}

#[test]
fn recovery_owner_cannot_keep_an_unconfirmed_trial_alive() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = dir.path().canonicalize()?;
    let updates = files::root(&profile)?;
    let ticket = id();
    fs::create_dir(updates.join(&ticket))?;
    let serial = updates.join("maintenance.lock");
    let worker = files::lock(&serial)?;
    let verifying = files::lock(&files::verification_lock(&profile, &ticket)?)?;
    let other = id();
    fs::create_dir(updates.join(&other))?;
    assert!(files::trial_has_verifier(&profile, &other).is_err());
    let unrelated = files::lock(&files::verification_lock(&profile, &other)?)?;
    let supervisor = files::lock(&profile.join("supervisor.lock"))?;
    assert!(files::trial_has_verifier(&profile, &ticket)?);
    drop(verifying);
    drop(worker);
    // The user reopens immediately, before the trial's next health poll.
    let recovery = files::lock(&serial)?;
    assert!(!files::trial_has_verifier(&profile, &ticket)?);
    drop(supervisor);
    let owner = runner::wait_for_owner(&profile.join("supervisor.lock"), Duration::ZERO)?;
    assert!(owner.is_some());
    assert!(files::trial_has_verifier(&profile, &other)?);
    drop(unrelated);
    drop(recovery);
    Ok(())
}

#[test]
fn signed_series_switch_never_inherits_automatic_install_permission() {
    let mut row = json!({"pending":{"version":"1.0.0","transition":{"series":1},"artifact":{"sha256":"new"}}});
    let settings = json!({"updates":"auto"});
    assert!(!requested(&row, &settings, now()));
    row["approved"] = json!("1.0.0");
    row["approvedDigest"] = json!("old");
    assert!(!requested(&row, &settings, now()));
    row["approvedDigest"] = json!("new");
    assert!(requested(&row, &settings, now()));
    row["quarantined"] = json!(["1.0.0"]);
    assert!(requested(&row, &settings, now()));
    row["quarantined"] = json!(["1@1.0.0"]);
    assert!(!requested(&row, &settings, now()));
}

#[test]
fn local_recovery_request_survives_missing_source_and_series_consent_is_specific() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let h = Harness::open(temp.path())?;
    let t = id();
    let row = json!({"id":"app","sourceError":"offline","previous":{"version":"1.0.8","ticket":t},
        "pending":{"version":"1.0.0","transition":{"series":1}}});
    h.write(|tx| tx.put("updates", &row))?;
    let mut cmd: Command =
        serde_json::from_value(json!({"id":id(),"op":"install","version":"1.0.0"}))?;
    assert!(confirm_series(&row, &cmd).is_err());
    cmd.switch_series = Some(2);
    assert!(confirm_series(&row, &cmd).is_err());
    cmd.switch_series = Some(1);
    confirm_series(&row, &cmd)?;
    cmd.after = Some(serde_json::from_value(
        json!({"run":id(),"chat":id(),"branch":id(),"project":id(),"revision":1}),
    )?);
    assert!(confirm_series(&row, &cmd).is_err());
    for ticket in [Value::Null, json!(id())] {
        let stale = serde_json::from_value(json!({"id":id(),"op":"rollback","version":"1.0.8","rollbackTicket":ticket}))?;
        assert!(h.update_command(&stale).is_err());
    }
    let rollback = serde_json::from_value(json!({"id":id(),"op":"rollback","version":"1.0.8","rollbackTicket":t}))?;
    let waiting = h.update_command(&rollback)?;
    assert!(requested(&waiting, &json!({"updates":"manual"}), now()));
    assert_eq!(waiting["rollback"], t);
    assert!(!should_check(&waiting, &json!({"updates":"auto"}), now()));
    for op in ["check", "defer", "install", "channel"] {
        let action = serde_json::from_value(json!({"id":id(),"op":op}))?;
        assert!(h.update_command(&action).is_err());
        assert_eq!(h.write(status)?, waiting);
    }
    let cancel = serde_json::from_value(json!({"id":id(),"op":"cancel"}))?;
    assert!(h.update_command(&cancel)?["rollback"].is_null());
    Ok(())
}
