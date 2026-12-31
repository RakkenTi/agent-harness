use super::*;
#[cfg(target_os = "linux")]
use std::{
    ffi::CString,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt, process::CommandExt},
    },
    path::Component,
    process::Stdio,
    thread,
};

pub(super) struct Sandbox;
pub(super) fn sandbox(_: &TempDir) -> Result<Sandbox> {
    available()?;
    Ok(Sandbox)
}

#[cfg(target_os = "linux")]
const BWRAP: &str = "/usr/bin/bwrap";
#[cfg(target_os = "linux")]
pub(super) fn available() -> Result<()> {
    let m = fs::symlink_metadata(BWRAP)
        .context("Install the system bubblewrap package to use offline models.")?;
    ensure!(
        m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0 && m.mode() & 0o111 != 0,
        FAILED
    );
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn open(path: &Path) -> Result<File> {
    let mut parts = path.components().peekable();
    ensure!(parts.next() == Some(Component::RootDir), INVALID);
    let mut handle = File::open("/")?;
    while let Some(part) = parts.next() {
        let Component::Normal(segment) = part else {
            bail!(INVALID)
        };
        let last = parts.peek().is_none();
        let name = CString::new(segment.as_bytes())?;
        let flags = libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | libc::O_RDONLY
            | if last { 0 } else { libc::O_DIRECTORY };
        let fd = unsafe { libc::openat(handle.as_raw_fd(), name.as_ptr(), flags) };
        ensure!(fd >= 0, INVALID);
        handle = unsafe { File::from_raw_fd(fd) };
        let mut info: libc::statfs = unsafe { std::mem::zeroed() };
        ensure!(unsafe { libc::fstatfs(fd, &mut info) } == 0, INVALID);
        // Local ext, XFS, btrfs, tmpfs or overlay. Refuse network, FUSE
        // and special filesystems, including procfs descriptor aliases.
        ensure!(
            matches!(
                info.f_type as u64,
                0xef53 | 0x58465342 | 0x9123683e | 0x01021994 | 0x794c7630
            ),
            INVALID
        );
        if last {
            let m = handle.metadata()?;
            ensure!(
                m.is_file()
                    && (m.uid() == 0 || m.uid() == unsafe { libc::geteuid() })
                    && m.mode() & 0o022 == 0,
                INVALID
            );
            return Ok(handle);
        }
    }
    bail!(INVALID)
}

#[cfg(target_os = "linux")]
fn command(bundle: &Path, input: Option<&Path>) -> Command {
    let mut cmd = Command::new(BWRAP);
    cmd.env_clear().current_dir("/").args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--tmpfs",
        "/tmp",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--dir",
        "/usr",
        "--setenv",
        "HOME",
        "/tmp",
        "--setenv",
        "LLAMA_ARG_OFFLINE",
        "1",
    ]);
    for name in ["lib", "lib64"] {
        let path = format!("/usr/{name}");
        if Path::new(&path).is_dir() {
            cmd.args([
                "--ro-bind",
                &path,
                &path,
                "--symlink",
                &format!("usr/{name}"),
                &format!("/{name}"),
            ]);
        }
    }
    cmd.arg("--ro-bind").arg(bundle).arg("/bundle");
    if let Some(file) = input {
        cmd.arg("--ro-bind").arg(file).arg("/input.bin");
    }
    cmd.args(["--chdir", "/tmp", "--", "/bundle/llama-completion"]);
    cmd
}
#[cfg(target_os = "linux")]
fn collect(mut cmd: Command, seconds: u64, guard: &dyn Fn() -> Result<()>) -> Result<Vec<u8>> {
    guard()?;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // Only async-signal-safe operations between fork and exec. Sandbox
    // descendants inherit the same ceilings, including disabled core dumps.
    unsafe {
        cmd.pre_exec(|| {
            for (resource, max) in [
                (libc::RLIMIT_CORE, 0),
                (libc::RLIMIT_FSIZE, 1024 * 1024),
                (libc::RLIMIT_CPU, 300),
                (libc::RLIMIT_AS, 16 * 1024 * 1024 * 1024u64),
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
    struct Owned(std::process::Child);
    impl Drop for Owned {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut child = Owned(cmd.spawn().context(FAILED)?);
    let stream = child.0.stdout.take().context(FAILED)?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stream.take(262145).read_to_end(&mut bytes).map(|_| bytes)
    });
    let start = Instant::now();
    loop {
        guard()?;
        ensure!(start.elapsed() < Duration::from_secs(seconds), FAILED);
        if let Some(status) = child.0.try_wait()?
            && reader.is_finished()
        {
            ensure!(status.success(), FAILED);
            let bytes = reader.join().map_err(|_| anyhow::anyhow!(FAILED))??;
            ensure!(bytes.len() <= 262144, FAILED);
            return Ok(bytes);
        }
        thread::sleep(Duration::from_millis(100));
    }
}
#[cfg(target_os = "linux")]
pub(super) fn execute(
    files: &stage::Stage,
    request: Input<'_>,
    guard: &dyn Fn() -> Result<()>,
) -> Result<String> {
    let _lock = files.busy.lock().map_err(|_| anyhow::anyhow!(BUSY))?;
    let _sandbox = &files.sandbox;
    let base = files.bundle.path();
    let mut probe = command(base, None);
    probe.arg("--help");
    stage::validate_engine(std::str::from_utf8(&collect(probe, 12, guard)?)?)?;
    guard()?;
    let dir = tempfile::tempdir_in(base.parent().context(FAILED)?)?;
    let path = stage::prompt_file(dir.path(), request.body())?;
    let mut cmd = command(base, Some(&path));
    stage::arguments(&mut cmd, "/bundle/model.gguf", "/input.bin", request);
    String::from_utf8(collect(cmd, 120, guard)?).context(FAILED)
}

#[cfg(not(target_os = "linux"))]
pub(super) fn available() -> Result<()> {
    bail!(FAILED)
}
#[cfg(not(target_os = "linux"))]
pub(super) fn open(_: &Path) -> Result<File> {
    bail!(FAILED)
}
#[cfg(not(target_os = "linux"))]
pub(super) fn execute(
    _: &stage::Stage,
    _: Input<'_>,
    _: &dyn Fn() -> Result<()>,
) -> Result<String> {
    bail!(FAILED)
}
