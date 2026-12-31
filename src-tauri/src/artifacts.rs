use crate::{
    Harness,
    policy::{Operation, Policy},
    process, projects, secrets,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub fn digest(path: &Path) -> Result<String> {
    let mut stream = fs::File::open(path)?;
    let mut sh = Sha256::new();
    std::io::copy(&mut stream, &mut sh)?;
    Ok(format!("{:x}", sh.finalize()))
}
pub fn mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "avi" => "video/x-msvideo",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "pdf" => "application/pdf",
        "docx" => "application/docx",
        "odt" => "application/odt",
        "pptx" => "application/pptx",
        "xlsx" => "application/xlsx",
        _ => "text/plain",
    }
}
pub fn media_info(path: &Path) -> Result<Value> {
    recording_info(path, mime(path), process::find("ffprobe"))
}

// Imports may already be renamed to an extensionless private copy. Use the
// selected type and its signature together, never playlist auto-detection.
pub(crate) fn recording_format(header: &[u8; 12], kind: &str) -> Result<&'static str> {
    let riff = matches!(&header[..4], b"RIFF" | b"RF64" | b"RIFX" | b"BW64");
    Ok(match kind {
        "audio/wav" if riff && &header[8..] == b"WAVE" => "wav",
        "audio/ogg" if header.starts_with(b"OggS") => "ogg",
        "audio/mpeg"
            if header.starts_with(b"ID3") || (header[0] == 255 && header[1] & 0xe0 == 0xe0) =>
        {
            "mp3"
        }
        "audio/flac" if header.starts_with(b"fLaC") || header.starts_with(b"ID3") => "flac",
        "audio/mp4" | "video/mp4" | "video/quicktime"
            if matches!(
                &header[4..8],
                b"ftyp" | b"wide" | b"moov" | b"mdat" | b"free" | b"skip" | b"pnot"
            ) =>
        {
            "mov"
        }
        "video/x-msvideo" if riff && &header[8..] == b"AVI " => "avi",
        "video/webm" | "video/x-matroska" if header.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) => {
            "matroska"
        }
        _ => bail!(
            "Select a standalone recording in the indicated format. Playlists and file lists cannot be previewed."
        ),
    })
}

fn recording_info(path: &Path, kind: &str, reader: Option<PathBuf>) -> Result<Value> {
    let mut selected = fs::File::open(path)?;
    let mut header = [0; 12];
    selected
        .read_exact(&mut header)
        .context("Select a complete standalone recording.")?;
    let format = recording_format(&header, kind)?;
    let tool = reader.context("Install FFprobe to inspect recordings.")?;
    let boundary = process::Isolation::new()?;
    let private = tempfile::tempdir()?;
    boundary.initialize(&private, false)?;
    let executable = private.path().join("ffprobe.exe");
    fs::copy(&tool, &executable)?;
    ensure!(
        digest(&executable)? == digest(&tool)?,
        "The standalone FFprobe tool changed during preparation."
    );
    // Copy from the same open file that supplied the signature. Neither the
    // original filename nor the rest of its directory is given to FFprobe.
    let mut input = fs::File::create_new(private.path().join("input"))?;
    input.write_all(&header)?;
    std::io::copy(&mut selected, &mut input)?;
    drop(input);
    let scratch = tempfile::tempdir()?;
    boundary.initialize(&scratch, true)?;
    let home = scratch.path().join("home");
    boundary.home(&home)?;
    let mut cmd = boundary.command(&executable, &home);
    cmd.current_dir(process::display(private.path()));
    cmd.args(["-v", "error", "-protocol_whitelist", "file", "-f", format]);
    if format == "mov" {
        cmd.args(["-enable_drefs", "0", "-use_absolute_path", "0"]);
    }
    cmd.args(["-show_entries","stream=codec_name,codec_type,width,height,duration,avg_frame_rate,nb_frames,sample_rate,channels:format=duration,size","-of","json","-i","input"]);
    let (status, output, _) = process::completed_isolated(&mut cmd, 25, || Ok(()), &boundary)?;
    ensure!(
        status.success(),
        "Cannot inspect this standalone recording ({status}). Check the format and standalone FFprobe installation."
    );
    let result: Value = serde_json::from_str(&output)?;
    let expected = if kind.starts_with("audio/") {
        "audio"
    } else {
        "video"
    };
    ensure!(
        result["streams"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["codec_type"] == expected)),
        "No matching stream in the selected recording."
    );
    Ok(result)
}
fn office(path: &Path) -> Result<String> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
    let mut text = String::new();
    let tags = regex::Regex::new("<[^>]+>")?;
    for i in 0..zip.len().min(300) {
        let part = zip.by_index(i)?;
        if !matches!(
            part.name(),
            "word/document.xml" | "content.xml" | "xl/sharedStrings.xml"
        ) && !part.name().starts_with("ppt/slides/slide")
        {
            continue;
        }
        let mut xml = String::new();
        part.take(2 * 1024 * 1024).read_to_string(&mut xml)?;
        for word in tags.replace_all(&xml, " ").split_whitespace() {
            text.push_str(word);
            text.push(' ');
            if text.len() > 64000 {
                break;
            }
        }
        if text.len() > 64000 {
            break;
        }
    }
    ensure!(
        !text.trim().is_empty(),
        "This document has no readable text. Export it as text or PDF."
    );
    Ok(secrets::redact(&text))
}
pub(crate) fn extract(path: &Path, kind: &str) -> Result<String> {
    if kind.starts_with("image/") {
        let reader = image::ImageReader::open(path)?.with_guessed_format()?;
        let (w, h) = reader.into_dimensions()?;
        ensure!(
            w as u64 * h as u64 <= 100_000_000,
            "Image exceeds the preview limit"
        );
        Ok(format!("Image · {w} × {h}"))
    } else if kind.starts_with("video/") || kind.starts_with("audio/") {
        Ok(format!(
            "Stream metadata only. No playback or audiovisual verdict.\n{}",
            serde_json::to_string_pretty(&recording_info(path, kind, process::find("ffprobe"))?)?
        ))
    } else if kind == "application/pdf" {
        let exe = process::find("pdftotext")
            .context("Install pdftotext or attach an exported text copy.")?;
        let private = tempfile::tempdir()?;
        let boundary = process::Isolation::new()?;
        boundary.initialize(&private, true)?;
        let copy = private.path().join("reference.pdf");
        std::fs::copy(path, &copy)?;
        let bin = tempfile::tempdir()?;
        boundary.initialize(&bin, false)?;
        let reader = bin.path().join("pdftotext.exe");
        fs::copy(&exe, &reader)?;
        ensure!(
            digest(&reader)? == digest(&exe)?,
            "The standalone PDF reader changed during preparation."
        );
        let home = private.path().join("home");
        boundary.home(&home)?;
        let mut cmd = boundary.command(&reader, &home);
        cmd.current_dir(process::display(private.path()));
        cmd.args(["-enc", "UTF-8", "-l", "60", "reference.pdf", "-"]);
        let (status, text, _) = process::completed_isolated(&mut cmd, 25, || Ok(()), &boundary)?;
        ensure!(
            status.success() && !text.trim().is_empty(),
            "Cannot extract text ({status}). Choose a standalone PDF reader or attach a text export."
        );
        Ok(secrets::redact(&text).chars().take(64000).collect())
    } else if kind.starts_with("application/") {
        office(path)
    } else {
        projects::contents(path, "", false, "")
    }
}
/// File selection, reading a stream and displaying it can span separate
/// requests. Keep the original folder open and reject results if permission
/// changed during the operation, even if reading was subsequently re-enabled.
pub(crate) struct FileAccess {
    project: Value,
    _folder: fs::File,
}

impl FileAccess {
    pub(crate) fn open(h: &Harness, id: &str) -> Result<Self> {
        let project = h.require(id, Operation::Read, true)?;
        let folder = projects::identity::pin(&project)?;
        Ok(Self {
            project,
            _folder: folder,
        })
    }

    pub(crate) fn check(&self, tx: &Tx) -> Result<()> {
        let current = tx.get("projects", s(&self.project, "id"))?;
        Policy::load(tx, &current, None)?.require(Operation::Read, true)?;
        ensure!(
            current["permission"] == self.project["permission"]
                && current["folderId"] == self.project["folderId"],
            "File access changed. Review permissions and choose the item again."
        );
        Ok(())
    }

    pub(crate) fn export(&self, h: &Harness, item: &Value, destination: &Path) -> Result<()> {
        h.write(|tx| self.check(tx))?;
        let project = s(&self.project, "id");
        ensure!(item["project"] == project, "Switch to the source project.");
        let source = h.object(project, s(item, "id"))?;
        let parent = destination.parent().context("Select a destination file.")?;
        let canonical = parent.canonicalize()?;
        ensure!(
            !canonical.starts_with(h.profile()),
            "Choose a folder outside the managed profile."
        );
        let mut temp = NamedTempFile::new_in(&canonical)?;
        std::io::copy(&mut fs::File::open(&source)?, &mut temp)?;
        temp.as_file().sync_all()?;
        ensure!(
            digest(temp.path())? == item["digest"],
            "Copy verification failed."
        );
        // Publish only the verified copy, in the permission check's transaction.
        h.write(|tx| {
            self.check(tx)?;
            let latest = tx.get("artifacts", s(item, "id"))?;
            ensure!(
                latest["project"] == project
                    && latest["digest"] == item["digest"]
                    && !yes(&latest, "expired"),
                "The original is no longer available."
            );
            ensure!(
                parent.canonicalize()? == canonical,
                "The destination changed. Choose the folder again."
            );
            let target = canonical.join(destination.file_name().context("Select a filename.")?);
            temp.persist_noclobber(target)
                .map_err(|e| anyhow::anyhow!("Choose a new filename. {e}"))?;
            Ok(())
        })
    }
}

impl Harness {
    pub fn import(&self, project: &str, path: &Path) -> Result<Value> {
        let access = FileAccess::open(self, project)?;
        let absolute = path.canonicalize()?;
        let check = |tx: &Tx| {
            access.check(tx)?;
            projects::attachment_source(tx, project, &absolute)
        };
        self.write(check)?;
        let meta = fs::symlink_metadata(path)?;
        ensure!(
            meta.file_attributes() & 0x400 == 0 && !secrets::private(&absolute.to_string_lossy()),
            "Private files and indirect paths cannot be attached."
        );
        let label = path
            .file_name()
            .context("Choose a file or folder.")?
            .to_string_lossy();
        if meta.is_dir() {
            let body = projects::tree(&absolute)
                .flatten()
                .skip(1)
                .take(1000)
                .filter_map(|v| {
                    v.path()
                        .strip_prefix(&absolute)
                        .ok()
                        .map(|p| p.display().to_string())
                })
                .collect::<Vec<_>>()
                .join("\n");
            self.write(check)?;
            return self.store_file(
                project,
                &format!("{label} · file list.txt"),
                body.as_bytes(),
            );
        }
        ensure!(meta.is_file(), "Select a regular file.");
        self.write(check)?;
        self.store_file(project, &label, fs::File::open(&absolute)?)
    }
    pub fn store_file(&self, project: &str, name: &str, mut bytes: impl Read) -> Result<Value> {
        let access = FileAccess::open(self, project)?;
        projects::validate_relative(name)?;
        ensure!(
            !name.contains(['\\', '/']) && name.len() <= 512,
            "Invalid attachment name."
        );
        let folder = self.storage_path(project, "cache", 0)?;
        let mut tmp = NamedTempFile::new_in(&folder)?;
        let kind = mime(Path::new(name));
        if kind == "text/plain" {
            let mut raw = Vec::new();
            bytes.take(32 * 1024 * 1024 + 1).read_to_end(&mut raw)?;
            ensure!(
                raw.len() <= 32 * 1024 * 1024,
                "Attach a log excerpt up to 32 MB."
            );
            let invalid = "Select a text file in UTF-8 or UTF-16 with a byte order mark.";
            let text = match raw.as_slice() {
                [0xff, 0xfe, body @ ..] | [0xfe, 0xff, body @ ..] => {
                    ensure!(body.len() % 2 == 0, "{invalid}");
                    let decode = if raw[0] == 0xff {
                        u16::from_le_bytes
                    } else {
                        u16::from_be_bytes
                    };
                    char::decode_utf16(body.chunks_exact(2).map(|p| decode([p[0], p[1]])))
                        .collect::<Result<String, _>>()
                        .context(invalid)?
                }
                _ => String::from_utf8(raw).context(invalid)?,
            };
            ensure!(!text.contains('\0'), "{invalid}");
            ensure!(
                text.len() <= 32 * 1024 * 1024,
                "Attach a log excerpt up to 32 MB."
            );
            tmp.write_all(secrets::redact(&text).as_bytes())?;
        } else {
            std::io::copy(&mut bytes, &mut tmp)?;
        }
        tmp.as_file().sync_all()?;
        self.write(|tx| access.check(tx))?;
        let needs: &[&str] = if kind.starts_with("video/") || kind.starts_with("audio/") {
            &["ffprobe"]
        } else if kind == "application/pdf" {
            &["pdftotext"]
        } else {
            &[]
        };
        let _scope = self.tool_scope(project, None, needs)?;
        let preview = extract(tmp.path(), kind)?;
        self.write(|tx| access.check(tx))?;
        if kind.starts_with("application/") {
            // A redacted preview cannot sanitize the original archive, embedded
            // objects or document metadata. History retains only the excerpt.
            let mut excerpt = NamedTempFile::new_in(&folder)?;
            excerpt.write_all(preview.as_bytes())?;
            excerpt.as_file().sync_all()?;
            drop(tmp);
            return self.retain_file(
                project,
                "history",
                &format!("{name} · extracted text.txt"),
                excerpt.path(),
                false,
                &preview,
            );
        }
        self.retain_file(project, "history", name, tmp.path(), false, &preview)
    }
    pub fn object(&self, project: &str, key: &str) -> Result<PathBuf> {
        let access = FileAccess::open(self, project)?;
        let (record, path) = self.write(|tx| {
            Ok((
                tx.get("artifacts", key)?,
                crate::storage::object_path(tx, self.profile(), project, key)?,
            ))
        })?;
        ensure!(
            path.canonicalize()? == path && digest(&path)? == record["digest"],
            "Attachment changed. Add a fresh copy."
        );
        self.write(|tx| access.check(tx))?;
        Ok(path)
    }
    pub fn data_url(&self, project: &str, chip: &Value) -> Result<String> {
        let access = FileAccess::open(self, project)?;
        ensure!(
            chip["project"].is_null() || chip["project"] == project,
            "Choose a file from this project."
        );
        let key = s(chip, "id");
        let (path, kind, expected) = match s(chip, "type") {
            "file" => {
                let file = projects::within(Path::new(s(&access.project, "root")), key, true)?;
                let kind = mime(&file);
                (file, kind, None)
            }
            "attachment" => self.write(|tx| {
                access.check(tx)?;
                let row = tx.get("artifacts", key)?;
                let path = crate::storage::object_path(tx, self.profile(), project, key)?;
                ensure!(path.canonicalize()? == path, "The attachment path changed.");
                Ok((
                    path,
                    mime(Path::new(s(&row, "label"))),
                    Some(row["digest"].clone()),
                ))
            })?,
            _ => bail!("Choose a media file."),
        };
        ensure!(
            kind.starts_with("image/") || kind.starts_with("video/") || kind.starts_with("audio/"),
            "No inline preview for this format."
        );
        const LIMIT: usize = 48 * 1024 * 1024;
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(LIMIT as u64)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() < LIMIT,
            "Use the external viewer for media over 48 MB."
        );
        let actual = hash(&bytes);
        ensure!(
            expected.as_ref().is_none_or(|digest| digest == &actual)
                && (chip["digest"].is_null() || chip["digest"] == actual),
            "The media changed since this preview. Select it again to see the new version."
        );
        let result = format!("data:{kind};base64,{}", STANDARD.encode(&bytes));
        self.write(|tx| access.check(tx))?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recordings_require_a_standalone_format_and_available_probe() -> Result<()> {
        for (kind, header, format) in [
            ("video/mp4", *b"....ftypisom", "mov"),
            ("video/quicktime", *b"....wide....", "mov"),
            ("video/webm", *b"\x1a\x45\xdf\xa3........", "matroska"),
            ("video/x-msvideo", *b"RIFF....AVI ", "avi"),
            ("audio/wav", *b"RIFF....WAVE", "wav"),
            ("audio/ogg", *b"OggS........", "ogg"),
            ("audio/mpeg", *b"ID3.........", "mp3"),
            ("audio/flac", *b"fLaC........", "flac"),
            ("audio/mp4", *b"....ftypM4A ", "mov"),
        ] {
            assert_eq!(recording_format(&header, kind)?, format);
            assert!(recording_format(b"#EXTM3U.....", kind).is_err());
        }
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("selected");
        fs::write(&path, b"RIFF....WAVE")?;
        assert!(
            recording_info(&path, "audio/wav", None)
                .unwrap_err()
                .to_string()
                .contains("Install FFprobe")
        );
        Ok(())
    }

    #[test]
    fn save_dialog_rechecks_permission_and_cannot_replace_a_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let h = Harness::open(&temp.path().join("profile"))?;
        let p = h.snapshot()?["projects"][0]["id"].clone();
        let project = p.as_str().unwrap();
        let item = h.store_file(project, "example.txt", "verified".as_bytes())?;
        let access = FileAccess::open(&h, project)?;
        let path = temp.path().join("copy.txt");
        access.export(&h, &item, &path)?;
        assert_eq!(fs::read_to_string(&path)?, "verified");
        fs::write(&path, "personal edit")?;
        assert!(access.export(&h, &item, &path).is_err());
        assert_eq!(fs::read_to_string(&path)?, "personal edit");
        assert!(
            access
                .export(&h, &item, &h.profile().join("copy.txt"))
                .is_err()
        );
        h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"review","branch":"one","expected":0,
            "action":{"kind":"configure","target":"global","key":"denied","value":["read"],"version":0}
        }))?)?;
        let late = temp.path().join("after.txt");
        assert!(access.export(&h, &item, &late).is_err());
        assert!(!late.exists());
        Ok(())
    }
}
