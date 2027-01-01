//! Account operations used only by the trusted Settings window.
use super::*;

// Suno's published estimate for standard text-only creation, two songs.
// https://help.suno.com/en/articles/13924481 . Extra media and model overrides
// are unsupported. This estimate is not a provider-enforced price ceiling.
pub(super) const ESTIMATE: u64 = 10;
const REVIEW: &str = "Check the current credit balance and review this request again.";
const ACCESS: &str = "The connected service has not verified this action.";
const PLAIN: &str = "Use a plain, single-line description of up to 500 characters.";
const CONFIRMATION: &str =
    "Suno did not confirm creation. Check your library and balance before making another request.";

pub(super) fn approve(review: &str) -> bool {
    rfd::MessageDialog::new()
        .set_title("Approve one creation request?")
        .set_description(review)
        .set_buttons(rfd::MessageButtons::YesNo)
        .set_level(rfd::MessageLevel::Warning)
        .show()
        == rfd::MessageDialogResult::Yes
}

pub(super) fn verify(p: Provider, account: &mut Account, http: &dyn Http) -> Outcome<&'static str> {
    account.invalidate();
    if account.grant.expired() {
        return Err(CLOSED);
    }
    let session = mcp::connect(http, p, account.grant.token())?;
    let available = session.capabilities();
    account.verified = Some(Verified::new(session));
    if available.tools.is_empty() {
        Ok("Signed in. This service did not advertise a compatible account operation.")
    } else if p == Provider::Suno
        && account.grant.can_create()
        && !(available.balance && available.library && available.create)
    {
        Ok("Signed in. Creation requires compatible balance, library and generation tools.")
    } else {
        Ok("Access verified. Review the available actions below.")
    }
}

pub(super) fn description(request: &Request) -> Outcome<&str> {
    let text = request.description.as_deref().unwrap_or_default().trim();
    if text.is_empty() || text.chars().count()>500 || text.chars().any(|c|c.is_control()
        || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')){
        return Err(PLAIN);
    }
    Ok(text)
}

fn create(
    account: &mut Account,
    request: &Request,
    http: &dyn Http,
    allowed: &dyn Fn() -> bool,
    approve: &dyn Fn(&str) -> bool,
) -> Outcome<Vec<mcp::Song>> {
    // A quote is consumed even on cancel, insufficient funds or an uncertain
    // result. Another submission requires another read and explicit decision.
    let (at, before) = account.quote.take().ok_or(REVIEW)?;
    if request.provider != Provider::Suno
        || request.credits != Some(ESTIMATE)
        || at.elapsed() >= FRESH
        || before < ESTIMATE
        || !account.capabilities().is_some_and(|c| c.create)
    {
        return Err(REVIEW);
    }
    let text = description(request)?;
    let instrumental = request.instrumental.ok_or(REVIEW)?;
    let service = &account.current().ok_or(UNVERIFIED)?.session;
    let token = account.grant.token();
    if text.contains(token) || !allowed() {
        return Err(PAUSED);
    }
    let fresh = service.balance(http, token)?;
    if fresh.remaining != Some(before)
        || fresh.unit != "song credits"
        || !allowed()
        || account.current().is_none()
        || at.elapsed() >= FRESH
    {
        return Err(REVIEW);
    }
    let mode = if instrumental {
        "Instrumental"
    } else {
        "With vocals"
    };
    let review = format!(
        "Send this description to the connected Suno account once to create two original songs?\n\n{mode}\n“{text}”\n\nEstimated cost for the pair: {ESTIMATE} credits. Current balance: {before}. Suno determines the final charge. Approve only if you accept this cost. No automatic retry."
    );
    let started = Instant::now();
    if !approve(&review) {
        return Ok(vec![]);
    }
    if started.elapsed() >= Duration::from_secs(60)
        || at.elapsed() >= FRESH
        || !allowed()
        || account.current().is_none()
        || !account.grant.can_create()
    {
        return Err(REVIEW);
    }
    service.create(http, token, text, instrumental)
}

pub(super) fn run(
    request: &Request,
    account: &mut Account,
    http: &dyn Http,
    allowed: &dyn Fn() -> bool,
    preview: &Open<'_>,
    approve: &dyn Fn(&str) -> bool,
    output: &mut Value,
) -> Outcome<&'static str> {
    use Action::*;
    if !allowed() {
        return Err(PAUSED);
    }
    if request.action == Verify {
        return verify(request.provider, account, http);
    }
    let Some(caps) = account.capabilities() else {
        account.invalidate();
        return Err(UNVERIFIED);
    };
    if request.action == Balance {
        account.quote = None
    }
    if request.action != Generate {
        account.pending = None
    }
    let result: Outcome<&'static str> = (|| match request.action {
        Balance if caps.balance => {
            let balance = account
                .current()
                .ok_or(UNVERIFIED)?
                .session
                .balance(http, account.grant.token())?;
            let usable = balance.remaining.is_some();
            if caps.create
                && balance.unit == "song credits"
                && let Some(n) = balance.remaining
            {
                account.quote = Some((Instant::now(), n));
            }
            output["balance"] = json!(balance);
            Ok(if usable {
                "Credit balance checked."
            } else {
                "The provider did not return a recognized balance."
            })
        }
        Library if caps.library => {
            let songs = account
                .current()
                .ok_or(UNVERIFIED)?
                .session
                .library(http, account.grant.token())?;
            account.previews = songs.iter().map(|song| song.id.clone()).collect();
            output["songs"] = json!(songs);
            Ok("Showing your latest available songs.")
        }
        Items if caps.items => {
            let mut items = account
                .current()
                .ok_or(UNVERIFIED)?
                .session
                .items(http, account.grant.token())?;
            if !caps.generate {
                for item in &mut items {
                    item.choice = None;
                }
            }
            account.voices = items
                .iter()
                .filter_map(|item| {
                    item.choice
                        .as_ref()
                        .map(|voice| (voice.clone(), item.label.clone()))
                })
                .collect();
            output["items"] = json!(items);
            Ok("Account list checked.")
        }
        Preview if caps.library => {
            let id = request.id.as_deref().ok_or(ACCESS)?;
            if !account.previews.iter().any(|s| s == id) {
                return Err(ACCESS);
            }
            preview(id)?;
            Ok("Sent the song page to your browser.")
        }
        Estimate if caps.generate => review::estimate(account, request, http, output),
        Generate if caps.generate => {
            review::submit(account, request, http, allowed, approve, output)
        }
        Create if caps.create => {
            let songs = create(account, request, http, allowed, approve)?;
            if songs.is_empty() {
                return Ok("Cancelled. No creation request was sent.");
            }
            account.previews = songs.iter().map(|song| song.id.clone()).collect();
            output["songs"] = json!(songs);
            Ok("Suno accepted one request. Check the library for both songs when ready.")
        }
        _ => Err(ACCESS),
    })();
    if let Err(reason) = result {
        if !matches!(
            reason,
            ACCESS | REVIEW | PAUSED | PLAIN | review::CHANGED | review::LIMIT | review::INVALID
        ) {
            account.invalidate();
        }
        if request.action == Create
            && !matches!(
                reason,
                ACCESS | REVIEW | PAUSED | PLAIN | mcp::PERMISSION | mcp::SIGN_IN
            )
        {
            return Err(CONFIRMATION);
        }
    }
    result
}
