//! Bundled tools and separately reviewed local adapters share project scope and run pins.
use crate::policy::{Operation, Policy};
use crate::store::*;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::path::Path;
pub(crate) mod awareness;
pub(crate) mod editors;
mod packages;
pub(crate) mod setup;
pub(crate) use packages::{
    API, PORTABLE, compatible_profile, manage, pin_for, prompt, recheck, requirements, verify_paths,
};
const CATALOG: &str = include_str!("../../src/plugins.json");

pub(crate) use crate::extensions::detect as extension_files;
pub(crate) fn require_match(p: &Value) -> Result<()> {
    let _held = crate::projects::identity::pin(p)?;
    ensure!(
        yes(p, "trusted") && !yes(p, "personal") && extension_files(Path::new(s(p, "root"))),
        "Extension requires its trusted project folder. Check the source files and refresh the project."
    );
    Ok(())
}

pub(crate) fn enabled(p: &Value, name: &str) -> bool {
    let flag = p["plugins"][name].as_bool();
    match name {
        "extension" => {
            yes(p, "trusted")
                && !yes(p, "personal")
                && yes(p, "extensionMatch")
                && crate::extensions::authorized(p)
                && flag.unwrap_or(false)
        }
        "connector" => {
            enabled(p, "extension")
                && crate::extensions::connector().is_ok()
                && flag.unwrap_or(false)
        }
        "godot" => p["kind"] == "Godot" && flag.unwrap_or(true),
        "roblox" => p["kind"] == "Roblox" && !yes(p, "personal") && flag.unwrap_or(true),
        "blender" | "files" => flag.unwrap_or(true),
        _ => false,
    }
}
pub(crate) fn pin(p: &Value) -> Result<Value> {
    let mut map = json!({});
    for m in serde_json::from_str::<Vec<Value>>(CATALOG)? {
        let key = s(&m, "id");
        ensure!(
            m["api"] == API && map.get(key).is_none(),
            "Incompatible bundled plugin."
        );
        if enabled(p, key) {
            map[key] = m["version"].clone();
        }
    }
    if enabled(p, "extension") {
        let info = crate::extensions::metadata();
        map["extension"] = info["version"].clone();
        if enabled(p, "connector") {
            map["connector"] = info["version"].clone();
        }
        return Ok(json!({"versions":map,"manifest":hash(CATALOG),"provider":info["digest"]}));
    }
    Ok(json!({"versions":map,"manifest":hash(CATALOG)}))
}

pub(crate) fn worker_context(
    text: &mut String,
    project: &Value,
    run: &Value,
    role: &str,
    cards: Option<Value>,
) -> Result<()> {
    if yes(run, "editing")
        && run["pluginPin"]["versions"]["extension"].is_string()
        && matches!(role, "planner" | "implementer" | "critic")
    {
        ensure!(
            enabled(project, "extension"),
            "Extension was disabled. Recheck this assignment."
        );
        require_match(project)?;
        text.push_str(crate::extensions::instructions()?);
        text.push('\n');
    }
    if let Some(inputs) = cards {
        ensure!(
            enabled(project, "connector"),
            "Connector was disabled. Recheck the linked sources."
        );
        text.push_str(&crate::extensions::connector()?.guidance);
        text.push('\n');
        text.push_str(
            &inputs["sources"]
                .to_string()
                .chars()
                .take(32000)
                .collect::<String>(),
        );
        text.push('\n');
    }
    Ok(())
}
fn validate(value: &Value, p: &Value) -> Result<()> {
    let mut next = p.clone();
    let list = serde_json::from_str::<Vec<Value>>(CATALOG)?;
    ensure!(
        value
            .as_object()
            .is_some_and(|obj| obj.iter().all(|(k, v)| v.is_boolean()
                && (list.iter().any(|m| m["id"] == *k)
                    || matches!(k.as_str(), "extension" | "connector")))),
        "Choose a bundled plugin."
    );
    next["plugins"] = value.clone();
    next["extensionDigest"] = crate::extensions::metadata()["digest"].clone();
    ensure!(
        !yes(value, "extension") || enabled(&next, "extension"),
        "Only a trusted Extension project can enable this integration."
    );
    ensure!(
        !yes(value, "connector") || enabled(&next, "connector"),
        "Enable Extension first."
    );
    ensure!(
        !yes(p, "connector") || enabled(&next, "connector"),
        "Disconnect Connector before disabling this integration."
    );
    Ok(())
}
pub(crate) fn configure(tx: &Tx, p: &Value, value: &Value) -> Result<bool> {
    if yes(p, "connector") && !crate::extensions::authorized(p) {
        anyhow::bail!(
            "Disconnect the previous provider before granting a different version access."
        );
    }
    validate(value, p)?;
    if yes(value, "extension") || yes(value, "connector") {
        let policy = Policy::load(tx, p, None)?;
        ensure!(policy.trusted, "Review the project trust grant first.");
        policy.require(Operation::Read, true)?;
        require_match(p)?;
    }
    let mut next = p.clone();
    next["plugins"] = value.clone();
    next["extensionDigest"] = crate::extensions::metadata()["digest"].clone();
    let old = pin(p)?;
    let new = pin(&next)?;
    if old != new {
        let revoke = new["versions"]
            .as_object()
            .unwrap()
            .keys()
            .all(|id| old["versions"][id].is_string());
        ensure!(
            !tx.scoped("runs", s(p, "id"), None)?.iter().any(|r| {
                crate::intent::active(s(r, "status")) && (!revoke || !r["pluginPin"].is_object())
            }),
            "Wait for active runs to finish before enabling plugins."
        );
        ensure!(
            !tx.scoped("tasks", s(p, "id"), None)?
                .iter()
                .any(|t| yes(t, "committing")),
            "An integration is committing. Wait for its transaction to finish."
        );
    }
    Ok(true)
}
#[test]
fn generic_projects_cannot_activate_private_adapters_by_marker() {
    let p = json!({"kind":"Godot","trusted":true});
    assert!(enabled(&p, "godot") && !enabled(&p, "extension") && !enabled(&p, "connector"));
    assert!(validate(&json!({"unknown":true}), &p).is_err());
    assert!(validate(&json!({"connector":true}), &p).is_err());
    assert!(validate(&json!({"extension":true,"connector":true}), &p).is_err());
    assert!(
        validate(
            &json!({"extension":true}),
            &json!({"trusted":true,"extensionMatch":true})
        )
        .is_err()
    );
    assert!(pin(&p).unwrap()["versions"]["blender"].is_string());
}
