//! Linux only. The system parser sees anonymous, bounded UTF-8 input. Its
//! environment, cwd and arguments do not come from the workspace.
use super::*;
use std::{
    fs::File,
    io::{Read, Seek, Write},
    os::{
        fd::FromRawFd,
        unix::{fs::MetadataExt, process::CommandExt},
    },
    process::{Command, Stdio},
};

const CHECK: &str = r#"
import sys
try:
    compile(sys.stdin.buffer.read(16385).decode('utf-8'), '<input>', 'exec', dont_inherit=True)
except SyntaxError as error:
    print(error.lineno or 1, error.offset or 1)
    sys.exit(2)
"#;
const MISSING: &str = "Trusted system Python 3 is unavailable. Check the system installation.";
const FAILED: &str = "The system Python parser could not complete this check.";

pub(super) fn check(input: &str, cancel: &AtomicBool, deadline: Instant) -> Result<Option<String>> {
    ensure!(
        unsafe { libc::geteuid() != 0 && libc::geteuid() == libc::getuid() },
        "Use an ordinary desktop account."
    );
    let exe = Path::new("/usr/bin/python3")
        .canonicalize()
        .context(MISSING)?;
    ensure!(exe.parent() == Some(Path::new("/usr/bin")), MISSING);
    for path in exe.ancestors() {
        let m = path.symlink_metadata().context(MISSING)?;
        ensure!(
            m.uid() == 0
                && m.mode() & 0o6022 == 0
                && if path == exe {
                    m.is_file() && m.mode() & 0o111 != 0
                } else {
                    m.is_dir()
                },
            MISSING
        )
    }
    let fd = unsafe { libc::memfd_create(c"syntax-check".as_ptr(), libc::MFD_CLOEXEC) };
    ensure!(fd >= 0, FAILED);
    let mut file = unsafe { File::from_raw_fd(fd) };
    file.write_all(input.as_bytes())?;
    file.rewind()?;
    let mut cmd = Command::new(exe);
    cmd.args(["-I", "-S", "-B", "-c", CHECK])
        .current_dir("/")
        .env_clear()
        .stdin(Stdio::from(file))
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: only async-signal-safe resource operations between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            for (resource, max) in [
                (libc::RLIMIT_CORE, 0),
                (libc::RLIMIT_FSIZE, 0),
                (libc::RLIMIT_CPU, 2),
                (libc::RLIMIT_AS, 192 * 1024 * 1024),
            ] {
                let limit = libc::rlimit {
                    rlim_cur: max,
                    rlim_max: max,
                };
                if libc::setrlimit(resource, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let until = deadline.min(Instant::now() + Duration::from_secs(3));
    ensure!(
        !cancel.load(Ordering::Acquire) && Instant::now() < until,
        "Check stopped."
    );
    let mut child = cmd.spawn().context(FAILED)?;
    loop {
        if cancel.load(Ordering::Acquire) || Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Python check stopped or exceeded three seconds.")
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(None),
            Ok(Some(status)) if status.code() == Some(2) => {
                let mut output = String::new();
                child
                    .stdout
                    .take()
                    .context(FAILED)?
                    .take(33)
                    .read_to_string(&mut output)?;
                let mut parts = output.split_whitespace();
                let line = parts
                    .next()
                    .and_then(|s| s.parse::<u16>().ok())
                    .context(FAILED)?;
                let column = parts
                    .next()
                    .and_then(|s| s.parse::<u16>().ok())
                    .context(FAILED)?;
                ensure!(parts.next().is_none() && output.len() < 33, FAILED);
                return Ok(Some(format!(
                    "Python syntax error at line {line}, column {column}."
                )));
            }
            Ok(Some(_)) => anyhow::bail!(FAILED),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!(FAILED)
            }
        }
    }
}
