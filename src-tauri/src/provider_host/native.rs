//! Windows "native" follows the worker. Preserve its permission and billing
//! identity but require the account evidence for the exact Astra selector.
use super::*;
use crate::{execution, settings, store::{Tx, s}};
use anyhow::ensure;

pub(crate) fn bind(offers: &[Evidence], selector: &str) -> Vec<Evidence> {
    let source = providers::astra_lanes()
        .find(|(_, effort)| *effort == selector)
        .map(|(id, _)| id);
    let mut result = Vec::with_capacity(offers.len() + 1);
    for e in offers.iter().filter(|e| e.lane != "native") {
        result.push(e.clone());
        if source == Some(e.lane.as_str()) {
            let mut native = e.clone();
            native.lane = "native".into();
            result.push(native);
        }
    }
    result
}

pub(crate) fn pending_selector(tx: &Tx, task: &Value, run: &Value, project: &Value) -> Result<String> {
    let mut task = task.clone();
    if task["resolvedMode"].is_null() || (task["role"] == "implementer" && task["astra"] == "auto") {
        execution::assign(tx, &mut task, run)?;
    }
    let prefs = settings::effective(&tx.get("settings", "global")?, project);
    Ok(settings::worker_selector(run, &task, &prefs))
}

#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Target {
    Worker { task: String, revision: i64 },
    Draft { mode: execution::Mode, effort: String, strategy: crate::strategy::Strategy },
}

pub(crate) fn preview(
    root: &Path, db: &Connection, mut query: Value, offers: &[Evidence], at: i64,
) -> Result<Value> {
    let Some(target) = query.as_object_mut().and_then(|q| q.remove("native")) else {
        // Without a worker context a generic route cannot claim readiness.
        return providers::settings_with_evidence(db, query, offers, at);
    };
    let tx = Tx(db.unchecked_transaction()?, root);
    let project = tx.get("projects", s(&query, "project"))?;
    let (task, run) = match serde_json::from_value::<Target>(target)? {
        Target::Worker { task, revision } => {
            let t = tx.get("tasks", &task)?;
            ensure!(t["revision"] == revision && t["project"] == project["id"]
                && t["run"] == query["job"] && t["role"] == query["role"]
                && t["worker"] == query["worker"],
                "Worker changed. Reopen its routing preview.");
            let run = tx.get("runs", s(&t, "run"))?;
            (t, run)
        }
        Target::Draft { mode, effort, strategy } => {
            // Assistant Auto is resolved locally from the brief before this IPC.
            ensure!(query["role"] != "assistant" || mode != execution::Mode::Auto,
                "Resolve the assistant mode before previewing.");
            (json!({"role":query["role"],"number":query["slot"]}),
             json!({"options":{"astra":mode,"effort":effort,"strategy":strategy}}))
        }
    };
    let selector = pending_selector(&tx, &task, &run, &project)?;
    let mut evidence = bind(offers, &selector);
    if project["trusted"] == true && project["permission"] == run["permission"] {
        providers::direct::bind_scope(&mut evidence, &run, &task);
    }
    let mut row = providers::settings_with_evidence(&tx.0, query, &evidence, at)?;
    row["nativeSelector"] = json!(selector);
    Ok(row)
}
