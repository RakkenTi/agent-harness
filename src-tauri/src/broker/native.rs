use super::*;
mod service;
use anyhow::bail;
use std::{
    io::{Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
        LocalFree, WAIT_OBJECT_0,
    },
    Security::{Authorization::*, *},
    Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
    System::{Pipes::*, Services::*, Threading::*},
};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum AdminTask {
    Install,
    Repair,
    Disable,
    Uninstall,
    Runtime,
    RuntimeUac,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Elevation {
    action: AdminTask,
    ticket: Ticket,
}
static STOP: AtomicBool = AtomicBool::new(false);

fn win(ok: i32) -> Result<()> {
    if ok == 0 {
        Err(std::io::Error::last_os_error().into())
    } else {
        Ok(())
    }
}
fn owned(handle: HANDLE) -> Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn owner(handle: HANDLE) -> Result<String> {
    unsafe {
        let mut token = null_mut();
        win(OpenProcessToken(handle, TOKEN_QUERY, &mut token))?;
        token_sid(&owned(token)?)
    }
}
fn token_sid(token: &OwnedHandle) -> Result<String> {
    unsafe {
        let mut size = 0;
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut size);
        ensure!((1..65536).contains(&size), "Missing account token.");
        let mut account = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
        win(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            account.as_mut_ptr().cast(),
            size,
            &mut size,
        ))?;
        let info = &*account.as_ptr().cast::<TOKEN_USER>();
        let mut ptr = null_mut();
        win(ConvertSidToStringSidW(info.User.Sid, &mut ptr))?;
        let sid = from_wide(ptr);
        LocalFree(ptr.cast());
        sid
    }
}
pub(crate) fn elevated() -> Result<bool> {
    unsafe {
        let mut token = null_mut();
        win(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY,
            &mut token,
        ))?;
        let token = owned(token)?;
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        win(GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of_val(&elevation) as u32,
            &mut size,
        ))?;
        Ok(elevation.TokenIsElevated != 0)
    }
}
fn signed_image(process: &OwnedHandle) -> Result<String> {
    let mut path = vec![0u16; 32768];
    let mut n = path.len() as u32;
    unsafe {
        win(QueryFullProcessImageNameW(
            process.as_raw_handle(),
            0,
            path.as_mut_ptr(),
            &mut n,
        ))?;
    }
    let path = PathBuf::from(String::from_utf16(&path[..n as usize])?);
    let _pin = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)?;
    let client = artifacts::digest(&path)?;
    ensure!(signed(&path), "Caller binary is not signed.");
    Ok(client)
}
pub(super) fn caller(pid: u32, via: Transport) -> Result<Caller> {
    let process = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    Ok(Caller {
        sid: owner(process.as_raw_handle())?,
        client: signed_image(&process)?,
        via,
    })
}

// Query the identity of the last message. Request only an identification
// token. Return to the server account before touching any files or policy.
fn sender(file: &fs::File) -> Result<String> {
    let token = unsafe {
        win(ImpersonateNamedPipeClient(file.as_raw_handle()))?;
        let mut raw = null_mut();
        let opened = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut raw);
        let error = std::io::Error::last_os_error();
        if RevertToSelf() == 0 {
            std::process::abort();
        }
        if opened == 0 {
            return Err(error.into());
        }
        owned(raw)?
    };
    let mut level = 0i32;
    let mut bytes = 0;
    unsafe {
        win(GetTokenInformation(
            token.as_raw_handle(),
            TokenImpersonationLevel,
            (&mut level as *mut i32).cast(),
            size_of_val(&level) as u32,
            &mut bytes,
        ))?;
    }
    ensure!(
        level == SecurityIdentification,
        "Expected identification-only access."
    );
    token_sid(&token)
}

// FILE_READ_DATA, FILE_WRITE_DATA, FILE_READ_ATTRIBUTES and SYNCHRONIZE.
// FILE_CREATE_PIPE_INSTANCE is deliberately excluded.
const PEER_ACCESS: u32 = 0x00100083;
fn connect_local(name: &str) -> Result<fs::File> {
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    Ok(fs::OpenOptions::new()
        .access_mode(PEER_ACCESS)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(name)?)
}
fn pipe(sid: &str, name: &str) -> Result<fs::File> {
    // Grant the named user data transfer only. Generic write includes create-instance rights.
    let acl = wide(&format!("D:P(A;;GA;;;SY)(A;;0x{PEER_ACCESS:08x};;;{sid})"));
    let mut sd = null_mut();
    unsafe {
        win(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        ))?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let f = CreateNamedPipeW(
            wide(name).as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_REJECT_REMOTE_CLIENTS | PIPE_NOWAIT,
            1,
            4096,
            4096,
            3000,
            &sa,
        );
        let h = owned(f);
        LocalFree(sd);
        Ok(fs::File::from(h?))
    }
}
fn receive(f: &mut fs::File, limit: Duration) -> Result<Vec<u8>> {
    let until = Instant::now() + limit;
    let mut payload = Vec::new();
    while Instant::now() < until && payload.len() <= 4096 {
        let mut size = 0;
        unsafe {
            win(PeekNamedPipe(
                f.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                &mut size,
                null_mut(),
            ))?;
        }
        if size == 0 {
            thread::sleep(Duration::from_millis(40));
            continue;
        }
        ensure!(size <= 4096, "Oversized broker request");
        let mut part = vec![0; size as usize];
        f.read_exact(&mut part)?;
        payload.extend(part);
        if payload.ends_with(b"\n") {
            return Ok(payload);
        }
    }
    bail!("Timed out waiting for a bounded broker receipt.")
}
fn serve(ready: impl FnOnce() -> Result<()>) -> Result<()> {
    let dir = directory()?;
    let p = policy(&dir)?;
    ensure!(
        p.helper && p.trusted && !dir.join("disabled").exists(),
        "Service revoked."
    );
    let mut server = pipe(&p.account, PIPE)?;
    ready()?;
    while !STOP.load(Ordering::Acquire) {
        unsafe {
            if ConnectNamedPipe(server.as_raw_handle(), null_mut()) == 0 {
                match GetLastError() {
                    ERROR_PIPE_CONNECTED => {}
                    ERROR_PIPE_LISTENING => {
                        thread::sleep(Duration::from_millis(150));
                        continue;
                    }
                    _ => return Err(std::io::Error::last_os_error().into()),
                }
            }
        }
        let result = (|| -> Result<()> {
            let mut pid = 0;
            unsafe {
                win(GetNamedPipeClientProcessId(
                    server.as_raw_handle(),
                    &mut pid,
                ))
                .context("Read client PID")?;
            }
            let t: Ticket = serde_json::from_slice(&receive(&mut server, Duration::from_secs(5))?)?;
            let sid = sender(&server)?;
            ensure!(sid == p.account, "Unexpected account.");
            let client = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
            let c = Caller {
                sid,
                client: signed_image(&client)?,
                via: Transport::Service,
            };
            ensure!(
                p.compatible_clients.contains(&c.client),
                "Unexpected desktop."
            );
            install(&t, &c, || {
                ensure!(!STOP.load(Ordering::Acquire), "Stopping.");
                server.write_all(format!("CONFIRM {}\n", t.id).as_bytes())?;
                ensure!(
                    receive(&mut server, Duration::from_secs(6))?
                        == format!("APPROVE {}\n", t.id).as_bytes()
                        && !STOP.load(Ordering::Acquire),
                    "The project grant is no longer active."
                );
                ensure!(
                    sender(&server)? == c.sid,
                    "The caller changed during confirmation."
                );
                Ok(())
            })
        })();
        let _ = server.write_all(if result.is_ok() { b"OK\n" } else { b"DENY\n" });
        // Only wait for the client while the deadline is active. Never flush an unresponsive pipe.
        let _ = receive(&mut server, Duration::from_secs(2));
        unsafe {
            DisconnectNamedPipe(server.as_raw_handle());
        }
    }
    Ok(())
}
fn via_service(t: &Ticket, p: &MachinePolicy, confirm: impl FnOnce() -> Result<()>) -> Result<()> {
    let mut file = connect_local(PIPE)?;
    let mut pid = 0;
    unsafe {
        win(GetNamedPipeServerProcessId(file.as_raw_handle(), &mut pid))?;
    }
    service::verify_server(&directory()?, p, pid)?;
    let mut bytes = serde_json::to_vec(t)?;
    bytes.push(b'\n');
    file.write_all(&bytes)?;
    let challenge = receive(&mut file, Duration::from_secs(90))?;
    ensure!(
        challenge == format!("CONFIRM {}\n", t.id).as_bytes(),
        "Broker could not verify the request."
    );
    confirm()?;
    file.write_all(format!("APPROVE {}\n", t.id).as_bytes())?;
    let reply = receive(&mut file, Duration::from_secs(620))?;
    let _ = file.write_all(b"ACK\n");
    ensure!(
        reply == b"OK\n",
        "Broker denied the operation. Inspect the signed policy and audit receipt."
    );
    Ok(())
}
unsafe extern "system" fn stop(code: u32) {
    if code == SERVICE_CONTROL_STOP || code == SERVICE_CONTROL_SHUTDOWN {
        STOP.store(true, Ordering::Release);
    }
}
unsafe extern "system" fn service_main(_: u32, _: *mut *mut u16) {
    unsafe {
        let handle = RegisterServiceCtrlHandlerW(wide(SERVICE).as_ptr(), Some(stop));
        if handle.is_null() {
            return;
        }
        let mut status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: SERVICE_START_PENDING,
            dwWaitHint: 18000,
            dwCheckPoint: 1,
            ..Default::default()
        };
        if SetServiceStatus(handle, &status) == 0 {
            return;
        }
        let result = serve(|| {
            status.dwCurrentState = SERVICE_RUNNING;
            status.dwWaitHint = 0;
            status.dwCheckPoint = 0;
            status.dwControlsAccepted = SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN;
            win(SetServiceStatus(handle, &status))
        });
        status.dwCurrentState = SERVICE_STOPPED;
        status.dwControlsAccepted = 0;
        status.dwWaitHint = 0;
        status.dwCheckPoint = 0;
        if result.is_err() {
            status.dwWin32ExitCode = 5;
        }
        SetServiceStatus(handle, &status);
    }
}
struct Service(SC_HANDLE);
impl Service {
    fn checked(h: SC_HANDLE) -> Result<Self> {
        if h.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(h))
    }
    fn open(access: u32) -> Result<Self> {
        unsafe {
            let scm = Self::checked(OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT))?;
            Self::checked(OpenServiceW(scm.0, wide(SERVICE).as_ptr(), access))
        }
    }
    fn status(&self) -> Result<u32> {
        let mut status = SERVICE_STATUS::default();
        unsafe {
            win(QueryServiceStatus(self.0, &mut status))?;
        }
        Ok(status.dwCurrentState)
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}
pub(super) fn service_state() -> &'static str {
    match Service::open(SERVICE_QUERY_STATUS).and_then(|s| s.status()) {
        Ok(SERVICE_RUNNING) => "running",
        Ok(SERVICE_STOPPED) => "stopped",
        Ok(_) => "transitioning",
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .and_then(|err| err.raw_os_error())
                == Some(windows_sys::Win32::Foundation::ERROR_SERVICE_DOES_NOT_EXIST as i32) =>
        {
            "missing"
        }
        Err(_) => "unavailable",
    }
}
pub(super) fn idle_for_setup() -> Result<()> {
    match service_state() {
        "missing" => Ok(()),
        "stopped" => service::verify_disabled(&directory()?),
        _ => bail!("Disable the existing service before changing its protected files or policy."),
    }
}
enum ApprovalInput<'a> {
    Action(Elevation),
    Grant(&'a [u8]),
}
pub(super) fn apply_grant(request: &[u8], expected: &str) -> Result<()> {
    elevate(&directory()?, expected, ApprovalInput::Grant(request))
}
fn via_uac(action: AdminTask, ticket: Ticket, dir: &Path) -> Result<()> {
    elevate(
        dir,
        &verified_policy(dir)?.client,
        ApprovalInput::Action(Elevation { action, ticket }),
    )
}
fn elevate(dir: &Path, expected: &str, request: ApprovalInput<'_>) -> Result<()> {
    let exe = acl::file(dir, BROKER)?;
    let _pin = fs::OpenOptions::new().read(true).share_mode(1).open(&exe)?;
    ensure!(
        artifacts::digest(&exe)? == expected && signed(&exe),
        "Missing verified broker."
    );
    let path = wide(&process::display(&exe));
    let params = wide(&match request {
        ApprovalInput::Action(envelope) => format!(
            "--machine-consent {}",
            STANDARD.encode(serde_json::to_vec(&envelope)?)
        ),
        ApprovalInput::Grant(raw) => format!("--machine-policy {}", STANDARD.encode(raw)),
    });
    let verb = wide("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        lpVerb: verb.as_ptr(),
        lpFile: path.as_ptr(),
        lpParameters: params.as_ptr(),
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        nShow: 0,
        ..Default::default()
    };
    unsafe {
        win(ShellExecuteExW(&mut info))?;
        let handle = owned(info.hProcess)?;
        ensure!(
            WaitForSingleObject(handle.as_raw_handle(), 630_000) == WAIT_OBJECT_0,
            "Check the machine receipt before retrying."
        );
        let mut code = 0;
        win(GetExitCodeProcess(handle.as_raw_handle(), &mut code))?;
        ensure!(
            code == 0,
            "The machine operation was denied or did not complete."
        );
    }
    Ok(())
}
pub fn request(
    action: AdminTask,
    project: &Value,
    confirm: impl Fn() -> Result<()>,
) -> Result<String> {
    let _guard = setup::SETUP
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Another machine action is running."))?;
    let dir = directory()?;
    let p = verified_policy(&dir)?;
    let c = caller(std::process::id(), Transport::Uac)?;
    ensure!(
        p.allows_client(&c.client) && p.account == c.sid,
        "Not the provisioned desktop or account."
    );
    ensure!(
        s(project, "folderId") == p.project
            && p.project_root.as_deref() == Some(s(project, "root")),
        "No policy for this project."
    );
    if !matches!(action, AdminTask::Disable | AdminTask::Uninstall) {
        p.verify_root()?;
        ensure!(
            p.permission == n(project, "permission") && p.trusted == yes(project, "trusted"),
            "Machine grant needs review."
        );
    }
    let t = Ticket::issue(&p, action, now());
    let receipt = t.id;
    confirm()?;
    let identity = Caller {
        sid: c.sid,
        client: c.client,
        via: if action == AdminTask::Runtime {
            Transport::Service
        } else {
            Transport::Uac
        },
    };
    p.check(&t, &identity, action, now())?;
    if action == AdminTask::Runtime {
        ensure!(p.helper && p.trusted, "Use a scoped interactive request.");
        via_service(&t, &p, confirm)?;
    } else {
        via_uac(action, t, &dir)?;
    }
    {
        let records = acl::file(&dir, "Receipts")?;
        let raw = fs::read(acl::file(&records, &format!("{receipt}.receipt"))?)?;
        let row: Value = serde_json::from_slice(&raw)?;
        ensure!(
            row["id"] == receipt.to_string()
                && row["action"] == json!(action)
                && row["project"] == p.project
                && row["version"] == p.version
                && row["outcome"] == "completed",
            "No matching machine receipt."
        );
        if matches!(action, AdminTask::Runtime | AdminTask::RuntimeUac) {
            return Ok(RECEIPT.into());
        }
    }
    Ok(format!(
        "Service status after {action:?} · {}",
        service_state()
    ))
}
pub fn entry(args: &[String]) -> Result<bool> {
    let mode = args.get(1).map(String::as_str);
    if !matches!(
        mode,
        Some("--machine-consent" | "--machine-service" | "--machine-policy")
    ) {
        return Ok(false);
    }
    ensure!(
        TRUST_KEY.is_some() && elevated()?,
        "Privileged mode unavailable."
    );
    let dir = directory()?;
    let current = std::env::current_exe()?.canonicalize()?;
    ensure!(
        current == acl::file(&dir, BROKER)? && signed(&current),
        "Only the installed signed release may process this request."
    );
    if mode == Some("--machine-policy") {
        ensure!(args.len() == 3, "Invalid signed policy request.");
        setup::activate(&dir, &args[2])?;
        return Ok(true);
    }
    let p = verified_policy(&dir)?;
    ensure!(
        artifacts::digest(&current)? == p.client,
        "The installed helper does not match its policy."
    );
    if mode == Some("--machine-service") {
        let mut name = wide(SERVICE);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: name.as_mut_ptr(),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW::default(),
        ];
        unsafe {
            win(StartServiceCtrlDispatcherW(table.as_ptr()))?;
        }
    } else {
        ensure!(
            args.len() == 3 && args[2].len() <= 4096,
            "Invalid machine action envelope."
        );
        let req: Elevation = serde_json::from_slice(&STANDARD.decode(&args[2])?)?;
        let caller = caller(std::process::id(), Transport::Uac)?;
        if req.action == AdminTask::RuntimeUac {
            install(&req.ticket, &caller, || Ok(()))?;
        } else {
            let ledger = acl::file(&dir, "Receipts")?;
            let verified = verified_policy(&dir)?;
            ensure!(
                verified.client == p.client,
                "Machine release changed during approval."
            );
            let _held = (!matches!(req.action, AdminTask::Disable | AdminTask::Uninstall))
                .then(|| verified.verify_root())
                .transpose()?;
            verified.authorize_management(&ledger, &req.ticket, &caller, req.action, now())?;
            let result = service::manage(req.action, &verified, &dir);
            record(&ledger, &req.ticket, &caller, &result)?;
            result?;
        }
    }
    Ok(true)
}

#[cfg(test)]
mod pipe_tests {
    use super::*;

    #[test]
    fn local_pipe_authenticates_an_identification_only_message_and_returns_to_self() -> Result<()> {
        let name = format!(r"\\.\pipe\AgentHarness-Test-{}", id());
        let account = owner(unsafe { GetCurrentProcess() })?;
        let mut server = pipe(&account, &name).context("Create disposable server")?;
        let mut client = connect_local(&name).context("Open identification-only client")?;
        unsafe {
            if ConnectNamedPipe(server.as_raw_handle(), null_mut()) == 0 {
                assert_eq!(GetLastError(), ERROR_PIPE_CONNECTED);
            }
            let mut pid = 0;
            win(GetNamedPipeClientProcessId(
                server.as_raw_handle(),
                &mut pid,
            ))?;
            assert_eq!(pid, std::process::id());
            win(GetNamedPipeServerProcessId(
                client.as_raw_handle(),
                &mut pid,
            ))
            .context("Read server PID")?;
            assert_eq!(pid, std::process::id());
        }
        client.write_all(b"Identify\n").context("Test write")?;
        assert_eq!(
            receive(&mut server, Duration::from_secs(2)).context("Test server read")?,
            b"Identify\n"
        );
        assert_eq!(
            sender(&server).context("Inspect identification token")?,
            account
        );
        unsafe {
            let mut raw = null_mut();
            assert_eq!(
                OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut raw),
                0
            );
            assert_eq!(
                GetLastError(),
                windows_sys::Win32::Foundation::ERROR_NO_TOKEN
            );
        }
        server.write_all(b"Checked\n")?;
        assert_eq!(
            receive(&mut client, Duration::from_secs(2)).context("Test client read")?,
            b"Checked\n"
        );
        Ok(())
    }
}
