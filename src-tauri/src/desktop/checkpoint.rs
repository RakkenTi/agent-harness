//! Settings and tray Quit use the same checkpoint request. The main window
//! owns unsaved content, so wait for its reply before stopping worker jobs.
use super::{AppHandle, Emitter, Harness, Manager, Reply, show};
use std::{
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

fn blocker(app: &AppHandle) -> Option<&'static str> {
    if app.state::<Harness>().0.maintenance.blocked() {
        return Some("An update is in progress. Wait for it to finish before quitting.");
    }
    if app
        .webview_windows()
        .keys()
        .any(|label| label.starts_with("panel-"))
    {
        return Some(
            "Save and close detached panels before quitting. Closing the main window only hides them.",
        );
    }
    None
}

pub(super) fn shutdown(app: &AppHandle, h: &Harness) {
    let start = Instant::now();
    let progress = |phase: &'static str| {
        let elapsed = start.elapsed().as_millis();
        let _ = app.emit_to("main", "quit-progress", format!("{phase} · {elapsed} ms"));
        // Only the disposable rehearsal gets a bounded, content-free diagnostic.
        #[cfg(feature = "rehearsal")]
        {
            let _ = std::fs::write(
                h.profile().join("quit-stage.txt"),
                format!("{phase} {elapsed}"),
            );
        }
    };
    progress("Closing the tray");
    let _ = app.remove_tray_by_id("extension");
    if h.shutdown_with_progress(progress).is_ok() {
        progress("Workspace saved. Releasing the profile lock on exit");
    } else {
        progress("Workspace checkpoint failed. Recovery required on restart");
    }
}

#[derive(Default)]
pub(super) struct Pending(Mutex<Option<Quit>>);

struct Quit {
    ticket: String,
    confirming: bool,
    refused: bool,
}

impl Pending {
    fn begin(&self) -> Option<String> {
        let mut slot = self.0.lock().ok()?;
        if slot.is_some() {
            return None;
        }
        let key = crate::store::id();
        *slot = Some(Quit { ticket: key.clone(), confirming: false, refused: false });
        Some(key)
    }

    // Keep the ticket while the native dialog is visible. A late successful
    // flush cannot dismiss the dialog or unfreeze editing behind it. A late
    // refusal wins even if the user already clicked Yes.
    fn confirm(&self, key: &str) -> bool {
        let Ok(mut slot) = self.0.lock() else { return false };
        let Some(q) = slot.as_mut().filter(|q| q.ticket == key && !q.confirming) else {
            return false;
        };
        q.confirming = true;
        true
    }

    fn reply(&self, key: &str, ready: bool) -> Option<bool> {
        let mut slot = self.0.lock().ok()?;
        let q = slot.as_mut().filter(|q| q.ticket == key)?;
        if q.confirming {
            q.refused |= !ready;
            return Some(false);
        }
        *slot = None;
        Some(true)
    }

    fn finish_confirmation(&self, key: &str) -> bool {
        let Ok(mut slot) = self.0.lock() else {
            return false;
        };
        slot.take_if(|q| q.ticket == key && q.confirming).is_some_and(|q| !q.refused)
    }
}

pub(super) fn request(app: &AppHandle) {
    if let Some(reason) = blocker(app) {
        show(app);
        let _ = app.emit_to("main", "quit-blocked", reason);
        return;
    }
    let Some(ticket) = app.state::<Pending>().begin() else {
        return;
    };
    let _ = app.emit_to(
        "main",
        "quit-progress",
        "Saving drafts and waiting for the main window…",
    );
    let delivered = app.emit_to("main", "prepare-quit", &ticket).is_ok();
    let app = app.clone();
    thread::spawn(move || {
        if delivered {
            thread::sleep(Duration::from_secs(15));
        }
        if !app.state::<Pending>().confirm(&ticket) {
            return;
        }
        // Keep Quit usable even when the renderer has failed. Never discard
        // a possible draft merely because the timer expired.
        if let Some(reason) = blocker(&app) {
            app.state::<Pending>().finish_confirmation(&ticket);
            show(&app);
            let _ = app.emit_to("main", "quit-cancelled", &ticket);
            let _ = app.emit_to("main", "quit-blocked", reason);
            return;
        }
        show(&app);
        let reason = if delivered {
            "The main window did not confirm a draft save within 15 seconds. Choose No to check drafts and retry. Quitting now could lose recent edits. Quit anyway?"
        } else {
            "The main window could not receive the save request. Choose No to keep working. Quitting now could lose recent edits. Quit anyway?"
        };
        let choice = rfd::MessageDialog::new()
            .set_title("Agent Harness Desktop is still open")
            .set_description(reason)
            .set_buttons(rfd::MessageButtons::YesNo)
            .set_level(rfd::MessageLevel::Warning)
            .show();
        let approved = app.state::<Pending>().finish_confirmation(&ticket);
        if approved && choice == rfd::MessageDialogResult::Yes && blocker(&app).is_none() {
            app.exit(0);
        } else {
            let _ = app.emit_to("main", "quit-cancelled", &ticket);
        }
    });
}

#[tauri::command]
pub(super) fn quit_reply(window: tauri::WebviewWindow, ticket: String, ready: bool) -> Reply<()> {
    let app = window.app_handle();
    if window.label() != "main" {
        return Err("Only the workspace can acknowledge Quit.".into());
    }
    match app.state::<Pending>().reply(&ticket, ready) {
        None => return Err("This quit request expired. Save your draft and try again.".into()),
        Some(false) => return Ok(()),
        Some(true) => {}
    }
    if let Some(reason) = blocker(app) {
        show(app);
        return Err(reason.into());
    }
    if ready {
        app.exit(0);
    } else {
        show(app);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_and_stale_quit_signals_cannot_consume_a_new_confirmation() {
        let state = Pending::default();
        let first = state.begin().unwrap();
        assert!(state.begin().is_none());
        assert_eq!(state.reply("some other window", true), None);
        assert_eq!(state.reply(&first, true), Some(true));
        let second = state.begin().unwrap();
        assert!(!state.confirm(&first));
        assert_eq!(state.reply(&first, true), None);
        assert_eq!(state.reply(&second, false), Some(true));
        assert_eq!(state.reply(&second, true), None);
    }

    #[test]
    fn late_renderer_refusal_vetoes_the_timeout_dialog_and_blocks_overlapping_quits() {
        let state = Pending::default();
        for refused in [true, false] {
            let key = state.begin().unwrap();
            assert!(state.confirm(&key));
            assert!(!state.confirm(&key));
            assert!(state.begin().is_none());
            assert!(!state.finish_confirmation("stale"));
            if refused {
                assert_eq!(state.reply(&key, false), Some(false));
            }
            assert_eq!(state.reply(&key, true), Some(false));
            assert!(state.begin().is_none());
            assert_eq!(state.finish_confirmation(&key), !refused);
            assert!(!state.finish_confirmation(&key));
        }
    }
}
