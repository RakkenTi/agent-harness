//! Blender needs writable session and extension directories even in background
//! mode. Give tool subprocesses disposable paths under the existing checkout.
//! Do not change Codex home, sandbox roots, the system temp path or user preferences.
use super::*;
mod check;
use std::io::{Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::process::Command;
use tempfile::{Builder, TempDir};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub(super) struct Scratch {
    // Deny renames while tools run. Fields drop in order so TempDir can then
    // remove our attempt directory, even when launching the worker failed.
    _held: fs::File,
    _dir: TempDir,
    env: Vec<(&'static str, String)>,
}

// Blender creates session subfolders and saves through temporary files. A
// successful empty-file create alone misses failures later in that sequence.
fn probe(path: &Path) -> Result<()> {
    fs::create_dir(path)?;
    let session = Builder::new().prefix("check-").tempdir_in(path)?;
    let mut file = tempfile::NamedTempFile::new_in(session.path())?;
    file.write_all(b"media")?;
    let saved = session.path().join("saved.tmp");
    drop(file.persist_noclobber(&saved)?);
    let mut bytes = [0; 5];
    fs::File::open(&saved)?.read_exact(&mut bytes)?;
    ensure!(&bytes == b"media", "Media scratch readback failed.");
    fs::remove_file(saved)?;
    session.close()?;
    Ok(())
}

impl Scratch {
    pub(super) fn create(root: &Path) -> Result<Self> {
        // Pin the checkout spelling once, including any Windows short names
        // or virtualized temp paths, before constructing child environments.
        let root = root
            .canonicalize()
            .context("Cannot resolve the assigned media checkout.")?;
        let dir = Builder::new()
            .prefix(".harness-media-")
            .tempdir_in(&root)
            .context("Cannot create temporary media storage in this checkout. Check folder access and free space before retrying.")?;
        let held = fs::File::options()
            // An attributes-only handle does not participate in delete sharing.
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(dir.path())
            .context(
                "Cannot keep the media scratch folder open. Check for a conflicting file lock.",
            )?;
        let metadata = held.metadata()?;
        ensure!(
            metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Media scratch was redirected. Use a fresh local checkout."
        );
        let mut env = Vec::new();
        for (key, child) in [
            ("TEMP", "tmp"),
            ("BLENDER_USER_RESOURCES", "blender"),
            ("BLENDER_USER_CONFIG", "blender/config"),
            ("BLENDER_USER_EXTENSIONS", "blender/extensions"),
            ("BLENDER_USER_SCRIPTS", "blender/scripts"),
            ("BLENDER_USER_DATAFILES", "blender/datafiles"),
            ("BLENDER_USER_CACHE", "cache"),
        ] {
            let path = dir.path().join(child);
            probe(&path).with_context(|| format!(
                "The host cannot save and reopen temporary media files under {key}. Check free space, write access and file locks in the checkout before retrying."
            ))?;
            let value = process::display(&path).replace('/', "\\");
            env.push((key, value.clone()));
            if key == "TEMP" {
                env.push(("TMP", value.clone()));
                env.push(("TMPDIR", value));
            }
        }
        Ok(Self {
            _held: held,
            _dir: dir,
            env,
        })
    }
    pub(super) fn configure(&self, cmd: &mut Command) {
        // JSON quoting of Windows filenames also produces TOML basic strings.
        let fields = self
            .env
            .iter()
            .map(|(key, value)| format!("{key}={}", json!(value)))
            .collect::<Vec<_>>()
            .join(",");
        cmd.arg("-c")
            .arg(format!("shell_environment_policy.set={{{fields}}}"));
        for (key, value) in &self.env {
            if key.starts_with("BLENDER_") {
                cmd.env(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probe_leaves_no_files_and_refuses_preexisting_paths() -> Result<()> {
        let checkout = tempfile::tempdir()?;
        let path = checkout.path().join("extensions");
        probe(&path)?;
        assert_eq!(fs::read_dir(&path)?.count(), 0);
        let preserved = path.join("saved.tmp");
        fs::write(&preserved, b"keep this file")?;
        assert!(probe(&path).is_err());
        assert!(probe(&preserved).is_err());
        assert_eq!(fs::read(&preserved)?, b"keep this file");
        let Err(error) = Scratch::create(&preserved) else {
            panic!("scratch directory created under a file");
        };
        assert!(error.to_string().contains("free space"));
        assert!(!error.to_string().contains("saved.tmp"));
        Ok(())
    }

    #[test]
    fn scoped_and_disposable_even_after_an_error() -> Result<()> {
        let d = Builder::new().prefix("media fixture ").tempdir()?;
        let saved = d.path().join("work.py");
        fs::write(&saved, b"preserve")?;
        let before = env::var_os("TEMP");
        let scratch = Scratch::create(d.path())?;
        let other = Scratch::create(d.path())?;
        let mut cmd = Command::new("codex");
        scratch.configure(&mut cmd);
        let args = cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect::<Vec<_>>();
        assert_eq!(args.len(), 2);
        assert!(args[1].starts_with("shell_environment_policy.set={TEMP="));
        assert!(args[1].contains("BLENDER_USER_EXTENSIONS="));
        assert!(!args[1].contains("sandbox_workspace_write"));
        let tmp = scratch._dir.path().join("tmp");
        for key in ["TEMP", "TMP", "TMPDIR"] {
            assert!(scratch.env.contains(&(key, process::display(&tmp))));
        }
        assert!(
            cmd.get_envs()
                .all(|(key, _)| key.to_string_lossy().starts_with("BLENDER_"))
        );
        for (_, value) in &scratch.env {
            let p = Path::new(value);
            assert!(p.is_dir() && p.canonicalize()?.starts_with(d.path().canonicalize()?));
        }
        let child = scratch._dir.path().to_owned();
        assert_ne!(child, other._dir.path());
        assert!(fs::rename(&child, d.path().join("replaced")).is_err());
        fs::write(child.join("tmp/frame.tmp"), b"test")?;
        drop(scratch);
        assert!(!child.exists());
        assert!(other._dir.path().exists());
        assert_eq!(env::var_os("TEMP"), before);
        assert_eq!(fs::read(&saved)?, b"preserve");
        Ok(())
    }

    #[test]
    #[ignore = "opt-in local background render with an installed Blender"]
    fn blender_smoke() -> Result<()> {
        let exe = env::var_os("HARNESS_FIXTURE_BLENDER").context("Select Blender")?;
        let d = Builder::new().prefix("media # {literal} ").tempdir()?;
        let scratch = Scratch::create(d.path())?;
        let mut cmd = process::hidden(exe);
        cmd.current_dir(d.path());
        for (key, value) in &scratch.env {
            cmd.env(key, value);
        }
        let code = r#"
import bpy, os, pathlib
p = pathlib.Path
tmp = p(os.environ['TEMP']).resolve()
assert p(bpy.app.tempdir).resolve().is_relative_to(tmp), (tmp, bpy.app.tempdir)
assert p(bpy.utils.user_resource('CONFIG')).resolve().is_relative_to(p.cwd().resolve())
s=bpy.context.scene
s.render.engine='CYCLES'
s.cycles.device='CPU'
s.cycles.samples=1
s.cycles.use_denoising=False
s.render.resolution_x=s.render.resolution_y=16
s.render.resolution_percentage=100
assert 'FINISHED' in bpy.ops.render.render(write_still=False)
bpy.data.images['Render Result'].save_render(str(p.cwd()/'test.png'),scene=s)
print('MEDIA_FIXTURE_OK')
"#;
        cmd.args([
            "--background",
            "--factory-startup",
            "--disable-autoexec",
            "--threads",
            "1",
            "--python-exit-code",
            "7",
            "--python-expr",
            code,
        ]);
        let log = process::probe_output(&mut cmd, 45)?;
        ensure!(
            log.contains("MEDIA_FIXTURE_OK")
                && !log.contains("Access is denied")
                && !log.contains("Could not generate a temp")
                && !log.contains("Traceback"),
            "Unexpected Blender diagnostic: {log}"
        );
        drop(scratch);
        let output = d.path().join("test.png");
        assert_eq!(image::image_dimensions(&output)?, (16, 16));
        assert_eq!(fs::read_dir(d.path())?.count(), 1);
        Ok(())
    }
}
