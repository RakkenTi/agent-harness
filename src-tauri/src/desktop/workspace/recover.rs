//! Recover only missing versioned folders from the running application image.
//! Never accept a path, manifest, script or archive from the webview.
use super::*;
use crate::feed::local::{location, lock_directory};
use std::{
    fs,
    io::Write,
    sync::{Mutex, MutexGuard},
};

mod installed;
mod offline;
pub(crate) use installed::carry_forward;
pub(crate) use offline::install_offline;

// Serialize the last permission check and launch with kit changes. Never wait
// on the user, a child application or a browser session with this guard held.
static CHANGE: Mutex<()> = Mutex::new(());

fn guard() -> Reply<MutexGuard<'static, ()>> {
    CHANGE
        .lock()
        .map_err(|_| "Restart before changing bundled tools.".to_owned())
}

fn held(global: &serde_json::Value) -> bool {
    global
        .get("bundledToolsDisabled")
        .is_some_and(|v| v != false)
}

fn disabled(h: &Harness, set: Option<bool>) -> Reply<bool> {
    h.write(|tx| {
        let mut global = tx.get("settings", "global")?;
        if let Some(value) = set {
            global["bundledToolsDisabled"] = serde_json::json!(value);
            tx.put("settings", &global)?;
            // Revoke the old receipt in the same transaction, before any
            // removal or reinstatement. Enabling rechecks both current kits.
            installed::forget(tx)?;
        }
        Ok(held(&global))
    })
    .map_err(|_| "Cannot verify bundled tool preferences.".to_owned())
}

pub(super) fn access(h: &Harness) -> Reply<MutexGuard<'static, ()>> {
    let lock = guard()?;
    if disabled(h, None)? {
        return Err("Bundled tools are disabled. Use Manage bundled tools to enable them.".into());
    }
    Ok(lock)
}

type Payload = &'static [(&'static str, &'static [u8])];
include!(concat!(env!("OUT_DIR"), "/companion_data.rs"));

fn bundled() -> [Kit<'static>; 2] {
    [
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
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Ready,
    Missing,
    Changed,
    Removed,
    Conflict,
}

#[derive(Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Action {
    Inspect,
    Enable,
    Disable,
    Remove,
    Reinstate,
}

#[derive(Clone, Copy)]
struct Kit<'a> {
    prefix: &'a str,
    entry: &'a str,
    pin: &'a str,
    files: &'a [(&'a str, &'a [u8])],
}
impl Kit<'_> {
    fn paths(&self, base: &Path) -> Result<(PathBuf, PathBuf)> {
        let current = self.folder(base)?;
        Ok((
            current,
            base.join(format!("Inactive-{}-{}", self.prefix, &self.pin[..16])),
        ))
    }

    fn status(&self, base: &Path) -> Result<Status> {
        let (current, inactive) = self.paths(base)?;
        let present = |p: &Path| match p.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
            Ok(_) => Ok(true),
        };
        let (prefix, expected) = match (present(&current)?, present(&inactive)?) {
            (false, false) => return Ok(Status::Missing),
            (true, true) => return Ok(Status::Conflict),
            (true, false) => (self.prefix.to_owned(), Status::Ready),
            (false, true) => (format!("Inactive-{}", self.prefix), Status::Removed),
        };
        Ok(if bundle(base, self.pin, &prefix, self.entry).is_ok() {
            expected
        } else {
            Status::Changed
        })
    }

    fn relocate(&self, base: &Path, remove: bool) -> Result<()> {
        let (current, inactive) = self.paths(base)?;
        let (from, to, before, after) = if remove {
            (current, inactive, Status::Ready, Status::Removed)
        } else {
            (inactive, current, Status::Removed, Status::Ready)
        };
        ensure!(self.status(base)? == before);
        // Rename in place on Windows, never overwrite another directory or
        // delete any contents. A partial pair remains individually restorable.
        fs::rename(&from, &to)?;
        ensure!(self.status(base)? == after);
        Ok(())
    }
    fn folder(&self, base: &Path) -> Result<PathBuf> {
        ensure!(crate::broker::is_digest(self.pin) && !self.files.is_empty());
        Ok(base.join(format!("{}-{}", self.prefix, &self.pin[..16])))
    }
    fn missing(&self, base: &Path) -> Result<bool> {
        match self.folder(base)?.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(e) => Err(e.into()),
            Ok(_) => {
                bundle(base, self.pin, self.prefix, self.entry)?;
                Ok(false)
            }
        }
    }
    fn install(&self, base: &Path) -> Result<()> {
        if !self.missing(base)? {
            return Ok(());
        }
        let stage = tempfile::Builder::new()
            .prefix("companion-")
            .tempdir_in(base)?;
        let root = self.folder(stage.path())?;
        fs::create_dir(&root)?;
        let tools = self.prefix == "Tools";
        let mut bytes = (if tools { TOOLS_LIMIT } else { 8 * MIB }) + 65536;
        for (name, data) in self.files {
            crate::projects::validate_relative(name)?;
            let limit = if tools && *name == HOST {
                HOST_LIMIT
            } else {
                MIB
            };
            ensure!(data.len() <= bytes && data.len() <= limit);
            bytes -= data.len();
            let mut dir = root.clone();
            let mut locks = lock_directory(&root)?;
            let mut parts = name.split('/').peekable();
            while let Some(part) = parts.next() {
                if parts.peek().is_none() {
                    let mut file = File::create_new(dir.join(part))?;
                    file.write_all(data)?;
                    file.sync_all()?;
                } else {
                    dir.push(part);
                    match fs::create_dir(&dir) {
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                        other => other?,
                    }
                    locks.extend(lock_directory(&dir)?);
                }
            }
        }
        bundle(stage.path(), self.pin, self.prefix, self.entry)?;
        // Windows cannot replace an existing directory with this rename.
        let dest = self.folder(base)?;
        ensure!(!dest.try_exists()?);
        fs::rename(&root, dest)?;
        bundle(base, self.pin, self.prefix, self.entry)?;
        Ok(())
    }
}

fn recover(base: &Path, kits: &[Kit<'_>], inspect: bool) -> Result<bool> {
    let dir = location(base)?;
    let _pins = lock_directory(&dir)?;
    let mut missing = false;
    // One damaged companion must not trigger changes to its sibling.
    for kit in kits {
        match kit.status(&dir)? {
            Status::Ready => {}
            Status::Missing => missing = true,
            Status::Removed if inspect => return Ok(false),
            _ => anyhow::bail!("Inspect bundled tools before restoring."),
        }
    }
    if missing && !inspect {
        for kit in kits {
            kit.install(&dir)?;
        }
    }
    Ok(missing)
}

#[tauri::command]
pub(crate) async fn restore_companions(
    window: tauri::WebviewWindow,
    inspect: bool,
    h: State<'_, Harness>,
) -> Reply<bool> {
    if window.label() != "main" || TOOLS.is_empty() || WORKSPACE.is_empty() {
        return Ok(false);
    }
    ensure_current(&window)?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move||{
        let _guard=ipc(&h,!inspect)?;
        let exe=std::env::current_exe().map_err(|_|"Cannot locate the launcher.")?;
        let base=exe.parent().ok_or("Missing application directory.")?;
        let _lock=guard()?;
        let kits=bundled();
        ensure_current(&window)?;
        let restored = recover(base,&kits,inspect).map_err(|_|"Unable to restore both packages. Check folder permissions and free space. Existing folders are preserved. Move a damaged companion folder aside before retrying.".to_string())?;
        if restored && !inspect {
            installed::remember(&h, base, &kits, crate::feed::installed())
                .map_err(|_| "Tools installed, but the update preference could not be saved.".to_string())?;
        }
        Ok::<_, String>(restored)
    }).await.map_err(|_|"Restore interrupted. Check the tool folders before retrying.".to_string())?
}

// Called only for a local capability lookup. Recheck the actual binaries,
// folders and helper without opening an editor, loading a key or using the network.
pub(crate) fn creative_status() -> Option<serde_json::Value> {
    if TOOLS.is_empty() || WORKSPACE.is_empty() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let base = location(exe.parent()?).ok()?;
    let _pins = lock_directory(&base).ok()?;
    let kits = bundled();
    Some(serde_json::json!({
        "workspace": kits[0].status(&base).ok()?,
        "tools": kits[1].status(&base).ok()?,
        "runtime": tool_runtime::available(&base)
    }))
}

fn change(
    base: &Path,
    kits: &[Kit<'_>; 2],
    action: Action,
    mut preference: impl FnMut(Option<bool>) -> Result<bool>,
) -> Result<serde_json::Value> {
    let base = location(base)?;
    let _pins = lock_directory(&base)?;
    let states = || -> Result<_> { Ok([kits[0].status(&base)?, kits[1].status(&base)?]) };
    let before = states()?;
    let disabled = match action {
        Action::Inspect => preference(None)?,
        Action::Enable => {
            ensure!(
                before
                    .iter()
                    .all(|s| matches!(s, Status::Ready | Status::Missing))
            );
            preference(Some(false))?
        }
        Action::Disable => preference(Some(true))?,
        Action::Remove | Action::Reinstate => {
            let remove = action == Action::Remove;
            if remove {
                ensure!(before == [Status::Ready; 2]);
            } else {
                ensure!(
                    before.contains(&Status::Removed)
                        && !before
                            .iter()
                            .any(|s| matches!(s, Status::Changed | Status::Conflict))
                );
            }
            // Persist the hold before either rename, including across a crash
            // or an application update. Recovery never re-enables a tool.
            ensure!(preference(Some(true))?);
            for (kit, state) in kits.iter().zip(before) {
                if remove || state == Status::Removed {
                    kit.relocate(&base, remove)?;
                }
            }
            true
        }
    };
    let [workspace, tools] = match action {
        Action::Remove | Action::Reinstate => states()?,
        _ => before,
    };
    Ok(serde_json::json!({"workspace":workspace,"tools":tools,"disabled":disabled}))
}

/// Called from an approved setup plan. Use the exact same archive inventory,
/// receipt and lock as Settings. A repair by itself never clears an opt-out.
pub(crate) fn creative_action(
    h:&Harness, p:&serde_json::Value, action:&str
) -> Result<serde_json::Value> {
    ensure!(!TOOLS.is_empty() && !WORKSPACE.is_empty(),"This build is missing Creative Tools.");
    let exe=std::env::current_exe()?;
    let base=exe.parent().ok_or_else(||anyhow::anyhow!("Missing application directory."))?;
    let _lock=guard().map_err(anyhow::Error::msg)?;
    let kits=bundled();
    let apply=|action|change(base,&kits,action,|set|disabled(h,set).map_err(anyhow::Error::msg));
    crate::desktop::setup_scope(h,p,true)?;
    let mut status=match action {
        "disable"=>apply(Action::Disable)?,
        "repair"|"enable"=>{
            let previous=apply(Action::Inspect)?;
            if previous["workspace"]=="removed" || previous["tools"]=="removed" {
                ensure!(action=="enable","These tools were removed. Approve enabling them to reinstate both folders.");
                apply(Action::Reinstate)?;
            }
            recover(base,&kits,false).map_err(|_|anyhow::anyhow!("Keep the existing folders. Review modified or inactive packages in Settings."))?;
            crate::desktop::setup_scope(h,p,true)?;
            let state=apply(if action=="enable" {Action::Enable} else {Action::Inspect})?;
            if state["disabled"]==false && state["workspace"]=="ready" && state["tools"]=="ready" {
                installed::remember(h,base,&kits,crate::feed::installed())?;
            }
            state
        }
        _=>anyhow::bail!("Choose repair, enable or disable."),
    };
    status["runtime"]=serde_json::json!(tool_runtime::available(base));
    Ok(status)
}

#[tauri::command]
pub(crate) async fn manage_companions(
    window: tauri::WebviewWindow,
    action: Action,
    h: State<'_, Harness>,
) -> Reply<serde_json::Value> {
    if window.label() != "main" || TOOLS.is_empty() || WORKSPACE.is_empty() {
        return Err("Manage bundled tools from a desktop build with both packages.".into());
    }
    ensure_current(&window)?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ipc(&h,action != Action::Inspect)?;
        let exe = std::env::current_exe().map_err(|_|"Cannot locate the launcher.")?;
        let base = exe.parent().ok_or("Missing application directory.")?;
        if action == Action::Remove && rfd::MessageDialog::new()
            .set_title("Remove both bundled tool folders from active use?")
            .set_description("Close browser previews and desktop tools first. Harness will disable launches and rename the two verified folders beside this app with an Inactive- prefix. You can reinstate them here. This leaves installed editor add-ons and your files alone.")
            .set_buttons(rfd::MessageButtons::YesNo).show() != rfd::MessageDialogResult::Yes {
            return Err("Removal cancelled.".to_owned());
        }
        let _lock = guard()?;
        ensure_current(&window)?;
        let kits = bundled();
        let mut status = change(base,&kits,action,|set| disabled(&h,set).map_err(anyhow::Error::msg))
            .map_err(|_| "Check bundled tools again. Close open tools and inspect both folders before retrying. Reinstate any inactive folders first.".to_owned())?;
        if action == Action::Enable && status["workspace"] == "ready" && status["tools"] == "ready" {
            installed::remember(&h,base,&kits,crate::feed::installed())
                .map_err(|_| "Tools enabled, but the update preference could not be saved.".to_string())?;
        }
        status["runtime"] = serde_json::json!(tool_runtime::available(base));
        Ok(status)
    }).await.map_err(|_|"Tool management interrupted. Check the folders before retrying.".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_tools_install_and_resolve_all_six_routes() -> Result<()> {
        if WORKSPACE.is_empty() && TOOLS.is_empty() {
            ensure!(option_env!("HARNESS_DESKTOP_COMPANION_DIR").is_none());
            return Ok(());
        }
        let temp = tempfile::tempdir()?;
        let base = temp.path();
        let kits = bundled();
        ensure!(!tool_runtime::available(base));
        let profile = tempfile::tempdir()?;
        let h = Harness::open(profile.path())?;
        ensure!(installed::migrate(
            &h,
            base,
            &kits,
            crate::feed::installed()
        )?);
        ensure!(!installed::migrate(
            &h,
            base,
            &kits,
            crate::feed::installed()
        )?);
        ensure!(tool_runtime::available(base));
        for target in [WorkspaceTarget::Studio, WorkspaceTarget::Wiki] {
            let (path, _handles) = bundle(base, kits[0].pin, "Workspace", target.entry())?;
            ensure!(path.is_file());
        }
        for target in [
            ToolTarget::Blender,
            ToolTarget::Godot,
            ToolTarget::Voice,
            ToolTarget::Mesh,
        ] {
            let _handles = verified_tools(base, kits[1].pin, kits[0].pin, Some(target))?;
            let cmd = tool_runtime::command(base, target.route())?;
            ensure!(cmd.get_program() == kits[1].folder(base)?.join(HOST).as_os_str());
        }
        let host = kits[1].folder(base)?.join(HOST);
        fs::write(&host, "unexpected helper")?;
        ensure!(kits[1].status(base)? == Status::Changed);
        ensure!(recover(base, &kits, false).is_err());
        ensure!(verified_tools(base, kits[1].pin, kits[0].pin, None).is_err());
        ensure!(fs::read_to_string(host)? == "unexpected helper");
        Ok(())
    }

    #[test]
    fn launches_recheck_disable_after_prompt_and_across_restart() -> Result<()> {
        let temp = tempfile::tempdir()?;
        {
            let h = Harness::open(temp.path())?;
            drop(access(&h).unwrap());
            assert!(disabled(&h, Some(true)).unwrap());
            assert!(access(&h).is_err());
        }
        {
            let h = Harness::open(temp.path())?;
            assert!(disabled(&h, None).unwrap() && access(&h).is_err());
            assert!(!disabled(&h, Some(false)).unwrap());
        }
        let h = Harness::open(temp.path())?;
        drop(access(&h).unwrap());
        Ok(())
    }

    #[test]
    fn management_holds_through_interrupted_removal_and_requires_explicit_enable() -> Result<()> {
        let base = tempfile::tempdir()?;
        let dir = base.path();
        let hash = format!("{:x}", Sha256::digest(b"trusted"));
        let manifest = serde_json::to_vec(&serde_json::json!({"files":{"page":hash}}))?;
        let pin = format!("{:x}", Sha256::digest(&manifest));
        let files: [(&str, &[u8]); 2] = [("contents.json", &manifest), ("page", b"trusted")];
        let kit = |prefix| Kit {
            prefix,
            entry: "page",
            pin: &pin,
            files: &files,
        };
        let kits = [kit("Workspace"), kit("Tools")];
        let held = std::cell::Cell::new(false);
        let run = |action| {
            change(dir, &kits, action, |set| {
                if let Some(flag) = set {
                    held.set(flag);
                }
                Ok(held.get())
            })
        };
        assert_eq!(run(Action::Inspect)?["workspace"], "missing");
        assert!(recover(dir, &kits, false)?);
        let (web, backup) = kits[0].paths(dir)?;
        let personal = web.join("notes.txt");
        fs::write(&personal, "precious")?;
        assert_eq!(run(Action::Inspect)?["workspace"], "changed");
        assert!(run(Action::Remove).is_err() && !held.get());
        assert_eq!(fs::read_to_string(&personal)?, "precious");
        fs::remove_file(personal)?;
        assert_eq!(run(Action::Disable)?["disabled"], true);
        kits[0].relocate(dir, true)?;
        assert_eq!(run(Action::Inspect)?["workspace"], "removed");
        assert!(!recover(dir, &kits, true)? && recover(dir, &kits, false).is_err());
        assert!(run(Action::Enable).is_err());
        fs::create_dir(&web)?;
        assert_eq!(run(Action::Inspect)?["workspace"], "conflict");
        assert!(run(Action::Reinstate).is_err());
        fs::remove_dir(&web)?;
        assert_eq!(run(Action::Reinstate)?["disabled"], true);
        assert_eq!(run(Action::Enable)?["disabled"], false);
        assert_eq!(run(Action::Remove)?["tools"], "removed");
        assert!(held.get() && !web.exists());
        fs::write(backup.join("page"), "unverified")?;
        assert!(run(Action::Reinstate).is_err());
        assert_eq!(kits[1].status(dir)?, Status::Removed);
        fs::write(backup.join("page"), "trusted")?;
        assert_eq!(run(Action::Reinstate)?["workspace"], "ready");
        assert!(held.get() && !backup.exists());
        assert_eq!(fs::read(web.join("page"))?, b"trusted");
        Ok(())
    }
    #[test]
    fn restores_exact_files_after_interruption_and_never_replaces_existing_work() -> Result<()> {
        let temp = tempfile::Builder::new()
            .prefix("Recovery with spaces ")
            .tempdir()?;
        let base = temp.path();
        let hash = format!("{:x}", Sha256::digest(b"reviewed"));
        let manifest = serde_json::to_vec(&serde_json::json!({"files":{"nested/item":hash}}))?;
        let pin = format!("{:x}", Sha256::digest(&manifest));
        let files: [(&str, &[u8]); 2] =
            [("contents.json", &manifest), ("nested/item", b"reviewed")];
        let kit = |prefix| Kit {
            prefix,
            entry: "nested/item",
            pin: &pin,
            files: &files,
        };
        let both = [kit("Workspace"), kit("Tools")];
        assert!(recover(base, &both, true)?);
        assert_eq!(fs::read_dir(base)?.count(), 0);
        assert!(recover(base, &both[..1], false)?);
        assert!(recover(base, &both, false)?);
        assert!(!recover(base, &both, false)?);
        let target = both[1].folder(base)?.join("nested/item");
        fs::write(&target, b"local")?;
        assert!(recover(base, &both, false).is_err());
        assert_eq!(fs::read(target)?, b"local");
        Ok(())
    }
    #[test]
    fn corrupt_payload_is_never_activated() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let corrupt = Kit {
            prefix: "Tools",
            entry: "desktop.pyw",
            pin: &"0".repeat(64),
            files: &[("contents.json", b"{}"), ("desktop.pyw", b"x")],
        };
        assert!(recover(temp.path(), &[corrupt], false).is_err());
        assert_eq!(fs::read_dir(temp.path())?.count(), 0);
        Ok(())
    }
}
