mod isolation;
mod owned;
use anyhow::{Context, Result, bail, ensure};
pub(crate) use isolation::Isolation;
pub(crate) use owned::{Child, Console};
use std::os::windows::{
    io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::CommandExt,
};
use std::{
    env,
    ffi::OsStr,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::JobObjects::*;

pub fn find(name: &str) -> Option<PathBuf> {
    crate::provision::runtime::current(name).or_else(|| installed(name))
}
/// Skip launcher aliases that can offer to install software instead of
/// running the requested probe. Users can point to a known standalone tool.
fn suitable(name: &str, path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let from = parent
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    if name == "python" && from.ends_with("\\microsoft\\windowsapps") {
        return false;
    }
    if name == "pdftotext" && from.split('\\').any(|v| v.starts_with("miktex")) {
        return false;
    }
    path.is_absolute() && path.is_file()
}
pub fn installed(name: &str) -> Option<PathBuf> {
    let env_key = match name {
        "codex" => "CODEX_APP_RUNTIME_CLI_PATH",
        "godot" => "GODOT_PATH",
        "pdftotext" => "PDFTOTEXT_PATH",
        "ffprobe" => "FFPROBE_PATH",
        "ffmpeg" => "FFMPEG_PATH",
        _ => "",
    };
    if !env_key.is_empty()
        && let Some(path) = env::var_os(env_key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file())
    {
        return Some(path);
    }
    let exe = format!("{name}.exe");
    let paths = env::var_os("PATH").unwrap_or_default();
    if let Some(candidate) = env::split_paths(&paths)
        .map(|p| p.join(&exe))
        .find(|p| suitable(name, p))
    {
        // Chocolatey's small launcher cannot be moved into a private
        // inspection directory. Probe and run the packaged reader itself.
        if matches!(name, "ffprobe" | "ffmpeg")
            && let Some(base) = candidate.parent().and_then(Path::parent)
            && base
                .file_name()
                .is_some_and(|v| v.eq_ignore_ascii_case("chocolatey"))
            && candidate
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|v| v.eq_ignore_ascii_case("bin"))
            && let Ok(root) = base.canonicalize()
            && let Ok(reader) = root
                .join("lib/ffmpeg/tools/ffmpeg/bin")
                .join(&exe)
                .canonicalize()
            && reader.starts_with(&root)
            && reader.is_file()
        {
            return Some(PathBuf::from(display(&reader)));
        }
        return Some(candidate);
    }
    if name == "python" {
        return env::split_paths(&paths)
            .map(|p| p.join("python3.exe"))
            .find(|p| suitable(name, p));
    }
    if name == "codex" {
        let ps = system("WindowsPowerShell\\v1.0\\powershell.exe");
        let mut cmd = hidden(ps);
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-AppxPackage OpenAI.Codex | Select-Object -First 1).InstallLocation",
        ]);
        if let Ok(out) = output(&mut cmd, 8) {
            let base = PathBuf::from(out.trim());
            let cli = base.join("app/resources/codex.exe");
            if base.is_absolute() && cli.is_file() {
                return Some(cli);
            }
        }
    }
    None
}
pub fn system(name: &str) -> PathBuf {
    static SYSTEM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    SYSTEM
        .get_or_init(|| {
            let mut path = [0u16; 32768];
            let count = unsafe {
                windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
                    path.as_mut_ptr(),
                    path.len() as u32,
                )
            } as usize;
            if count == 0 || count >= path.len() {
                return PathBuf::from(r"C:\Windows\System32");
            }
            PathBuf::from(String::from_utf16_lossy(&path[..count]))
        })
        .join(name)
}

pub(crate) fn known_folder(folder: &windows_sys::core::GUID) -> Result<PathBuf> {
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::SHGetKnownFolderPath};
    let mut raw = std::ptr::null_mut();
    let result = unsafe { SHGetKnownFolderPath(folder, 0, std::ptr::null_mut(), &mut raw) };
    if result != 0 || raw.is_null() {
        unsafe {
            CoTaskMemFree(raw.cast());
        }
        bail!("The Windows account folder could not be located.");
    }
    // Windows allocates and terminates this UTF-16 string for the caller.
    let value = unsafe {
        let mut size = 0;
        while *raw.add(size) != 0 {
            size += 1;
        }
        let value = String::from_utf16(std::slice::from_raw_parts(raw, size));
        CoTaskMemFree(raw.cast());
        value?
    };
    let path = PathBuf::from(value);
    ensure!(path.is_absolute(), "Windows returned a relative folder.");
    Ok(path)
}
pub fn hidden(path: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(path);
    c.creation_flags(0x08000000);
    // Pass the exact same environment to std launches and to owned tools.
    c.env_clear().envs(
        env::vars_os().filter(|(k, _)| !sensitive_env(k) && !k.to_string_lossy().contains('=')),
    );
    if let Some(path) = crate::provision::runtime::path() {
        c.env("PATH", path);
    }
    c
}

pub fn sensitive_env(key: &OsStr) -> bool {
    let k = key.to_string_lossy().to_uppercase();
    k.starts_with("CODEX_") && k != "CODEX_HOME"
        || [
            "TOKEN",
            "SECRET",
            "PASSWORD",
            "API_KEY",
            "CREDENTIAL",
            "AUTHORIZATION",
            "ACCESS_KEY",
            "PASSPHRASE",
            "AGENT_LAB_PROFILE",
        ]
        .iter()
        .any(|f| k.contains(f))
        || k.starts_with("GIT_")
}

// Job handles are never inherited. Closing the last handle also stops a worker's grandchildren.
#[cfg(test)]
pub fn job(child: &std::process::Child) -> Result<OwnedHandle> {
    job_for(child.as_raw_handle())
}
#[cfg(test)]
fn job_for(process: std::os::windows::io::RawHandle) -> Result<OwnedHandle> {
    let job = new_job()?;
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), process) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(job)
}

fn new_job() -> Result<OwnedHandle> {
    unsafe {
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(handle)
    }
}

pub struct Managed {
    pub child: Child,
    pub lines: mpsc::Receiver<(bool, String)>,
}
impl Managed {
    pub fn launch(cmd: &mut Command) -> Result<Self> {
        Self::launch_in(cmd, None)
    }
    fn launch_in(cmd: &mut Command, boundary: Option<&Isolation>) -> Result<Self> {
        let (child, stdout, stderr) = Child::piped(cmd, boundary).context("Cannot start tool")?;
        let (tx, rx) = mpsc::sync_channel(256);
        fn reader(
            stream: impl Read + Send + 'static,
            is_err: bool,
            tx: mpsc::SyncSender<(bool, String)>,
        ) {
            thread::spawn(move || {
                let mut r = BufReader::new(stream);
                loop {
                    let mut buf = Vec::new();
                    match r.by_ref().take(4 * 1024 * 1024).read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if tx
                                .send((is_err, String::from_utf8_lossy(&buf).into_owned()))
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            });
        }
        reader(stdout, false, tx.clone());
        reader(stderr, true, tx);
        Ok(Self { child, lines: rx })
    }
    // Reaping a parent can take seconds on Windows. Cancel the entire job
    // first so descendants cannot keep working while we wait for that exit.
    fn stop(&self) -> std::io::Result<()> {
        self.child.kill()
    }
    pub fn feed(&mut self, data: Vec<u8>) {
        if let Some(mut stdin) = self.child.stdin.take() {
            thread::spawn(move || {
                let _ = stdin.write_all(&data);
            });
        }
    }
}
impl Drop for Managed {
    fn drop(&mut self) {
        if self.stop().is_ok() {
            let _ = self.child.wait();
        }
    }
}
pub fn output(cmd: &mut Command, seconds: u64) -> Result<String> {
    input(cmd, &[], seconds)
}
pub fn probe_output(cmd: &mut Command, seconds: u64) -> Result<String> {
    collect(cmd, &[], seconds, true)
}
pub fn input(cmd: &mut Command, bytes: &[u8], seconds: u64) -> Result<String> {
    collect(cmd, bytes, seconds, false)
}
fn collect(cmd: &mut Command, bytes: &[u8], seconds: u64, diagnostics: bool) -> Result<String> {
    let (status, mut stdout, stderr) = completed(cmd, bytes, seconds)?;
    if status.success() {
        if diagnostics {
            stdout.push('\n');
            stdout.push_str(&stderr);
        }
        return Ok(stdout);
    }
    bail!(
        "Tool exited {status}. {}",
        crate::secrets::redact(if stderr.is_empty() { &stdout } else { &stderr })
            .chars()
            .take(1000)
            .collect::<String>()
    );
}
pub(crate) fn completed(
    cmd: &mut Command,
    bytes: &[u8],
    seconds: u64,
) -> Result<(std::process::ExitStatus, String, String)> {
    completed_while(cmd, bytes, seconds, || Ok(()))
}
pub(crate) fn completed_while(
    cmd: &mut Command,
    bytes: &[u8],
    seconds: u64,
    permitted: impl FnMut() -> Result<()>,
) -> Result<(std::process::ExitStatus, String, String)> {
    complete_in(cmd, bytes, seconds, permitted, None)
}
pub(crate) fn completed_isolated(
    cmd: &mut Command,
    seconds: u64,
    permitted: impl FnMut() -> Result<()>,
    scope: &Isolation,
) -> Result<(std::process::ExitStatus, String, String)> {
    complete_in(cmd, &[], seconds, permitted, Some(scope))
}
fn complete_in(
    cmd: &mut Command,
    bytes: &[u8],
    seconds: u64,
    mut permitted: impl FnMut() -> Result<()>,
    boundary: Option<&Isolation>,
) -> Result<(std::process::ExitStatus, String, String)> {
    permitted()?;
    let mut p = Managed::launch_in(cmd, boundary)?;
    p.feed(bytes.to_vec());
    let mut next = Instant::now();
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut stdout = String::new();
    let mut stderr = String::new();
    loop {
        ensure!(
            Instant::now() < end,
            "Tool timed out after {seconds}s. Inspect the operation before retrying."
        );
        if Instant::now() >= next {
            permitted()?;
            next = Instant::now() + Duration::from_millis(150);
        }
        match p.lines.recv_timeout(Duration::from_millis(50)) {
            Ok((is_err, data)) => {
                let dst = if is_err { &mut stderr } else { &mut stdout };
                ensure!(
                    dst.len() + data.len() <= 32 * 1024 * 1024,
                    "Tool output exceeded 32 MB."
                );
                dst.push_str(&data);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(status) = p.child.try_wait()? {
                    return Ok((status, stdout, stderr));
                } else {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            _ => {}
        }
    }
}

pub fn display(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}");
    }
    raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_a_tool_stops_its_descendant_before_waiting_for_the_parent() -> Result<()> {
        // Give the nested process its own process group. Otherwise Node may
        // stop it on parent exit and mask a failure in our Windows job.
        let mut cmd = hidden(find("node").context("Node required")?);
        let dir = tempfile::tempdir()?;
        cmd.current_dir(dir.path()).args([
            "-e",
            r#"const child = "console.log('ready'); setTimeout(() => {}, 30000)";
               require('child_process').spawn(process.execPath, ['-e', child], {
                 stdio: ['ignore', 'inherit', 'inherit'], windowsHide: true, detached: true
               });
               setTimeout(() => {}, 30000)"#,
        ]);
        let tool = Managed::launch(&mut cmd)?;
        let (error, line) = tool.lines.recv_timeout(Duration::from_secs(10))?;
        ensure!(
            !error && line.trim() == "ready",
            "Nested tool did not start."
        );
        tool.stop()?;
        // Keep the owner and its job handle alive. A slow parent wait must
        // never give a cancelled descendant more time to run.
        ensure!(
            matches!(
                tool.lines.recv_timeout(Duration::from_secs(5)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ),
            "The descendant still holds its output pipe after cancellation."
        );
        Ok(())
    }

    #[test]
    fn owned_start_keeps_arguments_and_explicit_environment() -> Result<()> {
        let node = find("node").context("Node required")?;
        let mut cmd = hidden(&node);
        let expected = [
            "",
            "trailing folder\\",
            "a\\\"b",
            "quote \" in text",
            "弁当",
            "two\nlines",
        ];
        cmd.args([
            "-e",
            r#"console.log(JSON.stringify([process.argv.slice(1),process.env.AGENT_OWNED_CHECK]))"#,
        ])
        .args(expected)
        .env("AGENT_OWNED_CHECK", "space and Ω");
        let out: serde_json::Value = serde_json::from_str(&output(&mut cmd, 10)?)?;
        assert_eq!(out, serde_json::json!([expected, "space and Ω"]));
        let mut restricted = hidden(node);
        restricted
            .env_clear()
            .env("SystemRoot", system("").parent().unwrap())
            .args([
                "-e",
                "console.log(Number(!process.env.USERPROFILE && !process.env.PATH))",
            ]);
        assert_eq!(output(&mut restricted, 10)?.trim(), "1");
        Ok(())
    }

    #[test]
    fn immediate_cancellation_and_supervisor_exit_leave_no_descendants() -> Result<()> {
        const CHILD: &str = "AGENT_JOB_FIXTURE_CHILD";
        if env::var_os(CHILD).is_some() {
            // This branch runs in the isolated duplicate of the test executable.
            // Exit without destructors once a grandchild has actually started.
            let mut cmd = hidden(find("node").context("Node required")?);
            cmd.args(["-e",r#"
                const task = "console.log('ready'); setTimeout(() => require('fs').writeFileSync('late','unexpected'), 950)";
                require('child_process').spawn(process.execPath,['-e',task],{
                    stdio:['ignore','inherit','inherit'],windowsHide:true,detached:true
                });
                setTimeout(()=>{},12000);
            "#]);
            let tool = Managed::launch(&mut cmd)?;
            let (error, line) = tool.lines.recv_timeout(Duration::from_secs(10))?;
            ensure!(
                !error && line.trim() == "ready",
                "Descendant did not start."
            );
            std::fs::write("started", "ok")?;
            std::process::exit(0);
        }
        let dir = tempfile::tempdir()?;
        // This test-only supervisor must not itself be wrapped in a Harness
        // job or its shutdown could mask an ownership gap in the inner launch.
        let mut supervisor = hidden(env::current_exe()?);
        supervisor.current_dir(dir.path()).env(CHILD, "yes").args([
            "--exact",
            "process::tests::immediate_cancellation_and_supervisor_exit_leave_no_descendants",
        ]);
        let mut test = supervisor.spawn()?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(code) = test.try_wait()? {
                ensure!(
                    code.success() && dir.path().join("started").is_file(),
                    "Invalid supervisor fixture."
                );
                break;
            }
            if Instant::now() > deadline {
                let _ = test.kill();
                let _ = test.wait();
                bail!("Fixture supervisor did not exit.");
            }
            thread::sleep(Duration::from_millis(20));
        }
        let mut cmd = hidden(find("node").context("Node required")?);
        cmd.current_dir(dir.path()).args(["-e",r#"
            require('child_process').spawn(process.execPath,['-e',"setTimeout(()=>require('fs').writeFileSync('late','unexpected'),300)"],
                {stdio:'ignore',windowsHide:true,detached:true});
            setTimeout(()=>{},5000);
        "#]);
        for delay in [0, 1, 10, 30, 75, 160] {
            let tool = Managed::launch(&mut cmd)?;
            assert!(tool.child.in_job()?);
            thread::sleep(Duration::from_millis(delay));
            drop(tool);
        }
        thread::sleep(Duration::from_millis(1300));
        assert!(!dir.path().join("late").exists());
        Ok(())
    }
}
