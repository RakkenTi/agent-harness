//! Independent, opt-in API accounts. No environment keys, CLI auth, or subscriptions.
//! The local profile contains only a non-authoritative settings receipt. The
//! OS vault entry binds the provider, model, consent and profile to the key.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::RwLock,
    time::{Duration, Instant},
};

#[cfg(windows)]
mod edit;
mod protocol;
#[cfg(any(test, windows))]
pub(crate) use protocol::Refusal;
#[derive(Debug)]
pub(crate) struct TransportFailure;
impl std::fmt::Display for TransportFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("API request failed. No retry was attempted.")
    }
}
impl std::error::Error for TransportFailure {}
#[cfg(windows)]
pub(crate) use edit::{EditScope, can_edit_path, checked_edit};
use protocol::{Endpoint, health};
#[cfg_attr(not(windows), allow(dead_code))]
mod inference;
#[cfg_attr(not(windows), allow(dead_code))]
mod pricing;
#[allow(unused_imports)]
pub(crate) use inference::{Reply, Text, checked_text};
#[allow(unused_imports)]
pub(crate) use pricing::{Quote, quote};
#[cfg(windows)]
#[path = "direct_api/windows.rs"]
mod platform;
/// Separate namespace for per-project Roblox bindings. No provider account scope
/// can be addressed through this entry point.
#[cfg(windows)]
pub(crate) fn project_vault(action: &str, scope: &str, mut input: Vec<u8>) -> Result<Vec<u8>> {
    let valid = scope.strip_prefix("agent-harness/roblox/").is_some_and(|name| {
        !name.is_empty() && name.len() <= 256 &&
            name.bytes().all(|c| c.is_ascii_alphanumeric() || b"/_:-.".contains(&c))
    });
    if !valid || !matches!(action, "lookup" | "store" | "clear") || (action == "store") == input.is_empty() {
        input.fill(0);
        bail!("Invalid Open Cloud credential request.");
    }
    platform::vault(action, scope, input).map_err(|_| anyhow::anyhow!(VAULT))
}
#[cfg(not(windows))]
#[path = "direct_api/linux.rs"]
mod platform;
#[cfg(all(test, windows))]
#[path = "direct_api/linux.rs"]
#[allow(dead_code)]
mod portable_checks;
#[cfg(test)]
mod tests;

const OPENAI: &str = "openai-astra";
const DEEPSEEK: &str = "deepseek-api";
const MAX_RESPONSE: usize = 1024 * 1024;
const BLOCKED: &str = "This API cannot enforce a spending bound. Harness can check your account. Paid tasks need a spending limit, permission to allow extra charges and your approval for each request.";
const VAULT: &str = "Check the OS credential store and save this provider again.";
const BAD: &str = "Invalid provider configuration.";
static GATE: RwLock<()> = RwLock::new(());

#[derive(Deserialize)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Request {
    Local {},
    #[cfg(windows)]
    TestMessage { lane: String, consent: bool },
    Save {
        lane: String,
        model: String,
        key: String,
        consent: bool,
        allow_private: bool,
        allow_balance: bool,
    },
    Forget {
        lane: String,
        consent: bool,
    },
    Check {
        lane: String,
        consent: bool,
    },
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
#[serde(deny_unknown_fields)]
struct Settings {
    lane: String,
    model: String,
    allow_private: bool,
    allow_balance: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Secret {
    scope: String,
    settings: Settings,
    key: String,
}
fn valid_key(key: &str) -> bool {
    (16..=512).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn scope(root: &Path, lane: &str) -> String {
    format!(
        "agent-harness-desktop/direct/{lane}/{:x}",
        Sha256::digest(root.as_os_str().as_encoded_bytes())
    )
}
fn lane_name(lane: &str) -> Result<&'static str> {
    match lane {
        OPENAI => Ok("OpenAI Platform"),
        DEEPSEEK => Ok("DeepSeek"),
        _ => bail!(BAD),
    }
}
impl Settings {
    fn validate(&self) -> Result<()> {
        ensure!(
            match self.lane.as_str() {
                OPENAI => self.model == "gpt-6.3-astra" && !self.allow_balance,
                DEEPSEEK => matches!(self.model.as_str(), "deepseek-flash" | "deepseek-v4-pro"),
                _ => false,
            },
            BAD
        );
        Ok(())
    }
    fn view(&self, configured: bool) -> Value {
        let rates = if self.lane == OPENAI {
            "OpenAI Platform tokens are billed separately from ChatGPT. Input, cache, output, context length and service tier affect cost."
        } else {
            "DeepSeek token rates vary by model, time of day and cache usage. Balances and prices may change."
        };
        json!({"lane":self.lane,"configured":configured,"model":self.model,"storage":platform::STORAGE,
            "allowPrivate":self.allow_private,"allowBalance":self.allow_balance,
            "hardLimit":false,"available":false,"rateContext":rates,
            "reason":if configured{BLOCKED}else{"No local setup recorded."}})
    }
}

trait Client {
    fn confirm(&self, message: &str) -> bool;
    #[cfg(windows)]
    fn review_changes(&self, pages: usize) -> Result<bool>;
    fn vault(&self, action: &str, scope: &str, input: Vec<u8>) -> Result<Vec<u8>>;
    fn send(&self, endpoint: Endpoint, key: &str, body: &[u8]) -> Result<(u32, Vec<u8>)>;
}
struct Native;
impl Client for Native {
    #[cfg(windows)]
    fn review_changes(&self, pages: usize) -> Result<bool> {
        match rfd::MessageDialog::new()
            .set_title("Agent Harness Desktop · Review proposed edits")
            .set_description(format!("Read the full changes before deciding?\n\nYes opens {pages} local preview pages. No goes to the approval summary. Cancel discards the proposal. This choice cannot stage changes or make another API request."))
            .set_buttons(rfd::MessageButtons::YesNoCancel)
            .show() {
            rfd::MessageDialogResult::Yes => Ok(true),
            rfd::MessageDialogResult::No => Ok(false),
            _ => bail!("Proposal review cancelled. No changes staged."),
        }
    }
    fn confirm(&self, message: &str) -> bool {
        rfd::MessageDialog::new()
            .set_title("Agent Harness Desktop · Direct API")
            .set_description(message)
            .set_level(rfd::MessageLevel::Warning)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes
    }
    fn vault(&self, action: &str, scope: &str, input: Vec<u8>) -> Result<Vec<u8>> {
        platform::vault(action, scope, input).map_err(|_| anyhow::anyhow!(VAULT))
    }
    fn send(&self, endpoint: Endpoint, key: &str, body: &[u8]) -> Result<(u32, Vec<u8>)> {
        ensure!(valid_key(key), VAULT);
        #[cfg(any(not(windows), test))]
        ensure!(!endpoint.paid(), BLOCKED);
        platform::send(endpoint, key, body)
            .map_err(|_| anyhow::anyhow!("Secure API connection failed."))
    }
}
fn confirm(client: &impl Client, consent: bool, message: &str) -> Result<()> {
    ensure!(
        consent && client.confirm(message),
        "Direct API action declined."
    );
    Ok(())
}

fn receipt(root: &Path, lane: &str) -> Result<Option<Settings>> {
    lane_name(lane)?;
    let path = root.join(format!("direct-{lane}.json"));
    let info = match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(info.file_attributes() & 0x400 == 0, BAD);
    }
    ensure!(info.is_file() && info.len() <= 512, BAD);
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(513).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 512, BAD);
    let settings: Settings = serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!(BAD))?;
    settings.validate()?;
    ensure!(settings.lane == lane, BAD);
    Ok(Some(settings))
}

// A validated local receipt only describes a preference. Do not look up the
// key or treat the receipt as entitlement, credit coverage or a live model.
pub(crate) fn routing_setup(root: &Path, lane: &str) -> Value {
    match receipt(root, lane) {
        Ok(Some(settings)) => json!({"status":"saved","model":settings.model,
            "private":settings.allow_private}),
        Ok(None) => json!({"status":"missing"}),
        Err(_) => json!({"status":"invalid"}),
    }
}

fn local(root: &Path) -> Result<Value> {
    let mut accounts = Vec::new();
    for (lane, model) in [(OPENAI, "gpt-6.3-astra"), (DEEPSEEK, "deepseek-flash")] {
        let view = match receipt(root, lane) {
            Ok(Some(config)) => config.view(true),
            other => {
                let mut v = Settings {
                    lane: lane.into(),
                    model: model.into(),
                    allow_balance: false,
                    allow_private: false,
                }
                .view(false);
                if other.is_err() {
                    v["reason"] =
                        json!("Invalid local settings receipt. Save again or forget the key.");
                }
                v
            }
        };
        accounts.push(view);
    }
    Ok(json!({"accounts":accounts}))
}
fn load(root: &Path, settings: &Settings, client: &impl Client) -> Result<Secret> {
    let target = scope(root, &settings.lane);
    let bytes = client
        .vault("lookup", &target, Vec::new())
        .map_err(|_| anyhow::anyhow!(VAULT))?;
    ensure!(bytes.len() <= 2048, VAULT);
    let secret: Secret = serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!(VAULT))?;
    ensure!(
        secret.scope == target && secret.settings == *settings && valid_key(&secret.key),
        VAULT
    );
    Ok(secret)
}
fn process(root: &Path, request: Request, client: &impl Client) -> Result<Value> {
    match request {
        Request::Local {} => return local(root),
        #[cfg(windows)]
        Request::TestMessage { lane, consent } => {
            let name = lane_name(&lane)?;
            let settings = receipt(root, &lane)?.context("Save an API key first.")?;
            // This one-time account diagnostic accepts no user text, tools, project or model from IPC.
            const PROMPT: &str = "Reply only with OK.";
            let model = &settings.model;
            let (endpoint, body) = if lane == OPENAI {
                (Endpoint::Responses, json!({"model":model,"store":false,"input":PROMPT,
                    "max_output_tokens":16,"tools":[],"stream":false}))
            } else {
                (Endpoint::Chat, json!({"model":model,"messages":[{"role":"user","content":PROMPT}],
                    "thinking":{"type":"disabled"},"max_tokens":16,"stream":false}))
            };
            confirm(client, consent, &format!(
                "Send one paid test to {name} ({model})?\n\nMessage: {PROMPT}\nMaximum output: 16 tokens. No chats or files are sent.\n\nThis can spend API credits or incur charges outside task budgets. The exact cost depends on your provider. This does not enable paid tasks."
            ))?;
            let secret = load(root, &settings, client)?;
            let reply = match protocol::request(client,&secret,endpoint,&serde_json::to_vec(&body)?) {
                Ok(value) => value,
                Err(_) => return Ok(json!({"result":"failed"})),
            };
            let text = if lane == OPENAI {
                reply["output"].as_array().into_iter().flatten()
                    .filter(|m| m["type"]=="message" && m["role"]=="assistant")
                    .flat_map(|m|m["content"].as_array().into_iter().flatten())
                    .find(|c|c["type"]=="output_text").and_then(|c|c["text"].as_str())
            } else {
                reply.pointer("/choices/0/message/content").and_then(Value::as_str)
            };
            let ok = reply["error"].is_null() && text.is_some_and(|s|!s.trim().is_empty());
            return Ok(json!({"result":if ok {"reply"} else {"noText"}}));
        }
        Request::Save {
            lane,
            model,
            key,
            allow_private,
            allow_balance,
            consent,
        } => {
            let name = lane_name(&lane)?;
            let settings = Settings {
                lane,
                model,
                allow_private,
                allow_balance,
            };
            settings.validate()?;
            ensure!(valid_key(&key), "Enter an API key without whitespace.");
            let message = format!(
                "Save or replace the {name} API key in {} for this profile?\n\nModel: {}\nPrivate text permission: {}\nBalance checks: {}\n\nAPI billing is separate from subscriptions. This saves the key locally. It does not contact the provider or authorize spending.",
                platform::STORAGE,
                settings.model,
                allow_private,
                allow_balance
            );
            confirm(client, consent, &message)?;
            let target = scope(root, &settings.lane);
            let path = root.join(format!("direct-{}.json", settings.lane));
            let mut file = tempfile::NamedTempFile::new_in(root)?;
            file.write_all(&serde_json::to_vec(&settings)?)?;
            file.as_file().sync_all()?;
            let bytes = serde_json::to_vec(&Secret {
                scope: target.clone(),
                settings,
                key,
            })?;
            client
                .vault("store", &target, bytes)
                .map_err(|_| anyhow::anyhow!(VAULT))?;
            file.persist(path).map_err(|_|anyhow::anyhow!("Key saved in the OS vault but local setup failed. Save again or forget this provider."))?;
        }
        Request::Forget { lane, consent } => {
            let name = lane_name(&lane)?;
            confirm(
                client,
                consent,
                &format!(
                    "Remove the {name} API key and direct API permissions for this local profile? This does not revoke the key at the provider."
                ),
            )?;
            client
                .vault("clear", &scope(root, &lane), Vec::new())
                .map_err(|_| anyhow::anyhow!(VAULT))?;
            if let Err(e) = fs::remove_file(root.join(format!("direct-{lane}.json"))) {
                ensure!(
                    e.kind() == std::io::ErrorKind::NotFound,
                    "The key was removed. Local setup could not be cleared."
                );
            }
        }
        Request::Check { lane, consent } => {
            let name = lane_name(&lane)?;
            let settings = receipt(root, &lane)?.context("Save an API key first.")?;
            let endpoint = Endpoint::models(&settings);
            let balance = if settings.allow_balance {
                " and account balance"
            } else {
                ""
            };
            confirm(
                client,
                consent,
                &format!(
                    "Use this profile's {name} API key to check the model list{balance} at https://{}?\n\nRequested model: {}\nNo prompt or project files will be sent. This check cannot authorize paid requests.",
                    endpoint.host(),
                    settings.model
                ),
            )?;
            let secret = load(root, &settings, client)?;
            return health(client, &secret);
        }
    }
    local(root)
}

pub(crate) fn run(root: &Path, request: Request) -> Result<Value> {
    if matches!(request, Request::Local {}) {
        return local(root);
    }
    let _guard = GATE
        .try_write()
        .map_err(|_| anyhow::anyhow!("Finish the active API operation first."))?;
    process(root, request, &Native)
}
