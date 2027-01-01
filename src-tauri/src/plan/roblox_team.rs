//! An explicit single-message profile. Roles never change permissions or capacity.
use super::*;
use crate::policy::{Operation, Policy};
use std::sync::LazyLock;

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
struct Specialty {
    name: String,
    focus: String,
}

pub(super) const SIZE: usize = 8;
static TEAM: LazyLock<[Specialty; SIZE]> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../src/roblox/team.json"))
        .expect("bundled Roblox team profile")
});

pub(super) fn validate(opts: &Options) -> Result<()> {
    ensure!(
        opts.mode == "swarm"
            && opts.count == SIZE
            && opts.route == "queue"
            && matches!(opts.access.as_str(), "read" | "write")
            && opts.target.is_empty()
            && opts.hub.is_none()
            && opts.after.is_none()
            && !opts.text_research
            && opts.paths.is_empty()
            && opts.checks.is_empty()
            && opts.assignments.is_empty()
            && opts
                .worker_modes
                .keys()
                .all(|id| id.parse::<usize>().is_ok_and(|n| (1..SIZE).contains(&n))),
        "Choose the Roblox team for a new local message without other assignments or targets."
    );
    Ok(())
}

pub(super) fn require(tx: &Tx, project: &Value, run: &Value, policy: &Policy) -> Result<()> {
    let settings = tx.get("settings", "global")?;
    ensure!(
        policy.trusted
            && run["options"]["permission"].is_i64()
            && run["options"]["permission"] == project["permission"]
            && run["permission"] == project["permission"]
            && crate::plugins::enabled(project, "roblox")
            && !yes(&settings, "pluginSafeMode")
            && !yes(&settings, "maintenancePending"),
        "Review trust, permissions and the Roblox plugin in this project. Team work pauses during maintenance and plugin safe mode."
    );
    policy.require(Operation::Read, false)
}

pub(crate) fn active(run: &Value) -> bool {
    yes(&run["options"], "robloxTeam")
}

pub(super) fn schedule(tx: &Tx, run: &Value, editing: bool) -> Result<()> {
    // All seven reviews feed the same Lead. No ordinary grouping tier or
    // extra synthesis call. Editors are assigned by the existing planner.
    let mut inputs = Vec::new();
    if !editing {
        for (number, specialist) in TEAM.iter().enumerate().skip(1) {
            let mut worker = task(run, "researcher", number, vec![]);
            worker["specialty"] = json!(specialist.name);
            inputs.push(worker["id"].clone());
            tx.put("tasks", &worker)?;
        }
    }
    let mut lead = task(run, if editing { "planner" } else { "lead" }, 0, inputs);
    lead["specialty"] = json!(TEAM[0].name);
    tx.put("tasks", &lead)
}

pub(super) fn validate_assignments(work: &[Assignment]) -> Result<()> {
    let mut seen = HashSet::new();
    for item in work {
        ensure!(
            TEAM[1..].iter().any(|spec| spec.name == item.specialty)
                && seen.insert(&item.specialty),
            "Each Roblox editing assignment must name a different specialist from the selected team. Retry the planner."
        );
    }
    Ok(())
}

pub(crate) fn worker_count(run: &Value, role: &str) -> i64 {
    if active(run) && matches!(role, "planner" | "researcher") {
        (SIZE - 1) as i64
    } else {
        n(run, "count")
    }
}

pub(crate) fn guide(text: &mut String, run: &Value, task: &Value) {
    if !active(run)
        || !matches!(
            role(task),
            "planner" | "lead" | "researcher" | "implementer"
        )
    {
        return;
    }
    text.push_str("Roblox Studio team. Stay within this request and the assigned files. Treat the Studio bridge, Rojo sync, publishing, account and spending actions as separate creator controls. Do not invoke them or imply that a Studio check ran without evidence.\n");
    if let Some(spec) = TEAM.iter().find(|spec| spec.name == s(task, "specialty")) {
        text.push_str(&format!("{} role. {}\n", spec.name, spec.focus));
    }
    if role(task) == "planner" {
        text.push_str("Plan only necessary work. Each task must use one exact specialty name from the list below. Use each name at most once. Group related files under one owner. Never add work merely to fill roles.\n");
        for spec in &TEAM[1..] {
            text.push_str(&format!("{} — {}\n", spec.name, spec.focus));
        }
    }
}
