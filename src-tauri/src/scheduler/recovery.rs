use super::*;
use crate::{
    artifacts::digest,
    integration::{self, Receipt},
    policy::{Operation, require_transfer},
};
use std::path::Path;

// A Retry on the held coordinator reconciles the existing journal. Never
// send a worker to re-apply a transfer whose outcome is still unknown.
fn authority(
    tx: &Tx,
    project: &Value,
    run: &Value,
    task: &Value,
    effect: &Value,
    renewed: bool,
) -> Result<()> {
    ensure!(
        effect["revision"].is_number()
            && run["revision"] == effect["revision"]
            && run["permission"] == effect["permission"]
            && run["project"] == project["id"]
            && run["chat"] == effect["chat"]
            && task["chat"] == run["chat"]
            && task["project"] == project["id"]
            && task["run"] == run["id"]
            && task["role"] == "coordinator",
        "The original integration revision or its coordinator scope changed."
    );
    let mut current = run.clone();
    if renewed {
        crate::projects::sessions::bind(tx, &mut current)?;
    } else {
        ensure!(
            project["permission"] == effect["permission"],
            "Review the changed project permissions before reconciling this commit."
        );
    }
    crate::plan::require_worker(tx, project, &current, task)?;
    require_transfer(tx, project, &current, task, Operation::Integrate)
}

fn invalidate_checks(tx: &Tx, run: &mut Value) -> Result<()> {
    run["technical"] = json!("pending");
    run["user"] = json!("pending");
    for key in ["testedWorkspace", "testedTree", "reviewedAssets", "reviewedMoves"] {
        run.as_object_mut().unwrap().remove(key);
    }
    for kind in ["evidence", "reviews", "approvals", "effects"] {
        for mut row in tx
            .scoped(kind, s(run, "project"), Some(s(run, "chat")))?
            .into_iter()
            .filter(|v| v["run"] == run["id"])
        {
            match kind {
                "effects" if row["kind"] == "push" && row["status"] != "delivered" => {
                    row["status"] = json!("local");
                    row["allowed"] = json!(false);
                }
                "approvals" if row["operation"] == "integrate" => {
                    row["status"] = json!("superseded")
                }
                "evidence" | "reviews" => row["status"] = json!("stale"),
                _ => continue,
            }
            row["reason"] = json!(
                "Integration was interrupted. Check the current workspace and access before delivery."
            );
            tx.put(kind, &row)?;
        }
    }
    Ok(())
}

impl Harness {
    pub(crate) fn claim_reconciliation(
        tx: &Tx,
        project: &Value,
        run: &Value,
        target: Option<&str>,
        command: &str,
        request: &str,
    ) -> Result<Option<String>> {
        let pid = s(project, "id");
        let Some(mut effect) = tx
            .scoped("effects", pid, Some(s(run, "chat")))?
            .into_iter()
            .find(|e| {
                e["kind"] == "integration"
                    && e["run"] == run["id"]
                    && matches!(s(e, "status"), "hold" | "sending")
            })
        else {
            return Ok(None);
        };
        ensure!(
            effect["status"] == "hold"
                && command == "retry"
                && target.is_none_or(|t| effect["task"] == t),
            "Use Retry on the held integration before changing this run."
        );
        let mut task = tx.get("tasks", s(&effect, "task"))?;
        authority(tx, project, run, &task, &effect, true)?;
        integration::review::require_clear(tx, pid)?;
        tx.0.execute(
            "INSERT INTO leases VALUES(?,?,?,?)",
            params![format!("integration:{pid}"), s(&task, "id"), request, now()],
        )
        .context("Integration is still in progress.")?;
        effect["status"] = json!("sending");
        effect["reconcilePermission"] = project["permission"].clone();
        effect["reconcileToken"] = json!(request);
        task["committing"] = json!(true);
        tx.put("tasks", &task)?;
        tx.put("effects", &effect)?;
        Ok(Some(s(&effect, "id").to_owned()))
    }

    pub(crate) fn reconcile_claimed(&self, key: &str, request: &str) -> Result<()> {
        let e = self.write(|tx| tx.get("effects", key))?;
        ensure!(
            e["reconcileToken"] == request,
            "This recovery request is no longer active."
        );
        self.recover_integration(e)
    }

    fn check_interrupted_effect(&self, effect: &Value) -> Result<Option<(Receipt, bool)>> {
        if effect["prepared"].is_null() && effect["receipt"].is_null() {
            return Ok(None);
        }
        let renewed = effect["reconcileToken"].is_string();
        let project = self.write(|tx| {
            let p = tx.get("projects", s(effect, "project"))?;
            if renewed {
                ensure!(
                    effect["reconcilePermission"] == p["permission"]
                        && effect["status"] == "sending",
                    "Permissions changed during reconciliation."
                );
            }
            let run = tx.get("runs", s(effect, "run"))?;
            let task = tx.get("tasks", s(effect, "task"))?;
            authority(tx, &p, &run, &task, effect, renewed)?;
            Ok(p)
        })?;
        let _pin = crate::projects::identity::pin(&project)?;
        let repo = Path::new(s(&project, "root"));
        let receipt: Receipt = serde_json::from_value(if effect["receipt"].is_object() {
            effect["receipt"].clone()
        } else {
            effect["prepared"].clone()
        })?;
        let dir = receipt.journal.canonicalize()?;
        ensure!(
            dir == receipt.journal
                && dir.parent() == Some(Path::new(s(effect, "folder")))
                && receipt.tree == effect["tree"],
            "The recovery folder or tree changed."
        );
        ensure!(
            digest(&dir.join("journal.json"))? == effect["digest"],
            "Integration journal digest mismatch. Check the recovery copies."
        );
        let _tools = self.tool_scope(s(&project, "id"), None, &["git"])?;
        let tip = integration::recover(repo, &dir)?;
        if tip == receipt.previous {
            return Ok(None);
        }
        ensure!(
            tip == receipt.commit,
            "Reconcile the branch before proceeding."
        );
        ensure!(
            crate::broker::is_digest(&receipt.workspace)
                && effect["workspace"] == receipt.workspace,
            "Missing or inconsistent workspace proof. Review this checkout before resuming."
        );
        // A later save invalidates the checkout proof, not the fact that
        // this exact commit landed. Explicit recovery never renews a push.
        let verified = !renewed
            && effect["status"] != "hold"
            && !yes(effect, "stale")
            && integration::confirm_workspace(repo, &receipt.workspace).is_ok();
        Ok(Some((receipt, verified)))
    }

    pub(crate) fn recover_integrations(&self) -> Result<()> {
        let pending = self.write(|tx| {
            Ok(tx
                .list("effects")?
                .into_iter()
                .filter(|v| {
                    v["kind"] == "integration"
                        && (matches!(s(v, "status"), "sending" | "hold")
                            || tx
                                .find("tasks", s(v, "task"))
                                .ok()
                                .flatten()
                                .is_some_and(|t| yes(&t, "committing")))
                })
                .collect::<Vec<_>>())
        })?;
        for e in pending {
            self.recover_integration(e)?;
        }
        Ok(())
    }

    fn recover_integration(&self, e: Value) -> Result<()> {
        let result = self.check_interrupted_effect(&e);
        self.write(|tx| record_recovery(tx, e, result))
    }
}

fn record_recovery(tx: &Tx, mut e: Value, result: Result<Option<(Receipt, bool)>>) -> Result<()> {
    let mut r = tx.get("runs", s(&e, "run"))?;
    let mut task = tx.get("tasks", s(&e, "task"))?;
    let current = tx.get("effects", s(&e, "id"))?;
    ensure!(
        current["reconcileToken"] == e["reconcileToken"],
        "The integration claim changed."
    );
    let project = tx.get("projects", s(&r, "project"))?;
    let result = if matches!(&result, Ok(Some(_)))
        && (current != e
            || (if e["reconcileToken"].is_string() {
                &e["reconcilePermission"]
            } else {
                &e["permission"]
            }) != &project["permission"]
            || authority(tx, &project, &r, &task, &e, e["reconcileToken"].is_string()).is_err())
    {
        Err(anyhow::anyhow!(
            "Review current permissions before recording the commit."
        ))
    } else {
        result
    };
    if let Some(token) = e["reconcileToken"].as_str() {
        tx.0.execute(
            "DELETE FROM leases WHERE resource=? AND token=? AND owner=?",
            params![
                format!("integration:{}", s(&r, "project")),
                token,
                s(&task, "id")
            ],
        )?;
        e.as_object_mut().unwrap().remove("reconcilePermission");
        e.as_object_mut().unwrap().remove("reconcileToken");
    }
    if !matches!(&result, Ok(Some((_, true)))) {
        invalidate_checks(tx, &mut r)?;
        e["stale"] = json!(true);
    }
    let reason = match result {
        Ok(Some((receipt, verified))) => {
            let message = if verified {
                format!(
                    "Recovered verified commit {}. Check the upstream receipt before any push.",
                    &receipt.commit[..10]
                )
            } else {
                format!(
                    "Recovered local commit {}. Check the current workspace and permissions before delivery. No push was scheduled.",
                    &receipt.commit[..10]
                )
            };
            e["status"] = json!("delivered");
            e["receipt"] = json!(receipt);
            r["commit"] = json!(receipt.commit);
            if verified {
                r["reviewedAssets"] = json!(receipt.assets);
                r["reviewedMoves"] = json!(receipt.moved_from);
                r["testedWorkspace"] = json!(receipt.workspace);
                r["technical"] = json!("verified");
                r["testedTree"] = e["tree"].clone();
                r["user"] = json!(if yes(&e, "user") {
                    "required"
                } else {
                    "not_required"
                });
            }
            task["status"] = json!("completed");
            task["output"] = json!(message);
            if let Some(mut a) = tx.find("attempts", s(&task, "attempt"))? {
                a["ended"] = json!(now());
                a["status"] = json!("completed");
                a["text"] = json!(message);
                tx.put("attempts", &a)?;
            }
            if tx.find("receipts", s(&e, "id"))?.is_none() {
                tx.put("receipts",&json!({"id":e["id"],"project":r["project"],"chat":r["chat"],"run":r["id"],"kind":"integration","workspace":receipt.workspace,"commit":receipt.commit,"tree":receipt.tree,"previous":receipt.previous,"at":now()}))?;
            }
            if let Ok(target) =
                serde_json::from_value::<integration::Destination>(e["destination"].clone())
            {
                let allowed = verified
                    && require_transfer(tx, &project, &r, &task, Operation::Push).is_ok()
                    && r["permission"] == project["permission"];
                crate::delivery::push_effect(tx, &r, &task, Some(target), allowed, false)?;
            }
            if !tx
                .scoped("messages", s(&r, "project"), Some(s(&r, "chat")))?
                .iter()
                .any(|m| m["run"] == r["id"] && m["role"] == "assistant")
            {
                tx.put("messages",&json!({"id":id(),"project":r["project"],"chat":r["chat"],"run":r["id"],"revision":r["turn"],"branch":r["branch"],"role":"assistant","text":message,"at":now()}))?;
            }
            message
        }
        Ok(None) => {
            e["status"] = json!("rolled_back");
            task["status"] = json!("blocked");
            "Interrupted transfer rolled back. Verify the current branch before retrying."
                .to_owned()
        }
        Err(err) => {
            e["status"] = json!("hold");
            task["status"] = json!("blocked");
            secrets::redact(&format!(
                "Integration held. {err:#} Review access and use Retry on the coordinator."
            ))
        }
    };
    task["reason"] = json!(reason);
    task["committing"] = json!(false);
    e["reason"] = json!(reason);
    tx.put("effects", &e)?;
    tx.put("tasks", &task)?;
    aggregate(tx, &mut r)?;
    tx.audit(&e, "Integration recovery", &reason)
}
