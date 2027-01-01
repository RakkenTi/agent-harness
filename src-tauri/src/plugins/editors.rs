//! Windows editor actions for an already authorized project. Never accept an
//! executable, add-on, destination or command line from a chat message.
mod archive;
mod discovery;
mod installation;
mod probe;
#[cfg(test)]
mod tests;

use crate::{
    Harness,
    feed::local,
    store::{hash, s},
};
use anyhow::{Context, Result, bail, ensure};
use archive::Package;
use discovery::EditorExe;
use installation::{Site, State};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

const STALE: &str =
    "The editor, add-on, project or approval changed. Inspect again before continuing.";
const UNAVAILABLE: &str = "Check and enable the bundled Creative tools in Settings → Plugins.";
const RECORD: &str = "editorSetup";

#[derive(Copy, Clone, PartialEq, Eq)]
enum Editor {
    Blender,
    Godot,
}

impl Editor {
    fn parse(plugin: &str) -> Result<Self> {
        match plugin {
            "blender" => Ok(Self::Blender),
            "godot" => Ok(Self::Godot),
            _ => bail!("Unknown editor."),
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Blender => "blender",
            Self::Godot => "godot",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Blender => "Blender",
            Self::Godot => "Godot",
        }
    }
    fn enable(self) -> &'static str {
        match self {
            Self::Blender => {
                "Open Blender and enable Agent Scene Bridge under Preferences → Add-ons."
            }
            Self::Godot => "Open Godot and enable Agent Scene in Project Settings → Plugins.",
        }
    }
}

fn absent(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.into()),
    }
}

fn read(path: &Path, limit: u64) -> Result<(File, Vec<u8>)> {
    let path = local::location(path)?;
    let _dirs = local::lock_directory(path.parent().context(STALE)?)?;
    let (mut file, _) = crate::codex::inventory::identify(&path).context(STALE)?;
    ensure!(file.metadata()?.len() <= limit, STALE);
    let mut data = Vec::new();
    (&mut file).take(limit + 1).read_to_end(&mut data)?;
    ensure!(!data.is_empty() && data.len() as u64 <= limit, STALE);
    Ok((file, data))
}

fn consent(title: &str, detail: String) -> Result<()> {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    ensure!(
        detail.len() <= 16384 && !detail.contains('\0'),
        "Cannot display this editor change safely."
    );
    let title = title.encode_utf16().chain([0]).collect::<Vec<_>>();
    let body = detail.encode_utf16().chain([0]).collect::<Vec<_>>();
    // SAFETY: both strings are terminated and live for this synchronous dialog.
    let result = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING | MB_SETFOREGROUND,
        )
    };
    ensure!(result == IDYES, "Editor action cancelled.");
    Ok(())
}

struct Snapshot {
    key: String,
    saved: Value,
    revision: String,
    custom: bool,
    exe: Option<EditorExe>,
    package: Option<Package>,
    site: Result<Site>,
    excluded: Vec<PathBuf>,
}

fn record_id(p: &Value, editor: Editor) -> Result<String> {
    Ok(hash(serde_json::to_vec(&(
        s(p, "id"),
        s(p, "folderId"),
        s(p, "root"),
        editor.id(),
    ))?))
}

fn snapshot(h: &Harness, p: &Value, editor: Editor) -> Result<Snapshot> {
    let key = record_id(p, editor)?;
    let (saved, projects) = h.write(|tx| {
        Ok((
            tx.find(RECORD, &key)?.unwrap_or(Value::Null),
            tx.list("projects")?,
        ))
    })?;
    let mut excluded = vec![h.profile().to_path_buf()];
    excluded.extend(
        projects
            .iter()
            .map(|p| PathBuf::from(s(p, "root")))
            .filter(|p| p.is_absolute()),
    );
    let root = Path::new(s(p, "root"));
    excluded.push(root.to_path_buf());
    let refs = excluded.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    let custom = saved.get("path").is_some();
    let exe = if custom {
        discovery::select(editor, Path::new(s(&saved, "path")), &refs)
            .ok()
            .filter(|exe| exe.stamp == s(&saved, "stamp"))
    } else {
        discovery::discover(editor, &refs)
    };
    let package = crate::desktop::editor_archive(h, editor.id())
        .ok()
        .and_then(|bytes| archive::load(editor, &bytes).ok());
    let site = (|| {
        let package = package.as_ref().context(UNAVAILABLE)?;
        let base = installation::location(editor, root, exe.as_ref())?;
        installation::inspect(editor, &base, package)
    })();
    let revision = hash(serde_json::to_vec(&(
        &key,
        &exe,
        s(&saved, "path"),
        s(&saved, "stamp"),
        package.as_ref().map(|p| &p.digest),
        site.as_ref().ok().map(|s| &s.revision),
    ))?);
    Ok(Snapshot {
        key,
        saved,
        revision,
        custom,
        exe,
        package,
        site,
        excluded,
    })
}

pub(crate) fn inspect(h: &Harness, p: &Value, plugin: &str) -> Result<Value> {
    let editor = Editor::parse(plugin)?;
    let state = snapshot(h, p, editor)?;
    let installed = match &state.exe {
        Some(exe) => exe.display(editor),
        None if state.custom => {
            "Selected executable changed or is unavailable. Configure again.".into()
        }
        None => format!(
            "No compatible {} found. Use Configure to choose its executable.",
            editor.name()
        ),
    };
    let configured = match state.site.as_ref().map(|s| s.state) {
        Ok(State::Ready) => "Verified add-on files installed.",
        Ok(State::Absent) => "Editor add-on missing.",
        Ok(State::Incomplete) => "Recognized add-on has missing files.",
        Err(_) if state.package.is_none() => UNAVAILABLE,
        Err(_) if editor == Editor::Blender => {
            "Check the matching Blender profile, config folder and add-on files."
        }
        Err(_) => "Check project.godot and review existing add-on files.",
    };
    let active = state.site.as_ref().is_ok_and(|s| s.active);
    let connected = if active {
        "Project references Agent Scene. No live connection checked."
    } else {
        "Local file handoff. Enable the add-on in the editor separately."
    };
    let verified = if s(&state.saved, "verified") == state.revision {
        "Last isolated scene report passed for these files."
    } else {
        "No current isolated verification."
    };
    let needs_change = state.exe.is_some()
        && !active
        && state.site.as_ref().is_ok_and(|s| s.state != State::Ready);
    Ok(
        json!({"installed":installed,"configured":configured,"connected":connected,
        "verified":verified,"revision":state.revision,"needsChange":needs_change}),
    )
}

fn save(h: &Harness, p: &Value, state: &Snapshot, value: Value) -> Result<()> {
    h.write(|tx| {
        let current = tx.get("projects", s(p, "id"))?;
        ensure!(
            [
                "permission",
                "root",
                "folderId",
                "trusted",
                "plugins",
                "trustId",
                "kind"
            ]
            .iter()
            .all(|k| current[*k] == p[*k])
                && tx.find(RECORD, &state.key)?.unwrap_or(Value::Null) == state.saved,
            STALE
        );
        tx.put(RECORD, &value)
    })
}

pub(crate) fn apply(
    h: &Harness,
    p: &Value,
    plugin: &str,
    action: &str,
    revision: &str,
    recheck: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    let editor = Editor::parse(plugin)?;
    recheck()?;
    let state = snapshot(h, p, editor)?;
    ensure!(state.revision == revision, STALE);
    let fresh = || -> Result<()> {
        recheck()?;
        ensure!(snapshot(h, p, editor)?.revision == revision, STALE);
        Ok(())
    };
    if action == "configure" {
        let path = rfd::FileDialog::new()
            .set_title(format!("Choose your trusted {} executable", editor.name()))
            .add_filter("Windows executable", &["exe"])
            .pick_file()
            .context("Configuration cancelled.")?;
        let excluded = state
            .excluded
            .iter()
            .map(PathBuf::as_path)
            .collect::<Vec<_>>();
        let selected = discovery::select(editor, &path, &excluded)
            .map_err(|_| anyhow::anyhow!(discovery::SELECT))?;
        let _held = selected.hold()?;
        let label = selected.display(editor);
        fresh()?;
        consent(
            "Remember this editor for this project?",
            format!(
                "{label}\n{}\n\nUse this local executable for add-on setup and verification in this project. Only choose an editor you trust. No editor will start. Preferences and project files stay unchanged.",
                selected.path.display()
            ),
        )?;
        fresh()?;
        ensure!(
            discovery::select(editor, &path, &excluded)? == selected,
            STALE
        );
        save(
            h,
            p,
            &state,
            json!({"id":state.key,"project":s(p,"id"),"path":selected.path,"stamp":selected.stamp}),
        )?;
        return Ok(
            json!({"summary":format!("Configured {label} for this project's editor checks. Use Setup to install the add-on.")}),
        );
    }
    let package = state.package.as_ref().context(UNAVAILABLE)?;
    let exe = state.exe.as_ref().context(discovery::SELECT)?;
    let _held = exe.hold()?;
    let site=state.site.as_ref().map_err(|_|anyhow::anyhow!(
        "Review changed add-on files, the saved Godot project or the existing Blender settings folder. No files were replaced."))?;
    let label = exe.display(editor);
    let detail = format!(
        "{label}\n{}\n\nAdd-on folder\n{}\n\nBundled archive SHA-256\n{}",
        exe.path.display(),
        site.target.display(),
        package.digest
    );
    if action == "verify" {
        ensure!(
            site.state == State::Ready,
            "Install or repair the add-on before verification."
        );
        let temporary = if editor == Editor::Godot {
            "The check makes a temporary, byte-verified copy of the Godot executable. "
        } else {
            ""
        };
        consent(
            "Run an isolated editor check?",
            format!(
                "{detail}\n\nStart this editor in the background with a fresh temporary profile and synthetic scene? {temporary}This runs local code with your Windows permissions. It will not open your project or change editor preferences."
            ),
        )?;
        fresh()?;
        probe::run(editor, exe, package, &state.excluded, recheck)?;
        fresh()?;
        let mut saved = state.saved.clone();
        saved["id"] = json!(state.key);
        saved["project"] = p["id"].clone();
        saved["verified"] = json!(revision);
        save(h, p, &state, saved)?;
        return Ok(
            json!({"summary":format!("{label} loaded the bundled bridge and inspected a temporary scene. Installed files match. Live editor activation is separate.")}),
        );
    }
    ensure!(
        matches!(action, "setup" | "repair"),
        "Unsupported editor action."
    );
    if site.state == State::Ready {
        return Ok(
            json!({"summary":"Add-on files already match. Use Verify for an isolated scene test."}),
        );
    }
    ensure!(
        !site.active,
        "Disable Agent Scene in Godot and close the editor before setup."
    );
    let (backup, _backup_pins) = if site.state == State::Incomplete {
        ensure!(
            action == "repair",
            "Use Repair to back up and complete this recognized installation."
        );
        let chosen = rfd::FileDialog::new()
            .set_title("Choose a separate recovery folder")
            .pick_folder()
            .context("Repair cancelled.")?;
        let root = local::location(&chosen)?;
        let pins = local::lock_directory(&root)?;
        let dest = root.join(format!("agent-scene-recovery-{}", crate::store::id()));
        ensure!(
            !state
                .excluded
                .iter()
                .any(|p| crate::projects::overlaps(p, &dest))
                && !crate::projects::overlaps(&site.base, &dest)
                && !crate::projects::overlaps(exe.path.parent().context(STALE)?, &dest),
            "Keep backups outside all projects and editor profiles."
        );
        (Some(dest), pins)
    } else {
        (None, Vec::new())
    };
    let instructions = backup
        .as_ref()
        .map(|path| format!("First copy the existing files here\n{}\n\n", path.display()))
        .unwrap_or_default();
    fresh()?;
    consent(
        "Install missing editor files?",
        format!(
            "{detail}\n\n{instructions}Save work, disable the add-on if present and close the editor before continuing. Install only missing files? Existing files stay in place. Activation is a separate editor action."
        ),
    )?;
    fresh()?;
    installation::install(editor, site, package, backup.as_deref(), &|| {
        recheck()?;
        let next = snapshot(h, p, editor)?;
        ensure!(
            next.exe == state.exe
                && next.saved == state.saved
                && next
                    .package
                    .as_ref()
                    .is_some_and(|p| p.digest == package.digest),
            STALE
        );
        Ok(())
    })?;
    let result = if backup.is_some() {
        "Repaired missing bridge files. Keep the separate recovery copy."
    } else {
        "Installed and checked the bundled editor files."
    };
    Ok(
        json!({"summary":format!("{result} {} Use Verify to test a temporary scene.",editor.enable())}),
    )
}
