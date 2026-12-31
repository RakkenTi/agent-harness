// A separate, non-input Win32 desktop keeps rendering enabled without sending
// any window, key event or mouse capture to the user's active desktop.
use crate::{process, store::id};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsStr,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::null,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
        SECURITY_ATTRIBUTES,
    },
    System::StationsAndDesktops::*,
};

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
struct Desktop(HDESK);
impl Drop for Desktop {
    fn drop(&mut self) {
        unsafe {
            CloseDesktop(self.0);
        }
    }
}
pub(super) fn launch(
    program: (&Path, &process::Isolation),
    folder: &Path,
    home: &Path,
    arguments: &[String],
    preview: Option<&str>,
    live: bool,
    seconds: u64,
    poll: &dyn Fn() -> Result<()>,
) -> Result<u32> {
    poll()?;
    let name = format!("ExtensionProbe-{}", id());
    let (exe, isolation) = program;
    let desktop = if live {
        None
    } else {
        // Label only this transient desktop for low-integrity rendering. The
        // isolated SID has no power to switch desktops or inspect the user UI.
        let acl = wide(format!(
            "D:(A;;GA;;;OW)(A;;GA;;;SY)(A;;0x00c7;;;{})S:(ML;;NW;;;LW)",
            isolation.identity()
        ));
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: CreateDesktopW takes a copy. Release the descriptor even
        // on failure, after saving the thread-local Windows error.
        let handle = unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                acl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(std::io::Error::last_os_error())
                    .context("Cannot protect the rendering desktop.");
            }
            let security = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let handle = CreateDesktopW(
                wide(&name).as_ptr(),
                null(),
                null(),
                0,
                DESKTOP_READOBJECTS
                    | DESKTOP_WRITEOBJECTS
                    | DESKTOP_CREATEWINDOW
                    | DESKTOP_CREATEMENU,
                &security,
            );
            let error = std::io::Error::last_os_error();
            LocalFree(descriptor);
            if handle.is_null() {
                return Err(error).context("Cannot open a private rendering desktop.");
            }
            handle
        };
        Some(Desktop(handle))
    };
    let mut address = wide(format!(r"WinSta0\{name}"));
    let mut command = isolation.command(exe, home);
    command
        .current_dir(process::display(folder))
        .args(arguments)
        .env("AGENT_PREVIEW_DIR", process::display(home));
    if let Some(var)=preview {command.env(var,process::display(home));}
    let child = process::Child::window(
        &command,
        isolation,
        desktop.as_ref().map(|_| address.as_mut_slice()),
    )
    .context("Godot failed to start inside the verification sandbox.")?;
    let limit = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "Godot exited with {status}.");
            break;
        }
        poll()?;
        ensure!(
            Instant::now() < limit,
            "Godot did not finish within {seconds} seconds."
        );
        std::thread::sleep(Duration::from_millis(120));
    }
    Ok(child.id())
}
