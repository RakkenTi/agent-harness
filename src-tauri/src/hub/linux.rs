//! Fedora path. No shell, provider credentials, user curl config, proxy or command-line secrets.
use super::*;
use std::{
    fs,
    io::{Read, Write},
    process::{Command, Stdio},
    thread,
};
const STORE: &str = "/usr/bin/secret-tool";
const CURL: &str = "/usr/bin/curl";
const REF: &str = "hub-device.bin";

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

fn service(root: &Path, action: &str, id: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
    use sha2::{Digest, Sha256};
    let profile = format!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()));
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
        cmd.arg("--label=Agent Harness Desktop Hub");
    }
    cmd.args([
        "application",
        "dev.agentharness.universal",
        "profile",
        &profile,
        "device",
        id,
    ]);
    perform(cmd, bytes, 16384, Duration::from_secs(12))
}
fn reference(root: &Path) -> Result<Option<String>> {
    let path = root.join(REF);
    let info = match fs::symlink_metadata(&path) {
        Ok(info) => info,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        info.is_file() && info.len() == 32,
        "Invalid pairing reference."
    );
    let id = fs::read_to_string(path)?;
    ensure!(key(&id), "Invalid pairing reference.");
    Ok(Some(id))
}
pub(super) fn load(root: &Path) -> Result<Option<Account>> {
    let Some(id) = reference(root)? else {
        return Ok(None);
    };
    let secret = service(root, "lookup", &id, Vec::new())?;
    let account: Account = serde_json::from_slice(&secret)?;
    ensure!(account.id == id, "Unexpected credential.");
    Ok(Some(account))
}
pub(super) fn store(root: &Path, account: &Account) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(root)?;
    file.write_all(account.id.as_bytes())?;
    file.as_file().sync_all()?;
    service(root, "store", &account.id, serde_json::to_vec(account)?)?;
    if file.persist_noclobber(root.join(REF)).is_err() {
        let _ = service(root, "clear", &account.id, Vec::new());
        bail!("Could not persist the device reference.");
    }
    Ok(())
}
pub(super) fn erase(root: &Path) -> Result<()> {
    if let Some(id) = reference(root)? {
        service(root, "clear", &id, Vec::new())?;
        fs::remove_file(root.join(REF))?;
    }
    Ok(())
}

fn config(token: Option<&str>, body: &[u8]) -> Result<Vec<u8>> {
    let mut config = String::new();
    if let Some(value) = token {
        ensure!(opaque(value, 43), "Invalid device credential.");
        config.push_str(&format!("header = \"Authorization: Bearer {value}\"\n"));
    }
    // The JSON payload is already compact. Escaping the second layer ensures
    // newlines and quotes in task text never become curl config directives.
    config.push_str("data-raw = ");
    config.push_str(&serde_json::to_string(std::str::from_utf8(body)?)?);
    config.push('\n');
    Ok(config.into_bytes())
}
pub(super) fn post(
    url: &tauri::Url,
    op: &str,
    token: Option<&str>,
    body: &[u8],
) -> Result<(u32, Vec<u8>)> {
    let mut command = Command::new(CURL);
    let uri = url.join(&format!("/api/v1/{op}"))?;
    let scheme = if url.scheme() == "https" {
        "=https"
    } else {
        "=http"
    };
    command.env_clear().args([
        "--disable",
        "--silent",
        "--globoff",
        "--proto",
        scheme,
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
        "POST",
        "--header",
        "Content-Type: application/json",
        "--header",
        "Accept: application/json",
        "--write-out",
        "\n%{http_code}",
        "--config",
        "-",
        "--url",
        uri.as_str(),
    ]);
    let mut out = perform(
        command,
        config(token, body)?,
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
    fn payload_stays_one_quoted_line() -> Result<()> {
        let raw = serde_json::to_vec(&json!({"text":"quote \"\noutput = nowhere\n\\"}))?;
        let token = "x".repeat(43);
        let cfg = String::from_utf8(config(Some(&token), &raw)?)?;
        assert_eq!(cfg.lines().count(), 2);
        assert!(config(Some("x\n"), &raw).is_err());
        Ok(())
    }

    #[test]
    fn timed_out_child_returns_without_exposing_output() -> Result<()> {
        // Run only this test binary's test listing. Never touch curl or Secret Service.
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.arg("--list");
        let error = perform(cmd, Vec::new(), 1024, Duration::ZERO).unwrap_err();
        assert_eq!(error.to_string(), "The system helper took too long.");
        Ok(())
    }
}
