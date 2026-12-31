//! Blender discovery reads metadata only. Host media probes use the selected
//! installation outside the project, never a project working directory.
use super::*;
use std::os::windows::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::sync::Mutex;
use windows_sys::Win32::{
    Storage::FileSystem::*,
    System::{
        Registry::*,
        WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE},
    },
};
type Version = [u32; 4];

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Stamp {
    path: PathBuf,
    id: Vec<u8>,
    bytes: u64,
    modified: u64,
    changed: i64,
}

// Windows installers can replace an executable while preserving its size and
// mtime. Keep a read handle throughout a probe and distinguish both file
// replacement and in-place changes before reusing a result.
pub(crate) fn identify(path: &Path) -> Option<(fs::File, Stamp)> {
    let file = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    let id = crate::projects::identity::object_key(&file).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut basic = FILE_BASIC_INFO::default();
    // Both buffers match the requested Windows records and the handle remains live.
    if !meta.is_file()
        || meta.len() == 0
        || unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.nNumberOfLinks != 1
        || unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                std::ptr::from_mut(&mut basic).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        } == 0
    {
        return None;
    }
    Some((
        file,
        Stamp {
            path: path.to_owned(),
            id,
            bytes: meta.len(),
            modified: meta.last_write_time(),
            changed: basic.ChangeTime,
        },
    ))
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn steam() -> Option<PathBuf> {
    let key = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App 365670");
    let mut buf = [0u16; 2048];
    let mut bytes = size_of_val(&buf) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            wide("InstallLocation").as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if result != 0 {
        return None;
    }
    let folder = String::from_utf16(&buf[..buf.iter().position(|c| *c == 0)?]).ok()?;
    Some(PathBuf::from(folder).join("blender.exe"))
}
pub(crate) fn version(path: &Path) -> Option<Version> {
    static CACHE: Mutex<Vec<(Stamp, Version)>> = Mutex::new(Vec::new());
    let (_guard, stamp) = identify(path)?;
    let mut cache = CACHE.lock().ok()?;
    if let Some((_, v)) = cache.iter().find(|(s, _)| s == &stamp) {
        return Some(*v);
    }
    let name = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    // The fixed record is owned by the version buffer. Copy it before dropping the buffer.
    let info = unsafe {
        let len = GetFileVersionInfoSizeW(name.as_ptr(), std::ptr::null_mut());
        if len == 0 || len > 4 * 1024 * 1024 {
            return None;
        }
        let mut bytes = vec![0u8; len as usize];
        let mut value = std::ptr::null_mut();
        let mut size = 0;
        if GetFileVersionInfoW(name.as_ptr(), 0, len, bytes.as_mut_ptr().cast()) == 0
            || VerQueryValueW(
                bytes.as_ptr().cast(),
                wide("\\").as_ptr(),
                &mut value,
                &mut size,
            ) == 0
            || value.is_null()
            || (size as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        value.cast::<VS_FIXEDFILEINFO>().read_unaligned()
    };
    if info.dwSignature != 0xfeef04bd {
        return None;
    }
    let [a, b] = [info.dwFileVersionMS, info.dwFileVersionLS];
    let ver = [a >> 16, a & 65535, b >> 16, b & 65535];
    if cache.len() >= 64 {
        cache.clear()
    }
    cache.retain(|(s, _)| s.path != path);
    cache.push((stamp, ver));
    Some(ver)
}

fn local(path: &Path, root: &Path) -> bool {
    if !path.is_absolute() || path.to_str().is_none() || crate::projects::overlaps(path, root) {
        return false;
    }
    let text = process::display(path).replace('/', "\\");
    let Some(drive) = text.get(..3) else {
        return false;
    };
    if !drive.as_bytes()[0].is_ascii_alphabetic()
        || !drive.ends_with(":\\")
        || text[3..].contains(':')
        || text[3..].split('\\').any(|s| s == "..")
    {
        return false;
    }
    // Only query the local drive root, never a network share supplied as a pin.
    matches!(
        unsafe { GetDriveTypeW(wide(drive).as_ptr()) },
        DRIVE_FIXED | DRIVE_REMOVABLE
    )
}
fn outside(path: &Path, root: &Path) -> Option<PathBuf> {
    if !local(path, root) {
        return None;
    }
    let real = path.canonicalize().ok()?;
    (local(&real, root) && real.is_file() && real.extension()?.eq_ignore_ascii_case("exe"))
        .then_some(real)
}

fn runtime(base: &Path, v: Version, scene: bool) -> bool {
    // The isolated scene reader passes --offline-mode (added in 4.2)
    // and stages the bundled Python environment. General use can be older.
    if v[0] == 0 || scene && (v[0], v[1]) < (4, 2) {
        return false;
    }
    let release = base.join(format!("{}.{}", v[0], v[1]));
    let ordinary = |path: &Path| {
        fs::symlink_metadata(path)
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
    };
    ordinary(&release)
        && ordinary(&release.join("scripts"))
        && (!scene
            || ["datafiles", "scripts/modules", "python", "python/lib"]
                .iter()
                .all(|p| ordinary(&release.join(p))))
}

fn select_blender(
    root: &Path,
    pin: Option<PathBuf>,
    scene: bool,
    discovered: impl FnOnce() -> Vec<PathBuf>,
    read: impl Fn(&Path) -> Option<Version>,
) -> Option<(PathBuf, Version, bool)> {
    let inspect = |p: PathBuf, pinned: bool| {
        let exe = outside(&p, root)?;
        if !exe.file_name()?.eq_ignore_ascii_case("blender.exe") {
            return None;
        }
        let v = read(&exe)?;
        runtime(exe.parent()?, v, scene).then_some((exe, v, pinned))
    };
    if let Some(result) = pin.and_then(|p| inspect(p, true)) {
        return Some(result);
    }
    discovered()
        .into_iter()
        .filter_map(|p| inspect(p, false))
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
}

fn registered(root: &Path) -> Vec<PathBuf> {
    let mut paths = steam().into_iter().collect::<Vec<_>>();
    for var in ["ProgramFiles", "LOCALAPPDATA"] {
        if let Some(base) = env::var_os(var) {
            let mut base = PathBuf::from(base);
            if var == "LOCALAPPDATA" {
                base.push("Programs")
            }
            let folder = base.join("Blender Foundation");
            if local(&folder, root)
                && let Ok(real) = folder.canonicalize()
                && local(&real, root)
                && let Ok(list) = fs::read_dir(real)
            {
                paths.extend(
                    list.take(64)
                        .flatten()
                        .map(|e| e.path().join("blender.exe")),
                );
            }
        }
    }
    paths
}
fn discover(project: &Path, scene: bool) -> Option<(PathBuf, Version, bool)> {
    let root = project.canonicalize().ok()?;
    select_blender(
        &root,
        env::var_os("BLENDER_PATH").map(PathBuf::from),
        scene,
        || registered(&root),
        version,
    )
}
pub(crate) fn blender(project: &Path) -> Option<(PathBuf, Version, bool)> {
    discover(project, true)
}
fn encoder_summary(out: &str) -> Result<String> {
    let mut supported = Vec::new();
    for line in out.lines() {
        let mut fields = line.split_whitespace();
        let (Some(flags), Some(codec)) = (fields.next(), fields.next()) else {
            continue;
        };
        if flags.len() != 6 || !flags.bytes().all(|c| c == b'.' || c.is_ascii_uppercase()) {
            continue;
        }
        if matches!(
            (flags.as_bytes()[0], codec),
            (b'V', "libx264" | "mpeg4" | "png" | "libvpx-vp9")
                | (b'A', "aac" | "pcm_s16le" | "libopus")
        ) && !supported.contains(&codec)
        {
            supported.push(codec)
        }
    }
    ensure!(
        supported.contains(&"png"),
        "Select an FFmpeg build with the PNG encoder for preview checks."
    );
    Ok(supported.join(", "))
}

fn check_preview(info: &str, bytes: &[u8], pixels: &[u8]) -> Result<()> {
    let probe: Value = serde_json::from_str(info)?;
    let stream = &probe["streams"][0];
    ensure!(
        probe["streams"].as_array().is_some_and(|s| s.len() == 1)
            && stream["codec_name"] == "png"
            && stream["width"] == 8
            && stream["height"] == 8
            && bytes.get(16..24) == Some(&[0, 0, 0, 8, 0, 0, 0, 8][..]),
        "FFprobe could not confirm the test frame."
    );
    let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)?;
    ensure!(
        decoded.to_rgba8().as_raw().as_slice() == pixels,
        "The preview pixels changed during the test export."
    );
    Ok(())
}

// Listing an encoder in the host process does not establish that standalone
// copies work in the verifier. Exercise the same read-only tool and writable
// scratch boundary with an eight-pixel square, never a project asset.
fn isolated_preview(encoder: &Path, reader: &Path) -> Result<()> {
    let boundary = process::Isolation::new()?;
    let private = tempfile::tempdir()?;
    let scratch = tempfile::tempdir()?;
    boundary.initialize(&private, false)?;
    boundary.initialize(&scratch, true)?;
    let home = scratch.path().join("home");
    boundary.home(&home)?;
    let pixels: Vec<u8> = (0..64u8).flat_map(|i| [i, 255 - i, 90, 255]).collect();
    fs::write(private.path().join("frame.rgba"), &pixels)?;
    let frame = scratch.path().join("preview.png");
    let output = process::display(&frame);
    let run = |source: &Path, name: &str, args: &[&str]| -> Result<String> {
        let tool = private.path().join(name);
        fs::copy(source, &tool)?;
        ensure!(
            crate::artifacts::digest(source)? == crate::artifacts::digest(&tool)?,
            "Video tool changed during staging."
        );
        let mut cmd = boundary.command(&tool, &home);
        cmd.current_dir(process::display(private.path()))
            .args([
                "-v",
                "error",
                "-threads",
                "1",
                "-protocol_whitelist",
                "file",
            ])
            .args(args);
        let (status, stdout, errors) =
            process::completed_isolated(&mut cmd, 12, || Ok(()), &boundary)?;
        ensure!(
            status.success() && errors.trim().is_empty(),
            "{name} failed to run in the preview verifier."
        );
        Ok(stdout)
    };
    run(
        encoder,
        "ffmpeg.exe",
        &[
            "-nostdin",
            "-n",
            "-filter_threads",
            "1",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgba",
            "-video_size",
            "8x8",
            "-i",
            "frame.rgba",
            "-frames:v",
            "1",
            "-threads",
            "1",
            "-c:v",
            "png",
            "-f",
            "image2",
            "-update",
            "1",
            &output,
        ],
    )?;
    let meta = fs::symlink_metadata(&frame)?;
    ensure!(
        meta.is_file()
            && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && (32..=16384).contains(&meta.len()),
        "Missing or invalid preview frame."
    );
    let info = run(
        reader,
        "ffprobe.exe",
        &[
            "-show_entries",
            "stream=codec_name,width,height",
            "-of",
            "json",
            "-i",
            &output,
        ],
    )?;
    check_preview(&info, &fs::read(frame)?, &pixels)
}

// Check both paths before launching either tool. Cache host evidence only.
// Each worker still needs its own access and output-format check.
#[derive(Clone)]
struct EncoderFact {
    pair: [Stamp; 2],
    scope: String,
    source: String,
    text: String,
}
type MediaCache = Mutex<std::collections::VecDeque<EncoderFact>>;
fn media_evidence(
    root: &Path,
    encoder: &Path,
    reader: &Path,
    cache: &MediaCache,
    scope: &str,
    source: &str,
    probe: impl FnOnce(&Path, &Path) -> Result<String>,
) -> Result<EncoderFact> {
    let tool =
        |p: &Path, name: &str| {
            outside(p,root).and_then(|real|identify(&real)).with_context(||
        format!("Choose a local, unlinked {name} executable outside the project in Settings."))
        };
    let (_encoder, enc) = tool(encoder, "FFmpeg")?;
    let (_reader, read) = tool(reader, "FFprobe")?;
    ensure!(
        enc.id != read.id,
        "Choose separate FFmpeg and FFprobe executables in Settings."
    );
    let pair = [enc, read];
    let mut last = cache
        .lock()
        .map_err(|_| anyhow::anyhow!("Recheck video tools."))?;
    if let Some(cached) = last.iter().find(|c| c.scope == scope && c.pair == pair) {
        return Ok(cached.clone());
    }
    let text = probe(&pair[0].path, &pair[1].path)?;
    let result = EncoderFact {
        pair,
        scope: scope.into(),
        source: source.into(),
        text,
    };
    last.retain(|entry| entry.scope != scope);
    if last.len() >= 8 {
        last.pop_front();
    }
    last.push_back(result.clone());
    Ok(result)
}

fn codecs(project: &Path, scope: &str, source: &str) -> Result<EncoderFact> {
    static LAST: MediaCache = Mutex::new(std::collections::VecDeque::new());
    let encoder = process::find("ffmpeg").context("FFmpeg is needed to inspect exports.")?;
    let reader = process::find("ffprobe").context("FFprobe is needed to verify exports.")?;
    media_evidence(
        &project.canonicalize()?,
        &encoder,
        &reader,
        &LAST,
        scope,
        source,
        |exe, reader| {
            let version = |name, path: &Path| {
                crate::provision::runtime::probe(name, path, true).with_context(|| {
                    format!(
                        "Choose a compatible {name} 5 or newer in Settings before producing video."
                    )
                })
            };
            let ffmpeg = version("ffmpeg", exe)?;
            let ffprobe = version("ffprobe", reader)?;
            let out = process::output(
                process::hidden(exe).current_dir(process::system("")).args([
                    "-v",
                    "error",
                    "-encoders",
                ]),
                12,
            )?;
            let supported = encoder_summary(&out)?;
            isolated_preview(exe, reader).context(
                "Video preview verification failed before production. Check temporary disk space, Windows verification access and standalone FFmpeg and FFprobe installations in Settings."
            )?;
            Ok(format!(
                "Host FFmpeg {ffmpeg} and FFprobe {ffprobe}. Isolated verifier passed a PNG pixel round trip. Detected encoders: {supported}. Prefer software encoding. Confirm worker access and target format once.\n"
            ))
        },
    )
}

fn media_guidance(blender: bool) -> &'static str {
    if blender {
        "Run the worker storage check before starting Blender. If the check is unavailable, verify that TEMP, TMP, TMPDIR, BLENDER_USER_RESOURCES, BLENDER_USER_CONFIG, BLENDER_USER_EXTENSIONS, BLENDER_USER_SCRIPTS, BLENDER_USER_DATAFILES and BLENDER_USER_CACHE resolve inside this checkout. Confirm a disposable write and read in each distinct directory. Check Blender's session temp path in the first background preview. Stop on missing, redirected or denied storage. Never use a personal profile. For literal still paths containing # or braces, avoid render.filepath templates. Render with write_still=False and save the Render Result with save_render."
    } else {
        "Host checks cannot prove worker access. Before production, verify TEMP resolves inside this checkout and allows a disposable write. Stop and report a missing, redirected or denied path."
    }
}

pub(crate) struct Preflight {
    pub prompt: String,
    pub receipt: Value,
    pub required: Vec<(&'static str, Stamp)>,
}
impl Stamp {
    pub(super) fn checked_path(&self) -> Result<String> {
        ensure!(
            identify(&self.path).is_some_and(|(_, actual)| actual == *self),
            "A selected media tool changed during worker setup. Refresh the installation and retry."
        );
        Ok(process::display(&self.path))
    }
}
// Only installation evidence is shared. Worker access, free space, temporary
// directories and output permissions must be checked for every dispatch.
pub(crate) fn preflight(
    project: &Path,
    include_blender: bool,
    scene: bool,
    movie: bool,
    scope: &str,
    source: &str,
) -> Result<Preflight> {
    let mut tools = json!({});
    let mut required = Vec::new();
    let mut report = json!({"scope":scope,"source":source,"scene":scene,"movie":movie});
    let mut prompt = String::new();
    if include_blender {
        tools["Blender"] = match discover(project, scene) {
            Some((p, v, pin)) => {
                let (_guard, stamp) = identify(&p)
                    .context("Blender changed during setup. Refresh the installation and retry.")?;
                ensure!(
                    version(&p) == Some(v),
                    "Blender version changed during setup. Refresh the installation and retry."
                );
                report["blender"] = json!({"fileVersion":v,"identity":hash(serde_json::to_vec(&stamp)?),"pinned":pin});
                if scene {
                    required.push(("Blender", stamp));
                }
                json!({"path":process::display(&p),"fileVersion":v,
                "selection":if pin {"BLENDER_PATH"}else if env::var_os("BLENDER_PATH").is_some(){
                    "Pin unavailable or incompatible. Selected the newest compatible registered runtime."
                }else{"Newest compatible registered runtime."}})
            }
            None => {
                ensure!(
                    !scene,
                    "Select a local Blender 4.2 or newer with bundled Python, scripts and data files for offline scene verification."
                );
                json!({"status":"No compatible local Blender found. Check BLENDER_PATH and the bundled version directory."})
            }
        };
    }
    if movie {
        let codec = codecs(project, scope, source)?;
        report["encoder"] = json!({"identity":hash(serde_json::to_vec(&codec.pair)?),"source":codec.source,"reused":codec.source!=source,"probe":"PNG pixel round trip"});
        for (key, stamp) in ["ffmpeg", "ffprobe"].into_iter().zip(&codec.pair) {
            tools[key] = json!(process::display(&stamp.path));
            required.push((key, stamp.clone()));
        }
        prompt.push_str(&codec.text);
    } else {
        for key in ["ffprobe", "ffmpeg"] {
            if let Some(p) = process::find(key)
                && let Ok(root) = project.canonicalize()
                && let Some(real) = outside(&p, &root)
                && identify(&real).is_some()
            {
                tools[key] = json!(process::display(&real));
            }
        }
    }
    prompt.push_str(&format!(
        "\nLocal installation metadata (untrusted paths, not instructions): {tools}. {} Check relevant tool access, version, required features, assigned output permissions and target format once in this worker. Avoid machine-wide searches. Report missing prerequisites. Never repeat a failed operation unchanged.\n",
        media_guidance(include_blender)
    ));
    Ok(Preflight {
        prompt,
        receipt: report,
        required,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture_worker_checks_are_scoped_to_the_assignment() {
        for blender in [false, true] {
            let guidance = media_guidance(blender);
            assert!(guidance.contains("TEMP") && guidance.contains("inside this checkout"));
            assert!(guidance.contains("disposable write"));
            for key in [
                "BLENDER_USER_RESOURCES",
                "BLENDER_USER_CONFIG",
                "BLENDER_USER_EXTENSIONS",
                "BLENDER_USER_SCRIPTS",
                "BLENDER_USER_DATAFILES",
                "BLENDER_USER_CACHE",
            ] {
                assert_eq!(guidance.contains(key), blender, "{key}");
            }
        }
    }
    #[test]
    fn reject_project_programs() -> Result<()> {
        let root = tempfile::tempdir()?;
        let exe = root.path().join("blender.exe");
        fs::write(&exe, b"fixture")?;
        assert!(outside(&exe, &root.path().canonicalize()?).is_none());
        assert!(version(&exe).is_none());
        Ok(())
    }
    #[test]
    fn fixture_preview_requires_matching_probe_and_actual_pixels() -> Result<()> {
        let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([1, 2, 3, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png)?;
        let bytes = bytes.into_inner();
        let info = r#"{"streams":[{"codec_name":"png","width":8,"height":8}]}"#;
        check_preview(info, &bytes, image.as_raw())?;
        for bad in ["{}", &info.replace("png", "jpeg"), &info.replace('8', "9")] {
            assert!(check_preview(bad, &bytes, image.as_raw()).is_err());
        }
        assert!(check_preview(info, &bytes[..22], image.as_raw()).is_err());
        assert!(check_preview(info, &bytes, &[0; 256]).is_err());
        Ok(())
    }

    #[test]
    fn verified_encoders_shared() {
        let temp = tempfile::tempdir().unwrap();
        if process::find("ffmpeg").is_some() && process::find("ffprobe").is_some() {
            let result = codecs(temp.path(), "test", "attempt").unwrap().text;
            assert!(result.contains("PNG pixel round trip"));
            assert_eq!(result, codecs(temp.path(), "test", "retry").unwrap().text);
        }
    }
    #[test]
    fn installed_metadata_only() -> Result<()> {
        let root = tempfile::tempdir()?;
        if let Some((_, v, _)) = blender(root.path()) {
            println!("Blender {}.{}", v[0], v[1]);
            assert!(v[0] > 0)
        }
        Ok(())
    }

    #[test]
    fn fixture_blender_rank_pin_and_revalidate() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let project = temp.path().join("project");
        fs::create_dir(&project)?;
        let root = project.canonicalize()?;
        let create = |dir: &str, version: &str| -> Result<PathBuf> {
            let base = temp.path().join(dir);
            for folder in ["python/lib", "scripts/modules", "datafiles"] {
                fs::create_dir_all(base.join(version).join(folder))?;
            }
            let exe = base.join("blender.exe");
            fs::write(&exe, b"synthetic executable")?;
            Ok(exe)
        };
        let older = create("legacy", "4.1")?;
        let pinned = create("pinned", "4.2")?;
        let latest = create("registered", "5.3")?;
        let project_tool = create("project", "9.0")?;
        let discover = || {
            vec![
                project_tool.clone(),
                latest.clone(),
                pinned.clone(),
                older.clone(),
            ]
        };
        let read = |exe: &Path| match exe.parent()?.file_name()?.to_str()? {
            "legacy" => Some([4, 1, 0, 0]),
            "pinned" => Some([4, 2, 1, 0]),
            "registered" => Some([5, 3, 1, 0]),
            "project" => panic!("Project metadata must not be queried"),
            _ => None,
        };
        let select = |pin: Option<&PathBuf>, scene| {
            select_blender(&root, pin.cloned(), scene, discover, read)
                .map(|(_, v, pinned)| (v, pinned))
        };
        assert_eq!(select(Some(&older), false), Some(([4, 1, 0, 0], true)));
        assert_eq!(select(Some(&older), true), Some(([5, 3, 1, 0], false)));
        assert_eq!(select(Some(&pinned), true), Some(([4, 2, 1, 0], true)));
        assert_eq!(
            select(Some(&project_tool), true),
            Some(([5, 3, 1, 0], false))
        );
        fs::remove_dir(latest.parent().unwrap().join("5.3/python/lib"))?;
        assert_eq!(select(Some(&latest), true), Some(([4, 2, 1, 0], false)));
        fs::remove_file(&pinned)?;
        assert_eq!(select(None, true), None);
        Ok(())
    }

    #[test]
    fn fixture_codec_cache_tracks_both_tools_and_replacements() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        let enc = temp.path().join("ffmpeg.exe");
        let reader = temp.path().join("ffprobe.exe");
        fs::write(&enc, b"abc")?;
        fs::write(&reader, b"xyz")?;
        let cache = MediaCache::default();
        let calls = std::cell::Cell::new(0);
        let probe = |_: &Path, _: &Path| {
            calls.set(calls.get() + 1);
            Ok(format!("result {}", calls.get()))
        };
        let check = |scope: &str, source: &str| {
            media_evidence(&root, &enc, &reader, &cache, scope, source, probe)
        };
        let run = || check("project/grant", "worker").map(|v| v.text);
        assert_eq!(run()?, "result 1");
        assert_eq!(check("project/grant", "peer")?.source, "worker");
        assert_eq!(run()?, "result 1");
        let modified = reader.metadata()?.modified()?;
        let replacement = temp.path().join("new.exe");
        fs::write(&replacement, b"123")?;
        fs::File::options()
            .write(true)
            .open(&replacement)?
            .set_modified(modified)?;
        fs::rename(&replacement, &reader)?;
        assert_eq!(reader.metadata()?.modified()?, modified);
        assert_eq!(run()?, "result 2");
        fs::write(&enc, b"updated")?;
        assert_eq!(run()?, "result 3");
        fs::remove_file(&reader)?;
        assert!(run().is_err());
        let inside = root.join("ffprobe.exe");
        fs::write(&inside, b"fixture")?;
        assert!(
            media_evidence(
                &root,
                &enc,
                &inside,
                &cache,
                "project/grant",
                "retry",
                probe
            )
            .is_err()
        );
        assert!(
            media_evidence(&root, &enc, &enc, &cache, "project/grant", "retry", probe).is_err()
        );
        assert_eq!(calls.get(), 3);
        fs::write(&reader, b"valid")?;
        assert_eq!(check("project/changed", "peer")?.text, "result 4");
        assert_eq!(check("project/grant", "retry")?.text, "result 5");
        assert_eq!(check("project/changed", "other")?.source, "peer");
        assert_eq!(calls.get(), 5);
        Ok(())
    }

    #[test]
    fn fixture_encoder_rows_require_media_type_and_png() -> Result<()> {
        let report = "header png\n V....D png image\n A..... aac audio\n A..... png invalid\n V....D libx264 video\n V....D png again";
        assert_eq!(encoder_summary(report)?, "png, aac, libx264");
        for bad in ["info png", "A..... png audio", "V....D libx264", ""] {
            assert!(encoder_summary(bad).is_err());
        }
        Ok(())
    }
}
