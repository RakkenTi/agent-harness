//! The main window can manage only the preview it attached to. It cannot
//! inspect a page, run JavaScript or change origin, cookies or script policy.
use super::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs, os::windows::fs::MetadataExt, time::Duration};
use tauri::{LogicalSize, WebviewWindow};
use uuid::Uuid;

const FAILED: &str = "Preview unavailable. Reconnect to the preview or open another page.";

// WebView2 can hold files for several seconds after the window is destroyed.
// Retry off the UI thread, only against the original owned directory. Never
// follow a replacement, sweep the temp folder or terminate another browser.
fn cleanup(directory: tempfile::TempDir, owner: same_file::Handle) {
    let path = directory.keep();
    for delay in [200, 300, 500, 1000, 2000, 2000, 2000, 2000] {
        std::thread::sleep(Duration::from_millis(delay));
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return;
        };
        if !meta.is_dir()
            || meta.file_attributes() & 0x400 != 0
            || !same_file::Handle::from_path(&path).is_ok_and(|found| found == owner)
        {
            return;
        }
        if fs::remove_dir_all(&path).is_ok() {
            return;
        }
    }
    eprintln!("Windows kept the temporary browser directory in use after close.");
}

pub(super) fn build(
    builder: WebviewWindowBuilder<'_, tauri::Wry, AppHandle>,
    directory: tempfile::TempDir,
) -> Result<WebviewWindow, String> {
    let owner = same_file::Handle::from_path(directory.path()).map_err(|_| FAILED)?;
    let page = builder
        .data_directory(directory.path().to_owned())
        .build()
        .map_err(|_| FAILED)?;
    let directory = Mutex::new(Some((directory, owner)));
    page.on_window_event(move |event| {
        if let tauri::WindowEvent::Destroyed = event
            && let Ok(mut slot) = directory.lock()
            && let Some((owned, owner)) = slot.take()
        {
            tauri::async_runtime::spawn_blocking(move || cleanup(owned, owner));
        }
    });
    Ok(page)
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Action {
    Attach,
    Measure,
    Resize,
    Focus,
    Reload,
    Close,
}

fn allowed(
    label: &str,
    current: Uuid,
    session: Option<Uuid>,
    action: Action,
    width: Option<u16>,
) -> bool {
    label == "main"
        && if action == Action::Attach {
            session.is_none()
        } else {
            session == Some(current)
        }
        && if action == Action::Resize {
            matches!(width, Some(390 | 768 | 1120))
        } else {
            width.is_none()
        }
}

pub(super) fn size(page: &WebviewWindow) -> tauri::Result<LogicalSize<u32>> {
    Ok(page.inner_size()?.to_logical(page.scale_factor()?))
}

pub(super) fn run(page: &WebviewWindow, action: Action, width: Option<u16>) -> tauri::Result<()> {
    match action {
        Action::Close => page.destroy(),
        Action::Reload => page.reload(),
        Action::Focus => {
            page.unminimize()?;
            page.set_focus()
        }
        Action::Resize => {
            let Some(width) = width else { return Ok(()) };
            if page.is_minimized()? {
                page.unminimize()?;
            }
            if page.is_maximized()? {
                page.unmaximize()?;
            }
            let height = size(page)?.height.clamp(280, 2160);
            page.set_size(LogicalSize::new(u32::from(width), height))
        }
        Action::Attach | Action::Measure => Ok(()),
    }
}

#[tauri::command]
pub(crate) async fn browser_control(
    window: WebviewWindow,
    action: Action,
    session: Option<Uuid>,
    width: Option<u16>,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if window.label() != "main" || !window.is_visible().unwrap_or(false) {
            return Err(FAILED.to_owned());
        }
        let host = window.state::<crate::Harness>();
        let _operation = host
            .operating(true)
            .map_err(|_| "Wait until the workspace is ready.")?;
        let mut guard = OPENING
            .try_lock()
            .map_err(|_| "Wait for the preview to finish opening.")?;
        let Some(page) = window.get_webview_window(LABEL) else {
            *guard = None;
            return Ok(Value::Null);
        };
        let current = guard.as_ref().ok_or(FAILED)?;
        if !allowed(window.label(), current.id, session, action, width) {
            return Err(FAILED.to_owned());
        }
        run(&page, action, width).map_err(|_| FAILED)?;
        if action == Action::Close {
            *guard = None;
            return Ok(Value::Null);
        }
        let actual = size(&page).map_err(|_| FAILED)?;
        Ok(
            json!({"session": current.id, "origin": current.origin, "active": current.active,
            "width": actual.width, "height": actual.height}),
        )
    })
    .await
    .map_err(|_| FAILED.to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_file_release_removes_only_the_private_preview() -> std::io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let other = tempfile::tempdir()?;
        let marker = other.path().join("marker");
        fs::write(&marker, "unchanged")?;
        let directory = tempfile::tempdir_in(other.path())?;
        let path = directory.path().to_owned();
        let owner = same_file::Handle::from_path(&path)?;
        let lock = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .open(path.join("sample"))?;
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(lock);
        });
        cleanup(directory, owner);
        release.join().unwrap();
        assert!(!path.try_exists()?);
        assert_eq!(fs::read_to_string(marker)?, "unchanged");
        Ok(())
    }
    #[test]
    fn stale_controls_and_foreign_windows_cannot_operate_a_preview() {
        let id = Uuid::new_v4();
        assert!(allowed("main", id, None, Action::Attach, None));
        for action in [
            Action::Measure,
            Action::Resize,
            Action::Focus,
            Action::Close,
            Action::Reload,
        ] {
            let width = (action == Action::Resize).then_some(390);
            assert!(allowed("main", id, Some(id), action, width));
            assert!(!allowed("main", id, Some(Uuid::new_v4()), action, width));
            assert!(!allowed("main", id, None, action, width));
            assert!(!allowed(LABEL, id, Some(id), action, width));
            assert!(!allowed("side", id, Some(id), action, width));
        }
        for width in [None, Some(0), Some(391), Some(u16::MAX)] {
            assert!(!allowed("main", id, Some(id), Action::Resize, width));
        }
        assert!(serde_json::from_str::<Action>("\"navigate\"").is_err());
    }
}
