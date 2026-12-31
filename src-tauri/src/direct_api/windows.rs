//! Current user's local, non-roaming Windows vault and direct TLS.
use super::*;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{ERROR_NOT_FOUND, GetLastError},
    Networking::WinHttp::*,
    Security::Credentials::*,
};

pub(super) const STORAGE: &str = "Windows Credential Manager";
pub(super) fn vault(action: &str, scope: &str, mut input: Vec<u8>) -> Result<Vec<u8>> {
    let mut target = wide(scope);
    // Generic credentials belong to the signed-in account. LOCAL_MACHINE
    // prevents roaming to other machines, it does not share across users.
    unsafe {
        match action {
            "store" => {
                ensure!(input.len() <= 2048, VAULT);
                let mut user = wide("Agent Harness Desktop");
                let account = CREDENTIALW {
                    Type: CRED_TYPE_GENERIC,
                    TargetName: target.as_mut_ptr(),
                    UserName: user.as_mut_ptr(),
                    CredentialBlobSize: input.len() as u32,
                    CredentialBlob: input.as_mut_ptr(),
                    Persist: CRED_PERSIST_LOCAL_MACHINE,
                    ..Default::default()
                };
                let ok = CredWriteW(&account, 0);
                input.fill(0);
                ensure!(ok != 0, VAULT);
            }
            "lookup" => {
                let mut ptr = null_mut();
                ensure!(
                    CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) != 0
                        && !ptr.is_null(),
                    VAULT
                );
                let item = &*ptr;
                let bytes = if (1..=2048).contains(&item.CredentialBlobSize)
                    && !item.CredentialBlob.is_null()
                {
                    Some(
                        std::slice::from_raw_parts(
                            item.CredentialBlob,
                            item.CredentialBlobSize as usize,
                        )
                        .to_vec(),
                    )
                } else {
                    None
                };
                CredFree(ptr.cast());
                return bytes.context(VAULT);
            }
            "clear" => ensure!(
                CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) != 0
                    || GetLastError() == ERROR_NOT_FOUND,
                VAULT
            ),
            _ => bail!(BAD),
        }
    }
    Ok(Vec::new())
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
    ensure!(value != 0, "API connection failed.");
    Ok(())
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(super) fn send(endpoint: Endpoint, key: &str, body: &[u8]) -> Result<(u32, Vec<u8>)> {
    ensure!(valid_key(key), VAULT);
    let deadline = Instant::now() + Duration::from_secs(if endpoint.paid() { 135 } else { 15 });
    let host = wide(endpoint.host());
    let path = wide(endpoint.path());
    let header = format!(
        "Content-Type: application/json\r\nAccept: application/json\r\nAuthorization: Bearer {key}\r\n"
    );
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
        let receive = if endpoint.paid() { 120_000 } else { 5000 };
        ok(WinHttpSetTimeouts(session.0, 3000, 3500, 4000, receive))?;
        let connection = open(WinHttpConnect(session.0, host.as_ptr(), 443, 0))?;
        let flags = WINHTTP_FLAG_SECURE;
        let request = open(WinHttpOpenRequest(
            connection.0,
            wide(endpoint.verb()).as_ptr(),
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
        let limit = endpoint.read_limit(status);
        if limit != 0 {
            let mut buf = [0u8; 16384];
            loop {
                ensure!(Instant::now() < deadline, "API deadline exceeded.");
                let mut n = 0u32;
                ok(WinHttpReadData(
                    request.0,
                    buf.as_mut_ptr().cast(),
                    buf.len().min(limit - bytes.len() + 1) as u32,
                    &mut n,
                ))?;
                if n == 0 {
                    break;
                }
                if bytes.len() + n as usize > limit {
                    // Never classify a truncated error body as a billing denial.
                    ensure!(status != 200, "API response is too large.");
                    return Ok((status, Vec::new()));
                }
                bytes.extend_from_slice(&buf[..n as usize]);
            }
        }
        Ok((status, bytes))
    }
}
