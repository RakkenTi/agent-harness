//! Supervised Hub integration. All I/O is explicit, scoped to a paired device, and
//! runs outside the profile DB lock. Receiving a request never dispatches a local run.
//!
//! Supervisor contract: accept a visible proposal, then claim its work. Use only
//! the returned work id and fence. Check [lease_valid] before launch, before any
//! consequential step and on a watchdog independent of network I/O. Report actual
//! status via [run] with Request::Progress every 30 seconds (including pauses).
//! Tokens are cumulative for this claim. Stop and quarantine output immediately
//! on false, request failure, suspend, conflict or expiry. Never transfer a grant
//! to a new process or resume from a snapshot. Terminal reports release the grant.
//! Accepting a pause/stop/feedback request acknowledges local consent only.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant, SystemTime},
};

#[cfg(windows)]
#[path = "hub/windows.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "hub/linux.rs"]
mod platform;
mod reservation;
#[cfg(windows)]
mod sync;
#[cfg(windows)]
mod handoff;
#[cfg(windows)]
mod placement;
#[cfg(windows)]
mod preview;
use reservation::Reservation;
pub(crate) mod supervisor;
#[cfg(test)]
mod tests;
// Exercise the portable adapter offline in the Windows test runner too.
#[cfg(all(test, windows))]
#[allow(dead_code)]
#[path = "hub/linux.rs"]
mod portable_checks;

const LOCAL: &str = "http://127.0.0.1:18765";
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const TRANSFER_LIMIT: usize = 6 * 1024 * 1024;
const WINDOW: Duration = Duration::from_secs(105);
static GATE: Mutex<()> = Mutex::new(());
#[derive(Clone, Copy)]
struct Deadline {
    started: Instant,
    wall: SystemTime,
    scope: Option<[u8; 32]>,
    write: bool,
}
impl Deadline {
    fn start() -> Self {
        Self {
            started: Instant::now(),
            wall: SystemTime::now(),
            scope: None,
            write: false,
        }
    }
    fn remaining(self) -> Duration {
        // Linux monotonic time can exclude suspend. A backwards wall-clock
        // adjustment also loses authority instead of extending the lease.
        let elapsed = self
            .started
            .elapsed()
            .max(self.wall.elapsed().unwrap_or(WINDOW));
        WINDOW.saturating_sub(elapsed)
    }
}
type Grants = HashMap<(PathBuf, String), (u64, Deadline)>;
static GRANTS: LazyLock<Mutex<Grants>> = LazyLock::new(Mutex::default);

pub(crate) fn lease_valid(root: &Path, work: &str, fence: u64) -> bool {
    GRANTS.lock().is_ok_and(|grants| {
        grants
            .get(&(root.into(), work.into()))
            .is_some_and(|(issued, deadline)| *issued == fence && !deadline.remaining().is_zero())
    })
}
fn invalidate(root: &Path) {
    if let Ok(mut grants) = GRANTS.lock() {
        grants.retain(|(path, _), _| path != root);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Link {
    pub work: String,
    pub fence: u64,
    #[cfg(windows)]
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub edit: Option<Edit>,
}

#[cfg(windows)]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edit {
    pub alias: String,
    pub project: String,
    pub paths: Vec<String>,
}

impl Link {
    pub fn require(&self, root: &Path) -> Result<()> {
        let scope: Option<[u8;32]> = {
            #[cfg(windows)]
            {self.edit.as_ref().map(|edit| Reservation::exclusive(&edit.alias)).transpose()?}
            #[cfg(not(windows))]
            {None}
        };
        ensure!(
            key(&self.work) && self.fence > 0 &&
            GRANTS.lock().is_ok_and(|g|g.get(&(root.to_owned(),self.work.clone())).is_some_and(|(f,d)|
                *f==self.fence && !d.remaining().is_zero() && d.write==scope.is_some()
                    && (!d.write || scope==d.scope))),
            "This Hub claim is unavailable. Check the assignment before sending."
        );
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Request {
    Local,
    Refresh { device: String },
    #[cfg(windows)]
    Inspect { device:String, update: Option<placement::Advertisement> },
    #[cfg(windows)]
    Transfer { action: sync::Action },
    #[cfg(windows)]
    Excerpt { action: preview::Action },
    #[cfg(windows)]
    Handoff {
        proof: String,
        action: handoff::Action,
    },
    Pair {
        origin: String,
        tunnel: bool,
        name: String,
        kind: String,
        capabilities: Vec<String>,
        code: String,
    },
    Sync {
        write_protocol: Option<u8>,
        capacity: Option<u8>,
        status: String,
        capabilities: Vec<String>,
    },
    Request {
        access: Option<String>,
        title: String,
        detail: String,
        target: String,
        required: Vec<String>,
        request_id: String,
        reservation: Option<Reservation>,
    },
    Respond {
        access: Option<String>,
        fence: Option<u64>,
        reservation: Option<Reservation>,
        reply: Option<String>,
        request: String,
        decision: String,
    },
    Claim {
        access: Option<String>,
        reservation: Option<Reservation>,
        fence: Option<u64>,
        work: String,
    },
    Cancel {
        work: String,
        fence: u64,
    },
    Progress {
        work: String,
        fence: u64,
        status: String,
        progress: u8,
        tokens: u64,
        summary: String,
    },
    Logout,
    Forget,
}

// Seal the entire pairing envelope so a local edit cannot
// redirect a valid bearer token to another origin. Never derive Debug here.
#[derive(Serialize, Deserialize)]
struct Account {
    origin: String,
    tunnel: bool,
    name: String,
    kind: String,
    id: String,
    expires: u64,
    capabilities: Vec<String>,
    token: String,
}
impl Account {
    fn local(&self) -> Value {
        json!({"paired":true,"id":self.id,"origin":self.origin,"name":self.name,"kind":self.kind,
          "capabilities":self.capabilities,"expires":self.expires})
    }
    fn validate(&self) -> Result<()> {
        endpoint(&self.origin, self.tunnel)?;
        ensure!(
            key(&self.id)
                && opaque(&self.token, 43)
                && matches!(self.kind.as_str(), "desktop" | "laptop"),
            "Invalid Hub pairing. Remove the local pairing and reconnect."
        );
        Ok(())
    }
}
fn endpoint(value: &str, tunnel: bool) -> Result<tauri::Url> {
    let url = tauri::Url::parse(value).map_err(|_| anyhow::anyhow!("Invalid Hub origin."))?;
    ensure!(
        if tunnel {
            value == LOCAL
        } else {
            value.len() <= 300
                && value.is_ascii()
                && url.scheme() == "https"
                && url.host_str().is_some()
                && url.port() != Some(0)
                && url.origin().ascii_serialization() == value
        },
        "Use an exact HTTPS origin without a path or explicitly select the local SSH tunnel."
    );
    Ok(url)
}
fn opaque(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
fn key(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|c| c.is_ascii_hexdigit())
}
fn check(value: &str, max: usize) -> Result<()> {
    ensure!(
        value.chars().count() <= max
            && !value.contains('\0')
            && crate::secrets::redact(value) == value,
        "Remove credentials or shorten the text before sharing with the Hub."
    );
    Ok(())
}
fn labels(values: &[String]) -> Result<()> {
    ensure!(values.len() <= 32, "Choose at most 32 capabilities.");
    for label in values {
        ensure!(!label.trim().is_empty(), "Remove empty capabilities.");
        check(label, 48)?;
    }
    Ok(())
}

trait Client {
    fn load(&self, root: &Path) -> Result<Option<Account>>;
    fn store(&self, root: &Path, account: &Account) -> Result<()>;
    fn erase(&self, root: &Path) -> Result<()>;
    fn post(
        &self,
        url: &tauri::Url,
        op: &str,
        token: Option<&str>,
        payload: &Value,
    ) -> Result<Value>;
}
struct Native;
impl Client for Native {
    fn load(&self, root: &Path) -> Result<Option<Account>> {
        platform::load(root).context(
            "Cannot unlock the Hub pairing. Check the current account and protected storage.",
        )
    }
    fn store(&self, root: &Path, account: &Account) -> Result<()> {
        platform::store(root,account).context("Protected storage unavailable. Grant access to the system credential store before pairing.")
    }
    fn erase(&self, root: &Path) -> Result<()> {
        platform::erase(root).context("Could not remove the protected device credential.")
    }
    fn post(
        &self,
        url: &tauri::Url,
        op: &str,
        token: Option<&str>,
        payload: &Value,
    ) -> Result<Value> {
        let bytes = serde_json::to_vec(payload)?;
        ensure!(bytes.len() <= if op=="transfer"{TRANSFER_LIMIT}else{65536}, "Hub request is too large.");
        let (status, body) = platform::post(url, op, token, &bytes).context(
            "Cannot reach the paired Hub. Check the private connection before retrying.",
        )?;
        if op=="transfer" { decode_limited(status,&body,TRANSFER_LIMIT) } else {decode(status,&body)}
    }
}
fn decode(status: u32, body: &[u8]) -> Result<Value> {
    decode_limited(status,body,MAX_RESPONSE)
}
fn decode_limited(status:u32,body:&[u8],limit:usize)->Result<Value>{
    match status {
        200 => {}
        401 => bail!("Hub session ended. Remove this pairing and request a fresh code."),
        403 => bail!("Hub access denied. Check the device role, pairing code and transport."),
        409 => bail!("Work or access changed. Stop work and refresh the consent queue."),
        _ => bail!("Hub rejected the operation (HTTP {status}). Refresh before retrying."),
    }
    ensure!(body.len() <= limit, "Hub response is too large.");
    let result: Value = serde_json::from_slice(body).context("Invalid Hub response.")?;
    ensure!(result.is_object(), "Invalid Hub response.");
    Ok(result)
}

fn pick(row: &Value, fields: &str) -> Value {
    let mut out = json!({});
    for name in fields.split_whitespace() {
        if let Some(value) = row.get(name) {
            if value.is_string()
                || value.is_number()
                || value.is_boolean()
                || (matches!(name, "required" | "capabilities" | "resources")
                    && value
                        .as_array()
                        .is_some_and(|a| a.iter().all(Value::is_string)))
            {
                out[name] = value.clone();
            }
        }
    }
    out
}
const WORK: &str = "id title detail target required status owner fence leaseUntil progress tokens meter summary updated blockedReason reported project resources needsRecovery localRecovery access transferOpen";
const DEVICE: &str =
    "id name kind role capabilities status lastSeen online capacity reserved available writeProtocol";
const REQUEST: &str = "id work kind target text status created fence outcome reply recipientLabel";
fn snapshot(root: &Path, a: &Account, response: &Value) -> Result<Value> {
    ensure!(
        response["self"]["id"] == a.id && response["self"]["role"] == "worker",
        "The Hub returned another identity."
    );
    let mut out = json!({"self":pick(&response["self"],DEVICE)});
    let scoped = response["schema"] == 3;
    if scoped {
        out["schema"] = json!(3);
    }
    #[cfg(windows)]
    if scoped && response["previewProtocol"] == 1 {
        out["previewProtocol"]=json!(1);
    }
    #[cfg(windows)]
    if scoped && response["writeProtocol"] == 1 {
        out["writeProtocol"] = json!(1);
        if response["transferProtocol"] == 1 {
            out["transferProtocol"] = json!(1);
            if response["bundleProtocol"]==1 {out["bundleProtocol"]=json!(1);}
            out["transfers"] = sync::snapshot(response)?;
        }
    }
    for job in response["work"].as_array().context("Missing Hub work.")? {
        ensure!(
            !scoped || job.get("project").is_some(),
            "Missing project reservation."
        );
        ensure!(
            Reservation::read(job)?.is_none() || scoped,
            "Unsupported Hub reservation version."
        );
        if write_access(job)? {
            ensure!(scoped && response["writeProtocol"] == 1, "Missing Hub editing protocol.");
        }
    }
    for (field, allowed) in [
        ("devices", DEVICE),
        ("work", WORK),
        ("requests", REQUEST),
        ("events", "id kind device work message created"),
    ] {
        let list = response[field]
            .as_array()
            .context("Incomplete Hub snapshot.")?;
        out[field] = Value::Array(list.iter().map(|v| pick(v, allowed)).collect());
    }
    let jobs = out["work"].as_array_mut().unwrap();
    let mut grants = GRANTS
        .lock()
        .map_err(|_| anyhow::anyhow!("Hub leases unavailable."))?;
    grants.retain(|(path, id), (fence, end)| {
        if path != root {
            return true;
        }
        let active = jobs.iter_mut().find(|job| {
            job["id"] == *id
                && job["owner"] == a.id
                && job["fence"] == *fence
                && job["needsRecovery"] != 1
                && (!scoped || job["required"].as_array().is_some_and(|required| {
                    response["self"]["capabilities"].as_array().is_some_and(|caps|
                        required.iter().all(|label| label.is_string() && caps.contains(label)))
                }))
                && (!end.write || (job["target"] == a.id && response["self"]["writeProtocol"] == 1
                    && response["self"]["capabilities"].as_array().is_some_and(|c|c.iter().any(|v|v=="edit"))))
                && (job["access"] == "write") == end.write
                && Reservation::read(job).is_ok_and(|v| v == end.scope)
                && matches!(job["status"].as_str(), Some("working" | "paused"))
        });
        if let Some(job) = active
            && !end.remaining().is_zero()
        {
            job["remainingMs"] = json!(end.remaining().as_millis() as u64);
            return true;
        }
        false
    });
    Ok(out)
}
fn safe_output(value: &mut Value, token: &str) {
    match value {
        Value::Array(list) => {
            for item in list {
                safe_output(item, token)
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                safe_output(item, token)
            }
        }
        Value::String(s) => *s = crate::secrets::redact(&s.replace(token, "[redacted]")),
        _ => {}
    }
}
fn check_proposal(title: &str, detail: &str, target: &str, required: &[String], request_id: &str) -> Result<()> {
    check(title, 160)?;
    check(detail, 4000)?;
    labels(required)?;
    ensure!(
        !title.trim().is_empty()
            && (target.is_empty() || key(target))
            && uuid::Uuid::parse_str(request_id).is_ok(),
        "Check the title and target."
    );
    Ok(())
}
fn write_access(row:&Value) -> Result<bool> {
    match row.get("access") {
        None => Ok(false),
        Some(mode) if mode=="read" => Ok(false),
        Some(mode) if mode=="write" => {
            ensure!(row["resources"]==json!([]) && Reservation::read(row)?.is_some()
                && row["target"].as_str().is_some_and(key)
                && row["required"].as_array().is_some_and(|items| items.iter().any(|v|v=="edit")),
                "Hub edits require an exclusive project reservation and a named editor.");
            Ok(true)
        }
        _=>bail!("Unsupported Hub access mode.")
    }
}
fn editing(access:Option<String>) -> Result<bool> {
    ensure!(access.is_none() || cfg!(windows) && access.as_deref()==Some("write"), "Unsupported Hub access mode.");
    Ok(access.is_some())
}
fn act(root: &Path, a: &Account, req: Request, client: &impl Client) -> Result<Value> {
    let url = endpoint(&a.origin, a.tunnel)?;
    let post = |name: &str, payload: Value| client.post(&url, name, Some(&a.token), &payload);
    match req {
        Request::Local => Ok(a.local()),
        #[cfg(windows)]
        Request::Inspect { device, update } => placement::inspect(root,a,device,update,client),
        Request::Refresh { device } => {
            ensure!(device == a.id, "Pairing changed. Reopen the Hub.");
            snapshot(root, a, &post("state", json!({}))?)
        }
        Request::Logout => {
            let reply = post("logout", json!({}))?;
            ensure!(reply["ok"] == true, "Could not confirm sign-out.");
            invalidate(root);
            client.erase(root)?;
            Ok(json!({"paired":false}))
        }
        Request::Sync {
            write_protocol,
            capacity,
            status,
            capabilities,
        } => {
            ensure!(
                matches!(status.as_str(), "idle" | "busy" | "paused" | "offline"),
                "Choose a device status."
            );
            labels(&capabilities)?;
            let mut update = json!({"status":status,"capabilities":capabilities});
            if let Some(version)=write_protocol {
                ensure!(cfg!(windows) && version==1,"Unsupported Hub protocol.");
                update["writeProtocol"]=json!(1);
            }
            if let Some(n) = capacity {
                ensure!(
                    (1..=8).contains(&n),
                    "Choose between one and eight reservations."
                );
                update["capacity"] = json!(n);
            }
            snapshot(root, a, &post("sync", update)?)
        }
        Request::Request {
            access,
            title,
            detail,
            target,
            required,
            request_id,
            reservation,
        } => {
            check_proposal(&title, &detail, &target, &required, &request_id)?;
            let mut proposal = json!({"kind":"new","title":title,"detail":detail,"target":target,"required":required,"requestId":request_id});
            if let Some(scope) = reservation {
                scope.attach(&mut proposal)?;
            }
            if editing(access)? {
                proposal["access"]=json!("write");
                ensure!(proposal["project"].as_str().is_some_and(|p|!p.is_empty()) &&
                    proposal["resources"]==json!([]) && !target.is_empty() && required.iter().any(|c|c=="edit"),
                    "Choose one editor and reserve the whole project.");
            }
            let r = post("request", proposal)?;
            ensure!(
                r["kind"] == "new"
                    && r["id"].as_str().is_some_and(key)
                    && r["work"].as_str().is_some_and(key)
                    && r["target"] == target
                    && matches!(
                        r["status"].as_str(),
                        Some("pending" | "accepted" | "rejected" | "withdrawn" | "expired")
                    ),
                "Unconfirmed proposal receipt. Sync and check the original offer before retrying."
            );
            // A retried submission can return a decision that has already
            // happened. Its receipt never grants access to another worker's reply.
            Ok(pick(&r, "id kind work target status"))
        }
        Request::Respond {
            access,
            fence,
            request,
            decision,
            reservation,
            reply,
        } => {
            ensure!(
                key(&request) && matches!(decision.as_str(), "accept" | "reject"),
                "Select a pending request."
            );
            let mut answer = json!({"request":request,"decision":decision});
            let write=editing(access)?;
            ensure!(write==fence.is_some(), "Check the offered revision before accepting.");
            if let Some(scope) = reservation {
                ensure!(
                    decision == "accept",
                    "Only acceptances carry a reservation."
                );
                scope.attach(&mut answer)?;
            }
            if write {
                ensure!(decision=="accept" && answer["resources"]==json!([]),"Review the exclusive edit scope.");
                answer["access"]=json!("write");
                answer["fence"]=json!(fence);
            }
            if let Some(text) = reply {
                check(&text, 600)?;
                if !text.trim().is_empty() {
                    answer["reply"] = json!(text);
                }
            }
            let r = post("respond", answer)?;
            ensure!(
                r["id"] == request
                    && r["status"]
                        == if decision == "accept" {
                            "accepted"
                        } else {
                            "rejected"
                        },
                "Unexpected consent receipt."
            );
            Ok(pick(&r, REQUEST))
        }
        Request::Claim {
            access,
            work,
            fence,
            reservation,
        } => {
            ensure!(
                fence.is_some() == reservation.is_some(),
                "Review the queued reservation before claiming."
            );
            let write=editing(access)?;
            ensure!(!write || reservation.as_ref().is_some_and(Reservation::whole), "Require a project-exclusive edit lease.");
            let expected = reservation.map(|v| v.stamp()).transpose()?;
            report(root, a, work, None, fence.zip(expected).map(|(f,s)|(f,s,write)), post)
        }
        Request::Progress {
            work,
            fence,
            status,
            progress,
            tokens,
            summary,
        } => {
            ensure!(
                lease_valid(root, &work, fence),
                "No active local grant. Stop work and request fresh consent."
            );
            ensure!(
                matches!(
                    status.as_str(),
                    "working" | "paused" | "review" | "complete" | "failed" | "stopped"
                ) && progress <= 100
                    && tokens <= 9_007_199_254_740_991,
                "Invalid status or usage."
            );
            check(&summary, 1200)?;
            let payload = json!({"work":work,"fence":fence,"status":status,"progress":progress,"tokens":tokens,"summary":summary});
            report(root, a, work, Some(payload), None, post)
        }
        _ => bail!("Invalid Hub action."),
    }
}

fn report(
    root: &Path,
    a: &Account,
    work: String,
    payload: Option<Value>,
    queued: Option<(u64, [u8; 32], bool)>,
    post: impl FnOnce(&str, Value) -> Result<Value>,
) -> Result<Value> {
    ensure!(key(&work), "Select a valid work item.");
    let mut deadline = Deadline::start();
    let prior = payload.as_ref().and_then(|p| p["fence"].as_u64());
    let status = payload
        .as_ref()
        .and_then(|p| p["status"].as_str())
        .unwrap_or("working")
        .to_owned();
    let r = post(
        if prior.is_some() { "progress" } else { "claim" },
        payload.unwrap_or_else(|| match queued {
            Some((f, _,true)) => json!({"work":work,"fence":f,"access":"write"}),
            Some((f, _,false)) => json!({"work":work,"fence":f}),
            None => json!({"work":work}),
        }),
    )?;
    let fence = r["fence"].as_u64().context("Missing lease fence.")?;
    deadline.scope = Reservation::read(&r)?;
    deadline.write = write_access(&r)?;
    ensure!(
        r["needsRecovery"] != 1
            && (!deadline.write || r["target"]==a.id)
            && (prior.is_some() || (deadline.scope == queued.map(|(_, s,_)| s)
                && deadline.write==queued.is_some_and(|(_,_,w)|w)))
            && queued.is_none_or(|(f, _,_)| f.checked_add(1) == Some(fence)),
        "Hub reservation changed. Request fresh consent."
    );
    ensure!(
        r["id"] == work
            && r["owner"] == a.id
            && r["status"] == status
            && fence > 0
            && prior.is_none_or(|f| f == fence),
        "Hub ownership changed. Stop local work."
    );
    let mut out = pick(&r, WORK);
    let mut grants = GRANTS
        .lock()
        .map_err(|_| anyhow::anyhow!("Hub leases unavailable."))?;
    let key = (root.to_path_buf(), work);
    let previous = grants.remove(&key);
    ensure!(
        prior.is_none() || previous.is_some_and(|(_, old)| old.scope == deadline.scope && old.write==deadline.write),
        "Hub resources changed. Stop work."
    );
    if matches!(status.as_str(), "working" | "paused") {
        ensure!(
            !deadline.remaining().is_zero()
                && r["leaseUntil"].as_u64().is_some_and(|v| v > 0)
                && prior
                    .is_none_or(|f| previous
                        .is_some_and(|(old, end)| old == f && !end.remaining().is_zero())),
            "Lease renewal arrived too late. Stop local work."
        );
        grants.insert(key, (fence, deadline));
        out["remainingMs"] = json!(deadline.remaining().as_millis() as u64);
    }
    drop(grants);
    supervisor::confirmed(root, &out);
    Ok(out)
}

fn process(root: &Path, req: Request, client: &impl Client) -> Result<Value> {
    if matches!(req, Request::Forget) {
        invalidate(root);
        client.erase(root)?;
        return Ok(json!({"paired":false}));
    }
    let stored = client.load(root)?;
    if let Request::Pair {
        origin,
        tunnel,
        name,
        kind,
        capabilities,
        code,
    } = req
    {
        ensure!(
            stored.is_none(),
            "Disconnect the existing device before pairing another."
        );
        let url = endpoint(&origin, tunnel)?;
        check(&name, 70)?;
        labels(&capabilities)?;
        ensure!(
            opaque(&code, 27)
                && !name.trim().is_empty()
                && matches!(kind.as_str(), "desktop" | "laptop"),
            "Check the computer name, kind and worker code."
        );
        let r = client.post(
            &url,
            "enroll",
            None,
            &json!({"code":code,"name":name,"kind":kind,"capabilities":capabilities}),
        )?;
        ensure!(
            r["role"] == "worker",
            "Only computer invitations are accepted."
        );
        let account = Account {
            origin,
            tunnel,
            name,
            kind,
            capabilities,
            id: r["id"].as_str().unwrap_or_default().into(),
            expires: r["expires"]
                .as_u64()
                .context("Missing session expiration.")?,
            token: r["token"].as_str().unwrap_or_default().into(),
        };
        account.validate()?;
        if client.store(root, &account).is_err() {
            let _ = client.post(&url, "logout", Some(&account.token), &json!({}));
            bail!(
                "Protected storage failed. Check the OS key store and revoke any leftover device from the Hub."
            );
        }
        return Ok(account.local());
    }
    if stored.is_none() && matches!(req, Request::Local) {
        return Ok(json!({"paired":false}));
    }
    let a = stored.context("Pair this computer first.")?;
    a.validate()?;
    let mut result = act(root, &a, req, client)?;
    safe_output(&mut result, &a.token);
    Ok(result)
}

pub(crate) fn run(root: &Path, request: Request) -> Result<Value> {
    if let Request::Cancel { work, fence } = &request {
        supervisor::cancel(root, work, *fence)?;
        return Ok(json!({"supervised":supervisor::status(root)}));
    }
    let _guard = GATE
        .lock()
        .map_err(|_| anyhow::anyhow!("Restart to reset Hub access."))?;
    if let Request::Progress { work, status, .. } = &request
        && matches!(status.as_str(), "review"|"complete") {
        ensure!(GRANTS.lock().is_ok_and(|g|g.get(&(root.to_owned(),work.clone())).is_some_and(|(_,d)|!d.write)),
            "Only verified local integration can submit a Hub edit for review.");
    }
    if let Request::Claim { work, .. } | Request::Progress { work, .. } = &request {
        ensure!(
            !supervisor::in_use(root, work),
            "The local worker is reporting this assignment."
        );
    }
    let include_workers = matches!(request, Request::Local | Request::Sync { .. } | Request::Refresh { .. });
    #[cfg(windows)]
    let include_workers = include_workers || matches!(request, Request::Inspect { .. });
    #[cfg(windows)]
    let local_only = matches!(&request, Request::Handoff { action, .. } if action.local());
    #[cfg(windows)]
    let result = handoff::run(root, request);
    #[cfg(not(windows))]
    let (local_only, result) = (false, process(root, request, &Native));
    let result = result.map(|mut reply| {
        if include_workers {
            reply["supervised"] = supervisor::status(root);
        }
        reply
    });
    if !local_only && result.is_err() {
        invalidate(root);
    }
    result
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn hub(
    state: tauri::State<'_, crate::Harness>,
    request: Request,
) -> Result<Value, String> {
    if let Request::Excerpt { action } = request {
        let harness = state.inner().clone();
        return tauri::async_runtime::spawn_blocking(move || preview::run(&harness, action).map_err(|e| e.to_string()))
            .await.map_err(|_|"Preview interrupted. Check the receipt before retrying.".to_owned())?;
    }
    if let Request::Transfer { action } = request {
        let harness = state.inner().clone();
        return tauri::async_runtime::spawn_blocking(move || sync::run(&harness, action).map_err(|e| e.to_string()))
            .await.map_err(|_|"Hub transfer interrupted. Check the receipt before retrying.".to_owned())?;
    }
    let h = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let inspect = matches!(request, Request::Inspect { .. } | Request::Refresh { .. });
        let local = matches!(request, Request::Local | Request::Pair { .. });
        let mut result = run(h.profile(), request).map_err(|e| e.to_string())?;
        if local && result["paired"] == true { result["placementProtocol"] = json!(1); }
        if inspect {
            result["placement"] = placement::sample(&h).unwrap_or_else(|_|json!({"reason":"Local scheduler information unavailable"}));
        }
        Ok(result)
    })
        .await
        .map_err(|_| "Hub operation interrupted.".to_string())?
}
