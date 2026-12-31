//! Launch managed Windows tools with their kill-on-close job in the startup
//! attribute list. There is no interval in which the child can run unowned.
//! External editors and the updater have a separate, intentional lifetime.
use super::*;
use std::{
    ffi::c_void,
    io::{self, PipeReader, PipeWriter},
    mem::{size_of, size_of_val},
    os::windows::{ffi::OsStrExt, io::RawHandle, process::ExitStatusExt},
    process::ExitStatus,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{Console::*, Threading::*},
};

fn wide(value: &OsStr) -> Result<Vec<u16>> {
    let mut v = value.encode_wide().collect::<Vec<_>>();
    ensure!(
        !v.contains(&0),
        "A launch parameter contains a null character."
    );
    v.push(0);
    Ok(v)
}

// Quote every argument, including empty strings. Backslashes are literal
// except before a quote or the closing delimiter (Windows argv rules).
fn command_line(cmd: &Command) -> Result<Vec<u16>> {
    let mut line = Vec::new();
    for arg in std::iter::once(cmd.get_program()).chain(cmd.get_args()) {
        if !line.is_empty() {
            line.push(32);
        }
        line.push(34);
        let mut slashes = 0;
        for c in arg.encode_wide() {
            ensure!(c != 0, "Invalid tool argument.");
            if c == 92 {
                slashes += 1;
                continue;
            }
            let count = if c == 34 { slashes * 2 + 1 } else { slashes };
            line.extend(std::iter::repeat_n(92, count));
            line.push(c);
            slashes = 0;
        }
        line.extend(std::iter::repeat_n(92, slashes * 2));
        line.push(34);
    }
    line.push(0);
    ensure!(line.len() <= 32767, "Tool command line is too long.");
    Ok(line)
}

fn environment(cmd: &Command) -> Result<Vec<u16>> {
    // hidden() constructs the filtered environment explicitly. Only forward
    // configured pairs so the broker's much smaller allowlist stays intact.
    let mut vars = Vec::new();
    for (key, value) in cmd.get_envs() {
        if let Some(value) = value {
            let name = wide(key)?;
            ensure!(
                name.len() > 1 && !name.contains(&61),
                "Invalid environment key."
            );
            vars.extend_from_slice(&name[..name.len() - 1]);
            vars.push(61);
            vars.extend(wide(value)?);
        }
    }
    if vars.is_empty() {
        vars.push(0);
    }
    vars.push(0);
    Ok(vars)
}

struct Attributes(Vec<usize>);
impl Attributes {
    fn new() -> Result<Self> {
        let mut len = 0;
        // SAFETY: first query the system's required buffer size. The vector
        // remains aligned and at a stable address until Delete... runs.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 3, 0, &mut len);
            ensure!(len != 0, "Process attributes unavailable.");
            let mut words = vec![0usize; len.div_ceil(size_of::<usize>())];
            if InitializeProcThreadAttributeList(words.as_mut_ptr().cast(), 3, 0, &mut len) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            Ok(Self(words))
        }
    }
    fn ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }
    // SAFETY: the value and referenced resources must live until launch.
    unsafe fn attach(&mut self, kind: u32, value: *const c_void, len: usize) -> Result<()> {
        if unsafe {
            UpdateProcThreadAttribute(self.ptr(), 0, kind as usize, value, len, null_mut(), null())
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.ptr());
        }
    }
}

fn copy_stream(handle: RawHandle) -> Result<OwnedHandle> {
    // SAFETY: duplicate only a caller-owned stream in our process. The
    // attribute list below limits inheritance to the three temporary copies.
    unsafe {
        let current = GetCurrentProcess();
        let mut copy = null_mut();
        if DuplicateHandle(
            current,
            handle,
            current,
            &mut copy,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(OwnedHandle::from_raw_handle(copy))
    }
}

enum Streams<'a> {
    Redirected(&'a [RawHandle; 3]),
    Terminal(&'a Console),
    Window(Option<&'a mut [u16]>),
}

pub(crate) struct Child {
    job: OwnedHandle,
    process: OwnedHandle,
    pid: u32,
    pub stdin: Option<PipeWriter>,
}

impl Child {
    fn spawn(cmd: &Command, streams: Streams<'_>, boundary: Option<&Isolation>) -> Result<Self> {
        let program = Path::new(cmd.get_program());
        ensure!(
            program.is_absolute(),
            "Select a tool by its full installed path."
        );
        let exe = wide(program.as_os_str())?;
        let cwd = cmd
            .get_current_dir()
            .map(|p| wide(p.as_os_str()))
            .transpose()?;
        let mut line = command_line(cmd)?;
        let vars = environment(cmd)?;
        let job = new_job()?;
        let job_handle = job.as_raw_handle();
        let capabilities = boundary.map(Isolation::capabilities);
        let mut attributes = Attributes::new()?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.lpAttributeList = attributes.ptr();
        let mut flags = CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;
        let mut process = PROCESS_INFORMATION::default();
        // SAFETY: both attributes, all buffers and handles outlive the system
        // call. No job handle is inherited. A failure never falls back to an
        // unmanaged spawn.
        unsafe {
            attributes.attach(
                PROC_THREAD_ATTRIBUTE_JOB_LIST,
                (&raw const job_handle).cast(),
                size_of::<RawHandle>(),
            )?;
            if let Some(ref caps) = capabilities {
                attributes.attach(
                    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
                    (caps as *const windows_sys::Win32::Security::SECURITY_CAPABILITIES).cast(),
                    size_of_val(caps),
                )?;
            }
            let inherit = match streams {
                Streams::Redirected(handles) => {
                    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                    [
                        startup.StartupInfo.hStdInput,
                        startup.StartupInfo.hStdOutput,
                        startup.StartupInfo.hStdError,
                    ] = *handles;
                    flags |= CREATE_NO_WINDOW;
                    attributes.attach(
                        PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                        handles.as_ptr().cast(),
                        size_of_val(handles),
                    )?;
                    1
                }
                Streams::Window(desktop) => {
                    startup.StartupInfo.lpDesktop = desktop.map_or(null_mut(), |v| v.as_mut_ptr());
                    flags |= CREATE_NO_WINDOW;
                    0
                }
                Streams::Terminal(console) => {
                    // Give ConPTY all three streams, even if the supervisor's
                    // own output is redirected to a file or a pipe.
                    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
                    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                    startup.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
                    startup.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
                    startup.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
                    attributes.attach(
                        PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                        console.0 as *const c_void,
                        size_of::<HPCON>(),
                    )?;
                    0
                }
            };
            if CreateProcessW(
                exe.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                inherit,
                flags,
                vars.as_ptr().cast(),
                cwd.as_ref().map_or(null(), |p| p.as_ptr()),
                &startup.StartupInfo,
                &mut process,
            ) == 0
            {
                return Err(io::Error::last_os_error())
                    .context("Cannot start the tool in a managed Windows job.");
            }
            drop(OwnedHandle::from_raw_handle(process.hThread));
            Ok(Self {
                job,
                process: OwnedHandle::from_raw_handle(process.hProcess),
                pid: process.dwProcessId,
                stdin: None,
            })
        }
    }
    pub(crate) fn window(
        cmd: &Command,
        isolation: &Isolation,
        desktop: Option<&mut [u16]>,
    ) -> Result<Self> {
        Self::spawn(cmd, Streams::Window(desktop), Some(isolation))
    }
    pub(crate) fn redirected(
        cmd: &Command,
        input: &impl AsRawHandle,
        output: &impl AsRawHandle,
        errors: &impl AsRawHandle,
    ) -> Result<Self> {
        Self::redirect_in(cmd, input, output, errors, None)
    }
    fn redirect_in(
        cmd: &Command,
        input: &impl AsRawHandle,
        output: &impl AsRawHandle,
        errors: &impl AsRawHandle,
        boundary: Option<&Isolation>,
    ) -> Result<Self> {
        let handles = [
            copy_stream(input.as_raw_handle())?,
            copy_stream(output.as_raw_handle())?,
            copy_stream(errors.as_raw_handle())?,
        ];
        Self::spawn(
            cmd,
            Streams::Redirected(&handles.each_ref().map(AsRawHandle::as_raw_handle)),
            boundary,
        )
    }
    pub(crate) fn piped(
        cmd: &Command,
        boundary: Option<&Isolation>,
    ) -> Result<(Self, PipeReader, PipeReader)> {
        let (input, send) = io::pipe()?;
        let (out, output) = io::pipe()?;
        let (err, errors) = io::pipe()?;
        let mut child = Self::redirect_in(cmd, &input, &output, &errors, boundary)?;
        child.stdin = Some(send);
        Ok((child, out, err))
    }
    #[cfg(test)]
    pub(super) fn in_job(&self) -> io::Result<bool> {
        let mut member = 0;
        if unsafe {
            IsProcessInJob(
                self.process.as_raw_handle(),
                self.job.as_raw_handle(),
                &mut member,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(member != 0)
    }
    /// Applies to this worker and its descendants only, before sending the task.
    pub(crate) fn cpu_cap(&self, percent: u32) -> Result<()> {
        ensure!((1..=100).contains(&percent), "Invalid worker CPU limit.");
        if percent == 100 {
            return Ok(());
        }
        let info = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
            ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
            Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 {
                CpuRate: percent * 100,
            },
        };
        // SAFETY: the private job handle and typed input live through the call.
        if unsafe {
            SetInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectCpuRateControlInformation,
                (&info as *const JOBOBJECT_CPU_RATE_CONTROL_INFORMATION).cast(),
                size_of_val(&info) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error())
                .context("Could not enforce this worker's CPU limit. The task was not sent.");
        }
        Ok(())
    }
    pub(crate) fn usage_detail(&self) -> (Option<usize>, Vec<u32>) {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // The process list has two DWORD counts followed by pointer-sized IDs.
        let mut list = [0usize; 130];
        unsafe {
            let peak = (QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&mut info as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of_val(&info) as u32,
                null_mut(),
            ) != 0)
                .then_some(info.PeakJobMemoryUsed);
            let mut ids = vec![];
            if QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicProcessIdList,
                list.as_mut_ptr().cast(),
                size_of_val(&list) as u32,
                null_mut(),
            ) != 0
            {
                let entry = &*(list.as_ptr() as *const JOBOBJECT_BASIC_PROCESS_ID_LIST);
                let offset = 8 / size_of::<usize>();
                if let Some(slice) =
                    list.get(offset..offset + entry.NumberOfProcessIdsInList as usize)
                {
                    ids.extend(slice.iter().map(|id| *id as u32));
                }
            }
            (peak, ids)
        }
    }
    pub(crate) fn workload(&self) -> io::Result<(u32, i64, u64)> {
        let mut info = JOBOBJECT_BASIC_AND_IO_ACCOUNTING_INFORMATION::default();
        // SAFETY: only the owned job's counters are queried, with a fully sized buffer.
        if unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicAndIoAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_AND_IO_ACCOUNTING_INFORMATION).cast(),
                size_of_val(&info) as u32,
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let basic = info.BasicInfo;
        Ok((
            basic.ActiveProcesses,
            basic.TotalKernelTime + basic.TotalUserTime,
            info.IoInfo.WriteTransferCount,
        ))
    }
    pub(crate) fn id(&self) -> u32 {
        self.pid
    }
    pub(crate) fn kill(&self) -> io::Result<()> {
        // SAFETY: only this child's private job is terminated.
        if unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    fn status(&self, timeout: u32) -> io::Result<Option<ExitStatus>> {
        let handle = self.process.as_raw_handle();
        // SAFETY: the child owns this handle throughout the wait and query.
        unsafe {
            let mut code = 0;
            match WaitForSingleObject(handle, timeout) {
                WAIT_TIMEOUT => Ok(None),
                WAIT_OBJECT_0 if GetExitCodeProcess(handle, &mut code) != 0 => {
                    Ok(Some(ExitStatus::from_raw(code)))
                }
                _ => Err(io::Error::last_os_error()),
            }
        }
    }
    pub(crate) fn try_wait(&self) -> io::Result<Option<ExitStatus>> {
        self.status(0)
    }
    pub(crate) fn wait(&self) -> io::Result<ExitStatus> {
        self.status(INFINITE)?
            .ok_or_else(|| io::Error::other("No tool exit status"))
    }
}

pub(crate) struct Console(HPCON);
impl Console {
    pub(crate) fn launch(
        cmd: &Command,
        size: COORD,
    ) -> Result<(Self, Child, PipeWriter, PipeReader)> {
        let (input, send) = io::pipe()?;
        let (out, output) = io::pipe()?;
        let mut console = 0;
        // SAFETY: ConPTY retains its own ends. The parent continuously drains
        // output, including while the console is closing.
        let code = unsafe {
            CreatePseudoConsole(
                size,
                input.as_raw_handle(),
                output.as_raw_handle(),
                0,
                &mut console,
            )
        };
        ensure!(code >= 0, "Windows terminal unavailable ({code:#x}).");
        let console = Self(console);
        let child = Child::spawn(cmd, Streams::Terminal(&console), None)?;
        Ok((console, child, send, out))
    }
    pub(crate) fn resize(&self, size: COORD) -> Result<()> {
        let code = unsafe { ResizePseudoConsole(self.0, size) };
        ensure!(code >= 0, "Could not resize the terminal ({code:#x}).");
        Ok(())
    }
}
impl Drop for Console {
    fn drop(&mut self) {
        unsafe {
            ClosePseudoConsole(self.0);
        }
    }
}
