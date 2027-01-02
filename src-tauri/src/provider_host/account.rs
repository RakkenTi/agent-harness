use super::*;
use crate::process::{self, Managed};
use anyhow::{Context, ensure};
use std::{
    io::Write,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

struct Sample {
    root: PathBuf,
    valid_until: i64,
    offers: Vec<Evidence>,
    summary: Value,
}
static LAST: Mutex<Option<Sample>> = Mutex::new(None);
static PROBE: Mutex<()> = Mutex::new(());
pub(crate) fn cached(root: &Path, at: i64) -> Vec<Evidence> {
    LAST.lock()
        .ok()
        .and_then(|guard| {
            guard
                .as_ref()
                .filter(|s| s.root == root && at < s.valid_until)
                .map(|s| s.offers.clone())
        })
        .unwrap_or_default()
}

/// No account identifiers, tokens, raw diagnostics or balance details leave this function.
fn read() -> Result<(Vec<Evidence>, Value)> {
    let exe = process::find("codex").context("Missing CLI")?;
    let mut cmd = process::hidden(exe);
    cmd.current_dir(process::system(""))
        .args(["app-server", "--disable", "multi_agent_v2"]);
    super::restrict(&mut cmd);
    let mut process = Managed::launch(&mut cmd)?;
    let mut input = process.child.stdin.take().context("No input")?;
    let mut send = |v: Value| -> Result<()> {
        serde_json::to_writer(&mut input, &v)?;
        input.write_all(b"\n")?;
        input.flush()?;
        Ok(())
    };
    send(
        json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"agent_harness","version":env!("CARGO_PKG_VERSION")}}}),
    )?;
    let mut responses = [Value::Null, Value::Null, Value::Null, Value::Null];
    let end = Instant::now() + Duration::from_secs(10);
    for _ in 0..128 {
        let left = end.saturating_duration_since(Instant::now());
        ensure!(!left.is_zero(), "Account check timed out");
        let (stderr, line) = process.lines.recv_timeout(left)?;
        if stderr {
            continue;
        }
        let v: Value = serde_json::from_str(&line)?;
        if v.get("method").is_some() {
            ensure!(v["id"].is_null(), "Unexpected server request");
            continue;
        }
        let Some(id) = v["id"].as_u64().filter(|id| (1..=4).contains(id)) else {
            continue;
        };
        ensure!(
            v["result"].is_object() && responses[id as usize - 1].is_null(),
            "Unconfirmed account"
        );
        responses[id as usize - 1] = v["result"].clone();
        if id == 1 {
            send(json!({"method":"initialized"}))?;
            send(json!({"id":2,"method":"account/read","params":{"refreshToken":false}}))?;
        } else if id == 2 {
            ensure!(
                v["result"]["account"]["type"] == "chatgpt",
                "Sign in with ChatGPT"
            );
            send(json!({"id":3,"method":"account/rateLimits/read","params":{}}))?;
            send(json!({"id":4,"method":"model/list","params":{"limit":100}}))?;
        }
        if responses.iter().all(Value::is_object) {
            let selectors = responses[3]["data"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|item| item["model"] == crate::codex::MODEL && item["hidden"] != true)
                .flat_map(|m| {
                    m["supportedReasoningEfforts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                })
                .filter_map(|m| m["reasoningEffort"].as_str().map(str::to_owned))
                .collect::<Vec<_>>();
            return Ok(subscription(
                &responses[1],
                &responses[2],
                &selectors,
                now(),
            ));
        }
    }
    anyhow::bail!("Incomplete account data")
}

pub(crate) fn authenticate(_root: &Path, login: bool) -> Result<&'static str> {
    let _lock = PROBE.try_lock().ok().context("Busy")?;
    let Some(path) = process::find("codex").filter(|p| p.is_absolute()) else {
        return Ok("missing");
    };
    let mut cmd = process::hidden(&path);
    cmd.current_dir(process::system(""));
    super::restrict(&mut cmd);
    crate::provider_auth::confirm(cmd, "Codex", login, || {
        *LAST.lock().ok().context("Busy")? = None;
        Ok(())
    })
}

pub(crate) fn refresh(root: &Path, force: bool) -> Result<Value> {
    let _probe = PROBE
        .lock()
        .map_err(|_| anyhow::anyhow!("Account check interrupted."))?;
    if !force
        && let Some(s) = LAST.lock().ok().and_then(|guard| {
            guard
                .as_ref()
                .filter(|s| s.root == root && s.valid_until > now())
                .map(|s| s.summary.clone())
        })
    {
        return Ok(s);
    }
    let (offers,summary)=read().unwrap_or_else(|_| {
        let (out,_)=subscription(&Value::Null,&Value::Null,&[],now());
        (out,json!({"status":"Could not confirm the ChatGPT account, limits and catalog. Check CLI sign-in.","windows":[],"checkedAt":now()}))
    });
    let valid_until = offers
        .iter()
        .map(|e| e.valid_until)
        .min()
        .unwrap_or_default();
    *LAST
        .lock()
        .map_err(|_| anyhow::anyhow!("Account cache interrupted."))? = Some(Sample {
        root: root.into(),
        valid_until,
        offers,
        summary: summary.clone(),
    });
    Ok(summary)
}

#[cfg(test)]
#[test]
#[ignore = "Requires an existing signed-in ChatGPT account. No prompts or project files."]
fn account_metadata_only() -> Result<()> {
    let (offers, summary) = read()?;
    println!(
        "{} | windows {} | selectable {}",
        summary["status"],
        summary["windows"].as_array().unwrap().len(),
        offers
            .iter()
            .filter(|e| e.status == Availability::Ready)
            .count()
    );
    Ok(())
}
