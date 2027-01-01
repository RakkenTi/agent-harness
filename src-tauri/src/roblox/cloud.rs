//! Optional Windows Roblox Open Cloud. A local binding never initiates
//! network traffic. Each remote action passes through one native review.
use crate::{
    Harness,
    policy::Operation,
    store::{hash, id, now, s},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, sync::Mutex};
mod credential;
mod files;
mod http;
mod registration;
#[cfg(test)]
mod tests;
mod wire;
mod workflow;
use files::Upload;
use registration::{Host, Slot};
use wire::Api;

static IN_FLIGHT: Mutex<()> = Mutex::new(());
const INVALID: &str = "Invalid Open Cloud request. Reopen the panel and check the destination.";
const STALE: &str =
    "The project permission or binding changed. Review the current setup before continuing.";
const BLOCKED: &str = "Resolve the previous request before making another change.";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Environment {
    Development,
    Release,
}
impl Environment {
    fn title(self) -> &'static str {
        match self {
            Self::Development => "Private development",
            Self::Release => "PUBLIC RELEASE",
        }
    }
    fn visibility(self) -> &'static str {
        match self {
            Self::Development => "PRIVATE",
            Self::Release => "PUBLIC",
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Target {
    universe_id: String,
    place_id: String,
    owner_id: String,
    group: bool,
}
fn decimal(value: &str) -> bool {
    !value.starts_with('0')
        && value.bytes().all(|b| b.is_ascii_digit())
        && value
            .parse::<u64>()
            .is_ok_and(|n| n > 0 && n <= i64::MAX as u64)
}
fn clean_token(value: &str, limit: usize) -> bool {
    (1..=limit).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
impl Target {
    fn validate(&self) -> Result<()> {
        ensure!(
            [&self.universe_id, &self.place_id, &self.owner_id]
                .into_iter()
                .all(|id| decimal(id)),
            "Use positive decimal IDs from Roblox Creator Dashboard."
        );
        Ok(())
    }
    fn review(&self) -> String {
        format!(
            "Universe {} · place {}\n{} owner {}",
            self.universe_id,
            self.place_id,
            if self.group { "Group" } else { "User" },
            self.owner_id
        )
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Save,
    Publish,
    Image,
    Message,
}
#[derive(Clone, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", tag = "status", deny_unknown_fields)]
enum Receipt {
    Unknown,
    Pending,
    Failed,
    Complete { asset: String, revision: String },
    Sent,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Job {
    kind: Kind,
    digest: String,
    started: i64,
    operation: Option<String>,
    receipt: Receipt,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    Status {},
    Configure { target: Target },
    Forget {},
    Metadata {},
    Inspect { fixture: String },
    Message { topic: String, message: String },
    Upload { name: String },
    Save {},
    Publish { confirmation: String },
    Check {},
    Resolve {},
}
impl Action {
    fn parse(op: &str, input: &Value) -> Result<(Environment, Option<String>, Self)> {
        let mut fields = input.as_object().context(INVALID)?.clone();
        let env = serde_json::from_value(fields.remove("environment").context(INVALID)?)
            .map_err(|_| anyhow::anyhow!(INVALID))?;
        let binding = fields
            .remove("binding")
            .map(|b| b.as_str().map(str::to_owned).context(INVALID))
            .transpose()?;
        ensure!(fields.insert("op".into(), json!(op)).is_none(), INVALID);
        let action: Self =
            serde_json::from_value(Value::Object(fields)).map_err(|_| anyhow::anyhow!(INVALID))?;
        ensure!(
            env == Environment::Development
                || !matches!(
                    action,
                    Self::Inspect { .. } | Self::Message { .. } | Self::Upload { .. }
                ),
            "Release bindings accept only place operations and metadata."
        );
        Ok((env, binding, action))
    }
    fn policy(&self) -> &'static [Operation] {
        use Operation::*;
        match self {
            Self::Status {} | Self::Forget {} | Self::Resolve {} => &[Read],
            Self::Configure { .. } | Self::Metadata {} | Self::Check {} | Self::Inspect { .. } => {
                &[Read, ConnectorRead]
            }
            Self::Message { .. } => &[Read, ConnectorRead, ConnectorWrite, Announce, Irreversible],
            Self::Upload { .. } | Self::Save {} => {
                &[Read, ConnectorRead, ConnectorWrite, Irreversible]
            }
            Self::Publish { .. } => &[Read, ConnectorRead, ConnectorWrite, Publish, Irreversible],
        }
    }
}

// Recheck the live grant again between the two metadata calls, and between
// metadata and a write. A modal dialog may have been open for some time.
struct Remote<'a> {
    host: &'a Host<'a>,
    key: credential::Key,
}
impl Api for Remote<'_> {
    fn send(&mut self, request: wire::Request) -> Result<Value> {
        self.host.recheck()?;
        http::send(&self.key, request)
    }
}

pub(crate) fn dispatch(h: &Harness, p: &Value, op: &str, input: &Value) -> Result<Value> {
    let (env, binding, action) = Action::parse(op, input)?;
    let host = Host::new(h, p, env, action.policy());
    // Status uses only the last committed local receipt. It never reads a
    // credential and stays available while another window awaits approval.
    if matches!(action, Action::Status {}) {
        return host.status();
    }
    let _guard = IN_FLIGHT
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Finish the current Open Cloud review first."))?;
    host.recheck()?;
    if let Action::Configure { target } = action {
        return host.configure(target);
    }
    if matches!(action, Action::Forget {}) {
        return host.forget(binding.as_deref());
    }
    let mut slot = host.bound(binding.as_deref())?;
    let (result, output) = match action {
        Action::Metadata {} => {
            let mut api=host.approve(&slot,"Read experience and place",
                "Send this account’s scoped key to Roblox to check ownership, visibility, names and server size?")?;
            (
                "Metadata checked",
                wire::metadata(&mut api, env, &slot.target)?,
            )
        }
        Action::Inspect { fixture } => {
            wire::entry_path(&slot.target, &fixture)?;
            let mut api=host.approve(&slot,"Inspect one development fixture",
                &format!("Check current ownership and private visibility, then read only AgentHarnessDev / fixtures / test-{fixture}? Use synthetic test data only. The preview hides text and user information."))?;
            wire::guard(&mut api, env, &slot.target)?;
            (
                "Development fixture inspected",
                wire::inspect(&mut api, &slot.target, &fixture)?,
            )
        }
        Action::Check {} => {
            let job = slot.pending()?;
            let mut api = host.approve(
                &slot,
                "Check the previous upload",
                "Read the status of the recorded operation once? This does not resend the file.",
            )?;
            let next = wire::check(&mut api, &slot.target, job)?;
            let note = slot.record(next);
            host.save(&slot, note)?;
            return Ok(host.view(&slot));
        }
        Action::Resolve {} => {
            ensure!(slot.blocked(), BLOCKED);
            host.confirm(&slot.target,"Close local tracking",
                "Confirm you checked the outcome in Creator Dashboard. This clears the local pending record only. It cannot cancel or undo an operation at Roblox. A new submission may duplicate an earlier change.")?;
            slot.last = None;
            host.save(&slot, "Closed local tracking after manual review")?;
            return Ok(host.view(&slot));
        }
        Action::Message { topic, message } => {
            ensure!(!slot.blocked(), BLOCKED);
            let request = wire::Request::message(&slot.target, &topic, &message)?;
            let mut api=host.approve(&slot,"Send to private development servers",
                &format!("Check the private experience, then send once to AHDev-{topic}?\n\n{message}\n\nAll subscribing servers can act on this message. Delivery cannot be recalled."))?;
            return host.submit(&mut slot, &mut api, Kind::Message, String::new(), request);
        }
        Action::Upload { .. } | Action::Save {} | Action::Publish { .. } => {
            ensure!(!slot.blocked(), BLOCKED);
            let (kind,name,title,description)=match action {
                Action::Upload{name}=>(Kind::Image,name.clone(),"Create restricted image",format!("Create a new restricted image named “{name}” under this creator? The maximum upload fee is 0 Robux. This can consume an upload quota.")),
                Action::Save{}=>(Kind::Save,String::new(),"Save unpublished place version","Upload a new UNPUBLISHED place version? Collaborators may see it. Publishing requires another action.".to_owned()),
                Action::Publish{confirmation}=>{
                    let revision=slot.publish_revision(&confirmation)?;
                    (Kind::Publish,String::new(),"Publish a new place version",
                     format!("PUBLISH a new version of this place using the same file as saved revision {revision}? This uploads the file again. Players on new servers may receive it immediately. Verify collaborators have not made newer changes."))
                }
                _=>unreachable!(),
            };
            let file = Upload::pick(Path::new(s(p, "root")), kind)?;
            slot.verify_digest(kind, &file.digest)?;
            let request = wire::Request::upload(&slot.target, kind, &name, &file)?;
            let mut api =
                host.approve(&slot, title, &format!("{description}\n\n{}", file.review()))?;
            return host.submit(&mut slot, &mut api, kind, file.digest, request);
        }
        _ => bail!(INVALID),
    };
    host.audit(&slot.target, result)?;
    host.recheck()?;
    Ok(output)
}
