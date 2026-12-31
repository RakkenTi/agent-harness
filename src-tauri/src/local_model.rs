//! Opt-in, offline llama.cpp completion. The renderer cannot supply an
//! endpoint, path, command line, billing assertion or inference request.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tempfile::TempDir;
#[cfg(windows)]
#[path = "local_model/windows.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "local_model/linux.rs"]
mod platform;
mod stage;
#[cfg(test)]
mod tests;

const FILE: &str = "local-gguf.json";
const INVALID: &str =
    "Select a trusted standalone llama-completion CPU executable and one local GGUF model.";
const DENIED: &str = "Local inference needs approval for this project and its privacy level.";
const FAILED: &str = "The isolated offline engine failed. Check the standalone CPU build, model and sandbox support.";
const BUSY: &str = "Finish the active local model operation first.";
const STOPPED: &str = "Offline text task stopped.";
const ENGINE: &str = if cfg!(windows) {
    "llama-completion.exe"
} else {
    "llama-completion"
};
static GATE: Mutex<()> = Mutex::new(());
static PROBE: Mutex<()> = Mutex::new(());
static ACTIVE: Mutex<Option<Weak<stage::Stage>>> = Mutex::new(None);

#[derive(Deserialize)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Request {
    Local {},
    Configure {
        project: String,
        allow_private: bool,
        consent: bool,
    },
    Check {
        consent: bool,
    },
    Probe {
        project: String,
        consent: bool,
    },
    Disable {
        consent: bool,
    },
}
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
struct Pinned {
    path: PathBuf,
    sha256: String,
}
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
struct Config {
    project: String,
    allow_private: bool,
    engine: Pinned,
    model: Pinned,
}
fn project_id(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn label(path: &Path) -> Result<&str> {
    let name = path.file_name().and_then(|v| v.to_str()).context(INVALID)?;
    ensure!(
        (6..=150).contains(&name.len())
            && !name.starts_with('.')
            && name.ends_with(".gguf")
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._- ".contains(&b))
            && crate::secrets::redact(name) == name,
        INVALID
    );
    Ok(name)
}
pub(crate) fn open_local(path: &Path) -> Result<File> {
    platform::open(path)
}
fn approved(root: &Path) -> Result<Option<Config>> {
    let path = root.join(FILE);
    if !path.try_exists()? {
        return Ok(None);
    }
    let file = platform::open(&path)?;
    let mut bytes = Vec::new();
    file.take(16385).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 16384, INVALID);
    let cfg: Config = serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!(INVALID))?;
    ensure!(
        project_id(&cfg.project) && cfg.engine.path.file_name().is_some_and(|n| n == ENGINE),
        INVALID
    );
    label(&cfg.model.path)?;
    for file in [&cfg.engine, &cfg.model] {
        ensure!(
            safe_path(&file.path)
                && file.sha256.len() == 64
                && file.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            INVALID
        );
    }
    Ok(Some(cfg))
}
fn safe_path(path: &Path) -> bool {
    path.is_absolute()
        && path.to_str().is_some_and(|s| {
            s.len() <= 4096
                && !s.chars().any(|c| {
                    c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        })
}

fn status(cfg: Option<&Config>, verified: bool) -> Result<Value> {
    if let Some(cfg) = cfg {
        Ok(
            json!({"configured":true,"project":cfg.project,"allowPrivate":cfg.allow_private,
            "model":label(&cfg.model.path)?,"modelSha256":cfg.model.sha256,"engineSha256":cfg.engine.sha256,
            "verified":verified,"reason":if verified{"File hashes match. The runtime is checked inside isolation at launch."}else{"Saved configuration. Launch requires file verification, isolation and consent."}}),
        )
    } else {
        Ok(
            json!({"configured":false,"project":"","allowPrivate":false,"model":"","modelSha256":"","engineSha256":"","verified":false,"reason":"Local model disabled."}),
        )
    }
}
fn confirm(consent: bool, message: &str) -> Result<()> {
    ensure!(
        consent
            && rfd::MessageDialog::new()
                .set_title("Agent Harness · Offline model")
                .set_description(message)
                .set_level(rfd::MessageLevel::Warning)
                .set_buttons(rfd::MessageButtons::YesNo)
                .show()
                == rfd::MessageDialogResult::Yes,
        "Offline model action declined."
    );
    Ok(())
}
fn review(cfg: &Config) -> String {
    format!(
        "Project {}\nAllow private text: {}\n\nEngine: {}\nSHA-256: {}\n\nModel: {}\nSHA-256: {}",
        cfg.project,
        cfg.allow_private,
        cfg.engine.path.display(),
        cfg.engine.sha256,
        cfg.model.path.display(),
        cfg.model.sha256
    )
}
fn save(root: &Path, cfg: &Config) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    let data = serde_json::to_vec(cfg)?;
    ensure!(data.len() <= 16384, INVALID);
    file.write_all(&data)?;
    file.as_file().sync_all()?;
    file.persist(root.join(FILE))?;
    Ok(())
}
pub(crate) fn run(root: &Path, request: Request) -> Result<Value> {
    if matches!(request, Request::Local {}) {
        return status(approved(root)?.as_ref(), false);
    }
    if let Request::Probe { project, consent } = request {
        return probe(root, &project, consent, confirm, |cfg| {
            platform::available()?;
            execute_checked(root, cfg, Input::Probe, &AtomicBool::new(false))
        });
    }
    let _guard = GATE.try_lock().map_err(|_| anyhow::anyhow!(BUSY))?;
    match request {
        Request::Configure {
            project,
            allow_private,
            consent,
        } => {
            ensure!(consent && project_id(&project), DENIED);
            platform::available()?;
            let engine = rfd::FileDialog::new()
                .set_title("Select trusted standalone llama-completion CPU executable")
                .pick_file()
                .context(INVALID)?;
            let model = rfd::FileDialog::new()
                .set_title("Select a local GGUF model")
                .add_filter("GGUF", &["gguf"])
                .pick_file()
                .context(INVALID)?;
            let cfg = stage::configuration(project, allow_private, engine, model)?;
            confirm(
                consent,
                &format!(
                    "Enable or replace the offline model for this project only?\n\n{}\n\nVerify both hashes against a trusted source. Local requests use isolated temporary files and need separate confirmation. No download or model run now.",
                    review(&cfg)
                ),
            )?;
            save(root, &cfg)?;
            status(Some(&cfg), true)
        }
        Request::Check { consent } => {
            let cfg = approved(root)?.context(DENIED)?;
            confirm(
                consent,
                &format!(
                    "Recheck these local file hashes without running the engine?\n\n{}",
                    review(&cfg)
                ),
            )?;
            platform::available()?;
            stage::verify(&cfg, &AtomicBool::new(false))?;
            status(Some(&cfg), true)
        }
        Request::Disable { consent } => {
            confirm(
                consent,
                "Forget the local model configuration? This does not delete the engine or model. Active tasks will stop.",
            )?;
            if let Err(e) = fs::remove_file(root.join(FILE))
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e.into());
            }
            status(None, false)
        }
        Request::Local {} | Request::Probe { .. } => unreachable!(),
    }
}
fn permitted(root: &Path, project: &str, private: bool) -> Result<Config> {
    let cfg = approved(root)?.context(DENIED)?;
    ensure!(
        cfg.project == project && (!private || cfg.allow_private),
        DENIED
    );
    Ok(cfg)
}
/// A cheap, tentative routing check only. Launch rechecks all files and consent.
pub(crate) fn eligible(root: &Path, project: &str, private: bool) -> bool {
    permitted(root, project, private).is_ok() && platform::available().is_ok()
}

fn validate_prompt(prompt: &str) -> Result<()> {
    ensure!(
        !prompt.trim().is_empty()
            && prompt.len() <= 6144
            && !prompt
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
            && crate::secrets::redact(prompt) == prompt,
        "Use at most 6 KiB of text without credentials."
    );
    Ok(())
}
fn answer(output: String) -> Result<String> {
    let output = output.trim().trim_end_matches(" [end of text]").trim();
    ensure!(
        !output.is_empty()
            && output.len() <= 65536
            && !output
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')),
        FAILED
    );
    Ok(crate::secrets::redact(output))
}

// Only the supervisor can supply task text. Settings can request a fixed
// probe with a much smaller output limit and receive no model content.
#[derive(Clone, Copy)]
enum Input<'a> {
    Text(&'a str),
    Probe,
}
impl<'a> Input<'a> {
    fn body(self) -> &'a str {
        match self {
            Self::Text(text) => text,
            Self::Probe => "Reply with only the word READY.\nAnswer:",
        }
    }
}

fn probe(
    root: &Path,
    project: &str,
    consent: bool,
    approve: impl FnOnce(bool, &str) -> Result<()>,
    execute: impl FnOnce(&Config) -> Result<String>,
) -> Result<Value> {
    ensure!(consent && project_id(project), DENIED);
    let _only = PROBE.try_lock().map_err(|_| anyhow::anyhow!(BUSY))?;
    let cfg = permitted(root, project, false)?;
    {
        let _guard = GATE.try_lock().map_err(|_| anyhow::anyhow!(BUSY))?;
        ensure!(
            ACTIVE
                .try_lock()
                .map_err(|_| anyhow::anyhow!(BUSY))?
                .as_ref()
                .and_then(Weak::upgrade)
                .is_none(),
            BUSY
        );
        approve(
            consent,
            &format!(
                "Test this offline runtime once? Only approve trusted files. The isolated CPU process uses up to 16 output tokens. No provider, chat, or project files are used.\n\n{}\n\nFixed test prompt\n{}",
                review(&cfg),
                Input::Probe.body()
            ),
        )?;
    }
    let output = execute(&cfg)?;
    let mut receipt = status(Some(&cfg), true)?;
    receipt["probe"] = json!({"matched":output == "READY","checkedAt":crate::provider_host::now()});
    Ok(receipt)
}

pub(crate) fn text(
    root: &Path,
    project: &str,
    private: bool,
    prompt: &str,
    stop: &AtomicBool,
) -> Result<String> {
    validate_prompt(prompt)?;
    platform::available()?;
    let cfg = permitted(root, project, private)?;
    {
        let _guard = GATE.lock().map_err(|_| anyhow::anyhow!(BUSY))?;
        ensure!(!stop.load(Ordering::Acquire), STOPPED);
        confirm(
            true,
            &format!(
                "Run one local text request? No network, downloads or project access. The prompt is staged in a disposable private folder. Only approve trusted files.\n\n{}\n\nPrivate request: {private}\nPrompt: {} bytes",
                review(&cfg),
                prompt.len()
            ),
        )?;
    }
    execute_checked(root, &cfg, Input::Text(prompt), stop)
}

fn execute_checked(
    root: &Path,
    cfg: &Config,
    input: Input<'_>,
    stop: &AtomicBool,
) -> Result<String> {
    let guard = || -> Result<()> {
        ensure!(
            !stop.load(Ordering::Acquire) && approved(root)?.as_ref() == Some(cfg),
            STOPPED
        );
        Ok(())
    };
    guard()?;
    let files = stage::acquire(root, cfg, stop)?;
    guard()?;
    let result = platform::execute(&files, input, &guard)?;
    guard()?;
    answer(result)
}
