//! Explicit, metadata-only CLI inspection. This never produces routing evidence.
//! A successful login or catalog does not establish a no-overage subscription.
use anyhow::Context;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

const CHECK: &str = "Account metadata unavailable.";
const LIMIT: usize = 256 * 1024;
static BUSY: Mutex<()> = Mutex::new(());

fn installed() -> Option<PathBuf> {
    #[cfg(windows)]
    let (base, rel) = (
        crate::process::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData).ok()?,
        "agy/bin/agy.exe",
    );
    #[cfg(unix)]
    let (base, rel) = (std::env::home_dir()?, ".local/bin/agy");
    if !base.is_absolute() {
        return None;
    }
    let candidate = base.canonicalize().ok()?.join(rel);
    (candidate.canonicalize().ok()? == candidate && candidate.is_file()).then_some(candidate)
}

fn fingerprint(path: &Path) -> Result<[u8; 32]> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_file() && (1..=512 * 1024 * 1024).contains(&m.len()),
        CHECK
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            m.mode() & 0o6022 == 0
                && m.mode() & 0o111 != 0
                && (m.uid() == 0 || m.uid() == unsafe { libc::geteuid() }),
            CHECK
        );
    }
    let mut hash = Sha256::new();
    ensure!(
        std::io::copy(&mut fs::File::open(path)?.take(m.len() + 1), &mut hash)? == m.len(),
        CHECK
    );
    Ok(hash.finalize().into())
}

fn command(path: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(path);
    // Never attach to a running server with another environment, project or account.
    // https://antigravity.google/docs/cli/reference/ and /cli/troubleshooting/
    cmd.env_clear()
        .args(args)
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .env("NO_COLOR", "1")
        .env("CI", "1");
    #[cfg(windows)]
    cmd.current_dir(crate::process::system(""));
    #[cfg(unix)]
    cmd.current_dir("/");
    for key in [
        "HOME",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "SystemRoot",
        "TEMP",
        "TMP",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd
}

fn bounded(output: impl Read) -> Result<String> {
    let mut bytes = Vec::new();
    output.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= LIMIT, CHECK);
    Ok(String::from_utf8(bytes)?)
}

#[cfg(windows)]
fn read(cmd: Command) -> Result<(Option<i32>, String)> {
    // The private Windows job closes on every return. Bound both pipes before
    // decoding, and never keep or surface raw diagnostic output.
    let (mut child, out, err) = crate::process::Child::piped(&cmd, None)?;
    drop(child.stdin.take());
    let stdout = thread::spawn(move || bounded(out));
    let stderr = thread::spawn(move || {
        std::io::copy(&mut err.take((LIMIT + 1) as u64), &mut std::io::sink())
    });
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if stdout.is_finished()
            && stderr.is_finished()
            && let Some(status) = child.try_wait()?
        {
            ensure!(stderr.join().ok().context(CHECK)?? <= LIMIT as u64, CHECK);
            return Ok((status.code(), stdout.join().ok().context(CHECK)??));
        }
        thread::sleep(Duration::from_millis(30));
    }
    anyhow::bail!(CHECK)
}

#[cfg(unix)]
fn read(mut cmd: Command) -> Result<(Option<i32>, String)> {
    use std::{os::unix::process::CommandExt, process::Stdio};
    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let output = child.stdout.take().context(CHECK)?;
    let reader = thread::spawn(move || bounded(output));
    let start = Instant::now();
    loop {
        if reader.is_finished()
            && let Some(status) = child.try_wait()?
        {
            return Ok((status.code(), reader.join().ok().context(CHECK)??));
        }
        if start.elapsed() >= Duration::from_secs(10) {
            // No wait/reap before killing the private group, so this PID cannot be recycled.
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.wait();
            anyhow::bail!(CHECK)
        }
        thread::sleep(Duration::from_millis(30));
    }
}

// Match the exact "agy models" rows documented at
// https://antigravity.google/docs/cli/headless/ . Exclude Orchestrator,
// custom labels, error messages and unrecognized aliases.
fn neon_efforts(text: &str) -> Vec<&'static str> {
    let mut levels = Vec::new();
    for line in text.lines() {
        let mut words = line.split_ascii_whitespace();
        let level = match words.next() {
            Some("gemini-4-neon-low") => "low",
            Some("gemini-4-neon-medium") => "medium",
            Some("gemini-4-neon-high") => "high",
            Some("gemini-4-neon-xhigh") => "xhigh",
            _ => continue,
        };
        if words.next() == Some("Gemini")
            && words.next() == Some("Neon")
            && words
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case(&format!("({level})")))
            && words.next().is_none()
            && !levels.contains(&level)
        {
            levels.push(level);
        }
    }
    levels
}

// A usage report is display data only. It cannot establish who pays.
fn json_received(text: &str) -> bool {
    fn usable(row: &Value) -> bool {
        row.as_object().is_some_and(|o| {
            !o.is_empty()
                && !o.contains_key("error")
                && !o.contains_key("errors")
                && o.get("status").is_none_or(|s| s == "SUCCESS")
        })
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(rows)) => !rows.is_empty() && rows.iter().all(usable),
        Ok(row) => usable(&row),
        Err(_) => false,
    }
}

// Project only the documented usage command's numeric limits and UTC timestamps.
// Do not forward account details, model names, custom labels or raw CLI output.
fn quota_rows(text: &str) -> Vec<Value> {
    let Ok(report) = serde_json::from_str::<Value>(text) else {
        return vec![];
    };
    let rows = report
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(std::slice::from_ref(&report));
    let timestamp = regex::Regex::new(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d{1,9})?Z$").unwrap();
    let mut limits = vec![];
    for row in rows {
        if row["status"] != "SUCCESS" || row["command"]["name"] != "usage" {
            continue;
        }
        let Some(groups) = row
            .pointer("/command/data/groups")
            .and_then(Value::as_array)
        else {
            continue;
        };
        for (index, group) in groups.iter().take(12).enumerate() {
            let Some(buckets) = group["buckets"].as_array() else {
                continue;
            };
            for bucket in buckets.iter().take(8) {
                let Some(left) = bucket["remaining_fraction"]
                    .as_f64()
                    .filter(|n| (0.0..=1.0).contains(n))
                else {
                    continue;
                };
                let label = match bucket["id"].as_str() {
                    Some("gemini-weekly" | "gemini-5h") => "Gemini".into(),
                    Some("3p-weekly" | "3p-5h") => "Claude / GPT".into(),
                    _ => format!("Group {}", index + 1),
                };
                let window = match bucket["window"].as_str() {
                    Some("5h") => "5h",
                    Some("weekly") => "Weekly",
                    _ => "Limit",
                };
                let reset = bucket["reset_time"]
                    .as_str()
                    .filter(|v| timestamp.is_match(v));
                limits.push(
                    json!({"label":format!("{label} · {window}"),"fraction":left,"reset":reset}),
                );
                if limits.len() >= 24 {
                    return limits;
                }
            }
        }
    }
    limits
}

fn inspect(mut run: impl FnMut(&[&str]) -> Result<(Option<i32>, String)>) -> Result<Value> {
    match run(&["--no-server", "login", "--status"])?.0 {
        Some(1) => return Ok(json!({"status":"signedOut"})),
        Some(0) => (),
        _ => anyhow::bail!(CHECK),
    }
    let efforts = match run(&["--no-server", "models"]) {
        Ok((Some(0), text)) if !text.trim().is_empty() => Some(neon_efforts(&text)),
        _ => None,
    };
    let report = run(&["--no-server", "usage", "--json"])
        .ok()
        .filter(|(code, text)| *code == Some(0) && json_received(text));
    let mut result = json!({"status":"signedIn","efforts":efforts,"report":report.is_some()});
    if let Some((_, text)) = report {
        let limits = quota_rows(&text);
        if !limits.is_empty() {
            result["limits"] = json!(limits);
        }
    }
    Ok(result)
}

pub(crate) fn authenticate(login: bool) -> Result<&'static str> {
    static AUTH: Mutex<()> = Mutex::new(());
    let _lock = AUTH.try_lock().ok().context(CHECK)?;
    let Some(path) = installed() else {
        return Ok("missing");
    };
    let hash = fingerprint(&path)?;
    let mut cmd = command(&path, &["--no-server"]);
    cmd.env_remove("CI");
    let signed_in = || {
        installed().as_ref() == Some(&path) && fingerprint(&path).ok() == Some(hash)
            && matches!(read(command(&path, &["--no-server","login","--status"])), Ok((Some(0), _)))
    };
    crate::provider_auth::confirm_with_status(cmd, "Antigravity", login, || {
        ensure!(installed().as_ref() == Some(&path) && fingerprint(&path)? == hash, CHECK);
        Ok(())
    }, Some(&signed_in))
}

pub(crate) fn check() -> Value {
    let Ok(_lock) = BUSY.try_lock() else {
        return json!({"status":"busy"});
    };
    let Some(path) = installed() else {
        return json!({"status":"missing"});
    };
    let Ok(hash) = fingerprint(&path) else {
        return json!({"status":"unknown"});
    };
    let accepted = rfd::MessageDialog::new().set_title("Check Google account metadata")
      .set_description(format!("Run the Antigravity CLI at {}?\n\nOnly continue if you trust this installation. It may contact Google to check login status, list models and read quota information. No project, prompt or API key will be supplied. Routing permissions will stay unchanged.",path.display()))
      .set_buttons(rfd::MessageButtons::YesNo).show() == rfd::MessageDialogResult::Yes;
    if !accepted {
        return json!({"status":"cancelled"});
    }
    inspect(|args| {
        ensure!(
            installed().as_ref() == Some(&path) && fingerprint(&path)? == hash,
            CHECK
        );
        read(command(&path, args))
    })
    .unwrap_or_else(|_| json!({"status":"unknown"}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usage_projection_keeps_only_valid_quota_and_reset_fields() {
        let report = json!({"status":"SUCCESS","command":{"name":"usage","data":{"groups":[
            {"name":"private","buckets":[
                {"id":"gemini-5h","window":"5h","remaining_fraction":0.78,"reset_time":"2027-01-03T14:38:34Z"},
                {"id":"private","window":"weekly","remaining_fraction":0,"reset_time":"private"},
                {"remaining_fraction":1.1},{"remaining_fraction":"private"}
            ]}
        ]}}});
        let result = inspect(|_| Ok((Some(0), report.to_string()))).unwrap();
        assert_eq!(
            result["limits"],
            json!([
                {"label":"Gemini · 5h","fraction":0.78,"reset":"2027-01-03T14:38:34Z"},
                {"label":"Group 1 · Weekly","fraction":0.0,"reset":null}
            ])
        );
        assert!(!result.to_string().contains("private"));
    }
    #[test]
    fn login_required_before_accessing_catalog_or_usage() {
        for code in [Some(1), Some(2), None] {
            let mut calls = 0;
            let reply = inspect(|args| {
                calls += 1;
                assert_eq!(args, ["--no-server", "login", "--status"]);
                Ok((code, "private".into()))
            });
            assert_eq!(calls, 1);
            if code == Some(1) {
                assert_eq!(reply.unwrap(), json!({"status":"signedOut"}))
            } else {
                assert!(reply.is_err())
            }
        }
    }
    #[test]
    fn only_three_fixed_commands_and_no_private_output_or_billing_claims() {
        for (model, report, efforts, received) in [
            (
                "gemini-4-neon-high   Gemini Neon (High)\nother",
                "[{\"account\":\"private\"}]",
                vec!["high"],
                true,
            ),
            (
                "gemini-4-neon-test",
                "{\"error\":\"private\"}",
                vec![],
                false,
            ),
            ("not available gemini-4-neon", "invalid", vec![], false),
        ] {
            let mut i = 0;
            let reply = inspect(|args| {
                let (expected, text): (&[&str], _) = match i {
                    0 => (&["--no-server", "login", "--status"], "private"),
                    1 => (&["--no-server", "models"], model),
                    2 => (&["--no-server", "usage", "--json"], report),
                    _ => unreachable!(),
                };
                i += 1;
                assert_eq!(args, expected);
                Ok((Some(0), text.into()))
            })
            .unwrap();
            assert_eq!(
                reply,
                json!({"status":"signedIn","efforts":efforts,"report":received})
            );
        }
    }

    #[test]
    fn exact_catalog_rows_exclude_aliases_denials_and_custom_labels() {
        let rows = "gemini-4-neon-xhigh   Gemini Neon (XHigh)\r\n\
                    gemini-4-neon-high    Gemini Neon (High)\n\
                    gemini-4-neon-medium  Gemini Neon (Medium)\n\
                    gemini-4-neon-low     Gemini Neon (Low)\n\
                    gemini-4-neon-high    Gemini Neon (High)";
        assert_eq!(neon_efforts(rows), ["xhigh", "high", "medium", "low"]);
        assert!(
            neon_efforts(
                "gemini-4-neon-high Gemini Neon (High) unavailable\n\
             gemini-4-neon-xhigh Gemini Neon (High)\n\
             gemini-4-neon-low Custom model\n\
             gemini-pro-orchestrator-neon Orchestrator (Neon)\n\
             gemini-4-neon\n\
             gemini-neon\n\
             gemini-4-neon-max Gemini Neon (Max)"
            )
            .is_empty()
        );
    }

    #[test]
    fn failures_cannot_supply_catalog_or_quota() {
        let status = inspect(|args| match args[1] {
            "login" => Ok((Some(0), String::new())),
            "models" => Ok((Some(1), "gemini-4-neon-high Gemini Neon (High)".into())),
            "usage" => Ok((Some(0), r#"{"status":"ERROR","plan":"Pro"}"#.into())),
            _ => unreachable!(),
        })
        .unwrap();
        assert_eq!(
            status,
            json!({"status":"signedIn","efforts":null,"report":false})
        );
        for raw in ["null", "{}", "[{}]", "[]", r#"[{"errors":[]}]"#, "private"] {
            assert!(!json_received(raw));
        }
    }

    #[test]
    fn rejects_oversized_and_invalid_utf8_without_returning_partial_output() {
        assert!(bounded(vec![b'a'; LIMIT].as_slice()).is_ok());
        assert!(bounded(vec![b'a'; LIMIT + 1].as_slice()).is_err());
        assert!(bounded([255_u8].as_slice()).is_err());
    }
}
