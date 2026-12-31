//! One explicitly named existing text file. Never walk a checkout, run Git,
//! follow links, create project paths or accept a remote absolute destination.
use super::*;
use crate::{
    policy::{Operation, Policy},
    projects,
    store::{Tx, s},
};
use std::{
    fs::File,
    io::{Read, Seek, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT, GetFileInformationByHandle,
};

pub(super) fn path(value: &str) -> Result<()> {
    validate_name(value)?;
    ensure!(
        !binary(value),
        "Choose a text file or use a reviewed batch for assets."
    );
    Ok(())
}

pub(super) fn binary(value: &str) -> bool {
    matches!(
        value
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "wav" | "ogg" | "glb"
    )
}

pub(super) fn validate_name(value: &str) -> Result<()> {
    projects::validate_relative(value)?;
    check(value, 180)?;
    crate::secrets::inspect(value.as_bytes())?;
    ensure!(
        value.len() <= 180
            && value.split('/').all(|part| {
                !part.is_empty()
                    && part.len() <= 64
                    && part.as_bytes()[0].is_ascii_alphanumeric()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                    && !matches!(
                        part.to_ascii_lowercase().as_str(),
                        "node_modules"
                            | "target"
                            | "vendor"
                            | "build.rs"
                            | "private"
                            | "secrets"
                            | "credentials"
                            | "appdata"
                    )
            }),
        "Use a short slash-relative project path without hidden or private folders."
    );
    let ext = value
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    ensure!(
        matches!(
            ext.as_str(),
            "txt"
                | "md"
                | "rst"
                | "rs"
                | "py"
                | "js"
                | "jsx"
                | "ts"
                | "tsx"
                | "css"
                | "gd"
                | "gdshader"
                | "cpp"
                | "h"
                | "cs"
        ) || binary(value),
        "Choose a small existing text, documentation or source file."
    );
    Ok(())
}

pub(super) fn content(text: &str, token: &str) -> Result<()> {
    check(text, LIMIT)?;
    ensure!(
        text.len() <= LIMIT
            && !text.trim().is_empty()
            && !text.contains(token)
            && !text
                .chars()
                .any(|c| (c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
        "Only nonempty UTF-8 text up to 16 KiB without private tokens or hidden controls is supported."
    );
    crate::secrets::inspect(text.as_bytes())
}

pub(super) fn sharable(text: &str, root: &Path, profile: &Path) -> Result<()> {
    let normalize = |s: &str| s.replace('\\', "/").to_lowercase();
    let value = normalize(text);
    ensure!(
        ![root, profile]
            .iter()
            .any(|path| value.contains(&normalize(&crate::process::display(path))))
            && ![":/users/", "/home/", "/.aws/", "/.codex/", "/.ssh/"]
                .iter()
                .any(|part| value.contains(*part)),
        "Remove references to private local folders before sending."
    );
    Ok(())
}

pub(super) struct Selected {
    _pins: Vec<File>,
    file: File,
    pub(super) scope: String,
    pub(super) text: String,
}

fn pin(base: &Path, relative: &str, writable: bool) -> Result<(Vec<File>, File)> {
    validate_name(relative)?;
    let mut pins = Vec::new();
    let mut dest = base.to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        dest.push(part);
        if parts.peek().is_some() {
            pins.push(projects::identity::identify(&dest)?.0);
        }
    }
    let file = File::options()
        .read(true)
        .write(writable)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&dest)
        .context("Close other editors and check that the selected project file exists.")?;
    let metadata = file.metadata()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The handle is held exclusively until comparison and any approved write finish.
    ensure!(
        metadata.is_file()
            && metadata.file_attributes() & 0x400 == 0
            && unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
            && info.nNumberOfLinks == 1
            && dest.canonicalize()? == dest,
        "Choose one ordinary, unlinked project file with its exact path spelling."
    );
    Ok((pins, file))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Access {
    Inspect,
    Share,
    Apply,
    Recovery,
}

pub(super) struct Pinned {
    pins: Vec<File>,
    pub(super) handle: File,
    pub(super) scope: String,
    pub(super) root: PathBuf,
}
pub(super) fn open(tx: &Tx, account: &Account, file: &Selection, access: Access) -> Result<Pinned> {
    ensure!(
        !file.path.contains(&account.token),
        "Remove credentials before selecting a file."
    );
    let writable = access == Access::Apply;
    let send = access == Access::Share;
    let p = tx.get("projects", &file.project)?;
    let root = Path::new(s(&p, "root"));
    let parent = projects::identity::pin(&p)?;
    let policy = Policy::load(tx, &p, None)?;
    policy.require(Operation::Read, true)?;
    policy.require(Operation::Editor, true)?;
    if send {
        policy.require(Operation::ConnectorWrite, true)?;
    } else if writable {
        policy.require(Operation::IsolatedEdit, true)?;
        policy.require(Operation::Integrate, true)?;
        crate::integration::review::require_clear(tx, &file.project)?;
    }
    if send || writable {
        ensure!(
            !tx.scoped("runs", &file.project, None)?
                .iter()
                .any(|v| crate::intent::active(s(v, "status")))
                && !tx
                    .scoped("effects", &file.project, None)?
                    .iter()
                    .any(|e| e["kind"] == "integration"
                        && matches!(s(e, "status"), "sending" | "hold")),
            "Finish active work and resolve pending integrations in this project first."
        );
    }
    let (mut pins, handle) = pin(root, &file.path, writable)?;
    pins.push(parent);
    let identity = hash(projects::identity::object_key(&handle)?);
    let scope = hash(serde_json::to_vec(&(
        file,
        &p["folderId"],
        identity,
        &p["permission"],
        &account.id,
        &account.origin,
    ))?);
    Ok(Pinned {
        pins,
        handle,
        scope,
        root: root.to_owned(),
    })
}

pub(super) fn select(
    tx: &Tx,
    account: &Account,
    file: &Selection,
    access: Access,
) -> Result<Selected> {
    path(&file.path)?;
    let Pinned {
        pins,
        mut handle,
        scope,
        root,
    } = open(tx, account, file, access)?;
    let mut bytes = Vec::new();
    (&mut handle)
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)?;
    // A crash may have left an empty or partial UTF-8 sequence on disk. Reading
    // the authenticated backup must still work, without disclosing that data.
    let text = match String::from_utf8(bytes) {
        Ok(text) if content(&text, &account.token).is_ok() => text,
        _ if access == Access::Recovery => String::new(),
        _ => {
            bail!("Choose nonempty UTF-8 text up to 16 KiB without hidden controls or credentials.")
        }
    };
    if access == Access::Share {
        sharable(&text, &root, tx.1)?;
    }
    Ok(Selected {
        _pins: pins,
        file: handle,
        scope,
        text,
    })
}

fn overwrite(file: &mut File, data: &str) -> Result<()> {
    replace(file, data.as_bytes())
}
pub(super) fn replace(file: &mut File, data: &[u8]) -> Result<()> {
    file.rewind()?;
    file.write_all(data)?;
    file.set_len(data.len() as u64)?;
    file.sync_all()?;
    file.rewind()?;
    let mut actual = Vec::new();
    file.take((data.len() + 1) as u64)
        .read_to_end(&mut actual)?;
    ensure!(actual == data, "File verification failed.");
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prior {
    scope: String,
    before: String,
    after: String,
}

fn backup(root: &Path, id: &str) -> Result<PathBuf> {
    ensure!(key(id), "Invalid file transfer.");
    Ok(root.join(format!("hub-before-{id}.bin")))
}

fn prior(dest: &Path, scope: &str) -> Result<Prior> {
    let handle = File::options()
        .read(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(dest)?;
    let m = handle.metadata()?;
    ensure!(
        m.is_file() && m.file_attributes() & 0x400 == 0 && m.len() < 131072,
        "Invalid recovery copy."
    );
    let mut bytes = Vec::new();
    handle.take(131072).read_to_end(&mut bytes)?;
    let p: Prior = serde_json::from_slice(&crate::storage::private::dpapi(&bytes, false)?)?;
    ensure!(
        p.scope == scope,
        "This recovery copy belongs to a different selection."
    );
    Ok(p)
}

pub(super) fn reconciles(root: &Path, id: &str, file: &Selected, remote: &Remote) -> bool {
    backup(root, id)
        .and_then(|dest| prior(&dest, &file.scope))
        .is_ok_and(|p| hash(p.before) == remote.base && p.after == remote.digest)
}

pub(super) fn restore_preview(
    root: &Path,
    id: &str,
    file: &Selected,
    token: &str,
) -> Result<Value> {
    let p = prior(&backup(root, id)?, &file.scope)
        .context("No matching protected backup for this file.")?;
    content(&p.before, token)?;
    Ok(json!({"before":p.before,"after":file.text,"savedHash":p.after}))
}

pub(super) fn install(
    root: &Path,
    id: &str,
    file: &mut Selected,
    remote: &Remote,
    guard: impl Fn() -> Result<()>,
) -> Result<()> {
    let dest = backup(root, id)?;
    let present = hash(&file.text);
    ensure!(present == remote.base || present == remote.digest, CONFLICT);
    if present == remote.base && !dest.try_exists()? {
        let copy = Prior {
            scope: file.scope.clone(),
            before: file.text.clone(),
            after: remote.digest.clone(),
        };
        let sealed = crate::storage::private::dpapi(&serde_json::to_vec(&copy)?, true)?;
        let mut temp = tempfile::NamedTempFile::new_in(root)?;
        temp.write_all(&sealed)?;
        temp.as_file().sync_all()?;
        drop(temp.persist_noclobber(&dest)?);
    }
    let saved =
        prior(&dest, &file.scope).context("A matching verified pre-edit backup is required.")?;
    ensure!(
        hash(&saved.before) == remote.base && saved.after == remote.digest,
        CONFLICT
    );
    guard()?;
    if present == remote.digest {
        return Ok(());
    }
    if overwrite(&mut file.file, &remote.text)
        .and_then(|_| guard())
        .is_err()
    {
        overwrite(&mut file.file, &saved.before)
            .context("Write interrupted. Inspect the protected backup before any retry.")?;
        bail!("Write cancelled. The original local file was restored and verified.")
    }
    Ok(())
}
