//! The board is an alternate view of a linked assignment. It never starts work.
use super::*;
use crate::plan;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Change {
    entry: String,
    version: i64,
    permission: i64,
    task: String,
    revision: i64,
    worker: String,
    status: String,
    specialty: Option<String>,
    provider: Option<crate::providers::Selection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exchange: Option<Peer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Peer {
    task: String,
    worker: String,
    status: String,
    revision: i64,
}

pub(crate) fn apply(tx: &Tx, project: &Value, chat: &Value, change: &Change) -> Result<()> {
    let pid = s(project, "id");
    tx.authorize(pid, s(chat, "id"), Some(change.permission))?;
    let rows = tx
        .cards(pid)?
        .into_iter()
        .map(|row| (s(&row, "id").to_owned(), row))
        .collect::<HashMap<_, _>>();
    let card = rows.get(&change.entry).context("Reopen this card.")?;
    ensure!(
        card["version"] == change.version
            && !s(card, "run").is_empty()
            && !rows.values().any(|c| c["run"] == card["run"]
                && (c["decision"] == "approve" || c["status"] == "complete")),
        "This card changed or the run has approved work. Review it again."
    );
    ensure_current(tx, pid, card)?;
    validate(tx, pid, &rows, &HashSet::from([change.entry.clone()]))?;
    let run = local(tx, pid, "runs", s(card, "run"))?;
    ensure!(
        run["chat"] == chat["id"]
            && run["branch"] == chat["branch"]
            && run["revision"] == card["sourceVersion"]
            && run["permission"] == change.permission
            && matches!(
                s(&run, "status"),
                "working" | "queued" | "paused" | "blocked" | "interrupted"
            )
            && run["user"] != "accepted"
            && run["commit"].is_null()
            && run["side"].is_null()
            && !yes(&run, "background")
            && run["hubSession"].is_null()
            && run["options"]["hub"].is_null()
            && !yes(&run["options"], "textResearch")
            && run["reverse"].is_null()
            && run["writerChange"].is_null()
            && yes(&run, "editing")
            && tx.find("chats", s(chat, "id"))?.is_some(),
        "Open the current editing run in its original conversation."
    );
    let mut task = local(tx, pid, "tasks", &change.task)?;
    ensure!(
        task["run"] == run["id"]
            && task["chat"] == run["chat"]
            && task["branch"] == run["branch"]
            && task["revision"] == change.revision
            && task["worker"] == change.worker
            && !change.worker.is_empty()
            && task["role"] == "implementer"
            && task["status"] == change.status
            && matches!(
                s(&task, "status"),
                "queued" | "paused" | "blocked" | "interrupted"
            )
            && !yes(&task, "committing")
            && task["retryCollection"].is_null()
            && !tx.0.query_row(
                "SELECT EXISTS(SELECT 1 FROM leases WHERE owner=?)",
                [&change.task],
                |r| r.get::<_, bool>(0)
            )?,
        "This worker changed or is busy. Inspect its current assignment."
    );
    if let Some(peer) = &change.exchange {
        ensure!(
            change.specialty.is_none() && change.provider.is_none(),
            "Choose one worker change."
        );
        return exchange(tx, project, &run, &task, peer);
    }
    let specialty = match (&change.specialty, &change.provider) {
        (None, Some(provider)) => {
            return plan::provider::set(tx, project, chat, &change.task, change.revision, provider);
        }
        (Some(value), None) => value.trim(),
        _ => bail!("Choose one worker change."),
    };
    plan::require_worker(tx, project, &run, &task)?;
    ensure!(
        task["attempts"] == 0 && task["tree"].is_null() && task["patch"].is_null()
        && !tx.0.query_row("SELECT EXISTS(SELECT 1 FROM records WHERE collection='attempts' AND project=? AND chat=? AND json_extract(body,'$.task')=?)",
            [pid,s(chat,"id"),&change.task],|row|row.get::<_,bool>(0))?,
        "Only a worker awaiting its first attempt can change specialty."
    );
    ensure!(
        (1..=160).contains(&specialty.len())
            && !specialty
                .chars()
                .any(|c| c.is_control()
                    || matches!(c,'\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
            && crate::secrets::inspect(specialty.as_bytes()).is_ok()
            && redact(specialty) == specialty,
        "Use a short specialty without secrets or control characters."
    );
    if task["specialty"] == specialty {
        return Ok(());
    }
    let mut next = task.clone();
    next["specialty"] = json!(specialty);
    crate::execution::assign(tx, &mut next, &run)?;
    ensure!(
        ["resolvedMode", "ultra", "outputChecks", "astra", "effort"]
            .iter()
            .all(|&k| next[k] == task[k]),
        "That specialty changes model settings or output checks. Review the assignment in Activity."
    );
    task["specialty"] = next["specialty"].take();
    task["modeReason"] = next["modeReason"].take();
    task["revision"] = json!(change.revision + 1);
    tx.put("tasks", &task)?;
    plan::checkpoint(tx, &run)?;
    tx.audit(
        &json!({"project":pid,"chat":chat["id"],"run":run["id"],"task":change.task}),
        "Worker specialty",
        "Specialty updated before first attempt.",
    )
}

// Move the complete brief and file set, keeping worker IDs, slots, routing,
// settings and dependency edges fixed. No partial swap or new worker dispatch.
fn exchange(tx: &Tx, project: &Value, run: &Value, first: &Value, peer: &Peer) -> Result<()> {
    let graph = plan::for_run(tx, run)?;
    let second = graph
        .iter()
        .find(|t| t["id"] == peer.task)
        .context("The other assignment is unavailable.")?;
    ensure!(
        first["id"] != second["id"]
            && second["worker"] == peer.worker
            && second["worker"] != first["worker"]
            && !peer.worker.is_empty()
            && second["revision"] == peer.revision
            && second["status"] == peer.status
            && first["number"] != second["number"]
            && first["dependencies"] == second["dependencies"]
            && first["denied"] == second["denied"]
            && first["team"] == second["team"]
            && !yes(run, "scopedPlan")
            && !yes(run, "numbered")
            && run["recovery"].is_null()
            && !run["corrections"].as_array().is_some_and(|v| !v.is_empty()),
        "Choose two unchanged independent specialists with matching permissions and no corrections."
    );
    for task in [first, second] {
        let key = s(task, "id");
        ensure!(
            task["role"] == "implementer"
                && task["project"] == project["id"]
                && task["branch"] == run["branch"]
                && task["chat"] == run["chat"]
                && matches!(s(task, "status"), "queued" | "paused")
                && task["attempts"] == 0
                && !yes(task, "committing")
                && [
                    "tree",
                    "patch",
                    "retryCollection",
                    "usageWait",
                    "guidance",
                    "initialAssignment",
                    "request",
                    "assignmentSince"
                ]
                .iter()
                .all(|k| task[*k].is_null())
                && !tx.0.query_row(
                    "SELECT EXISTS(SELECT 1 FROM leases WHERE owner=?1)
                    OR EXISTS(SELECT 1 FROM records WHERE collection IN ('attempts','inbox')
                    AND project=?2 AND chat=?3 AND json_extract(body,'$.task')=?1)",
                    [key, s(project, "id"), s(run, "chat")],
                    |row| row.get::<_, bool>(0)
                )?,
            "Only unstarted workers without retained work or pending messages can exchange assignments."
        );
        plan::require_worker(tx, project, run, task)?;
        let paths = plan::paths(task);
        ensure!(!paths.is_empty(), "Both workers need owned files.");
        for path in paths {
            crate::projects::validate_relative(&path)?;
            ensure!(
                !graph.iter().any(|other| other["id"] != task["id"]
                    && plan::role(other) == "implementer"
                    && plan::paths(other)
                        .iter()
                        .any(|candidate| crate::integration::overlap(candidate, &path))),
                "File ownership overlaps another assignment."
            );
        }
    }
    for node in &graph {
        let depends = |task: &Value| {
            node["dependencies"]
                .as_array()
                .is_some_and(|ids| ids.contains(&task["id"]))
        };
        ensure!(
            depends(first) == depends(second),
            "A dependent step requires a specific worker."
        );
    }
    let routes = |task: &Value| -> Result<Option<Vec<String>>> {
        crate::providers::job(&tx.0, &id(), run, task, vec!["tools".into()])?
            .map(|job| crate::providers::order(&tx.0, &job))
            .transpose()
    };
    ensure!(
        routes(first)? == routes(second)?,
        "Provider routes differ. Review both worker settings first."
    );
    let prepare = |worker: &Value, incoming: &Value| -> Result<Value> {
        let mut next = worker.clone();
        for key in ["objective", "paths", "criteria", "outputs"] {
            next[key] = incoming[key].clone();
        }
        crate::execution::assign(tx, &mut next, run)?;
        ensure!(
            next["outputChecks"] == incoming["outputChecks"]
                && ["astra", "resolvedMode", "ultra", "effort"]
                    .iter()
                    .all(|key| next[*key] == worker[*key]),
            "The reassignment changes verification or model settings. Review both specialties."
        );
        next["revision"] = json!(n(worker, "revision") + 1);
        plan::require_worker(tx, project, run, &next)?;
        Ok(next)
    };
    let a = prepare(first, second)?;
    let b = prepare(second, first)?;
    for task in [&a, &b] {
        tx.put("tasks", task)?;
        tx.audit(
            &json!({"project":project["id"],"chat":run["chat"],"run":run["id"],"task":task["id"]}),
            "Worker reassignment",
            "Unstarted brief, file ownership and acceptance criteria exchanged.",
        )?;
    }
    plan::checkpoint(tx, run)
}
