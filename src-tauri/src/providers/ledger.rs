use super::*;

// A host may already hold its job transaction. Nest a savepoint so even a
// handled accounting error cannot partially commit a decision or adjustment.
pub(super) fn atomic<T>(
    db: &Connection,
    write: bool,
    f: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    if db.is_autocommit() {
        let behavior = if write {
            TransactionBehavior::Immediate
        } else {
            TransactionBehavior::Deferred
        };
        let tx = Transaction::new_unchecked(db, behavior)?;
        let value = f(&tx)?;
        tx.commit()?;
        Ok(value)
    } else {
        db.execute_batch("SAVEPOINT provider_route")?;
        let result = f(db);
        if result.is_err() {
            db.execute_batch("ROLLBACK TO provider_route")?;
        }
        db.execute_batch("RELEASE provider_route")?;
        result
    }
}

pub(super) fn configured(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='provider_policy')",
        [],
        |r| r.get(0),
    )?)
}
pub(super) fn policy(db: &Connection) -> Result<(i64, Policy)> {
    if !configured(db)? {
        return Ok((0, Policy::default()));
    }
    let (revision, raw): (i64, String) = db.query_row(
        "SELECT revision,body FROM provider_policy WHERE id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let policy: Policy = serde_json::from_str(&raw)?;
    policy.validate()?;
    Ok((revision, policy))
}

pub(super) fn save(db: &Connection, revision: i64, policy: &Policy) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS provider_policy(id INTEGER PRIMARY KEY CHECK(id=1),revision INTEGER NOT NULL,body TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS provider_attempts(
            seq INTEGER PRIMARY KEY,ticket TEXT NOT NULL UNIQUE,request TEXT NOT NULL,job TEXT NOT NULL,
            project TEXT NOT NULL,role TEXT NOT NULL,scope TEXT NOT NULL,revision INTEGER NOT NULL,
            lane TEXT NOT NULL,pool TEXT NOT NULL,status TEXT NOT NULL,reason TEXT,
            started INTEGER NOT NULL,closed INTEGER,reset INTEGER,
            reserved INTEGER NOT NULL CHECK(reserved>=0),cost INTEGER,input_tokens INTEGER,output_tokens INTEGER);
        CREATE INDEX IF NOT EXISTS provider_request ON provider_attempts(request,seq);
        CREATE INDEX IF NOT EXISTS provider_pool ON provider_attempts(pool,closed);
        CREATE INDEX IF NOT EXISTS provider_scope ON provider_attempts(project,role,revision,status,seq);
        CREATE INDEX IF NOT EXISTS provider_lane ON provider_attempts(lane,status,closed);
        CREATE INDEX IF NOT EXISTS provider_recent ON provider_attempts(coalesce(closed,started),seq);")?;
    db.execute("INSERT INTO provider_policy VALUES (1,?,?) ON CONFLICT(id) DO UPDATE SET revision=excluded.revision,body=excluded.body",
        params![revision,serde_json::to_string(policy)?])?;
    Ok(())
}

pub(super) fn recent(db: &Connection) -> Result<Vec<Value>> {
    if !configured(db)? {
        return Ok(vec![]);
    }
    let mut stmt=db.prepare("SELECT json_object('at',coalesce(closed,started),'lane',lane,'status',status,
        'project',project,'role',role,'job',job,'request',request,'reservedMicros',reserved,
        'worker',json_extract(scope,'$.worker'),'slot',json_extract(scope,'$.slot'),
        'team',json_extract(scope,'$.team'),'revision',revision,
        'costMicros',cost,'inputTokens',input_tokens,'outputTokens',output_tokens,'reason',reason,
        'resetAt',reset) FROM provider_attempts ORDER BY coalesce(closed,started) DESC,seq DESC LIMIT 50")?;
    #[allow(unused_mut)]
    let mut recent = stmt
        .query_map([], |r| r.get::<_, Value>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    #[cfg(windows)]
    if db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='records')",
        [], |row| row.get::<_, bool>(0))? {
        // Late native receipts can arrive after provider settlement. Look up
        // only the final selected lane, never copy usage to skipped fallbacks.
        let mut read = db.prepare_cached(
            "SELECT json_extract(body,'$.usage'),json_extract(body,'$.usageStatus')
             FROM records WHERE collection='attempts' AND id=?1 AND project=?2
               AND json_extract(body,'$.project')=?2 AND json_extract(body,'$.run')=?3
               AND json_extract(body,'$.providerLane')=?4 AND json_extract(body,'$.role')=?5
               AND json_extract(body,'$.worker') IS ?6
               AND json_extract(body,'$.status')<>'working' AND json_type(body,'$.usage')='object'"
        )?;
        for row in &mut recent {
            if !matches!(row["status"].as_str(), Some("success" | "failed" | "network" | "cancelled" | "overrun")) {
                continue;
            }
            if let Some((usage, status)) = read.query_row(
                params![row["request"].as_str(),row["project"].as_str(),row["job"].as_str(),
                        row["lane"].as_str(),row["role"].as_str(),row["worker"].as_str()],
                |r| Ok((r.get::<_, Value>(0)?,r.get::<_, Option<String>>(1)?))
            ).optional()? {
                attach_usage(row, &usage, status.as_deref());
            }
        }
    }
    Ok(recent)
}

#[cfg(windows)]
fn attach_usage(row: &mut Value, usage: &Value, status: Option<&str>) {
    let count = |field: &str| usage[field].as_i64().filter(|v| (0..=MAX).contains(v));
    if !matches!(status, Some("complete" | "partial")) {
        return;
    }
    let Some((input, output)) = count("input_tokens").zip(count("output_tokens")) else {
        return;
    };
    if count("total_tokens") != Some(input + output)
        || row["inputTokens"].as_i64().is_some_and(|v| v > input)
        || row["outputTokens"].as_i64().is_some_and(|v| v > output)
    {
        return;
    }
    row["inputTokens"] = json!(input);
    row["outputTokens"] = json!(output);
    row["cachedInputTokens"] = json!(count("cached_input_tokens").filter(|v| *v <= input));
    row["reasoningOutputTokens"] = json!(count("reasoning_output_tokens").filter(|v| *v <= output));
}

// A failed login or missing balance is not a fresh quota signal. Demand a
// new observation after a hold; never infer available funds from elapsed time.
pub(super) fn hold(db: &Connection, e: &Evidence, now: i64) -> Result<Option<(&'static str, Option<i64>)>> {
    if !configured(db)? {
        return Ok(None);
    }
    // The configured selector and explicit Astra efforts draw from one
    // allowance. A missing model, in contrast, is specific to one selector.
    let aliases = if e.lane == "native" || astra_effort(&e.lane).is_some() {
        astra_lanes().map(|(id, _)| id).chain(["native"]).collect::<Vec<_>>()
    } else {
        vec![e.lane.as_str()]
    };
    let mut rows = db.prepare_cached(
        "SELECT status='exhausted' OR (status='cooldown' AND reason='Confirmed quota exhaustion') AS depleted,
                max(closed),max(reset)
         FROM provider_attempts WHERE lane IN (SELECT value FROM json_each(?1))
         AND status IN ('cooldown','exhausted','unavailable')
         AND (lane=?2 OR status='exhausted' OR reason='Confirmed quota exhaustion')
         GROUP BY depleted ORDER BY depleted DESC",
    )?;
    let mut holds = rows.query(params![serde_json::to_string(&aliases)?, e.lane])?;
    while let Some(row) = holds.next()? {
        let ended: i64 = row.get(1)?;
        let until: Option<i64> = row.get(2)?;
        if e.observed_at <= ended || until.is_some_and(|reset| now < reset || e.observed_at < reset) {
            let reason = if row.get::<_, bool>(0)? {
                "Waiting for confirmed capacity"
            } else {
                "Waiting for provider availability"
            };
            return Ok(Some((reason, until)));
        }
    }
    Ok(None)
}

pub(super) fn overrun(db: &Connection, lane: &str) -> Result<bool> {
    if !configured(db)? {
        return Ok(false);
    }
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM provider_attempts WHERE lane=? AND status='overrun')",
        [lane],
        |r| r.get(0),
    )?)
}

// A provider balance already reflects earlier charges. Deduct in-flight
// reservations and all spending since the observation, across model aliases.
pub(super) fn pool(db: &Connection, e: &Evidence) -> Result<i64> {
    if !configured(db)? {
        return Ok(0);
    }
    Ok(db.query_row(
        "SELECT coalesce(sum(coalesce(cost,reserved)),0) FROM provider_attempts
        WHERE pool=? AND (cost IS NULL OR closed>=?)",
        params![e.pool, e.observed_at],
        |r| r.get(0),
    )?)
}

pub(super) fn budget(
    db: &Connection,
    job: Option<&Job>,
    policy: &Policy,
    limit: i64,
    now: i64,
) -> Result<bool> {
    if [policy.job_micros, policy.day_micros, policy.month_micros]
        .iter()
        .any(|cap| *cap < limit)
    {
        return Ok(false);
    }
    if !configured(db)? {
        return Ok(true);
    }
    let (per_job, day, month) = committed(db, job.map(|j| j.job.as_str()), now)?;
    Ok(per_job <= policy.job_micros - limit
        && day <= policy.day_micros - limit
        && month <= policy.month_micros - limit)
}

// The operator's report and the reservation gate share the exact same totals.
fn committed(db: &Connection, job: Option<&str>, now: i64) -> Result<(i64, i64, i64)> {
    // Unresolved calls remain reserved across UTC boundaries and restarts.
    // Known charges count in the period in which they settle.
    Ok(db.query_row(
        "SELECT coalesce(sum(coalesce(cost,reserved)) FILTER (WHERE job=?1),0),
          coalesce(sum(coalesce(cost,reserved)) FILTER (WHERE cost IS NULL OR closed>=unixepoch(?2/1000,'unixepoch','start of day')*1000),0),
          coalesce(sum(coalesce(cost,reserved)) FILTER (WHERE cost IS NULL OR closed>=unixepoch(?2/1000,'unixepoch','start of month')*1000),0)
         FROM provider_attempts WHERE reserved>0 OR cost>0",params![job,now],
         |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?)
}

pub(super) fn budget_report(
    db: &Connection,
    job: Option<&str>,
    before: Option<i64>,
    p: &Policy,
    now: i64,
) -> Result<Value> {
    ensure!(
        (1..=253402300799999).contains(&now),
        "Invalid budget observation time."
    );
    ensure!(
        before.is_none_or(|n| (1..=MAX).contains(&n)),
        "Invalid reservation cursor."
    );
    let active = configured(db)?;
    if let Some(id) = job {
        ensure!(
            active && !id.is_empty() && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM provider_attempts WHERE job=?1 AND cost IS NULL AND reserved>0)
                 OR EXISTS(SELECT 1 FROM (SELECT job FROM provider_attempts
                    ORDER BY coalesce(closed,started) DESC,seq DESC LIMIT 50) WHERE job=?1)",
                [id], |r| r.get::<_, bool>(0)
            )?,
            "Choose a recent task or one with a current reservation."
        );
    }
    let mut totals = (0, 0, 0);
    let mut held: (i64, i64, i64) = (0, 0, 0);
    let mut holds = Vec::new();
    let mut older = None;
    if active {
        totals = committed(db, job, now)?;
        // A closed request without a receipt still consumes its bound.
        held = db.query_row(
            "SELECT coalesce(sum(reserved) FILTER (WHERE job=?1),0),
                    coalesce(sum(reserved) FILTER (WHERE closed IS NULL),0),
                    coalesce(sum(reserved) FILTER (WHERE closed IS NOT NULL),0)
             FROM provider_attempts WHERE cost IS NULL AND reserved>0",
            [job],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        // Keep the same snapshot as the totals. Page by immutable sequence so
        // newer requests and settlements can't shift a hold onto two pages.
        const PAGE: usize = 10;
        let mut stmt = db.prepare(
            "SELECT seq,json_object('job',job,'project',project,'role',role,'lane',lane,
                'worker',json_extract(scope,'$.worker'),'started',started,'closed',closed,
                'reservedMicros',reserved,'status',status,'revision',revision)
             FROM provider_attempts WHERE cost IS NULL AND reserved>0
                AND (?1 IS NULL OR job=?1) AND seq<=?2 ORDER BY seq DESC LIMIT ?3"
        )?;
        let mut rows = stmt.query(params![job, before.map_or(i64::MAX, |n| n - 1), PAGE + 1])?;
        let mut last = None;
        while let Some(row) = rows.next()? {
            if holds.len() == PAGE {
                older = last;
                break;
            }
            let seq = row.get::<_, i64>(0)?;
            ensure!((1..=MAX).contains(&seq), "Reservation cursor exceeds the display range.");
            last = Some(seq);
            holds.push(row.get::<_, Value>(1)?);
        }
    }
    let (task, day, month) = totals;
    let (task_held, open, unresolved) = held;
    ensure!(
        [task, day, month].iter().all(|v| (0..=MAX).contains(v)),
        "Budget totals exceed the precise display range."
    );
    let period = |used: i64, reserved: i64, cap: i64| {
        json!({
            "capMicros": cap, "heldMicros": reserved, "recordedMicros": used - reserved,
            "remainingMicros": (cap - used).max(0), "overMicros": (used - cap).max(0)
        })
    };
    Ok(json!({
        "at":now, "openMicros":open, "unresolvedMicros":unresolved,
        "holds":holds, "older":older,
        "task":job.map(|_| period(task,task_held,p.job_micros)),
        "day":period(day,open + unresolved,p.day_micros),
        "month":period(month,open + unresolved,p.month_micros)
    }))
}

pub(super) fn reserve(db: &Connection, j: &Job, offers: &[Evidence], now: i64) -> Result<Decision> {
    let (revision, p) = policy(db)?;
    if j.revision.is_some_and(|expected| expected != revision) {
        return Ok(Decision::Paused(
            "Routing settings changed. Review the new routing policy.".into(),
        ));
    }
    if !p.enabled && (j.team.is_some() || j.order.is_some()) {
        return Ok(Decision::Paused(
            "Routing is disabled. Requested worker settings cannot be applied.".into(),
        ));
    }
    if revision == 0
        || (!p.enabled
            && !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM provider_attempts WHERE request=?)",
                [&j.id],
                |r| r.get::<_, bool>(0),
            )?)
    {
        return Ok(Decision::Disabled);
    }
    ensure!(
        (1..=253402300799999).contains(&now),
        "Invalid provider request time."
    );
    let mut selected = j.clone();
    if selected.team.is_none() {
        selected.team = p.default_team.clone();
    }
    let j = &selected;
    let scope = serde_json::to_string(j)?;
    let mut seen = HashSet::new();
    let mut stmt = db.prepare(
        "SELECT revision,scope,lane,status,reason FROM provider_attempts WHERE request=? ORDER BY seq",
    )?;
    let mut rows = stmt.query([&j.id])?;
    let mut last = None;
    let mut first = None;
    let mut chain = Chain::default();
    while let Some(row) = rows.next()? {
        if row.get::<_, i64>(0)? != revision || row.get::<_, String>(1)? != scope {
            return Ok(Decision::Paused(
                "The request scope or routing policy changed.".into(),
            ));
        }
        let lane = row.get::<_, String>(2)?;
        if first.is_none() {
            first = Some(lane.clone());
        }
        chain.previous(
            registered(&lane)?,
            &row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?.as_deref(),
        );
        seen.insert(lane);
        last = Some(row.get::<_, String>(3)?);
    }
    if let Some(state) = last
        && !matches!(state.as_str(), "exhausted" | "unavailable")
    {
        return Ok(Decision::Paused(
            "This request is already reserved or finished.".into(),
        ));
    }
    if !p.enabled {
        return Ok(Decision::Disabled);
    }
    let lanes = teams::effective(db, &p, revision, j, first)?.order;
    let mut reason = "No eligible provider remains. Work paused.";
    for id in lanes {
        if seen.len() >= MAX_ATTEMPTS || !seen.insert(id.clone()) {
            continue;
        }
        let result = chain.next(db, &p, registered(&id)?, j, offers, now)?;
        let ticket = Uuid::new_v4().to_string();
        let (status, pool, limit, reset, why) = match result {
            Check::Ready(e, limit) => (
                "reserved",
                if limit == 0 { "" } else { e.pool.as_str() },
                limit,
                None,
                None,
            ),
            Check::Skip(why, reset) => ("skipped", "", 0, reset, Some(why)),
            Check::Cooldown(why, reset) => ("cooldown", "", 0, reset, Some(why)),
            Check::Stop(why) => ("paused", "", 0, None, Some(why)),
        };
        db.execute("INSERT INTO provider_attempts(ticket,request,job,project,role,scope,revision,lane,pool,status,started,closed,reset,reserved,cost,reason)
           VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
           params![ticket,j.id,j.job,j.project,j.role,scope,revision,id,pool,status,now,why.map(|_|now),reset,limit,why.map(|_|0),why])?;
        if let Some(why) = why {
            reason = why;
            if status == "paused" {
                break;
            }
        } else {
            return Ok(Decision::Reserved {
                ticket,
                lane: id,
                ceiling_micros: limit,
            });
        }
    }
    Ok(Decision::Paused(reason.to_owned()))
}

pub(super) fn settle(
    db: &Connection,
    ticket: &str,
    outcome: Outcome,
    usage: &Usage,
    now: i64,
) -> Result<bool> {
    ensure!(
        [usage.cost_micros, usage.input_tokens, usage.output_tokens]
            .into_iter()
            .flatten()
            .all(|v| (0..=MAX).contains(&v)),
        "Invalid provider accounting values."
    );
    let (started, limit, revision, scope, status): (i64, i64, i64, String, String) = db.query_row(
        "SELECT started,reserved,revision,scope,status FROM provider_attempts WHERE ticket=?",
        [ticket],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    ensure!(
        status == "reserved" && now >= started,
        "Stale provider ticket or time."
    );
    let reason = match outcome {
        #[cfg(windows)]
        Outcome::Refused(refusal) => Some(refusal.reason()),
        Outcome::Network => Some("Transport failed. Verify delivery and cost before retrying."),
        _ => None,
    };
    let (mut state, reset) = match outcome {
        Outcome::Success => ("success", None),
        Outcome::Exhausted { reset_at } => ("exhausted", reset_at),
        Outcome::Unavailable => ("unavailable", None),
        Outcome::Network => ("network", None),
        #[cfg(windows)]
        Outcome::Refused(_) => ("failed", None),
        Outcome::Failed => ("failed", None),
        Outcome::Cancelled => ("cancelled", None),
    };
    // Preserve the actual amount on a broken adapter guarantee, never clamp
    // the receipt to its reservation or permit fallback on that failure.
    if usage.cost_micros.is_some_and(|cost| cost > limit) {
        state = "overrun";
    }
    ensure!(db.execute("UPDATE provider_attempts SET status=?,closed=?,cost=?,input_tokens=?,output_tokens=?,reset=?,reason=coalesce(?,reason) WHERE ticket=? AND status='reserved'",
        params![state,now,usage.cost_micros,usage.input_tokens,usage.output_tokens,reset,reason,ticket])?==1,
        "Provider reservation changed.");
    if !matches!(state, "exhausted" | "unavailable") {
        return Ok(false);
    }
    let (current, policy) = policy(db)?;
    if !policy.enabled || current != revision {
        return Ok(false);
    }
    let j: Job = serde_json::from_str(&scope)?;
    let count: usize = db.query_row(
        "SELECT count(*) FROM provider_attempts WHERE request=?",
        [&j.id],
        |r| r.get(0),
    )?;
    Ok(count < MAX_ATTEMPTS.min(teams::resolve(&policy, &j)?.order.len()))
}
