//! Signed tools have one short-lived process per explicit operation. Never
//! retain arguments, stderr, output or project names in reliability records.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const THRESHOLD: u8 = 3;
const PAUSED: &str = "Signed extensions are in project safe mode. Resume them from Settings first.";
pub(super) const QUARANTINED: &str = "Extension quarantined after three consecutive server failures. Review package health and recover it in Settings.";
const STOPPED: &str = "Extension operation stopped. Approved calls still count toward usage.";

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Runtime {
    failures: u8,
    quarantines: u32,
    last_failure: i64,
}
impl Runtime {
    pub(super) fn quarantined(&self) -> bool {
        self.failures >= THRESHOLD
    }
    pub(super) fn clear_streak(&mut self) {
        self.failures = 0
    }
}

pub(super) fn suspended(db: &Connection, project: &str) -> Result<bool> {
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='offline_extension_pause')",[],|row|row.get::<_,bool>(0))? {
        return Ok(false);
    }
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM offline_extension_pause WHERE project=?)",
        [project],
        |row| row.get(0),
    )?)
}
pub(super) fn require_ready(db: &Connection, project: &str) -> Result<()> {
    ensure!(!suspended(db, project)?, PAUSED);
    Ok(())
}
pub(super) fn safe_mode(db: &Connection, project: &str, pause: bool) -> Result<Value> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS offline_extension_pause(project TEXT PRIMARY KEY NOT NULL)",
    )?;
    if pause {
        db.execute(
            "INSERT OR IGNORE INTO offline_extension_pause(project) VALUES (?)",
            [project],
        )?;
    } else {
        db.execute(
            "DELETE FROM offline_extension_pause WHERE project=?",
            [project],
        )?;
    }
    // Invalidate open operations, previews and update tickets even on a quick
    // pause/resume. Saved access remains subject to normal trust revocation.
    if exists(db)? {
        db.execute("UPDATE offline_extensions SET state=json_set(state,'$.rev',lower(hex(randomblob(16)))) WHERE project=? AND json_valid(state)",[project])?;
    }
    updates::invalidate(project, None);
    list(db, project)
}

pub(super) fn record(db: &Connection, r: &Request, success: bool) -> Result<bool> {
    let (_, mut state, _) = load(db, r)?;
    if success && state.runtime.failures == 0 {
        return Ok(false);
    }
    if success {
        state.runtime.clear_streak();
    } else {
        state.runtime.failures = state.runtime.failures.saturating_add(1);
        state.runtime.last_failure = crate::provider_host::now();
    }
    let quarantined = state.runtime.quarantined();
    if quarantined {
        state.enabled = false;
        state.grants.clear();
        state.runtime.quarantines = state.runtime.quarantines.saturating_add(1);
        state.rev = uuid::Uuid::new_v4().to_string();
        updates::invalidate(&r.project, Some(&r.id));
    }
    db.execute(
        "UPDATE offline_extensions SET state=? WHERE project=? AND id=?",
        params![serde_json::to_string(&state)?, r.project, r.id],
    )?;
    Ok(quarantined)
}

// Keep destructive lifecycle operations out until this project's server has
// exited. Draft reads use revision checks and never reserve the execution slot.
static ACTIVE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
pub(super) struct Operation(String);
impl Operation {
    pub(super) fn begin(project: &str) -> Result<Self> {
        let mut active = ACTIVE.lock().map_err(|_| anyhow::anyhow!(STALE))?;
        ensure!(
            active.insert(project.to_owned()),
            "Wait for the current project operation to finish or stop it before changing extensions."
        );
        Ok(Self(project.to_owned()))
    }
}
impl Drop for Operation {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() {
            active.remove(&self.0);
        }
    }
}

struct Running {
    permission: Option<i64>,
    id: String,
    operation: String,
    stop: Arc<AtomicBool>,
}
// Hold this lock only while publishing a handle or setting a flag, never
// across I/O or approval.
static RUNNING: Mutex<BTreeMap<String, Running>> = Mutex::new(BTreeMap::new());
pub(super) struct Session(Arc<AtomicBool>);
impl Session {
    pub(super) fn begin(r: &Request) -> Result<Self> {
        let mut slot = RUNNING.lock().map_err(|_| anyhow::anyhow!(STALE))?;
        ensure!(
            slot.len() < 2 && !slot.contains_key(&r.project),
            "Wait for active extensions to stop."
        );
        let operation = if r.operation.is_empty() {
            uuid::Uuid::new_v4().to_string()
        } else {
            ensure!(
                uuid::Uuid::parse_str(&r.operation).is_ok(),
                "Invalid operation ID."
            );
            r.operation.clone()
        };
        let stop = Arc::new(AtomicBool::new(false));
        slot.insert(
            r.project.clone(),
            Running {
                permission: r.permission,
                id: r.id.clone(),
                operation,
                stop: stop.clone(),
            },
        );
        Ok(Self(stop))
    }
    pub(super) fn check(&self) -> Result<()> {
        ensure!(!self.0.load(Ordering::Acquire), STOPPED);
        Ok(())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Ok(mut slot) = RUNNING.lock() {
            slot.retain(|_, run| !Arc::ptr_eq(&run.stop, &self.0));
        }
    }
}
pub(super) fn cancel(r: &Request) -> Result<Value> {
    let slot = RUNNING.lock().map_err(|_| anyhow::anyhow!(STALE))?;
    let run = slot
        .get(&r.project)
        .filter(|run| {
            run.permission == r.permission && run.id == r.id && run.operation == r.operation
        })
        .context("This operation is no longer active.")?;
    run.stop.store(true, Ordering::Release);
    Ok(json!({"stopping":true}))
}
pub(super) fn attach_operation(r: &Request, view: &mut Value) {
    if let Ok(slot) = RUNNING.lock()
        && let Some(run) = slot.get(&r.project)
        && run.permission == r.permission
        && view["items"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["id"] == run.id))
    {
        view["active"] = json!({"id":run.id,"operation":run.operation});
    }
}
#[cfg(windows)]
pub(crate) fn stop_for_global_safe_mode(project: &str) {
    if let Ok(slot) = RUNNING.lock()
        && let Some(run) = slot.get(project)
    {
        run.stop.store(true, Ordering::Release);
    }
}
