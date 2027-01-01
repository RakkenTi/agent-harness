//! Deserialize only the access grant. Unrequested tokens are never retained.
use super::{EXCHANGE, Grant, Provider, Reply, Result, Secret, Site, json};
use serde::{Deserialize, Deserializer, de::IgnoredAny};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const PERMISSIONS: &str = "The granted permissions differ from the requested access. Review the provider’s consent screen.";

#[derive(Deserialize)]
struct Response {
    #[serde(deserialize_with = "secret")]
    access_token: Secret,
    token_type: String,
    #[serde(default, deserialize_with = "present")]
    scope: Option<String>,
    #[serde(default, deserialize_with = "present")]
    expires_in: Option<Seconds>,
    #[serde(default, deserialize_with = "present")]
    error: Option<IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Seconds {
    Count(u64),
    Decimal(String),
}

fn secret<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Secret, D::Error> {
    String::deserialize(d).map(Zeroizing::new)
}

// A field may be absent, but an explicit null must not inherit the request.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn lifetime(value: Option<Seconds>) -> Result<Duration> {
    let seconds = match value {
        Some(Seconds::Count(n)) => n,
        Some(Seconds::Decimal(s)) if s.bytes().all(|b| b.is_ascii_digit()) => {
            s.parse::<u64>().map_err(|_| EXCHANGE)?
        }
        Some(_) => return Err(EXCHANGE),
        None => 900,
    };
    Ok(Duration::from_secs(seconds.saturating_sub(5).min(3600)))
}

fn contains(scopes: &str, item: &str) -> bool {
    scopes.split(' ').any(|s| s == item)
}

fn creation(site: &Site, create: bool, response: Option<&str>) -> Result<bool> {
    // RFC 6749 section 5.1 permits scope omission for an unchanged grant.
    let requested = site.scopes(create);
    let actual = response.unwrap_or(requested);
    if !actual.is_empty()
        && !actual
            .split(' ')
            .all(|s| !s.is_empty() && contains(requested, s))
        || !site
            .read
            .split_ascii_whitespace()
            .all(|s| contains(actual, s))
    {
        return Err(PERMISSIONS);
    }
    Ok(create
        && site
            .create
            .split_ascii_whitespace()
            .all(|s| contains(actual, s)))
}

pub(super) fn decode(
    provider: Provider,
    site: &Site,
    create: bool,
    response: Reply,
    sent: Instant,
) -> Result<Grant> {
    let reply: Response = json(response, EXCHANGE)?;
    let access = reply.access_token;
    // RFC 6750 b64token. Never accept whitespace or controls in header data.
    let token = access.trim_end_matches('=');
    if reply.error.is_some()
        || !reply.token_type.eq_ignore_ascii_case("Bearer")
        || token.is_empty()
        || access.len() > 16384
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b))
    {
        return Err(EXCHANGE);
    }
    let expires = sent + lifetime(reply.expires_in)?;
    if expires <= Instant::now() {
        return Err(EXCHANGE);
    }
    Ok(Grant {
        provider,
        resource: site.resource,
        access,
        expires,
        create: creation(site, create, reply.scope.as_deref())?,
    })
}
