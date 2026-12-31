//! Team presets are routing data only. Project identifiers, capabilities,
//! spending authority and private-work consent stay outside this schema.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Team {
    pub(super) id: String,
    name: String,
    roles: Vec<Role>,
    workers: Vec<Worker>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Role {
    role: String,
    order: Vec<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Worker {
    worker: String,
    order: Vec<String>,
}

pub(super) fn validate(policy: &Policy) -> Result<()> {
    ensure!(
        policy.teams.len() <= 64,
        "At most 64 saved teams are supported."
    );
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for team in &policy.teams {
        ensure!(
            valid(&team.id) && ids.insert(&team.id),
            "Invalid or duplicate team ID."
        );
        ensure!(
            (1..=80).contains(&team.name.chars().count())
                && team.name.trim() == team.name
                && !team.name.chars().any(char::is_control)
                && names.insert(team.name.to_lowercase()),
            "Enter a unique team name of 1 to 80 characters."
        );
        ensure!(
            team.roles.len() <= 128 && team.workers.len() <= 128,
            "Too many team roles or worker overrides."
        );
        let mut roles = HashSet::new();
        for row in &team.roles {
            ensure!(
                valid(&row.role) && roles.insert(&row.role),
                "Invalid or duplicate team role."
            );
            choices(&row.order)?;
        }
        let mut workers = HashSet::new();
        for row in &team.workers {
            ensure!(
                valid(&row.worker) && workers.insert(&row.worker),
                "Invalid or duplicate team worker."
            );
            choices(&row.order)?;
        }
    }
    ensure!(
        policy
            .default_team
            .as_ref()
            .is_none_or(|id| ids.contains(id)),
        "Select an existing default team."
    );
    Ok(())
}

pub(super) struct Route {
    pub source: &'static str,
    pub order: Vec<String>,
}

pub(super) fn resolve(policy: &Policy, j: &Job) -> Result<Route> {
    ensure!(
        [&j.id, &j.job, &j.project, &j.role]
            .into_iter()
            .all(|v| valid(v))
            && j.worker.as_deref().is_none_or(valid)
            && j.slot.is_none_or(|slot| (1..=32).contains(&slot))
            && j.capabilities.len() <= 32
            && j.capabilities.iter().all(|s| valid(s)),
        "Invalid provider request scope."
    );
    let team = j
        .team
        .as_ref()
        .or(policy.default_team.as_ref())
        .map(|id| {
            policy
                .teams
                .iter()
                .find(|t| &t.id == id)
                .context("Selected team no longer exists. Refresh routing settings.")
        })
        .transpose()?;
    if let Some(order) = &j.order {
        choices(order)?;
        return Ok(Route {
            source: "worker",
            order: order.clone(),
        });
    }
    if let Some(team) = team {
        // Worker UUIDs can rotate on retry. Stable slots still match across
        // requests, with numeric shorthand limited to the primary workers.
        let find = |key: &str| team.workers.iter().find(|row| row.worker == key);
        if let Some(row) = j.worker.as_deref().and_then(find).or_else(|| {
            let slot = j.slot?;
            find(&format!("{}-{slot}", j.role)).or_else(|| match j.role.as_str() {
                "assistant" | "implementer" | "researcher" => find(&slot.to_string()),
                _ => None,
            })
        }) {
            return Ok(Route {
                source: "team-worker",
                order: row.order.clone(),
            });
        }
        if let Some(row) = team.roles.iter().find(|row| row.role == j.role) {
            return Ok(Route {
                source: "team-role",
                order: row.order.clone(),
            });
        }
    }
    let rule = policy
        .overrides
        .iter()
        .filter(|o| {
            o.project.as_ref().is_none_or(|p| p == &j.project)
                && o.role.as_ref().is_none_or(|r| r == &j.role)
        })
        .max_by_key(|o| 2 * u8::from(o.project.is_some()) + u8::from(o.role.is_some()));
    Ok(match rule {
        Some(o) => Route {
            source: "rule",
            order: o.order.clone(),
        },
        None => Route {
            source: "default",
            order: policy.order.clone(),
        },
    })
}

// Remember a successful fallback only within the same worker and team.
// Retries use the first observed lane of their own request so another
// worker finishing mid-request cannot reorder the remaining candidates.
pub(super) fn effective(
    db: &Connection,
    policy: &Policy,
    revision: i64,
    j: &Job,
    first: Option<String>,
) -> Result<Route> {
    let mut route = resolve(policy, j)?;
    if !policy.prefer_primary && revision > 0 {
        let sticky = match first {
            Some(lane) => Some(lane),
            None => db
                .query_row(
                    "SELECT lane FROM provider_attempts
               WHERE project=?1 AND role=?2 AND revision=?3 AND status='success'
               AND json_extract(scope,'$.worker') IS ?4 AND json_extract(scope,'$.team') IS ?5
               AND json_extract(scope,'$.order') IS ?6 AND json_extract(scope,'$.private')=?7
               AND json_extract(scope,'$.capabilities')=?8
               AND json_extract(scope,'$.slot') IS ?9
               ORDER BY closed DESC,seq DESC LIMIT 1",
                    params![
                        j.project,
                        j.role,
                        revision,
                        j.worker,
                        j.team,
                        j.order.as_ref().map(serde_json::to_string).transpose()?,
                        j.private,
                        serde_json::to_string(&j.capabilities)?,
                        j.slot
                    ],
                    |r| r.get::<_, String>(0),
                )
                .optional()?,
        };
        if let Some(id) = sticky
            && let Some(index) = route.order.iter().position(|v| v == &id)
        {
            route.order[..=index].rotate_right(1);
        }
    }
    Ok(route)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preview {
    expected: i64,
    project: String,
    role: String,
    worker: Option<String>,
    slot: Option<u8>,
    team: Option<String>,
    order: Option<Vec<String>>,
    job: Option<String>,
    private: Option<bool>,
    #[serde(default)]
    capabilities: Vec<String>,
}

pub(super) fn preview(
    db: &Connection,
    policy: &Policy,
    revision: i64,
    query: Preview,
    offers: &[Evidence],
    now: i64,
) -> Result<Value> {
    ensure!(
        query.expected == revision,
        "Routing settings changed. Refresh and try again."
    );
    let j = Job {
        id: "preview".into(),
        job: query.job.unwrap_or_else(|| Uuid::new_v4().to_string()),
        project: query.project,
        role: query.role,
        worker: query.worker,
        slot: query.slot,
        team: query.team.or_else(|| policy.default_team.clone()),
        order: query.order,
        revision: Some(revision),
        private: query.private.unwrap_or(true),
        capabilities: query.capabilities,
    };
    let route = effective(db, policy, revision, &j, None)?;
    let mut result = json!({"revision":revision,"enabled":policy.enabled,"source":route.source,"order":route.order});
    if let Some(team) = &j.team {
        result["team"] = json!(team);
    }
    let mut checks = Vec::new();
    let mut reason = "No eligible provider remains. Work paused.";
    let mut chain = Chain::default();
    for id in &route.order {
        let (status, why) = match chain.next(db, policy, registered(id)?, &j, offers, now)? {
            Check::Ready(..) => ("ready", "Verified"),
            Check::Skip(why, _) | Check::Cooldown(why, _) => ("skipped", why),
            Check::Stop(why) => ("paused", why),
        };
        let detail = json!({"lane":id,"status":status,"reason":why});
        #[cfg(windows)]
        let detail = if let Some(quote) = offers.iter().find(|e| e.lane == *id).and_then(|e| e.direct.as_ref()) {
            let mut detail = detail;
            detail["localReservationMicros"] = json!(quote.ceiling_micros);
            detail["model"] = json!(quote.model);
            if status == "ready" {
                detail["reason"] = json!("Local reservation eligible. Confirm the outgoing brief and check account access at launch.");
            }
            detail
        } else { detail };
        checks.push(detail);
        reason = why;
        if status == "ready" && policy.enabled {
            result["lane"] = json!(id);
        }
        if status != "skipped" {
            break;
        }
    }
    result["reason"] = json!(if policy.enabled {
        reason
    } else {
        "Routing is disabled."
    });
    result["checks"] = json!(checks);
    Ok(result)
}
