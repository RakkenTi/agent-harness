//! A disposable, offline stdio server. The caller verifies the signed package
//! before handing over bytes. Only the staged executable is granted access.
use super::{Manifest, protocol};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

const FAILED: &str = "The extension could not start in an isolated offline workspace.";

pub(super) fn run(
    binary: &[u8],
    manifest: &Manifest,
    call: Option<(&str, &Value, bool)>,
    check: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    check()?;
    ensure!(
        !binary.is_empty()
            && binary.len() <= 8 * 1024 * 1024
            && super::package::digest(binary) == manifest.sha256,
        "The signed extension changed."
    );
    #[cfg(any(windows, target_os = "linux"))]
    {
        let answer = launch(binary, manifest, call, check)?;
        check()?;
        Ok(answer)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = call;
        anyhow::bail!("Offline MCP isolation is unavailable on this platform.")
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn stage(path: &Path, binary: &[u8]) -> Result<File> {
    let mut create = File::options();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Keep the staging file read-only and non-executable on the host,
        // even with a permissive login umask.
        create.mode(0o400);
    }
    create
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(binary)?;
    let mut file = crate::local_model::open_local(path)?;
    ensure!(file.metadata()?.len() == binary.len() as u64, FAILED);
    let mut buf = [0; 16384];
    for part in binary.chunks(buf.len()) {
        file.read_exact(&mut buf[..part.len()])?;
        ensure!(&buf[..part.len()] == part, FAILED);
    }
    Ok(file)
}

#[cfg(any(windows, target_os = "linux"))]
fn bounded_reader(
    stdout: impl Read + Send + 'static,
    tx: std::sync::mpsc::SyncSender<(bool, String)>,
) -> Result<()> {
    use std::io::{BufRead, BufReader};
    // The bound applies before line parsing, even if the peer omits newlines.
    std::thread::Builder::new().spawn(move || {
        let mut stream = BufReader::new(stdout.take(131073));
        loop {
            let mut line = Vec::new();
            if stream.read_until(b'\n', &mut line).is_err() || line.last() != Some(&b'\n') {
                break;
            }
            let Ok(text) = String::from_utf8(line) else {
                break;
            };
            if tx.send((false, text)).is_err() {
                break;
            }
        }
    })?;
    Ok(())
}

#[cfg(windows)]
fn launch(
    binary: &[u8],
    manifest: &Manifest,
    call: Option<(&str, &Value, bool)>,
    check: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    use crate::process::{Isolation, Managed};
    ensure!(
        binary.starts_with(b"MZ"),
        "Select a native Windows extension."
    );
    let boundary = Isolation::new()?;
    let bundle = tempfile::tempdir()?;
    let home = tempfile::tempdir()?;
    boundary.initialize(&bundle, false)?;
    boundary.initialize(&home, true)?;
    check()?;
    let path = bundle.path().join("server.exe");
    // open_local rejects reparse points and holds a read-only sharing lock.
    // Drop the kill-on-close job before releasing the executable or sandbox.
    let _held = stage(&path, binary).context(FAILED)?;
    let mut cmd = boundary.command(&path, home.path());
    for key in [
        "PATH",
        "PATHEXT",
        "COMSPEC",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
    ] {
        cmd.env_remove(key);
    }
    check()?;
    let (child, stdout, stderr) =
        crate::process::Child::piped(&cmd, Some(&boundary)).context(FAILED)?;
    let (tx, lines) = std::sync::mpsc::sync_channel(2);
    let mut session = Managed { child, lines };
    let writer = session.child.stdin.take().context(FAILED)?;
    bounded_reader(stdout, tx)?;
    // Discard diagnostics like the Linux host. A noisy process cannot keep
    // the RPC reader alive or allocate unbounded buffers.
    std::thread::Builder::new().spawn(move || {
        let _ = std::io::copy(&mut stderr.take(131072), &mut std::io::sink());
    })?;
    protocol::exchange(writer, &session.lines, manifest, call, check)
}

#[cfg(target_os = "linux")]
fn launch(
    binary: &[u8],
    manifest: &Manifest,
    call: Option<(&str, &Value, bool)>,
    check: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    use std::{
        fs,
        io::Seek,
        os::{
            fd::AsRawFd,
            unix::{
                fs::{MetadataExt, PermissionsExt},
                process::CommandExt,
            },
        },
        process::{Child, Command, Stdio},
        sync::mpsc,
    };
    const BWRAP: &str = "/usr/bin/bwrap";
    ensure!(
        binary.starts_with(b"\x7fELF"),
        "Select a native Linux extension."
    );
    let m = fs::symlink_metadata(BWRAP).context("The system bubblewrap package is required.")?;
    ensure!(
        m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0 && m.mode() & 0o111 != 0,
        FAILED
    );

    let bundle = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")?;
    let mut file = stage(&bundle.path().join("server"), binary).context(FAILED)?;
    file.rewind()?;
    let fd = file.as_raw_fd();
    ensure!(fd > 2, FAILED);
    // Bubblewrap consumes the exact checked descriptor, not a second lookup
    // by name. No project, user home or staging directory is mounted.
    let mut cmd = Command::new(BWRAP);
    cmd.env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .args([
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
            "--cap-drop",
            "ALL",
            "--size",
            "8388608",
            "--tmpfs",
            "/tmp",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--dir",
            "/usr",
        ]);
    for name in ["lib", "lib64"] {
        let lib = format!("/usr/{name}");
        if Path::new(&lib).is_dir() {
            cmd.args([
                "--ro-bind",
                &lib,
                &lib,
                "--symlink",
                &format!("usr/{name}"),
                &format!("/{name}"),
            ]);
        }
    }
    cmd.args([
        "--perms",
        "0555",
        "--ro-bind-data",
        &fd.to_string(),
        "/server",
        "--remount-ro",
        "/",
        "--chdir",
        "/tmp",
        "--",
        "/server",
    ]);
    // SAFETY: only async-signal-safe descriptor and resource operations
    // between fork and exec. The parent retains the file through spawn.
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            for (resource, max) in [
                (libc::RLIMIT_CORE, 0),
                (libc::RLIMIT_FSIZE, 8 * 1024 * 1024),
                (libc::RLIMIT_CPU, 12),
                (libc::RLIMIT_AS, 512 * 1024 * 1024),
            ] {
                let cap = libc::rlimit {
                    rlim_cur: max,
                    rlim_max: max,
                };
                if libc::setrlimit(resource, &cap) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    struct Session(Child);
    impl Drop for Session {
        fn drop(&mut self) {
            // The private PID namespace and --die-with-parent cover descendants.
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    check()?;
    let mut session = Session(cmd.spawn().context(FAILED)?);
    let writer = session.0.stdin.take().context(FAILED)?;
    let stdout = session.0.stdout.take().context(FAILED)?;
    let (tx, lines) = mpsc::sync_channel(2);
    bounded_reader(stdout, tx)?;
    protocol::exchange(writer, &lines, manifest, call, check)
}
