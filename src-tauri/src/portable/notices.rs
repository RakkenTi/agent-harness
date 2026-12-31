//! Session-only opt-in. The notification helper gets fixed labels and counts.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
use anyhow::{Result, ensure};
use serde::Deserialize;

pub(super) const UNAVAILABLE: &str =
    "Desktop alerts unavailable. Check Changes for saved work and usage holds.";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Request {
    Enable,
    Disable,
    Show {
        held: u8,
        proposals: u8,
        review: u8,
        verified: u8,
    },
}

fn summary(held: u8, proposals: u8, review: u8, verified: u8) -> Result<String> {
    let mut lines = Vec::new();
    for (n, label) in [
        (held, "Usage holds"),
        (proposals, "Saved proposals"),
        (review, "Changes ready for review"),
        (verified, "Coverage verified at last check"),
    ] {
        ensure!(n <= 32, "Invalid alert count.");
        if n > 0 {
            lines.push(format!("{label} · {n}"));
        }
    }
    ensure!(!lines.is_empty(), "Empty alert.");
    Ok(lines.join("\n"))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn handle(_: Request) -> Result<bool> {
    anyhow::bail!(UNAVAILABLE)
}

#[cfg(target_os = "linux")]
pub(super) use linux::handle;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        fs,
        io::Read,
        os::unix::{
            fs::{FileTypeExt, MetadataExt},
            process::CommandExt,
        },
        process::{Command, Stdio},
        sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        time::{Duration, Instant},
    };

    static ENABLED: AtomicBool = AtomicBool::new(false);
    static GENERATION: AtomicU64 = AtomicU64::new(0);

    fn helper() -> Result<Command> {
        let path = "/usr/bin/notify-send";
        let file = fs::symlink_metadata(path)?;
        ensure!(
            file.is_file()
                && file.uid() == 0
                && file.mode() & 0o6022 == 0
                && file.mode() & 0o111 != 0
        );
        let uid = unsafe { libc::geteuid() };
        let runtime = format!("/run/user/{uid}");
        let bus = format!("{runtime}/bus");
        let dir = fs::symlink_metadata(&runtime)?;
        let socket = fs::symlink_metadata(&bus)?;
        ensure!(
            uid != 0
                && dir.is_dir()
                && dir.uid() == uid
                && dir.mode() & 0o077 == 0
                && socket.file_type().is_socket()
                && socket.uid() == uid
        );
        let mut command = Command::new(path);
        command
            .env_clear()
            .current_dir("/")
            .env("LC_ALL", "C.UTF-8")
            .env("XDG_RUNTIME_DIR", runtime)
            .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={bus}"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // A daemon may ignore the requested expiry. Don't leave --wait behind
        // when the workspace exits before the bounded wait below finishes.
        let parent = std::process::id();
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::getppid() as u32 != parent {
                    return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
        Ok(command)
    }

    fn call(command: &mut Command, generation: u64, seconds: u64) -> Result<Option<String>> {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut child = command.spawn()?;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    ensure!(status.success());
                    let mut output = String::new();
                    if let Some(pipe) = child.stdout.take() {
                        pipe.take(16_384).read_to_string(&mut output)?;
                    }
                    return Ok(Some(output));
                }
                Ok(None) if Instant::now() < deadline && GENERATION.load(SeqCst) == generation => {
                    std::thread::sleep(Duration::from_millis(150));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(None);
                }
            }
        }
    }

    pub(crate) fn handle(request: Request) -> Result<bool> {
        let generation = GENERATION.fetch_add(1, SeqCst).wrapping_add(1);
        match request {
            Request::Disable => ENABLED.store(false, SeqCst),
            Request::Enable => {
                let help = call(helper()?.arg("--help"), generation, 3)?.unwrap_or_default();
                ensure!(
                    help.contains("--action")
                        && help.contains("--wait")
                        && GENERATION.load(SeqCst) == generation
                );
                ENABLED.store(true, SeqCst);
            }
            Request::Show {
                held,
                proposals,
                review,
                verified,
            } => {
                ensure!(ENABLED.load(SeqCst));
                let text = summary(held, proposals, review, verified)?;
                let result = call(
                    helper()?.args([
                        "--app-name=Agent Harness Desktop",
                        "--urgency=normal",
                        "--expire-time=12000",
                        "--action=inspect=Inspect changes",
                        "--wait",
                        "Agent Harness Desktop",
                        &text,
                    ]),
                    generation,
                    20,
                )?;
                return Ok(ENABLED.load(SeqCst)
                    && GENERATION.load(SeqCst) == generation
                    && result.is_some_and(|v| v.trim() == "inspect"));
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_alerts_only_accept_known_counts_without_any_user_text() -> Result<()> {
        let input = r#"{"op":"show","held":1,"proposals":2,"review":0,"verified":0}"#;
        let _: Request = serde_json::from_str(input)?;
        assert!(
            serde_json::from_str::<Request>(&input.replace("1,", r#"1,"title":"private","#))
                .is_err()
        );
        assert!(serde_json::from_str::<Request>(&input.replace("2,", "-1,")).is_err());
        assert!(summary(0, 0, 0, 0).is_err());
        assert!(summary(33, 0, 0, 0).is_err());
        assert_eq!(summary(1, 2, 0, 0)?, "Usage holds · 1\nSaved proposals · 2");
        assert_eq!(summary(0, 0, 0, 1)?, "Coverage verified at last check · 1");
        Ok(())
    }
}
