//! Descriptor-relative writes. Keep the old entry until the swapped bytes
//! match the journal, so an intervening save cannot be silently destroyed.
use super::*;
use anyhow::bail;
use serde::{Deserialize, Serialize};
use std::{
    ffi::CString,
    fs::{File, Permissions},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Image {
    pub text: Option<String>,
    pub access: Access,
}

// These are part of the review digest and undo comparison, even for files
// created by a batch. Never reassign ownership, strip ACLs or relabel files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Access {
    pub uid: u32,
    pub gid: u32,
    mode: u32,
    label: Option<Vec<u8>>,
}

const ATTRIBUTES: &str = "Cannot safely preserve this file's attributes or permissions. Check the file and the review before continuing.";

#[cfg(target_os = "linux")]
fn label(file: &File) -> Result<Option<Vec<u8>>> {
    let fd = file.as_raw_fd();
    // No extended attributes except a system-assigned SELinux context.
    // This rejects POSIX ACLs, capabilities and user attributes. A longer
    // list fails with ERANGE, which must also block the operation.
    let mut names = [0u8; 64];
    let n = unsafe { libc::flistxattr(fd, names.as_mut_ptr().cast(), names.len()) };
    ensure!(n >= 0, ATTRIBUTES);
    if n == 0 {
        return Ok(None);
    }
    let name = c"security.selinux";
    ensure!(&names[..n as usize] == name.to_bytes_with_nul(), ATTRIBUTES);
    let mut context = vec![0u8; 4096];
    let n = unsafe {
        libc::fgetxattr(
            fd,
            name.as_ptr(),
            context.as_mut_ptr().cast(),
            context.len(),
        )
    };
    ensure!(n > 0, ATTRIBUTES);
    context.truncate(n as usize);
    Ok(Some(context))
}

#[cfg(target_os = "macos")]
fn label(file: &File) -> Result<Option<Vec<u8>>> {
    use std::ffi::c_void;
    // Darwin stores extended ACLs separately from the xattr namespace.
    unsafe extern "C" {
        fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut c_void;
        fn acl_free(obj: *mut c_void) -> libc::c_int;
    }
    const ACL_TYPE_EXTENDED: libc::c_int = 0x100;
    let fd = file.as_raw_fd();
    ensure!(
        unsafe { libc::flistxattr(fd, std::ptr::null_mut(), 0, 0) } == 0,
        ATTRIBUTES
    );
    let acl = unsafe { acl_get_fd_np(fd, ACL_TYPE_EXTENDED) };
    if !acl.is_null() {
        unsafe {
            acl_free(acl);
        }
        bail!(ATTRIBUTES)
    }
    ensure!(
        std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT),
        ATTRIBUTES
    );
    Ok(None)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn label(_: &File) -> Result<Option<Vec<u8>>> {
    bail!(ATTRIBUTES)
}

impl Access {
    fn inspect(file: &File, links: u64) -> Result<Self> {
        let m = file.metadata()?;
        ensure!(
            m.is_file()
                && m.nlink() == links
                && m.uid() == unsafe { libc::geteuid() }
                && m.mode() & 0o7113 == 0
                && m.mode() & 0o600 == 0o600,
            "Choose a writable, non-executable regular file without links."
        );
        Ok(Self {
            uid: m.uid(),
            gid: m.gid(),
            mode: m.mode() & 0o777,
            label: label(file)?,
        })
    }
    fn private(&self) -> Self {
        Self {
            mode: 0o600,
            ..self.clone()
        }
    }
    fn verify_new(&self, file: &File) -> Result<()> {
        ensure!(Self::inspect(file, 1)? == self.private(), ATTRIBUTES);
        Ok(())
    }
}

pub(super) struct Slot {
    folder: File,
    name: CString,
}

pub(super) fn check_text(text: &str) -> Result<()> {
    ensure!(
        text.len() <= 16384
            && !text
                .chars()
                .any(|v| v.is_control() && !matches!(v, '\n' | '\r' | '\t')),
        "Choose a UTF-8 text file up to 16 KiB."
    );
    ensure!(
        secrets::redact(text) == text,
        "Recognized private values cannot enter an edit."
    );
    Ok(())
}

pub(crate) fn folder_id(file: &File) -> Result<String> {
    let m = file.metadata()?;
    ensure!(
        m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o002 == 0,
        "Choose a local project directory owned by your account."
    );
    Ok(format!("{}:{}", m.dev(), m.ino()))
}

// All names are single components and the parent directory stays pinned.
pub(crate) fn at(dir: &File, name: &CString, flags: i32) -> std::io::Result<File> {
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            0o600 as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

impl Slot {
    pub fn validate_path(relative: &str) -> Result<()> {
        ensure!(
            relative.len() <= 300
                && !secrets::private(relative)
                && relative.split('/').all(|p| !p.is_empty()
                    && !p.starts_with(['.', '-'])
                    && p.trim() == p
                    && p.len() <= 128
                    && !p.chars().any(|c| c.is_control()
                        || matches!(c,'\\'|':'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))),
            "Use a relative, non-hidden project path."
        );
        Ok(())
    }
    pub fn open(path: &str, identity: &str, relative: &str) -> Result<Self> {
        Self::validate_path(relative)?;
        let mut folder = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?;
        ensure!(
            folder_id(&folder)? == identity,
            "The selected project changed."
        );
        let mut parts = relative.split('/').peekable();
        while let Some(part) = parts.next() {
            let name = CString::new(part)?;
            if parts.peek().is_none() {
                return Ok(Self { folder, name });
            }
            folder = at(&folder, &name, libc::O_DIRECTORY | libc::O_RDONLY)?;
            folder_id(&folder)?;
        }
        bail!("Choose one file.")
    }
    pub fn parent(&self) -> Result<String> {
        folder_id(&self.folder)
    }
    // Read-only checks do not require write access or an edit staging probe.
    pub fn read_for_check(&self) -> Result<String> {
        let mut file = at(&self.folder, &self.name, libc::O_RDONLY)?;
        let m = file.metadata()?;
        ensure!(
            m.is_file()
                && m.uid() == unsafe { libc::geteuid() }
                && m.nlink() == 1
                && m.mode() & 0o7002 == 0
                && m.len() <= 16384
                && m.dev() == self.folder.metadata()?.dev(),
            "Choose an owned, regular text file up to 16 KiB without links or special permissions."
        );
        let mut text = String::new();
        (&mut file).take(16385).read_to_string(&mut text)?;
        let after = file.metadata()?;
        ensure!(
            text.len() as u64 == m.len()
                && m.len() == after.len()
                && after.nlink() == 1
                && (m.ctime(), m.ctime_nsec()) == (after.ctime(), after.ctime_nsec()),
            "The file changed during the check."
        );
        check_text(&text)?;
        secrets::inspect(text.as_bytes())?;
        Ok(text)
    }
    #[cfg(target_os = "linux")]
    fn creation(&self) -> Result<Access> {
        // Probe actual group inheritance and kernel label policy without
        // linking anything into the project or writing any user bytes.
        let probe = at(
            &self.folder,
            &CString::new(".")?,
            libc::O_TMPFILE | libc::O_RDWR,
        )
        .context("A filesystem with anonymous temporary files is required for safe edits.")?;
        let access = Access::inspect(&probe, 0)?;
        ensure!(access.mode == 0o600, ATTRIBUTES);
        Ok(access)
    }
    #[cfg(not(target_os = "linux"))]
    fn creation(&self) -> Result<Access> {
        // Darwin normally inherits the parent group. Verify it on the
        // actual new descriptor and reject any inherited ACL before use.
        Ok(Access {
            uid: unsafe { libc::geteuid() },
            gid: self.folder.metadata()?.gid(),
            mode: 0o600,
            label: None,
        })
    }
    pub fn read(&self) -> Result<Image> {
        let image = self.read_entry(&self.name)?;
        if image.text.is_some() {
            ensure!(self.creation()? == image.access.private(), ATTRIBUTES);
        }
        Ok(image)
    }
    fn read_entry(&self, name: &CString) -> Result<Image> {
        let input = match at(&self.folder, name, libc::O_RDONLY) {
            Ok(input) => input,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Image {
                    text: None,
                    access: self.creation()?,
                });
            }
            Err(e) => return Err(e.into()),
        };
        let access = Access::inspect(&input, 1)?;
        let mut text = String::new();
        input.take(16385).read_to_string(&mut text)?;
        check_text(&text)?;
        Ok(Image {
            text: Some(text),
            access,
        })
    }

    fn rename(&self, from: &CString, to: &CString, exchange: bool) -> Result<()> {
        Self::rename_in(&self.folder, from, to, exchange)
    }

    pub(super) fn rename_in(folder: &File, from: &CString, to: &CString, exchange: bool) -> Result<()> {
        let fd = folder.as_raw_fd();
        #[cfg(target_os = "linux")]
        let rc = unsafe {
            libc::renameat2(
                fd,
                from.as_ptr(),
                fd,
                to.as_ptr(),
                if exchange {
                    libc::RENAME_EXCHANGE
                } else {
                    libc::RENAME_NOREPLACE
                },
            )
        };
        #[cfg(target_os = "macos")]
        let rc = unsafe {
            libc::renameatx_np(
                fd,
                from.as_ptr(),
                fd,
                to.as_ptr(),
                if exchange {
                    libc::RENAME_SWAP
                } else {
                    libc::RENAME_EXCL
                },
            )
        };
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let rc = -1;
        ensure!(
            rc == 0,
            "Atomic replacement failed. Check the journal and filesystem support."
        );
        folder.sync_all()?;
        Ok(())
    }

    fn cleanup(&self, temp: &CString, before: &Image, after: &Image) -> Result<()> {
        let staged = self.read_entry(temp)?;
        if staged.text.is_none() {
            return Ok(());
        }
        ensure!(
            staged == *before || staged == *after,
            "Recovery file changed. Inspect it before continuing."
        );
        ensure!(
            unsafe { libc::unlinkat(self.folder.as_raw_fd(), temp.as_ptr(), 0) } == 0,
            "Could not remove the verified temporary file."
        );
        self.folder.sync_all()?;
        Ok(())
    }

    pub fn apply(&self, before: &Image, after: &Image, temp: &CString) -> Result<()> {
        ensure!(before.access == after.access, ATTRIBUTES);
        let current = self.read()?;
        ensure!(
            current == *before || current == *after,
            "The file changed outside this batch."
        );
        self.cleanup(temp, before, after)?;
        if current == *after {
            return Ok(());
        }
        if let Some(text) = &after.text {
            let mut file = at(
                &self.folder,
                temp,
                libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY,
            )?;
            after.access.verify_new(&file)?;
            file.write_all(text.as_bytes())?;
            file.set_permissions(Permissions::from_mode(after.access.mode))?;
            file.sync_all()?;
            ensure!(
                Access::inspect(&file, 1)? == after.access
                    && self.read_entry(temp)? == *after
                    && self.read()? == *before,
                "The prepared change no longer matches."
            );
            self.rename(temp, &self.name, before.text.is_some())?;
        } else {
            self.rename(&self.name, temp, false)?;
        }
        if before.text.is_some() && !self.read_entry(temp).is_ok_and(|saved| saved == *before) {
            if self.read()? == *after {
                self.rename(temp, &self.name, after.text.is_some())?;
            }
            bail!("Concurrent save detected. Recheck the file before continuing.")
        }
        ensure!(
            self.read()? == *after,
            "The applied bytes changed. Check this batch before continuing."
        );
        self.cleanup(temp, before, after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_descriptor_requires_exact_owner_group_and_label_before_writing() -> Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        let access = Access::inspect(file.as_file(), 1)?;
        access.verify_new(file.as_file())?;
        let mut different = access.clone();
        different.gid ^= 1;
        assert!(different.verify_new(file.as_file()).is_err());
        let mut different = access.clone();
        different.uid ^= 1;
        assert!(different.verify_new(file.as_file()).is_err());
        let mut different = access;
        different.label = Some(b"synthetic".to_vec());
        assert!(different.verify_new(file.as_file()).is_err());
        assert_eq!(file.as_file().metadata()?.len(), 0);
        Ok(())
    }
}
