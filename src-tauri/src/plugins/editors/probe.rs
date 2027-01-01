//! Run a known bridge copy with a clean scratch profile. User projects,
//! settings, installed bytecode and inherited provider keys stay out.
use super::*;
use std::{io::Write, process::Command};

// Steam and portable installations can place ._sc_ next to Godot to redirect
// editor data. Copy just the pinned engine into scratch, without those files.
fn godot_copy(exe: &EditorExe, root: &Path) -> Result<(PathBuf, File)> {
    use sha2::{Digest, Sha256};
    let dest = root.join("godot.exe");
    let (mut source, stamp) = crate::codex::inventory::identify(&exe.path).context(STALE)?;
    ensure!(
        exe.stamp == hash(serde_json::to_vec(&stamp)?)
            && source.metadata()?.len() <= 512 * 1024 * 1024,
        STALE
    );
    let mut output = File::create_new(&dest)?;
    let mut digest = Sha256::new();
    let mut chunk = [0u8; 65536];
    loop {
        let n = source.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        digest.update(&chunk[..n]);
        output.write_all(&chunk[..n])?;
    }
    output.sync_all()?;
    drop(output);
    let (mut pin, _) = crate::codex::inventory::identify(&dest).context(STALE)?;
    let mut verified = Sha256::new();
    ensure!(
        std::io::copy(&mut pin, &mut verified)? == source.metadata()?.len()
            && digest.finalize() == verified.finalize(),
        STALE
    );
    Ok((dest, pin))
}

pub(super) fn run(
    editor: Editor,
    exe: &EditorExe,
    package: &Package,
    excluded: &[PathBuf],
    check: &dyn Fn() -> Result<()>,
) -> Result<()> {
    check()?;
    let temp = local::location(&std::env::temp_dir())?;
    let _temp = local::lock_directory(&temp)?;
    ensure!(
        !excluded.iter().any(|p| crate::projects::overlaps(&temp, p)
            && temp.components().count() >= p.components().count()),
        "Choose a local temporary directory outside your projects and managed profile."
    );
    let scratch = tempfile::Builder::new()
        .prefix("editor-check-")
        .tempdir_in(&temp)?;
    let root = local::location(scratch.path())?;
    let _pins = local::lock_directory(&root)?;
    let folder = root.join(match editor {
        Editor::Blender => "agent_scene_bridge",
        Editor::Godot => "addons/agent_scene",
    });
    fs::create_dir_all(&folder)?;
    let _folder = local::lock_directory(&folder)?;
    for (name, bytes) in &package.files {
        fs::write(folder.join(name), bytes)?;
    }
    let windows = crate::process::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Windows)?;
    let copy = if editor == Editor::Godot {
        Some(godot_copy(exe, &root)?)
    } else {
        None
    };
    let mut cmd = Command::new(copy.as_ref().map_or(&exe.path, |v| &v.0));
    cmd.current_dir(&root)
        .env_clear()
        .env("SystemRoot", &windows)
        .env("WINDIR", &windows)
        .env(
            "PATH",
            std::env::join_paths([windows.join("System32"), windows])?,
        )
        .env("PYTHONDONTWRITEBYTECODE", "1");
    for key in [
        "HOME",
        "TMP",
        "TEMP",
        "TMPDIR",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "BLENDER_USER_RESOURCES",
        "BLENDER_USER_CONFIG",
        "BLENDER_USER_SCRIPTS",
        "BLENDER_USER_DATAFILES",
        "BLENDER_USER_CACHE",
        "BLENDER_USER_EXTENSIONS",
    ] {
        cmd.env(key, &root);
    }
    let mut pins = Vec::new();
    let mut stage = |name: &str, bytes: &[u8]| -> Result<()> {
        let path = root.join(name);
        fs::write(&path, bytes)?;
        let (handle, data) = read(&path, 64 * 1024)?;
        ensure!(data == bytes, STALE);
        pins.push(handle);
        Ok(())
    };
    match editor {
        Editor::Blender => {
            stage("check.py", include_bytes!("check.py"))?;
            cmd.args([
                "--background",
                "--factory-startup",
                "--disable-autoexec",
                "--offline-mode",
                "--threads",
                "1",
                "--python-exit-code",
                "19",
                "--python",
            ])
            .arg(root.join("check.py"));
        }
        Editor::Godot => {
            stage("check.gd", include_bytes!("check.gd"))?;
            stage(
                "project.godot",
                b"config_version=5\n[application]\nconfig/name=\"Bridge check\"\n",
            )?;
            cmd.args(["--headless", "--path"])
                .arg(&root)
                .args(["--script", "res://check.gd"]);
        }
    }
    for (name, bytes) in &package.files {
        let (handle, checked) = read(&folder.join(name), 524288)?;
        ensure!(&checked == bytes, STALE);
        pins.push(handle);
    }
    let proof = root.join("bridge-check.txt");
    ensure!(absent(&proof)?, STALE);
    let result = crate::process::completed_while(&mut cmd, &[], 45, check);
    check()?;
    let (status, _, _) = result.map_err(|_| {
        anyhow::anyhow!("The editor check was cancelled, unavailable or timed out.")
    })?;
    ensure!(
        status.success()
            && read(&proof, 64)
                .is_ok_and(|(_, v)| v == format!("{}-bridge-ok", editor.id()).as_bytes()),
        "The temporary editor session did not verify the bridge. Check the editor installation and version."
    );
    Ok(())
}
