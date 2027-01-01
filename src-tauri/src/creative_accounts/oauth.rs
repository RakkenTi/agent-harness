//! Public desktop OAuth client. One authorization code, one provider, no token store.
use super::{Http, Provider, Reply};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use metadata::Site;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::{
    net::TcpListener,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use url::{Url, form_urlencoded};
use uuid::Uuid;
use zeroize::Zeroizing;

mod loopback;
pub(super) mod metadata;
#[cfg(test)]
mod tests;
mod token;

type Result<T> = std::result::Result<T, &'static str>;
type Secret = Zeroizing<String>;
pub(super) const CLIENT_ID: &str = "https://rakkenti.github.io/agent-harness/oauth/client.json";
const FORM: &str = "application/x-www-form-urlencoded";
const ACCEPT: &[(&str, &str)] = &[("Accept", "application/json")];
const CANCELLED: &str = "Sign-in cancelled.";
const TIMEOUT: &str = "Sign-in timed out. Start a new sign-in from Agent Harness.";
const EXCHANGE: &str = "The provider did not issue a usable access token. Start a new sign-in.";
const REVOCATION: &str =
    "The provider did not confirm revocation. Review connected apps in your provider account.";

pub(super) struct Grant {
    provider: Provider,
    pub(super) resource: &'static str,
    access: Secret,
    create: bool,
    expires: Instant,
}
impl Grant {
    pub(super) fn token(&self) -> &str {
        &self.access
    }
    pub(super) fn can_create(&self) -> bool {
        self.create && !self.expired()
    }
    pub(super) fn expired(&self) -> bool {
        self.remaining().is_zero()
    }
    pub(super) fn remaining(&self) -> Duration {
        self.expires.saturating_duration_since(Instant::now())
    }
}

struct Flow<'a> {
    cancel: &'a AtomicBool,
    deadline: Instant,
}
impl Flow<'_> {
    fn check(&self) -> Result<()> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(CANCELLED);
        }
        if Instant::now() >= self.deadline {
            return Err(TIMEOUT);
        }
        Ok(())
    }
}

fn json<T: DeserializeOwned>(reply: Reply, error: &'static str) -> Result<T> {
    let body = Zeroizing::new(reply.body);
    if reply.status != 200
        || body.len() > 128 * 1024
        || !reply
            .content_type
            .split(';')
            .next()
            .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
    {
        return Err(error);
    }
    serde_json::from_str(&body).map_err(|_| error)
}

fn nonce() -> Secret {
    // Independent v4 draws supply over 256 random bits before base64url encoding.
    let mut bytes = Zeroizing::new([0u8; 48]);
    for chunk in bytes.chunks_exact_mut(16) {
        chunk.copy_from_slice(Uuid::new_v4().as_bytes());
    }
    Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_slice()))
}
fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn authorization_url(site: &Site, create: bool, state: &str, verifier: &str) -> Result<Secret> {
    let mut target = Url::parse(site.authorize).map_err(|_| metadata::ERROR)?;
    let scopes = site.scopes(create);
    {
        let mut query = target.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", CLIENT_ID)
            .append_pair("redirect_uri", site.redirect)
            .append_pair("resource", site.resource)
            .append_pair("state", state)
            .append_pair("code_challenge", &challenge(verifier))
            .append_pair("code_challenge_method", "S256");
        if !scopes.is_empty() {
            query.append_pair("scope", scopes);
        }
    }
    Ok(Zeroizing::new(target.into()))
}

fn form(fields: &[(&str, &str)]) -> Secret {
    // Reserve the maximum percent-encoded length before adding secrets so the
    // serializer need not move a partially filled form to a larger allocation.
    let capacity = fields
        .iter()
        .map(|(k, v)| (k.len() + v.len()) * 3 + 2)
        .sum();
    Zeroizing::new(
        form_urlencoded::Serializer::new(String::with_capacity(capacity))
            .extend_pairs(fields)
            .finish(),
    )
}

pub(super) fn authorize(
    http: &dyn Http,
    provider: Provider,
    create: bool,
    cancel: &AtomicBool,
    open: &dyn Fn(&str) -> Result<()>,
) -> Result<Grant> {
    attempt(http, provider, create, cancel, open, loopback::bind)
}

fn attempt(
    http: &dyn Http,
    provider: Provider,
    create: bool,
    cancel: &AtomicBool,
    open: &dyn Fn(&str) -> Result<()>,
    bind: impl FnOnce() -> Result<TcpListener>,
) -> Result<Grant> {
    let flow = Flow {
        cancel,
        deadline: Instant::now() + Duration::from_secs(180),
    };
    let site = metadata::verify(http, provider, create, &flow)?;
    let verifier = nonce();
    let code = {
        let listener = bind()?;
        let state = nonce();
        let url = authorization_url(&site, create, &state, &verifier)?;
        flow.check()?;
        open(&url).map_err(|_| "Could not open the sign-in page in your browser.")?;
        drop(url);
        loopback::receive(&listener, &site, &state, &flow)?
    };
    flow.check()?;
    let body = form(&[
        ("grant_type", "authorization_code"),
        ("client_id", CLIENT_ID),
        ("resource", site.resource),
        ("redirect_uri", site.redirect),
        ("code", &code),
        ("code_verifier", &verifier),
    ]);
    drop(code);
    drop(verifier);
    let sent = Instant::now();
    let response = http
        .request(site.token, Some((FORM, &body)), ACCEPT)
        .map_err(|_| EXCHANGE)?;
    drop(body);
    let grant = token::decode(provider, &site, create, response, sent)?;
    if let Err(reason) = flow.check() {
        // A cancellation during the one-shot exchange must never publish a grant.
        let _ = revoke(http, provider, &grant);
        return Err(reason);
    }
    Ok(grant)
}

pub(super) fn revoke(http: &dyn Http, provider: Provider, grant: &Grant) -> Result<()> {
    let site = metadata::regional(provider, http.region());
    if grant.provider != provider || site.resource != grant.resource {
        return Err(REVOCATION);
    }
    let body = form(&[
        ("client_id", CLIENT_ID),
        ("token_type_hint", "access_token"),
        ("token", grant.token()),
    ]);
    let response = http
        .request(site.revoke, Some((FORM, &body)), ACCEPT)
        .map_err(|_| REVOCATION)?;
    let _discard = Zeroizing::new(response.body);
    if matches!(response.status, 200 | 204) {
        Ok(())
    } else {
        Err(REVOCATION)
    }
}

#[cfg(test)]
pub(super) fn simulated_grant(token: &str, create: bool, expired: bool) -> Grant {
    simulated_for(Provider::Suno, token, create, expired)
}
#[cfg(test)]
pub(super) fn simulated_for(provider: Provider, token: &str, create: bool, expired: bool) -> Grant {
    Grant {
        provider,
        resource: provider.resource(),
        access: Zeroizing::new(token.to_owned()),
        create,
        expires: Instant::now() + Duration::from_secs(if expired { 0 } else { 600 }),
    }
}
