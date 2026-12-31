//! A path alone is not a durable authorization. Bind a Windows directory to
//! its volume and file ID and hold the directory handle during active work.
use super::canonical_root;
use crate::store::{hash, s};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs::File,
    os::windows::{fs::MetadataExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdInfo,
    GetFileInformationByHandleEx,
};

/// Keep the returned handle alive to deny renaming or deleting the selection.
/// Users and tools can still edit files under it. Recheck the canonical path
/// after opening with OPEN_REPARSE_POINT to reject redirected selections.
pub(crate) fn identify(path: &Path) -> Result<(File, String)> {
    let folder = File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .context("Reconnect the original folder.")?;
    let meta = folder.metadata()?;
    ensure!(
        meta.is_dir()
            && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && canonical_root(path)? == path,
        "The selected folder has changed or moved."
    );
    let mut key = b"agent-folder-v1\0".to_vec();
    key.extend(object_key(&folder)?);
    key.extend(path.to_str().context("Choose a Unicode path.")?.as_bytes());
    Ok((folder, hash(key)))
}

// Stable across renames on the same volume. Preserve the folder key format.
pub(crate) fn object_key(file: &File) -> Result<Vec<u8>> {
    let meta = file.metadata()?;
    ensure!(
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "The file was redirected."
    );
    let mut identity = FILE_ID_INFO::default();
    // The handle belongs to this File and the writable buffer is an exact
    // FILE_ID_INFO. Windows returns 128 bits even for ReFS.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            std::ptr::from_mut(&mut identity).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error()).context(
            "Windows could not identify this file or directory. Choose a local NTFS or ReFS folder.",
        );
    }
    let mut key = Vec::new();
    key.extend(identity.VolumeSerialNumber.to_le_bytes());
    key.extend(identity.FileId.Identifier);
    key.extend(meta.creation_time().to_le_bytes());
    Ok(key)
}

pub(crate) fn pin(project: &Value) -> Result<File> {
    let root = Path::new(s(project, "root"));
    let (held, identity) = identify(root)?;
    ensure!(
        identity == s(project, "folderId"),
        "A different folder occupies this path. Reconnect the original or add the new folder as a separate project."
    );
    Ok(held)
}
