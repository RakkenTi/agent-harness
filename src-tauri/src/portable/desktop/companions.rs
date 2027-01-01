//! Startup prepares local files. Only this window's controls can launch tools.
//! Inputs select known operations and routes, never paths or command arguments.
mod kits;
pub(super) mod questions;
pub(super) mod setup;
#[cfg(test)]
mod tests;

use super::{Host, Reply, consent};
use crate::portable::Desk;
use anyhow::{Result, ensure};
use kits::{Kit, Profile, Status, states};
use rusqlite::OptionalExtension;
use semver::Version;
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Command, Stdio},
    sync::{Mutex, MutexGuard, OnceLock, atomic::Ordering},
};
use tauri::{State, WebviewWindow};

type Payload = &'static [(&'static str, &'static [u8])];
include!(concat!(env!("OUT_DIR"), "/companion_data.rs"));

const UNAVAILABLE: &str = "This desktop build does not contain both verified plugin packages.";
const CHANGED: &str = "Could not verify both plugin folders. Preserve any changed files and check your profile permissions before trying again.";
const BLOCKED: &str = "Check Creative tools in Settings → Plugins. Repair missing files or enable the tools before opening them.";
static CHANGE: Mutex<()> = Mutex::new(());

fn bundled() -> Reply<[Kit<'static>; 2]> {
    let kits = [
        Kit {
            prefix: "Workspace",
            entry: "index.html",
            pin: option_env!("HARNESS_DESKTOP_WORKSPACE_MANIFEST").unwrap_or(""),
            files: WORKSPACE,
        },
        Kit {
            prefix: "Tools",
            entry: "desktop.pyw",
            pin: option_env!("HARNESS_DESKTOP_TOOLS_MANIFEST").unwrap_or(""),
            files: TOOLS,
        },
    ];
    static VALID: OnceLock<bool> = OnceLock::new();
    if !*VALID.get_or_init(|| kits.iter().all(|kit| kit.validate().is_ok())) {
        return Err(UNAVAILABLE.into());
    }
    Ok(kits)
}

fn guard() -> Reply<MutexGuard<'static, ()>> {
    CHANGE
        .lock()
        .map_err(|_| "Restart before changing plugin settings.".into())
}

fn current(window: &WebviewWindow, host: &Host) -> Reply<()> {
    if window.label() != "portable"
        || host.quitting.load(Ordering::Acquire)
        || !window.is_visible().unwrap_or(false)
    {
        return Err("Return to the desktop window and try again.".into());
    }
    Ok(())
}

fn profile(host: &Host) -> Reply<Profile<'_>> {
    Profile::checked(&host.profile, &*host.desk()?).map_err(|_| CHANGED.to_owned())
}

fn preference(desk: &Desk, value: Option<bool>) -> Result<bool> {
    if let Some(disabled) = value {
        ensure!(
            desk.db.execute(
                "UPDATE companion_settings SET disabled=? WHERE singleton=1",
                [disabled]
            )? == 1
        );
    }
    let n: i64 = desk.db.query_row(
        "SELECT disabled FROM companion_settings WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    ensure!(matches!(n, 0 | 1));
    Ok(n == 1)
}

fn remember(desk: &Desk, kits: &[Kit<'_>; 2], version: &str) -> Result<()> {
    desk.db.execute(
        "INSERT OR REPLACE INTO companion_install(singleton,version,workspace,tools)
         VALUES(1,?1,?2,?3)",
        [version, kits[0].pin, kits[1].pin],
    )?;
    Ok(())
}

fn provision(desk: &Desk, base: &Profile<'_>, kits: &[Kit<'_>; 2], version: &str) -> Result<bool> {
    if preference(desk, None)? {
        return Ok(false);
    }
    let installed: Option<(String, String, String)> = desk
        .db
        .query_row(
            "SELECT version,workspace,tools FROM companion_install WHERE singleton=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    if let Some((old, workspace, tools)) = installed {
        // After first setup, respect missing or changed files. Leave prior
        // versions in place for rollback and never copy bytes from them.
        if [workspace.as_str(), tools.as_str()] == [kits[0].pin, kits[1].pin]
            || Version::parse(version)? <= Version::parse(&old)?
        {
            return Ok(false);
        }
        kits[0].verify_previous(base, &workspace)?;
        kits[1].verify_previous(base, &tools)?;
    }
    let changed = kits::restore(base, kits, false)?;
    remember(desk, kits, version)?;
    Ok(changed)
}

/// No external processes, project access or account requests. Leave the app
/// usable if a local conflict or lack of space requires attention in Settings.
pub(super) fn startup(path: &Path, desk: &Desk) {
    if let Ok(kits) = bundled()
        && let Ok(base) = Profile::checked(path, desk)
    {
        let _ = provision(desk, &base, &kits, env!("CARGO_PKG_VERSION"));
    }
}

#[derive(Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Action {
    Inspect,
    Enable,
    Disable,
    Remove,
    Reinstate,
}

fn change(
    base: &Profile<'_>,
    kits: &[Kit<'_>; 2],
    action: Action,
    mut set: impl FnMut(Option<bool>) -> Result<bool>,
) -> Result<Value> {
    let before = states(base, kits)?;
    let disabled = match action {
        Action::Inspect => set(None)?,
        Action::Enable => {
            ensure!(before == [Status::Ready; 2]);
            set(Some(false))?
        }
        Action::Disable => set(Some(true))?,
        Action::Remove | Action::Reinstate => {
            let remove = action == Action::Remove;
            if remove {
                ensure!(before == [Status::Ready; 2]);
            } else {
                ensure!(
                    before.contains(&Status::Removed)
                        && !before
                            .iter()
                            .any(|s| matches!(s, Status::Conflict | Status::Changed))
                );
            }
            // Commit the hold first. Even a crash between the two renames
            // cannot grant launch permission, and either side can be recovered.
            ensure!(set(Some(true))?);
            for (kit, state) in kits.iter().zip(before) {
                if remove || state == Status::Removed {
                    kit.relocate(base, remove)?;
                }
            }
            true
        }
    };
    let [workspace, tools] = if matches!(action, Action::Remove | Action::Reinstate) {
        states(base, kits)?
    } else {
        before
    };
    Ok(
        json!({"workspace":workspace,"tools":tools,"disabled":disabled,
              "runtime":tools == Status::Ready && crate::tool_runtime::available(base.path)}),
    )
}

fn manage(host: &Host, action: Action) -> Reply<Value> {
    let _change = guard()?;
    let kits = bundled()?;
    let base = profile(host)?;
    let mut status = change(&base, &kits, action, |value| {
        let desk = host.desk().map_err(anyhow::Error::msg)?;
        if value == Some(false) {
            remember(&desk, &kits, env!("CARGO_PKG_VERSION"))?;
        }
        preference(&desk, value)
    })
    .map_err(|_| CHANGED.to_owned())?;
    if action != Action::Inspect {
        setup::invalidate();
    }
    status["disabledRoutes"] = json!(setup::holds(&*host.desk()?).map_err(|_| CHANGED.to_owned())?);
    Ok(status)
}

#[tauri::command]
pub(super) async fn creative_account(
    window: WebviewWindow,
    local: State<'_, Host>,
    request: crate::creative_accounts::Request,
) -> Reply<Value> {
    use crate::creative_accounts::Provider;
    let host = local.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        current(&window, &host)?;
        let route = match request.provider {
            Provider::Suno => "suno",
            Provider::ElevenLabs => "voice",
            Provider::Meshy => "mesh",
        };
        crate::creative_accounts::dispatch(request, || {
            if current(&window, &host).is_err() { return false; }
            let Ok(desk) = host.desk() else { return false; };
            preference(&desk, None).is_ok_and(|disabled| !disabled)
                && setup::holds(&desk).is_ok_and(|holds| !holds.iter().any(|id| id == route))
        })
    }).await.map_err(|_| "Check account status before trying again.".to_owned())?
}

#[tauri::command]
pub(super) async fn manage_companions(
    window: WebviewWindow,
    action: Action,
    local: State<'_, Host>,
) -> Reply<Value> {
    current(&window, &local)?;
    if action == Action::Remove && !consent("Remove creative tools from active use?",
        "Close open tools first. This disables launches and moves both verified packages to inactive folders in your local profile. You can reinstate them here. Installed editor add-ons and your projects stay in place.".into()).await {
        return Err("Removal cancelled.".into());
    }
    let host = local.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        current(&window, &host)?;
        manage(&host, action)
    })
    .await
    .map_err(|_| "Plugin management interrupted. Check both packages again.".to_owned())?
}

#[tauri::command]
pub(super) async fn restore_companions(
    window: WebviewWindow,
    inspect: bool,
    local: State<'_, Host>,
) -> Reply<bool> {
    current(&window, &local)?;
    let host = local.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _change = guard()?;
        current(&window, &host)?;
        let kits = bundled()?;
        let changed =
            kits::restore(&profile(&host)?, &kits, inspect).map_err(|_| CHANGED.to_owned())?;
        if changed && !inspect {
            setup::invalidate();
            remember(&*host.desk()?, &kits, env!("CARGO_PKG_VERSION"))
                .map_err(|_| CHANGED.to_owned())?;
        }
        Ok(changed)
    })
    .await
    .map_err(|_| "Installation interrupted. Check both packages again.".to_owned())?
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ToolTarget {
    Blender,
    Godot,
    Voice,
    Mesh,
    Changes,
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum WorkspaceTarget {
    Studio,
    Wiki,
    Voice,
    Meshy,
}

#[derive(Clone, Copy)]
enum Launch {
    Tool(Option<ToolTarget>),
    Browser(Option<WorkspaceTarget>),
}

impl Launch {
    fn route(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Tool(Some(ToolTarget::Blender)) => {
                ("blender", "editor-setup/editor_setup.py", "Blender setup")
            }
            Self::Tool(Some(ToolTarget::Godot)) => {
                ("godot", "editor-setup/editor_setup.py", "Godot setup")
            }
            Self::Tool(Some(ToolTarget::Voice)) => {
                ("voice", "voice-studio/voice_window.py", "ElevenLabs")
            }
            Self::Tool(Some(ToolTarget::Mesh)) => {
                ("mesh", "meshy-prototypes/mesh_window.py", "Meshy")
            }
            Self::Tool(Some(ToolTarget::Changes)) => {
                ("changes", "handoff/handoff_window.py", "change handoff")
            }
            Self::Tool(None) => ("desktop", "desktop.pyw", "desktop tools"),
            Self::Browser(Some(WorkspaceTarget::Studio)) => ("", "studio/index.html", "Studio"),
            Self::Browser(Some(WorkspaceTarget::Wiki)) => ("", "wiki/index.html", "Game Wiki"),
            Self::Browser(Some(WorkspaceTarget::Voice)) => {
                ("", "voice-studio/index.html", "Voice Studio")
            }
            Self::Browser(Some(WorkspaceTarget::Meshy)) => {
                ("", "meshy-prototypes/index.html", "Meshy")
            }
            Self::Browser(None) => ("", "index.html", "creative workspace"),
        }
    }
}

fn browser(path: &Path) -> Result<Command> {
    let url = tauri::Url::from_file_path(path).map_err(|_| anyhow::anyhow!("Invalid page path"))?;
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("/usr/bin/open");
    #[cfg(not(target_os = "macos"))]
    let mut cmd = {
        let mut cmd = Command::new("/usr/bin/gio");
        cmd.arg("open");
        cmd
    };
    cmd.env_clear().env("PATH", "/usr/bin:/bin");
    for name in [
        "HOME",
        "USER",
        "LANG",
        "LC_ALL",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "XDG_RUNTIME_DIR",
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_TYPE",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "DBUS_SESSION_BUS_ADDRESS",
    ] {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd.arg(url.as_str());
    Ok(cmd)
}

fn prepare(
    base: &Profile<'_>,
    kits: &[Kit<'_>; 2],
    launch: Launch,
    disabled: bool,
) -> Result<Command> {
    ensure!(!disabled);
    let (target, entry, _) = launch.route();
    let mut cmd = match launch {
        Launch::Tool(_) => {
            ensure!(kits[1].contains(entry));
            let mut command = crate::tool_runtime::command(base.path, target)?;
            command.current_dir(kits[1].root(base));
            command
        }
        Launch::Browser(_) => {
            ensure!(kits[0].contains(entry));
            let folder = kits[0].root(base);
            let mut command = browser(&folder.join(entry))?;
            command.current_dir(folder);
            command
        }
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Nothing from the UI supplies the program, file path, cwd or arguments.
    // Validate both entire disk inventories after runtime preparation.
    ensure!(states(base, kits)? == [Status::Ready; 2]);
    Ok(cmd)
}

async fn launch(window: WebviewWindow, host: Host, route: Launch, inspect: bool) -> Reply<()> {
    current(&window, &host)?;
    let (_, _, name) = route.route();
    if !inspect {
        let description = match route {
            Launch::Tool(_) => {
                "Start this verified tool with your account permissions? No project or chat is shared. Editor installation, connecting accounts and paid requests require separate actions."
            }
            Launch::Browser(_) => {
                "Open the verified local page in your default browser? No project or chat is shared."
            }
        };
        if !consent(&format!("Open {name}?"), description.into()).await {
            return Err("Launch cancelled.".into());
        }
    }
    tauri::async_runtime::spawn_blocking(move || {
        // Never hold the lock across user interaction. Permission, identity,
        // final verification and process creation are one serialized operation.
        let _change = guard()?;
        current(&window, &host)?;
        let base = profile(&host)?;
        let disabled = setup::blocked(&*host.desk()?, route).map_err(|_| BLOCKED.to_owned())?;
        let mut cmd =
            prepare(&base, &bundled()?, route, disabled).map_err(|_| BLOCKED.to_owned())?;
        if inspect {
            return Ok(());
        }
        current(&window, &host)?;
        let mut child = cmd
            .spawn()
            .map_err(|_| "Could not open the selected plugin.".to_owned())?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    })
    .await
    .map_err(|_| "Plugin launch interrupted.".to_owned())?
}

#[tauri::command]
pub(super) async fn desktop_tools(
    window: WebviewWindow,
    inspect: bool,
    target: Option<ToolTarget>,
    local: State<'_, Host>,
) -> Reply<()> {
    launch(window, local.inner().clone(), Launch::Tool(target), inspect).await
}

#[tauri::command]
pub(super) async fn open_workspace(
    window: WebviewWindow,
    inspect: bool,
    target: Option<WorkspaceTarget>,
    local: State<'_, Host>,
) -> Reply<()> {
    launch(
        window,
        local.inner().clone(),
        Launch::Browser(target),
        inspect,
    )
    .await
}
