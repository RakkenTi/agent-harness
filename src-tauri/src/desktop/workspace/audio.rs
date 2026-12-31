//! Optional audio exchange. Only an explicit local cue is forwarded to the
//! approved companion. Its own native prompts control account and spend consent.
use super::{Harness, Reply, State, UNAVAILABLE, ensure_current, ipc, prepare};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    process::Stdio,
    sync::Mutex,
};

static OPEN: Mutex<()> = Mutex::new(());
const LIMIT: u64 = 45 * 1024 * 1024;
const UNSURE: &str = "No verified reply. Check the chosen take folder and account history before starting another request.";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cue {
    text: String,
    voice: Option<String>,
    seconds: Option<f64>,
}

impl Cue {
    fn request(&self, id: &str) -> Result<Vec<u8>> {
        ensure!(
            !self.text.trim().is_empty()
                && !self.text.chars().any(|ch| ch.is_control() && ch != '\n')
                && crate::secrets::redact(&self.text) == self.text,
            "Review the cue for sensitive values and control characters."
        );
        let len = self.text.encode_utf16().count();
        match (&self.voice, self.seconds) {
            (None, Some(sec)) => ensure!(
                (0.5..=30.).contains(&sec) && (sec * 10.).fract() == 0. && len <= 450,
                "Use 0.5 to 30 seconds and up to 450 characters."
            ),
            (Some(name), None) => ensure!(
                (1..=96).contains(&name.len())
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                    && crate::secrets::redact(name) == *name
                    && len <= 4000,
                "Check the voice ID and text length."
            ),
            _ => anyhow::bail!("Choose a voice or an effect duration."),
        }
        let mut data = serde_json::to_value(self)?;
        data["id"] = json!(id);
        data["format"] = json!("voice-cue/1");
        Ok(serde_json::to_vec(&data)?)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    id: String,
    status: String,
    audio: Option<String>,
    sha256: Option<String>,
    reported: Option<u64>,
}

fn decode(raw: &[u8], id: &str) -> Result<Value> {
    let response: Response = serde_json::from_slice(raw)?;
    ensure!(response.id == id);
    if matches!(response.status.as_str(), "draft" | "cancelled") {
        ensure!(
            response.audio.is_none() && response.sha256.is_none() && response.reported.is_none()
        );
        return Ok(json!({"status":response.status}));
    }
    ensure!(response.status == "saved" && response.reported.unwrap_or(0) < 10_000_000_000);
    let encoded = response.audio.context("No take")?;
    let bytes = STANDARD.decode(&encoded)?;
    ensure!(
        (32..=32 * 1024 * 1024).contains(&bytes.len())
            && (bytes.starts_with(b"ID3") || (bytes[0] == 255 && bytes[1] & 224 == 224))
    );
    let digest = format!("{:x}", Sha256::digest(bytes));
    ensure!(response.sha256.as_deref() == Some(digest.as_str()));
    Ok(json!({"status":"saved","audio":encoded,"sha256":digest,"reported":response.reported}))
}

#[tauri::command]
pub(crate) async fn audio_take(
    window: tauri::WebviewWindow,
    h: State<'_, Harness>,
    cue: Cue,
) -> Reply<Value> {
    if window.label() != "main" {
        return Err("Open the audio panel in the main window.".into());
    }
    ensure_current(&window)?;
    let h = h.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _single=OPEN.try_lock().map_err(|_|"Finish the active audio review first.")?;
        let _guard=ipc(&h,true)?;
        drop(super::recover::access(&h)?);
        let id=uuid::Uuid::new_v4().simple().to_string();
        let request=cue.request(&id).map_err(|e|e.to_string())?;
        let (mut cmd, _locks)=prepare().map_err(|_|UNAVAILABLE)?;
        if rfd::MessageDialog::new().set_title("Prepare one local audio cue?")
            .set_description("Open the verified Python companion with this cue and choose a folder to save it. No chat or project is sent. Account access and generation require separate confirmation. A verified take will return to this panel when the companion closes.")
            .set_buttons(rfd::MessageButtons::YesNo).show()!=rfd::MessageDialogResult::Yes {
            return Ok(json!({"status":"cancelled"}));
        }
        ensure_current(&window)?;
        let access=super::recover::access(&h)?;
        let mut child=cmd.arg("--audio").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()
            .map_err(|_|"The audio companion did not start.")?;
        drop(access);
        let sent=child.stdin.take().is_some_and(|mut pipe|pipe.write_all(&request).is_ok());
        let mut raw=Vec::new();
        let read=child.stdout.take().is_some_and(|pipe|pipe.take(LIMIT+1).read_to_end(&mut raw).is_ok());
        let ok=child.wait().is_ok_and(|status|status.success());
        if !sent || !read || !ok || raw.len() as u64>LIMIT {return Err(UNSURE.to_owned());}
        decode(&raw,&id).map_err(|_| UNSURE.to_owned())
    }).await.map_err(|_|UNSURE.to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_cue_and_reviewed_audio_are_exchanged() -> Result<()> {
        let mut cue = Cue {
            text: "Soft knock".to_owned(),
            voice: None,
            seconds: Some(1.2),
        };
        let input: Value = serde_json::from_slice(&cue.request("fixture")?)?;
        assert_eq!(
            input,
            json!({"format":"voice-cue/1","id":"fixture","text":"Soft knock","seconds":1.2,"voice":null})
        );
        cue.seconds = Some(1.23);
        assert!(cue.request("fixture").is_err());
        cue.voice = Some("speaker".into());
        assert!(cue.request("fixture").is_err());
        cue.seconds = None;
        assert!(cue.request("fixture").is_ok());
        let content = b"ID3 strictly isolated synthetic decoder test";
        let mut body = json!({"id":"fixture","status":"saved","reported":0,"sha256":format!("{:x}",Sha256::digest(content)),"audio":STANDARD.encode(content)});
        assert_eq!(
            decode(&serde_json::to_vec(&body)?, "fixture")?["reported"],
            0
        );
        assert!(decode(&serde_json::to_vec(&body)?, "other").is_err());
        body["path"] = json!("never");
        assert!(decode(&serde_json::to_vec(&body)?, "fixture").is_err());
        body.as_object_mut().unwrap().remove("path");
        body["sha256"] = json!("wrong");
        assert!(decode(&serde_json::to_vec(&body)?, "fixture").is_err());
        assert!(decode(br#"{"status":"cancelled","id":"fixture"}"#, "fixture").is_ok());
        Ok(())
    }
}
