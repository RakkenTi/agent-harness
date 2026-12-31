//! Windows private brief and scoped file requests. The adapter's published-price reservation
//! is a local budget limit only. Never treat it as a remote charge guarantee,
//! prepaid coverage or a subscription allowance.
use super::*;
use crate::direct_api::Quote;

pub(crate) const LANES: [&str; 2] = ["openai-astra", "deepseek-api"];

pub(crate) fn continuation_lane(db: &Connection, selection: &Selection) -> Result<String> {
    selection.require_current(db)?;
    let (_, policy) = ledger::policy(db)?;
    let Some([lane]) = selection.order.as_deref() else {
        anyhow::bail!("Select one signed-in Astra effort explicitly to continue this retained edit.");
    };
    ensure!(astra_effort(lane).is_some() && policy.allow_private.contains(lane),
        "Choose one signed-in Astra effort with private project access. No API or local text route can continue this edit.");
    Ok(lane.clone())
}

pub(crate) fn grant_scope(
    db: &Connection,
    request: &Value,
    offers: &[Evidence],
) -> Result<Option<i64>> {
    let project = request["project"].as_str().unwrap_or_default();
    let current = if project.is_empty() {
        None
    } else {
        db.query_row(
            "SELECT body FROM records WHERE collection='projects' AND id=?",
            [project],
            |r| r.get::<_, Value>(0),
        )
        .optional()?
        .filter(|p| p["trusted"] == true && p["root"].is_string())
        .and_then(|p| p["permission"].as_i64())
    };
    if request["op"] == "save" && !request["policy"]["codeGrants"].is_null() {
        let proposed =
            serde_json::from_value::<Vec<CodeGrant>>(request["policy"]["codeGrants"].clone())?;
        let (_, old) = ledger::policy(db)?;
        for g in proposed.iter().filter(|g| !old.code_grants.contains(g)) {
            ensure!(
                g.project == project
                    && Some(g.permission) == current
                    && offers.iter().any(|e| e.lane == g.lane
                        && e.direct.as_ref().is_some_and(|q| q.model == g.model)),
                "Approve coding in the trusted project with the current API model and permission revision."
            );
        }
    }
    Ok(current)
}

pub(crate) fn offer(id: &str, quote: Quote, at: i64) -> Evidence {
    Evidence {
        lane: id.into(),
        pool: id.into(),
        status: Availability::Ready,
        observed_at: at,
        valid_until: at.saturating_add(60_000),
        // The local receipt cannot establish account entitlement.
        private: true,
        capabilities: vec!["text".into()],
        direct: Some(quote),
        ..Default::default()
    }
}

fn permitted(p: &Policy, lane: &str, q: &Quote) -> bool {
    LANES.contains(&lane)
        && p.direct_models.get(lane) == Some(&q.model)
        && p.allow_private.iter().any(|id| id == lane)
        && p.allow_overage.iter().any(|id| id == lane)
        && (1..=MAX).contains(&q.ceiling_micros)
        && (16..=4096).contains(&q.max_output_tokens)
}

pub(crate) fn code_permission(run: &Value, task: &Value) -> Option<i64> {
    let paths = task["paths"].as_array()?;
    let mut unique = HashSet::new();
    let attempts = if task["status"] == "working" { 1 } else { 0 };
    let ok = task["role"] == "implementer"
        && (1..=3).contains(&paths.len())
        && paths.iter().all(|p| {
            p.as_str().is_some_and(|path| {
                crate::direct_api::can_edit_path(path) && unique.insert(path.to_lowercase())
            })
        })
        && [run, task, &task["request"]].into_iter().all(unlinked)
        && task["worktree"].is_null()
        && task["retryCollection"].is_null()
        && task["merge"].is_null()
        && task["attempts"] == attempts
        && task["dependencies"].as_array().is_some_and(Vec::is_empty)
        && task["outputChecks"].as_array().is_none_or(Vec::is_empty)
        && run["editing"] == true
        && run["options"]["access"] == "write"
        && run["revision"] == 1
        && run["background"] != true
        && run["hubSession"].is_null()
        && run["options"]["hub"].is_null()
        && run["side"].is_null()
        && run["recovery"].is_null()
        && run["reverse"].is_null()
        && run["writerChange"].is_null()
        && !crate::background::limits::proactive(run);
    ok.then(|| run["permission"].as_i64())
        .flatten()
        .filter(|n| *n > 0)
}

pub(crate) fn unlinked(row: &Value) -> bool {
    row["connectorSource"].is_null()
        && ["attachments", "sessionOrigins"]
            .iter()
            .all(|k| row[*k].is_null() || row[*k].as_array().is_some_and(Vec::is_empty))
}

pub(crate) fn bind_scope(offers: &mut [Evidence], run: &Value, task: &Value) {
    let permission = code_permission(run, task);
    for offer in offers.iter_mut().filter(|e| e.direct.is_some()) {
        offer.code_permission = permission;
    }
}

fn compatible(p: &Policy, j: &Job, id: &str, q: &Quote, permission: Option<i64>) -> bool {
    j.private
        && match j.role.as_str() {
            "assistant" | "researcher" => j.capabilities == ["text"],
            "implementer" => {
                j.capabilities == ["tools"]
                    && p.code_grants.iter().any(|g| {
                        g.project == j.project
                            && Some(g.permission) == permission
                            && g.model == q.model
                            && g.lane == id
                    })
            }
            _ => false,
        }
}

pub(super) fn check_quote<'a>(
    db: &Connection,
    p: &Policy,
    lane: &Lane,
    job: Option<&Job>,
    offer: &'a Evidence,
    quote: &Quote,
    at: i64,
    require_prepaid: bool,
) -> Result<Check<'a>> {
    use Check::*;
    if !offer.private || offer.pool != lane.id || !offer.capabilities.iter().any(|c| c == "text") {
        return Ok(Stop("Private text setup unverified"));
    }
    if job.is_some_and(|j| !compatible(p, j, lane.id, quote, offer.code_permission)) {
        return Ok(Skip(
            if job.is_some_and(|j| j.role == "implementer") {
                if offer.code_permission.is_some() {
                    "API coding lacks approval for this project, model or permission revision"
                } else {
                    "API coding requires a fresh, independent assignment of one to three text files"
                }
            } else {
                "Direct API requests require a private text brief or approved scoped edit"
            },
            None,
        ));
    }
    if require_prepaid {
        return Ok(Skip(
            "Prepaid coverage cannot be enforced after subscription exhaustion",
            None,
        ));
    }
    if !permitted(p, lane.id, quote) {
        return Ok(Stop(
            "Prepaid coverage unverified. Direct paid requests require separate approval for this model.",
        ));
    }
    if ledger::overrun(db, lane.id)? {
        return Ok(Stop(
            "A prior request exceeded the local reservation. Review billing.",
        ));
    }
    if !ledger::budget(db, job, p, quote.ceiling_micros, at)? {
        return Ok(Stop(
            "Local reservation exceeds a task, daily or monthly limit",
        ));
    }
    Ok(Ready(offer, quote.ceiling_micros))
}

/// The request's reservation is already counted in each budget. Check the
/// same active ticket and policy again after the native confirmation dialog.
pub(crate) fn recheck(
    db: &Connection,
    j: &Job,
    lane: &str,
    q: &Quote,
    permission: Option<i64>,
    at: i64,
) -> Result<()> {
    let (revision, p) = ledger::policy(db)?;
    ensure!(
        p.enabled
            && j.revision == Some(revision)
            && compatible(&p, j, lane, q, permission)
            && permitted(&p, lane, q)
            && order(db, j)?.iter().any(|id| id == lane),
        "The direct API policy or worker scope changed."
    );
    let mut scope = j.clone();
    if scope.team.is_none() {
        scope.team = p.default_team.clone();
    }
    let tickets: i64 = db.query_row(
        "SELECT count(*) FROM provider_attempts WHERE request=? AND revision=? AND scope=?
         AND lane=? AND pool=? AND status='reserved' AND reserved=? AND cost IS NULL
         AND started<=? AND closed IS NULL",
        params![
            j.id,
            revision,
            serde_json::to_string(&scope)?,
            lane,
            lane,
            q.ceiling_micros,
            at
        ],
        |r| r.get(0),
    )?;
    ensure!(
        tickets == 1 && !ledger::overrun(db, lane)? && ledger::budget(db, Some(j), &p, 0, at)?,
        "The direct API reservation changed. Review provider limits."
    );
    Ok(())
}

pub(crate) fn interrupt(db: &Connection, attempt: &Value, at: i64) -> Result<bool> {
    if !attempt["providerLane"]
        .as_str()
        .is_some_and(|id| LANES.contains(&id))
    {
        return Ok(false);
    }
    let sent = attempt["directSent"].is_i64();
    let ticket = db.query_row(
        "SELECT ticket FROM provider_attempts WHERE request=? AND status='reserved' AND reserved>0",
        [attempt["id"].as_str().context("Missing API attempt")?],
        |r| r.get::<_, String>(0),
    ).optional()?;
    if let Some(ticket) = ticket {
        let usage = Usage {
            cost_micros: (!sent).then_some(0),
            ..Default::default()
        };
        settle(db, &ticket, Outcome::Cancelled, &usage, at)?;
    }
    Ok(sent)
}
