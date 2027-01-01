//! One explicit maintenance action. Never start the supervisor, open a project,
//! initialize a profile, or take a file or command from the caller.
use super::*;
use crate::{projects, store::Tx};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
};

pub(crate) fn install_offline() -> Result<()> {
    ensure!(
        std::env::args_os().skip(1).eq(["--install-creative-tools"])
            && crate::update::check_id().is_none()
            && !crate::broker::elevated()?
            && !TOOLS.is_empty()
            && !WORKSPACE.is_empty()
    );
    let exe = std::env::current_exe()?;
    install(
        &crate::update::profile()?,
        exe.parent().context("Missing application directory")?,
        &bundled(),
    )
}

// Only existing, unlinked local files. Keep the database and ownership files
// open without delete sharing until the transaction finishes.
fn existing(path: &Path, writable: bool) -> Result<File> {
    let file = File::options()
        .read(true)
        .write(writable)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: The file remains open and info is a writable Win32 structure.
    ensure!(
        file.metadata()?.is_file()
            && unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
            && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && info.nNumberOfLinks == 1
    );
    Ok(file)
}

fn lock(path: &Path) -> Result<File> {
    let file = existing(path, true)?;
    file.try_lock()?;
    Ok(file)
}

pub(super) fn install(profile: &Path, base: &Path, kits: &[Kit<'_>; 2]) -> Result<()> {
    let _dirs = lock_directory(&location(profile)?)?;
    let profile = profile.canonicalize()?;
    let maintenance = projects::within(&profile, "Updates/maintenance.lock", false)?;
    let _maintenance = maintenance
        .try_exists()?
        .then(|| lock(&maintenance))
        .transpose()?;
    let _owner = lock(&projects::within(&profile, "supervisor.lock", true)?)?;
    let path = projects::within(&profile, "workspace.sqlite", true)?;
    let _database = existing(&path, false)?;
    for name in [
        "workspace.sqlite-wal",
        "workspace.sqlite-shm",
        "workspace.sqlite-journal",
    ] {
        let sidecar = projects::within(&profile, name, false)?;
        if sidecar.try_exists()? {
            existing(&sidecar, false)?;
        }
    }

    // Do not call store::open here. That path can create or migrate a database.
    let mut db = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(std::time::Duration::ZERO)?;
    db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;",
    )?;
    let tx = Tx(
        db.transaction_with_behavior(TransactionBehavior::Immediate)?,
        &profile,
    );
    ensure!(
        tx.0.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == crate::feed::SCHEMA
    );
    ensure!(tx.0.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? == "ok");
    ensure!(!tx.0.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='trigger')",
        [],
        |r| r.get::<_, bool>(0)
    )?);
    let global = tx.get("settings", "global")?;
    ensure!(!held(&global) && global.get("maintenancePending").is_none_or(|v| v == false));

    // An existing exact pair is eligible only because this command expresses
    // a fresh choice. Inactive or modified folders stop recovery before writes.
    recover(base, kits, false)?;
    installed::record(&tx, base, kits, crate::feed::installed())?;
    tx.commit()
}
