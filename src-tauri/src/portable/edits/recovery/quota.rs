//! Model-free checkpoint inspection. Verification can make a worker eligible
//! for review, never for dispatch. Keep account identifiers inside the host.
use super::*;
use crate::providers::{self, Evidence, recovery};

pub(super) fn summary(db: &Connection, wait: &Value) -> Result<Value> {
    let kind = wait["kind"].as_str().context("Invalid allowance hold.")?;
    Ok(
        json!({"kind":kind,"lane":wait["lane"],"since":wait["since"],"resetAt":wait["resetAt"],
        "automatic":recovery::automatic(db,kind)?}),
    )
}

impl Desk {
    pub fn previous_waits(&self, b: &Batch) -> Result<Vec<Option<Value>>> {
        let prior = self.pending(&b.chat)?;
        Ok(b.changes
            .iter()
            .map(|change| {
                if !change.worker {
                    return None;
                }
                let old = &prior.as_ref()?.0;
                let slot = old
                    .batch
                    .changes
                    .iter()
                    .position(|v| v.path == change.path)?;
                old.waits.get(slot)?.clone()
            })
            .collect())
    }

    // A reservation can become unavailable between consent and a worker's
    // turn. Merge that one hold into the latest checkpoint, preserving siblings.
    pub fn hold_worker(
        &self,
        chat: &str,
        key: &str,
        slot: usize,
        reason: String,
        wait: Value,
    ) -> Result<()> {
        let (mut p, _) = self
            .pending(chat)?
            .context("Assignment checkpoint unavailable.")?;
        ensure!(
            p.batch.key == key
                && p.batch
                    .changes
                    .get(slot)
                    .is_some_and(|c| c.worker && c.after.text.is_none()),
            "Assignment checkpoint changed."
        );
        p.holds.resize(p.routes.len(), None);
        p.waits.resize(p.routes.len(), None);
        p.holds[slot] = Some(reason);
        p.waits[slot] = Some(wait);
        p.save(&self.db)
    }

    fn scoped_hold(&self, project: &str, chat: &str, digest: &str) -> Result<Pending> {
        let (p, current) = self.pending(chat)?.context("No saved assignments.")?;
        ensure!(
            current == digest && p.batch.project == project && p.waits.iter().any(Option::is_some),
            "The saved assignments changed. Reopen Changes."
        );
        Ok(p)
    }

    pub fn held_folder(
        &self,
        profile: &Path,
        project: &str,
        chat: &str,
        digest: &str,
    ) -> Result<(String, bool)> {
        let p = self.scoped_hold(project, chat, digest)?;
        let folder = Path::new(&p.batch.folder);
        ensure!(
            runner::folder(folder, profile)? == (p.batch.folder.clone(), p.batch.identity),
            "Reopen the original project folder."
        );
        let subscription = p.waits.iter().flatten().any(|w| {
            w["kind"] == "subscription"
                && w["lane"]
                    .as_str()
                    .is_some_and(|id| id == "native" || providers::astra_effort(id).is_some())
        });
        Ok((p.batch.folder, subscription))
    }

    pub fn quota_status(
        &self,
        project: &str,
        chat: &str,
        digest: &str,
        manual: bool,
        offers: &[Evidence],
        at: i64,
    ) -> Result<Value> {
        let p = self.scoped_hold(project, chat, digest)?;
        let mut workers = vec![];
        for (slot, saved) in p.waits.iter().enumerate() {
            let Some(wait) = saved else { continue };
            let mut state = summary(&self.db, wait)?;
            let run =
                json!({"id":p.batch.key,"project":project,"options":{"provider":p.routes[slot]}});
            let task = json!({"role":"implementer","number":slot+1});
            // Explicitly requesting a check only bypasses the automatic-check
            // preference, never funding, permissions, freshness or reset time.
            let job = providers::job(&self.db, &id(), &run, &task, vec!["text".into()]);
            let current = job
                .ok()
                .flatten()
                .filter(|j| wait["revision"] == json!(j.revision));
            let mut check = wait.clone();
            check["manual"] = json!(manual);
            let verified = if let Some(job) = &current {
                providers::order(&self.db, job)?
                    .iter()
                    .any(|v| wait["lane"] == *v)
                    && recovery::verified(&self.db, &check, Some(job), offers, at)?
            } else {
                false
            };
            state["slot"] = json!(slot);
            state["policyChanged"] = json!(current.is_none());
            state["verified"] = json!(verified);
            workers.push(state);
        }
        Ok(json!({"digest":digest,"checkedAt":at,"workers":workers}))
    }
}
