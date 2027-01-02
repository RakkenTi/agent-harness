//! The host chooses every endpoint. No HTTP address, auth header or command
//! comes from an IPC request, a tool result, or a discovered endpoint.
use super::{Http, Provider, Region, Reply, oauth};
use reqwest::{
    blocking::Client,
    header::{HeaderMap, HeaderName, HeaderValue},
};
use std::{
    io::Read,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const FAILED: &str = "Could not complete the private HTTPS request.";
const INVALID: &str = "The account service returned an unsupported response.";
const DENIED: &str = "That account request is unavailable.";
const JSON: &str = "application/json";
const FORM: &str = "application/x-www-form-urlencoded";

pub(super) struct Https(pub(super) Provider, pub(super) Region);

#[cfg(test)]
mod tests;

fn route(
    provider: Provider,
    region: Region,
    url: &str,
    body: Option<(&str, &str)>,
    headers: &[(&str, &str)],
) -> Result<usize, &'static str> {
    let site = oauth::metadata::regional(provider, region);
    let allowed = match body {
        None if url == site.protected || url == site.metadata => false,
        Some((FORM, text))
            if (url == site.token || url == site.revoke) && text.len() <= 128 * 1024 =>
        {
            false
        }
        Some((JSON, text)) if url == site.resource && text.len() <= 128 * 1024 => true,
        _ => return Err(DENIED),
    };
    let mut seen = Vec::new();
    for (name, value) in headers {
        let valid = match *name {
            "Accept" => true,
            "Authorization" => allowed && value.starts_with("Bearer ") && value.len() > 7,
            "MCP-Session-Id" | "MCP-Protocol-Version" | "Mcp-Method" | "Mcp-Name" => allowed,
            _ => false,
        };
        if !valid
            || seen.contains(name)
            || value.len() > 16400
            || value.bytes().any(|b| !matches!(b, 32..=126))
        {
            return Err(DENIED);
        }
        seen.push(*name);
    }
    if allowed != seen.contains(&"Authorization") {
        return Err(DENIED);
    }
    Ok(if allowed { 4 * 1024 * 1024 } else { 128 * 1024 })
}

fn header(headers: &HeaderMap, name: &str, max: usize) -> Result<Option<String>, &'static str> {
    let mut all = headers.get_all(name).iter();
    let Some(value) = all.next() else {
        return Ok(None);
    };
    if all.next().is_some() || value.len() > max {
        return Err(INVALID);
    }
    Ok(Some(value.to_str().map_err(|_| INVALID)?.to_owned()))
}

fn read_limited(
    mut reader: impl Read,
    max: usize,
    deadline: Instant,
) -> Result<String, &'static str> {
    let mut data = Zeroizing::new(Vec::new());
    let mut block = Zeroizing::new([0u8; 8192]);
    loop {
        if Instant::now() >= deadline {
            return Err(FAILED);
        }
        let n = reader.read(&mut *block).map_err(|_| FAILED)?;
        if n == 0 {
            break;
        }
        if n > max - data.len() {
            return Err(INVALID);
        }
        data.extend_from_slice(&block[..n]);
    }
    std::str::from_utf8(&data)
        .map(str::to_owned)
        .map_err(|_| INVALID)
}

impl Http for Https {
    fn region(&self) -> Region {
        self.1
    }
    fn request(
        &self,
        url: &str,
        body: Option<(&str, &str)>,
        headers: &[(&str, &str)],
    ) -> Result<Reply, &'static str> {
        let limit = route(self.0, self.1, url, body, headers)?;
        // A fresh direct connection deliberately prevents pooling across grant
        // boundaries. A failed POST (especially a creation) is never replayed.
        let timeout = if url == self.resource(self.0) {
            Duration::from_secs(35)
        } else {
            Duration::from_secs(14)
        };
        let deadline = Instant::now() + timeout;
        let client = Client::builder()
            .https_only(true)
            .tls_version_min(reqwest::tls::Version::TLS_1_2)
            .no_proxy()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(0)
            .connect_timeout(Duration::from_secs(8))
            .timeout(timeout)
            .user_agent(concat!("Agent-Harness-Desktop/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| FAILED)?;
        let mut req = match body {
            None => client.get(url),
            Some((mime, data)) => client
                .post(url)
                .header("Content-Type", mime)
                .body(data.to_owned()),
        };
        for (name, raw) in headers {
            let mut value = HeaderValue::from_str(raw).map_err(|_| DENIED)?;
            value.set_sensitive(matches!(*name, "Authorization" | "MCP-Session-Id"));
            req = req.header(
                HeaderName::from_bytes(name.as_bytes()).map_err(|_| DENIED)?,
                value,
            );
        }
        let res = req.send().map_err(|_| FAILED)?;
        if res.status().is_redirection()
            || res
                .content_length()
                .is_some_and(|length| length > limit as u64)
            || res.headers().contains_key("content-encoding")
        {
            return Err(INVALID);
        }
        let status = res.status().as_u16();
        let content_type = header(res.headers(), "content-type", 256)?.unwrap_or_default();
        let session = header(res.headers(), "mcp-session-id", 1024)?;
        // Standard streamable HTTP closes a POST stream once its response is
        // delivered. The same deadline and byte budget apply to SSE and JSON.
        let body = read_limited(res, limit, deadline)?;
        Ok(Reply {
            status,
            content_type,
            session,
            body,
        })
    }
}

pub(super) fn auth_target(provider: Provider, region: Region, target: &str) -> bool {
    let site = oauth::metadata::regional(provider, region);
    let Some(query) = target
        .strip_prefix(site.authorize)
        .and_then(|v| v.strip_prefix('?'))
    else {
        return false;
    };
    if query.is_empty()
        || query.len() > 8192
        || !query
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'"' | b'\\'))
    {
        return false;
    }
    let mut names = std::collections::HashSet::new();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let valid = match key.as_ref() {
            "resource" => value == site.resource,
            "redirect_uri" => value == site.redirect,
            "client_id" => value == oauth::CLIENT_ID,
            "response_type" => value == "code",
            "code_challenge_method" => value == "S256",
            "code_challenge" | "state" => value.len() >= 32,
            "scope" => value == site.read || value == site.create,
            _ => false,
        };
        if !valid || !names.insert(key) {
            return false;
        }
    }
    [
        "resource",
        "redirect_uri",
        "client_id",
        "response_type",
        "code_challenge_method",
        "code_challenge",
        "state",
    ]
    .iter()
    .all(|k| names.contains(*k))
        && (site.read.is_empty() || names.contains("scope"))
}

pub(super) fn authorize_page(
    provider: Provider,
    region: Region,
    target: &str,
) -> Result<(), &'static str> {
    if !auth_target(provider, region, target) {
        return Err(DENIED);
    }
    launch(target)
}

pub(super) fn preview(id: &str) -> Result<(), &'static str> {
    let song = uuid::Uuid::parse_str(id).map_err(|_| DENIED)?;
    if id != song.to_string() || song.is_nil() {
        return Err(DENIED);
    }
    launch(&format!("https://suno.com/song/{song}"))
}

const BROWSER: &str = "Could not open the system browser.";
#[cfg(windows)]
pub(crate) fn launch(target: &str) -> Result<(), &'static str> {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = Zeroizing::new(target.encode_utf16().chain([0]).collect::<Vec<_>>());
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            windows_sys::w!("open"),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize > 32 {
        Ok(())
    } else {
        Err(BROWSER)
    }
}

#[cfg(unix)]
pub(crate) fn launch(target: &str) -> Result<(), &'static str> {
    use std::process::{Command, Stdio};
    #[cfg(target_os = "macos")]
    let mut command = Command::new("/usr/bin/open");
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let mut cmd = Command::new("/usr/bin/gio");
        cmd.arg("open");
        cmd
    };
    command.env_clear().env("PATH", "/usr/bin:/bin");
    for key in [
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "DISPLAY",
        "XAUTHORITY",
        "DBUS_SESSION_BUS_ADDRESS",
        "WAYLAND_DISPLAY",
        "XDG_CURRENT_DESKTOP",
        "XDG_RUNTIME_DIR",
        "XDG_DATA_DIRS",
        "XDG_CONFIG_HOME",
        "XDG_SESSION_TYPE",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let mut child = command
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| BROWSER)?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
