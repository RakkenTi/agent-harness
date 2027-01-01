//! Viewport captures are transient. A video handoff may name only the current
//! user's official Studio capture vault and the file for the reported recording.
use super::mcp::{Client, content};
use crate::{feed::local, process};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    io::{Cursor, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData;

pub(super) struct Capture {
    pub token: String,
    pub name: &'static str,
    bytes: Vec<u8>,
    mime: &'static str,
    expires: Instant,
}

impl Capture {
    pub fn view(&self) -> Value {
        json!({"ticket":self.token,"mime":self.mime,"data":STANDARD.encode(&self.bytes),"size":self.bytes.len()})
    }
    pub fn bytes(&self, token: &str) -> Result<&[u8]> {
        ensure!(
            token == self.token && Instant::now() < self.expires,
            "Capture expired. Record a new one."
        );
        Ok(&self.bytes)
    }
    fn new(name: &'static str, mime: &'static str, bytes: Vec<u8>) -> Self {
        Self {
            token: uuid::Uuid::new_v4().to_string(),
            name,
            bytes,
            mime,
            expires: Instant::now() + Duration::from_secs(600),
        }
    }
}

fn still(reply: &Value) -> Result<Capture> {
    let frame = reply["content"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["type"] == "image"))
        .context("No inline viewport image returned. Update Studio.")?;
    let raw = frame["data"]
        .as_str()
        .filter(|v| v.len() <= 12 * 1024 * 1024)
        .context("Screenshot exceeds 9 MiB.")?;
    let bytes = STANDARD.decode(raw)?;
    let reader = image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
    let (name, mime) = match reader.format() {
        Some(image::ImageFormat::Png) => ("studio-viewport.png", "image/png"),
        Some(image::ImageFormat::Jpeg) => ("studio-viewport.jpg", "image/jpeg"),
        _ => bail!("Unexpected Studio image format."),
    };
    let (w, h) = reader.into_dimensions()?;
    ensure!(
        w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 24_000_000 && frame["mimeType"] == mime,
        "Invalid or oversized viewport capture."
    );
    Ok(Capture::new(name, mime, bytes))
}

fn approved_target(root: &Path, meta: &Value) -> Result<(PathBuf, String)> {
    let track = meta["recording_id"]
        .as_str()
        .context("Missing Studio recording identifier.")?;
    ensure!(
        meta["status"] == "completed"
            && (8..=80).contains(&track.len())
            && track
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
        "Studio did not finish the recording."
    );
    let path = Path::new(
        meta["artifacts"]["video"]
            .as_str()
            .context("Missing Studio video.")?,
    );
    let parent = path.parent().context("Missing recording folder.")?;
    let guid = parent
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid recording folder.")?;
    let expected = root.join(guid);
    let file = format!("{track}.mp4");
    ensure!(
        guid.len() == 36
            && uuid::Uuid::parse_str(guid).is_ok()
            && expected
                .join(&file)
                .as_os_str()
                .eq_ignore_ascii_case(path.as_os_str()),
        "The recording must be a new MP4 within Studio's own capture folder."
    );
    Ok((expected, file))
}

fn video(meta: &Value, started: std::time::SystemTime) -> Result<Capture> {
    let root = process::known_folder(&FOLDERID_LocalAppData)?
        .join("Roblox")
        .join("tmp-capture-storage")
        .join("mcp");
    let (dir, file) = approved_target(&root, meta)?;
    let f = local::open(&dir, &file)
        .map_err(|_| anyhow::anyhow!("Studio removed or locked this recording. Try again."))?;
    let info = f.metadata()?;
    const MAX: u64 = 24 * 1024 * 1024;
    ensure!(
        info.created()? + Duration::from_secs(2) >= started && info.len() <= MAX,
        "Studio returned an older recording or one larger than 24 MiB. Try a shorter clip."
    );
    let mut bytes = Vec::new();
    f.take(MAX + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == info.len() && bytes.get(4..8) == Some(b"ftyp"),
        "Invalid Studio video."
    );
    Ok(Capture::new("studio-playtest.mp4", "video/mp4", bytes))
}

pub(super) fn capture(
    client: &mut Client,
    id: &str,
    model: &str,
    seconds: u64,
    valid: impl Fn() -> Result<()>,
) -> Result<Capture> {
    if seconds == 0 {
        ensure!(
            matches!(model, "Edit" | "Client"),
            "Capture the Edit or Client viewport."
        );
        valid()?;
        let name = format!(
            "ScreenCapture_{}",
            uuid::Uuid::new_v4().as_u128() % 1_000_000
        );
        let result = client.call(
            "screen_capture",
            id,
            json!({"capture_id":name,"datamodel_type":model}),
        )?;
        valid()?;
        return still(&result);
    }
    ensure!(
        model == "Client" && (1..=8).contains(&seconds),
        "Record 1 to 8 seconds of a running client."
    );
    valid()?;
    let started = std::time::SystemTime::now();
    client.call("video_capture",id,json!({"is_start":true,"datamodel_type":"Client"}))
        .map_err(|_|anyhow::anyhow!("Studio could not start recording. Check Play mode and free space on the Studio drive."))?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut check = Ok(());
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
        check = valid();
        if check.is_err() {
            break;
        }
    }
    // End only the recording we started, even if a permission changed.
    let response = client
        .call(
            "video_capture",
            id,
            json!({"is_start":false,"datamodel_type":"Client"}),
        )
        .map_err(|_| {
            anyhow::anyhow!(
                "Could not confirm recording stopped. Check Studio before closing this session."
            )
        })?;
    check?;
    valid()?;
    video(&content(&response, 16384)?, started)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_handoffs_never_follow_an_arbitrary_path() {
        let root = Path::new(r"C:\Studio\captures");
        let folder = root.join(uuid::Uuid::new_v4().to_string());
        let mut v = json!({"recording_id":"mcp-123456789012","status":"completed","artifacts":{"video":folder.join("mcp-123456789012.mp4")}});
        assert!(approved_target(root, &v).is_ok());
        for p in [
            root.join("mcp-123456789012.mp4"),
            folder.join("other.mp4"),
            folder.join(r"..\mcp-123456789012.mp4"),
            PathBuf::from(r"\\remote\file.mp4"),
        ] {
            v["artifacts"]["video"] = json!(p);
            assert!(approved_target(root, &v).is_err());
        }
        assert!(
            still(&json!({"content":[{"type":"resource_link","uri":"file:///temp.mp4"}]})).is_err()
        );
    }
}
