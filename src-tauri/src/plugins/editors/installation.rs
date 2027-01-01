//! Publish only absent paths. A repair first makes a separate recovery copy
//! and never deletes a file, even if the user cancels midway through repair.
use super::*;
use crate::projects::identity;
use std::{io::Write, os::windows::ffi::OsStrExt};
use windows_sys::Win32::{Storage::FileSystem::MoveFileW, UI::Shell::FOLDERID_RoamingAppData};

const EDITED: &str = "Unrecognized, redirected or modified editor add-on. Preserve the folder and review the changes manually.";
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum State {
    Absent,
    Incomplete,
    Ready,
}

pub(super) struct Site {
    pub base: PathBuf,
    pub target: PathBuf,
    first_missing: Option<PathBuf>,
    pub state: State,
    pub active: bool,
    pub revision: String,
    files: BTreeMap<String, Vec<u8>>,
    _pins: Vec<File>,
}

pub(super) fn location(editor: Editor, root: &Path, exe: Option<&EditorExe>) -> Result<PathBuf> {
    match editor {
        Editor::Godot => local::location(root),
        Editor::Blender => {
            let version = exe
                .context("Choose a compatible Blender installation.")?
                .version;
            let base = crate::process::known_folder(&FOLDERID_RoamingAppData)?
                .join("Blender Foundation/Blender")
                .join(format!("{}.{}", version[0], version[1]));
            ensure!(
                !crate::projects::overlaps(&base, root),
                "The Blender profile overlaps this project."
            );
            local::location(&base)
        }
    }
}

fn capture(
    root: &Path,
    editor: Editor,
    package: &Package,
    pins: &mut Vec<File>,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut saved = BTreeMap::new();
    let cache = regex::Regex::new(r"^([a-z_]+)\.cpython-[0-9]{2,3}(?:\.opt-[12])?\.pyc$")?;
    let uid = regex::bytes::Regex::new(r"^uid://[a-z0-9]+\r?\n?$")?;
    for (index, entry) in fs::read_dir(root)?.enumerate() {
        ensure!(index < 32, EDITED);
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!(EDITED))?;
        if editor == Editor::Blender && name == "__pycache__" {
            pins.extend(local::lock_directory(&entry.path())?);
            for (n, item) in fs::read_dir(entry.path())?.enumerate() {
                ensure!(n < 32, EDITED);
                let item = item?;
                let filename = item
                    .file_name()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!(EDITED))?;
                let stem = cache.captures(&filename).context(EDITED)?;
                ensure!(
                    package.files.contains_key(&format!("{}.py", &stem[1])),
                    EDITED
                );
                let (file, bytes) = read(&item.path(), 1024 * 1024)?;
                pins.push(file);
                saved.insert(format!("__pycache__/{filename}"), bytes);
            }
            continue;
        }
        let side = editor == Editor::Godot
            && name
                .strip_suffix(".uid")
                .is_some_and(|gd| gd.ends_with(".gd") && package.files.contains_key(gd));
        ensure!(side || package.files.contains_key(&name), EDITED);
        let (file, bytes) = read(&entry.path(), if side { 128 } else { 524288 })?;
        ensure!(
            if side {
                uid.is_match(&bytes)
            } else {
                package.files[&name] == bytes
            },
            EDITED
        );
        pins.push(file);
        saved.insert(name, bytes);
    }
    ensure!(saved.keys().any(|n| package.files.contains_key(n)), EDITED);
    Ok(saved)
}

pub(super) fn inspect(editor: Editor, base: &Path, package: &Package) -> Result<Site> {
    let base = local::location(base)?;
    let mut pins = local::lock_directory(&base)?;
    let mut active = false;
    let mut config = String::new();
    let parts: &[&str] = match editor {
        Editor::Blender => {
            pins.extend(
                local::lock_directory(&base.join("config"))
                    .context("Open this Blender version once, save preferences and close it.")?,
            );
            &["extensions", "user_default", "agent_scene_bridge"]
        }
        Editor::Godot => {
            let (handle, bytes) = read(&base.join("project.godot"), 2 * 1024 * 1024)?;
            let raw = std::str::from_utf8(&bytes)?;
            ensure!(
                regex::Regex::new(r"(?m)^config_version\s*=\s*5\s*$")?.is_match(raw),
                "Choose a Godot 4 project."
            );
            active = raw
                .replace('\\', "/")
                .to_lowercase()
                .contains("addons/agent_scene/plugin.cfg");
            config = hash(bytes);
            pins.push(handle);
            &["addons", "agent_scene"]
        }
    };
    let mut target = base.clone();
    let mut first_missing = None;
    for part in parts {
        target.push(part);
        if first_missing.is_none() {
            if absent(&target)? {
                first_missing = Some(target.clone());
            } else {
                pins.extend(local::lock_directory(&target)?);
            }
        }
    }
    let files = if first_missing.is_none() {
        capture(&target, editor, package, &mut pins)?
    } else {
        BTreeMap::new()
    };
    let state = if first_missing.is_some() {
        State::Absent
    } else if package.files.keys().all(|name| files.contains_key(name)) {
        State::Ready
    } else {
        State::Incomplete
    };
    let mut ids = pins
        .iter()
        .map(identity::object_key)
        .collect::<Result<Vec<_>>>()?;
    // Directory enumeration order can vary between planning and confirmation.
    ids.sort_unstable();
    let digests = files
        .iter()
        .map(|(name, bytes)| (name, hash(bytes)))
        .collect::<BTreeMap<_, _>>();
    let revision = hash(serde_json::to_vec(&(
        &target,
        &first_missing,
        config,
        ids,
        digests,
    ))?);
    Ok(Site {
        base,
        target,
        first_missing,
        state,
        active,
        revision,
        files,
        _pins: pins,
    })
}

fn publish(staged: &Path, dest: &Path) -> Result<()> {
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    // SAFETY: both native paths are NUL-terminated. MoveFileW has no replace flag.
    ensure!(
        unsafe { MoveFileW(wide(staged).as_ptr(), wide(dest).as_ptr()) } != 0,
        "Could not publish the new editor files. Existing paths were preserved."
    );
    Ok(())
}

fn write_copy(dir: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    let _dir = local::lock_directory(dir)?;
    if files.keys().any(|key| key.starts_with("__pycache__/")) {
        fs::create_dir(dir.join("__pycache__"))?;
    }
    for (name, bytes) in files {
        let path = dir.join(name);
        let _pin = local::lock_directory(path.parent().context(EDITED)?)?;
        let mut file = File::options().create_new(true).write(true).open(&path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        ensure!(read(&path, 1024 * 1024)?.1 == *bytes, EDITED);
    }
    Ok(())
}

pub(super) fn install(
    editor: Editor,
    site: &Site,
    package: &Package,
    backup: Option<&Path>,
    check: &dyn Fn() -> Result<()>,
) -> Result<()> {
    ensure!(
        !site.active,
        "Disable Agent Scene in Godot and close the editor before making changes."
    );
    ensure!(
        site.state != State::Ready,
        "This editor add-on is already installed."
    );
    let verify = || -> Result<()> {
        check()?;
        ensure!(
            inspect(editor, &site.base, package)?.revision == site.revision,
            STALE
        );
        Ok(())
    };
    verify()?;
    if let Some(first) = &site.first_missing {
        let stage = tempfile::Builder::new()
            .prefix(".harness-editor-")
            .tempdir_in(first.parent().context(EDITED)?)?;
        let mut dest = stage.path().to_path_buf();
        for part in site.target.strip_prefix(first)?.components() {
            dest.push(part);
            fs::create_dir(&dest)?;
        }
        write_copy(&dest, &package.files)?;
        verify()?;
        publish(stage.path(), first)?;
        let _ = stage.keep();
    } else {
        let backup = backup.context("Choose a separate backup folder before repair.")?;
        let parent = backup.parent().context(EDITED)?;
        ensure!(
            !crate::projects::overlaps(&site.base, backup),
            "Keep the recovery copy outside the editor project or profile."
        );
        let _backup = local::lock_directory(parent)?;
        verify()?;
        fs::create_dir(backup)?;
        write_copy(backup, &site.files)?;
        verify()?;
        let mut expected = site.files.clone();
        for (name, data) in &package.files {
            if expected.contains_key(name) {
                continue;
            }
            let mut stage = tempfile::NamedTempFile::new_in(site.target.parent().context(EDITED)?)?;
            stage.write_all(data)?;
            stage.as_file().sync_all()?;
            check()?;
            let current = inspect(editor, &site.base, package)?;
            ensure!(current.files == expected && !current.active, STALE);
            stage
                .persist_noclobber(site.target.join(name))
                .map_err(|_| {
                    anyhow::anyhow!(
                        "Repair interrupted. Keep the backup and inspect the add-on again."
                    )
                })?;
            expected.insert(name.clone(), data.clone());
        }
    }
    ensure!(
        inspect(editor, &site.base, package)?.state == State::Ready,
        "Recheck editor files before enabling the add-on."
    );
    Ok(())
}
