//! Fedora only. Secrets and body use stdin with no shell, inherited proxy,
//! user curl config, stderr forwarding or sensitive command line arguments.
use super::*;
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    thread,
};
const STORE: &str = "/usr/bin/secret-tool";
const CURL: &str = "/usr/bin/curl";

fn perform(mut cmd: Command, body: Vec<u8>, limit: usize, wait: Duration) -> Result<Vec<u8>> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().context("Missing pipe.")?;
    let output = child.stdout.take().context("Missing response pipe.")?;
    let writer = thread::spawn(move || input.write_all(&body));
    let reader = thread::spawn(move || {
        let mut data = Vec::new();
        output
            .take(limit as u64 + 1)
            .read_to_end(&mut data)
            .map(|_| data)
    });
    let start = Instant::now();
    loop {
        if start.elapsed() >= wait {
            let _ = child.kill();
            let _ = child.wait();
            bail!("The system helper took too long.");
        }
        if let Some(status) = child.try_wait()?
            && reader.is_finished()
            && writer.is_finished()
        {
            ensure!(
                status.success(),
                "System helper unavailable or refused the operation."
            );
            writer
                .join()
                .map_err(|_| anyhow::anyhow!("Could not send request."))??;
            let data = reader
                .join()
                .map_err(|_| anyhow::anyhow!("Could not receive response."))??;
            ensure!(data.len() <= limit, "Helper response too large.");
            return Ok(data);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

pub(super) const STORAGE: &str = if cfg!(target_os = "linux") {
    "Secret Service"
} else {
    "Unavailable"
};
pub(super) fn vault(action: &str, scope: &str, input: Vec<u8>) -> Result<Vec<u8>> {
    ensure!(
        cfg!(target_os = "linux") && matches!(action, "store" | "clear" | "lookup"),
        VAULT
    );
    let mut cmd = Command::new(STORE);
    cmd.env_clear();
    for key in [
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_RUNTIME_DIR",
        "HOME",
        "LANG",
        "DISPLAY",
        "WAYLAND_DISPLAY",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.arg(action);
    if action == "store" {
        cmd.arg("--label=Agent Harness Desktop direct API");
    }

    cmd.args([
        "application",
        "dev.agentharness.universal",
        "direct-api",
        scope,
    ]);
    perform(cmd, input, 2048, Duration::from_secs(12))
}

fn config(key: &str, body: &[u8]) -> Result<Vec<u8>> {
    ensure!(valid_key(key), VAULT);
    let mut config = format!("header = \"Authorization: Bearer {key}\"\n");
    if !body.is_empty() {
        config.push_str("data-raw = ");
        config.push_str(&serde_json::to_string(std::str::from_utf8(body)?)?);
        config.push('\n');
    }
    Ok(config.into_bytes())
}

pub(super) fn send(endpoint: Endpoint, key: &str, body: &[u8]) -> Result<(u32, Vec<u8>)> {
    ensure!(cfg!(target_os = "linux"), VAULT);
    let mut command = Command::new(CURL);
    let uri = format!("https://{}{}", endpoint.host(), endpoint.path());
    command.env_clear().args([
        "--disable",
        "--silent",
        "--globoff",
        "--proto",
        "=https",
        "--noproxy",
        "*",
        "--max-redirs",
        "0",
        "--connect-timeout",
        "4",
        "--max-time",
        "12",
        "--max-filesize",
        &MAX_RESPONSE.to_string(),
        "--request",
        endpoint.verb(),
        "--header",
        "Content-Type: application/json",
        "--header",
        "Accept: application/json",
        "--write-out",
        "\n%{http_code}",
        "--config",
        "-",
        "--url",
        &uri,
    ]);
    let mut out = perform(
        command,
        config(key, body)?,
        MAX_RESPONSE + 4,
        Duration::from_secs(14),
    )?;
    ensure!(
        out.len() >= 4 && out[out.len() - 4] == b'\n',
        "Missing response status."
    );
    let status = std::str::from_utf8(&out[out.len() - 3..])?.parse::<u32>()?;
    out.truncate(out.len() - 4);
    Ok((status, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn curl_parameters_cannot_be_added_through_text_or_key() -> Result<()> {
        let fake = "f".repeat(30);
        assert!(config(&(fake.clone() + "\nurl=other"), &[]).is_err());
        assert_eq!(String::from_utf8(config(&fake, &[])?)?.lines().count(), 1);
        let raw = serde_json::to_vec(&json!({"input":"\"\nurl = other\n\\\n"}))?;
        assert_eq!(String::from_utf8(config(&fake, &raw)?)?.lines().count(), 2);
        Ok(())
    }
}
