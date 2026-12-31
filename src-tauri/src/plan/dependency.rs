//! An explicitly linked project's verified revision can release a local queue.
//! Only IDs and the versioned receipt are consulted. No foreign objective, path,
//! tool, session, approval, or credential enters the dependent worker's context.
use crate::{
    policy::{Operation, Policy},
    projects,
    store::*,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prerequisite {
    project: String,
    run: String,
    revision: i64,
    permission: i64,
}

impl Prerequisite {
    fn ready(&self, tx: &Tx, local: &str) -> Result<bool> {
        valid_id(&self.project)?;
        valid_id(&self.run)?;
        ensure!(
            self.project != local && projects::linked(tx, local, &self.project)?,
            "The project link is missing. Review it before choosing a prerequisite."
        );
        let project = tx.get("projects", &self.project)?;
        let run = tx.get("runs", &self.run)?;
        ensure!(
            run["project"] == self.project
                && yes(&run, "editing")
                && run["revision"] == self.revision,
            "Linked work changed. Select its current revision in a new request."
        );
        ensure!(
            run["permission"] == self.permission && project["permission"] == self.permission,
            "Linked permissions changed. Review the project and select an authorized revision."
        );
        Policy::load(tx, &project, None)?.require(Operation::Read, false)?;
        if crate::intent::active(s(&run, "status")) || run["status"] == "blocked" {
            return Ok(false);
        }
        ensure!(
            matches!(s(&run, "status"), "completed" | "ready_to_test")
                && run["technical"] == "verified",
            "Linked work is no longer eligible. Choose a verified revision in a new request."
        );
        let key = hash(format!("{}/{}:integrate", self.run, self.revision));
        let receipt = tx.find("receipts", &key)?.context(
            "The linked integration receipt is missing. Reconcile the linked project first.",
        )?;
        ensure!(
            receipt["kind"] == "integration"
                && receipt["project"] == self.project
                && receipt["run"] == self.run
                && !s(&run, "commit").is_empty()
                && receipt["commit"] == run["commit"]
                && !s(&run, "testedTree").is_empty()
                && receipt["tree"] == run["testedTree"],
            "The linked integration no longer matches the tested revision."
        );
        Ok(true)
    }
}
fn restoration_ready(tx: &Tx, local: &Value) -> Result<bool> {
    let gate = &local["restoreFirst"];
    if gate.is_null() {
        return Ok(true);
    }
    let prior = tx.get("runs", s(gate, "run"))?;
    ensure!(
        prior["project"] == local["project"]
            && prior["chat"] == local["chat"]
            && prior["branch"] == local["branch"]
            && prior["permission"] == local["permission"]
            && prior["reverse"].is_array()
            && gate["targets"] == hash(serde_json::to_vec(&prior["reverse"])?),
        "Workspace restoration changed scope. Review this branch before retrying."
    );
    if crate::intent::active(s(&prior, "status")) || prior["status"] == "blocked" {
        return Ok(false);
    }
    ensure!(
        matches!(s(&prior, "status"), "completed" | "ready_to_test")
            && prior["technical"] == "verified",
        "The requested restoration did not finish. Resume it or retry from the original conversation."
    );
    let key = hash(format!(
        "{}/{}:integrate",
        s(&prior, "id"),
        n(&prior, "revision")
    ));
    let receipt = tx
        .get("receipts", &key)
        .context("The restoration receipt is missing.")?;
    ensure!(
        receipt["kind"] == "integration"
            && receipt["project"] == local["project"]
            && receipt["chat"] == local["chat"]
            && receipt["run"] == prior["id"]
            && crate::integration::is_sha(s(&prior, "commit"))
            && receipt["commit"] == prior["commit"]
            && crate::integration::is_sha(s(&prior, "testedTree"))
            && receipt["tree"] == prior["testedTree"],
        "Verify the restored commit before retrying the request."
    );
    Ok(true)
}
pub(crate) fn bind_restoration(local: &mut Value, prior: &Value) -> Result<()> {
    ensure!(
        prior["reverse"].is_array()
            && prior["branch"] == local["branch"]
            && prior["chat"] == local["chat"]
            && prior["project"] == local["project"],
        "Choose a restoration in this branch."
    );
    local["restoreFirst"] = serde_json::json!({"run":prior["id"],"targets":hash(serde_json::to_vec(&prior["reverse"])?)});
    local["reason"] = serde_json::json!(RESTORING);
    Ok(())
}
const RESTORING: &str =
    "Waiting for a verified workspace restoration before starting this request.";
fn linked_ready(tx: &Tx, local: &Value) -> Result<bool> {
    let key = &local["options"]["after"];
    if key.is_null() {
        return Ok(true);
    }
    serde_json::from_value::<Prerequisite>(key.clone())?.ready(tx, s(local, "project"))
}
pub(crate) fn released(tx: &Tx, local: &Value) -> Result<bool> {
    Ok(observe(tx, local)?.is_none())
}
pub(crate) fn require(tx: &Tx, local: &Value) -> Result<()> {
    if let Some(reason) = observe(tx, local)? {
        anyhow::bail!("{reason}");
    }
    Ok(())
}
pub(crate) fn observe(tx: &Tx, local: &Value) -> Result<Option<&'static str>> {
    if !restoration_ready(tx, local)? {
        return Ok(Some(RESTORING));
    }
    Ok(if linked_ready(tx, local)? {
        None
    } else {
        Some("Waiting for the linked project to verify and integrate its selected revision.")
    })
}
