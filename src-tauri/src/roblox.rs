//! Project-bound desktop operations. No command line, model response or Hub request
//! can grant a session. Approval is checked anew at each effect boundary.
use crate::{
    Harness,
    policy::{Decision, Operation, Policy},
    store::{n, s, yes},
};
use anyhow::{Result, bail, ensure};
use serde_json::Value;

mod cloud;
mod creative;
mod editor;
mod installed;
mod mcp;
mod media;
mod rojo;
mod studio;
pub(crate) use rojo::detect;

pub(crate) fn studio_status(project: &Value) -> &'static str {
    studio::status(project)
}
pub(crate) fn setup_status(project: &Value) -> Value {
    studio::setup_status(project)
}
pub(crate) fn setup(h: &Harness, p: &Value, name: &str, action: &str) -> Result<Value> {
    use serde_json::json;
    let _root = crate::projects::identity::pin(p)?;
    recheck(h, p, &[])?;
    ensure!(
        matches!(action, "setup" | "configure" | "repair" | "verify"),
        "Choose a supported integration action."
    );
    match name {
        "roblox" => studio::setup(h, p),
        "rojo" => {
            recheck(h, p, &[Operation::Editor, Operation::Terminal])?;
            let report = rojo::dispatch(h, p, "inspect", &json!({}))?;
            let summary = if action != "verify" {
                rojo::dispatch(h, p, "choose", &json!({}))?;
                "Verified and pinned the selected Rojo executable for this session. Choose a project mapping before building or syncing."
            } else if report["plan"].is_null() {
                "No usable Rojo mapping. Review project files and diagnostics."
            } else if report["session"]["tool"].is_null() {
                "Verified the local project mapping. Approve a standalone Rojo executable before running it."
            } else {
                "A local mapping and session binding are present. The server was not started."
            };
            Ok(json!({"summary":summary,"settings":"roblox-rojo"}))
        }
        "open-cloud" => {
            recheck(h, p, &[Operation::ConnectorRead])?;
            let mut ready = 0;
            for env in ["development", "release"] {
                let status = cloud::dispatch(h, p, "status", &json!({"environment":env}))?;
                if yes(&status, "configured") && !yes(&status, "stale") {
                    ready += 1
                }
            }
            Ok(
                json!({"summary":format!("{ready} current local Open Cloud bindings. Online access is unverified. Manage keys only in the secure Open Cloud controls."),"settings":"roblox-cloud"}),
            )
        }
        _ => bail!("Unsupported Roblox integration."),
    }
}

pub(super) fn disconnect(project: &str) {
    studio::disconnect(project);
    rojo::disconnect(project);
}
pub(super) fn shutdown() {
    studio::shutdown();
    rojo::shutdown();
}

const STUDIO_PLUGIN: &[u8] = include_bytes!("../../roblox-studio/AgentHarnessPlaytests.lua");
const PLUGIN_NAME: &str = "AgentHarnessPlaytests.lua";

fn playtest_plugin(h: &Harness, p: &Value, install: bool) -> Result<Value> {
    use crate::{feed::local, process};
    use serde_json::json;
    use std::io::{Read, Write};
    use windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData;
    let base = process::known_folder(&FOLDERID_LocalAppData)?.join("Roblox");
    let dir = base.join("Plugins");
    let inspect = || -> Result<Value> {
        if !dir.try_exists()? {
            return Ok(json!({"status":"missing"}));
        }
        let _guards = local::lock_directory(&dir)?;
        if !dir.join(PLUGIN_NAME).try_exists()? {
            return Ok(json!({"status":"missing"}));
        }
        let mut buf = Vec::new();
        local::open(&dir, PLUGIN_NAME)?
            .take(STUDIO_PLUGIN.len() as u64 + 1)
            .read_to_end(&mut buf)?;
        Ok(json!({"status":if buf==STUDIO_PLUGIN{"verified"}else{"different"}}))
    };
    let state = inspect()?;
    if !install || state["status"] == "verified" {
        return Ok(state);
    }
    ensure!(
        state["status"] == "missing",
        "An existing Studio plugin differs. Save a separate copy to compare. No file was replaced."
    );
    recheck(h, p, &[Operation::Editor, Operation::InstallLocal])?;
    ensure!(
        !installed::candidates().is_empty(),
        "Install Roblox Studio before adding local playtests."
    );
    confirm(
        "Install Agent Harness Playtests?",
        &format!(
            "Add the reviewed plugin for this Windows user in {}? It loads when you reopen Studio. Its local bridge starts off. Run only approved tests on unpublished copies. Studio may separately require script injection permission.\n\nSHA-256 {}",
            process::display(&dir),
            crate::store::hash(STUDIO_PLUGIN)
        ),
    )?;
    checked(h, p, &[Operation::Editor, Operation::InstallLocal], || {
        let _parent = local::lock_directory(&base)?;
        if !dir.try_exists()? {
            std::fs::create_dir(&dir)?;
        }
        let _folder = local::lock_directory(&dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        file.write_all(STUDIO_PLUGIN)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(dir.join(PLUGIN_NAME)).map_err(|_| {
            anyhow::anyhow!("Plugin changed or cannot be installed. Existing files are preserved.")
        })?;
        inspect()
    })
}

fn permitted(policy: &Policy, operations: &[Operation]) -> Result<()> {
    ensure!(
        policy.trusted,
        "Review the original project folder in Projects and trust."
    );
    policy.require(Operation::Read, true)?;
    for &op in operations {
        // The destination-specific Cloud action still requires its own native
        // confirmation. No other approval requirement can be satisfied here.
        if matches!(
            op,
            Operation::Announce | Operation::Publish | Operation::Irreversible
        ) && policy.decide(op, true) == Decision::Approval
        {
            continue;
        }
        policy.require(op, true)?;
    }
    Ok(())
}

fn recheck(h: &Harness, project: &Value, ops: &[Operation]) -> Result<()> {
    checked(h, project, ops, || Ok(()))
}

fn checked<T>(
    h: &Harness,
    project: &Value,
    ops: &[Operation],
    effect: impl FnOnce() -> Result<T>,
) -> Result<T> {
    ensure!(
        !h.0.stopping.load(std::sync::atomic::Ordering::Acquire),
        "The desktop is closing."
    );
    h.write(|tx| {
        let current = tx.get("projects", s(project, "id"))?;
        ensure!(
            [
                "permission",
                "root",
                "trusted",
                "folderId",
                "trustId",
                "plugins",
                "kind",
                "preferencesRevision"
            ]
            .iter()
            .all(|k| current[*k] == project[*k]),
            "Project access changed. Reopen Roblox Studio controls."
        );
        ensure!(
            !yes(&current, "personal") && crate::plugins::enabled(&current, "roblox"),
            "Choose a Roblox project with the integration enabled."
        );
        let settings = tx.get("settings", "global")?;
        ensure!(
            !yes(&settings, "pluginSafeMode"),
            "Roblox controls are paused in plugin safe mode."
        );
        ensure!(
            !yes(&settings, "maintenancePending"),
            "Wait for desktop maintenance to finish."
        );
        permitted(&Policy::load(tx, &current, None)?, ops)?;
        effect()
    })
}

pub(crate) fn confirm(title: &str, detail: &str) -> Result<()> {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    ensure!(
        !title.contains('\0')
            && !detail.contains('\0')
            && title.len() <= 256
            && detail.len() <= 16384,
        "This operation cannot be displayed safely for approval."
    );
    let caption = title.encode_utf16().chain([0]).collect::<Vec<_>>();
    let message = detail.encode_utf16().chain([0]).collect::<Vec<_>>();
    // SAFETY: both strings are NUL terminated for the entire synchronous call.
    let choice = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING | MB_SETFOREGROUND,
        )
    };
    ensure!(choice == IDYES, "No approval was given.");
    Ok(())
}

fn save_copy(
    h: &Harness,
    p: &Value,
    permission: Operation,
    name: &str,
    bytes: &[u8],
) -> Result<Value> {
    use crate::process::display;
    use anyhow::Context;
    use std::io::Write;
    recheck(h, p, &[permission])?;
    let ext = name.rsplit_once('.').context("Missing format.")?.1;
    let Some(dest) = rfd::FileDialog::new()
        .set_title("Save a new local copy")
        .set_file_name(name)
        .add_filter(ext.to_uppercase(), &[ext])
        .save_file()
    else {
        return Ok(serde_json::json!({"saved":false}));
    };
    let parent = dest.parent().context("Select a local folder.")?;
    let file = dest
        .file_name()
        .and_then(|v| v.to_str())
        .context("Choose a filename.")?;
    ensure!(
        dest.extension()
            .and_then(|v| v.to_str())
            .is_some_and(|v| v.eq_ignore_ascii_case(ext))
            && !file.contains(':')
            && !file.chars().any(char::is_control)
            && matches!(dest.components().next(),Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(),std::path::Prefix::Disk(_))),
        "Use a local filename with a .{ext} extension."
    );
    let dir = parent.canonicalize()?;
    let profile = h.profile().canonicalize()?;
    ensure!(
        !dir.starts_with(&profile) && display(&dir).eq_ignore_ascii_case(&display(parent)),
        "Choose a local folder outside the managed profile without links."
    );
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    checked(h, p, &[permission], || {
        ensure!(
            parent.canonicalize()? == dir,
            "The selected folder changed."
        );
        temp.persist_noclobber(dir.join(file)).map_err(|_| {
            anyhow::anyhow!("Save failed. Choose a writable folder and a new filename.")
        })?;
        Ok(serde_json::json!({"saved":true}))
    })
}

pub(crate) fn dispatch(
    h: &Harness,
    project: &str,
    permission: i64,
    op: &str,
    input: &Value,
) -> Result<Value> {
    ensure!(
        op.len() <= 64 && input.is_object() && serde_json::to_vec(input)?.len() <= 2_097_152,
        "Invalid Roblox request or input exceeds 2 MiB."
    );
    let p = h.project(project)?;
    ensure!(
        n(&p, "permission") == permission,
        "Project permissions changed. Reopen this panel."
    );
    if op == "disconnect" {
        disconnect(project);
        return Ok(Value::Null);
    }
    let _held = crate::projects::identity::pin(&p)?;
    recheck(h, &p, &[])?;
    match op {
        "playtest.export" => {
            return save_copy(h, &p, Operation::InstallLocal, PLUGIN_NAME, STUDIO_PLUGIN);
        }
        "playtest.installed" | "playtest.install" => {
            return playtest_plugin(h, &p, op == "playtest.install");
        }
        "saveBlenderPrep" => {
            return save_copy(
                h,
                &p,
                Operation::InstallLocal,
                "AgentHarnessRoblox.py",
                include_bytes!("../../roblox-art/prepare.py"),
            );
        }
        "saveCreativeWiki" => {
            return save_copy(
                h,
                &p,
                Operation::IsolatedEdit,
                "roblox-wiki.json",
                &creative::document(input)?,
            );
        }
        "saveCreativeCues" => {
            return save_copy(
                h,
                &p,
                Operation::IsolatedEdit,
                "roblox-cues.tsv",
                &creative::cues(input)?,
            );
        }
        _ => {}
    }
    if let Some(action) = op.strip_prefix("rojo.") {
        return rojo::dispatch(h, &p, action, input);
    }
    if let Some(action) = op.strip_prefix("cloud.") {
        return cloud::dispatch(h, &p, action, input);
    }
    if op.starts_with("studio.") || op.starts_with("playtest.") {
        return studio::dispatch(h, &p, op, input);
    }
    bail!("Unknown Roblox action.")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trust_and_denials_win_even_for_explicit_requests() {
        let mut p = Policy::default();
        assert!(permitted(&p, &[]).is_err());
        p.trusted = true;
        for op in [
            Operation::Editor,
            Operation::GameTest,
            Operation::ConnectorRead,
            Operation::ConnectorWrite,
            Operation::Publish,
            Operation::Announce,
            Operation::Irreversible,
        ] {
            p.denied.clear();
            assert!(permitted(&p, &[op]).is_ok());
            p.denied.push(op);
            assert!(permitted(&p, &[op]).is_err());
            p.denied = vec![Operation::Read];
            assert!(permitted(&p, &[op]).is_err());
        }
    }
}
