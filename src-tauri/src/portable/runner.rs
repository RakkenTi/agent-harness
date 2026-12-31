//! One cancellable CLI process group, with bounded input, output and lifetime.
use super::*;
use std::{
    env,
    io::{Read, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{MetadataExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(crate) fn folder(path: &Path, profile: &Path) -> Result<(String, String)> {
    let path = path.canonicalize()?;
    let home = env::var_os("HOME").context("Missing home directory.")?;
    ensure!(
        path.is_dir()
            && path.starts_with("/")
            && path.parent().is_some()
            && !Path::new(&home).starts_with(&path)
            && !profile.starts_with(&path)
            && !path.starts_with(profile),
        "Choose an individual project, outside the app data folder."
    );
    let name = path.to_str().context("Use a UTF-8 folder name.")?;
    ensure!(
        !secrets::private(name) && !name.chars().any(char::is_control),
        "This folder cannot be used."
    );
    let m = fs::metadata(&path)?;
    Ok((name.into(), format!("{}:{}", m.dev(), m.ino())))
}

pub(super) fn directories() -> Vec<PathBuf> {
    let mut dirs: Vec<_> = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"]
        .map(PathBuf::from)
        .into();
    if let Some(path) = env::var_os("PATH") {
        dirs.extend(env::split_paths(&path));
    }
    dirs.retain(|dir| {
        dir.is_absolute()
            && fs::metadata(dir).is_ok_and(|m| {
                m.is_dir()
                    && (m.uid() == 0 || m.uid() == unsafe { libc::geteuid() })
                    && m.mode() & 0o002 == 0
            })
    });
    dirs
}
pub(super) fn cli(project: &Path) -> Option<PathBuf> {
    directories()
        .into_iter()
        .filter_map(|dir| dir.join("codex").canonicalize().ok())
        .find(|p| {
            !p.starts_with(project)
                && p.to_str()
                    .is_some_and(|name| !name.chars().any(char::is_control))
                && fs::metadata(p).is_ok_and(|m| {
                    m.is_file()
                        && (m.uid() == 0 || m.uid() == unsafe { libc::geteuid() })
                        && m.mode() & 0o111 != 0
                        && m.mode() & 0o022 == 0
                })
        })
}

struct Running {
    child: Child,
    reaped: bool,
}
impl Drop for Running {
    fn drop(&mut self) {
        // The unreaped leader reserves this group ID even if a descendant
        // inherited the output pipe and the leader already exited.
        if !self.reaped {
            unsafe {
                libc::kill(-(self.child.id() as i32), libc::SIGKILL);
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

const LAUNCH: &str = "Could not start read-only Codex. Check the CLI installation.";
const CANCELLED: &str = "Request stopped.";

pub(super) fn execute(
    r: &Request,
    exe: &Path,
    profile: &Path,
    stop: &AtomicBool,
) -> std::result::Result<String, &'static str> {
    execute_scoped(r, exe, profile, stop, Path::new(&r.path))
}

pub(super) fn execute_scoped(
    r: &Request,
    exe: &Path,
    profile: &Path,
    stop: &AtomicBool,
    original: &Path,
) -> std::result::Result<String, &'static str> {
    execute_selected(r, exe, profile, stop, original, None, &mut Meter::default())
}

pub(super) fn execute_selected(
    r: &Request,
    exe: &Path,
    profile: &Path,
    stop: &AtomicBool,
    original: &Path,
    selector: Option<&str>,
    meter: &mut Meter,
) -> std::result::Result<String, &'static str> {
    let path = Path::new(&r.path);
    let mut input = tempfile::tempfile().map_err(|_| LAUNCH)?;
    input
        .write_all(r.prompt.as_bytes())
        .and_then(|_| input.rewind())
        .map_err(|_| LAUNCH)?;
    let mut cmd = Command::new(exe);
    let dirs = directories().into_iter().filter(|d| {
        d.canonicalize()
            .is_ok_and(|v| !v.starts_with(path) && !v.starts_with(original))
    });
    cmd.args(&ARGS[..ARGS.len() - 1]);
    if let Some(level) = selector {
        crate::provider_host::restrict(&mut cmd);
        cmd.args(["--model", "gpt-6.3-astra", "--effort", level]);
    }
    cmd.arg("-")
        .stdin(Stdio::from(input))
        .env_clear()
        .env("PATH", env::join_paths(dirs).map_err(|_| LAUNCH)?);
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
            cmd.env(key, value);
        }
    }
    if stop.load(Ordering::Acquire) {
        return Err(CANCELLED);
    }
    if !folder(path, profile).is_ok_and(|(p, i)| p == r.path && i == r.identity)
        || cli(path).as_deref() != Some(exe)
        || cli(original).as_deref() != Some(exe)
    {
        return Err("The project folder or CLI changed. Choose it again.");
    }
    // Pin the directory the user chose across the final path check and
    // exec. No shell, textual command expansion or project-provided PATH.
    let directory = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| LAUNCH)?;
    let meta = directory.metadata().map_err(|_| LAUNCH)?;
    if !meta.is_dir() || format!("{}:{}", meta.dev(), meta.ino()) != r.identity {
        return Err("Project identity changed. Choose the folder again.");
    }
    // SAFETY: fchdir is async-signal-safe. Keep the directory FD owned by
    // the closure until exec closes it, and never allocate in the child.
    unsafe {
        cmd.pre_exec(move || {
            if libc::fchdir(directory.as_raw_fd()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    monitor(cmd, stop, Duration::from_secs(180), meter)
}

#[cfg(test)]
fn supervise(
    cmd: Command,
    stop: &AtomicBool,
    limit: Duration,
) -> std::result::Result<String, &'static str> {
    monitor(cmd, stop, limit, &mut Meter::default())
}

fn monitor(
    mut cmd: Command,
    stop: &AtomicBool,
    limit: Duration,
    meter: &mut Meter,
) -> std::result::Result<String, &'static str> {
    const IO: &str = "Could not read the Codex response.";
    if stop.load(Ordering::Acquire) {
        return Err(CANCELLED);
    }
    let child = cmd
        .process_group(0)
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| LAUNCH)?;
    let mut running = Running {
        child,
        reaped: false,
    };
    let mut output = running.child.stdout.take().ok_or(IO)?;
    let fd = output.as_raw_fd();
    // Only the parent's pipe reader is nonblocking. Check cancellation
    // and deadline even for a child that stays silent or floods stdout.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(IO);
    }
    let start = Instant::now();
    let mut stdout = Vec::new();
    let mut buf = [0; 16384];
    let mut eof = false;
    loop {
        if stop.load(Ordering::Acquire) {
            return Err(CANCELLED);
        }
        if start.elapsed() >= limit {
            return Err("Stopped after the three-minute limit.");
        }
        if !eof {
            match output.read(&mut buf) {
                Ok(0) => eof = true,
                Ok(n) => {
                    if stdout.len() + n > 4 * 1024 * 1024 {
                        return Err("Stopped at the CLI output limit.");
                    }
                    stdout.extend_from_slice(&buf[..n]);
                    continue;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => return Err(IO),
            }
        }
        if eof && let Some(status) = running.child.try_wait().map_err(|_| IO)? {
            running.reaped = true;
            if !status.success() {
                return Err(
                    "Codex failed. Check CLI version, sign-in, capacity and read-only sandbox support.",
                );
            }
            return answer_with_usage(&stdout, meter);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.env_clear()
            .current_dir("/")
            .stdin(Stdio::null())
            .args(["-c", script]);
        cmd
    }
    #[test]
    fn bounded_cli_monitor_observes_exit_and_stops_silent_groups() {
        let stop = AtomicBool::new(false);
        let answer = fixture(
            r#"echo '{"type":"item.completed","item":{"type":"agent_message","text":"ready"}}'
echo '{"type":"turn.completed"}'"#,
        );
        assert_eq!(
            supervise(answer, &stop, Duration::from_secs(5)).unwrap(),
            "ready"
        );
        assert!(supervise(fixture("exit 2"), &stop, Duration::from_secs(5)).is_err());
        let start = Instant::now();
        let timeout = supervise(
            fixture("/bin/sleep 20 & wait"),
            &stop,
            Duration::from_millis(100),
        );
        assert!(timeout.unwrap_err().contains("limit"));
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                stop.store(true, Ordering::Release);
            });
            assert_eq!(
                supervise(fixture("/bin/sleep 20"), &stop, Duration::from_secs(5)),
                Err(CANCELLED)
            );
        });
    }
}
