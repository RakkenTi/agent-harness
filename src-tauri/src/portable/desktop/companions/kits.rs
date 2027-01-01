//! Companion files live alongside the Unix profile database, never in an
//! application bundle, a project folder or a global installation directory.
use crate::portable::{Desk, files};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{CString, OsString},
    fs::{self, File, Permissions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Status {
    Ready,
    Missing,
    Changed,
    Removed,
    Conflict,
}

pub(super) struct Profile<'a> {
    pub path: &'a Path,
    dir: File,
}

fn same_file(file: &File, path: &Path) -> Result<()> {
    let actual = path.symlink_metadata()?;
    let held = file.metadata()?;
    ensure!((actual.dev(), actual.ino()) == (held.dev(), held.ino()));
    Ok(())
}

fn directory(path: &Path) -> Result<File> {
    let dir = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    let m = dir.metadata()?;
    ensure!(m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o7777 == 0o700);
    same_file(&dir, path)?;
    Ok(dir)
}

impl<'a> Profile<'a> {
    pub fn checked(path: &'a Path, desk: &Desk) -> Result<Self> {
        let dir = directory(path)?;
        ensure!(path.canonicalize()? == path);
        // The directory still belongs to this running profile, even if its
        // pathname has been moved or replaced since startup.
        same_file(&desk._owner, &path.join("desktop.lock"))?;
        Ok(Self { path, dir })
    }

    fn publish(&self, from: &str, to: &str) -> Result<()> {
        same_file(&self.dir, self.path)?;
        ensure!(!from.contains('/') && !to.contains('/'));
        // On Unix plain rename can replace an existing empty directory.
        files::Slot::rename_in(&self.dir, &CString::new(from)?, &CString::new(to)?, false)
    }
}

pub(super) struct Kit<'a> {
    pub prefix: &'a str,
    pub entry: &'a str,
    pub pin: &'a str,
    pub files: &'a [(&'a str, &'a [u8])],
}

fn mode(name: &str) -> u32 {
    if cfg!(target_os = "macos") && name == "agent-tools" {
        0o700
    } else {
        0o600
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(serde::Deserialize)]
struct Manifest {
    files: BTreeMap<String, String>,
}

fn valid_name(name: &str) -> bool {
    name.len() <= 512
        && name.split('/').all(|part| {
            !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', ':', '\0'])
        })
}

impl Kit<'_> {
    fn budget(&self) -> usize {
        if self.prefix == "Tools" {
            crate::tool_runtime::TOOLS_LIMIT
        } else {
            8 * crate::tool_runtime::MIB
        }
    }

    fn check_member(&self, name: &str, size: usize, remaining: &mut usize) -> Result<()> {
        let helper = self.prefix == "Tools" && name == "agent-tools" && cfg!(target_os = "macos");
        let limit = if helper {
            crate::tool_runtime::HOST_LIMIT
        } else {
            crate::tool_runtime::MIB
        };
        ensure!(size <= limit && size <= *remaining);
        *remaining -= size;
        Ok(())
    }

    // The embedded manifest pins the list used for installation. Verify it
    // once per running build. Disk checks then compare every byte to that list.
    pub fn validate(&self) -> Result<()> {
        ensure!(matches!(self.prefix, "Tools" | "Workspace"));
        ensure!((2..=129).contains(&self.files.len()));
        let (first, data) = self.files[0];
        ensure!(first == "contents.json" && data.len() <= 65536 && digest(data) == self.pin);
        let Manifest { mut files } = serde_json::from_slice(data)?;
        ensure!(files.contains_key(self.entry) && !files.contains_key(first));
        let mut remaining = self.budget();
        for &(name, bytes) in &self.files[1..] {
            ensure!(valid_name(name));
            self.check_member(name, bytes.len(), &mut remaining)?;
            ensure!(files.remove(name).context("Unlisted companion file")? == digest(bytes));
        }
        ensure!(files.is_empty());
        Ok(())
    }

    fn name(&self, inactive: bool) -> String {
        let prefix = if inactive { "Inactive-" } else { "" };
        format!("{prefix}{}-{}", self.prefix, &self.pin[..16])
    }

    pub fn root(&self, base: &Profile<'_>) -> PathBuf {
        base.path.join(self.name(false))
    }

    pub fn contains(&self, name: &str) -> bool {
        self.files.iter().any(|&(path, _)| path == name)
    }

    fn verify(&self, root: &Path) -> Result<()> {
        let mut buffer = [0_u8; 32768];
        Self::walk(root, self.files.iter().copied(), |_, file, content| {
            ensure!(file.metadata()?.len() == content.len() as u64);
            for chunk in content.chunks(buffer.len()) {
                file.read_exact(&mut buffer[..chunk.len()])?;
                ensure!(&buffer[..chunk.len()] == chunk);
            }
            ensure!(file.read(&mut buffer[..1])? == 0);
            Ok(())
        })
    }

    /// A receipt identifies the old manifest, never a file to run. Check the
    /// old folder as strictly as a current one before upgrading either kit.
    pub fn verify_previous(&self, base: &Profile<'_>, pin: &str) -> Result<()> {
        ensure!(pin.len() == 64 && pin.bytes().all(|b| b.is_ascii_hexdigit()));
        same_file(&base.dir, base.path)?;
        let name = format!("{}-{}", self.prefix, &pin[..16]);
        let root = base.path.join(&name);
        let inactive = base.path.join(format!("Inactive-{name}"));
        ensure!(
            matches!(inactive.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        );
        let manifest = "contents.json";
        let file = files::at(&directory(&root)?, &CString::new(manifest)?, libc::O_RDONLY)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file()
                && meta.nlink() == 1
                && meta.len() <= 65536
                && meta.uid() == unsafe { libc::geteuid() }
                && meta.mode() & 0o7777 == mode(manifest)
        );
        let mut bytes = Vec::new();
        file.take(65537).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 65536 && digest(&bytes) == pin);
        let Manifest { mut files } = serde_json::from_slice(&bytes)?;
        ensure!((1..=128).contains(&files.len()) && files.contains_key(self.entry));
        ensure!(files.insert(manifest.to_owned(), pin.to_owned()).is_none());
        let mut remaining = self.budget() + bytes.len();
        let entries = files.iter().map(|(name, hash)| (name.as_str(), hash));
        Self::walk(&root, entries, |name, file, expected| {
            let len = file.metadata()?.len();
            self.check_member(name, usize::try_from(len)?, &mut remaining)?;
            let mut hash = Sha256::new();
            ensure!(std::io::copy(&mut file.take(len + 1), &mut hash)? == len);
            ensure!(format!("{:x}", hash.finalize()) == *expected);
            Ok(())
        })
    }

    fn walk<'a, T>(
        root: &Path,
        entries: impl Iterator<Item = (&'a str, T)>,
        mut check: impl FnMut(&str, &mut File, T) -> Result<()>,
    ) -> Result<()> {
        let mut dirs = BTreeMap::new();
        dirs.insert(
            root.to_owned(),
            (directory(root)?, BTreeSet::<OsString>::new()),
        );
        for (name, content) in entries {
            ensure!(valid_name(name));
            let mut path = root.to_owned();
            let mut parts = name.split('/').peekable();
            while let Some(part) = parts.next() {
                let (parent, expected) = dirs.get_mut(&path).context("Missing companion folder")?;
                let new = expected.insert(part.into());
                path.push(part);
                if parts.peek().is_some() {
                    if new {
                        dirs.insert(path.clone(), (directory(&path)?, BTreeSet::new()));
                    }
                    continue;
                }
                ensure!(new);
                let mut file = files::at(parent, &CString::new(part)?, libc::O_RDONLY)?;
                let m = file.metadata()?;
                ensure!(
                    m.is_file()
                        && m.nlink() == 1
                        && m.uid() == unsafe { libc::geteuid() }
                        && m.mode() & 0o7777 == mode(name)
                );
                check(name, &mut file, content)?;
                same_file(&file, &path)?;
                break;
            }
        }
        // Reject unlisted files and even empty extra directories. They may
        // contain user work that removal must never move along with the kit.
        for (path, (dir, expected)) in dirs {
            same_file(&dir, &path)?;
            let actual = fs::read_dir(&path)?
                .map(|entry| entry.map(|e| e.file_name()))
                .collect::<std::io::Result<BTreeSet<_>>>()?;
            ensure!(actual == expected);
            same_file(&dir, &path)?;
        }
        Ok(())
    }

    pub fn status(&self, base: &Profile<'_>) -> Result<Status> {
        same_file(&base.dir, base.path)?;
        let active = self.root(base);
        let inactive = base.path.join(self.name(true));
        let exists = |path: &Path| match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
            Ok(_) => Ok(true),
        };
        let (path, status) = match (exists(&active)?, exists(&inactive)?) {
            (true, true) => return Ok(Status::Conflict),
            (false, false) => return Ok(Status::Missing),
            (true, false) => (active, Status::Ready),
            (false, true) => (inactive, Status::Removed),
        };
        Ok(if self.verify(&path).is_ok() {
            status
        } else {
            Status::Changed
        })
    }

    pub fn relocate(&self, base: &Profile<'_>, remove: bool) -> Result<()> {
        let (before, after) = if remove {
            (Status::Ready, Status::Removed)
        } else {
            (Status::Removed, Status::Ready)
        };
        ensure!(self.status(base)? == before);
        base.publish(&self.name(!remove), &self.name(remove))?;
        ensure!(self.status(base)? == after);
        Ok(())
    }

    fn install(&self, base: &Profile<'_>) -> Result<()> {
        ensure!(self.status(base)? == Status::Missing);
        let stage = tempfile::Builder::new()
            .prefix(".companion-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(base.path)?;
        for &(name, data) in self.files {
            let mut path = stage.path().to_owned();
            let mut parts = name.split('/').peekable();
            while let Some(part) = parts.next() {
                let parent = directory(&path)?;
                let leaf = CString::new(part)?;
                path.push(part);
                if parts.peek().is_none() {
                    let mut file = files::at(
                        &parent,
                        &leaf,
                        libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                    )?;
                    file.write_all(data)?;
                    file.set_permissions(Permissions::from_mode(mode(name)))?;
                    file.sync_all()?;
                } else {
                    use std::os::fd::AsRawFd;
                    // Supply a private mode at creation. Never chmod an
                    // existing path, even if another writer just created it.
                    let rc = unsafe { libc::mkdirat(parent.as_raw_fd(), leaf.as_ptr(), 0o700) };
                    if rc < 0
                        && std::io::Error::last_os_error().kind()
                            != std::io::ErrorKind::AlreadyExists
                    {
                        anyhow::bail!("Could not create plugin directory");
                    }
                }
            }
        }
        self.verify(stage.path())?;
        let leaf = stage
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .context("Missing staged kit")?;
        base.publish(leaf, &self.name(false))?;
        let _ = stage.keep();
        ensure!(self.status(base)? == Status::Ready);
        Ok(())
    }
}

pub(super) fn states(base: &Profile<'_>, kits: &[Kit<'_>; 2]) -> Result<[Status; 2]> {
    Ok([kits[0].status(base)?, kits[1].status(base)?])
}

pub(super) fn restore(base: &Profile<'_>, kits: &[Kit<'_>; 2], inspect: bool) -> Result<bool> {
    let before = states(base, kits)?;
    if inspect && before.contains(&Status::Removed) {
        return Ok(false);
    }
    ensure!(
        before
            .iter()
            .all(|s| matches!(s, Status::Ready | Status::Missing))
    );
    if !inspect {
        for (kit, state) in kits.iter().zip(before) {
            if state == Status::Missing {
                kit.install(base)?;
            }
        }
    }
    Ok(before.contains(&Status::Missing))
}
