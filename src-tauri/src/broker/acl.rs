//! Verify protection at each existing level below the system Program Files
//! folder. An ordinary user's writable directory must never host the service.
use super::*;
use std::{
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{GENERIC_ALL, GENERIC_WRITE, LocalFree},
    Security::{Authorization::*, *},
    Storage::FileSystem::{
        DELETE, FILE_APPEND_DATA, FILE_DELETE_CHILD, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA,
        FILE_WRITE_EA, WRITE_DAC, WRITE_OWNER,
    },
    System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE},
};

const WRITES: u32 = GENERIC_ALL
    | GENERIC_WRITE
    | DELETE
    | WRITE_DAC
    | WRITE_OWNER
    | FILE_APPEND_DATA
    | FILE_DELETE_CHILD
    | FILE_WRITE_ATTRIBUTES
    | FILE_WRITE_DATA
    | FILE_WRITE_EA;
const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

fn privileged(sid: &str) -> bool {
    matches!(sid, "S-1-5-18" | "S-1-5-32-544" | TRUSTED_INSTALLER)
}
fn permitted(sid: &str, mask: u32, inherit_only: bool) -> bool {
    mask & WRITES == 0 || privileged(sid) || (inherit_only && sid == "S-1-3-0")
}

struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

// The owner and ACE pointers are borrowed from the live system descriptor.
unsafe fn sid_text(sid: PSID) -> Result<String> {
    ensure!(
        !sid.is_null() && unsafe { IsValidSid(sid) } != 0,
        "Malformed principal."
    );
    let mut text = null_mut();
    ensure!(
        unsafe { ConvertSidToStringSidW(sid, &mut text) } != 0,
        "Could not identify machine principal."
    );
    let result = from_wide(text);
    unsafe {
        LocalFree(text.cast());
    }
    result
}

pub(super) fn protected(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.file_attributes() & 0x400 == 0,
        "A machine component was redirected."
    );
    let name = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let mut owner = null_mut();
    let mut acl = null_mut();
    let mut descriptor = Descriptor(null_mut());
    unsafe {
        let code = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor.0,
        );
        ensure!(
            code == 0 && !acl.is_null() && IsValidAcl(acl) != 0,
            "Machine access controls could not be validated."
        );
        ensure!(
            privileged(&sid_text(owner)?),
            "An ordinary account owns a machine component."
        );
        for i in 0..(*acl).AceCount {
            let mut item = null_mut();
            ensure!(
                GetAce(acl, i.into(), &mut item) != 0 && !item.is_null(),
                "Could not read a machine access rule."
            );
            let header = &*item.cast::<ACE_HEADER>();
            if header.AceType as u32 == ACCESS_DENIED_ACE_TYPE {
                continue;
            }
            ensure!(
                header.AceType as u32 == ACCESS_ALLOWED_ACE_TYPE,
                "Unsupported machine access rule."
            );
            let offset = std::mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart);
            let bytes = header.AceSize as usize;
            ensure!(bytes >= offset + 8, "Incomplete access rule.");
            let ace = &*item.cast::<ACCESS_ALLOWED_ACE>();
            let sid = item.cast::<u8>().add(offset);
            ensure!(
                bytes >= offset + 8 + 4 * (*sid.add(1) as usize),
                "Incomplete machine principal."
            );
            let trustee = sid_text(sid.cast())?;
            ensure!(
                permitted(
                    &trustee,
                    ace.Mask,
                    header.AceFlags as u32 & INHERIT_ONLY_ACE != 0
                ),
                "A machine component has a write grant outside the administrator boundary."
            );
        }
    }
    Ok(())
}

pub(super) fn file(root: &Path, name: &str) -> Result<PathBuf> {
    let path = projects::within(root, name, true)?;
    protected(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn owner_and_ordinary_write_rules_are_checked() {
        let ordinary = "S-1-5-32-545";
        assert!(!privileged(ordinary));
        for mask in [
            GENERIC_ALL,
            GENERIC_WRITE,
            WRITE_DAC,
            WRITE_OWNER,
            DELETE,
            FILE_DELETE_CHILD,
            FILE_WRITE_DATA,
            FILE_APPEND_DATA,
            FILE_WRITE_EA,
            FILE_WRITE_ATTRIBUTES,
        ] {
            assert!(!permitted(ordinary, mask, false));
            assert!(!permitted(ordinary, mask, true));
            assert!(!permitted("S-1-3-0", mask, false));
            assert!(permitted("S-1-3-0", mask, true));
            assert!(permitted("S-1-5-32-544", mask, false));
        }
        assert!(permitted(ordinary, 0x1200a9, false));
    }
    #[test]
    fn windows_protected_folder_and_ordinary_scratch_are_distinct() -> Result<()> {
        protected(&program_files()?)?;
        let scratch = tempfile::tempdir()?;
        assert!(protected(scratch.path()).is_err());
        Ok(())
    }
}
