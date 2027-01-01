//! Optional offline companion. The build pins a manifest, never a project or UI-supplied path.
//! Use the desktop browser so no companion document gets a Harness webview or IPC access.
use super::{Harness, Reply, State, ipc};
use crate::tool_runtime::{self, HOST, HOST_LIMIT, MIB, TOOLS_LIMIT};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

fn checked(root: &Path, name: &str, expected: &str, limit: u64) -> Result<(File, Vec<u8>)> {
    crate::projects::validate_relative(name)?;
    let path = root.join(name);
    let folder = crate::feed::local::location(path.parent().context("Missing directory")?)?;
    let mut handle = crate::feed::local::open(
        &folder,
        path.file_name()
            .and_then(|s| s.to_str())
            .context("Invalid name")?,
    )?;
    let mut bytes = Vec::new();
    (&mut handle).take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit && format!("{:x}", Sha256::digest(&bytes)) == expected,
        "Companion file changed"
    );
    Ok((handle, bytes))
}

fn verify(base: &Path, pin: &str) -> Result<(PathBuf, Vec<File>)> {
    bundle(base, pin, "Workspace", "index.html")
}

fn bundle(base: &Path, pin: &str, prefix: &str, entry: &str) -> Result<(PathBuf, Vec<File>)> {
    ensure!(crate::broker::is_digest(pin), "Invalid workspace identity");
    let root = base.join(format!("{prefix}-{}", &pin[..16]));
    // Keep names stable from verification through the consent dialog and launch.
    let mut locked = crate::feed::local::lock_directory(&root)?;
    let (manifest, data) = checked(&root, "contents.json", pin, 65536)?;
    #[derive(serde::Deserialize)]
    struct Contents {
        files: BTreeMap<String, String>,
    }
    let Contents { files } = serde_json::from_slice(&data)?;
    ensure!(
        files.contains_key(entry) && files.len() <= 128,
        "Missing workspace entry point"
    );
    // Reversible removal must never move unlisted user files along with a kit.
    {
        let mut inventory = BTreeMap::new();
        for name in files.keys().map(String::as_str).chain(["contents.json"]) {
            crate::projects::validate_relative(name)?;
            let mut path = root.clone();
            for part in name.split('/') {
                inventory
                    .entry(path.clone())
                    .or_insert_with(std::collections::BTreeSet::new)
                    .insert(part.to_string());
                path.push(part);
            }
        }
        for (dir, expected) in inventory {
            if dir != root {
                // The ordered inventory already holds this directory's parents.
                locked.push(
                    crate::feed::local::lock_directory(&dir)?
                        .pop()
                        .context("Missing companion directory")?,
                );
            }
            let meta = dir.symlink_metadata()?;
            use std::os::windows::fs::MetadataExt;
            ensure!(
                meta.is_dir() && meta.file_attributes() & 0x400 == 0,
                "Redirected local tools"
            );
            let actual = std::fs::read_dir(dir)?
                .map(|row| {
                    Ok(row?
                        .file_name()
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("Invalid entry"))?)
                })
                .collect::<Result<std::collections::BTreeSet<_>>>()?;
            ensure!(actual == expected, "Unexpected tool package contents");
        }
    }
    let tools = matches!(prefix, "Tools" | "Inactive-Tools");
    let mut remaining = if tools { TOOLS_LIMIT } else { 8 * MIB };
    locked.push(manifest);
    for (name, digest) in files {
        let limit = if tools && name == HOST {
            HOST_LIMIT
        } else {
            MIB
        };
        let (handle, bytes) = checked(&root, &name, &digest, remaining.min(limit) as u64)?;
        remaining -= bytes.len();
        locked.push(handle);
    }
    Ok((root.join(entry), locked))
}

// Only compiled-in routes may be selected. Each entry must also exist in the pinned manifest.
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum WorkspaceTarget {
    Studio,
    Voice,
    Meshy,
    Wiki,
}

impl WorkspaceTarget {
    fn entry(self) -> &'static str {
        match self {
            Self::Studio => "studio/index.html",
            Self::Voice => "voice-studio/index.html",
            Self::Meshy => "meshy-prototypes/index.html",
            Self::Wiki => "wiki/index.html",
        }
    }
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

impl ToolTarget {
    fn entry(self) -> &'static str {
        match self {
            Self::Blender | Self::Godot => "editor-setup/editor_setup.py",
            Self::Voice => "voice-studio/voice_window.py",
            Self::Mesh => "meshy-prototypes/mesh_window.py",
            Self::Changes => "handoff/handoff_window.py",
        }
    }

    fn route(self) -> &'static str {
        match self {
            Self::Blender => "blender",
            Self::Godot => "godot",
            Self::Voice => "voice",
            Self::Mesh => "mesh",
            Self::Changes => "changes",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Blender => "Blender add-on setup",
            Self::Godot => "Godot add-on setup",
            Self::Voice => "voice and sound",
            Self::Mesh => "3D prototypes",
            Self::Changes => "change handoff",
        }
    }
}

#[tauri::command]
pub(super) async fn open_workspace(
    window: tauri::WebviewWindow,
    inspect: bool,
    target: Option<WorkspaceTarget>,
    h: State<'_, Harness>,
) -> Reply<()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("Open the workspace from the main chat.".into());
    }
    let pin = option_env!("HARNESS_DESKTOP_WORKSPACE_MANIFEST")
        .ok_or("This build has no offline workspace.")?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h,true)?;
        let _access = recover::access(&h)?;
        let exe = std::env::current_exe().map_err(|_| "Cannot locate the application.")?;
        let entry = target.map_or("index.html", WorkspaceTarget::entry);
        let (index, _files) = bundle(exe.parent().ok_or("Missing application folder.")?, pin, "Workspace", entry)
            .map_err(|_| "Offline workspace missing or changed. Restore the matching workspace folder beside this launcher.")?;
        if inspect { return Ok(()); }
        ensure_current(&window)?;
        let url = tauri::Url::from_file_path(&index).map_err(|_| "Invalid desktop path.")?;
        let address: Vec<u16> = url.as_str().encode_utf16().chain([0]).collect();
        // SAFETY: the checked fixed index URL is a live null-terminated UTF-16 string.
        let result = unsafe { ShellExecuteW(std::ptr::null_mut(), windows_sys::w!("open"), address.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
        if result as isize <= 32 { return Err("Windows could not open the offline workspace in your browser.".to_owned()); }
        Ok(())
    }).await.map_err(|_| "Workspace launch interrupted.".to_owned())?
}

fn verified_tools(
    base: &Path,
    tools: &str,
    workspace: &str,
    target: Option<ToolTarget>,
) -> Result<Vec<File>> {
    let script = target.map_or("desktop.pyw", ToolTarget::entry);
    let (_, mut handles) = bundle(base, tools, "Tools", script)?;
    let (_, browser) = verify(base, workspace)?;
    handles.extend(browser);
    Ok(handles)
}

const UNAVAILABLE: &str =
    "Creative tools are missing or changed. Check installed tools in Settings → Plugins.";

fn prepare() -> Result<(std::process::Command, Vec<File>)> {
    prepare_for(None)
}

fn prepare_for(target: Option<ToolTarget>) -> Result<(std::process::Command, Vec<File>)> {
    let exe = std::env::current_exe()?;
    let base = exe.parent().context("Missing installation")?;
    let handles = verified_tools(
        base,
        option_env!("HARNESS_DESKTOP_TOOLS_MANIFEST").context("Missing tool identity")?,
        option_env!("HARNESS_DESKTOP_WORKSPACE_MANIFEST").context("Missing workspace identity")?,
        target,
    )?;
    ensure!(tool_runtime::available(base), "Missing bundled helper");
    let cmd = tool_runtime::command(base, target.map_or("desktop", ToolTarget::route))?;
    Ok((cmd, handles))
}

pub(crate) mod audio;
pub(crate) mod recover;

/// Chat setup reads only the editor archive admitted by the Settings launcher.
/// Keep the package and disable guard pinned through the bounded copy.
pub(crate) fn editor_archive(h: &Harness, plugin: &str) -> Result<Vec<u8>> {
    let (route, member) = match plugin {
        "blender" => (ToolTarget::Blender, "blender-live/agent_scene_bridge.zip"),
        "godot" => (ToolTarget::Godot, "godot-live/agent_scene.zip"),
        _ => anyhow::bail!("Unsupported editor."),
    };
    let _access = recover::access(h).map_err(anyhow::Error::msg)?;
    let (_command, _pins) = prepare_for(Some(route)).context(UNAVAILABLE)?;
    let pin = option_env!("HARNESS_DESKTOP_WORKSPACE_MANIFEST").context(UNAVAILABLE)?;
    let exe = std::env::current_exe()?;
    let path = exe.parent().context(UNAVAILABLE)?
        .join(format!("Workspace-{}", &pin[..16]))
        .join(member);
    let mut bytes = Vec::new();
    File::open(path)?.take(MIB as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(!bytes.is_empty() && bytes.len() <= MIB, UNAVAILABLE);
    Ok(bytes)
}

// Both Settings and approved local setup tickets hold the same files and
// disable guard through launch. The helper receives only its built-in route.
fn launch_helper(mut command: std::process::Command, locks: Vec<File>) -> Reply<()> {
    let mut child = command
        .spawn()
        .map_err(|_| "Windows could not start the desktop tools.".to_string())?;
    std::thread::spawn(move || {
        let _hold = locks;
        let _ = child.wait();
    });
    Ok(())
}

pub(crate) fn provider_handoff(
    h: &Harness,
    plugin: &str,
    recheck: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let target = match plugin {
        "voice" => ToolTarget::Voice,
        "mesh" => ToolTarget::Mesh,
        _ => anyhow::bail!("Unknown account tool."),
    };
    recheck()?;
    let _access = recover::access(h).map_err(anyhow::Error::msg)?;
    let (command, locks) = prepare_for(Some(target)).context(UNAVAILABLE)?;
    recheck()?;
    launch_helper(command, locks).map_err(anyhow::Error::msg)
}

#[tauri::command]
pub(super) async fn desktop_tools(
    window: tauri::WebviewWindow,
    inspect: bool,
    target: Option<ToolTarget>,
    h: State<'_, Harness>,
) -> Reply<()> {
    if window.label() != "main" || !window.is_visible().unwrap_or(false) {
        return Err("Use the main chat to open desktop tools.".into());
    }
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h,true)?;
        drop(recover::access(&h)?);
        let (command, locks) = prepare_for(target).map_err(|_| UNAVAILABLE.to_owned())?;
        if inspect {return Ok(())}
        if rfd::MessageDialog::new()
            .set_title(format!("Open {}?", target.map_or("desktop tools", ToolTarget::title)))
            .set_description("Start the verified local helper with your Windows permissions? No project or chat is shared. Connecting an account, sending a request or changing files requires a separate action.")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show() != rfd::MessageDialogResult::Yes {return Err("Desktop tools launch cancelled.".to_owned())}
        ensure_current(&window)?;
        let _access = recover::access(&h)?;
        launch_helper(command, locks)
    }).await.map_err(|_| "Desktop tools interrupted.".to_owned())?
}

fn ensure_current(window: &tauri::WebviewWindow) -> Reply<()> {
    if !window.is_visible().unwrap_or(false) {
        return Err("Return to the main window and try again.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn companion_routes_are_fixed_and_require_a_pinned_entry() -> Result<()> {
        assert!(serde_json::from_str::<ToolTarget>(r#""--audio""#).is_err());
        assert!(serde_json::from_str::<WorkspaceTarget>(r#""../other.html""#).is_err());
        let dir = tempfile::tempdir()?;
        let home = dir.path();
        let sha = |b: &[u8]| format!("{:x}", Sha256::digest(b));
        let kit = |prefix: &str, files: &[&str]| -> Result<_> {
            let list: BTreeMap<_, _> = files.iter().map(|p| (*p, sha(b"demo"))).collect();
            let data = serde_json::to_vec(&serde_json::json!({"files":list}))?;
            let pin = sha(&data);
            let root = home.join(format!("{prefix}-{}", &pin[..16]));
            for name in files {
                let entry = root.join(name);
                fs::create_dir_all(entry.parent().unwrap())?;
                fs::write(entry, "demo")?;
            }
            fs::write(root.join("contents.json"), data)?;
            Ok((root, pin))
        };
        let (root, tools) = kit(
            "Tools",
            &[
                "editor-setup/editor_setup.py",
                "voice-studio/voice_window.py",
                HOST,
            ],
        )?;
        let (workspace, web) = kit("Workspace", &["index.html", "studio/index.html"])?;
        let studio = serde_json::from_str::<WorkspaceTarget>(r#""studio""#)?;
        assert_eq!(
            bundle(home, &web, "Workspace", studio.entry())?.0,
            workspace.join("studio/index.html")
        );
        assert!(bundle(home, &web, "Workspace", WorkspaceTarget::Wiki.entry()).is_err());
        let command = |target| -> Result<_> {
            let locks = verified_tools(home, &tools, &web, Some(target))?;
            let cmd = tool_runtime::configured(home, target.route(), &tools, &web)?;
            Ok((cmd, locks))
        };
        for editor in ["blender", "godot"] {
            let (cmd, _locks) = command(serde_json::from_value(serde_json::json!(editor))?)?;
            assert_eq!(cmd.get_program(), root.join(HOST).as_os_str());
            assert_eq!(
                cmd.get_args().collect::<Vec<_>>(),
                ["--route", editor, "--kit", &tools, "--workspace", &web]
            );
        }
        assert_eq!(
            command(ToolTarget::Voice)?.0.get_args().nth(1).unwrap(),
            "voice"
        );
        assert!(command(ToolTarget::Changes).is_err());
        fs::write(root.join("voice-studio/voice_window.py"), "changed")?;
        assert!(command(ToolTarget::Blender).is_err());
        Ok(())
    }

    #[test]
    fn tool_entry_requires_exact_contents_and_an_isolated_runtime() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let home = dir.path();
        let sha = |b: &[u8]| format!("{:x}", Sha256::digest(b));
        let make = |prefix: &str, entries: &[&str]| -> Result<_> {
            let files: BTreeMap<_, _> = entries.iter().map(|&file| (file, sha(b"demo"))).collect();
            let data = serde_json::to_vec(&serde_json::json!({"files":files}))?;
            let pin = sha(&data);
            let root = home.join(format!("{prefix}-{}", &pin[..16]));
            fs::create_dir(&root)?;
            fs::write(root.join("contents.json"), data)?;
            for name in entries {
                fs::write(root.join(name), b"demo")?;
            }
            Ok((root, pin))
        };
        let (root, tools) = make("Tools", &["desktop.pyw", HOST])?;
        let (_, web) = make("Workspace", &["index.html"])?;
        let prepare = || verified_tools(home, &tools, &web, None);
        {
            let _locks = prepare()?;
            let cmd = tool_runtime::configured(home, "desktop", &tools, &web)?;
            assert_eq!(cmd.get_program(), root.join(HOST).as_os_str());
            assert!(fs::write(root.join(HOST), "cannot overwrite while in use").is_err());
            assert!(fs::rename(&root, home.join("moved")).is_err());
        }
        fs::create_dir(root.join("__pycache__"))?;
        assert!(prepare().is_err());
        fs::remove_dir(root.join("__pycache__"))?;
        fs::write(root.join(HOST), "changed")?;
        assert!(prepare().is_err());
        Ok(())
    }
    #[test]
    fn pinned_sidecar_requires_every_original_file() -> Result<()> {
        let base = tempfile::tempdir()?;
        let sha = |b: &[u8]| format!("{:x}", Sha256::digest(b));
        let data = serde_json::to_vec(
            &serde_json::json!({"files":{"index.html":sha(b"page"),"app/main.js":sha(b"script")}}),
        )?;
        let pin = sha(&data);
        let root = base.path().join(format!("Workspace-{}", &pin[..16]));
        fs::create_dir_all(root.join("app"))?;
        fs::write(root.join("contents.json"), data)?;
        fs::write(root.join("index.html"), "page")?;
        assert!(verify(base.path(), &pin).is_err());
        fs::write(root.join("app/main.js"), "script")?;
        {
            let (index, _locks) = verify(base.path(), &pin)?;
            assert_eq!(index, root.join("index.html"));
            assert!(fs::rename(root.join("app"), root.join("moved")).is_err());
        }
        fs::write(root.join("app/main.js"), "changed")?;
        assert!(verify(base.path(), &pin).is_err());
        fs::write(root.join("contents.json"), "{}")?;
        assert!(verify(base.path(), &pin).is_err());
        assert!(checked(&root, "../outside", &pin, 100).is_err());
        Ok(())
    }
}
