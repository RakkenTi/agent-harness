//! A single sealed Windows outbox entry. Only explicit Send and Retry post
//! anything. Restoring the app, signing in and syncing never replay an offer.
use super::*;
use crate::store::{hash, now};
use std::{
    fs,
    io::{Read, Write},
    os::windows::fs::MetadataExt,
};
#[cfg(test)]
mod tests;

const RETAIN_MS: i64 = 7 * 86_400_000;
const SYNC: &str = "Sync again before opening or sending a saved proposal.";
const CHANGED: &str = "The saved proposal changed. Sync and review it again.";
const STORE: &str =
    "Cannot verify the private proposal store. Check local storage or forget the pairing.";

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Action {
    Save { proposal: Value },
    Send { proposal: Value },
    Open { id: String },
    Retry { id: String },
    Delete { id: String },
}
impl Action {
    pub(super) fn local(&self) -> bool {
        !matches!(self, Self::Send { .. } | Self::Retry { .. })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    device: String,
    created: i64,
    expires: i64,
    uncertain: bool,
    proposal: Value,
}
impl Pending {
    fn id(&self) -> Result<&str> {
        self.proposal["requestId"].as_str().context(STORE)
    }
    fn summary(&self) -> Result<Value> {
        Ok(json!({"id":self.id()?,"expires":self.expires,"uncertain":self.uncertain}))
    }
}

trait Store {
    fn read(&self) -> Result<Option<Pending>>;
    fn put(&self, entry: &Pending) -> Result<()>;
    fn erase(&self) -> Result<()>;
}
struct Private(std::path::PathBuf);
impl Store for Private {
    fn read(&self) -> Result<Option<Pending>> {
        let meta = match fs::symlink_metadata(&self.0) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        ensure!(
            meta.is_file() && meta.file_attributes() & 0x400 == 0 && meta.len() <= 131072,
            STORE
        );
        let mut blob = Vec::new();
        fs::File::open(&self.0)?
            .take(131073)
            .read_to_end(&mut blob)?;
        ensure!(blob.len() <= 131072, STORE);
        let plain = crate::storage::private::dpapi(&blob, false)?;
        Ok(Some(serde_json::from_slice(&plain)?))
    }
    fn put(&self, entry: &Pending) -> Result<()> {
        let plain = serde_json::to_vec(entry)?;
        let blob = crate::storage::private::dpapi(&plain, true)?;
        ensure!(
            blob.len() <= 131072 && crate::storage::private::dpapi(&blob, false)? == plain,
            STORE
        );
        let mut tmp = tempfile::NamedTempFile::new_in(self.0.parent().context(STORE)?)?;
        tmp.write_all(&blob)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.0)?;
        Ok(())
    }
    fn erase(&self) -> Result<()> {
        match fs::remove_file(&self.0) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }
}

fn binding(root: &Path, a: &Account) -> String {
    hash(format!(
        "proposal-v1/{}/{}/{}/{}",
        hash(root.as_os_str().as_encoded_bytes()),
        a.origin,
        a.id,
        a.token
    ))
}
fn current(store: &impl Store, device: &str, at: i64) -> Result<Option<Pending>> {
    let Some(entry) = store.read().context(STORE)? else {
        return Ok(None);
    };
    ensure!(entry.device == device, STORE);
    if at >= entry.expires {
        store.erase().context(STORE)?;
        return Ok(None);
    }
    ensure!(
        at >= entry.created && entry.expires <= entry.created.saturating_add(RETAIN_MS),
        STORE
    );
    Ok(Some(entry))
}

// Issued only by an authenticated sync. Keep no proposal text, secret or
// project path in the process-wide ticket. GATE serializes all operations.
struct Ticket {
    device: String,
    proof: String,
    deadline: Deadline,
    scoped: bool,
    editors: Vec<String>,
    writes: bool,
    targets: HashMap<String, Vec<String>>,
    reviewed: Option<String>,
}
static LAST: Mutex<Option<Ticket>> = Mutex::new(None);
impl Ticket {
    fn new(device: String, snapshot: &Value) -> Self {
        let targets = snapshot["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["role"] == "worker")
            .filter_map(|d| {
                Some((
                    d["id"].as_str()?.into(),
                    serde_json::from_value(d["capabilities"].clone()).ok()?,
                ))
            })
            .collect();
        Self {
            writes: snapshot["writeProtocol"] == 1 && snapshot["self"]["writeProtocol"] == 1,
            editors: snapshot["devices"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|d| d["writeProtocol"] == 1 && d["role"] == "worker")
                .filter_map(|d| d["id"].as_str().map(str::to_owned))
                .collect(),
            device,
            proof: uuid::Uuid::new_v4().to_string(),
            deadline: Deadline::start(),
            scoped: snapshot["schema"] == 3,
            targets,
            reviewed: None,
        }
    }
    // A newly opened panel has no snapshot yet. Sending a legacy sync
    // would withdraw this device's protocol and abort its active edits.
    // Restore only the last advertisement for this exact paired account.
    fn preserve_advertisement(&self, binding: &str, id: &str, req: &mut Request) {
        if self.device == binding
            && self.writes
            && let Request::Sync {
                write_protocol,
                capabilities,
                ..
            } = req
            && write_protocol.is_none()
            && let Some(previous) = self.targets.get(id)
        {
            *write_protocol = Some(1);
            capabilities.clone_from(previous);
        }
    }

    fn validate(&self, proposal: &Value, a: &Account, sending: bool) -> Result<Request> {
        let req = serde_json::from_value::<Request>(proposal.clone())
            .map_err(|_| anyhow::anyhow!(CHANGED))?;
        let Request::Request {
            access,
            title,
            detail,
            target,
            required,
            request_id,
            reservation,
        } = &req
        else {
            bail!(CHANGED)
        };
        check_proposal(title, detail, target, required, request_id)?;
        if editing(access.clone())? {
            ensure!(
                reservation.as_ref().is_some_and(Reservation::whole)
                    && required.iter().any(|c| c == "edit")
                    && !target.is_empty()
                    && (!sending || self.writes && self.editors.contains(target)),
                "Sync both computers with editing support and select the original exclusive reservation."
            );
        }
        ensure!(
            !proposal.to_string().contains(&a.token),
            "Remove credentials before saving."
        );
        if let Some(scope) = reservation {
            scope.stamp()?;
            ensure!(
                !sending || self.scoped,
                "This Hub cannot reserve the saved scope."
            );
        }
        ensure!(
            !sending
                || target.is_empty()
                || self
                    .targets
                    .get(target)
                    .is_some_and(|caps| required.iter().all(|c| caps.contains(c))),
            "The original computer or its required capabilities are unavailable. Check the recipient and sync again."
        );
        Ok(req)
    }
    fn handle(
        &mut self,
        root: &Path,
        a: &Account,
        client: &impl Client,
        store: &impl Store,
        proof: &str,
        action: Action,
        at: i64,
    ) -> Result<Value> {
        ensure!(
            self.proof == proof
                && !self.deadline.remaining().is_zero()
                && self.device == binding(root, a)
                && at >= 0
                && (at as u64) < a.expires,
            SYNC
        );
        let saved = current(store, &self.device, at)?;
        let send = matches!(action, Action::Send { .. });
        let mut entry = match action {
            Action::Save { proposal } | Action::Send { proposal } => {
                ensure!(saved.is_none(), CHANGED);
                self.validate(&proposal, a, send)?;
                let entry = Pending {
                    device: self.device.clone(),
                    created: at,
                    expires: at
                        .saturating_add(RETAIN_MS)
                        .min(a.expires.min(i64::MAX as u64) as i64),
                    uncertain: false,
                    proposal,
                };
                if !send {
                    store.put(&entry).context(STORE)?;
                    return entry.summary();
                }
                entry
            }
            Action::Open { id } => {
                let saved = saved.context(CHANGED)?;
                ensure!(saved.id()? == id, CHANGED);
                self.validate(&saved.proposal, a, false)?;
                self.reviewed = Some(hash(serde_json::to_vec(&saved.proposal)?));
                return Ok(saved.proposal);
            }
            Action::Delete { id } => {
                ensure!(saved.context(CHANGED)?.id()? == id, CHANGED);
                store.erase().context(STORE)?;
                self.reviewed = None;
                return Ok(json!({"deleted":true}));
            }
            Action::Retry { id } => {
                let saved = saved.context(CHANGED)?;
                ensure!(
                    self.reviewed.take() == Some(hash(serde_json::to_vec(&saved.proposal)?))
                        && saved.id()? == id,
                    CHANGED
                );
                saved
            }
        };
        let req = self.validate(&entry.proposal, a, true)?;
        // Persist before handing bytes to the transport. Even a crash after
        // the Hub accepted the request can only retry this exact payload.
        entry.uncertain = true;
        store.put(&entry).context(STORE)?;
        let result = act(root, a, req, client)?;
        store
            .erase()
            .context("The Hub confirmed this offer. Delete its local copy after syncing.")?;
        Ok(result)
    }
}

pub(super) fn run(root: &Path, mut req: Request) -> Result<Value> {
    let store = Private(root.join("hub-proposal.bin"));
    let mut last = LAST.lock().map_err(|_| anyhow::anyhow!(SYNC))?;
    if let Request::Handoff { proof, action } = req {
        let account = Native.load(root)?.context(SYNC)?;
        account.validate()?;
        let mut result = last.as_mut().context(SYNC)?.handle(
            root,
            &account,
            &Native,
            &store,
            &proof,
            action,
            now(),
        )?;
        safe_output(&mut result, &account.token);
        return Ok(result);
    }
    let sync = matches!(req, Request::Sync { .. } | Request::Inspect { .. });
    if matches!(
        req,
        Request::Sync {
            write_protocol: None,
            ..
        }
    ) && let Some(prior) = last.as_ref()
        && let Some(account) = Native.load(root)?
    {
        prior.preserve_advertisement(&binding(root, &account), &account.id, &mut req);
    }
    if sync
        || matches!(
            req,
            Request::Pair { .. } | Request::Forget | Request::Logout
        )
    {
        *last = None;
    }
    if matches!(req, Request::Forget | Request::Logout) {
        // Explicit disconnect also destroys drafts even if access has expired.
        store.erase().context(STORE)?;
    }
    let mut out = process(root, req, &Native)?;
    if sync {
        let a = Native.load(root)?.context(SYNC)?;
        ensure!(out["self"]["id"] == a.id, SYNC);
        let ticket = Ticket::new(binding(root, &a), &out);
        let saved = current(&store, &ticket.device, now())?
            .map(|v| v.summary())
            .transpose()?;
        out["handoff"] = json!({"proof":ticket.proof,"saved":saved});
        *last = Some(ticket);
    }
    Ok(out)
}

#[cfg(test)]
#[test]
fn panel_reopen_preserves_edit_advertisement_only_for_same_device() {
    let ticket = Ticket::new(
        "bound".into(),
        &json!({
        "writeProtocol":1, "self":{"writeProtocol":1},
        "devices":[{"id":"local","capabilities":["edit"],"role":"worker","writeProtocol":1}]}),
    );
    let sync = |device: &str, version: Option<u8>| {
        let mut request = Request::Sync {
            write_protocol: version,
            capacity: None,
            capabilities: vec![],
            status: "idle".into(),
        };
        ticket.preserve_advertisement(device, "local", &mut request);
        let Request::Sync {
            write_protocol,
            capabilities,
            ..
        } = request
        else {
            unreachable!()
        };
        (write_protocol, capabilities)
    };
    assert_eq!(sync("bound", None), (Some(1), vec![String::from("edit")]));
    assert_eq!(sync("changed", None), (None, vec![]));
    assert_eq!(sync("bound", Some(1)), (Some(1), vec![]));
}
