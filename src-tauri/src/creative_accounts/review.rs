//! Quotes are local one-use capabilities. The webview can select a quote,
//! but cannot edit its provider, account, price, text, or voice at submission.
use super::*;
use zeroize::Zeroizing;

pub(super) const CHANGED: &str = "This estimate is no longer current. Check the cost again.";
pub(super) const LIMIT: &str =
    "The estimate exceeds your credit limit. No creation request was sent.";
pub(super) const INVALID: &str = "Review your selection, description and per-request credit limit.";
const UNCERTAIN: &str =
    "Creation was not confirmed. Check the provider account before considering a new request.";
const TTL: Duration = Duration::from_secs(120);

pub(super) struct Proposal {
    ticket: String,
    at: Instant,
    provider: Provider,
    text: Zeroizing<String>,
    voice: Option<(String, String)>,
    maximum: u64,
    amount: u64,
}

impl Proposal {
    pub(super) fn expired(&self) -> bool {
        self.at.elapsed() >= TTL
    }
}

pub(super) fn estimate(
    account: &mut Account,
    request: &Request,
    http: &dyn Http,
    output: &mut Value,
) -> Outcome<&'static str> {
    let maximum = request
        .credits
        .filter(|v| (1..=100_000).contains(v))
        .ok_or(INVALID)?;
    let text = operations::description(request)?;
    if text.contains(account.grant.token()) || !account.grant.can_create() {
        return Err(INVALID);
    }
    let voice = match request.provider {
        Provider::ElevenLabs => {
            let id = request.choice.as_ref().ok_or(INVALID)?;
            let mut choices = account.voices.iter().filter(|(key, _)| key == id);
            let choice = choices.next().ok_or(INVALID)?.clone();
            if choices.next().is_some() {
                return Err(INVALID);
            }
            Some(choice)
        }
        Provider::Meshy if request.choice.is_none() => None,
        _ => return Err(INVALID),
    };
    let verified = account.current().ok_or(UNVERIFIED)?;
    let at = Instant::now();
    let amount = verified.session.estimate(
        http,
        account.grant.token(),
        text,
        voice.as_ref().map(|(key, _)| key.as_str()),
    )?;
    if amount == 0 || amount > maximum {
        return Err(LIMIT);
    }
    let remaining = TTL
        .saturating_sub(at.elapsed())
        .min(verified.remaining())
        .min(account.grant.remaining());
    if remaining < Duration::from_secs(5) {
        return Err(CHANGED);
    }
    let ticket = uuid::Uuid::new_v4().to_string();
    output["estimate"] =
        json!({"credits":amount,"ticket":ticket,"expiresAt":now()+remaining.as_millis() as u64});
    account.pending = Some(Proposal {
        ticket,
        at,
        provider: request.provider,
        text: Zeroizing::new(text.to_owned()),
        voice,
        maximum,
        amount,
    });
    Ok("Estimate ready. Review the details before approving a single request.")
}

pub(super) fn submit(
    account: &mut Account,
    request: &Request,
    http: &dyn Http,
    allowed: &dyn Fn() -> bool,
    approve: &dyn Fn(&str) -> bool,
    output: &mut Value,
) -> Outcome<&'static str> {
    let proposal = account.pending.take().ok_or(CHANGED)?;
    let valid = || {
        proposal.at.elapsed() < TTL
            && account.grant.can_create()
            && account.current().is_some()
            && allowed()
    };
    if request.ticket.as_deref() != Some(&proposal.ticket)
        || request.provider != proposal.provider
        || proposal.amount > proposal.maximum
        || !valid()
    {
        return Err(CHANGED);
    }
    let service = &account.current().ok_or(CHANGED)?.session;
    let voice = proposal.voice.as_ref().map(|(key, _)| key.as_str());
    let token = account.grant.token();
    let cost = service.estimate(http, token, &proposal.text, voice)?;
    if cost != proposal.amount || !valid() {
        return Err(CHANGED);
    }
    let what = match (&proposal.voice, proposal.provider) {
        (Some((_, name)), Provider::ElevenLabs) => {
            format!("one ElevenLabs speech take with {name} using eleven_v4")
        }
        (None, Provider::Meshy) => "one untextured Meshy 3D prototype using meshy-t3".to_owned(),
        _ => return Err(CHANGED),
    };
    let started = Instant::now();
    let review = format!(
        "Create {what} on the connected account?\n\n“{}”\n\nCurrent estimate: {cost} credits. Your per-request limit: {} credits. The app checks the estimate against this limit. The provider sets the final charge. No automatic retry.",
        proposal.text.as_str(),
        proposal.maximum
    );
    if !approve(&review) {
        return Ok("Cancelled. No creation request was sent.");
    }
    if started.elapsed() >= Duration::from_secs(60) || !valid() {
        return Err(CHANGED);
    }
    let receipt = service
        .generate(http, token, &proposal.text, voice)
        .map_err(|reason| match reason {
            mcp::SIGN_IN | mcp::PERMISSION => reason,
            _ => UNCERTAIN,
        })?;
    output["receipt"] = json!(receipt);
    Ok("Request accepted. Check the result in your provider workspace.")
}
