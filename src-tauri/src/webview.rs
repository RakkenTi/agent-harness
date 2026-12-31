//! Bootstrap before opening the SQLite profile. This path uses only native
//! Windows dialogs. A trial or silent launch must never install anything.
use crate::{broker, process, store::hash};
use anyhow::{Result, ensure};
use std::{fs, io::Write, os::windows::fs::OpenOptionsExt, path::Path};

const SETUP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"),"/webview-bootstrapper.bin"));
const DIGEST: &str = "63e5bf691a7ef836950a28ab98dca63a0572bdadabe15a69588e61cf7f1812a1";
fn present() -> bool {
    tauri::webview_version().is_ok_and(|version| {
        version
            .split('.')
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|v| v > 0)
    })
}

fn extract(root: &Path, bytes: &[u8]) -> Result<(std::path::PathBuf, fs::File)> {
    ensure!(
        hash(bytes) == DIGEST,
        "The embedded Microsoft bootstrapper failed its integrity check."
    );
    let path = root.join("MicrosoftEdgeWebview2Setup.exe");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    let pin = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)?;
    ensure!(
        crate::artifacts::digest(&path)? == DIGEST && broker::signed(&path),
        "Windows could not verify the Microsoft signature. Check your connection and system time."
    );
    Ok((path, pin))
}
fn install() -> Result<()> {
    ensure!(
        !broker::elevated()?,
        "Start the workspace without administrator rights."
    );
    ensure!(!SETUP.is_empty(), "This build does not bundle the Microsoft installer. Install Microsoft Edge WebView2 Evergreen Runtime from https://developer.microsoft.com/microsoft-edge/webview2/ and reopen Agent Harness Desktop.");
    let dir = tempfile::Builder::new()
        .prefix("Extension-WebView-")
        .tempdir()?;
    let (image, _pin) = extract(dir.path(), SETUP)?;
    process::output(
        process::hidden(image)
            .current_dir(dir.path())
            .args(["/silent", "/install"]),
        420,
    )?;
    ensure!(
        present(),
        "WebView2 is still unavailable after setup. Check Windows installed apps."
    );
    Ok(())
}

fn prepare(
    installed: bool,
    interactive: bool,
    approve: impl FnOnce() -> bool,
    setup: impl FnOnce() -> Result<()>,
) -> Result<bool> {
    if installed {
        return Ok(true);
    }
    if !interactive || !approve() {
        return Ok(false);
    }
    setup()?;
    Ok(true)
}
pub(crate) fn ready() -> bool {
    let trial = std::env::args_os().any(|arg| arg == "--trial");
    let interactive = !trial && !std::env::args_os().any(|arg| arg == "--tray");
    let installed = present();
    if !installed && interactive && SETUP.is_empty() {
        rfd::MessageDialog::new()
            .set_title("Microsoft Edge WebView2 required")
            .set_description("Install the Microsoft Edge WebView2 Evergreen Runtime from https://developer.microsoft.com/microsoft-edge/webview2/ and reopen Agent Harness Desktop. The workspace has not been opened.")
            .set_level(rfd::MessageLevel::Error)
            .show();
        return false;
    }
    let answer = prepare(
        installed,
        interactive,
        || {
            rfd::MessageDialog::new().set_title("Set up Microsoft Edge WebView2?")
            .set_description("Agent Harness Desktop needs WebView2 to show the workspace. Download and install Microsoft’s Evergreen Runtime for your Windows account? This needs internet access. You can decline and reopen the app later.")
            .set_buttons(rfd::MessageButtons::YesNo).show()==rfd::MessageDialogResult::Yes
        },
        install,
    );
    if trial && !matches!(answer, Ok(true)) {
        std::process::exit(73);
    }
    match answer {
        Ok(open) => open,
        Err(error) => {
            rfd::MessageDialog::new().set_title("WebView2 setup could not finish")
                .set_description(format!("{}\n\nReconnect and reopen Agent Harness Desktop to retry. Your workspace has not been opened.",crate::secrets::redact(&error.to_string())))
                .set_level(rfd::MessageLevel::Error).show();
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bootstrap_is_interactive_and_decline_is_final() -> Result<()> {
        assert!(prepare(true, true, || unreachable!(), || unreachable!())?);
        assert!(!prepare(
            false,
            false,
            || unreachable!(),
            || unreachable!()
        )?);
        assert!(!prepare(false, true, || false, || unreachable!())?);
        assert!(prepare(false, true, || true, || anyhow::bail!("offline")).is_err());
        assert!(prepare(false, true, || true, || Ok(()))?);
        Ok(())
    }
    #[test]
    fn corrupt_bootstrapper_never_reaches_disk() -> Result<()> {
        let temp = tempfile::tempdir()?;
        assert!(extract(temp.path(), b"invalid").is_err());
        assert_eq!(fs::read_dir(temp.path())?.count(), 0);
        Ok(())
    }
    #[test]
    #[ignore = "Read the installed WebView version and let Windows verify the extracted Microsoft signature. Never launches the installer."]
    fn microsoft_bootstrapper_signature_and_native_runtime() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let (image, _pin) = extract(temp.path(), SETUP)?;
        assert_eq!(image.metadata()?.len(), SETUP.len() as u64);
        assert!(present());
        eprintln!(
            "Microsoft signed bootstrapper {} bytes. WebView2 {}",
            SETUP.len(),
            tauri::webview_version()?
        );
        Ok(())
    }
}
