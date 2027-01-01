mod bridge;
mod coordination;
mod delivery;
pub(crate) mod lookup;
mod sync;
use crate::{
    Harness, plan,
    policy::{Operation, Policy},
    projects, secrets,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
use bridge::{Bridge, Read, Source, Write, mapping, valid_key};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path, sync::atomic::Ordering};

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ConnectorAction {
    pub op: String,
    pub item: String,
    pub run: String,
    pub key: String,
    pub version: i64,
    pub summary: String,
    pub location: String,
    pub interval: i64,
    pub apply_writing: bool,
    pub sync: bool,
    pub notify: bool,
    pub enabled: bool,
    pub paths: Vec<String>,
    pub kind: String,
}
impl ConnectorAction {
    pub(crate) fn prompt(&self, p: &Value) -> Option<String> {
        let name = s(p, "name");
        let origin = crate::extensions::connector()
            .map(|c| c.origin.as_str())
            .unwrap_or("unavailable");
        match self.op.as_str() {
            "configure" if self.enabled => Some(format!(
                "Connect {name} to the reviewed workspace at {origin}?\n\nThe reviewed sibling bridge reads project references using this Windows account. Check every {} minutes.\nAutomatically integrate approved ordinary text revisions · {}\nSync verified mapped writing back to Connector · {}\nPost verified feedback to linked Board items · {}\n\nSignificant gameplay changes stay on hold. This does not approve writing or publish releases.",
                self.interval, self.apply_writing, self.sync, self.notify
            )),
            "applyRevision" => Some(format!(
                "Apply this one writer-approved text revision in {name}?\n\n{} · revision {}\nThe change will be checked and reviewed before integration.",
                self.key, self.version
            )),
            "approveImpact" => Some(format!(
                "Authorize the significant gameplay change for {} in {name} at revision {}? The writer's approval remains separate.",
                self.key, self.version
            )),
            "sendProposal" | "feedback" | "claim" | "progress" | "blocked" | "ready"
            | "applySync" => Some(format!(
                "Send one {} operation to {origin} for {name}?\n\n{} · {}\n{}\n\nThis requires the current reviewed revision. Writing approval and release authority remain separate.",
                self.op, self.key, self.item, self.summary
            )),
            _ => None,
        }
    }
}
fn key(project: &str, kind: &str, item: &str) -> String {
    hash(format!("{project}/{kind}/{item}"))
}
fn safe(text: &str, limit: usize) -> String {
    secrets::redact(text).chars().take(limit).collect()
}
fn fields(v: &Value, keys: &[&str]) -> Value {
    let mut obj = json!({});
    for k in keys {
        if !v[*k].is_null() {
            obj[*k] = match v[*k].as_str() {
                Some(t) => json!(safe(t, 1600)),
                None => v[*k].clone(),
            };
        }
    }
    obj
}
fn sensitive_impact(before: &Value, after: &Value) -> bool {
    let normalized = |v: &Value| -> Vec<String> {
        let raw = v.to_string().to_lowercase();
        let significant = crate::extensions::connector()
            .map(|c| c.impact.iter().map(String::as_str).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut flags = significant
            .iter()
            .filter(|v| raw.contains(**v))
            .map(|k| k.to_string())
            .collect::<Vec<_>>();
        flags.extend(
            raw.split(|c: char| !c.is_ascii_digit())
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        );
        flags
    };
    normalized(before) != normalized(after)
}
fn card(kind: &str, project: &str, row: &Value) -> Result<Value> {
    let item = if matches!(kind, "board" | "queue") {
        ensure!(n(row, "id") > 0, "Missing item number.");
        n(row, "id").to_string()
    } else {
        let k = s(row, "key");
        valid_key(k)?;
        k.into()
    };
    let mut v = match kind {
        "board" => fields(
            row,
            &[
                "title",
                "state",
                "priority",
                "feedback",
                "updated",
                "entry__key",
                "design__key",
                "snapshot",
                "entry_version",
                "design_version",
            ],
        ),
        "queue" => fields(
            row,
            &[
                "summary", "state", "revision", "edition", "worker", "reviewer", "stale",
                "updated", "key", "commit", "build",
            ],
        ),
        "writing" => fields(
            row,
            &["key", "kind", "context", "version", "status", "updated"],
        ),
        "design" => fields(
            row,
            &[
                "key", "title", "kind", "version", "changed", "hash", "art", "snapshot",
            ],
        ),
        _ => bail!("Invalid Connector area."),
    };
    v["id"] = json!(key(project, kind, &item));
    v["project"] = json!(project);
    v["lane"] = json!(kind);
    v["reference"] = json!(item);
    v["fingerprint"] = json!(hash(serde_json::to_vec(&v)?));
    Ok(v)
}
/// Resolve the current project connection separately for each phase. Tests
/// exercise the same acceptance and delivery path against an in-memory board.
#[derive(Default)]
pub(crate) struct RunSource {
    #[cfg(test)]
    fixture: Option<tests::Fixture>,
}
impl RunSource {
    fn with<T>(&self, p: &Value, action: impl FnOnce(&dyn Source) -> Result<T>) -> Result<T> {
        #[cfg(test)]
        if let Some(fixture) = &self.fixture {
            return action(fixture);
        }
        action(&Bridge::active(p)?)
    }
}

fn available(tx: &Tx, p: &Value, permission: i64, op: Operation) -> Result<()> {
    let fresh = tx.get("projects", s(p, "id"))?;
    ensure!(
        yes(&fresh, "connector")
            && crate::plugins::enabled(&fresh, "connector")
            && n(&fresh, "permission") == permission
            && fresh["connectorRevision"] == p["connectorRevision"]
            && fresh["connectorIdentity"] == p["connectorIdentity"]
            && fresh["connectorGrant"] == p["connectorGrant"],
        "The Connector connection or permissions changed."
    );
    let grant = tx.get("approvals", s(&fresh, "connectorGrant"))?;
    ensure!(
        grant["project"] == p["id"]
            && grant["operation"] == "connector"
            && grant["source"] == "desktop"
            && grant["status"] == "active"
            && grant["revision"] == p["connectorRevision"]
            && grant["root"] == hash(s(p, "root")),
        "Renew the connection from Connector settings."
    );
    let policy = Policy::load(tx, &fresh, None)?;
    policy.require(op, true)?;
    if yes(&fresh, "connectorRequiresMatch") {
        policy.require(Operation::Read, true)?;
        crate::plugins::require_match(&fresh)?;
    }
    Ok(())
}
// A cache entry and a native thread are both reads. Bind them to the actual
// connection and to this reader, even if a different worker fetched the card.
fn require_reader(tx: &Tx, project: &Value, task: &Value) -> Result<()> {
    ensure!(
        task["project"] == project["id"],
        "Connector task belongs to another project."
    );
    available(
        tx,
        project,
        n(project, "permission"),
        Operation::ConnectorRead,
    )?;
    Policy::load(tx, project, Some(task))?.require(Operation::ConnectorRead, false)
}

fn connection(project: &Value) -> Result<String> {
    Ok(hash(serde_json::to_vec(&json!([
        project["id"],
        project["permission"],
        project["connector"],
        project["connectorRevision"],
        project["connectorIdentity"],
        project["connectorGrant"]
    ]))?))
}

pub(crate) fn reader_scope(tx: &Tx, project: &Value, task: &Value) -> Result<Value> {
    let allowed = yes(project, "connector") && require_reader(tx, project, task).is_ok();
    Ok(json!([connection(project)?, allowed]))
}

// This tag follows generated material through local history, including forks.
// A saved reply is available to its owner locally even if its source no
// longer permits automatic reuse in a model request.
pub(crate) fn may_reuse(row: &Value, access: &Value) -> bool {
    !yes(row,"connectorLookup") && (row["connectorSource"].is_null()
        || (access[1] == true
            && row["connectorSource"].is_string()
            && row["connectorSource"] == access[0]))
}

pub(crate) fn worker_sources(
    tx: &Tx,
    project: &Value,
    task: &Value,
    run: &Value,
) -> Result<Option<Value>> {
    if !yes(project, "connector") || require_reader(tx, project, task).is_err() {
        return Ok(None);
    }
    ensure!(
        task["run"] == run["id"] && run["project"] == project["id"],
        "Connector run changed."
    );
    let binding = connection(project)?;
    Ok(tx.find("connectorContext", s(run, "id"))?.filter(|v| {
        v["revision"] == run["revision"]
            && v["project"] == project["id"]
            && v["connection"] == binding
    }))
}

// Project authorization alone does not authorize side effects on behalf of
// a run. Resolve the current task policies even when resuming saved work.
fn run_access(tx: &Tx, p: &Value, rid: &str, op: Operation) -> Result<()> {
    available(tx, p, n(p, "permission"), op)?;
    if rid.is_empty() {
        return Ok(());
    }
    let fresh = tx.get("projects", s(p, "id"))?;
    let run = tx.get("runs", rid)?;
    ensure!(
        run["project"] == fresh["id"] && run["permission"] == fresh["permission"],
        "The linked work no longer has the current project permissions."
    );
    let tasks = plan::for_run(tx, &run)?;
    if yes(&run, "editing") {
        let actor = tasks
            .iter()
            .find(|t| t["role"] == "coordinator")
            .context("No current coordinator for the linked Connector work.")?;
        crate::policy::require_transfer(tx, &fresh, &run, actor, op)?;
    } else {
        ensure!(
            !tasks.is_empty(),
            "No current task for the linked Connector work."
        );
        for task in &tasks {
            Policy::load(tx, &fresh, Some(task))?.require(op, true)?;
        }
    }
    Ok(())
}

fn allow_delivery(tx: &Tx, p: &Value, rid: &str) -> Result<()> {
    run_access(tx, p, rid, Operation::ConnectorRead)?;
    run_access(tx, p, rid, Operation::ConnectorWrite)
}

impl Harness {
    pub(crate) fn connector_action(
        &self,
        project: &str,
        request: &str,
        a: &ConnectorAction,
        consent: bool,
    ) -> Result<Value> {
        valid_id(request)?;
        let p = self.project(project)?;
        ensure!(
            consent || a.prompt(&p).is_none(),
            "Review this Connector action in the main window."
        );
        let signature = hash(serde_json::to_vec(&json!([project, a]))?);
        if let Some(old) = self.write(|tx| tx.find("connectorRequests", request))? {
            ensure!(
                old["signature"] == signature,
                "Request bound to another action."
            );
            return Ok(old["result"].clone());
        }
        if a.op == "configure" {
            let identity = if a.enabled {
                self.require(project, Operation::Read, false)?;
                self.require(project, Operation::ConnectorRead, false)?;
                ensure!(
                    (1..=1440).contains(&a.interval),
                    "Use a polling interval between 1 and 1440 minutes."
                );
                let bridge = Bridge::locate(&p)?;
                bridge::files_intact(&bridge.root)?;
                Some(bridge.identity)
            } else {
                None
            };
            return self.write(|tx|{
                let mut current=tx.get("projects",project)?;
                ensure!(n(&current,"connectorRevision")==a.version&&current["permission"]==p["permission"],"Project settings changed.");
                if a.enabled {
                    ensure!(crate::plugins::enabled(&current,"connector"),"Enable Connector in the matching project before connecting.");
                    crate::plugins::require_match(&current)?;
                    if !yes(&current,"connector") {
                        current["connectorRequiresMatch"]=json!(true);
                    }
                }
                if let Some(mut previous)=tx.find("approvals",s(&current,"connectorGrant"))?{
                    previous["status"]=json!("revoked");tx.put("approvals",&previous)?;
                }
                lookup::clear(tx,&mut current)?;
                sync::refresh_inputs(tx,project,true)?;
                current["connectorGrant"]=json!(request);current["connector"]=json!(a.enabled);current["connectorIdentity"]=json!(identity);current["connectorRevision"]=json!(a.version+1);
                current["connectorInterval"]=json!(a.interval);current["applyWriting"]=json!(a.enabled&&a.apply_writing);current["syncWriting"]=json!(a.enabled&&a.sync);current["feedback"]=json!(a.enabled&&a.notify);
                current["connectorDue"]=json!(0);current["connectorError"]=Value::Null;
                for mut e in tx.scoped("effects",project,None)?.into_iter().filter(|e|e["kind"]=="connector"&&e["status"]!="delivered"){
                    e["status"]=json!("hold");e["reason"]=json!("Connection permissions changed. Review before any new operation.");tx.put("effects",&e)?;
                }
                tx.put("projects",&current)?;
                tx.put("approvals",&json!({"id":request,"project":project,"operation":"connector","source":"desktop","status":if a.enabled{"active"}else{"revoked"},"revision":a.version+1,"at":now(),"root":hash(s(&p,"root")),"sync":a.sync,"applyWriting":a.apply_writing,"feedback":a.notify}))?;
                tx.audit(&json!({"project":project}),"Connector",if a.enabled{"Connection settings updated."}else{"Disconnected. Pending external effects held."})?;
                tx.put("connectorRequests",&json!({"id":request,"signature":signature,"result":true}))?;
                Ok(json!(true))
            });
        }
        self.require(project, Operation::ConnectorRead, false)?;
        let lock = self.project_gate(project)?;
        let _guard = lock
            .lock()
            .map_err(|_| anyhow::anyhow!("Connector check interrupted."))?;
        let bridge = Bridge::active(&p)?;
        let response = self.connector_operation(&p, &bridge, request, a)?;
        self.write(|tx| {
            tx.put(
                "connectorRequests",
                &json!({"id":request,"signature":signature,"result":response}),
            )
        })?;
        Ok(response)
    }

    fn connector_operation(
        &self,
        p: &Value,
        source: &dyn Source,
        request: &str,
        a: &ConnectorAction,
    ) -> Result<Value> {
        self.write(|tx| available(tx, p, n(p, "permission"), Operation::ConnectorRead))?;
        match a.op.as_str() {
            "refresh" => self.poll_connector(p, source, now()),
            "inspect" => self.detail(p, source, &a.item),
            "inspectChange" => self.write(|tx| {
                let revision = tx.get("writing", &a.item)?;
                ensure!(
                    revision["project"] == p["id"] && revision["kind"] == "revision",
                    "Choose a mapped revision in this project."
                );
                let data = tx.get("connectorPrivate", &a.item)?;
                ensure!(
                    data["project"] == p["id"]
                        && hash(serde_json::to_vec(&data["patch"])?) == s(&revision, "digest"),
                    "Writing comparison changed."
                );
                Ok(data["patch"].clone())
            }),
            "draft" | "reject" => self.proposal(p, a),
            "approveImpact" | "applyRevision" => {
                self.poll_connector(p, source, now())?;
                self.approve_impact(p, a, request)
            }
            "previewSync" => self.preview_sync(p, source, a),
            "applySync" | "sendProposal" | "feedback" | "claim" | "progress" | "blocked"
            | "ready" => self.deliver(p, source, request, a),
            "reconcile" => self.reconcile_connector(p, source, &a.item),
            _ => bail!(
                "Unsupported Connector operation. Only a writer in Connector can approve or complete writing."
            ),
        }
    }
    pub(crate) fn connector_pass(&self, force: bool) -> Result<()> {
        let projects = self.write(|tx| tx.list("projects"))?;
        for p in projects
            .into_iter()
            .filter(|p| crate::plugins::enabled(p,"connector") && yes(p, "connector") && (force || n(p, "connectorDue") <= now()))
        {
            if self.0.stopping.load(Ordering::Acquire) {
                break;
            }
            let project = s(&p, "id");
            let lock = self.project_gate(project)?;
            let Ok(_guard) = lock.try_lock() else {
                continue;
            };
            let result = (|| -> Result<()> {
                self.require(project, Operation::ConnectorRead, false)?;
                let bridge = Bridge::active(&p)?;
                self.poll_connector(&p, &bridge, now())?;
                self.reconcile_pending(&p, &bridge)?;
                Ok(())
            })();
            if let Err(error) = result {
                self.connector_failure(&p, &error.to_string(), now())?;
            }
        }
        Ok(())
    }
    fn connector_failure(&self, p: &Value, reason: &str, at: i64) -> Result<()> {
        self.write(|tx| {
            let mut current = tx.get("projects", s(p, "id"))?;
            if current["connectorRevision"] != p["connectorRevision"] || !yes(&current, "connector")
            {
                return Ok(());
            }
            let failure = n(&current, "connectorFailures").min(7) + 1;
            current["connectorFailures"] = json!(failure);
            current["connectorDue"] = json!(at + (15000i64 << failure).min(15 * 60000));
            let reason = safe(reason, 350);
            if current["connectorError"] != reason {
                tx.audit(
                    &json!({"project":p["id"]}),
                    "Connector needs attention",
                    &reason,
                )?;
            }
            current["connectorError"] = json!(reason);
            tx.put("projects", &current)
        })
    }
}

pub(crate) fn verified_release_bridge(project: &Value) -> Result<()> {
    Bridge::active(project).map(|_| ())
}

#[cfg(test)]
mod tests;
