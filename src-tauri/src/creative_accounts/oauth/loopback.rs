//! One short-lived IPv4 loopback listener. No proxy headers or alternate hosts.
use super::{CLIENT_ID, Flow, Result, Secret, Site};
use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};
use url::form_urlencoded;
use zeroize::Zeroizing;

const HOST: &str = "127.0.0.1:49473";
const LOCAL: &str = "Could not receive the browser sign-in response on this device.";
const BAD: &str = "The browser sign-in response could not be verified. Start a new sign-in.";
const DENIED: &str = "The provider declined or cancelled sign-in.";
const LIMIT: usize = 16384;

pub(super) fn bind() -> Result<TcpListener> {
    TcpListener::bind(HOST).map_err(
        |_| "Local sign-in port 49473 is unavailable. Finish any other sign-in and try again.",
    )
}

// Require the original origin-form request target, without URL normalization.
fn query<'a>(request: &'a str, site: &Site) -> Option<&'a str> {
    let mut lines = request.strip_suffix("\r\n\r\n")?.split("\r\n");
    let target = lines
        .next()?
        .strip_prefix("GET ")?
        .strip_suffix(" HTTP/1.1")?;
    if !target.bytes().all(|c| c.is_ascii_graphic()) || target.contains('#') {
        return None;
    }
    let (path, query) = target.split_once('?')?;
    if path != site.redirect.strip_prefix("http://127.0.0.1:49473")? {
        return None;
    }
    let mut host = false;
    for line in lines {
        let (key, value) = line.split_once(':')?;
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || value.chars().any(|c| c.is_control() && c != '\t')
            || key.eq_ignore_ascii_case("Transfer-Encoding")
            || key.eq_ignore_ascii_case("Content-Length") && value.trim() != "0"
        {
            return None;
        }
        if key.eq_ignore_ascii_case("Host") {
            if host || value.trim() != HOST {
                return None;
            }
            host = true;
        }
    }
    if !host || query.split('&').take(33).count() > 32 {
        return None;
    }
    for escaped in query.split('%').skip(1) {
        if !escaped
            .as_bytes()
            .get(..2)?
            .iter()
            .all(u8::is_ascii_hexdigit)
        {
            return None;
        }
    }
    Some(query)
}

// None discards unrelated requests such as a speculative browser connection.
// A state-bound denial or issuer mismatch ends this specific authorization.
fn parse(request: &str, site: &Site, state: &str) -> Option<Result<Secret>> {
    let mut fields = HashMap::new();
    for (name, value) in form_urlencoded::parse(query(request, site)?.as_bytes()) {
        if fields
            .insert(name, Zeroizing::new(value.into_owned()))
            .is_some()
        {
            return None;
        }
    }
    let field = |key: &str| fields.get(key).map(|s| s.as_str());
    if field("state")? != state {
        return None;
    }
    if field("iss").map_or(site.require_issuer, |v| v != site.issuer)
        || field("resource").is_some_and(|v| v != site.resource)
        || field("client_id").is_some_and(|v| v != CLIENT_ID)
        || field("redirect_uri").is_some_and(|v| v != site.redirect)
        || ["access_token", "refresh_token", "id_token"]
            .iter()
            .any(|k| field(k).is_some())
    {
        return Some(Err(BAD));
    }
    if field("error").is_some() {
        return Some(Err(if field("code").is_some() { BAD } else { DENIED }));
    }
    let Some(code) = fields.remove("code") else {
        return Some(Err(BAD));
    };
    if code.is_empty() || code.len() > 4096 || !code.bytes().all(|b| b.is_ascii_graphic()) {
        return Some(Err(BAD));
    }
    Some(Ok(code))
}

fn reply(socket: &mut TcpStream, received: bool) {
    let (status, message) = if received {
        (
            "200 OK",
            "Agent Harness received a response. Return to the app to check your sign-in. You can close this tab.",
        )
    } else {
        (
            "400 Bad Request",
            "Sign-in was not completed. Return to Agent Harness.",
        )
    };
    let _ = write!(
        socket,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\n\
         Connection: close\r\nContent-Length: {}\r\n\r\n{message}",
        message.len()
    );
}

fn read(
    socket: &mut TcpStream,
    site: &Site,
    state: &str,
    flow: &Flow<'_>,
) -> Option<Result<Secret>> {
    let start = Instant::now();
    let slice = Some(Duration::from_millis(100));
    socket.set_nonblocking(false).ok()?;
    socket.set_read_timeout(slice).ok()?;
    socket.set_write_timeout(slice).ok()?;
    let mut bytes = Zeroizing::new([0u8; LIMIT]);
    let mut used: usize = 0;
    while used < LIMIT && start.elapsed() < Duration::from_secs(2) && flow.check().is_ok() {
        let before = used.saturating_sub(3);
        match socket.read(&mut bytes[used..]) {
            Ok(0) => break,
            Ok(n) => used += n,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                ) =>
            {
                if used == 0 {
                    break;
                }
                continue;
            }
            Err(_) => break,
        }
        if bytes[before..used].windows(4).any(|s| s == b"\r\n\r\n") {
            let response = std::str::from_utf8(&bytes[..used])
                .ok()
                .and_then(|r| parse(r, site, state));
            reply(socket, matches!(response, Some(Ok(_))));
            return response;
        }
    }
    None
}

pub(super) fn receive(
    listener: &TcpListener,
    site: &Site,
    state: &str,
    flow: &Flow<'_>,
) -> Result<Secret> {
    listener.set_nonblocking(true).map_err(|_| LOCAL)?;
    loop {
        flow.check()?;
        match listener.accept() {
            Ok((mut stream, peer)) if peer.ip() == Ipv4Addr::LOCALHOST => {
                if let Some(result) = read(&mut stream, site, state, flow) {
                    flow.check()?;
                    return result;
                }
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(25)),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return Err(LOCAL),
        }
    }
}

#[cfg(test)]
mod tests;
