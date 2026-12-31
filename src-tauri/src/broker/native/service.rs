use super::super::lifecycle::{self, Control, Registration, Start};
use super::*;
use windows_sys::Win32::Foundation::{
    ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_MARKED_FOR_DELETE,
};

const TIMEOUT: Duration = Duration::from_secs(18);
const DELETE_SERVICE: u32 = 0x0001_0000;
fn code(e: &anyhow::Error) -> Option<u32> {
    e.downcast_ref::<std::io::Error>()?
        .raw_os_error()
        .map(|n| n as u32)
}

struct Manager {
    current: Option<Service>,
    entry: String,
    dir: PathBuf,
    access: u32,
}
fn text_in(buffer: &[usize], ptr: *const u16) -> Result<String> {
    let first = buffer.as_ptr() as usize;
    let end = first + std::mem::size_of_val(buffer);
    let pos = ptr as usize;
    ensure!(
        (first..end).contains(&pos) && pos.is_multiple_of(2),
        "Invalid service configuration."
    );
    let text = unsafe { std::slice::from_raw_parts(ptr, (end - pos) / 2) };
    let len = text
        .iter()
        .position(|c| *c == 0)
        .context("Missing service string terminator.")?;
    Ok(String::from_utf16(&text[..len])?)
}
impl Manager {
    fn service(&self) -> Result<&Service> {
        self.current.as_ref().context("No active registration.")
    }
    fn registration(&self) -> Result<Registration> {
        let svc = self.service()?;
        let mut size = 0;
        unsafe {
            QueryServiceConfigW(svc.0, null_mut(), 0, &mut size);
        }
        ensure!(
            (size_of::<QUERY_SERVICE_CONFIGW>()..=8192).contains(&(size as usize)),
            "Could not read the service configuration."
        );
        let mut buffer = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
        let ptr = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        unsafe {
            win(QueryServiceConfigW(svc.0, ptr, size, &mut size))?;
        }
        let config = unsafe { &*ptr };
        ensure!(
            config.dwServiceType == SERVICE_WIN32_OWN_PROCESS
                && text_in(&buffer, config.lpBinaryPathName)? == self.entry
                && text_in(&buffer, config.lpServiceStartName)?.eq_ignore_ascii_case("LocalSystem"),
            "An unexpected process is registered under the helper name. Review the signed installation."
        );
        let mode = match config.dwStartType {
            SERVICE_DISABLED => Start::Disabled,
            SERVICE_AUTO_START => Start::Automatic,
            SERVICE_DEMAND_START => Start::Manual,
            _ => bail!("Unexpected service startup configuration."),
        };
        Ok(Registration {
            mode,
            running: svc.status()? != SERVICE_STOPPED,
        })
    }
    fn wait(&self, wanted: u32) -> Result<()> {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let state = self.service()?.status()?;
            if state == wanted {
                return Ok(());
            }
            ensure!(
                state != SERVICE_STOPPED,
                "The helper stopped before becoming ready."
            );
            ensure!(
                Instant::now() < deadline,
                "Timed out waiting for the helper to change state."
            );
            thread::sleep(Duration::from_millis(200));
        }
    }
}

impl Control for Manager {
    fn inspect(&mut self) -> Result<Option<Registration>> {
        if self.current.is_none() {
            match Service::open(self.access) {
                Ok(s) => self.current = Some(s),
                Err(e) if code(&e) == Some(ERROR_SERVICE_DOES_NOT_EXIST) => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        Ok(Some(self.registration()?))
    }
    fn block(&mut self, blocked: bool) -> Result<()> {
        let marker = projects::within(&self.dir, "disabled", false)?;
        if blocked {
            if !marker.try_exists()? {
                fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&marker)?
                    .sync_all()?;
            }
        } else if marker.try_exists()? {
            fs::remove_file(&marker)?;
        }
        Ok(())
    }
    fn register_disabled(&mut self) -> Result<()> {
        ensure!(self.current.is_none(), "Service is already installed.");
        unsafe {
            let scm = Service::checked(OpenSCManagerW(
                null(),
                null(),
                SC_MANAGER_CREATE_SERVICE | SC_MANAGER_CONNECT,
            ))?;
            self.current = Some(Service::checked(CreateServiceW(
                scm.0,
                wide(SERVICE).as_ptr(),
                wide("Agent Harness Desktop restricted runtime").as_ptr(),
                self.access,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_DISABLED,
                SERVICE_ERROR_NORMAL,
                wide(&self.entry).as_ptr(),
                null(),
                null_mut(),
                null(),
                null(),
                null(),
            ))?);
        }
        Ok(())
    }
    fn change_start(&mut self, mode: Start) -> Result<()> {
        self.registration()?;
        let kind = match mode {
            Start::Manual => SERVICE_DEMAND_START,
            Start::Automatic => SERVICE_AUTO_START,
            Start::Disabled => SERVICE_DISABLED,
        };
        unsafe {
            win(ChangeServiceConfigW(
                self.service()?.0,
                SERVICE_NO_CHANGE,
                kind,
                SERVICE_NO_CHANGE,
                null(),
                null(),
                null_mut(),
                null(),
                null(),
                null(),
                null(),
            ))
        }
    }
    fn start_and_verify(&mut self) -> Result<()> {
        self.registration()?;
        unsafe {
            win(StartServiceW(self.service()?.0, 0, null()))?;
        }
        self.wait(SERVICE_RUNNING)
    }
    fn stop_and_wait(&mut self) -> Result<()> {
        let service = self.service()?;
        let status = service.status()?;
        if status == SERVICE_STOPPED {
            return Ok(());
        }
        if status != SERVICE_STOP_PENDING {
            let mut state = SERVICE_STATUS::default();
            unsafe {
                win(ControlService(service.0, SERVICE_CONTROL_STOP, &mut state))?;
            }
        }
        self.wait(SERVICE_STOPPED)
    }
    fn uninstall(&mut self) -> Result<()> {
        ensure!(
            self.service()?.status()? == SERVICE_STOPPED,
            "Wait for service shutdown."
        );
        unsafe {
            win(DeleteService(self.service()?.0))?;
        }
        drop(self.current.take());
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match Service::open(SERVICE_QUERY_STATUS) {
                Err(e) if code(&e) == Some(ERROR_SERVICE_DOES_NOT_EXIST) => return Ok(()),
                Err(e) if code(&e) == Some(ERROR_SERVICE_MARKED_FOR_DELETE) => (),
                Err(e) => return Err(e),
                Ok(_) => (),
            }
            ensure!(
                Instant::now() < deadline,
                "Windows still has the helper open. Check Services before reinstalling."
            );
            thread::sleep(Duration::from_millis(200));
        }
    }
}

pub(super) fn manage(task: AdminTask, p: &MachinePolicy, dir: &Path) -> Result<()> {
    let image = acl::file(dir, BROKER)?;
    let _pin = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&image)?;
    ensure!(
        signed(&image) && artifacts::digest(&image)? == p.client,
        "Broker signature or release mismatch."
    );
    let mut access =
        SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS | SERVICE_STOP | SERVICE_CHANGE_CONFIG;
    if matches!(task, AdminTask::Install | AdminTask::Repair) {
        access |= SERVICE_START;
    }
    if matches!(task, AdminTask::Install | AdminTask::Uninstall) {
        access |= DELETE_SERVICE;
    }
    let mut manager = Manager {
        current: None,
        entry: format!("\"{}\" --machine-service", process::display(&image)),
        dir: dir.to_owned(),
        access,
    };
    lifecycle::apply(&mut manager, task)
}

pub(super) fn verify_disabled(dir: &Path) -> Result<()> {
    let image = acl::file(dir, BROKER)?;
    let mut manager = Manager {
        current: None,
        entry: format!("\"{}\" --machine-service", process::display(&image)),
        dir: dir.to_owned(),
        access: SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS,
    };
    ensure!(
        manager.inspect()?
            == Some(Registration {
                mode: Start::Disabled,
                running: false
            })
            && acl::file(dir, "disabled")?.is_file(),
        "Disable the existing service before changing its package or policy."
    );
    Ok(())
}

// An ordinary desktop must not request the LocalSystem process token. Pin
// the server PID to the SCM record, dedicated image and service account.
pub(super) fn verify_server(dir: &Path, p: &MachinePolicy, pid: u32) -> Result<()> {
    let image = acl::file(dir, BROKER)?;
    let _pin = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&image)?;
    ensure!(
        p.client == artifacts::digest(&image)? && signed(&image),
        "Unverified service binary."
    );
    let mut manager = Manager {
        current: None,
        entry: format!("\"{}\" --machine-service", process::display(&image)),
        dir: dir.to_owned(),
        access: SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS,
    };
    let registration = manager
        .inspect()?
        .context("The registered service is missing.")?;
    ensure!(
        registration.running && registration.mode != Start::Disabled,
        "The helper is not enabled."
    );
    let mut state = SERVICE_STATUS_PROCESS::default();
    let mut size = 0;
    unsafe {
        win(QueryServiceStatusEx(
            manager.service()?.0,
            SC_STATUS_PROCESS_INFO,
            (&mut state as *mut SERVICE_STATUS_PROCESS).cast(),
            size_of_val(&state) as u32,
            &mut size,
        ))?;
    }
    ensure!(
        pid != 0
            && state.dwCurrentState == SERVICE_RUNNING
            && state.dwServiceType == SERVICE_WIN32_OWN_PROCESS
            && state.dwProcessId == pid,
        "The pipe server does not match the running service."
    );
    Ok(())
}
