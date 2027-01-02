//! Unix account checks. No prompt, working tree, project ID or model call
//! enters this protocol. Only sanitized coverage and CLI identity are cached.
use super::runner;
use crate::{
    provider_host::{now, restrict, subscription},
    providers::Evidence,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{fs::MetadataExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Mutex, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(20);
const FAILED: &str =
    "Could not confirm the ChatGPT account, limits and catalog. Check CLI sign-in.";
const CHANGED: &str = "The project folder or CLI changed. Choose it again.";
static PROBE: Mutex<()> = Mutex::new(());
static LAST: Mutex<Option<Sample>> = Mutex::new(None);

#[derive(PartialEq, Eq)]
struct Binary {
    path: PathBuf,
    device: u64,
    inode: u64,
    changed: (i64, i64),
}

impl Binary {
    fn identify(path: PathBuf) -> Result<Self> {
        let meta = fs::symlink_metadata(&path).ok().context(CHANGED)?;
        ensure!(
            meta.is_file()
                && meta.mode() & 0o111 != 0
                && meta.mode() & 0o022 == 0
                && (meta.uid() == 0 || meta.uid() == unsafe { libc::geteuid() }),
            "{CHANGED}"
        );
        Ok(Self {
            path,
            device: meta.dev(),
            inode: meta.ino(),
            changed: (meta.ctime(), meta.ctime_nsec()),
        })
    }
}

fn selected(root: &Path, project: Option<&Path>) -> Result<Option<Binary>> {
    let path = runner::cli(root);
    if let Some(p) = project {
        ensure!(
            p.is_absolute()
                && p.is_dir()
                && p.canonicalize().ok().as_deref() == Some(p)
                && runner::cli(p) == path,
            "{CHANGED}"
        );
    }
    path.map(Binary::identify).transpose()
}

struct Sample {
    root: PathBuf,
    binary: Binary,
    offers: Vec<Evidence>,
    summary: Value,
}
impl Sample {
    fn matches(&self, root: &Path, binary: &Binary, at: i64) -> bool {
        self.root == root
            && self.binary == *binary
            && !self.offers.is_empty()
            && self
                .offers
                .iter()
                .all(|e| e.observed_at <= at && at < e.valid_until)
    }
}

pub(crate) fn cached(root: &Path, at: i64) -> Vec<Evidence> {
    // Another refresh can start between a worker's preflight and its
    // reservation. Do not mistake an in-progress probe for a missing adapter.
    let Ok(_probe) = PROBE.try_lock() else {
        return subscription(&Value::Null, &Value::Null, &[], at).0;
    };
    let Ok(guard) = LAST.lock() else {
        return subscription(&Value::Null, &Value::Null, &[], at).0;
    };
    let Some(sample) = guard.as_ref().filter(|s| s.root == root) else {
        return Vec::new();
    };
    match selected(root, None) {
        Ok(Some(binary)) if sample.matches(root, &binary, at) => sample.offers.clone(),
        // A previous successful check is not evidence about another CLI.
        _ => subscription(&Value::Null, &Value::Null, &[], at).0,
    }
}

pub(crate) fn refresh(root: &Path, force: bool) -> Result<Value> {
    refresh_inner(root, None, force, &AtomicBool::new(false))
}

pub(crate) fn refresh_for(root: &Path, project: &Path) -> Result<()> {
    refresh_for_cancellable(root, project, &AtomicBool::new(false))
}

pub(crate) fn refresh_for_cancellable(
    root: &Path,
    project: &Path,
    stop: &AtomicBool,
) -> Result<()> {
    refresh_inner(root, Some(project), false, stop).map(|_| ())
}

fn refresh_inner(
    root: &Path,
    project: Option<&Path>,
    force: bool,
    stop: &AtomicBool,
) -> Result<Value> {
    let end = Instant::now() + TIMEOUT;
    // Serialize refreshes without holding a profile/SQLite lock. A user can
    // cancel even while another window is probing.
    let _probe = loop {
        guard(stop, end)?;
        match PROBE.try_lock() {
            Ok(lock) => break lock,
            Err(TryLockError::WouldBlock) => std::thread::sleep(POLL),
            Err(TryLockError::Poisoned(_)) => anyhow::bail!("{FAILED}"),
        }
    };
    let Some(binary) = selected(root, project)? else {
        *LAST.lock().ok().context(FAILED)? = None;
        return Ok(json!({"status":"Codex CLI is unavailable.","windows":[],"checkedAt":now()}));
    };
    {
        let mut slot = LAST.lock().ok().context(FAILED)?;
        if !force && let Some(sample) = slot.as_ref().filter(|s| s.matches(root, &binary, now())) {
            return Ok(sample.summary.clone());
        }
        // Invalidate the prior receipt even if cancellation or a binary
        // replacement interrupts this refresh before it can write a sample.
        if let Some(previous) = slot.as_mut() {
            previous.offers.clear();
        }
    }
    let result = command(&binary.path, root, project).and_then(|cmd| {
        ensure!(
            selected(root, project)?.as_ref() == Some(&binary),
            "{CHANGED}"
        );
        probe(cmd, stop, end)
    });
    ensure!(!stop.load(Ordering::Acquire), "Account check stopped.");
    ensure!(
        selected(root, project)?.as_ref() == Some(&binary),
        "{CHANGED}"
    );
    // Never propagate server output, error bodies, environment values or
    // local paths into a public response. Unknown coverage prevents fallback.
    let (offers, summary) = result.unwrap_or_else(|_| {
        let at = now();
        (
            subscription(&Value::Null, &Value::Null, &[], at).0,
            json!({"status":FAILED,"windows":[],"checkedAt":at}),
        )
    });
    *LAST.lock().ok().context(FAILED)? = Some(Sample {
        root: root.into(),
        binary,
        offers,
        summary: summary.clone(),
    });
    Ok(summary)
}

fn base_command(exe: &Path, root: &Path, project: Option<&Path>) -> Result<Command> {
    let safe = |p: &Path| !p.starts_with(root) && project.is_none_or(|dir| !p.starts_with(dir));
    let dirs = runner::directories()
        .into_iter()
        .filter_map(|dir| dir.canonicalize().ok())
        .filter(|dir| safe(dir));
    let mut cmd = Command::new(exe);
    cmd.current_dir("/")
        .env_clear()
        .env("PATH", env::join_paths(dirs)?);
    for key in [
        "HOME",
        "USER",
        "LANG",
        "LC_ALL",
        "TMPDIR",
        "CODEX_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        if let Some(value) = env::var_os(key) {
            if matches!(key, "HOME" | "CODEX_HOME" | "TMPDIR" | "XDG_RUNTIME_DIR") {
                let path = Path::new(&value);
                ensure!(
                    path.is_absolute() && path.canonicalize().is_ok_and(|p| safe(&p)),
                    "{FAILED}"
                );
            }
            cmd.env(key, value);
        }
    }
    restrict(&mut cmd);
    Ok(cmd)
}

pub(crate) fn authenticate(root: &Path, login: bool) -> Result<&'static str> {
    let _lock = PROBE.try_lock().ok().context(FAILED)?;
    let Some(binary) = selected(root, None)? else {
        return Ok("missing");
    };
    let cmd = base_command(&binary.path, root, None)?;
    crate::provider_auth::confirm(cmd, "Codex", login, || {
        ensure!(selected(root, None)?.as_ref() == Some(&binary), "{CHANGED}");
        *LAST.lock().ok().context(FAILED)? = None;
        Ok(())
    })
}

fn command(exe: &Path, root: &Path, project: Option<&Path>) -> Result<Command> {
    let mut cmd = base_command(exe, root, project)?;
    cmd.args(["app-server", "--disable", "multi_agent_v2"]);
    Ok(cmd)
}

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        // Keep the unreaped leader until the whole probe group is stopped.
        unsafe {
            libc::kill(-(self.0.id() as i32), libc::SIGKILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn guard(stop: &AtomicBool, end: Instant) -> Result<()> {
    ensure!(!stop.load(Ordering::Acquire), "Account check stopped.");
    ensure!(Instant::now() < end, "Account check timed out.");
    Ok(())
}

fn nonblocking(pipe: &impl AsRawFd) -> Result<()> {
    let fd = pipe.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    ensure!(
        flags >= 0 && unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } >= 0,
        "{FAILED}"
    );
    Ok(())
}

fn send(input: &mut impl Write, request: Value) -> Result<()> {
    let mut payload = serde_json::to_vec(&request)?;
    payload.push(b'\n');
    input.write_all(&payload)?;
    Ok(())
}

type Coverage = (Vec<Evidence>, Value);
#[derive(Default)]
struct Protocol {
    initialized: bool,
    auth: Option<Value>,
    limits: Option<Value>,
    selectors: Option<Vec<String>>,
}
impl Protocol {
    fn accept(&mut self, line: &[u8], input: &mut impl Write) -> Result<Option<Coverage>> {
        let v: Value = serde_json::from_slice(line).ok().context(FAILED)?;
        if v.get("method").is_some() {
            ensure!(v["id"].is_null(), "{FAILED}");
            return Ok(None);
        }
        let result = &v["result"];
        ensure!(result.is_object() && v.get("error").is_none(), "{FAILED}");
        match v["id"].as_u64() {
            Some(1) if !self.initialized => {
                self.initialized = true;
                send(input, json!({"method":"initialized"}))?;
                send(
                    input,
                    json!({"id":2,"method":"account/read","params":{"refreshToken":false}}),
                )?;
            }
            Some(2) if self.initialized && self.auth.is_none() => {
                let account = &result["account"];
                ensure!(account["type"] == "chatgpt", "{FAILED}");
                self.auth =
                    Some(json!({"account":{"type":"chatgpt","planType":account["planType"]}}));
                send(
                    input,
                    json!({"id":3,"method":"account/rateLimits/read","params":{}}),
                )?;
                send(
                    input,
                    json!({"id":4,"method":"model/list","params":{"limit":100}}),
                )?;
            }
            Some(3) if self.auth.is_some() && self.limits.is_none() => {
                self.limits = Some(json!({"rateLimits":result["rateLimits"]}));
            }
            Some(4) if self.auth.is_some() && self.selectors.is_none() => {
                let models = result["data"].as_array().context(FAILED)?;
                let mut selected = models
                    .iter()
                    .filter(|m| m["model"] == "gpt-6.3-astra" && m["hidden"] != true);
                let item = selected.next().context(FAILED)?;
                ensure!(selected.next().is_none(), "{FAILED}");
                self.selectors = Some(
                    item["supportedReasoningEfforts"]
                        .as_array()
                        .context(FAILED)?
                        .iter()
                        .filter_map(|v| v["reasoningEffort"].as_str().map(str::to_owned))
                        .collect(),
                );
            }
            _ => anyhow::bail!("{FAILED}"),
        }
        Ok(match (&self.auth, &self.limits, &self.selectors) {
            (Some(auth), Some(limits), Some(selectors)) => {
                Some(subscription(auth, limits, selectors, now()))
            }
            _ => None,
        })
    }
}

fn probe(mut cmd: Command, stop: &AtomicBool, end: Instant) -> Result<Coverage> {
    guard(stop, end)?;
    let mut process = Running(
        cmd.process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut input = process.0.stdin.take().context(FAILED)?;
    let mut output = process.0.stdout.take().context(FAILED)?;
    nonblocking(&input)?;
    nonblocking(&output)?;
    send(
        &mut input,
        json!({"id":1,"method":"initialize","params":{
        "clientInfo":{"name":"agent_harness","version":env!("CARGO_PKG_VERSION")}}}),
    )?;
    let mut state = Protocol::default();
    let mut buf = [0; 16384];
    let mut line = Vec::new();
    let mut total = 0;
    let mut count = 0;
    loop {
        guard(stop, end)?;
        let size = match output.read(&mut buf) {
            Ok(0) => anyhow::bail!("{FAILED}"),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(POLL);
                continue;
            }
            Err(_) => anyhow::bail!("{FAILED}"),
        };
        total += size;
        ensure!(total <= 4 * 1024 * 1024, "{FAILED}");
        for part in buf[..size].split_inclusive(|b| *b == b'\n') {
            line.extend_from_slice(part);
            if part.last() == Some(&b'\n') {
                count += 1;
                ensure!(count <= 128, "{FAILED}");
                if let Some(coverage) = state.accept(&line, &mut input)? {
                    guard(stop, end)?;
                    return Ok(coverage);
                }
                line.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::Availability;
    use std::os::unix::fs::PermissionsExt;

    // Direct synthetic protocol peer. Never locate or invoke an installed CLI.
    fn fixture(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.env_clear().current_dir("/").args(["-c", script]);
        cmd
    }

    #[test]
    fn synthetic_account_reads_only_coverage_and_visible_model_efforts() -> Result<()> {
        let cmd = fixture(
            r#"set -e
test "$PWD" = /
read -r request
case "$request" in *initialize*) ;; *) exit 1;; esac
echo '{"id":1,"result":{}}'
read -r request
read -r request
case "$request" in *account/read*refreshToken*false*) ;; *) exit 1;; esac
echo '{"id":2,"result":{"account":{"type":"chatgpt","planType":"pro","email":"synthetic-private-marker"}}}'
read -r request
case "$request" in *account/rateLimits/read*) ;; *) exit 1;; esac
read -r request
case "$request" in *model/list*) ;; *) exit 1;; esac
echo '{"method":"notification","params":{"ignored":"synthetic-private-marker"}}'
echo '{"id":4,"result":{"data":[{"model":"gpt-6.3-astra","supportedReasoningEfforts":[{"reasoningEffort":"medium"},{"reasoningEffort":"persistent"}]},{"model":"gpt-6.3-astra","hidden":true,"supportedReasoningEfforts":[{"reasoningEffort":"ultra"}]}]}}'
echo '{"id":3,"result":{"rateLimits":{"limitId":"codex","planType":"pro","primary":{"usedPercent":12,"resetsAt":4102444800},"credits":{"hasCredits":false,"unlimited":false}}}}'
"#,
        );
        let (offers, summary) = probe(
            cmd,
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(4),
        )?;
        assert!(!summary.to_string().contains("synthetic-private-marker"));
        assert_eq!(summary["windows"][0]["used"], 12);
        let status = |lane: &str| offers.iter().find(|e| e.lane == lane).unwrap().status;
        assert!(status("chatgpt-astra-persistent") == Availability::Ready);
        assert!(status("chatgpt-astra-ultra") == Availability::Unavailable);
        Ok(())
    }

    #[test]
    fn no_consent_requests_or_unrelated_responses_and_bounded_silent_groups() {
        let stop = AtomicBool::new(false);
        for script in [
            r#"echo '{"id":1,"method":"approve"}'"#,
            r#"echo '{"id":2,"result":{"account":{"type":"chatgpt"}}}'"#,
            r#"echo '{"id":1,"error":{"message":"synthetic-private-marker"}}'"#,
            r#"while :; do echo '{"method":"notification"}'; done"#,
        ] {
            let result = probe(
                fixture(script),
                &stop,
                Instant::now() + Duration::from_secs(4),
            );
            assert!(
                !result
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("synthetic-private-marker")
            );
        }
        let start = Instant::now();
        let timeout = probe(
            fixture("/bin/sleep 15 & wait"),
            &stop,
            start + Duration::from_millis(100),
        );
        assert!(timeout.err().unwrap().to_string().contains("timed out"));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                stop.store(true, Ordering::Release);
            });
            let stopped = probe(
                fixture("/bin/sleep 15"),
                &stop,
                Instant::now() + Duration::from_secs(6),
            );
            assert!(stopped.err().unwrap().to_string().contains("stopped"));
        });
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn cache_rejects_replaced_cli_different_root_expiry_and_clock_reversal() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let binary = dir.path().join("fixture");
        let write = |path: &Path| -> Result<()> {
            fs::write(path, b"fixture only")?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
            Ok(())
        };
        write(&binary)?;
        let sample = Sample {
            root: dir.path().into(),
            binary: Binary::identify(binary.clone())?,
            offers: vec![Evidence::subscription("native", 100, true, vec![])],
            summary: Value::Null,
        };
        assert!(sample.matches(dir.path(), &sample.binary, 101));
        assert!(!sample.matches(dir.path(), &sample.binary, 99));
        assert!(!sample.matches(dir.path(), &sample.binary, 60100));
        assert!(!sample.matches(&dir.path().join("other"), &sample.binary, 101));
        let replacement = dir.path().join("new");
        write(&replacement)?;
        fs::rename(replacement, &binary)?;
        assert!(!sample.matches(dir.path(), &Binary::identify(binary)?, 101));
        Ok(())
    }
}
