use crate::{
    process::{self, Managed},
    secrets,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

mod compact;
pub(crate) mod inventory;
mod measure;
mod media;
mod receipt;
mod repetition;
pub(crate) mod usage;
mod watch;
pub use compact::{compact,compact_with_login};
pub(crate) use watch::Watch;
pub(crate) use watch::frame_path;

pub const MODEL: &str = "gpt-6.3-astra";
fn home() -> Option<PathBuf> {
    env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(|d| PathBuf::from(d).join(".codex")))
}
fn models() -> Vec<Value> {
    home()
        .and_then(|p| fs::read(p.join("models_cache.json")).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|m| m["models"].as_array().cloned())
        .unwrap_or_default()
}
pub fn capabilities() -> Value {
    let mut inventory = json!({});
    for &name in crate::feed::TOOLS {
        if let Some(path) = process::find(name)
            && let Ok(version) = crate::provision::runtime::probe(name, &path, false)
        {
            inventory[name] = json!({"version":version,"path":path});
        }
    }
    describe(&inventory)
}
/// Use the same verified executable inventory as provisioning. Missing or
/// incompatible programs must not reappear as available via a second PATH lookup.
pub(crate) fn describe(inventory: &Value) -> Value {
    let mut out = json!({"version":crate::feed::installed(),"model":MODEL,"at":now(),"authenticated":false,"supported":false,"tools":{}});
    for &name in crate::feed::TOOLS {
        let entry = &inventory[name];
        if let Some(exe) = entry["path"]
            .as_str()
            .filter(|_| entry["version"].is_string() && entry["owner"] != "missing")
        {
            out["tools"][name] = json!({"path":exe,"version":entry["version"]});
            if name == "codex" {
                let auth = process::output(
                    process::hidden(exe)
                        .current_dir(process::system(""))
                        .args(["login", "status"]),
                    12,
                );
                out["authenticated"] = json!(auth.is_ok());
                if let Ok(image) = crate::provision::runtime::cli_flags(std::path::Path::new(exe)) {
                    out["supported"] = json!(true);
                    out["imageFlag"] = json!(image);
                }
            }
        }
    }
    let available = models();
    out["available"] = json!(available.iter().map(|m| s(m, "slug")).collect::<Vec<_>>());
    if let Some(model) = available.iter().find(|m| m["slug"] == MODEL) {
        out["ultra"] = json!(supports_ultra(model) && yes(&out,"supported") && yes(&out,"authenticated"));
        out["persistent"] = json!(supports_persistent(model) && yes(&out, "supported"));
        out["window"] = json!(effective(model));
        out["modalities"] = model["input_modalities"].clone();
        out["efforts"] = json!(
            model["supported_reasoning_levels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| match s(e, "effort") {
                    "medium" | "high" | "xhigh" | "max" => Some(s(e, "effort")),
                    _ => None,
                })
                .collect::<Vec<_>>()
        );
    }
    out
}
fn effective(model: &Value) -> Option<i64> {
    let size = n(model, "context_window");
    let pct = model["effective_context_window_percent"]
        .as_i64()
        .unwrap_or(100);
    (size > 0 && (1..=100).contains(&pct)).then_some(size * pct / 100)
}
fn supports_ultra(model: &Value) -> bool {
    model["slug"]==MODEL && model["supported_reasoning_levels"].as_array()
        .is_some_and(|levels|levels.iter().any(|v| v["effort"]=="ultra"))
}
pub fn supports_persistent(model: &Value) -> bool {
    model["slug"] == MODEL
        && model["supported_reasoning_levels"]
            .as_array()
            .is_some_and(|levels| levels.iter().any(|v| v["effort"] == "persistent"))
}
/// Only adapter-level errors are eligible to change capacity. User material,
/// tool output and critic findings must never impose a provider cooldown.
#[derive(Debug)]
pub(crate) struct ProviderFailure(String);
impl std::error::Error for ProviderFailure {}
impl std::fmt::Display for ProviderFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
pub(crate) fn provider_error(message: &str) -> anyhow::Error {
    ProviderFailure(secrets::redact(message).chars().take(8192).collect()).into()
}
#[derive(Debug)]
pub(crate) struct MissingModel(pub &'static str);
impl std::error::Error for MissingModel {}
impl std::fmt::Display for MissingModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.0 {
            "persistent" => "Native Persistent Astra is unavailable. Waiting for runtime support. You can explicitly choose Standard on this worker.",
            "ultra" => "Native Ultra is unavailable. Waiting for runtime support. Refresh the runtime or explicitly change this worker's effort.",
            _ => "GPT-6.3 Astra is unavailable. Check Codex capacity in Settings.",
        })
    }
}
pub(crate) fn catalog_has_astra(missing: &str) -> bool {
    models().iter().any(|m| match missing {
        "astra" => m["slug"] == MODEL,
        "persistent" => supports_persistent(m),
        "ultra" => supports_ultra(m),
        _ => false,
    })
}

fn check_ultra(model: Option<&Value>) -> Result<()> {
    if !model.is_some_and(supports_ultra) {
        return Err(MissingModel("ultra").into());
    }
    Ok(())
}

#[test]
fn ultra_capacity_requires_the_exact_native_level() {
    let levels = |slug: &str, effort: &str| json!({"slug":slug,"supported_reasoning_levels":[{"effort":effort}]});
    for item in [None, Some(levels(MODEL, "persistent")), Some(levels("other","ultra"))] {
        let err=check_ultra(item.as_ref()).unwrap_err();
        assert_eq!(err.downcast_ref::<MissingModel>().unwrap().0,"ultra");
    }
    assert!(check_ultra(Some(&levels(MODEL,"ultra"))).is_ok());
}

pub fn check_native(model: Option<&Value>) -> Result<()> {
    if !model.is_some_and(supports_persistent) {
        return Err(MissingModel("persistent").into());
    }
    Ok(())
}
pub enum Execution {
    Standard(String),
    Persistent,
}
impl Execution {
    pub(crate) fn from_attempt(attempt: &Value) -> Self {
        if attempt["resolvedMode"] == "persistent" {
            Self::Persistent
        } else {
            Self::Standard(s(attempt, "effort").to_owned())
        }
    }

    pub fn selector(&self) -> Result<&str> {
        match self {
            Execution::Persistent => Ok("persistent"),
            Execution::Standard(s) if matches!(s.as_str(), "medium" | "high" | "xhigh" | "max" | "ultra") => {
                Ok(s)
            }
            _ => bail!("Standard Astra requires Medium reasoning or higher."),
        }
    }
}
/// A CLI thread can be opened outside the app. Its ID alone does not
/// authorize importing a subsequent turn into this conversation.
pub struct Continuation {
    thread: String,
    version: String,
}
impl Continuation {
    pub(crate) fn recorded(attempt: &Value) -> Option<Self> {
        let thread = attempt["thread"].as_str()?;
        uuid::Uuid::parse_str(thread).ok()?;
        let version = attempt["resumeVersion"].as_str()?;
        if version.len() != 64 || !version.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(Self {
            thread: thread.to_owned(),
            version: version.to_owned(),
        })
    }
    fn snapshot(&self, cwd: &Path) -> Result<Value> {
        let data = metrics_in(&self.thread, Some(cwd));
        if !self.matches(&data) {
            return Err(ChangedSession.into());
        }
        Ok(data)
    }
    fn matches(&self, observed: &Value) -> bool {
        observed["runtimeTurn"].is_string() && observed["resumeVersion"] == self.version
    }
}

#[derive(Debug)]
pub(crate) struct ChangedSession;
impl std::error::Error for ChangedSession {}
impl std::fmt::Display for ChangedSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The local Codex session changed outside this conversation. Your messages and checkpoint are safe. Send a message to rebuild its context before compacting.")
    }
}

pub struct Turn {
    pub cwd: PathBuf,
    pub text: String,
    pub mode: Execution,
    pub writable: bool,
    pub resume: Option<Continuation>,
    pub images: Vec<PathBuf>,
    pub percent: i64,
}
pub enum Progress {
    Spawn(u32),
    Thread(String),
    UsageBoundary(Value),
    Output(String),
    Activity(String, String),
    Metrics(Value),
    Load(Value),
    Usage(Value),
    Poll,
}
pub fn execute(turn: &Turn, report: impl FnMut(Progress) -> Result<()>) -> Result<Value> {
    run(turn, report, None)
}
fn run(
    turn: &Turn,
    report: impl FnMut(Progress) -> Result<()>,
    test_limit: Option<i64>,
) -> Result<Value> {
    monitored(turn, report, test_limit, Watch::default(), false)
}
pub(crate) fn monitored(
    turn: &Turn,
    mut report: impl FnMut(Progress) -> Result<()>,
    test_limit: Option<i64>,
    policy: Watch,
    chatgpt_only: bool,
) -> Result<Value> {
    let exe = process::find("codex")
        .context("Codex CLI was not found. Install Codex, then retry from Settings.")?;
    let list = models();
    let configured = list.iter().find(|m| m["slug"] == MODEL);
    let selector = turn.mode.selector()?;
    if selector == "ultra" {
        check_ultra(configured)?;
    } else if !list.is_empty() && configured.is_none() {
        return Err(MissingModel("astra").into());
    }
    if matches!(turn.mode, Execution::Persistent) {
        check_native(configured)?;
        let help = process::output(process::hidden(&exe).args(["exec", "--help"]), 8)?;
        ensure!(
            help.contains("--effort"),
            "This Codex runtime cannot select native Persistent Astra. Update Codex or select Standard explicitly."
        );
    }
    let mut cmd = process::hidden(exe);
    cmd.current_dir(process::display(&turn.cwd)).arg("exec");
    let before = if let Some(session) = &turn.resume {
        let prior = session.snapshot(&turn.cwd)?;
        cmd.arg("resume");
        // Resumes do not expose the new-session --sandbox switch. Reassert
        // read-only access independently of the stored CLI preferences.
        ensure!(
            !turn.writable,
            "Only a read-only chat thread may be resumed."
        );
        cmd.args([
            "-c",
            r#"sandbox_mode="read-only""#,
            "--web-search",
            "disabled",
        ]);
        prior
    } else {
        cmd.args([
            "--no-subagents",
            "--no-read-memories",
            "--web-search",
            "disabled",
            "--sandbox",
            if turn.writable {
                "workspace-write"
            } else {
                "read-only"
            },
        ]);
        Value::Null
    };
    cmd.args([
        "--ignore-user-config",
        "--disable",
        "multi_agent_v2",
        "--skip-git-repo-check",
        "--json",
        "--model",
        MODEL,
        "--effort",
        selector,
    ]);
    if chatgpt_only {
        crate::provider_host::restrict(&mut cmd);
    }
    // --ignore-user-config also omits the Windows sandbox implementation. Opt back into
    // an already configured restricted sandbox without enabling unrelated plugins or hooks.
    if let Some(root) = home() {
        let config = fs::read_to_string(root.join("config.toml")).unwrap_or_default();
        let selection = config
            .lines()
            .map(str::trim)
            .skip_while(|s| *s != "[windows]")
            .skip(1)
            .take_while(|s| !s.starts_with('['))
            .find_map(|s| {
                let (key, value) = s.split_once('=')?;
                (key.trim() == "sandbox").then(|| {
                    value
                        .split('#')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .trim_matches(['"', '\''])
                })
            });
        if selection == Some("elevated") && root.join(".sandbox").is_dir() {
            cmd.args(["-c", "windows.sandbox=\"elevated\""]);
        }
        if turn.writable {
            cmd.args([
                "-c",
                "sandbox_workspace_write.exclude_tmpdir_env_var=true",
                "-c",
                "sandbox_workspace_write.exclude_slash_tmp=true",
            ]);
        }
    }
    // Declared before the managed process so the job exits before cleanup.
    let scratch = (turn.writable && policy.media)
        .then(|| media::Scratch::create(&turn.cwd))
        .transpose()?;
    if let Some(scratch) = &scratch {
        scratch.configure(&mut cmd);
    }
    let mut worker_check = scratch.as_ref()
        .map(|scratch|scratch.worker_check(&turn.cwd,&policy.outputs,&policy.required_tools))
        .transpose()?.flatten();
    if let Some(limit) = test_limit {
        cmd.args(["-c", &format!("model_auto_compact_token_limit={limit}")]);
    } else if turn.percent > 0 {
        ensure!(
            (50..=90).contains(&turn.percent),
            "Select a compaction threshold from 50 to 90 percent."
        );
        let window = configured
            .and_then(effective)
            .context("Unknown model window. Choose automatic compaction.")?;
        cmd.args([
            "-c",
            &format!(
                "model_auto_compact_token_limit={}",
                window * turn.percent / 100
            ),
        ]);
    }
    if let Some(session) = &turn.resume {
        cmd.arg(&session.thread);
    }
    // Content-addressed objects have no extension. Give the CLI a short-lived
    // image with the format determined by its bytes, never a user-supplied suffix.
    let mut inputs = Vec::new();
    for path in &turn.images {
        let kind = image::ImageReader::open(path)?
            .with_guessed_format()?
            .format()
            .context("Unsupported image format.")?;
        let suffix = match kind {
            image::ImageFormat::Png => ".png",
            image::ImageFormat::Jpeg => ".jpg",
            image::ImageFormat::WebP => ".webp",
            image::ImageFormat::Gif => ".gif",
            _ => anyhow::bail!("Export the reference as PNG, JPEG or WebP before review."),
        };
        let mut file = tempfile::Builder::new()
            .prefix("agent-vision-")
            .suffix(suffix)
            .tempfile()?;
        std::io::copy(&mut fs::File::open(path)?, &mut file)?;
        file.as_file().sync_all()?;
        ensure!(
            crate::artifacts::digest(file.path())? == crate::artifacts::digest(path)?,
            "Image changed before the worker received it."
        );
        cmd.arg("--image").arg(file.path());
        inputs.push(file);
    }
    cmd.arg("-");
    let mut p = Managed::launch(&mut cmd)?;
    if policy.cpu > 0 {
        p.child.cpu_cap(policy.cpu)?;
    }
    let mut monitor = watch::Monitor::new(policy);
    let mut repetition = repetition::Repetition::default();
    let mut measures = measure::Tools::default();
    report(Progress::Spawn(p.child.id()))?;
    let mut prompt=turn.text.as_bytes().to_owned();
    if let Some(check)=&worker_check {
        prompt.extend(check.prompt().as_bytes());
        report(Progress::Activity("Worker media setup".into(),"Waiting for the assigned shell to check disposable writes.".into()))?;
    }
    let prompt_bytes = prompt.len();
    p.feed(prompt);
    let mut last = Instant::now();
    let mut next_poll = last;
    let mut answer = String::new();
    let mut err = String::new();
    let mut tid = String::new();
    let mut provider = None;
    let mut completed = false;
    let mut usage = Value::Null;
    loop {
        if Instant::now() >= next_poll {
            report(Progress::Poll)?;
            next_poll = Instant::now() + Duration::from_millis(200);
            monitor.poll(&p, &tid, turn, &before, last, &mut report)?;
        }
        match p.lines.recv_timeout(Duration::from_millis(120)) {
            Ok((stderr, line)) => {
                if stderr {
                    if line.trim_start().starts_with("Error:") {
                        err = secrets::redact(line.trim());
                    }
                    continue;
                }
                let Ok(event) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                last = Instant::now();
                match s(&event, "type") {
                    "thread.started" => {
                        ensure!(tid.is_empty(), "Unexpected second worker thread.");
                        tid = s(&event, "thread_id").to_owned();
                        uuid::Uuid::parse_str(&tid)?;
                        ensure!(
                            turn.resume
                                .as_ref()
                                .is_none_or(|session| session.thread == tid),
                            "CLI returned the wrong conversation."
                        );
                        report(Progress::Thread(tid.clone()))?;
                        let mut boundary = usage::boundary(&tid, turn, &before, selector);
                        boundary["promptBytes"] = json!(prompt_bytes);
                        report(Progress::UsageBoundary(boundary))?;
                    }
                    "item.started" | "item.completed" => {
                        let item = &event["item"];
                        if let Some(check)=worker_check.as_mut()
                            && let Some(note)=check.progress(item,event["type"]=="item.completed")? {
                            report(Progress::Activity("Worker media setup".into(),note))?;
                        }
                        if let Some(metrics) =
                            measures.event(item, event["type"] == "item.completed", now())
                        {
                            report(Progress::Metrics(metrics))?;
                        }
                        if item["type"] == "agent_message" {
                            if !s(item, "text").trim().is_empty() {
                                answer = secrets::redact(s(item, "text"));
                                report(Progress::Output(answer.clone()))?;
                            }
                        } else if item["type"] != "reasoning" {
                            let detail =
                                format!("{} {}", s(item, "command"), s(item, "aggregated_output"));
                            report(Progress::Activity(
                                format!(
                                    "{} · {}",
                                    s(item, "type"),
                                    s(&event, "type").trim_start_matches("item.")
                                ),
                                repetition::excerpt(&secrets::redact(&detail)),
                            ))?;
                            if event["type"] == "item.completed"
                                && let Some(reason) = repetition.observe(item)
                            {
                                if reason.contains("denied") {
                                    bail!("{reason}")
                                }
                                bail!(
                                    "{reason}. Stopped after observing two identical failures without an intervening repair. Check the tool or input and retained files before retrying."
                                );
                            }
                        }
                    }
                    "turn.completed" => {
                        completed = true;
                        usage = event["usage"].clone();
                    }
                    "error" | "turn.failed" => {
                        err = secrets::redact(if event["error"].is_object() {
                            s(&event["error"], "message")
                        } else {
                            s(&event, "message")
                        });
                        provider = Some(provider_error(&err));
                        report(Progress::Activity("Provider".into(), err.clone()))?;
                    }
                    _ => {}
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(status) = p.child.try_wait()? {
                    if !status.success() || !completed || answer.is_empty() || tid.is_empty() {
                        if let Some(error) = provider {
                            return Err(error);
                        }
                        bail!(
                            "{}",
                            if err.is_empty() {
                                format!(
                                    "Codex stopped without a confirmed reply ({status}). Check sign-in and sandbox access."
                                )
                            } else {
                                err
                            }
                        );
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        }
    }
    let mut data = metrics_in(&tid, Some(&turn.cwd));
    receipt::require(&data, &before, selector, turn.writable)?;
    if let Some(check)=worker_check
        && !answer.trim_start().to_ascii_uppercase().starts_with("BLOCKED:") {
        let setup = check.receipt();
        if setup["writeReadback"] != true {
            report(Progress::Activity("Worker media setup".into(),
                "Shell writes unconfirmed. Only host scratch checks are available. Normal output verification still applies.".into()))?;
        }
        data["workerMedia"]=setup;
    }
    data["text"] = json!(answer);
    data["thread"] = json!(tid);
    data.as_object_mut().unwrap().remove("meter");
    // An event without a confirmed prior total cannot establish the
    // cumulative boundary of a resumed conversation.
    if !data["cumulative"].is_object() && usage.is_object() && turn.resume.is_none() {
        data["cumulative"] = usage;
    }
    let delta = watch::delta(
        &data["cumulative"],
        &before["cumulative"],
        turn.resume.is_some(),
    );
    if delta.is_object() {
        data["usage"] = delta;
    }
    if usage::regressed(&data["cumulative"], &before["cumulative"]) {
        data["usageStatus"] = json!("reset");
    }
    Ok(data)
}

fn transcript(root: &Path, key: &str, depth: usize) -> Option<PathBuf> {
    let mut files = fs::read_dir(root).ok()?.flatten().collect::<Vec<_>>();
    files.sort_by_key(|d| std::cmp::Reverse(d.file_name()));
    for file in files {
        let Ok(kind) = file.file_type() else { continue };
        if depth == 0 && kind.is_file() && file.file_name().to_string_lossy().ends_with(key) {
            return Some(file.path());
        }
        if depth > 0
            && kind.is_dir()
            && file
                .file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
            && let Some(found) = transcript(&file.path(), key, depth - 1)
        {
            return Some(found);
        }
    }
    None
}
// Only read the model selection and public token counters for a thread returned by this invocation.
pub fn metrics(thread: &str) -> Value {
    metrics_in(thread, None)
}
pub(crate) fn metrics_in(thread: &str, folder: Option<&Path>) -> Value {
    let out = json!({});
    if uuid::Uuid::parse_str(thread).is_err() {
        return out;
    }
    let Some(path) =
        home().and_then(|p| transcript(&p.join("sessions"), &format!("-{thread}.jsonl"), 3))
    else {
        return out;
    };
    let Ok(file) = fs::File::open(path) else {
        return out;
    };
    receipt::read(BufReader::new(file), thread, folder)
}
