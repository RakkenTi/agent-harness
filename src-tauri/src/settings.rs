use crate::{
    Request,
    policy::{self, Operation},
    store::*,
};
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};

pub fn save(
    tx: &Tx,
    req: &Request,
    target: &str,
    key: &str,
    value: &Value,
    expected: i64,
    consent: bool,
) -> Result<Value> {
    let (collection, mut obj) = match target {
        "global" => ("settings", tx.get("settings", "global")?),
        "project" => ("projects", tx.get("projects", &req.project)?),
        task => {
            let row = tx.get("tasks", task)?;
            ensure!(
                row["project"] == req.project
                    && row["chat"] == req.chat
                    && row["branch"] == req.branch,
                "Choose a task in this conversation."
            );
            ("tasks", row)
        }
    };
    ensure!(
        n(&obj, "preferencesRevision") == expected,
        "Settings changed. Refresh before applying this change."
    );
    let global = target == "global";
    let task = collection == "tasks";
    if key == "pluginPackages" && !task {
        crate::plugins::manage(tx, &mut obj, target, value, consent)?;
        obj["preferencesRevision"] = json!(expected + 1);
        tx.put(collection, &obj)?;
        tx.audit(
            &json!({"project":req.project,"chat":req.chat}),
            "Plugins",
            &format!("{target} · {} {}", s(value, "op"), s(value, "id")),
        )?;
        return Ok(obj);
    }
    let int = |min, max| value.as_i64().is_some_and(|v| (min..=max).contains(&v));
    let one = |allowed: &[&str]| value.as_str().is_some_and(|v| allowed.contains(&v));
    let valid = match key {
        "plugins" if target == "project" => {
            let wants = yes(value, "extension") || yes(value, "connector");
            ensure!(!wants || consent, "Review this adapter in the main window.");
            crate::plugins::configure(tx, &obj, value)?;
            if !yes(value,"extension") || !yes(value,"connector") {
                crate::connector::lookup::clear(tx,&mut obj)?;
            }
            obj["extensionDigest"] = if wants {
                crate::extensions::metadata()["digest"].clone()
            } else {
                Value::Null
            };
            true
        }
        "denied" => {
            let list = serde_json::from_value::<Vec<Operation>>(value.clone())?;
            let old = if obj[key].is_null() {
                vec![]
            } else {
                serde_json::from_value::<Vec<Operation>>(obj[key].clone())?
            };
            ensure!(
                consent || old.iter().all(|op| list.contains(op)),
                "Review removal of these restrictions in the main window."
            );
            true
        }
        "priority" if task => one(&["low", "normal", "high", "urgent"]),
        "effort" if !task || obj["resolvedMode"] != "persistent" => {
            one(&["medium", "high", "xhigh", "max"])
        }
        "roleEffort" if !task => value.as_object().is_some_and(|v| {
            v.iter().all(|(key, level)| {
                matches!(
                    key.as_str(),
                    "critic"
                        | "planner"
                        | "researcher"
                        | "assistant"
                        | "implementer"
                        | "advisor"
                        | "lead"
                        | "teamLead"
                ) && matches!(level.as_str(), Some("medium" | "high" | "xhigh" | "max"))
            })
        }),
        "autoTools" | "toolUpdates" if !task => value.is_boolean() || (!global && value.is_null()),
        "updates" if global => one(&["auto", "notify", "manual"]),
        "workers" if !task => int(1, 32),
        "workerCpu" if global => int(10, 100),
        "renderSlots" if global => int(1, 4),
        "workerMinutes" if global => int(5, 360),
        "workerTokens" | "runTokens" if global => value.is_null() || int(0, 100_000_000),
        "threshold" if !task => int(0, 0) || int(50, 90),
        "resumeAssigned" | "resumeProactive" | "notify" | "keepAwake" | "pauseProactive"
            if global =>
        {
            value.is_boolean()
        }
        "textScale" if global => int(85, 160),
        "environment" | "usagePlan" if !task => {
            crate::background::limits::validate(key, value, global)?
        }
        _ => bail!("Unsupported setting for this scope."),
    };
    ensure!(valid, "Unsupported value for {key}.");
    if key == "denied" {
        let reason = "Access restrictions changed. Check the current scope before resuming.";
        if task {
            let run = tx.get("runs", s(&obj, "run"))?;
            ensure!(
                !crate::plan::for_run(tx, &run)?
                    .iter()
                    .any(|t| yes(t, "committing")),
                "Wait for integration to finish."
            );
            if crate::intent::active(s(&obj, "status")) {
                obj["revision"] = json!(n(&obj, "revision") + 1);
                obj["status"] = json!("blocked");
                obj["reason"] = json!(reason);
            }
        } else {
            for mut p in tx
                .list("projects")?
                .into_iter()
                .filter(|p| global || p["id"] == req.project)
            {
                policy::invalidate(tx, s(&p, "id"), reason)?;
                crate::connector::lookup::clear(tx,&mut p)?;
                p["permission"] = json!(n(&p, "permission") + 1);
                if !global {
                    obj = p;
                } else {
                    tx.put("projects", &p)?;
                }
            }
        }
    }
    if key == "pauseProactive" {
        crate::background::pause(tx, value.as_bool().unwrap_or(false))?;
    }
    if key == "updates" {
        crate::update::change_mode(tx, &mut obj)?;
    }
    obj[key] = value.clone();
    obj["preferencesRevision"] = json!(expected + 1);
    tx.put(collection, &obj)?;
    if task && key == "denied" {
        let mut r = tx.get("runs", s(&obj, "run"))?;
        crate::scheduler::aggregate(tx, &mut r)?;
    }
    tx.audit(
        &json!({"project":req.project,"chat":req.chat}),
        "Settings",
        &format!("{target} · {key} updated"),
    )?;
    Ok(obj)
}
pub fn effective(global: &Value, p: &Value) -> Value {
    let mut merged = global.clone();
    for key in [
        "threshold",
        "effort",
        "roleEffort",
        "usage",
        "performance",
        "reserve",
        "budget",
        "quotaUntil",
        "notify",
        "keepAwake",
    ] {
        if !p[key].is_null() {
            merged[key] = p[key].clone();
        }
    }
    merged
}
pub(crate) fn worker_selector(run: &Value, task: &Value, settings: &Value) -> String {
    if run["side"].is_object() {
        "medium".into()
    } else if task["resolvedMode"] == "persistent" {
        "persistent".into()
    } else {
        effort(run, task, settings)
    }
}
pub fn effort(run: &Value, task: &Value, settings: &Value) -> String {
    let role = s(task, "role");
    if yes(task,"ultra") && task["resolvedMode"]=="standard" {return "ultra".into();}
    let minimum=if crate::strategy::Strategy::of(run)==crate::strategy::Strategy::Quality
        && matches!(role,"implementer"|"critic"|"researcher") {"high"} else {"medium"};
    let levels = ["medium", "high", "xhigh", "max"];
    [
        minimum,
        s(settings, "effort"),
        s(&settings["roleEffort"], role),
        s(&run["options"], "effort"),
        s(task, "effort"),
    ]
    .into_iter()
    .filter(|v| levels.contains(v))
    .max_by_key(|v| levels.iter().position(|k| k == v))
    .unwrap_or("medium")
    .to_owned()
}
