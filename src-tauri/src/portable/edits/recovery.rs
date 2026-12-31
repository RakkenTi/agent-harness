//! An approved batch may outlive a provider, a sibling worker or the app.
//! The checkpoint is never an approval to send, apply or resume work.
use super::*;
use crate::providers::Selection;
mod quota;

#[derive(Serialize, Deserialize)]
struct Pending {
    batch: Batch,
    routes: Vec<Option<Selection>>,
    #[serde(default)]
    holds: Vec<Option<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    waits: Vec<Option<Value>>,
}

impl Pending {
    fn save(&self, db: &Connection) -> Result<()> {
        let body = serde_json::to_string(self)?;
        db.execute(
            "INSERT INTO pending_assignments(chat,body,digest) VALUES (?,?,?)
            ON CONFLICT(chat) DO UPDATE SET body=excluded.body,digest=excluded.digest",
            params![self.batch.chat, body, hash(&body)],
        )?;
        Ok(())
    }
}

impl Desk {
    fn pending(&self, chat: &str) -> Result<Option<(Pending, String)>> {
        let pair = self
            .db
            .query_row(
                "SELECT body,digest FROM pending_assignments WHERE chat=?",
                [chat],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        let Some((body, digest)) = pair else {
            return Ok(None);
        };
        ensure!(
            hash(&body) == digest,
            "The saved assignment record changed."
        );
        let p: Pending = serde_json::from_str(&body)?;
        let b = &p.batch;
        let (project, path, identity) = self.project_scope(chat)?;
        ensure!(
            b.chat == chat
                && b.project == project
                && b.folder == path
                && b.identity == identity
                && p.routes.len() == b.changes.len()
                && (p.waits.is_empty() || p.waits.len() == p.routes.len()),
            "Open the original conversation."
        );
        independent(&b.changes)?;
        Ok(Some((p, digest)))
    }

    pub fn recovery_view(&self, chat: &str) -> Result<Value> {
        let Some((p, digest)) = self.pending(chat)? else {
            return Ok(Value::Null);
        };
        let mut assignments = Vec::new();
        for (slot, (c, route)) in p.batch.changes.iter().zip(&p.routes).enumerate() {
            let baseline = hash(serde_json::to_vec(&(
                &p.batch.project,
                chat,
                &c.path,
                &c.parent,
                &c.before,
            ))?);
            if c.after.text.is_some() {
                c.validate()?;
            }
            let quota = p
                .waits
                .get(slot)
                .and_then(Option::as_ref)
                .map(|wait| quota::summary(&self.db, wait))
                .transpose()?;
            assignments.push(json!({"path":c.path,"baseline":baseline,"before":c.before.text,"quota":quota,
                "content":c.after.text,"instruction":c.instruction,"contains":c.contains,
                "retained":c.retained.is_some() || (c.worker && c.after.text.is_some()),"provider":route,"hold":p.holds.get(slot)}));
        }
        Ok(json!({"digest":digest,"assignments":assignments,"parallel":p.batch.parallel()}))
    }

    pub fn clear_recovery(&self, chat: &str, digest: &str) -> Result<()> {
        ensure!(
            self.db.execute(
                "DELETE FROM pending_assignments WHERE chat=? AND digest=?",
                params![chat, digest]
            )? == 1,
            "Saved assignments changed. Refresh first."
        );
        Ok(())
    }

    // Check before preview and again after the native consent dialog. Reuse
    // never depends on a path match alone. Normal staging validates all bytes.
    pub fn prepare_recovery(&self, b: &mut Batch, expected: Option<&str>) -> Result<()> {
        let prior = self.pending(&b.chat)?;
        ensure!(
            prior.as_ref().map(|(_, d)| d.as_str()) == expected,
            "Review the latest saved assignments before continuing."
        );
        if let Some((old, _)) = prior {
            for c in &mut b.changes {
                if !c.worker
                    && let Some(v) = old.batch.changes.iter().find(|v| {
                        (v.worker || v.retained.is_some())
                            && v.path == c.path
                            && v.parent == c.parent
                            && v.before == c.before
                            && v.after == c.after
                            && v.contains == c.contains
                    })
                {
                    c.retained = Some(v.retained.clone().unwrap_or_else(|| v.instruction.clone()));
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn begin_recovery(
        &self,
        b: &mut Batch,
        expected: Option<&str>,
        routes: Vec<Option<Selection>>,
        holds: Vec<Option<String>>,
    ) -> Result<()> {
        self.checkpoint(b, expected, routes, holds, vec![])
    }

    pub fn checkpoint(
        &self,
        b: &mut Batch,
        expected: Option<&str>,
        routes: Vec<Option<Selection>>,
        holds: Vec<Option<String>>,
        waits: Vec<Option<Value>>,
    ) -> Result<()> {
        self.prepare_recovery(b, expected)?;
        ensure!(
            routes.len() == b.changes.len()
                && holds.len() == routes.len()
                && (waits.is_empty() || waits.len() == routes.len())
                && waits.iter().enumerate().all(|(slot, wait)| wait.is_none()
                    || holds[slot].is_some() && b.changes[slot].worker),
            "Review each assignment."
        );
        for route in routes.iter().flatten() {
            route.validate()?;
        }
        b.original()?;
        if expected.is_some() || b.changes.iter().any(|c| c.worker) {
            Pending {
                batch: b.clone(),
                routes,
                holds,
                waits,
            }
            .save(&self.db)?;
        }
        Ok(())
    }

    pub fn retain(&self, chat: &str, key: &str, slot: usize, done: &Change) -> Result<()> {
        let (mut p, _) = self
            .pending(chat)?
            .context("Saved assignments unavailable.")?;
        ensure!(p.batch.key == key, "Batch changed.");
        ensure!(
            p.holds.get(slot).is_some_and(Option::is_none),
            "Worker is paused."
        );
        let v = p
            .batch
            .changes
            .get_mut(slot)
            .context("Missing assignment.")?;
        ensure!(
            v.worker
                && v.after.text.is_none()
                && v.path == done.path
                && v.before == done.before
                && v.parent == done.parent
                && v.instruction == done.instruction
                && v.contains == done.contains,
            "Assignment changed."
        );
        v.after = done.after.clone();
        v.validate()?;
        p.save(&self.db)
    }
}
