//! Only fixed provider pages and CLI verbs are accepted across IPC.
use anyhow::{Result, bail, ensure};
use std::{
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) fn run(root: &Path, provider: &str, action: &str) -> Result<&'static str> {
    let google = provider == "google-neon";
    ensure!(
        google || provider == "chatgpt-astra",
        "Unknown subscription"
    );
    if action == "install" {
        let url = if google {
            "https://antigravity.google/docs/getting-started/?app=antigravity&tab=cli"
        } else {
            "https://developers.openai.com/codex/cli/"
        };
        crate::creative_accounts::open_provider_page(url).map_err(anyhow::Error::msg)?;
        return Ok("opened");
    }
    let login = match action {
        "connect" => true,
        "disconnect" => false,
        _ => bail!("Unknown account action"),
    };
    if google {
        return crate::google_status::authenticate(login);
    }
    #[cfg(unix)]
    use crate::portable::account::authenticate;
    #[cfg(windows)]
    use crate::provider_host::authenticate;
    authenticate(root, login)
}

pub(crate) fn confirm(
    cmd: Command,
    name: &str,
    login: bool,
    before: impl FnOnce() -> Result<()>,
) -> Result<&'static str> {
    confirm_with_status(cmd, name, login, before, None)
}

pub(crate) fn confirm_with_status(
    mut cmd: Command,
    name: &str,
    login: bool,
    before: impl FnOnce() -> Result<()>,
    signed_in: Option<&dyn Fn() -> bool>,
) -> Result<&'static str> {
    let verb = if login {
        "Sign in through your browser"
    } else {
        "Sign out on this device"
    };
    let path = Path::new(cmd.get_program());
    ensure!(path.is_absolute() && path.is_file(), "CLI missing");
    let file = path.to_owned();
    let digest = || -> Result<_> {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        std::io::copy(&mut std::fs::File::open(&file)?, &mut hash)?;
        Ok(hash.finalize())
    };
    let original = digest()?;
    if rfd::MessageDialog::new().set_title(format!("{name} account"))
        .set_description(format!("{verb} using {}?\n\nOnly continue if you trust this installation. This changes the shared {name} CLI session for other apps too. No model task will run.", file.display()))
        .set_buttons(rfd::MessageButtons::YesNo).show() != rfd::MessageDialogResult::Yes {
        return Ok("cancelled");
    }
    ensure!(digest()? == original, "CLI changed");
    before()?;
    let connected = || login && signed_in.is_some_and(|check| check());
    if connected() {
        return Ok("done");
    }
    ensure!(digest()? == original, "CLI changed");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    #[cfg(unix)]
    {
        cmd.env("PATH", "/usr/local/bin:/usr/bin:/bin");
        for key in [
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "XAUTHORITY",
            "DBUS_SESSION_BUS_ADDRESS",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
    }
    let mut child = cmd
        .arg(if login { "login" } else { "logout" })
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    let mut probe = start;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(if status.success() { "done" } else { "failed" }),
            Ok(None) if start.elapsed() < Duration::from_secs(if login { 180 } else { 20 }) => {
                // Some CLI versions keep the interactive login process alive after browser approval.
                if signed_in.is_some() && login && probe.elapsed() >= Duration::from_secs(5) {
                    if connected() {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Ok("done");
                    }
                    probe = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(150))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok("failed");
            }
        }
    }
}

#[cfg(test)]
#[test]
fn reject_unknown_provider_or_verb_before_any_launch() {
    assert!(run(Path::new("."), "deepseek-api", "connect").is_err());
    assert!(run(Path::new("."), "google-neon", "login --anything").is_err());
}
