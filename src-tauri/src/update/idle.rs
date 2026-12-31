//! Brief exclusive handoff. The supervisor counts long-running IPC requests,
//! in addition to checking SQLite leases and active process handles. UI
//! acknowledgement is required even when the main window is hidden.
use super::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
struct State {
    active: usize,
    offer: String,
    response: Option<bool>,
    last_input: i64,
    epoch: u64,
}
#[derive(Default)]
pub(crate) struct Gate {
    state: Mutex<State>,
    pub frozen: AtomicBool,
    pub started: AtomicBool,
    pub action: Mutex<()>,
    pub ready: AtomicBool,
}
pub(crate) struct Operation(Arc<Gate>);
impl Drop for Operation {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.state.lock() {
            state.active = state.active.saturating_sub(1);
        }
    }
}
impl Gate {
    fn state(&self) -> Result<std::sync::MutexGuard<'_, State>> {
        self.state
            .lock()
            .map_err(|_| anyhow::anyhow!("Maintenance state unavailable."))
    }
    pub fn enter(self: &Arc<Self>, interactive: bool) -> Result<Operation> {
        let mut state = self.state()?;
        ensure!(
            !self.frozen.load(Ordering::Acquire),
            "Installing an update. Retry after the window returns."
        );
        if interactive {
            state.epoch += 1;
            state.last_input = now();
            state.response = Some(false);
        }
        state.active += 1;
        Ok(Operation(self.clone()))
    }
    pub fn recent_input(&self) -> Result<i64> {
        Ok(self.state()?.last_input)
    }
    pub fn epoch(&self) -> Result<u64> {
        Ok(self.state()?.epoch)
    }
    pub fn blocked(&self) -> bool {
        self.frozen.load(Ordering::Acquire)
    }
    pub fn busy(&self) -> Result<bool> {
        Ok(self.state()?.active != 0)
    }
    pub fn offer(&self, epoch: u64) -> Result<String> {
        let mut state = self.state()?;
        ensure!(
            state.epoch == epoch && state.active == 0 && !self.blocked(),
            "Waiting for active work."
        );
        state.response = None;
        state.offer = id();
        Ok(state.offer.clone())
    }
    pub fn reply(&self, key: &str, ready: bool) -> Result<()> {
        let mut state = self.state()?;
        ensure!(
            state.offer == key && !key.is_empty() && state.response.is_none(),
            "This maintenance request has expired."
        );
        state.response = Some(ready);
        Ok(())
    }
    pub fn response(&self) -> Result<Option<bool>> {
        Ok(self.state()?.response)
    }
    pub fn freeze(&self, key: &str, epoch: u64) -> Result<()> {
        let mut state = self.state()?;
        ensure!(
            state.epoch == epoch
                && state.response == Some(true)
                && state.offer == key
                && !key.is_empty()
                && state.active == 0,
            "New activity deferred the update."
        );
        state.offer.clear();
        self.frozen.store(true, Ordering::Release);
        Ok(())
    }
    pub fn release(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.offer.clear();
            state.response = None;
            self.frozen.store(false, Ordering::Release);
        }
    }
}

pub fn persisted(db: &rusqlite::Connection) -> Result<Option<String>> {
    use rusqlite::OptionalExtension;
    if db.query_row("SELECT EXISTS(SELECT 1 FROM leases)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        return Ok(Some("A worker still holds a resource lease.".into()));
    }
    let active:Option<String>=db.query_row(
        "SELECT collection FROM records WHERE
         (collection='tasks' AND (json_extract(body,'$.status') IN ('working','verifying','pausing','redirecting','stopping') OR json_extract(body,'$.committing')=1)) OR
         (collection='runs' AND json_extract(body,'$.status') IN ('queued','working','verifying','pausing','redirecting','stopping')) OR
         (collection='approvals' AND json_extract(body,'$.operation')='vc14' AND json_extract(body,'$.status')='running') OR
         (collection='captures' AND json_extract(body,'$.status') IN ('running','stopping')) OR
         (collection='releases' AND json_extract(body,'$.status') IN ('checking','sending','staging','reconciling')) OR
         (collection='effects' AND json_extract(body,'$.status') IN ('sending','applying','committing','running','hold')) OR
         (collection='restores' AND json_extract(body,'$.status') IN ('restoring','undoing')) OR
         (collection='transfers' AND json_extract(body,'$.status') IN ('copying','verifying','moving')) LIMIT 1",
        [],|r|r.get(0)).optional()?;
    Ok(active.map(|key| {
        match key.as_str() {
            "tasks" | "runs" => "Waiting for active or queued work across all projects.",
            "approvals" => "A restricted machine action is in progress.",
            "captures" => "Waiting for a media job or benchmark.",
            "releases" => "Waiting for a release receipt.",
            "restores" => "Finish the pending file restore in Review.",
            "effects" => "An integration or delivery needs to finish.",
            _ => "A file transfer is still in progress.",
        }
        .to_owned()
    }))
}
impl Harness {
    pub(crate) fn operating(&self, interactive: bool) -> Result<Operation> {
        let permit = self.0.maintenance.enter(interactive)?;
        if interactive && self.0.maintenance.ready.load(Ordering::Acquire) {
            self.write(|tx| {
                let g = tx.get("settings", "global")?;
                if yes(&g, "maintenancePending") {
                    defer(
                        tx,
                        now() + INTERACTIVE_DELAY,
                        "New activity deferred the restart.",
                    )?;
                }
                Ok(())
            })?;
        }
        Ok(permit)
    }
    pub(super) fn busy_reason(&self) -> Result<Option<String>> {
        if self.0.stopping.load(Ordering::Acquire) {
            return Ok(Some("The app is stopping.".into()));
        }
        if self.0.maintenance.busy()? {
            return Ok(Some("Waiting for an active operation or editor.".into()));
        }
        if self.terminals_active() {
            return Ok(Some("Close the active terminal before restarting.".into()));
        }
        if !self
            .0
            .threads
            .try_lock()
            .is_ok_and(|jobs| jobs.iter().all(|j| j.is_finished()))
        {
            return Ok(Some("Waiting for workers to finish.".into()));
        }
        if self.0.render.try_lock().is_err()
            || self.0.provision.try_lock().is_err()
            || self.0.transfers.try_lock().is_err()
            || self.0.allocations.try_lock().is_err()
        {
            return Ok(Some(
                "Waiting for files, installation or media work.".into(),
            ));
        }
        persisted(&*self.db()?)
    }
}
