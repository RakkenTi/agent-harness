//! Signed, project-scoped, offline extensions. Local approval pins the signing
//! identity. The manifest and MCP server can describe tools but cannot grant them.
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};
mod contributions;
mod discovery;
mod health;
#[cfg(windows)]
pub(crate) use health::verify_update_profile;
mod inline;
mod inputs;
mod lifecycle;
#[cfg(windows)]
pub(crate) use lifecycle::stop_for_global_safe_mode;
mod package;
mod panel;
mod protocol;
mod runner;
#[cfg(test)]
mod tests;
mod updates;

use package::Package;
const TABLE: &str = "CREATE TABLE IF NOT EXISTS offline_extensions(
    project TEXT NOT NULL, id TEXT NOT NULL, manifest TEXT NOT NULL, signer TEXT NOT NULL,
    package BLOB NOT NULL, previous BLOB, state TEXT NOT NULL, PRIMARY KEY(project,id))";
const STALE: &str = "This extension changed. Refresh before continuing.";

#[derive(Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Tool {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    inputs: Vec<inputs::Field>,
    #[serde(
        rename = "reviewApp",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    review_app: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    panel: Option<panel::Panel>,
}
// Signed text only. Extension entries never enter the editable library, the
// shared worker context or the MCP request by discovery or enablement.
#[derive(Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    kind: String,
    title: String,
    body: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    choices: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contribution: Option<contributions::Definition>,
}
impl Entry {
    fn describe(&self) -> Result<Value> {
        let mut entry = match &self.contribution {
            Some(definition) => definition.describe(self)?,
            None => crate::library::entry(&self.kind, &self.title, &self.body)?,
        };
        entry["id"] = json!(self.id);
        entry["choices"] = json!(self.choices);
        Ok(entry)
    }
    fn accepts(&self, values: &BTreeMap<String, String>) -> bool {
        !self.choices.is_empty()
            && values.iter().all(|(key, value)| {
                self.choices
                    .get(key)
                    .is_some_and(|options| options.contains(value))
            })
    }
}
#[derive(Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Manifest {
    api: u8,
    id: String,
    name: String,
    version: String,
    platform: String,
    sha256: String,
    description: String,
    #[serde(default)]
    skill: String,
    tools: Vec<Tool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    entries: Vec<Entry>,
}
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    #[serde(default)]
    runtime: lifecycle::Runtime,
    enabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    revoked: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    defaults: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tool_defaults: BTreeMap<String, BTreeMap<String, String>>,
    grants: BTreeSet<String>,
    limit: u16,
    day: i64,
    used: u16,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tool_limits: BTreeMap<String, u16>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tool_used: BTreeMap<String, u16>,
    previous: Option<String>,
    rev: String,
}
#[derive(Serialize)]
struct ToolUsage {
    used: u16,
    limit: Option<u16>,
    remaining: u16,
}
impl State {
    fn usage(&self, day: i64) -> (u16, u16) {
        if day > self.day {
            return (0, 0);
        }
        // Older installations only counted calls per package. Keep that
        // allowance spent without guessing which tool received the calls.
        let unassigned = self
            .tool_used
            .values()
            .fold(self.used, |n, used| n.saturating_sub(*used));
        (self.used, unassigned)
    }
    fn tool_usage(&self, tool: &str, day: i64) -> ToolUsage {
        let (total, unassigned) = self.usage(day);
        let used = if day > self.day {
            0
        } else {
            self.tool_used.get(tool).copied().unwrap_or(0)
        };
        let limit = self.tool_limits.get(tool).copied();
        let remaining = self.limit.saturating_sub(total);
        ToolUsage {
            used,
            limit,
            remaining: limit.map_or(remaining, |n| {
                remaining.min(n.saturating_sub(used).saturating_sub(unassigned))
            }),
        }
    }
    fn check_call(&self, tool: &str, day: i64) -> Result<()> {
        ensure!(
            self.limit <= 100 && self.usage(day).0 < self.limit,
            "Daily tool limit reached."
        );
        let usage = self.tool_usage(tool, day);
        ensure!(
            usage.used < 100 && usage.remaining > 0,
            "Daily limit reached for this tool."
        );
        Ok(())
    }
    fn charge(&mut self, tool: &str, day: i64) -> Result<()> {
        self.check_call(tool, day)?;
        if day > self.day {
            self.day = day;
            self.used = 0;
            self.tool_used.clear();
        }
        self.used += 1;
        *self.tool_used.entry(tool.to_owned()).or_default() += 1;
        Ok(())
    }
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Request {
    operation: String,
    op: String,
    pub project: String,
    pub permission: Option<i64>,
    composer: bool,
    #[serde(rename = "reviewApp")]
    review_app: bool,
    recipient: Option<discovery::Recipient>,
    id: String,
    digest: String,
    ticket: String,
    tool: String,
    text: String,
    arguments: Option<Value>,
    entry: String,
    values: BTreeMap<String, String>,
    limit: u16,
}
impl Request {
    pub fn lists(&self) -> bool {
        matches!(self.op.as_str(), "list" | "pause") && !self.composer
    }
    pub fn cleanup(&self) -> bool {
        matches!(self.op.as_str(), "remove" | "disable" | "revoke" | "cancel")
    }
}
fn usable(s: &str, max: usize) -> bool {
    !s.trim().is_empty()
        && s.len() <= max
        && !s.chars().any(|c| {
            (c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        && crate::secrets::redact(s) == s
}
fn approve(title: &str, text: String) -> Result<()> {
    let answer = rfd::MessageDialog::new()
        .set_title(title)
        .set_description(text)
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    ensure!(
        answer == rfd::MessageDialogResult::Yes,
        "Extension operation cancelled."
    );
    Ok(())
}
fn today() -> i64 {
    crate::provider_host::now() / 86_400_000
}

// Uninstall removes the executable, settings and grants. It must not create
// another daily allowance, even when followed by a different signing key.
// Keep only limits and counts, scoped to a local project and package ID.
fn removal_key(project: &str, id: &str) -> Result<String> {
    Ok(package::digest(&serde_json::to_vec(&(project, id))?))
}

fn retain_allowance(db: &Connection, r: &Request, state: &State) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS extension_daily_usage(
        scope TEXT PRIMARY KEY, day INTEGER NOT NULL, used INTEGER NOT NULL,
        ceiling INTEGER NOT NULL, calls TEXT NOT NULL, caps TEXT NOT NULL)",
    )?;
    let day = today();
    db.execute("DELETE FROM extension_daily_usage WHERE day < ?", [day])?;
    if state.usage(day).0 == 0 && state.limit >= 10 && state.tool_limits.is_empty() {
        db.execute(
            "DELETE FROM extension_daily_usage WHERE scope=?",
            [removal_key(&r.project, &r.id)?],
        )?;
        return Ok(());
    }
    let counts = if state.day < day {
        "{}".to_string()
    } else {
        serde_json::to_string(&state.tool_used)?
    };
    db.execute(
        "INSERT OR REPLACE INTO extension_daily_usage(scope,day,used,ceiling,calls,caps)
        VALUES(?,?,?,?,?,?)",
        params![
            removal_key(&r.project, &r.id)?,
            state.day.max(day),
            state.usage(day).0,
            state.limit,
            counts,
            serde_json::to_string(&state.tool_limits)?
        ],
    )?;
    Ok(())
}

fn remaining_allowance(db: &Connection, project: &str, id: &str, state: &mut State) -> Result<()> {
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='extension_daily_usage')",
        [], |row| row.get::<_,bool>(0)
    )? {
        return Ok(());
    }
    db.execute(
        "DELETE FROM extension_daily_usage WHERE day < ?",
        [state.day],
    )?;
    let key = removal_key(project, id)?;
    let mut query =
        db.prepare("SELECT day,used,ceiling,calls,caps FROM extension_daily_usage WHERE scope=?")?;
    let mut rows = query.query([key])?;
    if let Some(row) = rows.next()? {
        state.day = row.get(0)?;
        state.used = row.get(1)?;
        state.limit = state.limit.min(row.get(2)?);
        state.tool_used = serde_json::from_str(row.get_ref(3)?.as_str()?)?;
        state.tool_limits = serde_json::from_str(row.get_ref(4)?.as_str()?)?;
    }
    Ok(())
}
fn summary(p: &Manifest, s: &State, signer: &str) -> Result<Value> {
    let day = today();
    let (used, unassigned) = s.usage(day);
    let tools = p
        .tools
        .iter()
        .map(|tool| json!({"id":tool.id,"name":tool.name,"reviewApp":tool.review_app,
            "description":tool.description,"fieldCount":tool.inputs.len(),
            "panelTitle":tool.panel.as_ref().map(|panel| &panel.title),"usage":s.tool_usage(&tool.id, day)}))
        .collect::<Vec<_>>();
    let entries = p
        .entries
        .iter()
        .map(|entry| {
            let mut view = entry.describe()?;
            if let Some(saved) = s.defaults.get(&entry.id).filter(|v| entry.accepts(v)) {
                view["defaults"] = json!(saved);
            }
            Ok(view)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(
        json!({"id":p.id,"name":p.name,"version":p.version,"description":p.description,"skill":p.skill,
        "entries":entries,"revoked":s.revoked,"runtime":s.runtime,"quarantined":s.runtime.quarantined(),
        "tools":tools,"signer":signer,"enabled":s.enabled,"grants":s.grants,"limit":s.limit,
        "previous":s.previous,"used":used,"unassigned":unassigned,"digest":s.rev}),
    )
}
fn exists(db: &Connection) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='offline_extensions')",[],|row|row.get(0))?)
}
#[cfg(windows)]
pub(crate) fn revoke_project(db: &Connection, project: &str) -> Result<()> {
    updates::invalidate(project, None);
    // Use the same transaction as the project permission change. Never parse
    // packages or wait on the execution lock to revoke a running tool.
    if exists(db)? {
        db.execute(
            "UPDATE offline_extensions SET state=json_set(state,
                '$.enabled',json('false'),'$.grants',json('[]'),
                '$.revoked',json('true'),'$.rev',lower(hex(randomblob(16))))
             WHERE project=? AND CASE WHEN json_valid(state) THEN
                json_extract(state,'$.enabled') OR json_array_length(state,'$.grants')>0 END",
            [project],
        )?;
    }
    Ok(())
}
pub(crate) fn list(db: &Connection, project: &str) -> Result<Value> {
    let mut items = Vec::new();
    if exists(db)? {
        let mut q = db.prepare(
            "SELECT manifest,state,signer FROM offline_extensions WHERE project=? ORDER BY id",
        )?;
        let mut rows = q.query([project])?;
        while let Some(row) = rows.next()? {
            items.push(summary(
                &serde_json::from_str(&row.get::<_, String>(0)?)?,
                &serde_json::from_str(&row.get::<_, String>(1)?)?,
                &row.get::<_, String>(2)?,
            )?)
        }
    }
    Ok(json!({"items":items,"safeMode":lifecycle::suspended(db,project)?}))
}

fn install(
    db: &Connection,
    project: &str,
    raw: &[u8],
    pkg: &Package,
    rollback: Option<&Request>,
) -> Result<()> {
    ensure!(
        pkg.compatible(),
        "This package is incompatible with the current host."
    );
    lifecycle::require_ready(db, project)?;
    db.execute_batch(TABLE)?;
    let m = &pkg.manifest;
    let mut state = State {
        rev: uuid::Uuid::new_v4().to_string(),
        day: today(),
        limit: 10,
        ..Default::default()
    };
    let old: Option<(String, Vec<u8>, String)> = db
        .query_row(
            "SELECT signer,package,state FROM offline_extensions WHERE project=? AND id=?",
            params![project, m.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((signer, bytes, history)) = &old {
        let previous = Package::read(bytes)?;
        ensure!(
            signer == &pkg.signer && previous.signer == pkg.signer && previous.manifest.id == m.id,
            "This update does not match the pinned publisher."
        );
        let prev: State = serde_json::from_str(history)?;
        if let Some(r) = rollback {
            ensure!(
                r.id == m.id && r.digest == prev.rev && prev.previous.as_ref() == Some(&m.version),
                STALE
            );
        } else {
            ensure!(
                updates::newer(&m.version, &previous.manifest.version)?,
                "Select a newer version. Use rollback to restore a saved version."
            )
        }
        // Carry only explicit selections for identical signed templates. An
        // update cannot silently repurpose a saved answer for new instructions.
        for entry in &m.entries {
            if previous.manifest.entries.contains(entry)
                && let Some(values) = prev.defaults.get(&entry.id).filter(|v| entry.accepts(v))
            {
                state.defaults.insert(entry.id.clone(), values.clone());
            }
        }
        state.previous = Some(previous.manifest.version);
        for tool in &m.tools {
            if previous.manifest.tools.contains(tool)
                && let Some(values) = prev
                    .tool_defaults
                    .get(&tool.id)
                    .filter(|values| tool.accepts_choices(values))
            {
                state.tool_defaults.insert(tool.id.clone(), values.clone());
            }
        }
        state.limit = prev.limit;
        state.day = prev.day;
        state.used = prev.used;
        // A disabled update, temporary tool removal or rollback cannot
        // replenish calls. Limits are local restrictions keyed by tool ID.
        state.tool_used = prev.tool_used;
        state.tool_limits = prev.tool_limits;
        state.runtime = prev.runtime;
        state.runtime.clear_streak();
    } else {
        ensure!(rollback.is_none(), STALE);
        let count: i64 = db.query_row(
            "SELECT count(*) FROM offline_extensions WHERE project=?",
            [project],
            |r| r.get(0),
        )?;
        ensure!(count < 12, "Remove an extension before installing another.");
        remaining_allowance(db, project, &m.id, &mut state)?;
    }
    db.execute("INSERT OR REPLACE INTO offline_extensions(project,id,manifest,signer,package,previous,state) VALUES(?,?,?,?,?,?,?)",
        params![project,m.id,serde_json::to_string(m)?,pkg.signer,raw,old.map(|(_,b,_)|b),serde_json::to_string(&state)?])?;
    updates::invalidate(project, Some(&m.id));
    Ok(())
}
fn load(db: &Connection, r: &Request) -> Result<(Manifest, State, String)> {
    if !r.cleanup() && !matches!(r.op.as_str(), "health" | "reset" | "discard") {
        lifecycle::require_ready(db, &r.project)?;
    }
    let (m, s, key): (String, String, String) = db
        .query_row(
            "SELECT manifest,state,signer FROM offline_extensions WHERE project=? AND id=?",
            params![r.project, r.id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .context(STALE)?;
    let state: State = serde_json::from_str(&s)?;
    let manifest: Manifest = serde_json::from_str(&m)?;
    ensure!(state.rev == r.digest && manifest.id == r.id, STALE);
    if state.runtime.quarantined() {
        ensure!(
            !matches!(
                r.op.as_str(),
                "enable"
                    | "grant"
                    | "call"
                    | "check"
                    | "render"
                    | "preview"
                    | "propose"
                    | "toolForm"
                    | "toolDefaults"
                    | "defaults"
            ),
            lifecycle::QUARANTINED
        );
    }
    Ok((manifest, state, key))
}
fn check_tool_limit(m: &Manifest, r: &Request) -> Result<()> {
    ensure!(
        m.tools.iter().any(|t| t.id == r.tool),
        "Choose an installed tool."
    );
    ensure!(
        (r.op == "toolLimit" && (1..=100).contains(&r.limit))
            || (r.op == "clearToolLimit" && r.limit == 0),
        "Choose a daily tool limit from 1 to 100 or remove the separate limit."
    );
    Ok(())
}
fn change(db: &Connection, r: &Request) -> Result<String> {
    let (m, mut s, _) = load(db, r)?;
    match r.op.as_str() {
        "enable" => {
            s.enabled = true;
            s.revoked = false;
        }
        "disable" => {
            s.enabled = false;
            s.grants.clear()
        }
        "reset" => {
            s.enabled = false;
            s.grants.clear();
            s.defaults.clear();
            s.tool_defaults.clear();
        }
        "toolDefaults" => {
            let tool = inputs::selected(&m, &s, r)?;
            ensure!(
                tool.accepts_choices(&r.values),
                "Only signed choices can be saved."
            );
            if r.values.is_empty() {
                s.tool_defaults.remove(&r.tool);
            } else {
                s.tool_defaults.insert(r.tool.clone(), r.values.clone());
            }
        }
        "recover" => {
            ensure!(s.runtime.quarantined(), STALE);
            s.runtime.clear_streak();
            s.enabled = false;
            s.grants.clear();
        }
        "grant" => {
            ensure!(
                s.enabled && m.tools.iter().any(|t| t.id == r.tool),
                "Enable this extension and select an installed tool."
            );
            s.grants.insert(r.tool.clone());
        }
        "revoke" => {
            s.grants.remove(&r.tool);
        }
        "limit" => {
            ensure!(
                (1..=100).contains(&r.limit),
                "Choose a daily limit from 1 to 100."
            );
            s.limit = r.limit
        }
        "toolLimit" | "clearToolLimit" => {
            check_tool_limit(&m, r)?;
            if r.op == "toolLimit" {
                s.tool_limits.insert(r.tool.clone(), r.limit);
            } else {
                s.tool_limits.remove(&r.tool);
            }
        }
        "defaults" => {
            let entry = m
                .entries
                .iter()
                .find(|entry| entry.id == r.entry)
                .context(STALE)?;
            ensure!(
                s.enabled && entry.accepts(&r.values),
                "Enable the extension and choose a listed prompt default."
            );
            if r.values.is_empty() {
                s.defaults.remove(&r.entry);
            } else {
                s.defaults.insert(r.entry.clone(), r.values.clone());
            }
        }
        "remove" => {
            retain_allowance(db, r, &s)?;
            db.execute(
                "DELETE FROM offline_extensions WHERE project=? AND id=?",
                params![r.project, r.id],
            )?;
            updates::invalidate(&r.project, Some(&r.id));
            return Ok(String::new());
        }
        "call" => {
            ensure!(
                s.enabled && s.grants.contains(&r.tool) && m.tools.iter().any(|t| t.id == r.tool),
                "Tool is disabled."
            );
            s.charge(&r.tool, today())?;
        }
        _ => bail!("Unsupported extension operation."),
    }
    s.rev = uuid::Uuid::new_v4().to_string();
    db.execute(
        "UPDATE offline_extensions SET state=? WHERE project=? AND id=?",
        params![serde_json::to_string(&s)?, r.project, r.id],
    )?;
    updates::invalidate(&r.project, Some(&r.id));
    Ok(s.rev)
}

pub(crate) trait Host {
    fn with<T>(&self, request: &Request, run: impl FnOnce(&Connection) -> Result<T>) -> Result<T>;
}
pub(crate) fn dispatch(host: &impl Host, mut r: Request) -> Result<Value> {
    ensure!(package::key(&r.project), "Choose a project.");
    ensure!(
        r.arguments.is_none() || r.op == "call",
        "Unexpected arguments."
    );
    ensure!(
        !r.review_app || r.op == "call",
        "Select a granted tool first."
    );
    ensure!(
        (!r.composer || matches!(r.op.as_str(), "list" | "call"))
            && (r.recipient.is_none()
                || r.composer && r.op == "list"
                || matches!(r.op.as_str(), "preview" | "render" | "propose")),
        "Invalid extension scope."
    );
    if r.op == "list" {
        return host.with(&r, |db| {
            let mut view = discovery::view(db, &r)?;
            if !r.composer {
                lifecycle::attach_operation(&r, &mut view);
            }
            Ok(view)
        });
    }
    if r.op == "cancel" {
        return host.with(&r, |_| lifecycle::cancel(&r));
    }
    if r.op == "toolForm" {
        return inputs::form(host, &r);
    }
    if r.op == "discard" {
        return host.with(&r, |db| {
            load(db, &r)?;
            drop(updates::take(&r)?);
            list(db, &r.project)
        });
    }
    let _active = if (r.cleanup() && r.op != "remove")
        || matches!(
            r.op.as_str(),
            "pause" | "health" | "preview" | "render" | "propose"
        ) {
        None
    } else {
        Some(lifecycle::Operation::begin(&r.project)?)
    };
    if matches!(r.op.as_str(), "pause" | "resume") {
        if r.op == "resume" {
            host.with(&r, |db| {
                ensure!(lifecycle::suspended(db, &r.project)?, STALE);
                Ok(())
            })?;
            approve("Leave project safe mode?", "Resume signed extensions with their saved project settings and remaining grants. No tool will run automatically.".into())?;
        }
        return host.with(&r, |db| {
            lifecycle::safe_mode(db, &r.project, r.op == "pause")
        });
    }
    if r.op == "health" {
        return health::check(host, &r);
    }
    let mut answer = Value::Null;
    let message = if matches!(r.op.as_str(), "install" | "compare" | "update" | "rollback") {
        host.with(&r, |db| {
            lifecycle::require_ready(db, &r.project)?;
            if r.op != "install" {
                load(db, &r)?;
            }
            Ok(())
        })?;
        let mut raw = if r.op == "rollback" {
            host.with(&r, |db| {
                load(db, &r)?;
                Ok(db
                    .query_row(
                        "SELECT previous FROM offline_extensions WHERE project=? AND id=?",
                        params![r.project, r.id],
                        |row| row.get::<_, Vec<u8>>(0),
                    )
                    .context("No rollback available.")?)
            })?
        } else if r.op == "update" {
            updates::take(&r)?
        } else {
            package::pick()?
        };
        let pkg = Package::inspect(&raw)?;
        if matches!(r.op.as_str(), "install" | "compare") {
            let review = host.with(&r, |db| {
                let review = updates::compare(db, &r, &pkg, &mut raw)?;
                if let Some(comparison) = review {
                    let mut view = list(db, &r.project)?;
                    view["review"] = comparison;
                    return Ok(Some(view));
                }
                Ok(None)
            })?;
            if let Some(view) = review {
                return Ok(view);
            }
        }
        ensure!(
            pkg.compatible(),
            "This extension requires a different platform or extension API."
        );
        let m = &pkg.manifest;
        let contents = if m.tools.is_empty() {
            "Text only. No executable."
        } else {
            "Includes an isolated executable."
        };
        approve(
            "Trust this offline extension for this project?",
            format!(
                "{} {} · {}\n\n{}\n\nPublisher key SHA-256\n{}\n\n{contents} {} tools, {} draft entries. Check the fingerprint with the publisher. A signature verifies file integrity only. This package starts disabled and all previous grants are cleared.",
                m.name,
                m.version,
                m.id,
                m.description,
                pkg.signer,
                m.tools.len(),
                m.entries.len()
            ),
        )?;
        host.with(&r, |db| {
            if r.op == "update" {
                ensure!(r.id == m.id, STALE);
                load(db, &r)?;
            } else if r.op == "install" && exists(db)? {
                let installed: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM offline_extensions WHERE project=? AND id=?)",
                    params![r.project, m.id],
                    |row| row.get(0),
                )?;
                ensure!(!installed, STALE);
            }
            install(
                db,
                &r.project,
                &raw,
                &pkg,
                (r.op == "rollback").then_some(&r),
            )
        })?;
        if m.tools.is_empty() {
            "Installed. Enable to use these drafts in Local tools."
        } else {
            "Installed. Enable and grant only the tools you need."
        }
    } else {
        let (m, state, signer) = host.with(&r, |db| load(db, &r))?;
        let calling = r.op == "call";
        let rendering = matches!(r.op.as_str(), "render" | "preview" | "propose");
        if calling || rendering || r.op == "check" {
            ensure!(state.enabled, "Enable the extension before using it.");
            ensure!(
                rendering || !m.tools.is_empty(),
                "This package has no tools."
            );
            let session = (!rendering)
                .then(|| lifecycle::Session::begin(&r))
                .transpose()?;
            let mut arguments = Value::Null;
            if calling {
                let tool = m
                    .tools
                    .iter()
                    .find(|t| {
                        t.id == r.tool
                            && (!r.review_app || t.review_app)
                            && state.grants.contains(&t.id)
                    })
                    .context("Grant this tool first.")?;
                arguments = tool.arguments(&r)?;
                let preview = if tool.inputs.is_empty() {
                    r.text.clone()
                } else {
                    serde_json::to_string_pretty(&arguments)?
                };
                let day = today();
                state.check_call(&r.tool, day)?;
                let remaining = state.tool_usage(&r.tool, day).remaining;
                let app = if r.review_app {
                    "\n\nAlso request the local review app from this server. Only the built-in approved version can open. Its isolated view receives the approved input and tool result."
                } else {
                    ""
                };
                approve(
                    "Send these values to the isolated local tool?",
                    format!(
                        "{} {} · {}{app}\n\n{}\n\n{remaining} calls available for this tool today (UTC). This counts toward daily limits even on failure.",
                        m.name, m.version, r.tool, preview
                    ),
                )?;
            }
            if let Some(active) = &session {
                active.check()?;
            }
            let raw = host.with(&r, |db| {
                load(db, &r)?;
                Ok(db.query_row(
                    "SELECT package FROM offline_extensions WHERE project=? AND id=?",
                    params![r.project, r.id],
                    |row| row.get::<_, Vec<u8>>(0),
                )?)
            })?;
            let pkg = Package::read(&raw)?;
            ensure!(pkg.signer == signer && pkg.manifest == m, STALE);
            if calling {
                r.digest = host.with(&r, |db| {
                    session.as_ref().context(STALE)?.check()?;
                    change(db, &r)
                })?
            }
            let guard = || {
                if let Some(active) = &session {
                    active.check()?;
                }
                host.with(&r, |db| {
                    load(db, &r)?;
                    Ok(())
                })
            };
            if rendering {
                let entry = pkg
                    .manifest
                    .entries
                    .iter()
                    .find(|e| e.id == r.entry)
                    .context(STALE)?;
                return host.with(&r, |db| {
                    load(db, &r)?;
                    let recipient = discovery::recipient(db, &r)?;
                    contributions::present(entry, &pkg.manifest, &r, &state, &recipient)
                });
            }
            let started = std::time::Instant::now();
            let response = runner::run(
                &pkg.binary,
                &m,
                calling.then_some((r.tool.as_str(), &arguments, r.review_app)),
                &guard,
            );
            // Never charge a server strike for a refused approval, revoked
            // permission, cancellation, or a tool-level input error.
            guard()?;
            if !matches!(&response, Err(error) if error.is::<protocol::ToolRejected>()) {
                let quarantined = host.with(&r, |db| {
                    session.as_ref().context(STALE)?.check()?;
                    lifecycle::record(db, &r, response.is_ok())
                })?;
                ensure!(!quarantined, lifecycle::QUARANTINED);
            }
            answer = response?;
            if calling {
                "Tool completed."
            } else {
                answer["elapsedMs"] = json!(started.elapsed().as_millis() as u64);
                "Connection and tool definitions verified."
            }
        } else {
            if matches!(
                r.op.as_str(),
                "enable"
                    | "recover"
                    | "reset"
                    | "grant"
                    | "remove"
                    | "limit"
                    | "toolDefaults"
                    | "defaults"
                    | "toolLimit"
                    | "clearToolLimit"
            ) {
                ensure!(r.op != "grant" || package::key(&r.tool), "Invalid tool.");
                if matches!(
                    r.op.as_str(),
                    "enable" | "grant" | "recover" | "toolDefaults"
                ) {
                    health::require_current(host, &r, &m, &signer)?;
                }
                let action = match r.op.as_str() {
                    "enable" => "Enable offline extension".into(),
                    "recover" => "Verified package. Clear the failure streak and keep it disabled. Grants stay cleared. No tool will run.".into(),
                    "reset" => "Disable this extension and clear all tool grants, saved tool choices and draft defaults. Keep packages, daily limits and usage.".into(),
                    "toolDefaults" => {
                        let tool=inputs::selected(&m,&state,&r)?;
                        ensure!(tool.accepts_choices(&r.values),"Only signed choices can be saved.");
                        format!("Replace saved project choices for {} with {}. This does not start the tool or change its permissions.",r.tool,serde_json::to_string(&r.values)?)
                    }
                    "grant" => format!("Allow tool {}", r.tool),
                    "limit" => format!("Set the shared daily call limit to {}", r.limit),
                    "toolLimit" | "clearToolLimit" => {
                        check_tool_limit(&m, &r)?;
                        let setting = if r.op == "toolLimit" {
                            format!("Set the daily call limit for {} to {}.", r.tool, r.limit)
                        } else {
                            format!("Remove the separate daily limit for {}.", r.tool)
                        };
                        format!(
                            "{setting} The shared limit of {} still applies. Access and usage stay unchanged.",
                            state.limit
                        )
                    }
                    "defaults" => {
                        let entry = m
                            .entries
                            .iter()
                            .find(|entry| entry.id == r.entry)
                            .context(STALE)?;
                        ensure!(
                            state.enabled && entry.accepts(&r.values),
                            "Review project prompt defaults."
                        );
                        format!(
                            "Replace the saved draft defaults for {}. No tool access changes.",
                            entry.title
                        )
                    }
                    _ => "Remove package, grants, defaults and rollback copy. Today's call counts and tighter limits still apply if reinstalled today (UTC).".into(),
                };
                approve(
                    "Confirm project extension change",
                    format!(
                        "{action}\n{} {} · {}\nPublisher key SHA-256\n{signer}",
                        m.name, m.version, m.id
                    ),
                )?;
            }
            host.with(&r, |db| change(db, &r))?;
            "Project extension updated."
        }
    };
    let mut view = host.with(&r, |db| discovery::view(db, &r))?;
    view["message"] = json!(message);
    if r.op == "check" && answer["verified"] == true {
        answer["digest"] = json!(r.digest);
        view["check"] = answer;
    } else if !answer.is_null() {
        view["text"] = answer["text"].take();
        if answer["table"].is_object() {
            view["table"] = answer["table"].take();
        }
        if answer["inline"].is_object() {
            view["inline"] = answer["inline"].take();
        }
        if r.review_app && answer["reviewApp"] == true {
            view["reviewApp"] = json!({"digest":r.digest,"tool":r.tool});
            if answer["panel"].is_object() {
                view["reviewApp"]["panel"] = answer["panel"].take();
            }
        }
    }
    Ok(view)
}
