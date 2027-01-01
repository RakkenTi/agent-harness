use super::*;
use tauri::{AppHandle, Emitter, Manager};

fn acknowledge(h: &Harness, j: &Journal) -> Result<()> {
    ensure!(
        j.phase == Phase::Testing
            && j.to_series == feed::series()?
            && j.to == feed::installed()
            && j.target == digest(&j.launcher)?,
        "Different version at first launch."
    );
    if j.rollback.is_none() && j.from_series != j.to_series {
        Feed::configured().context("The new series requires a verified update source.")?;
    }
    if j.helper {
        broker::check_upgrade(&j.target)?;
        let helper = broker::status();
        ensure!(
            yes(&helper, "available") && helper["protocol"] == j.protocol,
            "A compatible restricted helper is required."
        );
    }
    h.write(|tx| {
        let schema: i64 =
            tx.0.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        crate::plugins::compatible_profile(&tx.get("settings", "global")?)
            .context("This build is incompatible with the installed local packages.")?;
        crate::addons::verify_update_profile(&tx.0).map_err(|_| {
            anyhow::anyhow!(
                "This build could not verify the installed extensions and their rollback copies."
            )
        })?;
        let check: String =
            tx.0.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        ensure!(
            schema == j.schema
                && check == "ok"
                && seq(&tx.0)? >= j.sequence
                && idle::persisted(&tx.0)?.is_none(),
            "Database or scheduler health check failed."
        );
        let row = json!({"id":j.id,"at":now()});
        tx.put("health", &row)?;
        ensure!(
            tx.get("health", &j.id)? == row,
            "Could not read the health write."
        );
        tx.remove("health", &j.id)
    })?;
    let proof = json!({"id":j.id,"pid":std::process::id(),"version":feed::installed(),"target":j.target,"ticketAt":j.at});
    files::atomic(
        &files::dir(h.profile(), &j.id)?.join("ready"),
        &storage::private::dpapi(&serde_json::to_vec(&proof)?, true)?,
    )?;
    let start = Instant::now();
    loop {
        // Read the receipt last. The worker can commit and release the
        // verification lock between two observations.
        let verifying = files::trial_has_verifier(h.profile(), &j.id)?;
        let current = files::get(h.profile(), &j.id)?;
        if current.phase == Phase::Healthy {
            return Ok(());
        }
        ensure!(
            current.phase == Phase::Testing && start.elapsed() < Duration::from_secs(110),
            "No health confirmation from the update worker."
        );
        // Never dispatch user work if the verifying worker disappeared.
        ensure!(verifying, "The update was interrupted.");
        thread::sleep(Duration::from_millis(90));
    }
}

fn last_result(tx: &Tx, receipt: Option<&Journal>) -> Result<()> {
    let mut row = status(tx)?;
    pending(tx, false)?;
    row["waiting"] = Value::Null;
    row["sourceError"] = json!(Feed::configured().err().map(|e| e.to_string()));
    if let Some(j) = receipt.filter(|j| row["lastTicket"] != j.id) {
        ensure!(j.done(), "The previous installation has not completed.");
        clear_request(&mut row);
        row["lastTicket"] = json!(j.id);
        row["pending"] = Value::Null;
        row["staged"] = Value::Null;
        row["folder"] = Value::Null;
        row["approved"] = Value::Null;
        row["rollback"] = Value::Null;
        row["nextCheck"] = json!(now() + CHECK_INTERVAL);
        row["until"] = Value::Null;
        if j.phase == Phase::Healthy {
            row["previous"] = if j.rollback.is_some() {
                Value::Null
            } else {
                json!({"version":j.from,"ticket":j.id})
            };
        }
        if j.rollback.is_some() || j.phase == Phase::Recovered {
            let bad = if j.rollback.is_some() && j.phase == Phase::Healthy {
                scoped_version(j.from_series.into(), &j.from)
            } else {
                scoped_version(j.to_series.into(), &j.to)
            };
            if !row["quarantined"]
                .as_array()
                .is_some_and(|v| v.iter().any(|x| x == &bad))
            {
                let mut list = row["quarantined"].as_array().cloned().unwrap_or_default();
                list.push(json!(bad));
                row["quarantined"] = json!(list);
            }
        }
        let msg = if j.phase == Phase::Recovered {
            format!("Kept {}. {}", j.from, j.result)
        } else {
            j.result.clone()
        };
        row["notice"] = json!(msg);
        summarize(&mut row, &msg);
        tx.audit(&json!({}), "Application update", &msg)?;
    }
    tx.put("updates", &row)
}

// A separate setup can change the launcher or its installation baseline
// without changing the profile's lastTicket. Also handle a queued request
// that survived quitting for setup. Leave ordinary update approvals alone.
fn reconcile_rollback(tx: &Tx) -> Result<bool> {
    let launcher = std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .ok();
    reconcile_for(tx, launcher.as_deref(), feed::installed())
}

fn reconcile_for(tx: &Tx, launcher: Option<&Path>, installed: &str) -> Result<bool> {
    let mut row = status(tx)?;
    let queued = !row["rollback"].is_null();
    if row["previous"].is_null() && !queued {
        return Ok(false);
    }
    let valid = launcher
        .is_some_and(|exe| files::check_rollback(tx.1, &row["previous"], exe, installed).is_ok());
    if valid && (!queued || row["rollback"] == row["previous"]["ticket"]) {
        return Ok(true);
    }
    if !valid {
        row["previous"] = Value::Null;
    }
    if queued {
        row["rollback"] = Value::Null;
        row["staged"] = Value::Null;
        row["waiting"] = Value::Null;
        pending(tx, false)?;
    }
    summarize(
        &mut row,
        "The saved rollback could not be verified for this installation. Backup files were preserved.",
    );
    tx.put("updates", &row)?;
    Ok(false)
}

impl Harness {
    // Called once from the main renderer after it has read and rendered an
    // actual snapshot. Services start only after a durable health receipt.
    pub(crate) fn startup_health(&self, app: &AppHandle, watermark: i64) -> Result<()> {
        ensure!(
            app.tray_by_id("extension").is_some(),
            "Tray registration failed."
        );
        let main = app
            .get_webview_window("main")
            .context("Main window is missing.")?;
        let _ = main.inner_size()?;
        let hidden = !main.is_visible()?;
        #[cfg(feature = "rehearsal")]
        {
            use std::io::Write;
            let mut file = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.profile().join("rehearsal-visibility.jsonl"))?;
            writeln!(
                file,
                "{}",
                json!({"at":now(),"pid":std::process::id(),"version":feed::installed(),"tray":hidden})
            )?;
        }
        let snap = self.snapshot()?;
        ensure!(
            watermark >= 0 && watermark <= n(&snap, "seq") && snap["projects"][0]["id"].is_string(),
            "Window and supervisor did not restore a matching workspace."
        );
        if let Some(j) = files::active(self.profile())?.filter(|j| !j.done()) {
            ensure!(
                j.tray == hidden,
                "The new workspace did not restore the previous window or tray state."
            );
            acknowledge(self, &j)?;
        }
        let receipt = files::active(self.profile())?;
        self.write(|tx| {
            last_result(tx, receipt.as_ref())?;
            reconcile_rollback(tx)?;
            Ok(())
        })?;
        self.0.maintenance.ready.store(true, Ordering::Release);
        Ok(())
    }
    fn set_wait(&self, why: &str) -> Result<()> {
        self.write(|tx| {
            let mut row = status(tx)?;
            if row["waiting"] != why {
                row["waiting"] = json!(why);
                tx.put("updates", &row)?;
            }
            Ok(())
        })
    }
    fn pause_for_input(&self, reason: &str) -> Result<()> {
        self.write(|tx| defer(tx, now() + INTERACTIVE_DELAY, reason))
    }
    fn handoff(&self, app: &AppHandle, row: &Value, epoch: u64) -> Result<bool> {
        let gate = &self.0.maintenance;
        if app
            .webview_windows()
            .keys()
            .any(|key| key != "main" && !key.starts_with("notice-"))
        {
            self.set_wait("Close detached panels before the restart.")?;
            return Ok(false);
        }
        if let Some(reason) = self.busy_reason()? {
            self.set_wait(&reason)?;
            return Ok(false);
        }
        // A staged release may have been withdrawn during a long idle wait.
        // Refresh before locking the UI. A failed check defers installation,
        // while local rollback remains independent of the update source.
        let refreshed;
        let row = if row["rollback"].is_null() {
            self.check_catalog(&Feed::configured()?)?;
            let (candidate, settings) =
                self.write(|tx| Ok((status(tx)?, tx.get("settings", "global")?)))?;
            if !yes(&settings, "maintenancePending")
                || !requested(&candidate, &settings, now())
                || candidate["pending"] != row["pending"]
                || candidate["folder"] != row["folder"]
                || candidate["staged"] != row["staged"]
            {
                return Ok(false);
            }
            refreshed = candidate;
            &refreshed
        } else {
            row
        };
        let key = match gate.offer(epoch) {
            Ok(key) => key,
            Err(_) => return Ok(false),
        };
        let handoff = (|| -> Result<bool> {
            app.emit_to("main", "maintenance-offer", &key)?;
            let start = Instant::now();
            while gate.response()?.is_none() && start.elapsed() < Duration::from_secs(8) {
                thread::sleep(Duration::from_millis(50));
            }
            if gate.response()? != Some(true) {
                self.pause_for_input("Waiting for saved drafts and a responsive main window.")?;
                return Ok(false);
            }
            let tray = !app
                .get_webview_window("main")
                .context("Missing main window.")?
                .is_visible()?;
            if gate.freeze(&key, epoch).is_err() {
                return Ok(false);
            }
            if self.busy_reason()?.is_some()
                || app
                    .webview_windows()
                    .keys()
                    .any(|key| key != "main" && !key.starts_with("notice-"))
            {
                return Ok(false);
            }
            runner::arm(self, row, tray)?;
            Ok(true)
        })();
        if !matches!(handoff, Ok(true)) {
            gate.release();
            let _ = app.emit_to("main", "maintenance-end", &key);
        }
        handoff
    }
    fn update_tick(&self, app: &AppHandle) -> Result<bool> {
        let gate = &self.0.maintenance;
        let Ok(_check) = gate.action.try_lock() else {
            return Ok(false);
        };
        let (mut row, mut global) =
            self.write(|tx| Ok((status(tx)?, tx.get("settings", "global")?)))?;
        if should_check(&row, &global, now()) {
            self.check_catalog(&Feed::configured()?)?;
            (row, global) = self.write(|tx| Ok((status(tx)?, tx.get("settings", "global")?)))?;
        }
        if !requested(&row, &global, now()) {
            if yes(&global, "maintenancePending") {
                self.write(|tx| pending(tx, false))?;
            }
            return Ok(false);
        }
        if let Some(reason) = self.write(|tx| after_wait(tx, &row))? {
            if yes(&global, "maintenancePending") {
                self.write(|tx| pending(tx, false))?;
            }
            self.set_wait(reason)?;
            return Ok(false);
        }
        if !yes(&global, "maintenancePending") {
            // Staging pauses proactive dispatch. Do not strand a queued dependency.
            let busy = idle::persisted(&*self.db()?)?;
            if let Some(reason) = busy {
                self.set_wait(&reason)?;
                return Ok(false);
            }
            let epoch = gate.epoch()?;
            if row["rollback"].is_null() {
                self.set_wait("Checking the signed download…")?;
                self.prepare_download(&Feed::configured()?, &row)?;
            } else if !self.write(reconcile_rollback)? {
                // Hash before staging. Holding the database during the idle
                // handoff can queue a background reader on every attempt.
                return Ok(false);
            }
            if gate.epoch()? != epoch {
                self.pause_for_input("New activity deferred the restart.")?;
                return Ok(false);
            }
            self.write(|tx| {
                let current = tx.get("settings", "global")?;
                let mut fresh = status(tx)?;
                if requested(&fresh, &current, now())
                    && idle::persisted(&tx.0)?.is_none()
                    && after_wait(tx, &fresh)?.is_none()
                    && fresh["pending"] == row["pending"]
                    && fresh["rollback"] == row["rollback"]
                {
                    fresh["staged"] = json!(now());
                    fresh["waiting"] = json!("Waiting for idle. New work will defer the restart.");
                    tx.put("updates", &fresh)?;
                    pending(tx, true)?;
                }
                Ok(())
            })?;
            return Ok(false);
        }
        let epoch = gate.epoch()?;
        let recent = gate.recent_input()?.max(n(&row, "staged"));
        if now() - recent
            < if cfg!(feature = "rehearsal") {
                1500
            } else {
                10000
            }
        {
            return Ok(false);
        }
        self.handoff(app, &row, epoch)
    }
    pub(crate) fn update_loop(&self, app: AppHandle) {
        let mut cleanup = 3;
        while !self.0.stopping.load(Ordering::Acquire) {
            if cleanup > 0 {
                cleanup = if files::tidy(self.profile()).is_ok() {
                    0
                } else {
                    cleanup - 1
                };
            }
            match self.update_tick(&app) {
                Ok(true) => {
                    app.exit(0);
                    return;
                }
                Ok(false) => (),
                Err(e) => {
                    self.0.maintenance.release();
                    let _ = self.update_failure(&format!("Update held. {e:#}"));
                }
            }
            for _ in 0..if cfg!(feature = "rehearsal") { 5 } else { 15 } {
                if self.0.stopping.load(Ordering::Acquire) {
                    return;
                }
                thread::sleep(Duration::from_millis(200));
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_setup_reconciles_even_an_already_reported_signed_update() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let h = Harness::open(&root.join("workspace-v1"))?;
        let setup = root.join(".setup");
        fs::create_dir(&setup)?;
        let receipt = setup.join("receipt.json");
        let launcher = root.join("Agent Harness Desktop.exe");
        fs::write(&launcher, b"signed update")?;
        let mut j = Journal {
            channel: Channel::Stable,
            from_series: 1,
            to_series: 1,
            id: id(),
            profile: h.profile().to_owned(),
            launcher: launcher.clone(),
            phase: Phase::Prepared,
            tray: false,
            protocol: 1,
            schema: 1,
            helper: false,
            sequence: 0,
            backup: hash("snapshot"),
            from: "1.0.2".into(),
            to: "1.0.3".into(),
            original: hash("original"),
            target: digest(&launcher)?,
            rollback: None,
            result: "Installed 1.0.3.".into(),
            at: now(),
        };
        let folder = files::root(h.profile())?.join(&j.id);
        fs::create_dir(&folder)?;
        fs::write(folder.join("original.image"), b"original")?;
        files::write_journal(h.profile(), &j)?;
        j.step(Phase::Replacing)?;
        j.step(Phase::Testing)?;
        j.step(Phase::Healthy)?;
        let reconcile = || {
            h.write(|tx| {
                last_result(tx, Some(&j))?;
                reconcile_for(tx, Some(&launcher), &j.to)
            })
        };
        let mut record = json!({"Owner":crate::identity::PRODUCT, "Current":{
            "Version":j.from, "Hash":j.original.to_ascii_uppercase(),
            "BaseVersion":null, "BaseHash":null, "Uninstall":"retained"
        }});
        fs::write(&receipt, serde_json::to_vec(&record)?)?;
        assert!(reconcile()?);
        let previous = h.write(status)?["previous"].clone();
        assert_eq!(previous, json!({"ticket":j.id,"version":j.from}));

        // Repair using the original setup keeps the previous build available.
        record["Current"] = json!({"Version":j.to,"Hash":j.target.to_ascii_uppercase(),
            "BaseVersion":j.from,"BaseHash":j.original.to_ascii_uppercase(),"Proof":j.id});
        fs::write(&receipt, serde_json::to_vec(&record)?)?;
        assert!(reconcile()?);
        // A later signed update may also roll back to a build above the setup baseline.
        record["Current"]["BaseVersion"] = json!("1.0.1");
        record["Current"]["BaseHash"] = json!(hash("earlier setup"));
        fs::write(&receipt, serde_json::to_vec(&record)?)?;
        assert!(reconcile()?);
        let check = || files::check_rollback(h.profile(), &previous, &launcher, &j.to);
        assert!(files::check_rollback(h.profile(), &previous, &launcher, "1.0.4").is_err());
        fs::write(&launcher, b"manual replacement")?;
        assert!(check().is_err());
        fs::write(&launcher, b"signed update")?;
        record["Current"]["BaseVersion"] = json!(j.from);
        fs::write(&receipt, serde_json::to_vec(&record)?)?;
        assert!(check().is_err(), "Same setup version with different bytes");
        record["Current"]["BaseHash"] = Value::Null;
        fs::write(&receipt, serde_json::to_vec(&record)?)?;
        assert!(check().is_err());
        fs::write(&receipt, vec![b' '; 65537])?;
        assert!(check().is_err());

        // Installing the matching newer setup leaves the image and ticket
        // unchanged but makes an older image unrecognizable to that setup.
        record["Current"] = json!({"Version":j.to,"Hash":j.target.to_ascii_uppercase()});
        let bytes = serde_json::to_vec(&record)?;
        fs::write(&receipt, &bytes)?;
        h.write(|tx| {
            let mut row = status(tx)?;
            row["rollback"] = json!(j.id);
            row["staged"] = json!(now());
            tx.put("updates", &row)?;
            pending(tx, true)
        })?;
        assert!(!reconcile()?);
        let after = h.write(status)?;
        assert!(after["previous"].is_null() && after["rollback"].is_null());
        assert!(after["staged"].is_null() && after["lastTicket"] == j.id);
        assert!(!h.write(|tx| Ok(yes(&tx.get("settings", "global")?, "maintenancePending")))?);
        assert!(!reconcile()?);
        assert_eq!(h.write(status)?, after);
        assert_eq!(fs::read(receipt)?, bytes);
        assert_eq!(digest(&folder.join("original.image"))?, j.original);
        Ok(())
    }

    #[test]
    fn recovery_does_not_duplicate_receipts_or_reoffer_rejected_installations() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let h = Harness::open(temp.path())?;
        let mut j = Journal {
            channel: Channel::Stable,
            from_series: 0,
            to_series: 0,
            id: id(),
            profile: h.profile().to_owned(),
            launcher: "demo".into(),
            phase: Phase::Recovered,
            tray: true,
            protocol: 1,
            schema: 1,
            helper: false,
            sequence: 0,
            backup: "backup".into(),
            from: "1.0.0".into(),
            to: "1.1.0".into(),
            original: "old".into(),
            target: "new".into(),
            rollback: None,
            result: "Failed migration".into(),
            at: now(),
        };
        // A pre-series launcher rejects unknown journal fields on rollback.
        let legacy = serde_json::to_value(&j)?;
        for key in ["from_series", "to_series"] {
            assert!(legacy.get(key).is_none());
        }
        let decoded: Journal = serde_json::from_value(legacy)?;
        assert_eq!((decoded.from_series, decoded.to_series), (0, 0));
        let mut switched = decoded;
        switched.to_series = 1;
        assert_eq!(serde_json::to_value(&switched)?["to_series"], 1);
        switched.from_series = 1;
        switched.to_series = 0;
        let rollback = serde_json::to_value(&switched)?;
        assert!(rollback.get("to_series").is_none());
        assert_eq!(rollback["from_series"], 1);
        h.write(|tx| last_result(tx, Some(&j)))?;
        let first = h.write(status)?;
        assert!(quarantined(&first, "1.1.0"));
        h.write(|tx| last_result(tx, Some(&j)))?;
        assert_eq!(h.write(status)?, first);
        j.phase = Phase::Healthy;
        j.id = id();
        j.to = "1.2.0".to_owned();
        j.result = "Installed 1.2.0.".to_owned();
        h.write(|tx| last_result(tx, Some(&j)))?;
        assert_eq!(h.write(status)?["previous"]["version"], "1.0.0");
        Ok(())
    }
}
