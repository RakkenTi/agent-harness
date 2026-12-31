//! Independent host tray check. No webview, editor, CLI, service, credentials,
// desktop input or existing Harness database is involved.
use super::*;
use anyhow::{Context, Result, ensure};

fn inspect(app: &AppHandle) -> Result<()> {
    ensure!(
        app.webview_windows().is_empty(),
        "This fixture must never create a WebView"
    );
    let icon = app.tray_by_id("extension").context("No native tray icon")?;
    let until = std::time::Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(rect) = icon.rect()? {
            let size = rect.size.to_physical::<u32>(1.);
            ensure!(
                size.width > 0 && size.height > 0,
                "Windows reported an empty notification area rectangle"
            );
            println!(
                "Windows notification area returned {} x {} for PID {}",
                size.width,
                size.height,
                std::process::id()
            );
            break;
        }
        ensure!(
            std::time::Instant::now() < until,
            "Explorer did not confirm a notification icon rectangle"
        );
        thread::sleep(Duration::from_millis(120));
    }
    for kind in [
        tray_state::Mark::Blocked,
        tray_state::Mark::Ready,
        tray_state::Mark::Update,
    ] {
        icon.set_icon(Some(tray_state::badge(kind).context("Missing tray badge")?))?;
    }
    tray_state::clear(app);
    println!("Installed three distinct tray notification states and restored the original.");
    for (paused, label) in [
        (true, "Resume proactive work"),
        (false, "Pause proactive work"),
    ] {
        tray_menu(app, tauri::menu::MenuEvent { id: "pause".into() });
        let paused_now = app
            .state::<Harness>()
            .write(|tx| Ok(yes(&tx.get("settings", "global")?, "pauseProactive")))?;
        ensure!(
            paused_now == paused && app.state::<PauseItem>().0.text()? == label,
            "Pause menu did not follow durable state"
        );
        println!("Direct menu callback. Paused {paused_now}, label {label}");
    }
    ensure!(app.webview_windows().is_empty());
    Ok(())
}

#[test]
#[ignore = "Real Windows notification icon only, with a blank disposable profile. No input or visible windows."]
fn notification_area_registration() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let h = Harness::open(temp.path())?;
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "dev.agentharness.universal.rehearsal".into();
    context.config_mut().app.windows.clear();
    let app = tauri::Builder::default()
        .any_thread()
        .manage(h)
        .manage(checkpoint::Pending::default())
        .setup(|app| {
            tray(app.handle())?;
            Ok(())
        })
        .build(context)?;
    let (send, receive) = std::sync::mpsc::channel();
    let code = app.run_return(move |app, event| {
        if matches!(event, RunEvent::Ready) {
            let handle = app.clone();
            let send = send.clone();
            thread::spawn(move || {
                let observed =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inspect(&handle)))
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Tray check aborted.")));
                let _ = send.send(observed);
                handle.exit(0);
            });
        }
    });
    ensure!(code == 0, "Tray exited unsuccessfully");
    receive.recv_timeout(Duration::from_secs(2))??;
    Ok(())
}
