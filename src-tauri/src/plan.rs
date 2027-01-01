pub(crate) mod assistance;
mod assignments;
pub(crate) mod dependency;
pub(crate) mod plugin_setup;
pub(crate) mod provider;
pub(crate) mod regression;
pub(crate) mod repair;
pub(crate) mod roblox_team;
pub(crate) mod routing;
use crate::{
    integration::{overlap, path_key as key},
    intent::{Options, active},
    projects::validate_relative,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
pub use repair::request_repairs;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub objective: String,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<crate::execution::Medium>,
    #[serde(default)]
    pub checks: Vec<String>,
    #[serde(default)]
    pub after: Vec<usize>,
    #[serde(default)]
    pub specialty: String,
}
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    #[serde(default)]
    pub tasks: Vec<Assignment>,
    #[serde(default)]
    pub answer: String,
}

pub fn paths(v: &Value) -> Vec<String> {
    v["paths"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}
pub fn role(v: &Value) -> &str {
    s(v, "role")
}
pub fn for_run(tx: &Tx, run: &Value) -> Result<Vec<Value>> {
    Ok(tx
        .scoped("tasks", s(run, "project"), Some(s(run, "chat")))?
        .into_iter()
        .filter(|t| t["run"] == run["id"])
        .collect())
}
fn task(run: &Value, role: &str, number: usize, dependencies: Vec<Value>) -> Value {
    let priority = match s(&run["options"], "priority") {
        "" => "normal",
        p => p,
    };
    json!({"id":id(),"worker":id(),"project":run["project"],"chat":run["chat"],"branch":run["branch"],"run":run["id"],"status":"queued","reason":"Pending dependencies or capacity","role":role,"number":number,"revision":1,"attempts":0,"at":now(),"priority":priority,"waitRun":run["waitRun"],"criteria":[run["objective"]],"paths":[],"dependencies":dependencies,"resources":{"slots":1,"memory":512},"objective":run["objective"]})
}
pub fn checkpoint(tx: &Tx, r: &Value) -> Result<()> {
    let graph = for_run(tx, r)?;
    tx.put("plans",&json!({"id":id(),"run":r["id"],"project":r["project"],"chat":r["chat"],"at":now(),"revision":r["revision"],"objective":r["objective"],"runChecks":r["runChecks"],"constraints":r["corrections"],"tasks":graph.iter().map(|t|json!({"id":t["id"],"revision":t["revision"],"role":role(t),"number":t["number"],"team":t["team"],"specialty":t["specialty"],"paths":t["paths"],"objective":t["objective"],"assignmentSince":t["assignmentSince"],"criteria":t["criteria"],"outputs":t["outputs"],"outputChecks":t["outputChecks"],"dependencies":t["dependencies"],"astra":t["astra"],"resolvedMode":t["resolvedMode"],"modeReason":t["modeReason"],"guidance":t["guidance"],"provider":t["provider"]})).collect::<Vec<_>>()}))
}
pub fn build(tx: &Tx, run: &Value, work: &[Assignment], parent: Option<&Value>) -> Result<()> {
    if roblox_team::active(run) {
        roblox_team::validate_assignments(work)?;
    }
    let inputs = assignments::validate(work)?;
    // Retrying a retained assignment updates its existing task. Publishing
    // another graph would duplicate the workers and the acceptance pipeline.
    ensure!(
        !tx.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE collection='tasks' AND project=?1 AND chat=?2
             AND json_extract(body,'$.run')=?3 AND json_extract(body,'$.role')='implementer')",
            [s(run, "project"), s(run, "chat"), s(run, "id")],
            |row| row.get::<_, bool>(0),
        )?,
        "This run already has assignments. Inspect or retry the existing workers."
    );
    let mut ids: Vec<Value> = vec![];
    for (i, item) in work.iter().enumerate() {
        let mut deps = Vec::new();
        if let Some(t) = parent {
            deps.push(t["id"].clone());
        }
        for &n in &inputs[i] {
            deps.push(ids[n - 1].clone());
        }
        let mut row = task(run, "implementer", i + 1, deps);
        row["paths"] = json!(item.paths);
        row["criteria"] = json!(item.criteria());
        row["objective"] = json!(item.objective);
        row["specialty"] = json!(item.specialty);
        row["outputs"] = json!(item.outputs);
        row["team"] = json!(i / 4 + 1);
        crate::execution::assign(tx, &mut row, run)?;
        if yes(&run["options"], "reviewRoutes") {
            provider::review::hold(&mut row);
        }
        ids.push(row["id"].clone());
        tx.put("tasks", &row)?;
    }
    let assembly = task(run, "verification", 0, ids);
    let mut critic = task(run, "critic", 0, vec![assembly["id"].clone()]);
    if yes(&run["options"], "reviewRoutes") {
        provider::review::hold(&mut critic);
    }
    let acceptance = task(run, "coordinator", 0, vec![critic["id"].clone()]);
    for t in [assembly, critic, acceptance] {
        tx.put("tasks", &t)?;
    }
    Ok(())
}
// A set of allowed paths is not a complete objective for every worker.
// Retain the original checks on the run and scope worker instructions
// to the individual files, including assets with the same extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Output {
    Docs,
    Tests,
    Code,
    Visual,
    Motion,
    Audio,
}

impl Output {
    fn path(path: &str) -> Self {
        use crate::verification::{Asset, asset};
        let name = path.to_ascii_lowercase().replace('\\', "/");
        let file = name.rsplit('/').next().unwrap_or(&name);
        match asset(&name) {
            Some(Asset::Sound) => Self::Audio,
            Some(Asset::Motion) => Self::Motion,
            Some(_) => Self::Visual,
            None if name.ends_with(".md")
                || name.ends_with(".rst")
                || name.ends_with(".mdx")
                || name == "docs"
                || name == "documentation"
                || name.starts_with("docs/")
                || file.starts_with("readme") =>
            {
                Self::Docs
            }
            None if name
                .split('/')
                .any(|p| matches!(p, "tests" | "test" | "spec" | "__tests__"))
                || file.starts_with("test_")
                || file.contains(".test.")
                || file.contains(".spec.") =>
            {
                Self::Tests
            }
            _ => Self::Code,
        }
    }
    fn media(self) -> bool {
        matches!(self, Self::Visual | Self::Motion | Self::Audio)
    }
    fn clause(text: &str) -> Self {
        let action = crate::execution::assignment_actions(text);
        let words = action
            .split(|c: char| !c.is_alphanumeric())
            .collect::<HashSet<_>>();
        let has = |group: &[&str]| group.iter().any(|word| words.contains(word));
        if has(&[
            "document",
            "documentation",
            "docs",
            "guide",
            "readme",
            "manual",
        ]) {
            return Self::Docs;
        }
        if has(&["test", "tests", "spec", "assertions", "coverage"])
            && crate::execution::support_work(&action, false)
        {
            return Self::Tests;
        }
        let medium = crate::execution::production(&action);
        if medium.motion || has(&["motion", "animation", "video", "vfx"]) {
            Self::Motion
        } else if medium.audio || has(&["audio", "sound", "sfx", "wav"]) {
            Self::Audio
        } else if medium.visual
            || has(&[
                "visual", "icon", "model", "texture", "artwork", "graphic", "svg", "portrait",
                "sprite", "png",
            ])
        {
            Self::Visual
        } else {
            Self::Code
        }
    }
}

fn mentions(text: &str, name: &str) -> bool {
    let member = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '/' | '.');
    !name.is_empty()
        && text.match_indices(name).any(|(start, _)| {
            let before = &text[..start];
            let after = &text[start + name.len()..];
            !before.chars().next_back().is_some_and(member)
                && (!after.chars().next().is_some_and(member)
                    || after.strip_prefix('.').is_some_and(|rest| {
                        rest.is_empty() || rest.starts_with(char::is_whitespace)
                    }))
        })
}

// Prefer an exact relative path. Short names, natural names ("ice pillars"
// for ice_pillars.gd), or an output type are useful only if unambiguous.
fn references(part: &str, paths: &[String]) -> Vec<usize> {
    let text = key(part);
    let find = |f: &dyn Fn(&str) -> bool| {
        paths
            .iter()
            .enumerate()
            .filter_map(|(i, p)| f(p).then_some(i))
            .collect::<Vec<_>>()
    };
    let filenames =
        find(&|p| mentions(&text, p) || mentions(&text, p.rsplit('/').next().unwrap_or(p)));
    if !filenames.is_empty() {
        return filenames;
    }
    let names = find(&|p| {
        let file = p.rsplit('/').next().unwrap_or(p);
        let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
        stem.chars().count() >= 3
            && (mentions(&text, stem) || mentions(&text, &stem.replace(['_', '-'], " ")))
    });
    if !names.is_empty() {
        return names;
    }
    let kind = Output::clause(part);
    let by_type = find(&|p| Output::path(p) == kind);
    if by_type.len() == 1 { by_type } else { vec![] }
}

fn path_assignments(objective: &str, opts: &Options, count: usize) -> Option<Vec<Assignment>> {
    let slots = count.min(opts.paths.len());
    let assignment = |objective: String, paths: Vec<String>, checks: Vec<String>| Assignment {
        objective,
        paths,
        checks,
        specialty: "Implementation".into(),
        outputs: vec![],
        after: vec![],
    };
    if slots == 1 {
        return Some(vec![assignment(
            objective.to_owned(),
            opts.paths.clone(),
            opts.checks.clone(),
        )]);
    }
    let brief = objective
        .split_once("\n\nProject boundaries for this objective\n")
        .map_or(objective, |(text, _)| text);
    static PARTS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)(?:[;\n]+|[.!?]\s+|,\s+|\s+(?:and(?: then)?|then|also|plus|alongside|while|&)\s+)"
    ).expect("assignment clauses")
    });
    static COUNT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(?:use\s+)?\d+\s+(?:independent\s+)?(?:workers?|agents?)$")
            .expect("worker count")
    });
    let keys = opts.paths.iter().map(|path| key(path)).collect::<Vec<_>>();
    // Preserve "A and B, then C and D" as two parallel stages. The old
    // clause splitter discarded "then" and launched all four at once.
    static THEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:[.,;!]?\s+)(?:and\s+)?then\b[\s,]+").expect("stage break")
    });
    static ORDER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(?:before|after|depends on|once finished|in order|sequentially|one at a time)\b").expect("ambiguous ordering")
    });
    if ORDER.is_match(brief) {
        return None;
    }
    let mut groups: Vec<(Vec<usize>, Vec<&str>)> = Vec::new();
    let mut stages = vec![None; keys.len()];
    for (stage, part) in THEN.split(brief).enumerate().flat_map(|(stage, text)| {
        PARTS
            .split(text)
            .map(|p| p.trim().trim_end_matches(['.', '!', '?']))
            .filter(|p| !p.is_empty() && !COUNT.is_match(p))
            .map(move |p| (stage, p))
    }) {
        let refs = references(part, &keys);
        if refs.is_empty() {
            return None;
        }
        for &index in &refs {
            if stages[index]
                .replace(stage)
                .is_some_and(|previous| previous != stage)
            {
                return None;
            }
        }
        if let Some((owned, clauses)) = groups
            .iter_mut()
            .find(|(owned, _)| refs.iter().any(|i| owned.contains(i)))
        {
            if !refs.iter().all(|i| owned.contains(i)) {
                return None;
            }
            clauses.push(part);
        } else {
            // A source and its export may be named together. Two unrelated
            // owners in one clause need the read-only planner to separate them.
            if refs.len() > 1
                && (refs.len() != 2
                    || refs
                        .iter()
                        .filter(|&&i| Output::path(&keys[i]) == Output::Code)
                        .count()
                        != 1
                    || !refs.iter().any(|&i| Output::path(&keys[i]).media()))
            {
                return None;
            }
            groups.push((refs, vec![part]));
        }
    }
    if groups.len() != slots || groups.iter().map(|(ids, _)| ids.len()).sum::<usize>() != keys.len()
    {
        return None;
    }
    // A filename alone can be the second half of a shared instruction.
    // Let the planner recover the missing action before choosing a mode.
    if groups.iter().any(|(ids, parts)| {
        parts.iter().all(|part| {
            let mut rest = key(part);
            for &i in ids {
                let file = keys[i].rsplit('/').next().unwrap_or(&keys[i]);
                rest = rest.replace(&keys[i], "").replace(file, "");
            }
            !rest.chars().any(char::is_alphabetic)
        })
    }) {
        return None;
    }
    groups.sort_by_key(|(ids, _)| ids[0]);
    let phases = groups
        .iter()
        .map(|(ids, _)| stages[ids[0]])
        .collect::<Option<Vec<_>>>()?;
    if phases[0] != 0
        || phases
            .windows(2)
            .any(|pair| pair[0] > pair[1] || pair[1] > pair[0] + 1)
    {
        return None;
    }
    let checks = opts
        .checks
        .iter()
        .map(|check| (check, references(check, &keys)))
        .collect::<Vec<_>>();
    Some(
        groups
            .into_iter()
            .enumerate()
            .map(|(index, (ids, parts))| {
                let paths = ids.iter().map(|&i| opts.paths[i].clone()).collect();
                let local = checks
                    .iter()
                    .filter(|(_, owners)| {
                        !owners.is_empty() && owners.iter().all(|i| ids.contains(i))
                    })
                    .map(|(check, _)| (*check).clone())
                    .collect();
                let mut task = assignment(parts.join(". "), paths, local);
                task.after = (0..index)
                    .filter(|&i| phases[i] + 1 == phases[index])
                    .map(|i| i + 1)
                    .collect();
                task
            })
            .collect(),
    )
}

pub(crate) fn validate_scoped_plan(run: &Value, work: &[Assignment]) -> Result<()> {
    if !yes(run, "scopedPlan") {
        return Ok(());
    }
    let approved = paths(&run["options"])
        .iter()
        .map(|p| key(p))
        .collect::<Vec<_>>();
    ensure!(
        work.len() == n(run, "count") as usize && !work.is_empty(),
        "Plan the selected workers within the approved paths."
    );
    assignments::validate(work)?;
    let mut seen = HashSet::new();
    let mut previous = None;
    let objective = s(run, "objective")
        .split("\n\nProject boundaries for this objective\n")
        .next()
        .unwrap_or_default()
        .trim();
    for item in work {
        ensure!(
            item.objective.trim() != objective
                && !item.checks.iter().any(|check| check.trim() == objective),
            "Separate the requested work into file-specific objectives and checks."
        );
        let mut first = approved.len();
        for path in &item.paths {
            let index = approved
                .iter()
                .position(|p| p == &key(path))
                .context("A proposed path is outside the selected files.")?;
            ensure!(seen.insert(index), "Two assignments claimed the same path.");
            first = first.min(index);
        }
        ensure!(
            first < approved.len() && previous.is_none_or(|i| i < first),
            "Keep worker numbers in the selected path order."
        );
        previous = Some(first);
    }
    ensure!(
        seen.len() == approved.len(),
        "The plan must account for every selected path."
    );
    Ok(())
}

fn assign_all(tx: &Tx, run: &mut Value, opts: &Options) -> Result<()> {
    let objective = s(run, "objective").to_owned();
    let lower = objective.to_lowercase();
    let count = routing::assign(tx, run, opts, &lower)?;
    if opts.roblox_team {
        let editing = opts.access == "write";
        run["editing"] = json!(editing);
        return roblox_team::schedule(tx, run, editing);
    }
    if objective == "/compact" {
        let mut job = task(run, "compact", 0, vec![]);
        let previous = crate::context::continuation::for_compaction(tx, &job, run)?;
        job["compactFrom"] = previous["id"].clone();
        job["astra"] = json!("auto");
        job["resolvedMode"] = previous["resolvedMode"].clone();
        job["modeReason"] = json!("Keep the existing conversation mode.");
        run["count"] = json!(1);
        run["mode"] = json!("solo");
        run["routingReason"] = json!("Compact the verified conversation thread.");
        tx.put("tasks", &job)?;
        return Ok(());
    }
    if opts.access == "write" {
        run["editing"] = json!(true);
        if !opts.assignments.is_empty() {
            ensure!(
                opts.assignments.len() <= count
                    && opts.assignments.iter().all(|v| v.objective.len() <= 32000
                        && v.specialty.len() <= 160
                        && v.checks.len() <= 64),
                "Assignments exceed the selected worker limit."
            );
            // Exact-byte verification is requested by a structured assignment.
            // A path mentioned in conversation never creates work by itself.
            if opts.assignments.iter().enumerate().all(|(i, a)| {
                a.paths == [format!("docs/temp/{}.txt", i + 1)]
                    && a.checks.iter().any(|check| check == "exact-bytes")
            }) {
                run["numbered"] = json!(true);
            }
            run["count"] = json!(opts.assignments.len());
            run["mode"] = json!(if opts.assignments.len() > 1 {
                "swarm"
            } else {
                "solo"
            });
            build(tx, run, &opts.assignments, None)?;
        } else if !opts.paths.is_empty() {
            ensure!(
                opts.paths.len() <= count * 64,
                "Select up to 64 paths per worker."
            );
            for (i, path) in opts.paths.iter().enumerate() {
                validate_relative(path)?;
                ensure!(
                    !opts.paths[..i].iter().any(|prior| overlap(prior, path)),
                    "Conflicting ownership for {path}. Assign it to one worker."
                );
            }
            let slots = count.min(opts.paths.len());
            run["count"] = json!(slots);
            run["mode"] = json!(if slots > 1 { "swarm" } else { "solo" });
            if let Some(assigned) = path_assignments(&objective, opts, slots) {
                build(tx, run, &assigned, None)?;
            } else {
                run["scopedPlan"] = json!(true);
                run["routingReason"] = json!(
                    "A read-only planner will match each selected path to its own work before editing."
                );
                tx.put("tasks", &task(run, "planner", 0, vec![]))?;
            }
        } else {
            tx.put("tasks", &task(run, "planner", 0, vec![]))?;
        }
    } else if count == 1 {
        tx.put("tasks", &task(run, "assistant", 1, vec![]))?;
    } else {
        let mut ids = vec![];
        for i in 1..=count {
            let mut t = task(run, "researcher", i, vec![]);
            t["specialty"] = json!(routing::research_slice(&objective, i, count));
            if opts.text_research {
                // Only a routing change may advance this stamp alongside the task.
                t["briefRevision"] = t["revision"].clone();
            }
            t["team"] = json!((i - 1) / 4 + 1);
            ids.push(t["id"].clone());
            tx.put("tasks", &t)?;
        }
        if count > 4 {
            let mut teams = Vec::new();
            for (i, deps) in ids.chunks(4).enumerate() {
                let t = task(run, "teamLead", i + 1, deps.to_vec());
                teams.push(t["id"].clone());
                tx.put("tasks", &t)?;
            }
            ids = teams;
        }
        tx.put("tasks", &task(run, "lead", 0, ids))?;
    }
    Ok(())
}
pub(crate) fn validate_options(opts: &Options) -> Result<()> {
    if opts.roblox_team {
        roblox_team::validate(opts)?;
    }
    if let Some(provider) = &opts.provider {
        provider.validate()?;
    }
    if !opts.target.is_empty() {
        crate::store::valid_id(&opts.target)?;
        ensure!(
            opts.route != "queue",
            "Choose a worker or Queue, then send again."
        );
    }
    ensure!(
        matches!(
            opts.effort.as_str(),
            "" | "medium" | "high" | "xhigh" | "max"
        ),
        "Choose Astra Medium or higher."
    );
    ensure!(
        matches!(
            opts.priority.as_str(),
            "" | "low" | "normal" | "high" | "urgent"
        ) && matches!(opts.mode.as_str(), "" | "auto" | "solo" | "swarm")
            && matches!(opts.access.as_str(), "" | "read" | "write")
            && matches!(opts.route.as_str(), "" | "auto" | "queue" | "steer")
            && opts.count <= 32 && opts.strategy_slots <= 32,
        "Invalid routing or priority."
    );
    ensure!(
        opts.worker_modes
            .keys()
            .all(|key| key.parse::<usize>().is_ok_and(|v| (1..=32).contains(&v))),
        "Worker overrides must name a worker between 1 and 32."
    );
    Ok(())
}

pub fn enqueue(tx: &Tx, run: &Value, opts: &Options) -> Result<()> {
    validate_options(opts)?;
    if opts.roblox_team {
        let project = tx.get("projects", s(run, "project"))?;
        ensure!(
            roblox_team::active(run) && !yes(run, "background") && run["side"].is_null()
                && run["reverse"].is_null() && s(run, "objective").trim() != "/compact",
            "Choose the Roblox team for a new main chat request."
        );
        let policy = crate::policy::Policy::load(tx, &project, None)?;
        roblox_team::require(tx, &project, run, &policy)?;
        if opts.access == "write" {
            policy.require(crate::policy::Operation::IsolatedEdit, false)?;
        }
    }
    if let Some(provider) = &opts.provider {
        provider.require_current(&tx.0)?;
    }
    let mut r = run.clone();
    // An inherited policy is a destination choice too, including when routing is off.
    r["providerRevision"]=json!(crate::providers::revision(&tx.0)?);
    r["pluginPin"] = crate::plugins::pin_for(tx, &tx.get("projects", s(run, "project"))?)?;
    crate::projects::sessions::bind(tx, &mut r)?;
    if let Some(reason) = dependency::observe(tx, &r)? {
        r["reason"] = json!(reason);
        tx.audit(&r, "Linked prerequisite", reason)?;
    }
    let prior = tx
        .scoped("runs", s(run, "project"), Some(s(run, "chat")))?
        .into_iter()
        .rev()
        .find(|r| active(s(r, "status")));
    if let Some(prior) = prior {
        r["waitRun"] = prior["id"].clone();
        if prior["reverse"].is_array() {
            dependency::bind_restoration(&mut r, &prior)?;
        } else if prior["restoreFirst"].is_object() {
            r["restoreFirst"] = prior["restoreFirst"].clone();
        }
    }
    // Capture run-wide requirements before any worker can be redirected.
    r["runChecks"] = crate::verification::run_checks(s(&r, "objective"));
    assign_all(tx, &mut r, opts)?;
    for mut t in for_run(tx, &r)? {
        if yes(&t, "routeReview") {
            r["status"] = json!("paused");
            r["reason"] = json!(provider::review::REASON);
        }
        if t["resolvedMode"].is_null() {
            crate::execution::assign(tx, &mut t, &r)?;
            tx.put("tasks", &t)?;
        }
    }
    r["corrections"] = json!([]);
    tx.put("runs", &r)?;
    if r["status"] == "paused" && yes(&r["options"], "reviewRoutes") {
        crate::background::notify(tx, &r)?;
    }
    checkpoint(tx, &r)?;
    if yes(&r, "editing") {
        crate::projects::prepare_edit(tx, s(&r, "project"))?;
    }
    tx.audit(
        &r,
        "Routing",
        &format!(
            "{} · {} worker(s) · {}",
            s(&r, "mode"),
            n(&r, "count"),
            s(&r, "routingReason")
        ),
    )
}

pub fn affected_by(all: &[Value], roots: &HashSet<String>) -> HashSet<String> {
    let mut affected = roots.clone();
    loop {
        let before = affected.len();
        for t in all {
            if t["dependencies"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|d| affected.contains(d.as_str().unwrap_or_default()))
            {
                affected.insert(s(t, "id").into());
            }
        }
        if before == affected.len() {
            break;
        }
    }
    affected
}
pub fn invalidate(
    tx: &Tx,
    r: &Value,
    roots: &HashSet<String>,
    why: &str,
) -> Result<HashSet<String>> {
    let all = for_run(tx, r)?;
    let mut affected = affected_by(&all, roots);
    // Refresh downstream assignments without recreating a committed plan.
    for planner in all
        .iter()
        .filter(|t| role(t) == "planner" && t["status"] == "completed")
    {
        affected.remove(s(planner, "id"));
    }
    for mut t in all.into_iter().filter(|v| affected.contains(s(v, "id"))) {
        ensure!(
            !yes(&t, "committing"),
            "Integration has started. Queue the update instead."
        );
        for k in [
            "review",
            "candidate",
            "patch",
            "retryAt",
            "guidance",
            "timingWaits",
            "timingPending",
            "editorDelay",
        ] {
            t[k] = Value::Null;
        }
        t["revision"] = json!(n(&t, "revision") + 1);
        t["status"] = match s(&t, "status") {
            "working" | "redirecting" | "verifying" => json!("redirecting"),
            "paused" | "pausing" => json!("paused"),
            "interrupted" => json!("interrupted"),
            "cancelled" | "stopping" => json!("cancelled"),
            _ => json!("queued"),
        };
        t["reason"] = json!(why);
        t["result"] = Value::Null;
        tx.put("tasks", &t)?;
    }
    for kind in ["evidence", "reviews"] {
        for mut e in tx.scoped(kind, s(r, "project"), Some(s(r, "chat")))? {
            if e["run"] == r["id"] && (affected.contains(s(&e, "task")) || !e["task"].is_string()) {
                e["status"] = json!("stale");
                e["reason"] = json!(why);
                tx.put(kind, &e)?;
            }
        }
    }
    Ok(affected)
}
fn meaningful_terms(value: &str) -> HashSet<String> {
    value
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| {
            w.len() >= 3
                && !matches!(
                    *w,
                    "the"
                        | "and"
                        | "add"
                        | "use"
                        | "fix"
                        | "for"
                        | "into"
                        | "change"
                        | "make"
                        | "worker"
                        | "with"
                        | "from"
                        | "that"
                        | "this"
                        | "should"
                        | "also"
                        | "have"
                        | "file"
                        | "using"
                        | "please"
                )
        })
        .map(str::to_lowercase)
        .collect()
}
pub fn steer(tx: &Tx, chat: &Value, opts: &Options, text: &str) -> Result<Option<String>> {
    steer_selection(tx,chat,opts,text,None)
}
pub(crate) fn steer_selection(
    tx:&Tx,chat:&Value,opts:&Options,text:&str,recipients:Option<&HashSet<String>>,
)->Result<Option<String>> {
    ensure!(
        opts.target.is_empty() || (opts.route != "queue" && text != "/compact"),
        "Clear the worker target before queuing or compacting."
    );
    if opts.route == "queue" || text == "/compact" {
        return Ok(None);
    }
    let explicit = !opts.target.is_empty() || opts.route == "steer";
    let runs = tx.scoped("runs", s(chat, "project"), Some(s(chat, "id")))?;
    let current = runs
        .iter()
        .filter(|v| v["branch"] == chat["branch"] && active(s(v, "status")))
        .find(|r| {
            if opts.target.is_empty() {
                !r["waitRun"].is_string() || r["status"] != "queued"
            } else {
                tx.find("tasks", &opts.target)
                    .ok()
                    .flatten()
                    .is_some_and(|t| t["run"] == r["id"])
            }
        });
    let Some(r) = current else {
        ensure!(!explicit, "The target is not running in this conversation.");
        return Ok(None);
    };
    // A correction inherits its recipient's file rights. Never allow an
    // incoming read-only message to change the instructions of an editor.
    if (yes(r, "editing") || r["options"]["access"] == "write") && opts.access != "write" {
        ensure!(
            !explicit,
            "This worker can edit files. Clear the worker target and choose Queue for a separate read-only request, or explicitly select Isolated changes to steer it."
        );
        return Ok(None);
    }
    if yes(&r["options"], "textResearch") || r["hubSession"].is_string() {
        ensure!(!explicit, "Send a separate request. This assignment is limited to its approved brief.");
        return Ok(None);
    }
    if r["reverse"].is_array() {
        ensure!(
            !explicit,
            "A restoring worker can only apply its verified reversal. Queue a new request instead."
        );
        return Ok(None);
    }
    let mut r = r.clone();
    let lower = text.to_lowercase();
    let terms = meaningful_terms(&lower);
    let correction = [
        "actually",
        "correction",
        "instead",
        "change",
        "adjust",
        "also add",
        "add ",
        "stop ",
        "don't",
        "do not",
        "fix ",
        "use ",
        "replace ",
    ]
    .iter()
    .any(|s| lower.starts_with(s));
    let members = for_run(tx, &r)?
        .into_iter()
        .filter(|v| {
            matches!(
                role(v),
                "implementer" | "assistant" | "planner" | "researcher"
            ) && v["status"] != "cancelled"
                && !(role(v) == "planner" && v["status"] == "completed")
        })
        .collect::<Vec<_>>();
    let ranked = members
        .iter()
        .map(|t| {
            let key = s(t, "id");
            let priority_terms =
                meaningful_terms(&format!("{} {}", t["paths"], s(t, "specialty")).to_lowercase());
            let labels = s(t, "objective");
            let score = if let Some(ids)=recipients {
                if ids.contains(key) {100} else {0}
            } else if !opts.target.is_empty() {
                if opts.target == key { 100 } else { 0 }
            } else if lower.split("worker ").skip(1).any(|v| {
                v.split(|c: char| !c.is_ascii_digit())
                    .next()
                    .and_then(|v| v.parse::<i64>().ok())
                    == Some(n(t, "number"))
            }) {
                90
            } else {
                (priority_terms.intersection(&terms).count() * 5
                    + meaningful_terms(&labels.to_lowercase())
                        .intersection(&terms)
                        .count())
                .min(80)
            };
            (score, key)
        })
        .collect::<Vec<_>>();
    let best = ranked.iter().map(|(x, _)| *x).max().unwrap_or(0);
    let direct = [
        "actually",
        "correction",
        "instead",
        "don't",
        "do not",
        "stop ",
    ]
    .iter()
    .any(|p| lower.starts_with(p));
    let targeted = explicit || best >= 5 || correction && best > 0 || direct && members.len() == 1;
    if !targeted {
        return Ok(None);
    }
    ensure!(
        opts.target.is_empty() || best > 0,
        "Choose an implementation worker in this conversation."
    );
    let selected = ranked
        .iter()
        .filter(|(score, _)| *score == best)
        .map(|(_, k)| k.to_string())
        .collect::<HashSet<_>>();
    ensure!(!selected.is_empty(), "No active owner for this correction.");
    ensure!(recipients.is_none_or(|ids| ids==&selected),"One of the selected workers changed.");
    // Steering cannot silently redirect an explicit provider choice or
    // replace a running worker's billing destination.
    if let Some(choice) = &opts.provider {
        choice.require_current(&tx.0)?;
        let requested = json!(choice);
        if members.iter().filter(|t| selected.contains(s(t, "id"))).any(|t| {
            let active = if t["provider"].is_null() {
                &r["options"]["provider"]
            } else {
                &t["provider"]
            };
            active != &requested
        }) {
            ensure!(
                !explicit,
                "This worker uses different provider settings. Queue a new request or first update the inactive worker."
            );
            return Ok(None);
        }
    }
    if for_run(tx, &r)?
        .iter()
        .any(|v| role(v) == "coordinator" && (v["status"] == "working" || yes(v, "committing")))
        || tx
            .scoped("effects", s(&r, "project"), Some(s(&r, "chat")))?
            .iter()
            .any(|e| {
                e["kind"] == "integration"
                    && e["run"] == r["id"]
                    && matches!(s(e, "status"), "sending" | "hold")
            })
    {
        if explicit {
            bail!("Integration is already in progress. Queue the correction.");
        }
        return Ok(None);
    }
    r["revision"] = json!(n(&r, "revision") + 1);
    r["status"] = json!("redirecting");
    r["technical"] = json!("pending");
    // A shared instruction may refine several briefs, never erase individual assignments.
    let replaces = recipients.is_none() && crate::execution::supersedes(text);
    let revision = n(&r, "revision");
    r["corrections"]
        .as_array_mut()
        .context("Missing plan")?
        .push(json!({"text":text,"targets":selected,"at":now(),"replaces":replaces,"revision":revision}));
    invalidate(
        tx,
        &r,
        &selected,
        "Correction awaiting worker acknowledgement",
    )?;
    for key in selected {
        let mut t = tx.get("tasks", &key)?;
        if replaces {
            if !t["initialAssignment"].is_object() {
                t["initialAssignment"] = json!({"objective":t["objective"],"criteria":t["criteria"],"specialty":t["specialty"],"outputs":t["outputs"],"outputChecks":t["outputChecks"]});
            }
            // Keep ownership and permission boundaries, replace only the
            // requested work. The original and every correction are retained.
            t["assignmentSince"] = r["revision"].clone();
            t["objective"] = json!(text);
            t["criteria"] = json!([text]);
            t["specialty"] = json!("");
            t["outputs"] = json!([]);
            for mut item in tx.scoped("inbox", s(&r, "project"), Some(s(&r, "chat")))? {
                if item["task"] == key && item["run"] == r["id"] && item["status"] != "obsolete" {
                    item["status"] = json!("obsolete");
                    tx.put("inbox", &item)?;
                }
            }
        } else {
            t["criteria"]
                .as_array_mut()
                .context("Missing criteria")?
                .push(json!(text));
        }
        t["lastCorrection"] = json!(text);
        crate::execution::assign(tx, &mut t, &r)?;
        tx.put("tasks", &t)?;
        tx.put("inbox",&json!({"id":id(),"task":key,"run":r["id"],"project":r["project"],"chat":r["chat"],"revision":t["revision"],"text":text,"from":"user","targeted":!opts.target.is_empty(),"status":"pending","at":now()}))?;
    }
    let active=for_run(tx,&r)?.into_iter().filter(|t|role(t)=="implementer").map(|t|
        json!({"id":t["id"],"number":t["number"],"objective":t["objective"],"specialty":t["specialty"],"criteria":t["criteria"],"paths":t["paths"],"initialAssignment":t["initialAssignment"],"outputs":t["outputs"],"outputChecks":t["outputChecks"],"assignmentSince":t["assignmentSince"]})
    ).collect::<Vec<_>>();
    if !active.is_empty() {
        r["activeAssignments"] = json!(active);
    }
    tx.put("runs", &r)?;
    checkpoint(tx, &r)?;
    tx.audit(&r, "Correction received", text)?;
    Ok(Some(s(&r, "id").to_owned()))
}

pub(crate) fn require_worker(tx: &Tx, project: &Value, run: &Value, task: &Value) -> Result<()> {
    use crate::policy::{Operation, Policy};
    let op = if yes(run, "editing") && role(task) != "advisor" {
        Operation::IsolatedEdit
    } else {
        Operation::Read
    };
    let policy = Policy::load(tx, project, Some(task))?;
    policy.require(op, false)?;
    if roblox_team::active(run) {
        roblox_team::require(tx, project, run, &policy)?;
    }
    if !run["connectorSource"].is_null() || !task["request"]["connectorSource"].is_null() {
        let access = crate::connector::reader_scope(tx, project, task)?;
        ensure!(
            crate::connector::may_reuse(run, &access)
                && crate::connector::may_reuse(&task["request"], &access),
            "This assignment used a private linked source. Start a new request with the current permissions."
        );
    }
    crate::projects::sessions::require(tx, run)
}

pub fn control(
    tx: &Tx,
    project: &Value,
    r: &mut Value,
    task: Option<&str>,
    command: &str,
) -> Result<()> {
    let all = for_run(tx, r)?;
    let roots = all
        .iter()
        .filter(|t| task.is_none_or(|id| t["id"] == id))
        .map(|v| s(v, "id").to_owned())
        .collect::<HashSet<_>>();
    let affected = if matches!(command, "cancel" | "retry") {
        affected_by(&all, &roots)
    } else {
        roots.clone()
    };
    if command == "retry" || command == "resume" {
        ensure!(command != "resume" || !all.iter().any(|t| roots.contains(s(t, "id"))
            && yes(t, "routeReview") && t["status"] == "paused"),
            "Preview the held routes in Activity before resuming.");
        dependency::released(tx, r)?;
        let op = if yes(r, "editing") {
            crate::policy::Operation::IsolatedEdit
        } else {
            crate::policy::Operation::Read
        };
        crate::policy::Policy::load(tx, project, None)?.require(op, false)?;
        let sources_changed = crate::projects::sessions::bind(tx, r)?;
        if sources_changed || r["permission"] != project["permission"] {
            ensure!(
                all.iter().all(|t| !yes(t, "committing")),
                "Reconcile previous integration before retrying."
            );
            r["permission"] = project["permission"].clone();
            r["revision"] = json!(n(r, "revision") + 1);
            r["technical"] = json!("pending");
            let changed = all
                .iter()
                .filter(|v| matches!(role(v), "verification" | "critic" | "coordinator"))
                .map(|t| s(t, "id").to_owned())
                .collect();
            invalidate(
                tx,
                r,
                &changed,
                "Permission changed. Review must be renewed.",
            )?;
        }
    }
    let mut changed = false;
    for item in all.iter().filter(|v| affected.contains(s(v, "id"))) {
        let mut t = tx.get("tasks", s(item, "id"))?;
        let root = roots.contains(s(&t, "id"));
        ensure!(
            !yes(&t, "committing"),
            "The verified commit is being recorded. Wait for its receipt before stopping."
        );
        if !root && command == "retry" && !yes(&t, "dependencyCancelled") {
            continue;
        }
        let state = match (command, s(&t, "status")) {
            ("pause", "working" | "verifying" | "redirecting") => "pausing",
            ("pause", "queued") => "paused",
            ("cancel", "working" | "verifying" | "pausing" | "redirecting") => "stopping",
            ("cancel", "queued" | "paused" | "blocked" | "interrupted") => "cancelled",
            ("resume", "paused" | "interrupted")
            | ("retry", "blocked" | "cancelled" | "interrupted") => "queued",
            _ => continue,
        };
        if state == "queued" {
            require_worker(tx, project, r, &t)?;
            if t["researchReceipt"].is_object() {
                provider::research::verified(tx,r,&t,1)?;
            }
            if t["apiCheckpoint"].is_string() && t["retryCollection"].is_null() {
                ensure!(t["apiContinuation"].is_object(),
                    "Inspect the retained edit and apply a single signed-in Astra effort before continuing.");
                provider::verify_continuation(tx,r,&t,s(&t["apiContinuation"],"lane"))?;
            }
            t["retryAt"] = Value::Null;
            if t["usageWait"].is_object(){
                t["usageWait"]["manual"]=json!(true);
                t["usageWait"]["verifiedUntil"]=Value::Null;
            }
            t["dependencyCancelled"] = json!(false);
            if command == "retry" {
                // A failed local recheck must stay local on subsequent retries.
                if t["retryCollection"].is_null()
                    && role(&t) == "implementer"
                    && t["worktree"].is_object()
                    && t["merge"].is_null()
                    && r["writerChange"].is_null()
                    && r["reverse"].is_null()
                    && let Some(files) = crate::integration::eof::diagnostic(s(&t, "reason"))
                {
                    t["retryCollection"] =
                        json!({"files":files,"revision":t["revision"],"runRevision":r["revision"]});
                }
                if !t["researchReceipt"].is_object() {
                    t["worker"] = json!(id());
                }
            }
        } else if command == "cancel" {
            t["dependencyCancelled"] = json!(!root);
        }
        t["status"] = json!(state);
        t["reason"] = json!(if root {
            format!("Requested {command}")
        } else {
            format!("Dependency {command}")
        });
        if state == "queued" && yes(&t, "routeReview") {
            provider::review::hold(&mut t);
        }
        tx.put("tasks", &t)?;
        changed = true;
    }
    ensure!(changed, "This action no longer applies.");
    crate::scheduler::aggregate(tx, r)?;
    checkpoint(tx, r)?;
    tx.audit(r, "Worker control", command)
}

/// Create work from a previously authorized standing objective. This never
/// impersonates a message in the user's active conversation.
pub(crate) fn internal(
    tx: &Tx,
    p: &Value,
    objective: &str,
    opts: &Options,
    origin: &str,
) -> Result<Value> {
    ensure!(
        matches!(origin, "writer" | "proactive" | "assigned"),
        "Unknown source of work."
    );
    crate::policy::Policy::load(tx, p, None)?.require(
        if opts.access == "write" {
            crate::policy::Operation::IsolatedEdit
        } else {
            crate::policy::Operation::Read
        },
        false,
    )?;
    let chat = id();
    let branch = id();
    let run = id();
    let message = id();
    let at = crate::store::now();
    let text = crate::secrets::redact(objective);
    ensure!(
        origin != "proactive" || text == objective,
        "Review the exact objective before authorizing background work."
    );
    tx.put("chats",&json!({"id":chat,"branch":branch,"project":p["id"],"background":true,"revision":1,"archived":false,"title":text.chars().take(72).collect::<String>(),"at":at}))?;
    tx.put("messages",&json!({"id":message,"run":run,"chat":chat,"project":p["id"],"branch":branch,"role":"user","origin":origin,"text":text,"at":at,"revision":1}))?;
    let objective = json!({"id":run,"message":message,"branch":branch,"chat":chat,"project":p["id"],"background":true,"origin":origin,"permission":p["permission"],"technical":"pending","user":"pending","writing":"none","publication":"none","at":at,"status":"queued","revision":1,"turn":1,"objective":text,"reason":"Authorized objective","options":opts});
    enqueue(tx, &objective, opts)?;
    tx.get("runs", &run)
}
