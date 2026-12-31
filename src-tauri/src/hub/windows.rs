use super::*;
use crate::storage::private::dpapi;
use std::{
    ffi::c_void,
    fs,
    io::{Read, Write},
    ptr::{null, null_mut},
};
use windows_sys::Win32::Networking::WinHttp::*;

const FILE: &str = "hub-device.bin";

pub(super) fn load(root: &Path) -> Result<Option<Account>> {
    let file = root.join(FILE);
    let info = match fs::symlink_metadata(&file) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    use std::os::windows::fs::MetadataExt;
    ensure!(
        info.is_file() && info.file_attributes() & 0x400 == 0 && info.len() <= 32768,
        "Unexpected device store."
    );
    let mut bytes = Vec::new();
    fs::File::open(file)?.take(32769).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 32768, "Device store too large.");
    Ok(Some(serde_json::from_slice(&dpapi(&bytes, false)?)?))
}
pub(super) fn store(root: &Path, a: &Account) -> Result<()> {
    let encrypted = dpapi(&serde_json::to_vec(a)?, true)?;
    let mut temp = tempfile::NamedTempFile::new_in(root)?;
    temp.write_all(&encrypted)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(root.join(FILE))?;
    Ok(())
}
pub(super) fn erase(root: &Path) -> Result<()> {
    let file = root.join(FILE);
    if file.try_exists()? {
        fs::remove_file(file)?;
    }
    Ok(())
}

struct Handle(*mut c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
fn open(ptr: *mut c_void) -> Result<Handle> {
    ensure!(!ptr.is_null(), "WinHTTP unavailable.");
    Ok(Handle(ptr))
}
fn ok(value: i32) -> Result<()> {
    ensure!(value != 0, "Hub connection failed.");
    Ok(())
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(super) fn post(
    url: &tauri::Url,
    op: &str,
    token: Option<&str>,
    body: &[u8],
) -> Result<(u32, Vec<u8>)> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let host = wide(
        url.host_str()
            .context("Missing Hub host.")?
            .trim_matches(['[', ']']),
    );
    let path = wide(&format!("/api/v1/{op}"));
    let mut header = String::from("Content-Type: application/json\r\nAccept: application/json\r\n");
    if let Some(t) = token {
        header.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    let header = wide(&header);
    // No ambient proxy, Windows login, browser cookies, redirects or certificate exceptions.
    unsafe {
        let session = open(WinHttpOpen(
            wide("Agent-Harness/1").as_ptr(),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            null(),
            null(),
            0,
        ))?;
        ok(WinHttpSetTimeouts(session.0, 3000, 3500, 4000, 5000))?;
        let connection = open(WinHttpConnect(
            session.0,
            host.as_ptr(),
            url.port().unwrap_or(443),
            0,
        ))?;
        let flags = if url.scheme() == "https" {
            WINHTTP_FLAG_SECURE
        } else {
            0
        };
        let request = open(WinHttpOpenRequest(
            connection.0,
            wide("POST").as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            flags,
        ))?;
        let deny =
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        ok(WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&raw const deny).cast(),
            size_of_val(&deny) as u32,
        ))?;
        ok(WinHttpSendRequest(
            request.0,
            header.as_ptr(),
            (header.len() - 1) as u32,
            body.as_ptr().cast(),
            body.len() as u32,
            body.len() as u32,
            0,
        ))?;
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
        let mut bytes = Vec::new();
        if status == 200 {
            let mut buf = [0u8; 16384];
            loop {
                ensure!(Instant::now() < deadline, "Hub deadline exceeded.");
                let mut n = 0u32;
                ok(WinHttpReadData(
                    request.0,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut n,
                ))?;
                if n == 0 {
                    break;
                }
                ensure!(
                    bytes.len() + n as usize
                        <= if op == "transfer" {
                            TRANSFER_LIMIT
                        } else {
                            MAX_RESPONSE
                        },
                    "Hub response is too large."
                );
                bytes.extend_from_slice(&buf[..n as usize]);
            }
        }
        Ok((status, bytes))
    }
}
