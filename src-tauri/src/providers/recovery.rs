//! A held task stays in the graph. The clock only schedules a metadata
//! check. A new reservation and every existing host gate still apply.
use super::*;

pub(crate) fn local_first(db: &Connection, j: &Job) -> Result<bool> {
    local_route(db,j,false)
}

/// Only the signed-in Astra lanes share a confirmed Codex allowance hold.
/// A different provider in front of local must be evaluated on its own terms.
pub(crate) fn local_route(db:&Connection, j:&Job, exhausted:bool) -> Result<bool> {
    let (_, p) = ledger::policy(db)?;
    for id in order(db,j)? {
        if id=="local-gguf" {
            return Ok(p.allow_private.contains(&id));
        }
        if !exhausted || (id!="native" && astra_effort(&id).is_none()) {
            return Ok(false);
        }
    }
    Ok(false)
}

pub(crate) fn automatic(db: &Connection, kind: &str) -> Result<bool> {
    let (_, policy) = ledger::policy(db)?;
    Ok(match kind {
        "subscription" => policy.resume_allowance,
        "credits" => policy.resume_credits,
        _ => false,
    })
}

// Preserve the source of funding. A refill of a different account is not
// evidence about the account that ran out.
pub(crate) fn wait_for(
    db: &Connection,
    request: &str,
    offers: &[Evidence],
    at: i64,
) -> Result<Option<Value>> {
    if !ledger::configured(db)? {
        return Ok(None);
    }
    let mut statement = db.prepare(
        "SELECT lane,status,reason,reset FROM provider_attempts WHERE request=? ORDER BY seq",
    )?;
    let mut rows = statement.query([request])?;
    let mut waiting = None;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let lane = registered(&id)?;
        let state: String = row.get(1)?;
        let reason: Option<String> = row.get(2)?;
        let why = reason.as_deref().unwrap_or_default();
        let reset: Option<i64> = row.get(3)?;
        let depleted =
            state == "exhausted" || state == "cooldown" && why == "Confirmed quota exhaustion"
            || state == "skipped" && why == "Waiting for confirmed capacity";
        let prepaid = matches!(lane.billing, "credits" | "balance");
        if state == "paused" && why != "Insufficient verified credits after reservations" {
            return Ok(None);
        }
        if !(depleted || prepaid && why == "Insufficient verified credits after reservations") {
            continue;
        }
        let Some(e) = offers.iter().find(|e| e.lane == id) else {
            continue;
        };
        let kind = if prepaid { "credits" } else { "subscription" };
        if prepaid && (!valid(&e.pool) || !e.coverage_enforced || e.balance_micros.is_none()) {
            continue;
        }
        if lane.billing == "local" {
            continue;
        }
        let auto = automatic(db, kind)?;
        let pending = json!({"kind":kind,"automatic":auto,"lane":id,"since":at,"pool":e.pool,
            "balance":e.balance_micros,"resetAt":reset.filter(|t| *t>at)});
        if waiting.is_none()
            || auto
                && waiting
                    .as_ref()
                    .is_some_and(|p: &Value| p["automatic"] == false)
        {
            waiting = Some(pending);
        }
    }
    Ok(waiting)
}

pub(crate) fn verified(
    db: &Connection,
    wait: &Value,
    job: Option<&Job>,
    offers: &[Evidence],
    now: i64,
) -> Result<bool> {
    let Some(kind) = wait["kind"].as_str() else {
        return Ok(false);
    };
    let Some(since) = wait["since"].as_i64() else {
        return Ok(false);
    };
    let Some(id) = wait["lane"].as_str() else {
        return Ok(false);
    };
    let reset = wait["resetAt"].as_i64().unwrap_or_default();
    if now < reset || wait["manual"] != true && !automatic(db, kind)? {
        return Ok(false);
    }
    let (revision, p) = ledger::policy(db)?;
    if let Some(j) = job
        && (j.revision != Some(revision)
            || !p.enabled
            || !order(db, j)?.iter().any(|lane| lane == id))
    {
        return Ok(false);
    }
    let lane = registered(id)?;
    let prepaid = kind == "credits";
    let Check::Ready(e, limit) = check(db, &p, lane, job, offers, now, prepaid)? else {
        return Ok(false);
    };
    // Dispatch may reuse the precise sample that authorized the lease, but
    // a late response must never move coverage back to an older observation.
    if e.observed_at <= since || e.observed_at < reset
        || wait["lastProbe"].as_i64().is_some_and(|seen| e.observed_at < seen)
    {
        return Ok(false);
    }
    if prepaid {
        return Ok(matches!(lane.billing, "credits" | "balance")
            && job.is_some()
            && wait["pool"] == e.pool
            && e.balance_micros
                .zip(wait["balance"].as_i64())
                .is_some_and(|(new, old)| new > old));
    }
    Ok(kind == "subscription" && lane.billing == "subscription" && limit == 0)
}
