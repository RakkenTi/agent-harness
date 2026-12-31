use super::*;
use crate::process::{self, Isolation};
use std::{
    fs::OpenOptions,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Prefix},
};
use windows_sys::Win32::{Storage::FileSystem::*, System::WindowsProgramming::DRIVE_FIXED};

pub(super) type Sandbox = Isolation;
pub(super) fn available() -> Result<()> {
    Ok(())
}
pub(super) fn sandbox(bundle: &TempDir) -> Result<Sandbox> {
    let isolation = Isolation::new()?;
    isolation.initialize(bundle, false)?;
    Ok(isolation)
}

pub(super) fn open(path: &Path) -> Result<File> {
    let path = PathBuf::from(process::display(path));
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        bail!(INVALID)
    };
    ensure!(
        matches!(prefix.kind(), Prefix::Disk(_)) && parts.next() == Some(Component::RootDir),
        INVALID
    );
    let mut dir = PathBuf::from(prefix.as_os_str());
    dir.push(r"\");
    let drive = dir.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    ensure!(
        unsafe { GetDriveTypeW(drive.as_ptr()) } == DRIVE_FIXED,
        INVALID
    );
    let mut guards = Vec::new();
    let mut components = parts.peekable();
    while let Some(part) = components.next() {
        let Component::Normal(value) = part else {
            bail!(INVALID)
        };
        let name = value.to_str().context(INVALID)?;
        ensure!(!name.contains(':') && !name.ends_with([' ', '.']), INVALID);
        dir.push(value);
        let last = components.peek().is_none();
        let mut options = OpenOptions::new();
        options
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
        if last {
            options.share_mode(FILE_SHARE_READ);
        } else {
            options
                .access_mode(FILE_READ_ATTRIBUTES)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
        }
        let file = options.open(&dir).context(INVALID)?;
        let m = file.metadata()?;
        ensure!(
            m.file_attributes()
                & (FILE_ATTRIBUTE_REPARSE_POINT
                    | FILE_ATTRIBUTE_OFFLINE
                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                    | FILE_ATTRIBUTE_RECALL_ON_OPEN)
                == 0,
            INVALID
        );
        if last {
            ensure!(m.is_file(), INVALID);
            return Ok(file);
        }
        ensure!(m.is_dir(), INVALID);
        guards.push(file);
    }
    bail!(INVALID)
}
pub(super) fn execute(
    files: &stage::Stage,
    request: Input<'_>,
    guard: &dyn Fn() -> Result<()>,
) -> Result<String> {
    let _lock = files.busy.lock().map_err(|_| anyhow::anyhow!(BUSY))?;
    guard()?;
    let base = files.bundle.path();
    let home = tempfile::tempdir_in(base.parent().context(FAILED)?)?;
    let input = tempfile::tempdir_in(base.parent().context(FAILED)?)?;
    files.sandbox.initialize(&home, true)?;
    files.sandbox.initialize(&input, false)?;
    let command = || {
        let mut cmd = files.sandbox.command(&base.join(ENGINE), home.path());
        cmd.env("LLAMA_ARG_OFFLINE", "1");
        cmd
    };
    let mut probe = command();
    probe.arg("--help");
    let (status, info, errors) =
        process::completed_isolated(&mut probe, 12, guard, &files.sandbox).context(FAILED)?;
    ensure!(status.success(), FAILED);
    stage::validate_engine(&format!("{info}\n{errors}"))?;
    guard()?;
    let path = stage::prompt_file(input.path(), request.body())?;
    let mut cmd = command();
    stage::arguments(
        &mut cmd,
        &process::display(&base.join("model.gguf")),
        &process::display(&path),
        request,
    );
    let (status, answer, _) =
        process::completed_isolated(&mut cmd, 120, guard, &files.sandbox).context(FAILED)?;
    ensure!(status.success(), FAILED);
    Ok(answer)
}
