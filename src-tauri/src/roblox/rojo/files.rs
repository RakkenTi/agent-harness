//! Pin the directory chain and deny redirection, additional links and concurrent writers.
use super::*;
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFileInformationByHandle,
};

pub(super) fn relative(s: &str) -> Result<()> {
    crate::projects::validate_relative(s)?;
    ensure!(
        s.len() <= 400
            && !s.contains('\\')
            && s.split('/').all(|part| !part.starts_with(['.', '-'])
                && part.trim() == part
                && part.len() <= 180
                && !matches!(
                    part.to_ascii_lowercase().as_str(),
                    "node_modules" | "target" | "vendor" | "dist"
                )
                && !part
                    .chars()
                    .any(|c| matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))),
        "Use a non-hidden, project-relative path without links or traversal."
    );
    Ok(())
}

pub(super) fn plain(m: &fs::Metadata) -> bool {
    m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

pub(super) fn join(base: &str, part: &str) -> String {
    if base.is_empty() {
        part.to_owned()
    } else {
        format!("{base}/{part}")
    }
}

pub(super) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

pub(super) struct Folder {
    pub(super) path: PathBuf,
    locks: Vec<File>,
}

fn pin(path: &Path) -> Result<File> {
    let f = File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let m = f.metadata()?;
    ensure!(m.is_dir() && plain(&m), "A selected folder was redirected.");
    Ok(f)
}

impl Folder {
    pub(super) fn root(root: &Path) -> Result<Self> {
        ensure!(
            root.is_absolute() && root.canonicalize()? == root,
            "Reconnect the selected folder."
        );
        Ok(Self {
            path: root.to_owned(),
            locks: vec![pin(root)?],
        })
    }
    pub(super) fn descend(mut self, rel: &str, create: bool) -> Result<Self> {
        if !rel.is_empty() {
            relative(rel)?;
            for part in rel.split('/') {
                self.path.push(part);
                if create {
                    match fs::create_dir(&self.path) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                self.locks
                    .push(pin(&self.path).context("Choose a real folder without redirections.")?);
            }
        }
        Ok(self)
    }
    pub(super) fn open(root: &Path, rel: &str) -> Result<Self> {
        Self::root(root)?.descend(rel, false)
    }
}

pub(super) fn regular(file: &File, limit: u64) -> Result<()> {
    let meta = file.metadata()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The handle remains open for this entire check and for subsequent I/O.
    ensure!(
        meta.is_file()
            && plain(&meta)
            && meta.len() <= limit
            && unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
            && info.nNumberOfLinks == 1,
        "Choose a regular file within the size limit, without links or redirections."
    );
    Ok(())
}

pub(super) fn readonly(path: &Path, limit: u64) -> Result<File> {
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    regular(&file, limit)?;
    Ok(file)
}

pub(super) fn read(root: &Path, rel: &str, limit: u64) -> Result<Vec<u8>> {
    relative(rel)?;
    let _pin = Folder::open(root, parent(rel))?;
    let mut file = readonly(&root.join(rel), limit)?;
    contents(&mut file, limit)
}

fn contents(file: &mut File, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    (&mut *file).take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == file.metadata()?.len() && bytes.len() as u64 <= limit,
        "The selected file changed during review."
    );
    crate::secrets::inspect(bytes.as_slice())
        .context("A mapped file may contain private material. Remove it from the mapping.")?;
    Ok(bytes)
}

pub(super) fn write_new(root: &Path, rel: &str, bytes: &[u8]) -> Result<()> {
    relative(rel)?;
    let _pin = Folder::root(root)?.descend(parent(rel), true)?;
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root.join(rel))?;
    regular(&file, 0)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

pub(super) const EDIT_LIMIT: u64 = 128 * 1024;

pub(super) fn source(root: &Path, path: &str) -> Result<String> {
    Ok(version(root, path)?.0)
}

pub(super) fn version(root: &Path, path: &str) -> Result<(String, String)> {
    ensure!(
        super::mapping::script(path).is_some(),
        "Select a Lua or Luau script."
    );
    relative(path)?;
    let _pin = Folder::open(root, parent(path))?;
    let mut file = readonly(&root.join(path), EDIT_LIMIT)?;
    let key = hash(crate::projects::identity::object_key(&file)?);
    let text =
        String::from_utf8(contents(&mut file, EDIT_LIMIT)?).context("Choose a UTF-8 script.")?;
    validate_text(&text)?;
    Ok((text, key))
}

pub(super) fn validate_text(text: &str) -> Result<()> {
    ensure!(
        text.len() <= EDIT_LIMIT as usize
            && !text.starts_with("version https://git-lfs.github.com/")
            && !text.chars().any(
                |c| matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    || c.is_control() && !matches!(c, '\r' | '\n' | '\t')
            ),
        "Use UTF-8 script text up to 128 KiB."
    );
    crate::secrets::inspect(text.as_bytes())?;
    ensure!(
        crate::secrets::redact(text) == text,
        "Remove private material before reviewing."
    );
    Ok(())
}

// Preserve ACLs, alternate streams and attributes. Hold one exclusive file handle
// across the compare, durable checkpoint and write. Never follow a replacement.
pub(super) fn change<F>(
    root: &Path,
    path: &str,
    expected: &str,
    next: &str,
    checkpoint: F,
) -> Result<String>
where
    F: FnOnce() -> Result<String>,
{
    change_bound(root, path, expected, next, None, checkpoint)
}

pub(super) fn change_bound<F>(
    root: &Path,
    path: &str,
    expected: &str,
    next: &str,
    identity: Option<&str>,
    checkpoint: F,
) -> Result<String>
where
    F: FnOnce() -> Result<String>,
{
    relative(path)?;
    ensure!(super::mapping::script(path).is_some(), "Choose a script.");
    validate_text(expected)?;
    validate_text(next)?;
    let _pin = Folder::open(root, parent(path))?;
    let mut file = File::options()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root.join(path))
        .context("The script is busy, moved or read-only. Close other writers and review again.")?;
    regular(&file, EDIT_LIMIT)?;
    if let Some(key) = identity {
        ensure!(
            hash(crate::projects::identity::object_key(&file)?) == key,
            "The selected file was replaced. Reopen the script to review the new file."
        );
    }
    let mut before = Vec::new();
    file.read_to_end(&mut before)?;
    ensure!(
        before == expected.as_bytes(),
        "The script changed. Reload and review the current bytes."
    );
    let receipt = checkpoint()?;
    regular(&file, EDIT_LIMIT)?;
    let mut write = |bytes: &[u8]| -> Result<()> {
        file.rewind()?;
        file.write_all(bytes)?;
        file.set_len(bytes.len() as u64)?;
        file.sync_all()?;
        file.rewind()?;
        let mut checked = Vec::new();
        file.read_to_end(&mut checked)?;
        ensure!(checked == bytes, "The saved file could not be verified.");
        Ok(())
    };
    if write(next.as_bytes()).is_err() {
        write(&before).context("Saving and restoring both failed. Recover the original from the private Git checkpoint.")?;
        bail!("Saving failed. The original bytes were restored and verified.");
    }
    Ok(receipt)
}
