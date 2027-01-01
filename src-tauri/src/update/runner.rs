use super::*;
use std::process::{Child, Command as Process};

// Installed-path checks have their own application identity (including
// WebView and the single-instance lock). Never accept a directory or feed.
static CHECK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
pub(crate) fn check_id() -> Option<&'static str> {
    CHECK.get().map(String::as_str)
}
#[cfg(not(feature = "rehearsal"))]
fn check_name(args: &[String]) -> Result<Option<String>> {
    if !args.iter().any(|a| a == "--check-install") {
        return Ok(None);
    }
    ensure!(
        matches!(args.len(), 3 | 4)
            && args[1] == "--check-install"
            && (args.len() == 3 || args[3] == "--tray"),
        "Unexpected installation check options."
    );
    let token = &args[2];
    ensure!(
        token.len() == 32
            && token
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
        "Invalid check identifier."
    );
    Ok(Some(format!("{}.check-{token}", crate::identity::PRODUCT)))
}
#[test]
#[cfg(not(feature = "rehearsal"))]
fn installation_check_requires_isolated_id() -> Result<()> {
    let token = "a".repeat(32);
    let mut args = ["app", "--check-install", &token, "--tray"].map(String::from);
    assert!(
        check_name(&args)?
            .unwrap()
            .ends_with(&format!(".check-{token}"))
    );
    assert!(check_name(&args[..1])?.is_none());
    args[3] = "--trial".into();
    assert!(check_name(&args).is_err());
    args[2] = "../workspace-v1".into();
    assert!(check_name(&args[..3]).is_err());
    Ok(())
}

pub(crate) fn profile() -> Result<PathBuf> {
    #[cfg(feature = "rehearsal")]
    let profile = PathBuf::from(
        std::env::var_os("AGENT_LAB_PROFILE").context("Missing disposable rehearsal profile.")?,
    );
    #[cfg(not(feature = "rehearsal"))]
    let profile = projects::within(
        &process::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData)?,
        &format!(
            "{}/workspace-v1",
            check_id().unwrap_or(crate::identity::PRODUCT)
        ),
        false,
    )?;
    ensure!(profile.is_absolute(), "Missing local installation profile.");
    Ok(profile)
}
fn command(exe: &Path, profile: &Path) -> Process {
    let mut cmd = process::hidden(exe);
    cmd.current_dir(process::system(""));
    #[cfg(feature = "rehearsal")]
    cmd.env("AGENT_LAB_PROFILE", profile);
    #[cfg(not(feature = "rehearsal"))]
    let _ = profile;
    cmd
}
pub(super) fn fault(profile: &Path, name: &str) -> bool {
    #[cfg(feature = "rehearsal")]
    {
        let file = profile.join("rehearsal-fault");
        if fs::read_to_string(&file).ok().as_deref() == Some(name) {
            if name == "startup" && profile.join("rehearsal-loss-restoring").exists() {
                return fs::write(file, "loss-restoring").is_ok();
            }
            return fs::remove_file(&file).is_ok();
        }
    }
    let _ = (profile, name);
    false
}
fn power_loss(j: &Journal, stage: &str) {
    if fault(&j.profile, stage) {
        #[cfg(feature = "rehearsal")]
        if stage == "loss-before-swap" && j.profile.join("rehearsal-overlap").exists() {
            // Keep both locks until the test proves the new launcher saw
            // the old owner. Simulate Windows finishing the exit shortly after.
            for _ in 0..240 {
                if j.profile.join("rehearsal-busy").exists() {
                    thread::sleep(Duration::from_millis(320));
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
        std::process::exit(82);
    }
}
fn previous(j: &Journal) -> Result<PathBuf> {
    let other = files::get(
        &j.profile,
        j.rollback.as_deref().context("Missing rollback ticket.")?,
    )?;
    ensure!(
        other.phase == Phase::Healthy
            && other.launcher == j.launcher
            && other.original == j.target
            && other.target == j.original
            && other.to_series == j.from_series
            && other.from_series == j.to_series
            && other.to == j.from
            && other.from == j.to,
        "The last working build does not match this installation."
    );
    let image = projects::within(&files::dir(&j.profile, &other.id)?, "original.image", true)?;
    ensure!(digest(&image)? == j.target, "The recovery build changed.");
    Ok(image)
}
fn target(j: &Journal) -> Result<PathBuf> {
    if j.rollback.is_some() {
        return previous(j);
    }
    let feed = Feed::configured()?;
    let (r, _) = release_from(&j.profile, &j.id, &feed, j.channel)?;
    ensure!(
        r.version == j.to
            && r.artifact.sha256 == j.target
            && r.transition.as_ref().map_or(j.from_series, |t| t.series) == j.to_series,
        "Package no longer matches its signed approval."
    );
    let image = projects::within(&files::dir(&j.profile, &j.id)?, "candidate.image", true)?;
    r.artifact.verify(&image)?;
    Ok(image)
}
fn verified_source(j: &Journal) -> Result<PathBuf> {
    let file = projects::within(&files::dir(&j.profile, &j.id)?, "original.image", true)?;
    ensure!(
        digest(&file)? == j.original,
        "The original application backup needs repair."
    );
    Ok(file)
}
pub(super) fn arm(h: &Harness, row: &Value, tray: bool) -> Result<()> {
    ensure!(h.0.maintenance.blocked(), "The workspace must be locked.");
    let profile = h.profile();
    let _exclusive = files::lock(&files::root(profile)?.join("maintenance.lock"))?;
    ensure!(
        files::active(profile)?.is_none_or(|j| j.done()),
        "Finish the earlier recovery first."
    );
    let launcher = std::env::current_exe()?.canonicalize()?;
    files::safe_launcher(&launcher)?;
    ensure!(
        self::profile()?.canonicalize()? == profile,
        "The launcher and workspace use different profiles."
    );
    let original = digest(&launcher)?;
    let channel = selected(row)?;
    {
        let mut db = h.db()?;
        let tx = Tx(db.transaction()?, h.profile());
        let settings = tx.get("settings", "global")?;
        ensure!(
            status(&tx)? == *row
                && requested(row, &settings, now())
                && yes(&settings, "maintenancePending")
                && after_wait(&tx, row)?.is_none(),
            "The requested release, run outcome or idle state changed."
        );
        crate::addons::verify_update_profile(&tx.0).map_err(|_| {
            anyhow::anyhow!("Check installed extensions and their rollback copies in Extensions before restarting.")
        })?;
        tx.commit()?;
    }
    let rollback = row["rollback"].as_str().map(str::to_owned);
    let (ticket, to, target_hash, to_series) = if let Some(key) = &rollback {
        // Recheck the setup baseline with maintenance locked and the UI
        // frozen. No database transaction is held during file verification.
        ensure!(row["previous"]["ticket"] == *key);
        files::check_rollback(profile, &row["previous"], &launcher, feed::installed())?;
        let parent = files::get(profile, key)?;
        let ticket = id();
        fs::create_dir(files::root(profile)?.join(&ticket))?;
        (ticket, parent.from, parent.original, parent.from_series)
    } else {
        let ticket = s(row, "folder");
        let feed = Feed::configured()?;
        let (release, doc) = release_from(profile, ticket, &feed, channel)?;
        ensure!(
            serde_json::to_value(&release)? == row["pending"],
            "The staged release changed."
        );
        let mut db = h.db()?;
        let tx = Tx(db.transaction()?, h.profile());
        feed.current(&tx, &doc)?;
        ensure!(status(&tx)? == *row, "An update preference changed.");
        tx.commit()?;
        (
            ticket.into(),
            release.version,
            release.artifact.sha256,
            release.transition.map_or(doc.catalog.series, |t| t.series),
        )
    };
    let dir = files::dir(profile, &ticket)?;
    let helper = broker::status();
    if yes(&helper, "available") {
        broker::check_upgrade(&target_hash)?;
        ensure!(
            helper["protocol"] == broker::PROTOCOL,
            "The helper protocol requires a coordinated update."
        );
    }
    let mut j = Journal {
        channel,
        id: ticket,
        profile: profile.to_owned(),
        launcher: launcher.clone(),
        phase: Phase::Prepared,
        tray,
        protocol: broker::PROTOCOL,
        schema: feed::SCHEMA,
        helper: yes(&helper, "available"),
        sequence: 0,
        backup: String::new(),
        from_series: feed::series()?,
        to_series,
        from: feed::installed().to_owned(),
        to,
        original,
        target: target_hash,
        rollback,
        result: String::new(),
        at: now(),
    };
    let source = target(&j)?;
    let size = source.metadata()?.len();
    ensure!(
        !fault(profile, "low-space"),
        "Insufficient free space to restore the current profile."
    );
    files::enough_space(profile, &launcher, size)?;
    ensure!(
        j.original != j.target,
        "An update must provide a different executable."
    );
    let runner = dir.join("Runner.exe");
    files::copy(&launcher, &dir.join("original.image"), &j.original)?;
    files::copy(&launcher, &runner, &j.original)?;
    let backup = dir.join("profile.sqlite");
    let tmp = tempfile::Builder::new()
        .prefix("snapshot-")
        .tempdir_in(&dir)?;
    let snapshot = tmp.path().join("profile.sqlite");
    {
        let db = h.db()?;
        ensure!(
            idle::persisted(&db)?.is_none(),
            "New work arrived before the checkpoint."
        );
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        j.sequence = seq(&db)?;
        crate::store::backup(&db, &snapshot)?;
    }
    j.backup = digest(&snapshot)?;
    files::copy(&snapshot, &backup, &j.backup)?;
    files::verify_database(&backup, j.sequence)?;
    files::write_journal(profile, &j)?;
    if let Err(e) = start_worker(&runner, &j, "--maintenance-worker") {
        j.result =
            "Windows could not start the maintenance worker. The original version is intact."
                .to_owned();
        j.step(Phase::Recovered)?;
        return Err(e);
    }
    Ok(())
}

// A just-terminated verifier can still own its Windows lock when the
// launcher is opened. Only lock contention means another owner is active.
// A bad file, broken storage or denied access must surface as an error.
pub(super) fn wait_for_owner(path: &Path, limit: Duration) -> Result<Option<fs::File>> {
    let started = Instant::now();
    loop {
        match files::lock(path) {
            Ok(file) => return Ok(Some(file)),
            Err(e)
                if matches!(
                    e.downcast_ref::<fs::TryLockError>(),
                    Some(fs::TryLockError::WouldBlock)
                ) =>
            {
                if started.elapsed() >= limit {
                    return Ok(None);
                }
                thread::sleep(Duration::from_millis(90));
            }
            Err(e) => return Err(e),
        }
    }
}

fn acquire(path: &Path, limit: Duration) -> Result<fs::File> {
    wait_for_owner(path, limit)?.context("Another maintenance owner is still active.")
}

const HANDOFF: &str = "worker-start.lock";

// The caller owns maintenance.lock until this handshake completes. Observe
// the verified child take a second lock before releasing the previous owner.
// Waiting for full child exit here would prevent Windows replacing the image.
fn start_worker(runner: &Path, j: &Journal, command_name: &str) -> Result<()> {
    let slot = projects::within(&files::dir(&j.profile, &j.id)?, HANDOFF, false)?;
    drop(files::lock(&slot)?);
    let mut child = command(runner, &j.profile)
        .args([command_name, &j.id])
        .spawn()?;
    let start = Instant::now();
    let handoff = (|| -> Result<()> {
        loop {
            if let Some(code) = child.try_wait()? {
                bail!("Maintenance worker exited before confirming startup ({code}).");
            }
            if files::verifier_running(&slot)? {
                return Ok(());
            }
            ensure!(
                start.elapsed() < Duration::from_secs(15),
                "Maintenance worker did not confirm startup."
            );
            thread::sleep(Duration::from_millis(40));
        }
    })();
    if handoff.is_err() && child.try_wait()?.is_none() && child.kill().is_ok() {
        let _ = child.wait();
    }
    handoff
}

fn launch(j: &Journal, trial: bool) -> Result<Child> {
    let mut cmd = command(&j.launcher, &j.profile);
    if j.tray {
        cmd.arg("--tray");
    }
    if trial {
        cmd.args(["--trial", &j.id]);
    }
    cmd.spawn()
        .context("Windows could not launch the workspace.")
}
fn replace(j: &Journal, source: &Path, expect: &str, want: &str) -> Result<()> {
    let start = Instant::now();
    loop {
        files::safe_launcher(&j.launcher)?;
        let current = digest(&j.launcher)?;
        if current == want {
            return Ok(());
        }
        ensure!(
            current == expect,
            "Another application changed the launcher. The file was preserved."
        );
        match files::copy(source, &j.launcher, want) {
            Ok(()) => return Ok(()),
            Err(e) if start.elapsed() > Duration::from_secs(20) => return Err(e),
            _ => thread::sleep(Duration::from_millis(220)),
        }
    }
}
fn recover(j: &mut Journal, why: &str) -> Result<()> {
    let _owner = acquire(&j.profile.join("supervisor.lock"), Duration::from_secs(60))?;
    let original = verified_source(j)?;
    let changed = matches!(j.phase, Phase::Testing | Phase::Restoring);
    j.result = crate::secrets::redact(why).chars().take(350).collect();
    j.step(Phase::Restoring)?;
    power_loss(j, "loss-restoring");
    replace(j, &original, &j.target, &j.original)?;
    if changed {
        files::restore_profile(j)?;
    }
    j.step(Phase::Recovered)?;
    drop(_owner);
    launch(j, false)?;
    Ok(())
}
fn wait_for_health(j: &Journal, child: &mut Child) -> Result<()> {
    let file = files::dir(&j.profile, &j.id)?.join("ready");
    let timeout = if fault(&j.profile, "timeout") {
        Duration::from_millis(1)
    } else {
        Duration::from_secs(100)
    };
    let start = Instant::now();
    loop {
        if let Some(code) = child.try_wait()? {
            bail!("New build exited during startup ({code}).");
        }
        ensure!(start.elapsed() < timeout, "Startup health check timed out.");
        if file.is_file() {
            let data = storage::private::dpapi(&fs::read(&file)?, false)?;
            let proof: Value = serde_json::from_slice(&data)?;
            ensure!(
                proof["id"] == j.id
                    && proof["pid"] == child.id()
                    && proof["version"] == j.to
                    && proof["target"] == j.target
                    && proof["ticketAt"] == j.at,
                "Invalid startup acknowledgement."
            );
            return Ok(());
        }
        thread::sleep(Duration::from_millis(120));
    }
}
fn install(j: &mut Journal) -> Result<()> {
    let owner = acquire(&j.profile.join("supervisor.lock"), Duration::from_secs(60))?;
    let image = target(j)?;
    verified_source(j)?;
    let backup = projects::within(&files::dir(&j.profile, &j.id)?, "profile.sqlite", true)?;
    ensure!(digest(&backup)? == j.backup, "Recovery checkpoint changed.");
    files::verify_database(&backup, j.sequence)?;
    files::verify_database(&j.profile.join("workspace.sqlite"), j.sequence)?;
    j.step(Phase::Replacing)?;
    power_loss(j, "loss-before-swap");
    replace(j, &image, &j.original, &j.target)?;
    power_loss(j, "loss-after-swap");
    let _verifier = files::lock(&files::verification_lock(&j.profile, &j.id)?)?;
    j.step(Phase::Testing)?;
    drop(owner);
    if fault(&j.profile, "startup") {
        bail!("Rehearsal startup failed before opening the workspace.");
    }
    let mut child = launch(j, true)?;
    let result = wait_for_health(j, &mut child).and_then(|_| {
        power_loss(j, "loss-after-ready");
        j.result = format!(
            "{} {}.",
            if j.rollback.is_some() {
                "Returned to"
            } else {
                "Installed"
            },
            j.to
        );
        j.step(Phase::Healthy)
    });
    if let Err(e) = result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    Ok(())
}

// Returns true when this invocation's only job is to finish maintenance.
// The caller cannot supply arbitrary install paths, commands or feed URLs.
pub fn entry(args: &[String]) -> Result<bool> {
    if args.iter().skip(1).any(|a| a == "--install-creative-tools") {
        ensure!(
            args.len() == 2,
            "Unexpected creative tool installation options."
        );
        crate::desktop::install_offline()?;
        return Ok(true);
    }
    #[cfg(not(feature = "rehearsal"))]
    if let Some(name) = check_name(args)? {
        let local = process::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData)?;
        let marker = projects::within(&local, &format!("{name}/target-profile-owner"), true)?;
        ensure!(
            marker.metadata()?.len() == 32 && fs::read_to_string(marker)? == args[2],
            "Missing isolated check marker."
        );
        ensure!(
            CHECK.set(name).is_ok() && !profile()?.join("Updates/current.state").try_exists()?,
            "Cannot run maintenance during an installation check."
        );
        return Ok(false);
    }
    let flag = args.get(1).map(String::as_str).unwrap_or_default();
    let worker = matches!(flag, "--maintenance-worker" | "--maintenance-recover");
    let trial = args.iter().position(|v| v == "--trial");
    let root = profile()?;
    if !root.join("Updates/current.state").exists() {
        ensure!(!worker && trial.is_none(), "No pending installation.");
        return Ok(false);
    }
    ensure!(
        !broker::elevated()?,
        "Use the ordinary Windows account to update."
    );
    let root = root.canonicalize()?;
    let mut j = files::active(&root)?.context("A maintenance receipt is missing.")?;
    let lock = files::root(&root)?.join("maintenance.lock");
    let exe = std::env::current_exe()?.canonicalize()?;
    if worker {
        ensure!(
            args.len() == 3 && args[2] == j.id && !j.done(),
            "Stale maintenance request."
        );
        let helper = projects::within(&files::dir(&root, &j.id)?, "Runner.exe", true)?;
        ensure!(
            exe == helper && digest(&exe)? == j.original && feed::installed() == j.from,
            "Unexpected maintenance worker."
        );
        let startup = acquire(
            &projects::within(&files::dir(&root, &j.id)?, HANDOFF, false)?,
            Duration::from_secs(3),
        )?;
        let _guard = acquire(&lock, Duration::from_secs(30))?;
        drop(startup);
        let current = files::active(&root)?.context("Maintenance cancelled.")?;
        if current.id != j.id || current.done() {
            return Ok(true);
        }
        j = current;
        if flag == "--maintenance-worker" && j.phase == Phase::Prepared {
            if let Err(e) = install(&mut j) {
                recover(&mut j, &format!("Update failed. {e:#}"))?;
            }
        } else {
            recover(
                &mut j,
                "Installation interrupted. Restored the previous build and workspace.",
            )?;
        }
        return Ok(true);
    }
    if let Some(i) = trial {
        ensure!(
            j.phase == Phase::Testing
                && args.get(i + 1) == Some(&j.id)
                && exe == j.launcher
                && digest(&exe)? == j.target
                && files::verifier_running(&lock)?
                && files::trial_has_verifier(&root, &j.id)?,
            "Trial has no active verifier."
        );
        if fault(&root, "migration") {
            let db = rusqlite::Connection::open(root.join("workspace.sqlite"))?;
            db.execute_batch("PRAGMA user_version=999;")?;
        }
        return Ok(false);
    }
    if j.done() {
        return Ok(false);
    }
    ensure!(
        exe == j.launcher,
        "Recover the interrupted installation from its original launcher."
    );
    #[cfg(feature = "rehearsal")]
    if root.join("rehearsal-overlap").exists() && files::verifier_running(&lock)? {
        fs::write(root.join("rehearsal-busy"), "observed")?;
    }
    // A previous owner may be exiting. Give Windows time to release its
    // handles, then reread the ticket under both locks before recovering.
    let grace = Duration::from_secs(4);
    let Some(_lock) = wait_for_owner(&lock, grace)? else {
        return Ok(true);
    };
    // A trial can still be releasing the workspace. Its verifier is gone
    // now that we hold the maintenance lock. Wait for the trial to exit.
    let pending = files::active(&root)?.context("Maintenance cancelled.")?;
    if pending.done() || pending.id != j.id {
        return Ok(true);
    }
    let release = if pending.phase == Phase::Testing {
        Duration::from_secs(30)
    } else {
        grace
    };
    let Some(_owner) = wait_for_owner(&root.join("supervisor.lock"), release)? else {
        ensure!(
            pending.phase != Phase::Testing,
            "The trial is closing. Reopen the workspace to complete recovery."
        );
        return Ok(true);
    };
    let current = files::active(&root)?.context("Maintenance cancelled.")?;
    if current.done() || current.id != j.id {
        return Ok(true);
    }
    ensure!(exe == current.launcher, "The recovery launcher changed.");
    j = current;
    let helper = projects::within(&files::dir(&root, &j.id)?, "Runner.exe", true)?;
    ensure!(
        digest(&helper)? == j.original,
        "The recovery helper needs repair."
    );
    start_worker(&helper, &j, "--maintenance-recover")?;
    Ok(true)
}
