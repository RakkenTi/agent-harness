//! Provider selection and local USD-micro accounting shared by both hosts.
//! Only policy is supplied by IPC. Adapters provide entitlement, capability,
//! hard spending bounds and typed outcomes. Never classify model text here.
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;
mod ledger;
#[cfg(windows)]
pub(crate) mod direct;
pub(crate) mod recovery;
mod request;
mod teams;
pub(crate) use request::{Selection, job, order};
#[cfg(test)]
mod tests;

const MAX: i64 = 9_007_199_254_740_991;
// Each registered lane may appear at most once, including skipped entries.
const MAX_ATTEMPTS: usize = LANES.len();
const PRESET: &[&str] = &[
    "google-neon",
    "chatgpt-astra",
    "openai-astra",
    "deepseek-api",
];

#[derive(Clone, Copy, Serialize)]
struct Lane {
    id: &'static str,
    provider: &'static str,
    model: &'static str,
    effort: &'static str,
    billing: &'static str,
}
const fn astra(id: &'static str, effort: &'static str) -> Lane {
    Lane {
        id,
        provider: "ChatGPT",
        model: "GPT-6.3 Astra",
        effort,
        billing: "subscription",
    }
}
pub(crate) fn astra_lanes() -> impl Iterator<Item = (&'static str, &'static str)> {
    LANES
        .iter()
        .filter(|lane| lane.provider == "ChatGPT" && lane.model == "GPT-6.3 Astra")
        .map(|lane| (lane.id, lane.effort))
}
pub(crate) fn astra_effort(lane: &str) -> Option<&'static str> {
    astra_lanes()
        .find(|(id, _)| *id == lane)
        .map(|(_, effort)| effort)
}
// Stable IDs are native adapter contracts. Add combinations here, never
// accept user-supplied endpoints, billing claims or executable paths.
const LANES: &[Lane] = &[
    Lane {
        id: "google-neon",
        provider: "Google",
        model: "Gemini Neon",
        effort: "Default",
        billing: "subscription",
    },
    astra("chatgpt-astra", "medium"),
    astra("chatgpt-astra-high", "high"),
    astra("chatgpt-astra-xhigh", "xhigh"),
    astra("chatgpt-astra-max", "max"),
    astra("chatgpt-astra-ultra", "ultra"),
    astra("chatgpt-astra-persistent", "persistent"),
    Lane {
        id: "openai-astra",
        provider: "OpenAI",
        model: "GPT-6.3 Astra",
        effort: "Medium",
        billing: "credits",
    },
    Lane {
        id: "deepseek-api",
        provider: "DeepSeek",
        model: "DeepSeek",
        effort: "Default",
        billing: "balance",
    },
    Lane {
        id: "native",
        provider: "Codex",
        model: "Configured native model",
        effort: "Configured",
        billing: "subscription",
    },
    Lane {
        id: "local-gguf",
        provider: "Local",
        model: "Local GGUF",
        effort: "Default",
        billing: "local",
    },
];

fn registered(id: &str) -> Result<&'static Lane> {
    LANES
        .iter()
        .find(|v| v.id == id)
        .context("Unknown provider, model, effort or billing combination.")
}
fn valid(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn choices(ids: &[String]) -> Result<()> {
    ensure!(ids.len() <= LANES.len(), "Too many provider lanes.");
    let mut seen = HashSet::new();
    for id in ids {
        registered(id)?;
        ensure!(seen.insert(id), "Duplicate provider lane.");
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Override {
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    order: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Policy {
    enabled: bool,
    order: Vec<String>,
    overrides: Vec<Override>,
    allow_private: Vec<String>,
    allow_overage: Vec<String>,
    // Local reservations never authorize prepaid-only billing. Pin the model
    // independently of its lane because a saved API configuration can change.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    direct_models: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    code_grants: Vec<CodeGrant>,
    job_micros: i64,
    day_micros: i64,
    month_micros: i64,
    prefer_primary: bool,
    #[serde(default = "enabled_by_default")]
    resume_allowance: bool,
    #[serde(default)]
    resume_credits: bool,
    #[serde(default)]
    credits_after_limit: bool,
    #[serde(default)]
    teams: Vec<teams::Team>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default_team: Option<String>,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            enabled: false,
            order: PRESET.iter().map(|v| v.to_string()).collect(),
            overrides: vec![],
            allow_private: vec![],
            allow_overage: vec![],
            direct_models: Default::default(),
            code_grants: Vec::new(),
            job_micros: 0,
            day_micros: 0,
            month_micros: 0,
            prefer_primary: true,
            resume_allowance: true,
            resume_credits: false,
            credits_after_limit: false,
            teams: vec![],
            default_team: None,
        }
    }
}
impl Policy {
    fn validate(&self) -> Result<()> {
        for ids in [&self.order, &self.allow_private, &self.allow_overage] {
            choices(ids)?;
        }
        ensure!(
            !self.allow_overage.iter().any(|id| id == "local-gguf"),
            "Local models cannot have paid overages."
        );
        for (lane, model) in &self.direct_models {
            ensure!(
                self.allow_private.contains(lane) && self.allow_overage.contains(lane)
                    && matches!((lane.as_str(), model.as_str()),
                        ("openai-astra", "gpt-6.3-astra")
                        | ("deepseek-api", "deepseek-flash" | "deepseek-v4-pro")),
                "Direct requests require an approved model, private text and explicit paid overage."
            );
        }
        let mut grants = HashSet::new();
        ensure!(self.code_grants.len() <= 256, "Too many project coding approvals.");
        for g in &self.code_grants {
            ensure!(valid(&g.project) && (1..=MAX).contains(&g.permission) && g.max_files == 3
                && self.direct_models.get(&g.lane) == Some(&g.model)
                && grants.insert((&g.project,&g.lane)),
                "Coding approval must name one project, permission revision and approved API model.");
        }
        ensure!(
            [self.job_micros, self.day_micros, self.month_micros]
                .iter()
                .all(|n| (0..=MAX).contains(n)),
            "Use nonnegative safe integers in USD micros."
        );
        ensure!(self.overrides.len() <= 256, "Too many routing overrides.");
        let mut scopes = HashSet::new();
        for item in &self.overrides {
            choices(&item.order)?;
            ensure!(
                (item.project.is_some() || item.role.is_some())
                    && item.project.as_deref().is_none_or(valid)
                    && item.role.as_deref().is_none_or(valid)
                    && scopes.insert((&item.project, &item.role)),
                "Invalid or duplicate routing override."
            );
        }
        teams::validate(self)
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodeGrant {
    max_files: u8,
    project: String,
    permission: i64,
    lane: String,
    model: String,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Availability {
    Ready,
    Exhausted,
    Unavailable,
    #[default]
    Unknown,
}

#[derive(Default, Clone)]
pub(crate) struct Evidence {
    #[cfg(windows)]
    pub direct: Option<crate::direct_api::Quote>,
    #[cfg(windows)]
    pub code_permission: Option<i64>,
    pub lane: String,
    pub status: Availability,
    pub observed_at: i64,
    pub valid_until: i64,
    pub reset_at: Option<i64>,
    pub entitled: bool,
    pub private: bool,
    pub capabilities: Vec<String>,
    // Worst case, enforced by the adapter for this exact request. An estimate
    // is insufficient. Pool is a non-secret account alias shared across lanes.
    pub ceiling_micros: Option<i64>,
    pub hard_limit: bool,
    pub pool: String,
    pub balance_micros: Option<i64>,
    // The adapter also prevents automatic billing beyond the selected
    // credits/balance, even if another client spends them concurrently.
    pub coverage_enforced: bool,
}
impl Evidence {
    /// Use only after establishing both entitlement and no automatic charge.
    pub(crate) fn subscription(
        lane: &str,
        now: i64,
        private: bool,
        capabilities: Vec<String>,
    ) -> Self {
        Self {
            lane: lane.into(),
            status: Availability::Ready,
            observed_at: now,
            valid_until: now.saturating_add(60_000),
            entitled: true,
            private,
            capabilities,
            ceiling_micros: Some(0),
            hard_limit: true,
            ..Default::default()
        }
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
pub(crate) struct Job {
    pub id: String,
    pub job: String,
    pub project: String,
    pub role: String,
    pub private: bool,
    pub capabilities: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<i64>,
}
#[derive(Debug, PartialEq)]
pub(crate) enum Decision {
    Disabled,
    Paused(String),
    Reserved {
        ticket: String,
        lane: String,
        ceiling_micros: i64,
    },
}
#[derive(Clone, Copy)]
pub(crate) enum Outcome {
    Success,
    Exhausted { reset_at: Option<i64> },
    Unavailable,
    Network,
    #[cfg(windows)]
    Refused(crate::direct_api::Refusal),
    Failed,
    Cancelled,
}
#[derive(Default)]
pub(crate) struct Usage {
    pub cost_micros: Option<i64>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
}

// Policy is evaluated both in the preview and again inside the reservation
// transaction. A fallback from an exhausted subscription must be prepaid
// even if a separate overage grant exists for ordinary requests.
#[derive(Default)]
struct Chain {
    exhausted: bool,
}
impl Chain {
    fn previous(&mut self, lane: &Lane, status: &str, reason: Option<&str>) {
        if lane.billing == "subscription"
            && (status == "exhausted"
                || status == "cooldown" && reason == Some("Confirmed quota exhaustion")
                || status == "skipped" && reason == Some("Waiting for confirmed capacity"))
        {
            self.exhausted = true;
        }
    }
    fn next<'a>(
        &mut self,
        db: &Connection,
        p: &Policy,
        lane: &Lane,
        j: &Job,
        offers: &'a [Evidence],
        now: i64,
    ) -> Result<Check<'a>> {
        let prepaid = self.exhausted && matches!(lane.billing, "credits" | "balance");
        if prepaid && !p.credits_after_limit {
            return Ok(Check::Skip(
                "Credit fallback after allowance exhaustion is off",
                None,
            ));
        }
        let result = check(db, p, lane, Some(j), offers, now, prepaid)?;
        if lane.billing == "subscription"
            && matches!(&result, Check::Skip("Waiting for confirmed capacity", _))
        {
            self.exhausted = true;
        }
        if let Check::Cooldown(reason, _) = &result {
            self.previous(lane, "cooldown", Some(reason));
        }
        Ok(result)
    }
}

fn enabled_by_default() -> bool {
    true
}

enum Check<'a> {
    Ready(&'a Evidence, i64),
    Skip(&'static str, Option<i64>),
    Cooldown(&'static str, Option<i64>),
    Stop(&'static str),
}
fn check<'a>(
    db: &Connection,
    policy: &Policy,
    lane: &Lane,
    job: Option<&Job>,
    offers: &'a [Evidence],
    now: i64,
    require_prepaid: bool,
) -> Result<Check<'a>> {
    use Check::*;
    let mut matches = offers.iter().filter(|v| v.lane == lane.id);
    let Some(e) = matches.next() else {
        return Ok(Skip("No verified adapter available", None));
    };
    if matches.next().is_some() {
        return Ok(Stop("Conflicting provider evidence"));
    }
    if e.observed_at <= 0
        || e.observed_at > now
        || e.valid_until <= now
        || e.status == Availability::Unknown
    {
        return Ok(Stop("Availability is unknown or stale"));
    }
    if e.status == Availability::Exhausted {
        return Ok(Cooldown("Confirmed quota exhaustion", e.reset_at));
    }
    // A model-specific outage cannot lift a shared subscription hold or
    // transform a previously exhausted plan into an ordinary paid fallback.
    if lane.billing == "subscription"
        && let Some((reason, reset)) = ledger::hold(db, e, now)?
    {
        return Ok(Skip(reason, reset));
    }
    if e.status == Availability::Unavailable {
        // A missing worker-specific selector must not put every other
        // configured Codex worker on cooldown.
        #[cfg(windows)]
        if lane.id == "native" {
            return Ok(Skip("Configured Astra mode unavailable", None));
        }
        return Ok(Cooldown("Confirmed provider unavailability", e.reset_at));
    }
    #[cfg(windows)]
    if let Some(quote) = &e.direct {
        return direct::check_quote(db, policy, lane, job, e, quote, now, require_prepaid);
    }
    if !e.entitled {
        return Ok(Stop("Entitlement is unverified"));
    }
    if let Some(j) = job {
        if j.private && (!e.private || !policy.allow_private.contains(&e.lane)) {
            return Ok(Skip("Private work is not allowed on this lane", None));
        }
        if !j
            .capabilities
            .iter()
            .all(|cap| e.capabilities.contains(cap))
        {
            return Ok(Skip("Required capabilities are unavailable", None));
        }
    }
    let Some(limit) = e
        .ceiling_micros
        .filter(|v| (0..=MAX).contains(v) && e.hard_limit)
    else {
        return Ok(Stop("An enforceable cost bound is required"));
    };
    if lane.billing != "subscription"
        && let Some((reason, reset)) = ledger::hold(db, e, now)?
    {
        return Ok(Skip(reason, reset));
    }
    if ledger::overrun(db, lane.id)? {
        return Ok(Stop(
            "The provider exceeded a guaranteed cost limit. Review billing before continuing.",
        ));
    }
    if lane.billing == "local" && limit != 0 {
        return Ok(Stop("Local execution requires a verified zero cost"));
    }
    if matches!(lane.billing, "subscription" | "local") && limit == 0 {
        return Ok(Ready(e, 0));
    }
    if limit == 0 || !valid(&e.pool) {
        return Ok(Stop(
            "A verified billing pool and positive cost bound are required",
        ));
    }
    if require_prepaid || !policy.allow_overage.contains(&e.lane) {
        if lane.billing == "subscription" {
            return Ok(Stop("Subscription overage is disabled"));
        }
        if !e.coverage_enforced {
            return Ok(Stop("The provider cannot guarantee prepaid-only billing"));
        }
        let Some(balance) = e.balance_micros.filter(|v| (0..=MAX).contains(v)) else {
            return Ok(Stop("Remaining coverage is unknown"));
        };
        if ledger::pool(db, e)? > balance - limit {
            return Ok(Stop("Insufficient verified credits after reservations"));
        }
    }
    if !ledger::budget(db, job, policy, limit, now)? {
        return Ok(Stop("Spending limit reached or unconfigured"));
    }
    Ok(Ready(e, limit))
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    Get,
    Save { expected: i64, policy: Policy },
    Budget {
        expected: i64,
        job: Option<String>,
        before: Option<i64>,
    },
    Preview(teams::Preview),
}

#[cfg(windows)]
#[derive(Debug)]
pub(crate) struct ConfirmedLimit(pub i64);
#[cfg(windows)]
impl std::fmt::Display for ConfirmedLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Subscription allowance exhausted during preparation.")
    }
}
#[cfg(windows)]
impl std::error::Error for ConfirmedLimit {}

#[cfg(windows)]
pub(crate) fn recheck_free(
    db: &Connection,
    job: &Job,
    lane: &str,
    offers: &[Evidence],
    at: i64,
) -> Result<()> {
    let (revision, policy) = ledger::policy(db)?;
    ensure!(policy.enabled && job.revision == Some(revision)
        && order(db, job)?.iter().any(|id| id == lane), "Provider policy changed.");
    let selected = registered(lane)?;
    match check(db, &policy, selected, Some(job), offers, at, false)? {
        Check::Ready(_, 0) => Ok(()),
        Check::Cooldown("Confirmed quota exhaustion", Some(reset))
            if selected.billing == "subscription" && reset > at => Err(ConfirmedLimit(reset).into()),
        _ => anyhow::bail!("Provider eligibility expired during preparation."),
    }
}

#[cfg(windows)]
pub(crate) fn revision(db: &Connection) -> Result<i64> {
    Ok(ledger::policy(db)?.0)
}

#[cfg(any(test, not(windows)))]
pub(crate) fn settings(db: &Connection, request: Value) -> Result<Value> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64;
    settings_with_evidence(db, request, &[], now)
}
pub(crate) fn settings_with_evidence(
    db: &Connection,
    request: Value,
    evidence: &[Evidence],
    now: i64,
) -> Result<Value> {
    let action: Request = serde_json::from_value(request).context("Invalid routing settings.")?;
    ledger::atomic(db, matches!(action, Request::Save { .. }), |db| {
        let (mut revision, mut policy) = ledger::policy(db)?;
        if let Request::Budget { expected, job, before } = action {
            ensure!(
                expected == revision,
                "Routing settings changed. Refresh settings before checking the budget."
            );
            return ledger::budget_report(db, job.as_deref(), before, &policy, now);
        }
        if let Request::Preview(query) = action {
            return teams::preview(db, &policy, revision, query, evidence, now);
        }
        if let Request::Save {
            expected,
            policy: next,
        } = action
        {
            ensure!(
                expected == revision,
                "Routing settings changed. Refresh and try again."
            );
            next.validate()?;
            revision += 1;
            policy = next;
            ledger::save(db, revision, &policy)?;
        }
        let mut lanes = Vec::new();
        for lane in LANES {
            let (available, reason, reset) =
                match check(db, &policy, lane, None, evidence, now, false)? {
                    Check::Ready(..) => (true, "Verified", None),
                    Check::Skip(reason, reset) | Check::Cooldown(reason, reset) => {
                        (false, reason, reset)
                    }
                    Check::Stop(reason) => (false, reason, None),
                };
            let mut row = json!(lane);
            if let Some(effort) = astra_effort(lane.id) {
                row["effort"] = json!(match effort {
                    "xhigh" => "Extra high".to_string(),
                    _ => effort[..1].to_uppercase() + &effort[1..],
                });
            }
            row["available"] = json!(available);
            row["reason"] = json!(reason);
            if let Some(t) = reset {
                row["resetAt"] = json!(t)
            }
            lanes.push(row)
        }
        Ok(
            json!({"revision":revision,"policy":policy,"preset":PRESET,"lanes":lanes,"recent":ledger::recent(db)?}),
        )
    })
}

pub(crate) fn reserve(
    db: &Connection,
    job: &Job,
    evidence: &[Evidence],
    now: i64,
) -> Result<Decision> {
    ledger::atomic(db, true, |db| ledger::reserve(db, job, evidence, now))
}
pub(crate) fn settle(
    db: &Connection,
    ticket: &str,
    outcome: Outcome,
    usage: &Usage,
    now: i64,
) -> Result<bool> {
    ledger::atomic(db, true, |db| {
        ledger::settle(db, ticket, outcome, usage, now)
    })
}
