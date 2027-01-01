//! Streamable HTTP only. Per-request discovery (2026-07-28) and the
//! initialize/initialized handshake (2025-11-25 and earlier) share one fixed
//! resource. No reverse requests, session resumption, redirects or polling.
use super::*;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use zeroize::{Zeroize, Zeroizing};

mod decode;

const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const VERSION: &str = "This account service uses an unsupported MCP version.";
const EXPIRED: &str = "The account session ended. Reconnect before continuing.";
const MAX_REPLY: usize = 4 * 1024 * 1024;

pub(super) struct Client {
    pub(super) provider: Provider,
    resource: &'static str,
    identity: [u8; 32],
    session: Option<String>,
    version: &'static str,
    next: AtomicU64,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.identity.zeroize();
        self.session.zeroize();
    }
}

fn info() -> Value {
    json!({"name":"agent-harness","version":env!("CARGO_PKG_VERSION")})
}

impl Client {
    pub(super) fn connect(http: &dyn Http, provider: Provider, token: &str) -> Outcome<Self> {
        let unpadded = token.trim_end_matches('=');
        if unpadded.is_empty()
            || token.len() > 16384
            || !unpadded
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._~+/".contains(&c))
        {
            return Err(SIGN_IN);
        }
        let mut client = Self {
            provider,
            resource: http.resource(provider),
            identity: Sha256::digest(token).into(),
            session: None,
            version: MODERN,
            next: AtomicU64::new(1),
        };
        let (id, probe) = client.post(http, token, "server/discover", json!({}))?;
        // Only this capability probe can select the older handshake. An
        // expired session, auth rejection or failed tool call cannot do so.
        let legacy = match probe.status {
            400 if probe.body.is_empty() || mime(&probe) == "text/plain" => true,
            400 => {
                let failure = decode::json(&probe.body)?;
                match failure["error"]["code"].as_i64() {
                    Some(-32029..=-32020) => return Err(VERSION),
                    Some(-32601 | -32600 | -32602 | -32000) => true,
                    _ => return Err(INVALID),
                }
            }
            200 | 404 => {
                let answer = decode::envelope(&probe, id)?;
                if answer["error"]["code"] == -32601 {
                    true
                } else {
                    if probe.status != 200 {
                        return Err(INVALID);
                    }
                    let result = decode::result(answer)?;
                    if !result["supportedVersions"]
                        .as_array()
                        .is_some_and(|v| v.iter().any(|s| s == MODERN))
                    {
                        return Err(VERSION);
                    }
                    if !result["capabilities"]["tools"].is_object() {
                        return Err(UNAVAILABLE);
                    }
                    false
                }
            }
            _ => return Err(INVALID),
        };
        if legacy {
            client.version = LEGACY[0];
            let (id, reply) = client.post(
                http,
                token,
                "initialize",
                json!({
                    "protocolVersion": LEGACY[0], "capabilities":{}, "clientInfo": info(),
                }),
            )?;
            let result = response(&reply, id)?;
            client.version = LEGACY
                .into_iter()
                .find(|v| result["protocolVersion"] == *v)
                .ok_or(VERSION)?;
            if !result["capabilities"]["tools"].is_object() {
                return Err(UNAVAILABLE);
            }
            client.session = reply.session;
            let (_, ready) = client.post(http, token, "notifications/initialized", Value::Null)?;
            if ready.status != 202 || !ready.body.is_empty() {
                return Err(INVALID);
            }
        }
        Ok(client)
    }

    pub(super) fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    fn post(
        &self,
        http: &dyn Http,
        token: &str,
        method: &'static str,
        mut params: Value,
    ) -> Outcome<(u64, Reply)> {
        if http.resource(self.provider) != self.resource
            || <[u8; 32]>::from(Sha256::digest(token)) != self.identity
        {
            return Err(SIGN_IN);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let auth = Zeroizing::new(format!("Bearer {token}"));
        let mut headers = vec![
            ("Authorization", auth.as_str()),
            ("Accept", "application/json, text/event-stream"),
        ];
        if method != "initialize" {
            headers.push(("MCP-Protocol-Version", self.version));
        }
        if let Some(s) = self.session() {
            headers.push(("MCP-Session-Id", s));
        }
        if self.version == MODERN {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion":MODERN,
                "io.modelcontextprotocol/clientInfo":info(),
                "io.modelcontextprotocol/clientCapabilities":{}
            });
            headers.push(("Mcp-Method", method));
            if method == "tools/call" {
                headers.push(("Mcp-Name", params["name"].as_str().ok_or(INVALID)?));
            }
        }
        let body = if method == "notifications/initialized" {
            json!({"jsonrpc":"2.0","method":method})
        } else {
            json!({"jsonrpc":"2.0","method":method,"id":id,"params":params})
        }
        .to_string();
        let mut reply = http
            .request(self.resource, Some(("application/json", &body)), &headers)
            .map_err(|_| "The account service did not respond. Check the connection.")?;
        match reply.status {
            401 => return Err(SIGN_IN),
            403 => return Err(PERMISSION),
            404 if self.session.is_some() => return Err(EXPIRED),
            429 => {
                return Err("The provider is rate limiting requests. Wait before checking again.");
            }
            200 | 202 | 400 | 404 => {}
            _ => return Err("The account service did not accept the request."),
        }
        if reply.body.len() > MAX_REPLY || reply.content_type.len() > 256 {
            return Err(INVALID);
        }
        // The stateful Python SDK may mint a session just to answer a
        // discovery probe with HTTP 400 (missing session / legacy version).
        // Only a successful initialize may establish a session.
        if method == "server/discover" && reply.status == 400 {
            reply.session.zeroize();
        }
        if let Some(s) = &reply.session {
            if !(1..=1024).contains(&s.len())
                || !s.bytes().all(|b| b.is_ascii_graphic())
                || (method != "initialize" && self.session() != Some(s.as_str()))
            {
                return Err(INVALID);
            }
        }
        Ok((id, reply))
    }

    pub(super) fn list(
        &self,
        http: &dyn Http,
        token: &str,
        cursor: Option<&str>,
    ) -> Outcome<(Value, usize)> {
        let params = cursor.map_or_else(|| json!({}), |v| json!({"cursor":v}));
        let (id, reply) = self.post(http, token, "tools/list", params)?;
        Ok((response(&reply, id)?, reply.body.len()))
    }

    pub(super) fn call(
        &self,
        http: &dyn Http,
        token: &str,
        tool: &'static str,
        args: Value,
    ) -> Outcome<Value> {
        let (id, reply) = self.post(
            http,
            token,
            "tools/call",
            json!({"name":tool,"arguments":args}),
        )?;
        decode::payload(response(&reply, id)?)
    }
}

fn mime(reply: &Reply) -> &str {
    reply.content_type.split(';').next().unwrap_or("").trim()
}

fn response(reply: &Reply, id: u64) -> Outcome<Value> {
    if reply.status != 200 {
        return Err(INVALID);
    }
    decode::result(decode::envelope(reply, id)?)
}
