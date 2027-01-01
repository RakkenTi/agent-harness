//! Application updates never use project commands, a loopback server or an
//! elevated installer. The current executable also contains a small, hidden
//! recovery entry point for replacement after Windows releases the launcher.
mod files;
pub(crate) mod idle;
mod lifecycle;
mod runner;
use crate::{
    Harness,
    artifacts::digest,
    broker,
    feed::{self, Channel, Feed, Release},
    process, projects, storage,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
pub use runner::entry;
pub(crate) use runner::{check_id, profile};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant},
};

const INTERACTIVE_DELAY: i64 = if cfg!(feature = "rehearsal") {
    8_000
} else {
    120_000
};
const CHECK_INTERVAL: i64 = 6 * 60 * 60 * 1000;
const RETRY: i64 = 30 * 60 * 1000;
const DEFER: i64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
enum Phase {
    Prepared,
    Replacing,
    Testing,
    Restoring,
    Healthy,
    Recovered,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Journal {
    #[serde(default, skip_serializing_if = "Channel::stable")]
    channel: Channel,
    id: String,
    profile: PathBuf,
    launcher: PathBuf,
    phase: Phase,
    tray: bool,
    protocol: i64,
    schema: i64,
    helper: bool,
    sequence: i64,
    backup: String,
    #[serde(default, skip_serializing_if = "feed::legacy")]
    from_series: u32,
    #[serde(default, skip_serializing_if = "feed::legacy")]
    to_series: u32,
    from: String,
    to: String,
    original: String,
    target: String,
    rollback: Option<String>,
    result: String,
    at: i64,
}
impl Journal {
    fn done(&self) -> bool {
        matches!(self.phase, Phase::Healthy | Phase::Recovered)
    }
    fn step(&mut self, phase: Phase) -> Result<()> {
        use Phase::*;
        ensure!(
            matches!(
                (&self.phase, &phase),
                (Prepared, Replacing | Restoring | Recovered)
                    | (Replacing, Testing | Restoring)
                    | (Testing, Healthy | Restoring)
                    | (Restoring, Restoring | Recovered)
            ),
            "The maintenance step is no longer valid."
        );
        let mut next = self.clone();
        next.phase = phase;
        next.at = now();
        files::advance_journal(self, &next)?;
        *self = next;
        Ok(())
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Command {
    pub op: String,
    pub id: String,
    #[serde(default)]
    pub version: String,
    pub channel: Option<Channel>,
    pub after: Option<AfterRun>,
    pub digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_series: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_ticket: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AfterRun {
    run: String,
    project: String,
    chat: String,
    branch: String,
    revision: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    permission: Option<i64>,
}
impl AfterRun {
    fn current(&self, tx: &Tx) -> Result<Option<Value>> {
        for key in [&self.run, &self.project, &self.chat, &self.branch] {
            valid_id(key)?;
        }
        let Some(permission) = self.permission else { return Ok(None) };
        let Some(project) = tx.find("projects", &self.project)? else { return Ok(None) };
        let Some(chat) = tx.find("chats", &self.chat)? else { return Ok(None) };
        if project["permission"] != permission || chat["project"] != self.project
            || chat["branch"] != self.branch || yes(&chat, "archived") {
            return Ok(None);
        }
        Ok(tx.find("runs", &self.run)?.filter(|r| {
            r["project"] == self.project
                && r["permission"] == permission
                && r["chat"] == self.chat
                && r["branch"] == self.branch
                && r["revision"] == self.revision
        }))
    }
}
fn selected(row: &Value) -> Result<Channel> {
    Ok(match row.get("channel") {
        None => Channel::Stable,
        Some(v) => serde_json::from_value(v.clone())?,
    })
}
fn after_wait(tx: &Tx, row: &Value) -> Result<Option<&'static str>> {
    if row["after"].is_null() {
        return Ok(None);
    }
    let after: AfterRun = serde_json::from_value(row["after"].clone())?;
    let Some(run) = after.current(tx)? else {
        return Ok(Some(
            "The selected run changed. Cancel and choose a new update request.",
        ));
    };
    if row["approved"] != row["pending"]["version"]
        || row["approvedDigest"] != row["pending"]["artifact"]["sha256"]
        || !row["approvedDigest"].is_string()
    {
        return Ok(Some(
            "The approved release changed. Review the new release before installing.",
        ));
    }
    if run["status"] == "completed" {
        let tasks = crate::plan::for_run(tx, &run)?;
        if tasks.is_empty() || tasks.iter().any(|t| t["status"] != "completed") {
            return Ok(Some("The selected run has unfinished work. Check Activity or cancel the update request."));
        }
    }
    let accepted = if yes(&run, "editing") || run["commit"].is_string() {
        run["technical"] == "verified" && matches!(s(&run, "user"), "accepted" | "not_required")
    } else {
        matches!(s(&run, "technical"), "pending" | "verified") && matches!(
            s(&run, "user"),
            "" | "pending" | "not_required" | "accepted"
        )
    };
    Ok(match s(&run, "status") {
        "completed" if accepted => None,
        "working" | "queued" | "verifying" => {
            Some("Waiting for the selected run to complete successfully.")
        }
        _ => {
            Some("The selected run has not succeeded. Check Activity or cancel the update request.")
        }
    })
}
fn clear_request(row: &mut Value) {
    for key in [
        "after",
        "approvedDigest",
        "approved",
        "staged",
        "rollback",
        "waiting",
    ] {
        row[key] = Value::Null;
    }
}
fn status(tx: &Tx) -> Result<Value> {
    Ok(tx
        .find("updates", "app")?
        .unwrap_or_else(|| json!({"id":"app","history":[],"quarantined":[]})))
}
fn summarize(row: &mut Value, message: &str) {
    let msg = crate::secrets::redact(message)
        .chars()
        .take(500)
        .collect::<String>();
    let mut history = row["history"].as_array().cloned().unwrap_or_default();
    if history.first().is_none_or(|item| item["message"] != msg) {
        history.insert(0, json!({"at":now(),"message":msg}));
        history.truncate(10);
    }
    row["result"] = json!(msg);
    row["history"] = json!(history);
}
fn pending(tx: &Tx, enabled: bool) -> Result<()> {
    let mut settings = tx.get("settings", "global")?;
    if yes(&settings, "maintenancePending") != enabled {
        settings["maintenancePending"] = json!(enabled);
        tx.put("settings", &settings)?;
    }
    Ok(())
}
fn defer(tx: &Tx, until: i64, why: &str) -> Result<()> {
    let mut row = status(tx)?;
    row["until"] = json!(until);
    row["waiting"] = Value::Null;
    summarize(&mut row, why);
    pending(tx, false)?;
    tx.put("updates", &row)
}
pub(crate) fn change_mode(tx: &Tx, settings: &mut Value) -> Result<()> {
    settings["maintenancePending"] = json!(false);
    let mut row = status(tx)?;
    ensure!(
        row["after"].is_null() && row["rollback"].is_null(),
        "Cancel the scheduled installation or rollback before changing update preferences."
    );
    clear_request(&mut row);
    row["paused"] = json!(false);
    row["nextCheck"] = json!(0);
    tx.put("updates", &row)
}
fn scoped_version(series: u64, version: &str) -> String {
    if series == 0 {
        version.into()
    } else {
        format!("{series}@{version}")
    }
}
fn pending_key(row: &Value, version: &str) -> String {
    let series = row["pending"]["transition"]["series"]
        .as_u64()
        .or_else(|| row["pendingSeries"].as_u64())
        .unwrap_or(0);
    scoped_version(series, version)
}
fn quarantined(row: &Value, version: &str) -> bool {
    let version = pending_key(row, version);
    row["quarantined"]
        .as_array()
        .is_some_and(|v| v.iter().any(|x| x.as_str() == Some(version.as_str())))
}
/// This signal carries no signed text or URLs onto the Windows desktop.
/// It is emitted once per version, or once again after a requested deferral.
pub(crate) fn notification(tx: &Tx, settings: &Value, stamp: i64) -> Result<Option<Value>> {
    if !yes(settings, "notify") || settings["updates"] == "manual" {
        return Ok(None);
    }
    let row = status(tx)?;
    if settings["updates"] != "notify"
        && !(settings["updates"] == "auto" && row["pending"]["transition"].is_object())
    {
        return Ok(None);
    }
    let version = s(&row["pending"], "version");
    if version.is_empty()
        || quarantined(&row, version)
        || n(&row, "until") > stamp
        || row["approved"] == version
        || row["rollback"].is_string()
        || row["sourceError"].is_string()
    {
        return Ok(None);
    }
    let key = hash(format!(
        "app-release/{}/{}",
        pending_key(&row, version),
        n(&row, "until")
    ));
    if tx.find("notifications", &key)?.is_some() {
        return Ok(None);
    }
    let batch = id();
    tx.put("notifications",&json!({"id":key,"status":"grouped","kind":"appUpdate","at":stamp,"groupedAt":stamp,"batch":batch}))?;
    Ok(Some(
        json!({"id":batch,"at":stamp,"counts":{"milestone":0,"ready":0,"blocked":0,"appUpdate":1},"tray":settings["tray"]}),
    ))
}
fn should_check(row: &Value, global: &Value, stamp: i64) -> bool {
    global["updates"] != "manual"
        && row["sourceError"].is_null()
        && n(row, "nextCheck") <= stamp
        && row["rollback"].is_null()
        && !yes(global, "maintenancePending")
}
fn confirm_series(row: &Value, c: &Command) -> Result<()> {
    let target = &row["pending"]["transition"];
    ensure!(
        (target.is_null() && c.switch_series.is_none())
            || (target.is_object()
                && c.after.is_none()
                && c.switch_series.is_some()
                && target["series"] == json!(c.switch_series)),
        "Approve the exact release series before installing."
    );
    Ok(())
}
fn requested(row: &Value, global: &Value, stamp: i64) -> bool {
    if n(row, "until") > stamp || yes(row, "paused") {
        return false;
    }
    if row["rollback"].is_string() {
        return true;
    }
    if row["sourceError"].is_string() {
        return false;
    }
    let version = s(&row["pending"], "version");
    if (!row["approved"].is_null() || !row["after"].is_null())
        && (row["approved"] != version
            || !row["approvedDigest"].is_string()
            || row["approvedDigest"] != row["pending"]["artifact"]["sha256"])
    {
        return false;
    }
    !version.is_empty()
        && !quarantined(row, version)
        && ((global["updates"] == "auto" && row["pending"]["transition"].is_null())
            || row["approved"] == version)
}
fn metadata(profile: &Path, folder: &str) -> Result<PathBuf> {
    projects::within(&files::dir(profile, folder)?, "catalog.json", true)
}
fn reconcile_candidate(tx: &Tx, row: &mut Value, release: Value, folder: Value) -> Result<()> {
    ensure!(
        row["rollback"].is_null(),
        "A local rollback is already scheduled."
    );
    if row["pending"] != release {
        if row["approved"].is_string() || !row["after"].is_null() {
            row["paused"] = json!(true);
        }
        clear_request(row);
        pending(tx, false)?;
    } else if row["folder"] != folder {
        // A missing staging directory needs a fresh download, even if the
        // user-approved release is still present in the current catalog.
        row["staged"] = Value::Null;
        row["waiting"] = Value::Null;
        pending(tx, false)?;
    }
    row["pending"] = release;
    row["folder"] = folder;
    Ok(())
}
fn release_from(
    profile: &Path,
    folder: &str,
    feed: &Feed,
    channel: Channel,
) -> Result<(Release, feed::Verified)> {
    let file = metadata(profile, folder)?;
    ensure!(
        file.metadata()?.len() <= 1024 * 1024,
        "Invalid catalog size."
    );
    let original = feed.verify(fs::read(file)?, Some(now()))?;
    ensure!(
        original.catalog.channel == channel,
        "Wrong signed release channel."
    );
    let release = original
        .catalog
        .release
        .clone()
        .context("Release has been withdrawn.")?;
    ensure!(
        release.upgrade_from(feed::installed())?,
        "This version is already installed."
    );
    Ok((release, original))
}

impl Harness {
    fn prepare_download(&self, feed: &Feed, row: &Value) -> Result<PathBuf> {
        let key = s(row, "folder");
        let (release, doc) = release_from(self.profile(), key, feed, selected(row)?)?;
        ensure!(
            serde_json::to_value(&release)? == row["pending"],
            "Release selection changed. Check again."
        );
        self.write(|tx| feed.current(tx, &doc))?;
        let dir = files::dir(self.profile(), key)?;
        let dest = projects::within(&dir, "candidate.image", false)?;
        if dest.exists() && release.artifact.verify(&dest).is_ok() {
            return Ok(dest);
        }
        let bytes = feed.download(&release.artifact, &dir, 256 * 1024 * 1024)?;
        self.write(|tx| feed.current(tx, &doc))?;
        files::copy(bytes.path(), &dest, &release.artifact.sha256)?;
        release.artifact.verify(&dest)?;
        Ok(dest)
    }
    fn check_catalog(&self, feed: &Feed) -> Result<()> {
        let old = self.write(status)?;
        ensure!(
            old["rollback"].is_null(),
            "Cancel the scheduled rollback before checking for updates."
        );
        let channel = selected(&old)?;
        let doc = feed.fetch_channel(self, channel)?;
        let latest = doc.catalog.release.clone();
        let available = match latest {
            Some(r) if r.upgrade_from(feed::installed())? => Some(r),
            _ => None,
        };
        let key = if available.is_some() {
            let folder = if old["pending"] == serde_json::to_value(&available)?
                && files::dir(self.profile(), s(&old, "folder")).is_ok()
            {
                s(&old, "folder").to_owned()
            } else {
                let key = id();
                fs::create_dir(files::root(self.profile())?.join(&key))?;
                key
            };
            files::atomic(
                &files::dir(self.profile(), &folder)?.join("catalog.json"),
                &doc.document,
            )?;
            Some(folder)
        } else {
            None
        };
        self.write(|tx| {
            feed.current(tx, &doc)?;
            let mut row = status(tx)?;
            ensure!(selected(&row)? == channel, "The release channel changed.");
            let withdrawn = available.is_none() && row["pending"].is_object();
            reconcile_candidate(tx, &mut row, json!(available), json!(key))?;
            row["pendingSeries"] = json!(doc.catalog.series);
            row["lastCheck"] = json!(now());
            row["nextCheck"] = json!(now() + CHECK_INTERVAL);
            let msg = match &available {
                Some(r) if quarantined(&row, &r.version) => format!(
                    "{} is quarantined. Waiting for a different verified release.",
                    r.version
                ),
                Some(r) => format!("Version {} is available. Signature verified.", r.version),
                None if withdrawn => "The previous update is no longer offered. Installation cancelled.".into(),
                None => "The installed version is up to date.".into(),
            };
            summarize(&mut row, &msg);
            tx.put("updates", &row)
        })
    }
    fn update_failure(&self, why: &str) -> Result<()> {
        self.write(|tx| {
            let mut row = status(tx)?;
            summarize(&mut row, why);
            row["nextCheck"] = json!(now() + RETRY);
            row["waiting"] = Value::Null;
            row["until"] = json!(n(&row, "until").max(now() + RETRY));
            pending(tx, false)?;
            tx.put("updates", &row)
        })
    }
    pub(crate) fn update_command(&self, c: &Command) -> Result<Value> {
        valid_id(&c.id)?;
        ensure!(
            check_id().is_none() || c.op == "check",
            "Installation checks can verify the catalog but cannot run maintenance."
        );
        let _action = self
            .0
            .maintenance
            .action
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Another update action is in progress."))?;
        let fingerprint = hash(serde_json::to_vec(c)?);
        if let Some(previous) = self.write(|tx| tx.find("updateRequests", &c.id))? {
            ensure!(
                previous["fingerprint"] == fingerprint,
                "That request already exists."
            );
            return Ok(previous["result"].clone());
        }
        if c.op == "check" {
            ensure!(
                self.write(status)?["rollback"].is_null(),
                "Cancel the scheduled rollback before checking for updates."
            );
            if let Err(e) = self.check_catalog(&Feed::configured()?) {
                self.update_failure(&format!("Check failed. {e:#}"))?;
                return Err(e);
            }
        }
        self.write(|tx| {
            let mut row = status(tx)?;
            if matches!(c.op.as_str(), "channel" | "install" | "rollback") {
                ensure!(
                    row["after"].is_null() && row["rollback"].is_null(),
                    "Cancel the scheduled installation or rollback before choosing another."
                );
            }
            match c.op.as_str() {
                "check" => {}
                "channel" => {
                    let channel = c.channel.context("Select a release channel.")?;
                    ensure!(
                        selected(&row)? != channel,
                        "This channel is already selected."
                    );
                    clear_request(&mut row);
                    for field in ["pending", "folder", "lastCheck"] {
                        row[field] = Value::Null;
                    }
                    row["channel"] = json!(channel);
                    row["nextCheck"] = json!(0);
                    pending(tx, false)?;
                    summarize(
                        &mut row,
                        "Channel changed. Check the selected channel for signed releases.",
                    );
                }
                "cancel" => {
                    clear_request(&mut row);
                    row["paused"] = json!(true);
                    pending(tx, false)?;
                    summarize(
                        &mut row,
                        "Restart cancelled. Automatic installation is paused.",
                    );
                }
                "resume" => {
                    ensure!(yes(&row, "paused"), "Automatic installation is not paused.");
                    row["paused"] = json!(false);
                    summarize(&mut row, "Installation preference restored.");
                }
                "install" => {
                    Feed::configured()?;
                    confirm_series(&row, c)?;
                    ensure!(
                        !c.version.is_empty()
                            && row["pending"]["version"] == c.version
                            && c.channel == Some(selected(&row)?)
                            && c.digest
                                .as_ref()
                                .is_some_and(|hash| row["pending"]["artifact"]["sha256"] == *hash)
                            && !quarantined(&row, &c.version),
                        "The chosen version is unavailable or quarantined."
                    );
                    if let Some(after) = &c.after {
                        let run = after.current(tx)?.context("The selected run changed.")?;
                        ensure!(
                            matches!(s(&run, "status"), "working" | "queued" | "verifying"),
                            "Select an active run."
                        );
                    }
                    clear_request(&mut row);
                    pending(tx, false)?;
                    row["after"] = json!(c.after);
                    row["approvedDigest"] = json!(c.digest);
                    row["paused"] = json!(false);
                    row["approved"] = json!(c.version);
                    row["rollback"] = Value::Null;
                    row["until"] = Value::Null;
                    summarize(
                        &mut row,
                        "Installation requested. Waiting for a safe restart.",
                    );
                }
                "rollback" => {
                    ensure!(
                        !c.version.is_empty()
                            && row["previous"]["version"] == c.version
                            && c.rollback_ticket.as_deref().is_some_and(|id|
                                uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id)
                                    && row["previous"]["ticket"] == id
                            ),
                        "The previous installation changed or is unavailable. Review the rollback again."
                    );
                    clear_request(&mut row);
                    pending(tx, false)?;
                    row["paused"] = json!(false);
                    row["rollback"] = row["previous"]["ticket"].clone();
                    row["until"] = Value::Null;
                    summarize(
                        &mut row,
                        "Rollback requested. Current work will be preserved.",
                    );
                }
                "defer" => {
                    ensure!(
                        row["rollback"].is_null(),
                        "Cancel the scheduled rollback before deferring an update."
                    );
                    defer(tx, now() + DEFER, "Deferred for 24 hours.")?;
                    row = status(tx)?;
                }
                _ => bail!("Unsupported update action."),
            }
            tx.put("updates", &row)?;
            tx.put(
                "updateRequests",
                &json!({"id":c.id,"fingerprint":fingerprint,"result":row}),
            )?;
            Ok(row)
        })
    }
}
#[cfg(test)]
mod tests;
