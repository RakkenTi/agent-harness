//! Explicit export of unfinished media. Never integrate, run or mark these files verified.
use crate::{
    Harness,
    integration::{self, WorkerTree},
    plan, projects, secrets, storage,
    store::*,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Seek},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    GetFileInformationByHandle,
};

pub(crate) fn asset(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "blend"
            | "glb"
            | "gltf"
            | "fbx"
            | "obj"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "exr"
            | "gif"
            | "wav"
            | "ogg"
            | "mp3"
            | "flac"
            | "mp4"
            | "mov"
            | "webm"
            | "mkv"
            | "avi"
    )
}

fn scope(tx: &Tx, profile: &Path, project: &str, key: &str) -> Result<(WorkerTree, bool)> {
    let p = tx.get("projects", project)?;
    let t = tx.get("tasks", key)?;
    let r = tx.get("runs", s(&t, "run"))?;
    ensure!(
        t["project"] == project
            && r["project"] == project
            && t["chat"] == r["chat"]
            && t["role"] == "implementer"
            && yes(&r, "editing")
            && p["permission"] == r["permission"],
        "Check the original assignment and project permissions."
    );
    plan::require_worker(tx, &p, &r, &t)?;
    let w: WorkerTree =
        serde_json::from_value(t["worktree"].clone()).context("No retained workspace.")?;
    ensure!(
        w.base.repo == Path::new(s(&p, "root"))
            && w.paths == plan::paths(&t)
            && json!(w.path) == t["tree"]
            && w.path == w.folder.join("tree")
            && storage::known_workspace(tx, profile, project, &w.path)?,
        "The original worker folder is unavailable."
    );
    let stopped = matches!(
        s(&t, "status"),
        "paused" | "blocked" | "cancelled" | "interrupted" | "completed"
    ) && !tx.0.query_row(
        "SELECT EXISTS(SELECT 1 FROM leases WHERE owner=?)",
        [key],
        |r| r.get::<_, bool>(0),
    )?;
    Ok((w, stopped))
}

fn owned(w: &WorkerTree, name: &str) -> bool {
    projects::validate_relative(name).is_ok()
        && !secrets::confidential_file(name)
        && w.paths.iter().any(|p| integration::matches_path(p, name))
}

impl Harness {
    pub(crate) fn worker_files(&self, project: &str, key: &str) -> Result<Value> {
        let (w, stopped) = self.write(|tx| scope(tx, self.profile(), project, key))?;
        let mut files = Vec::new();
        for name in integration::changes(&w.path)? {
            if !owned(&w, &name) {
                continue;
            }
            if let Ok(path) = projects::within(&w.path, &name, true)
                && let Ok(meta) = path.metadata()
                && meta.is_file()
            {
                files.push(json!({"path":name,"bytes":meta.len(),"recover":stopped && meta.len()>0 && asset(&name)}));
            }
        }
        self.write(|tx| {
            let (current, still) = scope(tx, self.profile(), project, key)?;
            ensure!(
                current.path == w.path && still == stopped && current.paths == w.paths,
                "Worker changed. Refresh files."
            );
            Ok(json!({"files":files,"stopped":stopped}))
        })
    }

    pub(crate) fn preview_media(&self, project: &str, key: &str, name: &str) -> Result<Value> {
        let check = |tx: &Tx| {
            let (w, stopped) = scope(tx, self.profile(), project, key)?;
            ensure!(
                stopped && asset(name) && owned(&w, name),
                "Choose stopped, owned media."
            );
            Ok(w)
        };
        let w = self.write(check)?;
        let mime = crate::artifacts::mime(Path::new(name));
        ensure!(
            mime.starts_with("image/") || mime.starts_with("audio/") || mime.starts_with("video/"),
            "No passive preview for this format."
        );
        let (mut source, _pins) = retained(&w, name, 12 * 1024 * 1024)?;
        let mut data = Vec::new();
        source.read_to_end(&mut data)?;
        if mime.starts_with("image/") {
            let reader =
                image::ImageReader::new(std::io::Cursor::new(&data)).with_guessed_format()?;
            ensure!(
                reader.format().is_some_and(|f| f.to_mime_type() == mime),
                "Image signature mismatch."
            );
            let (width, height) = reader.into_dimensions()?;
            ensure!(
                u64::from(width) * u64::from(height) <= 16_000_000,
                "Preview exceeds 16 megapixels."
            );
        } else {
            let header = data
                .get(..12)
                .context("Incomplete recording.")?
                .try_into()?;
            crate::artifacts::recording_format(header, mime)?;
        }
        let url = format!("data:{mime};base64,{}", STANDARD.encode(data));
        self.write(|tx| {
            ensure!(check(tx)?.path == w.path, "Worker changed. Refresh files.");
            Ok(Value::String(url))
        })
    }

    pub(crate) fn recover_media(
        &self,
        project: &str,
        key: &str,
        name: &str,
        directory: &Path,
    ) -> Result<String> {
        let dir = projects::canonical_root(directory)?;
        let _pin = projects::identity::identify(&dir)?;
        let check = |tx: &Tx| -> Result<WorkerTree> {
            let (w, stopped) = scope(tx, self.profile(), project, key)?;
            ensure!(
                stopped && asset(name) && owned(&w, name),
                "Choose a retained media file on a stopped worker."
            );
            storage::independent(tx, &dir)?;
            ensure!(
                !projects::overlaps(self.profile(), &dir)
                    && !tx.list("projects")?.iter().any(|p| projects::overlaps(
                        Path::new(s(p, "root")),
                        &dir
                    ) && dir.components().count()
                        >= Path::new(s(p, "root")).components().count()),
                "Save unverified copies outside registered projects and Harness storage."
            );
            Ok(w)
        };
        let w = self.write(check)?;
        let (mut source, _pins) = retained(&w, name, u64::MAX)?;
        let path = projects::within(&w.path, name, true)?;
        let dest = projects::within(
            &dir,
            &format!(
                "Unverified-{}-{}",
                &id()[..8],
                path.file_name().unwrap().to_string_lossy()
            ),
            false,
        )?;
        let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
        let bytes = std::io::copy(&mut source, &mut temp)?;
        temp.as_file().sync_all()?;
        ensure!(
            bytes == source.metadata()?.len()
                && crate::artifacts::digest(temp.path())? == crate::artifacts::digest(&path)?,
            "Copy did not match retained media."
        );
        self.write(|tx| {
            ensure!(check(tx)?.path == w.path, "Worker changed. Refresh files.");
            temp.persist_noclobber(&dest)?;
            Ok(crate::process::display(&dest))
        })
    }
}

fn retained(w: &WorkerTree, name: &str, max_bytes: u64) -> Result<(File, Vec<(File, String)>)> {
    ensure!(
        integration::changes(&w.path)?.iter().any(|p| p == name),
        "File no longer appears in the worker changes."
    );
    let path = projects::within(&w.path, name, true)?;
    let mut pins = Vec::new();
    for folder in path
        .ancestors()
        .skip(1)
        .take_while(|p| p.starts_with(&w.path))
    {
        pins.push(projects::identity::identify(folder)?);
    }
    let mut source = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)?;
    projects::identity::object_key(&source)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // source is a live file handle and info is a writable Windows file information buffer.
    ensure!(
        unsafe { GetFileInformationByHandle(source.as_raw_handle(), &mut info) } != 0
            && info.nNumberOfLinks == 1
            && source.metadata()?.is_file()
            && source.metadata()?.len() > 0,
        "Choose a nonempty, unlinked regular file."
    );
    ensure!(
        source.metadata()?.len() <= max_bytes,
        "Preview limit is 12 MiB."
    );
    secrets::inspect(&mut source)?;
    source.rewind()?;
    Ok((source, pins))
}

#[test]
fn recover_only_owned_stopped_media_to_a_new_external_copy() -> Result<()> {
    use std::fs;
    let d = tempfile::tempdir()?;
    let h = Harness::open(&d.path().join("profile"))?;
    let root = d.path().join("Project");
    let out = d.path().join("Backup");
    fs::create_dir(&root)?;
    fs::create_dir(&out)?;
    let p = h.write(|tx| projects::add(tx, root.to_str().unwrap(), h.profile()))?;
    let project = p.as_str().unwrap();
    h.set_trust(project, 1, true)?;
    integration::ensure_edit_base(&root)?;
    let w = integration::isolate(
        &root,
        &h.profile().join("worktrees"),
        "audio",
        &integration::baseline(&root)?,
        &["clip.wav".into(), "helper.py".into()],
    )?;
    fs::write(w.path.join("clip.wav"), "tiny synthetic partial")?;
    fs::write(w.path.join("helper.py"), "script")?;
    fs::write(w.path.join("outside.png"), "another assignment")?;
    let update = |state: &str| {
        h.write(|tx|{
        let p=tx.get("projects",project)?;
        tx.put("runs",&json!({"id":"run","project":project,"chat":"q","permission":p["permission"],"editing":true,"status":state}))?;
        tx.put("tasks",&json!({"id":"audio","project":project,"chat":"q","run":"run","status":state,"role":"implementer","worktree":w,"tree":w.path,"paths":w.paths}))
    })
    };
    update("working")?;
    let files = h.worker_files(project, "audio")?;
    assert_eq!(files["files"].as_array().unwrap().len(), 2);
    assert_eq!(files["files"][0]["recover"], false);
    let save = |path: &str, dir: &Path| h.recover_media(project, "audio", path, dir);
    assert!(save("clip.wav", &out).is_err());
    let preview = |name: &str| h.preview_media(project, "audio", name);
    assert!(preview("clip.wav").is_err());
    update("cancelled")?;
    assert!(preview("clip.wav").is_err());
    assert!(preview("helper.py").is_err());
    assert!(preview("outside.png").is_err());
    assert!(save("outside.png", &out).is_err());
    assert!(save("helper.py", &out).is_err());
    assert!(save("../clip.wav", &out).is_err());
    assert!(save("clip.wav", &root).is_err());
    let file = save("clip.wav", &out)?;
    assert_eq!(fs::read_to_string(file)?, "tiny synthetic partial");
    assert!(!root.join("clip.wav").exists());
    File::create(w.path.join("clip.wav"))?.set_len(12 * 1024 * 1024 + 1)?;
    assert!(
        preview("clip.wav")
            .unwrap_err()
            .to_string()
            .contains("12 MiB")
    );
    fs::write(w.path.join("clip.wav"), b"RIFF1234WAVEdata")?;
    assert!(
        preview("clip.wav")?
            .as_str()
            .unwrap()
            .starts_with("data:audio/wav;base64,")
    );
    fs::hard_link(w.path.join("clip.wav"), out.join("link.wav"))?;
    assert!(preview("clip.wav").is_err());
    assert!(save("clip.wav", &out).is_err());
    fs::remove_file(out.join("link.wav"))?;
    h.set_trust(project, 2, false)?;
    assert!(preview("clip.wav").is_err());
    assert!(h.worker_files(project, "audio").is_err());
    assert!(save("clip.wav", &out).is_err());
    Ok(())
}
