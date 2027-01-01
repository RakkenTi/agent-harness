//! Verify the reviewed add-on archive. Only a separately approved probe may
//! run a known system editor, and only against a disposable sample scene.
use super::*;
use anyhow::Context;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::PathBuf,
};

#[path = "../../../../plugins/editors/archive.rs"]
mod archive;

#[derive(Clone, Copy)]
enum Editor {
    Blender,
    Godot,
}
fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub(super) fn check_archive(name: &str, kit: &Kit<'_>) -> Result<()> {
    load_archive(name, kit).map(drop)
}

fn load_archive(name: &str, kit: &Kit<'_>) -> Result<archive::Package> {
    let (editor, path, prefix) = match name {
        "blender" => (Editor::Blender, "blender-live/agent_scene_bridge.zip", ""),
        "godot" => (
            Editor::Godot,
            "godot-live/agent_scene.zip",
            "addons/agent_scene/",
        ),
        _ => anyhow::bail!("Unknown editor"),
    };
    let file = |name: &str| {
        kit.files
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, data)| *data)
            .context("Missing editor package")
    };
    let manifest: Value = serde_json::from_slice(file("contents.json")?)?;
    let bundle = archive::load(editor, file(path)?)?;
    ensure!(manifest["files"][path] == bundle.digest);
    let expected = manifest["editorFiles"][path]
        .as_object()
        .context("Missing member inventory")?;
    ensure!(expected.len() == bundle.files.len());
    for (name, bytes) in &bundle.files {
        ensure!(
            expected
                .get(&format!("{prefix}{name}"))
                .and_then(Value::as_str)
                == Some(hash(bytes).as_str())
        );
    }
    Ok(bundle)
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Program {
    pub(super) path: PathBuf,
    identity: (u64, u64, u64, i64, i64),
}
fn trusted(path: &Path) -> Option<Program> {
    if !path.is_absolute() || path.canonicalize().ok()? != path {
        return None;
    }
    let file = path.symlink_metadata().ok()?;
    if !file.is_file() || file.mode() & 0o111 == 0 || file.len() == 0 {
        return None;
    }
    for owner in path.ancestors() {
        let m = owner.symlink_metadata().ok()?;
        if m.uid() != 0 || m.mode() & 0o022 != 0 {
            return None;
        }
    }
    Some(Program {
        path: path.into(),
        identity: (
            file.dev(),
            file.ino(),
            file.len(),
            file.ctime(),
            file.ctime_nsec(),
        ),
    })
}
pub(super) fn discover(name: &str) -> Option<Program> {
    let paths: &[&str] = match name {
        #[cfg(target_os = "macos")]
        "blender" => &["/Applications/Blender.app/Contents/MacOS/Blender"],
        #[cfg(target_os = "macos")]
        "godot" => &["/Applications/Godot.app/Contents/MacOS/Godot"],
        #[cfg(target_os = "linux")]
        "blender" => &["/usr/bin/blender"],
        #[cfg(target_os = "linux")]
        "godot" => &["/usr/bin/godot4", "/usr/bin/godot"],
        _ => return None,
    };
    paths.iter().find_map(|p| trusted(Path::new(p)))
}

fn command(
    editor: &str,
    program: &Program,
    root: &Path,
    package: &archive::Package,
) -> Result<Command> {
    let folder = match editor {
        "blender" => root.join("agent_scene_bridge"),
        "godot" => root.join("addons/agent_scene"),
        _ => anyhow::bail!("Unknown editor"),
    };
    fs::create_dir_all(&folder)?;
    for (name, bytes) in &package.files {
        // archive::load accepted exactly the fixed member filenames.
        fs::write(folder.join(name), bytes)?;
    }
    let mut cmd = Command::new(&program.path);
    cmd.current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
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
        "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR",
        "BLENDER_USER_RESOURCES",
        "BLENDER_USER_CONFIG",
        "BLENDER_USER_SCRIPTS",
        "BLENDER_USER_DATAFILES",
        "BLENDER_USER_CACHE",
        "BLENDER_USER_EXTENSIONS",
    ] {
        cmd.env(key, root);
    }
    if editor == "blender" {
        fs::write(
            root.join("check.py"),
            include_bytes!("../../../../plugins/editors/check.py"),
        )?;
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
    } else {
        fs::write(
            root.join("check.gd"),
            include_bytes!("../../../../plugins/editors/check.gd"),
        )?;
        fs::write(
            root.join("project.godot"),
            b"config_version=5\n[application]\nconfig/name=\"Bridge check\"\n",
        )?;
        cmd.args(["--headless", "--path"])
            .arg(root)
            .args(["--script", "res://check.gd"]);
    }
    Ok(cmd)
}

fn proof(root: &Path, name: &str) -> Result<()> {
    let file = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join("bridge-check.txt"))?;
    let m = file.metadata()?;
    ensure!(m.is_file() && m.nlink() == 1 && m.len() <= 64);
    let mut bytes = Vec::new();
    file.take(65).read_to_end(&mut bytes)?;
    ensure!(bytes == format!("{name}-bridge-ok").as_bytes());
    Ok(())
}

pub(super) fn probe(
    program: &Program,
    name: &str,
    kit: &Kit<'_>,
    profile: &Path,
    recheck: impl Fn() -> Result<()>,
) -> Result<()> {
    let package = load_archive(name, kit)?;
    let temp = tempfile::Builder::new()
        .prefix("editor-check-")
        .tempdir_in(profile)?;
    let root = temp.path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    let mut cmd = command(name, program, root, &package)?;
    ensure!(
        matches!(root.join("bridge-check.txt").symlink_metadata(),Err(e)if e.kind()==std::io::ErrorKind::NotFound)
    );
    recheck()?;
    ensure!(discover(name).as_ref() == Some(program));
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            ensure!(status.success());
            break;
        }
        if start.elapsed() >= Duration::from_secs(45) || recheck().is_err() {
            // SAFETY: the unreaped child leads its own process group. Never
            // address the user's existing editor or its process group.
            if let Ok(pid) = i32::try_from(child.id())
                && pid > 1
            {
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Editor verification interrupted");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    recheck()?;
    proof(root, name)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probe_uses_an_empty_profile_and_exact_evidence_without_launching() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
        let executable = root.join("untrusted");
        fs::write(&executable, b"test only")?;
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))?;
        assert!(trusted(&executable).is_none());
        let program = Program {
            path: executable,
            identity: (0, 0, 0, 0, 0),
        };
        let package = archive::Package {
            digest: String::new(),
            files: BTreeMap::new(),
        };
        for name in ["godot", "blender"] {
            let cmd = command(name, &program, root, &package)?;
            assert_eq!(cmd.get_current_dir(), Some(root));
            assert!(
                cmd.get_envs()
                    .any(|(k, v)| k == "HOME" && v == Some(root.as_os_str()))
            );
            assert!(
                !cmd.get_envs()
                    .any(|(k, _)| k == "DISPLAY" || k == "PYTHONPATH")
            );
            let flag = if name == "godot" {
                "--headless"
            } else {
                "--offline-mode"
            };
            assert!(cmd.get_args().any(|arg| arg == flag));
        }
        let marker = root.join("bridge-check.txt");
        assert!(proof(root, "godot").is_err());
        fs::write(&marker, b"godot-bridge-ok")?;
        proof(root, "godot")?;
        assert!(proof(root, "blender").is_err());
        std::fs::hard_link(&marker, root.join("other"))?;
        assert!(proof(root, "godot").is_err());
        Ok(())
    }
}
