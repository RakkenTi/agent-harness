//! All replacements are within one volume. Keep the known-good image and
//! profile in private storage until the new supervisor proves it is usable.
use super::*;
use crate::storage::private::dpapi;
use std::{
    io::Write,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
};
use tempfile::NamedTempFile;
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

fn ordinary(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.file_attributes() & 0x400 == 0,
        "Expected a local, regular file."
    );
    Ok(())
}
fn replace(temp: NamedTempFile, path: &Path) -> Result<()> {
    if path.exists() {
        ordinary(path)?;
    }
    temp.as_file().sync_all()?;
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let src = wide(temp.path());
    let dest = wide(path);
    let temp = temp.into_temp_path();
    let result = unsafe {
        MoveFileExW(
            src.as_ptr(),
            dest.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    drop(temp);
    Ok(())
}
pub(super) fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    let mut tmp = NamedTempFile::new_in(path.parent().context("Missing update directory.")?)?;
    tmp.write_all(data)?;
    replace(tmp, path)
}
pub(super) fn copy(source: &Path, output: &Path, want: &str) -> Result<()> {
    ordinary(source)?;
    let mut tmp = NamedTempFile::new_in(output.parent().context("Missing destination.")?)?;
    std::io::copy(&mut fs::File::open(source)?, &mut tmp)?;
    ensure!(
        digest(tmp.path())? == want,
        "Staged bytes differ from their verified digest."
    );
    replace(tmp, output)?;
    ensure!(
        digest(output)? == want,
        "Replacement could not be verified."
    );
    Ok(())
}
pub(super) fn safe_launcher(path: &Path) -> Result<()> {
    ordinary(path)?;
    let parent = path.parent().context("Missing launcher directory.")?;
    ensure!(
        projects::canonical_root(parent)? == parent
            && path.canonicalize()? == path
            && path
                .file_name()
                .is_some_and(|v| v.eq_ignore_ascii_case("Agent Harness Desktop.exe")),
        "Run the installed Agent Harness Desktop launcher to use signed updates."
    );
    Ok(())
}

// Setup can adopt an already running version as its new baseline. Its
// uninstaller recognizes that exact image and newer signed releases only.
// An original-installer repair instead preserves BaseVersion and BaseHash.
// This receipt can only veto rollback. The worker still verifies the ticket
// and the saved image independently before any replacement.
pub(super) fn check_rollback(
    profile: &Path,
    previous: &Value,
    launcher: &Path,
    installed: &str,
) -> Result<()> {
    use std::io::Read;

    let ticket = get(profile, s(previous, "ticket"))?;
    ensure!(
        ticket.phase == Phase::Healthy
            && ticket.rollback.is_none()
            && ticket.launcher == launcher
            && ticket.to == installed
            && previous["version"] == ticket.from,
        "The rollback belongs to a different installation."
    );
    safe_launcher(launcher)?;
    ensure!(
        digest(launcher)? == ticket.target,
        "The installed image changed."
    );
    let setup = feed::local::location(
        &launcher
            .parent()
            .context("Missing launcher folder.")?
            .join(".setup"),
    )?;
    // Isolated rehearsal launchers have no NSIS installation.
    if cfg!(feature = "rehearsal") && !setup.try_exists()? {
        return Ok(());
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Receipt {
        owner: String,
        current: Build,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Build {
        version: String,
        hash: String,
        base_version: Option<String>,
        base_hash: Option<String>,
    }
    let mut bytes = Vec::new();
    feed::local::open(&setup, "receipt.json")?
        .take(65537)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536);
    let receipt: Receipt = serde_json::from_slice(&bytes)?;
    ensure!(receipt.owner == crate::identity::PRODUCT);
    let build = receipt.current;
    let (version, hash) = match (build.base_version, build.base_hash) {
        (Some(version), Some(hash)) => (version, hash),
        (None, None) => (build.version, build.hash),
        _ => bail!("Incomplete setup baseline."),
    };
    let baseline = semver::Version::parse(&version)?;
    let target = semver::Version::parse(&ticket.from)?;
    ensure!(
        baseline.pre.is_empty()
            && baseline.build.is_empty()
            && broker::is_digest(&hash)
            && (target > baseline
                || (target == baseline && hash.eq_ignore_ascii_case(&ticket.original))),
        "Use the current installer to return to an earlier setup."
    );
    Ok(())
}

pub(super) fn root(profile: &Path) -> Result<PathBuf> {
    let path = projects::within(profile, "Updates", false)?;
    fs::create_dir_all(&path)?;
    projects::within(profile, "Updates", true)
}
pub(super) fn dir(profile: &Path, key: &str) -> Result<PathBuf> {
    ensure!(
        uuid::Uuid::parse_str(key)?.to_string() == key,
        "Invalid update ticket."
    );
    projects::within(&root(profile)?, key, true)
}
// Recovery also takes maintenance.lock. Only the installing worker holds
// this ticket's lock, from before trial launch through the healthy commit.
pub(super) fn verification_lock(profile: &Path, ticket: &str) -> Result<PathBuf> {
    projects::within(&dir(profile, ticket)?, "verification.lock", false)
}
pub(super) fn trial_has_verifier(profile: &Path, ticket: &str) -> Result<bool> {
    verifier_running(&verification_lock(profile, ticket)?)
}
pub(super) fn lock(path: &Path) -> Result<fs::File> {
    if path.exists() {
        ordinary(path)?;
    }
    let handle = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    handle
        .try_lock()
        .context("Maintenance is already active.")?;
    Ok(handle)
}
/// Distinguish an owned lock from a missing, inaccessible or redirected
/// lock file. Only a live verifier may authorize activation of a trial.
pub(super) fn verifier_running(path: &Path) -> Result<bool> {
    ordinary(path)?;
    let handle = fs::OpenOptions::new().read(true).write(true).open(path)?;
    match handle.try_lock() {
        Err(fs::TryLockError::WouldBlock) => Ok(true),
        Err(fs::TryLockError::Error(error)) => Err(error.into()),
        Ok(()) => Ok(false),
    }
}
/// Delete only reproducible copies belonging to the finished ticket. Keep
/// the previous launcher, profile, journal and diagnostics for recovery.
pub(super) fn tidy(profile: &Path) -> Result<()> {
    let Some(j) = active(profile)?.filter(Journal::done) else {
        return Ok(());
    };
    let _guard = lock(&root(profile)?.join("maintenance.lock"))?;
    let folder = dir(profile, &j.id)?;
    for (name, expected) in [("Runner.exe", &j.original), ("candidate.image", &j.target)] {
        let path = projects::within(&folder, name, false)?;
        if path.exists() {
            ordinary(&path)?;
            ensure!(
                digest(&path)? == *expected,
                "A staged copy changed. Retained the file for diagnosis."
            );
            fs::remove_file(path)?;
        }
    }
    Ok(())
}
fn write_ticket(j: &Journal) -> Result<()> {
    let folder = dir(&j.profile, &j.id)?;
    let data = dpapi(&serde_json::to_vec(j)?, true)?;
    atomic(&folder.join("ticket.state"), &data)
}
pub(super) fn write_journal(profile: &Path, j: &Journal) -> Result<()> {
    ensure!(
        j.profile == profile
            && j.phase == Phase::Prepared
            && active(profile)?.is_none_or(|old| old.done() && old.id != j.id),
        "Finish the earlier recovery first."
    );
    write_ticket(j)?;
    atomic(
        &root(profile)?.join("current.state"),
        &dpapi(j.id.as_bytes(), true)?,
    )
}
// Keep the pointer stable after publication. In particular, the trial may
// dispatch as soon as Healthy is visible. A second write cannot safely fail
// after that point and trigger restoration over the newly active workspace.
pub(super) fn advance_journal(current: &Journal, next: &Journal) -> Result<()> {
    let saved = active(&current.profile)?.context("Maintenance cancelled.")?;
    ensure!(
        saved.id == current.id && saved.phase == current.phase && saved.at == current.at,
        "The maintenance ticket changed."
    );
    write_ticket(next)
}
pub(super) fn get(profile: &Path, key: &str) -> Result<Journal> {
    let path = projects::within(&dir(profile, key)?, "ticket.state", true)?;
    ensure!(
        path.metadata()?.len() < 1024 * 1024,
        "Unexpected maintenance ticket length."
    );
    let j: Journal = serde_json::from_slice(&dpapi(&fs::read(path)?, false)?)?;
    ensure!(
        j.id == key
            && j.profile == profile
            && j.from_series == feed::series()?
            && j.to_series == feed::series()?
            && j.protocol == broker::PROTOCOL
            && j.schema == feed::SCHEMA,
        "The update ticket belongs to a different installation."
    );
    Ok(j)
}
pub(super) fn active(profile: &Path) -> Result<Option<Journal>> {
    if !profile.join("Updates/current.state").exists() {
        return Ok(None);
    }
    let pointer = projects::within(profile, "Updates/current.state", true)?;
    ensure!(
        pointer.metadata()?.len() < 16384,
        "Invalid maintenance identifier."
    );
    let token = String::from_utf8(dpapi(&fs::read(pointer)?, false)?)?;
    Ok(Some(get(profile, &token)?))
}
pub(super) fn verify_database(path: &Path, expected: i64) -> Result<()> {
    use rusqlite::{Connection, OpenFlags};
    ordinary(path)?;
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA trusted_schema=OFF;")?;
    let schema: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let integrity: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(
        schema == feed::SCHEMA && integrity == "ok" && seq(&db)? == expected,
        "The saved workspace failed verification."
    );
    Ok(())
}
pub(super) fn restore_profile(j: &Journal) -> Result<()> {
    let db = j.profile.join("workspace.sqlite");
    let directory = dir(&j.profile, &j.id)?;
    let backup = projects::within(&directory, "profile.sqlite", true)?;
    ensure!(
        digest(&backup)? == j.backup,
        "The saved profile changed. Preserve the original files for recovery."
    );
    verify_database(&backup, j.sequence)?;
    // The trial runs exclusively without dispatch. Retain its WAL, SHM and
    // database for diagnosis. Restoration is safe to repeat after any rename.
    for suffix in ["-wal", "-shm", "-journal", ""] {
        let path = j.profile.join(format!("workspace.sqlite{suffix}"));
        if path.exists() {
            ordinary(&path)?;
            let diagnostic = directory.join(format!("trial.sqlite{suffix}"));
            if !diagnostic.exists() {
                fs::rename(path, diagnostic)?;
            } else if !suffix.is_empty() {
                fs::rename(path, directory.join(format!("{}-trial{suffix}", id())))?;
            }
        }
    }
    copy(&backup, &db, &j.backup)?;
    verify_database(&db, j.sequence)
}
pub(super) fn enough_space(profile: &Path, launcher: &Path, download: u64) -> Result<()> {
    let size = launcher.metadata()?.len();
    let db = profile.join("workspace.sqlite").metadata()?.len();
    let wal = profile
        .join("workspace.sqlite-wal")
        .metadata()
        .map(|m| m.len())
        .unwrap_or(0);
    let app = launcher.parent().context("Missing launcher folder.")?;
    let temporary = size.max(download);
    let reserve = 128 * 1024 * 1024;
    let backup = size
        .saturating_mul(2)
        .saturating_add(db.saturating_add(wal).saturating_mul(3))
        .saturating_add(temporary)
        .saturating_add(reserve);
    ensure!(
        storage::free(profile)? > backup && storage::free(app)? > temporary.saturating_add(reserve),
        "Free space is too low to back up and recover the launcher and workspace."
    );
    let _writable =
        NamedTempFile::new_in(app).context("Install in a writable folder under your account.")?;
    Ok(())
}
