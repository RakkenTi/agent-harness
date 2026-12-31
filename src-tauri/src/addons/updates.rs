//! A local update check never writes a package to disk. Keep one bounded,
//! short-lived candidate in the native host, without a path or UI-supplied bytes.
use super::*;
use std::time::{Duration, Instant};

struct Candidate {
    project: String,
    permission: Option<i64>,
    id: String,
    digest: String,
    ticket: String,
    selected: Instant,
    raw: Vec<u8>,
}
static PENDING: Mutex<Option<Candidate>> = Mutex::new(None);
const EXPIRED: &str = "This review expired or changed. Check the local package again.";

pub(super) fn newer(next: &str, installed: &str) -> Result<bool> {
    let next = semver::Version::parse(next)?;
    let installed = semver::Version::parse(installed)?;
    Ok(next.cmp_precedence(&installed).is_gt())
}

pub(super) fn compare(
    db: &Connection,
    request: &Request,
    pkg: &Package,
    raw: &mut Vec<u8>,
) -> Result<Option<Value>> {
    let next = &pkg.manifest;
    if request.op == "compare" {
        ensure!(
            next.id == request.id,
            "Choose a package for the selected extension."
        );
    }
    let stored: Option<(String, Vec<u8>, String, String)> = if exists(db)? {
        db.query_row(
            "SELECT signer,package,state,manifest FROM offline_extensions WHERE project=? AND id=?",
            params![request.project, next.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?
    } else {
        None
    };
    let Some((pinned, bytes, state, metadata)) = stored else {
        ensure!(request.op == "install", STALE);
        return Ok(None);
    };
    let state: State = serde_json::from_str(&state)?;
    ensure!(
        request.op != "compare" || request.digest == state.rev,
        STALE
    );
    let old = Package::read(&bytes)?;
    let prior = &old.manifest;
    let recorded: Manifest = serde_json::from_str(&metadata)?;
    ensure!(
        prior.id == next.id
            && old.signer == pinned
            && serde_json::to_value(prior)? == serde_json::to_value(recorded)?,
        STALE
    );
    let mut blockers = Vec::new();
    if pinned != pkg.signer {
        blockers.push("Publisher fingerprint differs from the pinned key.");
    }
    if !pkg.compatible() {
        blockers.push("The platform or extension API is incompatible.");
    }
    if !newer(&next.version, &prior.version)? {
        blockers.push("This is not a newer version. Use Roll back for a saved version.");
    }
    let before: BTreeSet<_> = prior.tools.iter().map(|v| v.id.as_str()).collect();
    let after: BTreeSet<_> = next.tools.iter().map(|v| v.id.as_str()).collect();
    let added: Vec<_> = after.difference(&before).collect();
    let removed: Vec<_> = before.difference(&after).collect();
    let changes: Vec<_> = next
        .entries
        .iter()
        .filter(|entry| !prior.entries.contains(entry))
        .map(|entry| entry.id.as_str())
        .collect();
    let dropped: Vec<_> = prior
        .entries
        .iter()
        .filter(|entry| !next.entries.iter().any(|e| e.id == entry.id))
        .map(|entry| entry.id.as_str())
        .collect();
    let resets: Vec<_> = prior
        .entries
        .iter()
        .filter(|entry| state.defaults.contains_key(&entry.id) && !next.entries.contains(entry))
        .map(|entry| entry.id.as_str())
        .collect();
    let tools_changed: Vec<_> = next
        .tools
        .iter()
        .filter(|t| before.contains(t.id.as_str()) && !prior.tools.contains(t))
        .map(|t| &t.id)
        .collect();
    let choices_cleared: Vec<_> = prior
        .tools
        .iter()
        .filter(|t| state.tool_defaults.contains_key(&t.id) && !next.tools.contains(t))
        .map(|t| &t.id)
        .collect();
    let mut review = json!({
        "id":next.id,"digest":state.rev,"from":prior.version,"to":next.version,"name":next.name,
        "signer":pkg.signer,"pinned":pinned,"platform":next.platform,"api":next.api,
        "before":prior.platform,"executableChanged":prior.sha256!=next.sha256,
        "added":added,"removed":removed,"tools":next.tools,"entriesChanged":changes,"entriesRemoved":dropped,
        "toolsChanged":tools_changed,"toolDefaultsCleared":choices_cleared,
        "defaultsCleared":resets,"grantsCleared":state.grants,"blockers":blockers
    });
    let mut slot = PENDING.lock().map_err(|_| anyhow::anyhow!(EXPIRED))?;
    *slot = None;
    if blockers.is_empty() {
        let ticket = uuid::Uuid::new_v4().to_string();
        review["ticket"] = json!(ticket);
        *slot = Some(Candidate {
            project: request.project.clone(),
            permission: request.permission,
            id: next.id.clone(),
            digest: state.rev,
            ticket,
            selected: Instant::now(),
            raw: std::mem::take(raw),
        });
    }
    Ok(Some(review))
}

pub(super) fn take(r: &Request) -> Result<Vec<u8>> {
    let mut slot = PENDING.lock().map_err(|_| anyhow::anyhow!(EXPIRED))?;
    let pending = slot.as_ref().context(EXPIRED)?;
    ensure!(
        pending.project == r.project
            && pending.permission == r.permission
            && pending.id == r.id
            && pending.digest == r.digest
            && pending.ticket == r.ticket,
        EXPIRED
    );
    let pending = slot.take().context(EXPIRED)?;
    ensure!(
        pending.selected.elapsed() < Duration::from_secs(300),
        EXPIRED
    );
    Ok(pending.raw)
}

pub(super) fn invalidate(project: &str, id: Option<&str>) {
    if let Ok(mut slot) = PENDING.lock()
        && slot.as_ref().is_some_and(|pending| {
            pending.project == project && id.is_none_or(|id| id == pending.id)
        })
    {
        *slot = None;
    }
}
