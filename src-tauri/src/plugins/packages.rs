//! Packages are immutable resources in the verified application, never paths
//! or manifests supplied by projects, settings, models or the webview.
use super::*;
use anyhow::{Context, bail};
use semver::{Version, VersionReq};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

pub(crate) const API: u32 = 1;
pub(crate) const PORTABLE: &str = "local.portable/paths";
const INVENTORY: &str = "local.inventory";
const PATHS: &str = "local.portable";
const KEY: &str = "pluginPackages";
const INDEX: &[(&str, &str, &str, &str)] = &[
    (
        INVENTORY,
        "1.0.0",
        "10417ee91cf462db2f4c69da5e2f5f8ec6f9df75646276b9212ee22cf15145ac",
        include_str!("../../../src/plugin-packages/local.inventory-1.0.0.json"),
    ),
    (
        INVENTORY,
        "1.1.0",
        "00a720e2f1a46a7db6e6f94aafb340882b72a72a0be6ea375fd163657a8205a9",
        include_str!("../../../src/plugin-packages/local.inventory-1.1.0.json"),
    ),
    (
        PATHS,
        "1.0.0",
        "f58579c3f5de96e7675335a5543969da94d804e13ceeba2ba657fcd77c4fd795",
        include_str!("../../../src/plugin-packages/local.portable-1.0.0.json"),
    ),
];

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Manifest {
    id: String,
    version: String,
    publisher: String,
    name: String,
    description: String,
    api: [u32; 2],
    os: Vec<String>,
    tools: Vec<String>,
    dependencies: BTreeMap<String, String>,
    conflicts: Vec<String>,
    permissions: Vec<String>,
    entry_points: Vec<String>,
    activation: String,
    settings: Schema,
    migration: String,
    uninstall: String,
}
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Schema {
    limit: [i64; 3],
}
impl Manifest {
    fn compatible(&self) -> Result<()> {
        let [lo, hi, default] = self.settings.limit;
        ensure!(
            self.api[0] <= API
                && API <= self.api[1]
                && self.os.iter().any(|v| v == "windows")
                && self.tools.is_empty(),
            "{} requires another host. Restore a compatible package.",
            self.id
        );
        ensure!(
            self.publisher == "Agent Harness"
                && self.activation == "explicit"
                && self.migration == "retain-limit"
                && self.uninstall == "remove-settings-retain-evidence"
                && self.name.len() <= 64
                && self.description.len() <= 512
                && lo > 0
                && hi <= 240
                && (lo..=hi).contains(&default),
            "Unsupported package contract."
        );
        let valid = match self.id.as_str() {
            INVENTORY if self.version == "1.0.0" => {
                self.permissions == ["task-metadata"]
                    && self.entry_points == ["inventory", "progress", "review-draft"]
                    && hi <= 50
            }
            INVENTORY => {
                self.permissions == ["task-metadata", "artifact-metadata"]
                    && self.entry_points
                        == ["inventory", "progress", "review-draft", "artifact-list"]
                    && hi <= 50
            }
            PATHS => {
                self.permissions == ["changed-paths"] && self.entry_points == ["portable-paths"]
            }
            _ => false,
        };
        ensure!(valid, "Unsupported contribution or permissions.");
        Version::parse(&self.version)?;
        Ok(())
    }
}
fn package(id: &str, version: &str) -> Result<(Manifest, &'static str)> {
    let &(_, _, digest, bytes) = INDEX
        .iter()
        .find(|&&(key, v, ..)| key == id && v == version)
        .context("Package unavailable. Select a version from this application's local catalog.")?;
    ensure!(
        bytes.len() <= 8192 && hash(bytes) == digest,
        "Package integrity check failed. Restore the verified host."
    );
    let m: Manifest = serde_json::from_str(bytes)?;
    ensure!(
        m.id == id && m.version == version,
        "Package identity mismatch."
    );
    m.compatible()?;
    Ok((m, digest))
}

fn resolve(graph: &BTreeMap<String, Manifest>) -> Result<()> {
    let mut ready = BTreeSet::new();
    for m in graph.values() {
        for key in &m.conflicts {
            ensure!(
                !graph.contains_key(key),
                "Remove {key} before installing {}.",
                m.id
            );
        }
        for (key, range) in &m.dependencies {
            let dep = graph.get(key).with_context(|| {
                format!(
                    "{} requires {key} {range}. Install and enable it first.",
                    m.id
                )
            })?;
            ensure!(
                VersionReq::parse(range)?.matches(&Version::parse(&dep.version)?),
                "Install {key} {range} for {}.",
                m.id
            );
        }
    }
    while ready.len() < graph.len() {
        let count = ready.len();
        for m in graph.values() {
            if m.dependencies.keys().all(|k| ready.contains(k)) {
                ready.insert(m.id.clone());
            }
        }
        ensure!(
            ready.len() > count,
            "Dependency cycle. Remove the conflicting package or revert the update."
        );
    }
    Ok(())
}

fn installed(row: &Value, id: &str) -> Result<Manifest> {
    let (m, digest) = package(id, s(row, "version"))?;
    let [min, max, _] = m.settings.limit;
    ensure!(
        row["digest"] == digest
            && row["enabled"].is_boolean()
            && (min..=max).contains(&n(row, "limit")),
        "{id} quarantined. Uninstall it or use safe mode."
    );
    Ok(m)
}

// Trial startup runs this against the candidate's embedded catalog, before
// acknowledging health. Include disabled packages and saved rollback slots.
pub(crate) fn compatible_profile(global: &Value) -> Result<()> {
    if global[KEY].is_null() {
        return Ok(());
    }
    let mut graph = BTreeMap::new();
    for (id, row) in global[KEY]
        .as_object()
        .context("Invalid plugin settings.")?
    {
        graph.insert(id.clone(), installed(row, id)?);
        if !row["previous"].is_null() {
            installed(&row["previous"], id)?;
        }
    }
    resolve(&graph)?;
    graph.retain(|id, _| yes(&global[KEY][id], "enabled"));
    resolve(&graph)
}

fn effective(global: &Value, p: &Value) -> Result<Value> {
    let mut out = json!({});
    if yes(global, "pluginSafeMode") {
        return Ok(out);
    }
    let mut graph = BTreeMap::new();
    let rows = &global[KEY];
    if rows.is_null() {
        return Ok(out);
    }
    for (id, row) in rows
        .as_object()
        .context("Invalid package storage. Use safe mode.")?
    {
        if row["enabled"] == false || yes(&p["pluginDenied"], id) {
            continue;
        }
        let m = installed(row, id)?;
        graph.insert(id.clone(), m);
        out[id] = json!({"version":row["version"],"digest":row["digest"],"limit":row["limit"]});
    }
    resolve(&graph)?;
    Ok(out)
}

pub(crate) fn pin_for(tx: &Tx, p: &Value) -> Result<Value> {
    let mut pin = pin(p)?;
    let packages = effective(&tx.get("settings", "global")?, p)?;
    if packages != json!({}) {
        pin["packages"] = packages;
    }
    Ok(pin)
}
pub(crate) fn recheck(tx: &Tx, p: &Value, run: &Value) -> Result<()> {
    if run["pluginPin"].is_object() {
        ensure!(
            run["pluginPin"] == pin_for(tx, p)?,
            "Required plugin configuration changed. Restore the pinned version and settings or start a new run."
        );
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    api: u32,
    op: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    limit: Option<i64>,
}
fn parse(target: &str, value: &Value) -> Result<Change> {
    let c: Change = serde_json::from_value(value.clone())?;
    let valid = match (target, c.op.as_str()) {
        ("global", "safe" | "resume") => c.id.is_empty(),
        ("global", "install" | "update" | "revert") => {
            package(&c.id, &c.version)?;
            true
        }
        ("global", "enable" | "disable" | "uninstall" | "reset" | "limit")
        | ("project", "deny" | "inherit") => INDEX.iter().any(|e| e.0 == c.id),
        _ => false,
    };
    ensure!(
        valid && c.api == API && c.version.len() <= 20,
        "Unsupported plugin request."
    );
    Ok(c)
}
pub(crate) fn prompt(target: &str, value: &Value) -> Result<Option<String>> {
    let c = parse(target, value)?;
    if matches!(c.op.as_str(), "disable" | "deny" | "safe") {
        return Ok(None);
    }
    let details = if matches!(c.op.as_str(), "install" | "update" | "revert") {
        let (m, _) = package(&c.id, &c.version)?;
        format!(
            "\n{} {} · {}\n{}\nAccess · {}",
            m.name,
            m.version,
            m.publisher,
            m.description,
            m.permissions.join(", ")
        )
    } else {
        String::new()
    };
    Ok(Some(format!(
        "Apply plugin change to {target} settings?\n\n{} {}{details}\n\nProject denials still apply. No external code is loaded.",
        c.op, c.id
    )))
}

fn edit(obj: &mut Value, c: &Change) -> Result<()> {
    let id = c.id.as_str();
    match c.op.as_str() {
        "safe" | "resume" => obj["pluginSafeMode"] = json!(c.op == "safe"),
        "deny" | "inherit" => {
            obj["pluginDenied"][id] = json!(c.op == "deny");
            if c.op == "deny" && id == INVENTORY {
                obj["pluginDenied"][PATHS] = json!(true);
            }
            if c.op == "inherit" && id == PATHS {
                ensure!(
                    !yes(&obj["pluginDenied"], INVENTORY),
                    "Allow inventory in this project first."
                );
            }
        }
        "install" | "update" | "revert" => {
            let (m, digest) = package(id, &c.version)?;
            let current = &obj[KEY][id];
            let mut next = json!({"version":m.version,"digest":digest,"enabled":false,"limit":m.settings.limit[2]});
            match c.op.as_str() {
                "install" => ensure!(current.is_null(), "Already installed."),
                "update" => {
                    let old = installed(current, id)?;
                    ensure!(
                        Version::parse(&m.version)? > Version::parse(&old.version)?,
                        "Use revert to restore the previous version."
                    );
                    next["enabled"] = current["enabled"].clone();
                    next["limit"] = current["limit"].clone();
                    next["previous"] = json!({"version":old.version,"digest":current["digest"],"enabled":current["enabled"],"limit":current["limit"]});
                }
                _ => {
                    let prev = &current["previous"];
                    ensure!(prev["version"] == c.version, "Rollback snapshot changed.");
                    installed(prev, id)?;
                    next = prev.clone();
                    // Never restore an enable grant revoked since the update.
                    if !yes(current, "enabled") {
                        next["enabled"] = json!(false);
                    }
                }
            }
            obj[KEY][id] = next;
        }
        "uninstall" => {
            obj[KEY]
                .as_object_mut()
                .and_then(|o| o.remove(id))
                .context("Package not installed.")?;
        }
        "enable" | "disable" => {
            installed(&obj[KEY][id], id)?;
            obj[KEY][id]["enabled"] = json!(c.op == "enable");
            if c.op == "disable" && id == INVENTORY && obj[KEY][PATHS].is_object() {
                obj[KEY][PATHS]["enabled"] = json!(false);
            }
        }
        "reset" | "limit" => {
            let m = installed(&obj[KEY][id], id)?;
            let limit = if c.op == "reset" {
                m.settings.limit[2]
            } else {
                c.limit.context("Supply a numeric limit.")?
            };
            obj[KEY][id]["limit"] = json!(limit);
        }
        _ => bail!("Unsupported plugin change."),
    }
    if c.op == "uninstall" && yes(obj, "pluginSafeMode") {
        // Permit one damaged slot at a time to be removed in safe mode.
        ensure!(
            id != INVENTORY || obj[KEY][PATHS].is_null(),
            "Uninstall Portable filenames first."
        );
    } else if !matches!(c.op.as_str(), "safe" | "deny" | "inherit") {
        compatible_profile(obj)?;
    }
    Ok(())
}

pub(crate) fn manage(
    tx: &Tx,
    obj: &mut Value,
    target: &str,
    value: &Value,
    consent: bool,
) -> Result<()> {
    let c = parse(target, value)?;
    ensure!(
        consent || prompt(target, value)?.is_none(),
        "Confirm this plugin change in the main window."
    );
    let mut next = obj.clone();
    edit(&mut next, &c)?;
    let revoke = matches!(c.op.as_str(), "safe" | "deny" | "disable");
    let global = target == "global";
    let settings = tx.get("settings", "global")?;
    let projects = tx.list("projects")?;
    for p in projects
        .iter()
        .filter(|p| global || p["id"] == obj["id"])
    {
        let before = effective(&settings, p);
        let after = if global {
            effective(&next, p)
        } else {
            effective(&settings, &next)
        };
        if before.is_ok() && before.as_ref().ok() == after.as_ref().ok() {
            continue;
        }
        if !revoke {
            after?;
            ensure!(
                !tx.scoped("runs", s(p, "id"), None)?
                    .iter()
                    .any(|r| crate::intent::active(s(r, "status"))),
                "Wait for active runs in {} before changing packages.",
                s(p, "name")
            );
        } else {
            ensure!(
                !tx.scoped("tasks", s(p, "id"), None)?
                    .iter()
                    .any(|t| yes(t, "committing")),
                "An integration is committing. Wait for its transaction to finish."
            );
        }
    }
    if c.op == "safe" {
        for p in &projects {
            crate::addons::stop_for_global_safe_mode(s(p, "id"));
        }
    }
    *obj = next;
    Ok(())
}
pub(crate) fn requirements(run: &Value, out: &mut BTreeSet<String>) {
    if !run["pluginPin"]["packages"][PATHS].is_null() {
        out.insert(PORTABLE.into());
    }
}
pub(crate) fn verify_paths(run: &Value, paths: &[String]) -> Result<String> {
    let start = Instant::now();
    let row = &run["pluginPin"]["packages"][PATHS];
    let (m, digest) = package(PATHS, s(row, "version"))?;
    let limit = n(row, "limit");
    let [min, max, _] = m.settings.limit;
    ensure!(
        row["digest"] == digest && (min..=max).contains(&limit),
        "Restore the pinned portable filename verifier."
    );
    ensure!(
        (1..=4096).contains(&paths.len()),
        "Portable filename check requires 1–4096 paths."
    );
    let mut seen = BTreeSet::new();
    for path in paths {
        ensure!(
            start.elapsed() < Duration::from_millis(250),
            "Portable filename check timed out."
        );
        ensure!(
            path.len() <= 4 * limit as usize
                && path.encode_utf16().count() <= limit as usize
                && !path.contains(['<', '>', ':', '"', '\\', '|', '?', '*'])
                && !path.chars().any(char::is_control)
                && path
                    .split('/')
                    .all(|part| !part.is_empty() && !part.ends_with([' ', '.']))
                && seen.insert(path.to_lowercase()),
            "Portable filename check failed. Remove case collisions, unsupported characters or paths over {limit} UTF-16 units."
        );
    }
    Ok(format!(
        "Portable filenames v{} checked {} unique changed paths with a {limit} UTF-16 unit limit.",
        m.version,
        paths.len()
    ))
}

#[cfg(test)]
mod tests;
