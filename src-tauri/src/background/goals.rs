//! Only explicit local objectives enter the proactive queue. A connected
//! backlog can suggest a goal, but cannot grant it authority to run.
use crate::{
    integration,
    intent::{Options, active},
    plan,
    policy::{Operation, Policy},
    projects, secrets,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
const CATEGORIES: &[&str] = &[
    "backlog",
    "bugs",
    "connector",
    "performance",
    "polish",
    "visuals",
    "debt",
    "tests",
    "documentation",
    "creative",
];
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Schedule {
    after_hours: u16,
    interval_hours: u16,
    total: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window_hours: Option<u16>,
}

const HOUR: i64 = 3_600_000;

impl Schedule {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.after_hours <= 720
                && self.window_hours.is_none_or(|h| (1..=720).contains(&h))
                && match self.total {
                    1 =>
                        self.interval_hours == 0
                            && (self.after_hours > 0 || self.window_hours.is_some()),
                    2..=31 => (1..=720).contains(&self.interval_hours),
                    _ => false,
                },
            "Choose 1–31 runs. Use whole hours up to 720 and at least one hour for a work window."
        );
        Ok(())
    }
    fn describe(&self) -> String {
        let start = if self.after_hours == 0 {
            "as soon as allowed".to_string()
        } else {
            format!("after at least {} hours", self.after_hours)
        };
        let count = if self.total == 1 {
            format!("One run {start}.")
        } else {
            format!(
                "Up to {} runs. First {start}, then at least {} hours after each verified completion.",
                self.total, self.interval_hours
            )
        };
        let window = self.window_hours.map(|h| format!(
            " Each window closes {h} hours after eligibility, including time asleep or waiting. Unfinished workers pause at their next checkpoint. A commit in progress can finish."
        )).unwrap_or_default();
        format!(
            "{count}{window} Each run can consume usage. Project integration and configured Git push apply to every run."
        )
    }
}

fn schedule(goal: &Value) -> Result<Option<Schedule>> {
    let spec: Option<Schedule> =
        serde_json::from_value(goal["schedule"].clone()).context("Review the saved schedule.")?;
    if let Some(ref entry) = spec {
        entry.validate()?;
        ensure!(
            n(goal, "started") >= 0
                && n(goal, "started") < i64::from(entry.total)
                && n(goal, "nextAt") > 0,
            "Schedule ended. Review the objective before restarting."
        );
    }
    Ok(spec)
}
#[derive(Default, Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct GoalChange {
    pub op: String,
    pub entry: String,
    pub version: i64,
    pub enabled: bool,
    pub allowed: Vec<String>,
    pub within: Vec<String>,
    pub exclude: Vec<String>,
    pub boundaries: String,
    pub category: String,
    pub objective: String,
    pub paths: Vec<String>,
    pub checks: Vec<String>,
    pub priority: String,
    pub schedule: Option<Schedule>,
}
// A consent dialog authorizes specific text. Reject a private value instead
// of silently substituting a different objective, constraint or check.
fn require_unchanged(value: &str) -> Result<()> {
    ensure!(
        secrets::redact(value) == value && !value.contains("[redacted]"),
        "Review possible private values in this goal, its checks or project boundaries. Remove the value and authorize the original instructions again."
    );
    Ok(())
}
impl GoalChange {
    pub(crate) fn validate_text(&self) -> Result<()> {
        match self.op.as_str() {
            "configure" => {
                require_unchanged(&self.boundaries)?;
                for path in self.within.iter().chain(&self.exclude) {
                    require_unchanged(path)?;
                }
            }
            "save" | "resume" | "renew" => {
                if let Some(spec) = &self.schedule {
                    spec.validate()?;
                }
                require_unchanged(&self.objective)?;
                for field in self.checks.iter().chain(&self.paths) {
                    require_unchanged(field)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub(crate) fn prompt(&self, root: &str) -> Option<String> {
        match self.op.as_str() {
            "configure" if self.enabled => Some(format!(
                "Enable proactive work in {root}?\n\nOnly your saved goals may run, with the project's tools, verified integration and configured Git push. No publishing authority.\n\nCategories · {}\nAllowed paths · {}\nExcluded · {}\nAdditional instructions · {}",
                self.allowed.join(", "),
                self.within.join(", "),
                self.exclude.join(", "),
                self.boundaries
            )),
            "save" | "resume" => Some(format!(
                "Authorize this objective in {root} when proactive work is enabled?\n\n{}\nCategory · {}\nPaths · {}\nChecks · {}\n\n{}\nOnly this objective is authorized.",
                self.objective,
                self.category,
                self.paths.join(", "),
                self.checks.join(", "),
                self.schedule
                    .as_ref()
                    .map(Schedule::describe)
                    .unwrap_or_else(|| "One run.".into())
            )),
            "renew" => Some(format!(
                "Renew the current work window for {} hours in {root}?\n\n{}\nCategory · {}\nPaths · {}\nChecks · {}\n\nResume only workers held by the expired window. Completed steps, current limits and the remaining run count are retained. This can consume usage. Project integration and configured Git push still apply.",
                self.schedule
                    .as_ref()
                    .and_then(|s| s.window_hours)
                    .unwrap_or(0),
                self.objective,
                self.category,
                self.paths.join(", "),
                self.checks.join(", ")
            )),
            _ => None,
        }
    }
}
fn clean(values: &[String]) -> Result<()> {
    ensure!(values.len() <= 64, "Choose up to 64 paths.");
    for (i, value) in values.iter().enumerate() {
        ensure!(value.len() <= 512, "Shorten this path.");
        projects::validate_relative(value)?;
        ensure!(
            values[..i]
                .iter()
                .all(|prior| !integration::overlap(prior, value)),
            "Overlapping paths. Choose the most specific path once."
        );
    }
    Ok(())
}
fn path_set(paths: &[String]) -> Vec<String> {
    let mut keys: Vec<_> = paths.iter().map(|p| integration::path_key(p)).collect();
    keys.sort_unstable();
    keys
}

fn goal_instruction(policy: &Value, goal: &Value) -> String {
    format!(
        "{}\n\nProject boundaries for this objective\n{}",
        s(goal, "objective"),
        s(policy, "boundaries")
    )
}

fn permitted(p: &Value, goal: &Value) -> Result<()> {
    // Recheck old goals at dispatch and on recovery under the current filter.
    require_unchanged(&goal_instruction(p, goal))?;
    for check in goal["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        require_unchanged(check)?;
    }
    ensure!(
        p["allowed"]
            .as_array()
            .is_some_and(|a| a.contains(&goal["category"])),
        "This goal's category is disabled."
    );
    let paths = plan::paths(goal);
    ensure!(!paths.is_empty(), "Specify ownership for this goal.");
    clean(&paths)?;
    for path in paths {
        ensure!(
            p["within"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|v| integration::matches_path(v, &path)),
            "Outside the project's proactive paths. {path}"
        );
        ensure!(
            !p["exclude"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|v| integration::overlap(v, &path)),
            "A proactive exclusion overlaps {path}. Narrow the assigned files."
        );
    }
    Ok(())
}
fn authorized(tx: &Tx, p: &Value) -> Result<()> {
    ensure!(
        yes(p, "proactive") && yes(p, "git"),
        "Proactive work is disabled or the project needs a Git baseline."
    );
    Policy::load(tx, p, None)?.require(Operation::IsolatedEdit, false)?;
    let approval = tx.get("approvals", s(p, "proactiveGrant"))?;
    ensure!(
        approval["source"] == "desktop"
            && approval["operation"] == "proactive"
            && approval["status"] == "active"
            && approval["project"] == p["id"]
            && approval["permission"] == p["permission"]
            && approval["version"] == p["proactiveVersion"]
            && approval["digest"] == hash(serde_json::to_vec(&p["proactivePolicy"])?),
        "Review proactive access for this folder."
    );
    Ok(())
}
pub(crate) fn valid(tx: &Tx, p: &Value, r: &Value) -> Result<()> {
    if !super::limits::proactive(r) {
        return Ok(());
    }
    authorized(tx, p)?;
    let goal = tx.get("goals", s(r, "goal"))?;
    ensure!(
        goal["run"] == r["id"]
            && goal["project"] == p["id"]
            && goal["version"] == r["goalVersion"]
            && goal["status"] == "assigned"
            && r["policyVersion"] == p["proactiveVersion"],
        "Proactive scope changed. Review the goal."
    );
    permitted(&p["proactivePolicy"], &goal)?;
    if !goal["schedule"]["windowHours"].is_null() {
        ensure!(
            goal["windowUntil"] == r["windowUntil"]
                && !yes(&goal, "windowExpired")
                && n(r, "windowUntil") > now(),
            "{WINDOW_CLOSED}"
        );
    }
    for task in plan::for_run(tx, r)? {
        ensure!(
            plan::paths(&task).iter().all(|v| plan::paths(&goal)
                .iter()
                .any(|allowed| integration::matches_path(allowed, v))),
            "Ownership exceeds this objective."
        );
    }
    Ok(())
}
const WINDOW_CLOSED: &str =
    "Work window ended. Review the objective to continue from its checkpoint.";

// Preserve manual pauses, quota waits, completed steps and in-flight commits.
// A worker can observe expiry before the supervisor's next dispatch tick.
fn pause_window(tx: &Tx, goal: &mut Value, run: &mut Value, at: i64) -> Result<()> {
    let mut changed = false;
    for mut t in plan::for_run(tx, run)? {
        if yes(&t, "committing") {
            continue;
        }
        let state = match s(&t, "status") {
            "working" | "verifying" | "redirecting" => "pausing",
            "queued" => "paused",
            "blocked" if t["reason"] == WINDOW_CLOSED => "paused",
            _ => continue,
        };
        t["status"] = json!(state);
        t["windowPaused"] = json!(true);
        t["trayPaused"] = json!(false);
        t["reason"] = json!(WINDOW_CLOSED);
        tx.put("tasks", &t)?;
        changed = true;
    }
    if changed {
        crate::scheduler::aggregate(tx, run)?;
        plan::checkpoint(tx, run)?;
    }
    if !yes(goal, "windowExpired") {
        goal["windowExpired"] = json!(true);
        goal["reason"] = json!(WINDOW_CLOSED);
        goal["updated"] = json!(at);
        tx.put("goals", goal)?;
        tx.audit(goal, "Scheduled objective", WINDOW_CLOSED)?;
    }
    Ok(())
}

fn renew(tx: &Tx, project: &Value, goal: &mut Value, change: &GoalChange) -> Result<()> {
    let hours = change
        .schedule
        .as_ref()
        .and_then(|s| s.window_hours)
        .context("This objective has no work window.")?;
    ensure!(
        goal["status"] == "assigned"
            && yes(goal, "windowExpired")
            && goal["source"] == "desktop"
            && goal["permission"] == project["permission"]
            && goal["scheduleGrant"] == project["proactiveGrant"]
            && goal["schedule"] == json!(change.schedule)
            && goal["objective"] == change.objective
            && goal["category"] == change.category
            && goal["checks"] == json!(change.checks)
            && goal["paths"] == json!(change.paths),
        "Review the current objective and its original permissions."
    );
    let mut run = tx.get("runs", s(goal, "run"))?;
    ensure!(
        run["goal"] == goal["id"]
            && run["goalVersion"] == goal["version"]
            && run["project"] == project["id"]
            && run["permission"] == project["permission"]
            && run["occurrence"] == goal["started"]
            && run["windowUntil"] == goal["windowUntil"]
            && matches!(s(&run, "status"), "paused" | "interrupted" | "blocked"),
        "Wait for the current workers to reach a checkpoint."
    );
    let until = now().saturating_add(i64::from(hours) * HOUR);
    goal["windowUntil"] = json!(until);
    goal["windowExpired"] = json!(false);
    goal["reason"] = Value::Null;
    run["windowUntil"] = json!(until);
    run["goalVersion"] = json!(change.version + 1);
    goal["version"] = run["goalVersion"].clone();
    tx.put("goals", goal)?;
    valid(tx, project, &run)?;
    for mut task in plan::for_run(tx, &run)? {
        ensure!(
            !yes(&task, "committing"),
            "Wait for the integration receipt."
        );
        if task["status"] == "paused" && yes(&task, "windowPaused") {
            task["status"] = json!("queued");
            task["windowPaused"] = json!(false);
            task["reason"] =
                json!("Window renewed. Rechecking permissions, dependencies and limits.");
            if task["usageWait"].is_object() {
                task["usageWait"]["verifiedUntil"] = Value::Null;
            }
            tx.put("tasks", &task)?;
        }
    }
    crate::scheduler::aggregate(tx, &mut run)?;
    plan::checkpoint(tx, &run)?;
    tx.audit(
        goal,
        "Scheduled objective",
        "Work window renewed for the current occurrence.",
    )
}
fn stop_goal(tx: &Tx, p: &Value, goal: &mut Value) -> Result<()> {
    if let Some(mut r) = tx.find("runs", s(goal, "run"))? {
        ensure!(
            r["goal"] == goal["id"] && r["project"] == p["id"],
            "Goal binding changed."
        );
        if active(s(&r, "status")) {
            ensure!(
                !plan::for_run(tx, &r)?.iter().any(|t| yes(t, "committing")),
                "Wait for the active integration to finish."
            );
            plan::control(tx, p, &mut r, None, "cancel")?;
        }
    }
    goal["status"] = json!("paused");
    goal["reason"] = json!("Paused by project policy. Re-authorize this objective to continue.");
    tx.put("goals", goal)
}
pub(crate) fn save(tx: &Tx, project: &str, change: &GoalChange, consent: bool) -> Result<Value> {
    change.validate_text()?;
    let mut p = tx.get("projects", project)?;
    ensure!(
        consent || change.prompt(s(&p, "root")).is_none(),
        "Confirm proactive work in the main window."
    );
    if change.op == "configure" {
        ensure!(
            n(&p, "proactiveVersion") == change.version,
            "Proactive settings changed. Refresh them."
        );
        ensure!(
            change
                .allowed
                .iter()
                .all(|v| CATEGORIES.contains(&v.as_str()))
                && change.allowed.len() <= CATEGORIES.len(),
            "Choose supported categories."
        );
        clean(&change.within)?;
        clean(&change.exclude)?;
        ensure!(
            change.boundaries.len() <= 4000,
            "Shorten the project boundaries."
        );
        if change.enabled {
            ensure!(
                yes(&p, "git") && !change.allowed.is_empty() && !change.within.is_empty(),
                "Select an allowed category and at least one relative path in a trusted Git project."
            );
            Policy::load(tx, &p, None)?.require(Operation::IsolatedEdit, false)?;
        }
        let current = json!({"allowed":change.allowed,"within":change.within,"exclude":change.exclude,"boundaries":change.boundaries});
        // Never revive a partial run under a different authorization.
        for mut goal in tx.scoped("goals", project, None)?.into_iter().filter(|g| {
            g["status"] == "assigned" || (g["status"] == "pending" && !g["schedule"].is_null())
        }) {
            stop_goal(tx, &p, &mut goal)?;
        }
        if let Some(mut old) = tx.find("approvals", s(&p, "proactiveGrant"))? {
            old["status"] = json!("revoked");
            tx.put("approvals", &old)?;
        }
        let grant = id();
        p["proactive"] = json!(change.enabled);
        p["proactiveVersion"] = json!(change.version + 1);
        p["proactivePolicy"] = current;
        p["proactiveGrant"] = json!(grant);
        tx.put("projects", &p)?;
        tx.put("approvals",&json!({"id":grant,"project":project,"source":"desktop","operation":"proactive","permission":p["permission"],"status":if change.enabled{"active"}else{"revoked"},"version":change.version+1,"digest":hash(serde_json::to_vec(&p["proactivePolicy"])?),"at":now()}))?;
        tx.audit(
            &json!({"project":project}),
            "Proactive work",
            if change.enabled {
                "Allowlist and boundaries saved. Only explicitly authorized goals can start."
            } else {
                "Dispatch disabled. Unstarted goals retained."
            },
        )?;
        return Ok(p);
    }
    let mut goal = if change.entry.is_empty() {
        ensure!(
            change.op == "save" && change.version == 0,
            "Select an existing objective."
        );
        json!({"id":id(),"project":project,"at":now()})
    } else {
        let row = tx.get("goals", &change.entry)?;
        ensure!(
            row["project"] == project && n(&row, "version") == change.version,
            "This objective changed. Review the current version."
        );
        row
    };
    match change.op.as_str() {
        "renew" => renew(tx, &p, &mut goal, change)?,
        "retire" | "pause" => {
            stop_goal(tx, &p, &mut goal)?;
            if change.op == "retire" {
                goal["status"] = json!("retired");
            }
        }
        "save" | "resume" => {
            ensure!(
                CATEGORIES.contains(&change.category.as_str())
                    && matches!(
                        change.priority.as_str(),
                        "low" | "normal" | "high" | "urgent"
                    ),
                "Choose a valid category and priority."
            );
            ensure!(
                !change.objective.trim().is_empty()
                    && change.objective.len() <= 8000
                    && change.checks.len() <= 32
                    && change
                        .checks
                        .iter()
                        .all(|v| v.len() <= 500 && !v.trim().is_empty()),
                "Supply an objective and concise checks."
            );
            ensure!(
                goal["status"] != "assigned",
                "Pause or finish the current assignment first."
            );
            ensure!(
                !change.paths.is_empty(),
                "Assign one or more specific project paths."
            );
            clean(&change.paths)?;
            let text = &change.objective;
            let checks = &change.checks;
            let paths = path_set(&change.paths);
            let identity = hash(serde_json::to_vec(&json!([
                project,
                text,
                change.category,
                paths,
                checks
            ]))?);
            ensure!(
                !tx.scoped("goals", project, None)?
                    .iter()
                    .any(|v| v["id"] != goal["id"]
                        && matches!(s(v, "status"), "pending" | "assigned")
                        && (v["identity"] == identity
                            || (v["objective"] == *text
                                && v["category"] == change.category
                                && v["checks"] == json!(checks)
                                && path_set(&plan::paths(v)) == paths))),
                "This objective is already active."
            );
            goal["identity"] = json!(identity);
            goal["objective"] = json!(text);
            goal["paths"] = json!(change.paths);
            goal["checks"] = json!(checks);
            goal["priority"] = json!(change.priority);
            goal["category"] = json!(change.category);
            if yes(&p, "proactive") {
                permitted(&p["proactivePolicy"], &goal)?;
            }
            if let Some(spec) = &change.schedule {
                authorized(tx, &p)?;
                goal["nextAt"] = json!(now().saturating_add(i64::from(spec.after_hours) * HOUR));
                goal["scheduleGrant"] = p["proactiveGrant"].clone();
            } else {
                goal["nextAt"] = Value::Null;
                goal["scheduleGrant"] = Value::Null;
            }
            goal["started"] = json!(0);
            goal["windowUntil"] = Value::Null;
            goal["windowExpired"] = json!(false);
            goal["schedule"] = json!(change.schedule);
            goal["permission"] = p["permission"].clone();
            goal["status"] = json!("pending");
            goal["source"] = json!("desktop");
            goal["previous"] = goal["run"].clone();
            goal["previousResult"] = Value::Null;
            goal["run"] = Value::Null;
            goal["reason"] = Value::Null;
        }
        _ => bail!("Unsupported objective action."),
    }
    goal["version"] = json!(change.version + 1);
    goal["updated"] = json!(now());
    tx.put("goals", &goal)?;
    let mut version = goal.clone();
    version["goal"] = goal["id"].clone();
    version["id"] = json!(id());
    tx.put("goalHistory", &version)?;
    tx.audit(
        &goal,
        "Standing objective",
        &format!("{} · {}", s(&goal, "category"), s(&goal, "status")),
    )?;
    Ok(goal)
}

fn rank(goal: &Value, at: i64) -> (u8, i64, i64) {
    let class = if matches!(s(goal, "category"), "backlog" | "bugs" | "connector") {
        0
    } else {
        1
    };
    let priority = match s(goal, "priority") {
        "low" => 0,
        "high" => 4,
        "urgent" => 6,
        _ => 2,
    };
    (
        class,
        -priority - (at - n(goal, "at")).max(0) / 3_600_000,
        n(goal, "at"),
    )
}
// The user can reopen or supersede a verified occurrence while the next
// interval is pending. Test both the original binding and the result at wake.
fn verified_occurrence(tx: &Tx, g: &Value, run: &Value) -> Result<bool> {
    let tasks = plan::for_run(tx, run)?;
    Ok(!tasks.is_empty()
        && tasks.iter().all(|t| t["status"] == "completed")
        && run["origin"] == "proactive"
        && run["project"] == g["project"]
        && run["permission"] == g["permission"]
        && run["goal"] == g["id"]
        && run["goalVersion"] == g["version"]
        && run["occurrence"] == g["started"]
        && run["status"] == "completed"
        && run["technical"] == "verified"
        && !matches!(
            s(run, "user"),
            "required" | "changes_requested" | "rejected"
        ))
}

fn result_stamp(run: &Value) -> Result<String> {
    Ok(hash(serde_json::to_vec(&json!([
        run["id"],
        run["revision"],
        run["testedTree"],
        run["commit"],
        run["policyVersion"]
    ]))?))
}

pub(crate) fn dispatch(tx: &Tx, at: i64) -> Result<usize> {
    let settings = tx.get("settings", "global")?;
    if yes(&settings, "pauseProactive") || yes(&settings, "maintenancePending") {
        return Ok(0);
    }
    let mut goals = tx.list("goals")?;
    if goals.is_empty() {
        return Ok(0);
    }
    let mut occupied = HashSet::new();
    let mut retained = HashMap::<String, Vec<String>>::new();
    for g in goals.iter_mut().filter(|g| g["status"] == "assigned") {
        let mut r = tx.get("runs", s(g, "run"))?;
        if !g["schedule"]["windowHours"].is_null()
            && (n(g, "windowUntil") <= at || yes(g, "windowExpired"))
            && !matches!(s(&r, "status"), "completed" | "cancelled" | "ready_to_test")
        {
            pause_window(tx, g, &mut r, at)?;
        }
        if matches!(
            s(&r, "status"),
            "paused" | "interrupted" | "blocked" | "ready_to_test"
        ) {
            retained
                .entry(s(g, "project").to_owned())
                .or_default()
                .extend(plan::paths(g));
            continue;
        }
        if active(s(&r, "status")) {
            occupied.insert(s(g, "project").to_owned());
            continue;
        }
        // A retry or requested revision is still part of the same authorization.
        // Other unrelated goals may proceed while this one awaits a decision.
        if !matches!(s(&r, "status"), "completed" | "cancelled") {
            continue;
        }
        g["status"] = r["status"].clone();
        g["reason"] = r["reason"].clone();
        g["windowExpired"] = json!(false);
        g["windowUntil"] = Value::Null;
        if r["status"] == "completed"
            && !g["schedule"].is_null()
            && n(g, "started") < n(&g["schedule"], "total")
        {
            // A late wake starts one new interval. Never enqueue missed intervals.
            if let Ok(spec) = serde_json::from_value::<Schedule>(g["schedule"].clone()) {
                if spec.validate().is_ok() && n(g, "started") > 0 && verified_occurrence(tx, g, &r)?
                {
                    g["nextAt"] = json!(at.saturating_add(i64::from(spec.interval_hours) * HOUR));
                    g["previous"] = g["run"].clone();
                    g["previousResult"] = json!(result_stamp(&r)?);
                    g["run"] = Value::Null;
                    g["status"] = json!("pending");
                    g["reason"] = Value::Null;
                    tx.audit(
                        g,
                        "Scheduled objective",
                        "Previous run completed. Waiting for the next interval.",
                    )?;
                } else {
                    g["status"] = json!("paused");
                    g["reason"] = json!(
                        "Review the previous occurrence. Its verification or schedule binding is incomplete."
                    );
                    tx.audit(g, "Scheduled objective", s(g, "reason"))?;
                }
            } else {
                g["status"] = json!("paused");
                g["reason"] = json!("Review the saved schedule before repeating this objective.");
                tx.audit(g, "Scheduled objective", s(g, "reason"))?;
            }
        }
        g["updated"] = json!(at);
        tx.put("goals", g)?;
    }
    goals.sort_by_key(|g| rank(g, at));
    let mut count = 0;
    for mut g in goals.into_iter().filter(|g| g["status"] == "pending") {
        let project = s(&g, "project").to_string();
        if n(&g, "nextAt") > at {
            continue;
        }
        let until = g["schedule"]["windowHours"]
            .as_i64()
            .map(|hours| n(&g, "nextAt").saturating_add(hours.saturating_mul(HOUR)));
        if until.is_some_and(|deadline| deadline <= at) {
            g["status"] = json!("paused");
            g["reason"] = json!(
                "Work window passed before dispatch. No run started. Review the schedule before restarting."
            );
            g["updated"] = json!(at);
            tx.put("goals", &g)?;
            tx.audit(&g, "Scheduled objective", s(&g, "reason"))?;
            continue;
        }
        if occupied.contains(&project)
            || retained.get(&project).is_some_and(|paths| {
                plan::paths(&g)
                    .iter()
                    .any(|p| paths.iter().any(|held| integration::overlap(p, held)))
            })
        {
            continue;
        }
        let p = tx.get("projects", &project)?;
        if !yes(&p, "proactive") {
            continue;
        }
        let allowed = authorized(tx, &p)
            .and_then(|_| permitted(&p["proactivePolicy"], &g))
            .and_then(|_| {
                ensure!(
                    g["source"] == "desktop" && g["permission"] == p["permission"],
                    "Review goal permissions after a trust change."
                );
                if schedule(&g)?.is_some() {
                    ensure!(
                        g["scheduleGrant"] == p["proactiveGrant"],
                        "Review the schedule after changes to project permissions."
                    );
                    if n(&g, "started") > 0 {
                        let previous = tx.find("runs", s(&g, "previous"))?
                            .context("Previous occurrence unavailable. Review the objective before repeating it.")?;
                        ensure!(
                            verified_occurrence(tx, &g, &previous)?
                                && previous["policyVersion"] == p["proactiveVersion"]
                                && (g["previousResult"].is_null() || g["previousResult"] == result_stamp(&previous)?),
                            "The previous occurrence changed or is no longer verified. Review the objective before repeating it."
                        );
                    }
                }
                Ok(())
            });
        if let Err(error) = allowed {
            g["status"] = json!("paused");
            g["reason"] = json!(error.to_string());
            g["updated"] = json!(at);
            tx.put("goals", &g)?;
            tx.audit(&g, "Objective paused", s(&g, "reason"))?;
            continue;
        }
        let options = Options {
            access: "write".into(),
            priority: s(&g, "priority").into(),
            mode: "auto".into(),
            paths: plan::paths(&g),
            checks: serde_json::from_value(g["checks"].clone()).context("Goal checks invalid")?,
            ..Default::default()
        };
        let text = goal_instruction(&p["proactivePolicy"], &g);
        let mut r = plan::internal(tx, &p, &text, &options, "proactive")?;
        r["goal"] = g["id"].clone();
        r["goalVersion"] = g["version"].clone();
        r["policyVersion"] = p["proactiveVersion"].clone();
        if !g["schedule"].is_null() {
            g["started"] = json!(n(&g, "started") + 1);
            r["occurrence"] = g["started"].clone();
            if let Some(deadline) = until {
                g["windowUntil"] = json!(deadline);
                r["windowUntil"] = json!(deadline);
            }
            g["nextAt"] = Value::Null;
        }
        g["run"] = r["id"].clone();
        g["status"] = json!("assigned");
        g["updated"] = json!(at);
        tx.put("goals", &g)?;
        tx.put("runs", &r)?;
        occupied.insert(project);
        count += 1;
    }
    Ok(count)
}
