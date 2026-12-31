//! HTTPS-only, synchronous, bounded reads on a background thread. The single
//! permitted origin is compiled into the release. Never follow a redirect or
//! send browser cookies or the current Windows user's credentials.
use anyhow::{Context, Result, ensure};
use std::{
    ffi::c_void,
    io::{self, Read},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::Networking::WinHttp::*;

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
fn handle(h: *mut c_void) -> io::Result<Handle> {
    if h.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(Handle(h))
    }
}
fn ok(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

// WinHTTP handles must close in child-first order.
pub(super) struct Body {
    request: Handle,
    _connection: Handle,
    _session: Handle,
    deadline: Instant,
}
impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if buf.is_empty() {
            return Ok(0);
        }
        let mut count = 0;
        unsafe {
            ok(WinHttpReadData(
                self.request.0,
                buf.as_mut_ptr().cast(),
                buf.len().min(256 * 1024) as u32,
                &mut count,
            ))?;
        }
        Ok(count as usize)
    }
}

pub(super) fn endpoint(value: &str) -> Result<tauri::Url> {
    let url = tauri::Url::parse(value)?;
    ensure!(
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && url.query().is_none()
            && url.path().ends_with('/')
            && !value.contains('\\')
            && !value.chars().any(char::is_control),
        "Release source must be a fixed HTTPS directory without credentials."
    );
    Ok(url)
}
pub(super) fn open(directory: &tauri::Url, file: &str) -> Result<Body> {
    let url = directory.join(file)?;
    ensure!(
        url.origin() == directory.origin() && url.path().starts_with(directory.path()),
        "Unapproved release location."
    );
    let host = wide(url.host_str().context("Missing feed host.")?);
    let path = wide(url.path());
    let timeout = if file == "catalog.json" { 45 } else { 1200 };
    let deadline = Instant::now() + Duration::from_secs(timeout);
    // WinHTTP's default TLS certificate and host checks remain in force.
    unsafe {
        let session = handle(WinHttpOpen(
            wide("Agent-Harness/1").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        ok(WinHttpSetTimeouts(session.0, 5000, 10000, 15000, 20000))?;
        let connection = handle(WinHttpConnect(
            session.0,
            host.as_ptr(),
            url.port().unwrap_or(443),
            0,
        ))?;
        let request = handle(WinHttpOpenRequest(
            connection.0,
            wide("GET").as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let deny =
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        ok(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&raw const deny).cast(),
            size_of_val(&deny) as u32,
        ))?;
        ok(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
        ok(WinHttpReceiveResponse(request.0, null_mut()))?;
        let mut status = 0u32;
        let mut len = size_of_val(&status) as u32;
        ok(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut len,
            null_mut(),
        ))?;
        ensure!(status == 200, "The release server returned HTTP {status}.");
        Ok(Body {
            request,
            _connection: connection,
            _session: session,
            deadline,
        })
    }
}
