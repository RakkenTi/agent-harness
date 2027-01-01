//! Synchronous direct TLS from the background IPC worker. The host is
//! constant. Do not follow redirects or inherit Windows or browser identity.
use super::{credential::Key, wire::Request};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::Networking::WinHttp::*;

const FAILED: &str = "No confirmed response from Roblox. No retry was attempted.";
const LIMIT: usize = 256 * 1024;
#[derive(Debug)]
pub(super) struct Rejected(u32);
impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let why = match self.0 {
            401 | 403 => "Check the key, resource scopes and owner permissions.",
            404 => "Check the experience, place or fixture identifiers.",
            429 => "Wait for the rate limit to reset.",
            _ => "Check the requested content and Roblox requirements.",
        };
        write!(f, "Roblox rejected this request (HTTP {}). {why}", self.0)
    }
}
impl std::error::Error for Rejected {}

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
fn handle(ptr: *mut c_void) -> Result<Handle> {
    ensure!(!ptr.is_null(), FAILED);
    Ok(Handle(ptr))
}
fn ok(result: i32) -> Result<()> {
    ensure!(result != 0, FAILED);
    Ok(())
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

pub(super) fn decode(status: u32, bytes: &[u8], message: bool) -> Result<Value> {
    if matches!(status, 400 | 401 | 403 | 404 | 409 | 413 | 415 | 422 | 429) {
        return Err(Rejected(status).into());
    }
    ensure!(status == 200 && bytes.len() <= LIMIT, FAILED);
    if message && bytes.is_empty() {
        return Ok(Value::Null);
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!(FAILED))?;
    ensure!(
        value.is_object() && (!message || value == serde_json::json!({})),
        FAILED
    );
    Ok(value)
}

pub(super) fn send(key: &Key, data: Request) -> Result<Value> {
    key.validate()?;
    ensure!(
        (data.path.starts_with("/cloud/v2/") || data.path.starts_with("/assets/v1/"))
            && data
                .path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-:".contains(&b))
            && matches!(data.verb, "GET" | "POST" | "PATCH")
            && data.body.len() <= 20_010_000
            && !data.content_type.chars().any(char::is_control),
        FAILED
    );
    ensure!(
        !data
            .body
            .windows(key.bytes().len())
            .any(|part| part == key.bytes()),
        "Remove private material from the upload."
    );
    let deadline = Instant::now() + Duration::from_secs(75);
    unsafe {
        let session = handle(WinHttpOpen(
            wide("Agent-Harness/Roblox").as_ptr(),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            null(),
            null(),
            0,
        ))?;
        ok(WinHttpSetTimeouts(session.0, 4000, 6000, 30000, 20000))?;
        let connection = handle(WinHttpConnect(
            session.0,
            wide("apis.roblox.com").as_ptr(),
            443,
            0,
        ))?;
        let request = handle(WinHttpOpenRequest(
            connection.0,
            wide(data.verb).as_ptr(),
            wide(&data.path).as_ptr(),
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
        let mut headers = Vec::<u16>::with_capacity(2300);
        if !data.content_type.is_empty() {
            headers.extend(format!("Content-Type: {}\r\n", data.content_type).encode_utf16());
        }
        headers.extend("Accept: application/json\r\nx-api-key: ".encode_utf16());
        headers.extend(key.bytes().iter().map(|b| *b as u16));
        headers.extend("\r\n\0".encode_utf16());
        let size = data.body.len() as u32;
        let sent = WinHttpSendRequest(
            request.0,
            headers.as_ptr(),
            (headers.len() - 1) as u32,
            if size == 0 {
                null()
            } else {
                data.body.as_ptr().cast()
            },
            size,
            size,
            0,
        );
        headers.fill(0);
        ok(sent)?;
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
        if status != 200 {
            return decode(status, &[], false);
        }
        let mut bytes = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        loop {
            ensure!(Instant::now() < deadline, FAILED);
            let mut read = 0u32;
            ok(WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
            ))?;
            if read == 0 {
                break;
            }
            ensure!(bytes.len() + read as usize <= LIMIT, FAILED);
            bytes.extend_from_slice(&buf[..read as usize]);
        }
        ensure!(
            !bytes
                .windows(key.bytes().len())
                .any(|part| part == key.bytes()),
            FAILED
        );
        decode(status, &bytes, data.path.ends_with(":publishMessage"))
    }
}
