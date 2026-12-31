//! The external test driver must start this process on its own desktop.
//! Check the initial thread before startup and verify the actual window owner.
use anyhow::{Context, Result, ensure};
use std::path::Path;
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};

fn requested() -> Result<Option<String>> {
    let Some(key) = std::env::var_os("AGENT_REHEARSAL_DESKTOP") else {
        // Only a manually launched fixture may appear on the input desktop.
        ensure!(
            !std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
                .unwrap_or_default()
                .contains("--remote-debugging-port"),
            "Missing rehearsal desktop."
        );
        return Ok(None);
    };
    let key = uuid::Uuid::parse_str(key.to_str().context("Malformed desktop ID")?)?;
    Ok(Some(format!("ExtensionLab-{key}")))
}

fn verify(thread: u32, expected: &str) -> Result<()> {
    ensure!(thread != 0, "No test window thread.");
    let mut buffer = [0u16; 96];
    let mut required = 0;
    // GetThreadDesktop returns a borrowed handle for the lifetime of the thread.
    unsafe {
        let desktop = GetThreadDesktop(thread);
        ensure!(!desktop.is_null(), "No test window desktop.");
        ensure!(
            GetUserObjectInformationW(
                desktop,
                UOI_NAME,
                buffer.as_mut_ptr().cast(),
                std::mem::size_of_val(&buffer) as u32,
                &mut required
            ) != 0,
            "Cannot identify test desktop."
        );
    }
    let len = buffer
        .iter()
        .position(|v| *v == 0)
        .context("Invalid desktop name.")?;
    ensure!(
        String::from_utf16(&buffer[..len])? == expected,
        "Scripted windows must stay on their own desktop."
    );
    Ok(())
}

// A maintenance worker inherits the canonical Windows profile while WebView2
// retains the original DOS path. Validate both independently before comparing.
fn checked_location(leaf: &Path) -> Result<std::path::PathBuf> {
    ensure!(leaf.is_absolute(), "Use absolute rehearsal paths.");
    let case = leaf
        .parent()
        .context("No disposable rehearsal directory.")?;
    let lab = case.parent().context("No disposable lab folder.")?;
    ensure!(
        lab.file_name().is_some_and(|n| n == ".lab"),
        "Keep test state in the private lab."
    );
    let parent = lab
        .parent()
        .context("Missing rehearsal source directory.")?;
    let relative = leaf.strip_prefix(parent)?;
    let expected = crate::projects::within(
        parent,
        relative.to_str().context("Invalid test path.")?,
        false,
    )?;
    ensure!(case.is_dir(), "Missing disposable rehearsal directory.");
    if leaf.exists() {
        ensure!(
            leaf.is_dir() && leaf.canonicalize()? == expected,
            "Redirected test data folder."
        );
    }
    Ok(expected)
}

fn check_roots(profile: &Path, webview: &Path) -> Result<()> {
    let profile = checked_location(profile)?;
    let webview = checked_location(webview)?;
    ensure!(
        profile.parent() == webview.parent()
            && webview.file_name().is_some_and(|n| n == "WebView")
            && profile
                .file_name()
                .is_some_and(|n| !n.eq_ignore_ascii_case("WebView")),
        "Separate the test profile and browser data."
    );
    Ok(())
}

pub fn enter() -> Result<()> {
    let profile = crate::update::profile()?;
    let webview =
        std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").context("No isolated WebView2 folder.")?;
    check_roots(&profile, Path::new(&webview))?;
    let Some(name) = requested()? else {
        return Ok(());
    };
    verify(unsafe { GetCurrentThreadId() }, &name)
}

#[cfg(feature = "rehearsal")]
pub(crate) fn confirm(window: &tauri::WebviewWindow, profile: &Path) -> Result<()> {
    use std::io::Write;
    use tauri::Manager;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let Some(name) = requested()? else {
        return Ok(());
    };
    let product = &window.app_handle().config().identifier;
    ensure!(
        product == crate::identity::PRODUCT,
        "Unexpected Windows application identity."
    );
    let mut pid = 0u32;
    let thread = unsafe { GetWindowThreadProcessId(window.hwnd()?.0.cast(), &mut pid) };
    ensure!(
        pid == std::process::id(),
        "Unexpected owner of the test window."
    );
    verify(thread, &name)?;
    let mut record = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(profile.join("desktop-check.jsonl"))?;
    writeln!(
        record,
        "{}",
        serde_json::json!({"pid":pid,"thread":thread,"desktop":name,"product":product})
    )?;
    record.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rehearsal_profiles_must_be_disjoint_and_inside_a_disposable_root() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let case = dir.path().join(".lab").join("native-123");
        std::fs::create_dir_all(&case)?;
        let profile = case.join("Private workspace");
        let browser = case.join("WebView");
        check_roots(&profile, &browser)?;
        std::fs::create_dir(&profile)?;
        std::fs::create_dir(&browser)?;
        check_roots(&profile, &browser)?;
        let canonical = profile.canonicalize()?;
        check_roots(&canonical, &browser)?;
        check_roots(&profile, &browser.canonicalize()?)?;
        assert!(check_roots(&browser.canonicalize()?, &browser).is_err());
        assert!(check_roots(&case.join("webview"), &browser).is_err());
        let sibling = dir.path().join(".lab").join("native-456");
        std::fs::create_dir(&sibling)?;
        assert!(check_roots(&canonical, &sibling.join("WebView")).is_err());
        assert!(check_roots(&profile, &profile).is_err());
        assert!(check_roots(&profile, &dir.path().join("Browser")).is_err());
        assert!(
            check_roots(
                &dir.path().join("workspace-v1"),
                &dir.path().join("WebView")
            )
            .is_err()
        );
        assert!(check_roots(Path::new("workspace-v1"), Path::new("WebView")).is_err());
        Ok(())
    }
}
