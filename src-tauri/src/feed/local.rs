//! A signed private release inbox. A file in this directory is only input
//! to catalog verification or staging, never a command or an executable path.
use crate::projects;
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{File, OpenOptions},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::{Storage::FileSystem::*, System::WindowsProgramming::DRIVE_FIXED};

pub(crate) fn location(path: &Path) -> Result<PathBuf> {
    let normalized = PathBuf::from(crate::process::display(path));
    let mut parts = normalized.components();
    let Some(Component::Prefix(drive)) = parts.next() else {
        bail!("Use a local absolute release directory.")
    };
    ensure!(
        matches!(drive.kind(), Prefix::Disk(_)) && parts.next() == Some(Component::RootDir),
        "The local release directory must be on a Windows drive."
    );
    let mut count = 0;
    for part in parts {
        let Component::Normal(name) = part else {
            bail!("Invalid release folder.")
        };
        projects::validate_relative(name.to_str().context("Invalid local release path.")?)?;
        count += 1;
    }
    ensure!(count > 0, "Select a directory below the drive root.");
    // A missing folder or disconnected volume must not prevent verifying the
    // existing installation or rolling back using a retained signed receipt.
    Ok(normalized)
}

pub(crate) fn open(root: &Path, name: &str) -> Result<File> {
    projects::validate_relative(name)?;
    ensure!(
        !name.contains(['/', '\\']),
        "Release objects are individual files."
    );
    let _guards = lock_directory(root)?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root.join(name))
        .context("Private release file unavailable. Restore the signed files and check again.")?;
    let info = file.metadata()?;
    ensure!(
        info.is_file() && info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Expected an ordinary local release file."
    );
    Ok(file)
}

pub(crate) fn lock_directory(root: &Path) -> Result<Vec<File>> {
    let mut parts = root.components();
    let mut dir = PathBuf::from(parts.next().context("Missing release drive.")?.as_os_str());
    dir.push(parts.next().context("Missing release root.")?.as_os_str());
    let drive = dir.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    // SAFETY: drive is a live, null-terminated UTF-16 volume root.
    ensure!(
        unsafe { GetDriveTypeW(drive.as_ptr()) } == DRIVE_FIXED,
        "The private update source needs a local fixed drive."
    );
    // Keep ancestors open without delete sharing while descending. Inspect
    // the opened directory itself, never a redirected target.
    let mut guards = vec![];
    for segment in parts {
        dir.push(segment);
        let handle = OpenOptions::new()
            .read(true)
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&dir)
            .context(
                "The private update folder is unavailable. Restore the folder and check again.",
            )?;
        let info = handle.metadata()?;
        ensure!(
            info.is_dir() && info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "The private release folder cannot be a link or redirection."
        );
        guards.push(handle);
    }
    Ok(guards)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_remote_device_and_relative_sources_before_access() -> Result<()> {
        for path in [
            r"\\computer\release",
            r"\\?\UNC\server\share",
            r"\\.\pipe\wrong",
            r"C:downloads",
            r"C:\",
            r"..\updates",
            r"C:\here\..\there",
            r"C:\here\NUL",
            r"C:\here:ads",
        ] {
            assert!(location(Path::new(path)).is_err(), "Rejected {path}");
        }
        assert_eq!(
            location(Path::new(r"C:\Owner profile\Signed updates"))?,
            Path::new(r"C:\Owner profile\Signed updates")
        );
        Ok(())
    }

    #[test]
    fn a_read_locks_the_open_object_until_staging_finishes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = location(dir.path())?;
        let target = root.join("catalog.json");
        std::fs::write(&target, b"first")?;
        let read = open(&root, "catalog.json")?;
        assert!(std::fs::write(&target, b"second").is_err());
        assert!(std::fs::rename(&target, root.join("moved")).is_err());
        drop(read);
        std::fs::write(&target, b"second")?;
        Ok(())
    }
}
