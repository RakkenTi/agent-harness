//! Optional account sessions belong to the visible desktop, independently of
//! projects, API key helpers and model workers. Only a closed vocabulary of
//! operations crosses the webview boundary. Session IDs are revision numbers.
mod mcp;
mod oauth;
mod operations;
mod review;
#[cfg(test)]
mod tests;
mod transport;
pub(crate) use transport::launch as open_provider_page;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FRESH: Duration = Duration::from_secs(300);
const STALE: &str = "This account changed. Check its status and review the action again.";
const BUSY: &str = "An account action is already in progress.";
const PAUSED: &str = "Return to Creative tools and check access before continuing.";
const CLOSED: &str = "Sign-in is no longer active. Disconnect and sign in again.";
const UNVERIFIED: &str = "Verify access to refresh the actions this service currently offers.";

pub(crate) struct Reply {
    status: u16,
    content_type: String,
    session: Option<String>,
    body: String,
}

trait Http {
    fn region(&self) -> Region {
        Region::Global
    }
    fn resource(&self, provider: Provider) -> &'static str {
        if self.region() == Region::Global {
            provider.resource()
        } else {
            oauth::metadata::regional(provider, self.region()).resource
        }
    }
    fn request(
        &self,
        url: &str,
        body: Option<(&str, &str)>,
        headers: &[(&str, &str)],
    ) -> Result<Reply, &'static str>;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Provider {
    Suno,
    ElevenLabs,
    Meshy,
}

impl Provider {
    fn resource(self) -> &'static str {
        oauth::metadata::site(self).resource
    }
    fn index(self) -> usize {
        match self {
            Self::Suno => 0,
            Self::ElevenLabs => 1,
            Self::Meshy => 2,
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Region {
    #[default]
    Global,
    Eu,
    In,
    Sg,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Status,
    Connect,
    Cancel,
    Disconnect,
    Verify,
    Balance,
    Library,
    Items,
    Preview,
    Create,
    Estimate,
    Generate,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) provider: Provider,
    action: Action,
    session: Option<u64>,
    create: Option<bool>,
    description: Option<String>,
    instrumental: Option<bool>,
    credits: Option<u64>,
    id: Option<String>,
    region: Option<Region>,
    choice: Option<String>,
    ticket: Option<String>,
}

impl Request {
    #[cfg(windows)]
    pub(crate) fn passive(&self) -> bool {
        self.action == Action::Status
    }
    fn validate(&self) -> Result<(), &'static str> {
        use Action::*;
        let suno = self.provider == Provider::Suno;
        let bound = !matches!(self.action, Status | Connect | Cancel);
        if bound != self.session.is_some()
            || self.create.is_some() && self.action != Connect
            || self.region.is_some()
                && (self.action != Connect || self.provider != Provider::ElevenLabs)
            || self.id.is_some() != (self.action == Preview)
            || self.description.is_some() != matches!(self.action, Create | Estimate)
            || self.instrumental.is_some() != (self.action == Create)
            || self.credits.is_some() != matches!(self.action, Create | Estimate)
            || self.choice.is_some()
                != (self.action == Estimate && self.provider == Provider::ElevenLabs)
            || self.ticket.is_some() != (self.action == Generate)
            || matches!(self.action, Estimate | Generate) && suno
            || matches!(self.action, Preview | Library | Create) && !suno
            || self.action == Items && suno
        {
            return Err("Select an available action for this account.");
        }
        Ok(())
    }
}

struct Verified {
    session: mcp::Session,
    checked_at: u64,
    checked: Instant,
}

impl Verified {
    fn new(session: mcp::Session) -> Self {
        Self {
            session,
            checked_at: now(),
            checked: Instant::now(),
        }
    }
    fn remaining(&self) -> Duration {
        FRESH.saturating_sub(self.checked.elapsed())
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

struct Account {
    grant: oauth::Grant,
    region: Region,
    verified: Option<Verified>,
    quote: Option<(Instant, u64)>,
    previews: Vec<String>,
    pending: Option<review::Proposal>,
    voices: Vec<(String, String)>,
}

impl Account {
    fn new(grant: oauth::Grant, region: Region) -> Self {
        Self {
            grant,
            region,
            verified: None,
            quote: None,
            previews: vec![],
            pending: None,
            voices: vec![],
        }
    }
    fn current(&self) -> Option<&Verified> {
        self.verified
            .as_ref()
            .filter(|v| !self.grant.expired() && !v.remaining().is_zero())
    }
    fn capabilities(&self) -> Option<mcp::Capabilities> {
        let mut caps = self.current()?.session.capabilities();
        caps.create &= self.grant.can_create() && caps.balance && caps.library;
        if !caps.create {
            caps.tools.retain(|tool| tool != "audio-create")
        }
        caps.generate &= self.grant.can_create();
        if !caps.generate {
            caps.tools.retain(|tool| {
                !matches!(
                    tool.as_str(),
                    "creative_generate_speech" | "text_to_3d_preview" | "plan_job"
                )
            })
        }
        Some(caps)
    }
    fn invalidate(&mut self) {
        self.verified = None;
        self.quote = None;
        self.previews.clear();
        self.pending = None;
        self.voices.clear();
    }
}

#[derive(Default)]
struct Slot {
    revision: u64,
    active: Option<Account>,
    signing_in: Option<Arc<AtomicBool>>,
    busy: bool,
    expired: bool,
}

impl Slot {
    fn expire(&mut self) {
        if self.active.as_ref().is_some_and(|a| a.grant.expired()) {
            self.active = None;
            self.expired = true;
        } else if let Some(account) = self.active.as_mut() {
            if account.current().is_none() {
                account.invalidate();
            } else if account
                .pending
                .as_ref()
                .is_some_and(review::Proposal::expired)
            {
                account.pending = None;
            }
        }
    }
    fn state(&self) -> &'static str {
        if self.signing_in.is_some() {
            "connecting"
        } else if self.busy {
            "busy"
        } else if self.expired {
            "expired"
        } else if let Some(account) = &self.active {
            if account.current().is_some() {
                "connected"
            } else {
                "unverified"
            }
        } else {
            "disconnected"
        }
    }
    fn snapshot(&self, provider: Provider, message: &str) -> Value {
        let state = self.state();
        let mut value =
            json!({"state":state,"provider":provider,"session":self.revision,"message":message});
        if let Some(account) = &self.active {
            if provider == Provider::ElevenLabs {
                value["region"] = json!(account.region)
            }
            if let Some(verified) = account.current() {
                let remaining = verified.remaining().min(account.grant.remaining());
                value["checkedAt"] = json!(verified.checked_at);
                value["expiresAt"] = json!(now() + remaining.as_millis() as u64);
                if let Some(caps) = account.capabilities() {
                    if caps.create {
                        value["price"] = json!(operations::ESTIMATE)
                    }
                    value["capabilities"] = json!(caps);
                }
            }
        }
        if message.is_empty() {
            value["message"] = json!(match state {
                "unverified" => UNVERIFIED,
                "expired" => CLOSED,
                "connecting" => "Continue in your browser or cancel sign-in.",
                "busy" => BUSY,
                "connected" => "Using the last verified actions for this desktop session.",
                _ => "",
            });
        }
        value
    }
}

// No lock is held during a browser flow, a provider request or a dialog.
// A slot is claimed for one action. A failed or unwinding lease cannot
// publish a partial grant, reuse an approval or leave the account locked.
struct Lease<'a> {
    slot: &'a Mutex<Slot>,
    account: Option<Account>,
    cancel: Arc<AtomicBool>,
    done: bool,
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if !self.done
            && let Ok(mut slot) = self.slot.lock()
        {
            slot.active = None;
            slot.expired = false;
            slot.signing_in = None;
            slot.busy = false;
            slot.revision += 1;
        }
    }
}

static ACCOUNTS: [Mutex<Slot>; 3] = [const {
    Mutex::new(Slot {
        revision: 0,
        active: None,
        signing_in: None,
        busy: false,
        expired: false,
    })
}; 3];

pub(crate) fn summary(name: &str) -> String {
    let provider = match name {
        "suno" => Provider::Suno,
        "elevenlabs" => Provider::ElevenLabs,
        "meshy" => Provider::Meshy,
        _ => return "Unavailable".into(),
    };
    let Ok(mut slot) = ACCOUNTS[provider.index()].lock() else {
        return "Unavailable".into();
    };
    slot.expire();
    let Some(caps) = slot.active.as_ref().and_then(Account::capabilities) else {
        return match slot.state() {
            "unverified" => "Signed in, check access again",
            "connecting" => "Waiting for browser approval",
            "busy" => "In use",
            "expired" => "Expired",
            _ => "Disconnected",
        }
        .into();
    };
    let mut actions = Vec::new();
    if caps.balance {
        actions.push("balance")
    }
    if caps.library {
        actions.push("library and browser preview")
    }
    if caps.items {
        actions.push(if provider == Provider::Meshy {
            "recent tasks"
        } else {
            "voices"
        })
    }
    if caps.create {
        actions.push("original music with separate spending approval")
    }
    if caps.generate {
        actions.push(if provider == Provider::Meshy {
            "quoted model prototype with approval"
        } else {
            "quoted voice take with approval"
        })
    }
    if actions.is_empty() {
        "Connected, no compatible actions verified".into()
    } else {
        format!("Connected at last check · {}", actions.join(", "))
    }
}

// Expire credentials and quotations even when Settings has been closed.
// One local timer starts on first use. It makes no network calls.
fn start_expiry_timer() -> Result<(), String> {
    static STARTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *STARTED.get_or_init(|| {
        std::thread::Builder::new()
            .name("account-expiry".into())
            .spawn(|| {
                loop {
                    std::thread::sleep(Duration::from_secs(15));
                    for slot in &ACCOUNTS {
                        if let Ok(mut slot) = slot.lock() {
                            slot.expire();
                        }
                    }
                }
            })
            .is_ok()
    }) {
        Ok(())
    } else {
        Err("Account sessions are unavailable. Restart the desktop and try again.".into())
    }
}

pub(crate) fn dispatch(request: Request, allowed: impl Fn() -> bool) -> Result<Value, String> {
    let provider = request.provider;
    if request.action == Action::Connect {
        start_expiry_timer()?;
    }
    let slot = &ACCOUNTS[provider.index()];
    let region = if request.action == Action::Connect {
        request.region.unwrap_or_default()
    } else {
        slot.lock()
            .map_err(|_| PAUSED.to_owned())?
            .active
            .as_ref()
            .map(|a| a.region)
            .unwrap_or_default()
    };
    execute(
        slot,
        request,
        &transport::Https(provider, region),
        &allowed,
        &|target| transport::authorize_page(provider, region, target),
        &transport::preview,
        &operations::approve,
    )
    .map_err(str::to_owned)
}

type Outcome<T> = Result<T, &'static str>;
type Open<'a> = dyn Fn(&str) -> Outcome<()> + 'a;

fn execute(
    source: &Mutex<Slot>,
    request: Request,
    http: &dyn Http,
    allowed: &dyn Fn() -> bool,
    open: &Open<'_>,
    preview: &Open<'_>,
    approve: &dyn Fn(&str) -> bool,
) -> Outcome<Value> {
    use Action::*;
    request.validate()?;
    let p = request.provider;
    if !matches!(request.action, Status | Cancel | Disconnect) && !allowed() {
        return Err(PAUSED);
    }
    let mut lease = {
        let mut slot = source.lock().map_err(|_| PAUSED)?;
        slot.expire();
        if request.action == Status {
            return Ok(slot.snapshot(p, ""));
        }
        if request.action == Cancel {
            if let Some(cancel) = &slot.signing_in {
                cancel.store(true, Ordering::Release);
                return Ok(slot.snapshot(p, "Cancelling sign-in."));
            }
            return Ok(slot.snapshot(p, "There is no pending sign-in."));
        }
        if slot.busy {
            return Err(BUSY);
        }
        if request
            .session
            .is_some_and(|session| session != slot.revision)
        {
            return Err(STALE);
        }
        if slot.active.as_ref().is_some_and(|account| {
            account.region != http.region() || account.grant.resource != http.resource(p)
        }) {
            return Err(STALE);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        if request.action == Connect {
            if slot.active.is_some() || slot.expired {
                return Err("Disconnect this account before switching.");
            }
            slot.revision += 1;
            slot.signing_in = Some(cancel.clone());
        } else if slot.active.is_none() && request.action != Disconnect {
            return Ok(slot.snapshot(p, STALE));
        }
        slot.busy = true;
        Lease {
            slot: source,
            account: slot.active.take(),
            cancel,
            done: false,
        }
    };
    let mut output = json!({});
    let mut expiry = false;
    let result = match request.action {
        Connect => {
            // Only an explicit click in the visible window can leave the app.
            let show = |url: &str| if allowed() { open(url) } else { Err(PAUSED) };
            oauth::authorize(
                http,
                p,
                request.create.unwrap_or(false),
                &lease.cancel,
                &show,
            )
            .and_then(|grant| {
                lease.account = Some(Account::new(grant, http.region()));
                if lease.cancel.load(Ordering::Acquire) || !allowed() {
                    return Err(PAUSED);
                }
                operations::verify(p, lease.account.as_mut().ok_or(PAUSED)?, http)
            })
        }
        Disconnect => {
            let result = lease
                .account
                .take()
                .map(|v| oauth::revoke(http, p, &v.grant));
            if result.is_some_and(|r| r.is_err()) {
                Ok(
                    "Disconnected on this PC. Review access with the service because revocation was not confirmed.",
                )
            } else {
                Ok("Disconnected. Local account information has been cleared.")
            }
        }
        _ => operations::run(
            &request,
            lease.account.as_mut().ok_or(STALE)?,
            http,
            allowed,
            preview,
            approve,
            &mut output,
        ),
    };
    let mut message = match result {
        Ok(message) => message,
        Err(reason) => {
            if reason == mcp::SIGN_IN {
                lease.account = None;
                expiry = true;
            }
            reason
        }
    };
    let hidden = request.action == Connect && !allowed();
    let mut slot = source.lock().map_err(|_| PAUSED)?;
    if request.action == Connect && (lease.cancel.load(Ordering::Acquire) || hidden) {
        slot.signing_in = None;
        drop(slot);
        if let Some(account) = lease.account.take() {
            let _ = oauth::revoke(http, p, &account.grant);
        }
        expiry = false;
        message = "Sign-in cancelled. No connection was kept.";
        slot = source.lock().map_err(|_| PAUSED)?;
    }
    if request.action == Disconnect {
        slot.revision += 1
    }
    slot.active = lease.account.take();
    slot.signing_in = None;
    slot.expired = expiry;
    slot.busy = false;
    slot.expire();
    lease.done = true;
    let mut response = slot.snapshot(p, message);
    // Suppress late personal results if the action outlived its view or grant.
    if slot.state() == "connected"
        && let Some(fields) = output.as_object().filter(|f| !f.is_empty())
    {
        drop(slot);
        if allowed()
            && let Some(value) = response.as_object_mut()
        {
            value.extend(fields.clone());
        }
    }
    Ok(response)
}
