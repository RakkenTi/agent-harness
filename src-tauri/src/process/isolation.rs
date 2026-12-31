//! One fresh Windows AppContainer identity per verification workspace.
//! Provision only a disposable per-user sandbox, with no network capability.
use super::*;
use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::ConvertSidToStringSidW,
        FreeSid, GetLengthSid,
        Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile},
        SECURITY_CAPABILITIES,
    },
};

struct Profile(Vec<u16>);
impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: the name belongs solely to our successful Create call.
        unsafe {
            DeleteAppContainerProfile(self.0.as_ptr());
        }
    }
}
pub(crate) struct Isolation {
    profile: Profile,
    sid: Vec<u32>,
    label: String,
}
impl Isolation {
    pub(crate) fn new() -> Result<Self> {
        let name: Vec<_> = OsStr::new(&format!("Extension.Check.{}", uuid::Uuid::new_v4().simple()))
            .encode_wide()
            .chain([0])
            .collect();
        let mut id = null_mut();
        // SAFETY: Windows returns a SID for our new sandbox. Copy it into aligned
        // owned memory, and release both Windows allocations on every path.
        unsafe {
            let hr = CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null_mut(),
                0,
                &mut id,
            );
            ensure!(
                hr >= 0 && !id.is_null(),
                "Windows verification isolation is unavailable ({hr:#x})."
            );
            let profile = Profile(name);
            let length = GetLengthSid(id) as usize;
            let mut sid = vec![0u32; length.div_ceil(4)];
            std::ptr::copy_nonoverlapping(id.cast::<u8>(), sid.as_mut_ptr().cast(), length);
            FreeSid(id);
            let mut raw = null_mut();
            ensure!(
                ConvertSidToStringSidW(sid.as_ptr().cast_mut().cast(), &mut raw) != 0,
                "Cannot identify verification account."
            );
            let mut n = 0;
            while *raw.add(n) != 0 {
                n += 1
            }
            let label = String::from_utf16(std::slice::from_raw_parts(raw, n));
            LocalFree(raw.cast());
            Ok(Self {
                sid,
                label: label?,
                profile,
            })
        }
    }
    pub(crate) fn identity(&self) -> &str {
        &self.label
    }
    /// Windows redirects some tools' temporary paths through the package name.
    /// Initialize that path in a fresh scratch home, before any project runs.
    pub(crate) fn home(&self, home: &Path) -> Result<()> {
        std::fs::create_dir(home)?;
        let name =
            String::from_utf16(&self.profile.0[..self.profile.0.len() - 1])?.to_ascii_lowercase();
        std::fs::create_dir_all(home.join("Packages").join(name).join("AC/Temp"))?;
        Ok(())
    }
    pub(crate) fn capabilities(&self) -> SECURITY_CAPABILITIES {
        SECURITY_CAPABILITIES {
            AppContainerSid: self.sid.as_ptr().cast_mut().cast(),
            ..Default::default()
        }
    }
    /// Only initialize empty temporary folders owned by this invocation. All
    /// inputs are copied in afterwards. Never adjust the original checkout.
    pub(crate) fn initialize(&self, dir: &tempfile::TempDir, write: bool) -> Result<()> {
        let path = dir.path();
        ensure!(
            path.is_absolute()
                && path.read_dir()?.next().is_none()
                && !path.symlink_metadata()?.is_symlink(),
            "Use a new empty verification directory."
        );
        let allow = format!("*{}:(OI)(CI){}", self.label, if write { "M" } else { "RX" });
        let set = |flag: &str, entry: &str| -> Result<()> {
            let mut cmd = hidden(system("icacls.exe"));
            cmd.arg(display(path)).args([flag, entry, "/Q"]);
            output(&mut cmd, 10).context("Could not isolate private verification storage.")?;
            Ok(())
        };
        set("/grant", &allow)?;
        if write {
            set("/setintegritylevel", "(OI)(CI)L")?;
        }
        Ok(())
    }
    pub(crate) fn command(&self, exe: &Path, home: &Path) -> Command {
        let mut cmd = Command::new(exe);
        cmd.env_clear().current_dir(display(home));
        for k in [
            "SYSTEMROOT",
            "WINDIR",
            "SYSTEMDRIVE",
            "COMSPEC",
            "PROCESSOR_ARCHITECTURE",
            "NUMBER_OF_PROCESSORS",
            "OS",
            "PATHEXT",
            "PROGRAMFILES",
            "PROGRAMFILES(X86)",
        ] {
            if let Some(v) = env::var_os(k) {
                cmd.env(k, v);
            }
        }
        for key in [
            "TEMP",
            "TMP",
            "USERPROFILE",
            "HOME",
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
        ] {
            cmd.env(key, display(home));
        }
        cmd.env("PATH", system(""));
        cmd
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn app_container_restricts_generated_code_to_its_disposable_copy() -> Result<()> {
        let parent = tempfile::tempdir()?;
        let outer = parent.path().join("outside");
        let private = tempfile::tempdir_in(parent.path())?;
        let isolation = Isolation::new()?;
        isolation.initialize(&private, true)?;
        let mut cmd = isolation.command(&find("node").context("Node required.")?, private.path());
        cmd.args(["-e",r#"
            const fs = require('node:fs')
            fs.writeFileSync('inner','inside')
            try { fs.writeFileSync(process.argv[1],'wrong scope') }
            catch(e) { if(e.code==='EACCES'||e.code==='EPERM'){ console.log('restricted');process.exit(0) } throw e }
            process.exit(10)
        "#]).arg(display(&outer));
        let (status, out, errors) = completed_isolated(&mut cmd, 30, || Ok(()), &isolation)?;
        assert!(!outer.exists());
        assert!(status.success(), "{status} {errors}");
        assert_eq!(out.trim(), "restricted");
        assert_eq!(
            std::fs::read_to_string(private.path().join("inner"))?,
            "inside"
        );
        Ok(())
    }
}
