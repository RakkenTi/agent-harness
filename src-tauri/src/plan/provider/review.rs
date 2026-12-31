//! One-shot review of planned edits. A preview uses cached evidence and reserves
//! nothing. Resume queues only reviewed rows. Dispatch still checks every grant.
use super::*;
use crate::{
    provider_host::{self, native},
    providers,
};

pub(crate) const REASON: &str =
    "Preview worker routes in Activity, then resume the reviewed workers.";

pub(crate) fn hold(task: &mut Value) {
    task["routeReceipt"] = Value::Null;
    task["routeReview"] = json!(true);
    task["status"] = json!("paused");
    task["reason"] = json!(REASON);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    task: String,
    stamp: String,
}

fn scoped(tx: &Tx, project: &Value, chat: &Value, id: &str) -> Result<Value> {
    let run = tx.get("runs", id)?;
    ensure!(
        run["project"] == project["id"]
            && run["chat"] == chat["id"]
            && chat["project"] == project["id"]
            && run["branch"] == chat["branch"]
            && !yes(chat, "archived")
            && yes(&run, "editing")
            && !yes(&run, "background")
            && run["side"].is_null()
            && run["hubSession"].is_null()
            && run["options"]["hub"].is_null()
            && run["commit"].is_null()
            && run["permission"] == project["permission"]
            && run["reverse"].is_null()
            && run["writerChange"].is_null(),
        "The editing request or project access changed. Review its current permissions."
    );
    crate::policy::Policy::load(tx, project, None)?
        .require(crate::policy::Operation::IsolatedEdit, false)?;
    crate::projects::sessions::require(tx, &run)?;
    Ok(run)
}

fn eligible(t: &Value) -> bool {
    matches!(role(t), "implementer" | "critic")
        && matches!(
            s(t, "status"),
            "queued" | "paused" | "blocked" | "cancelled" | "interrupted"
        )
        && !yes(t, "committing")
        && t["retryCollection"].is_null()
        && t["apiCheckpoint"].is_null()
}

fn pending(t: &Value) -> bool {
    eligible(t)
        && yes(t, "routeReview")
        && t["status"] == "paused"
        && n(t, "attempts") == 0
        && t["retryAt"].is_null()
        && !yes(t, "dependencyCancelled")
}

// Bind the reviewed order to the actual assignment until its first lease.
// Queue priority, timestamps and transient resource waits can change freely.
// Availability and spending are independently checked again at reservation.
fn binding(tx: &Tx, project: &Value, run: &Value, t: &Value) -> Result<Value> {
    let selector = native::pending_selector(tx, t, run, project)?;
    let order = match providers::job(&tx.0, "review", run, t, vec!["tools".into()])? {
        Some(job) => providers::order(&tx.0, &job)?,
        None => vec!["native".to_owned()],
    };
    Ok(json!(hash(serde_json::to_vec(&json!([
        project["id"], project["permission"], run["id"], run["branch"], run["revision"],
        run["options"], providers::revision(&tx.0)?, order, selector,
        t["id"], t["revision"], t["worker"], t["role"], t["number"], t["provider"],
        t["objective"], t["paths"], t["criteria"], t["outputs"], t["dependencies"],
        t["specialty"], t["astra"], t["ultra"]
    ]))?)))
}

pub(crate) fn needs_review(tx: &Tx, project: &Value, run: &Value, t: &Value) -> bool {
    yes(&run["options"], "reviewRoutes")
        && matches!(role(t), "implementer" | "critic")
        && n(t, "attempts") == 0
        && t["retryAt"].is_null()
        && t["retryCollection"].is_null()
        && !binding(tx, project, run, t).is_ok_and(|stamp| stamp == t["routeReceipt"])
}

fn inspect(
    tx: &Tx,
    project: &Value,
    run: &Value,
    t: &Value,
    offers: &[providers::Evidence],
    at: i64,
) -> Result<Value> {
    ensure!(
        t["project"] == project["id"]
            && t["chat"] == run["chat"]
            && t["branch"] == run["branch"]
            && t["run"] == run["id"]
            && eligible(t),
        "Worker changed. Preview again."
    );
    require_worker(tx, project, run, t)?;
    let revision = providers::revision(&tx.0)?;
    if t["provider"].is_null() && run["options"]["provider"].is_null() {
        ensure!(
            n(run, "providerRevision") == revision,
            "Inherited provider settings changed. Review the worker's provider choice."
        );
    }
    let selector = native::pending_selector(tx, t, run, project)?;
    let mut data = match providers::job(&tx.0, "preview", run, t, vec!["tools".into()])? {
        Some(job) => {
            let mut evidence = native::bind(offers, &selector);
            if yes(project, "trusted") {
                providers::direct::bind_scope(&mut evidence, run, t);
            }
            providers::settings_with_evidence(
                &tx.0,
                json!({
                    "op":"preview","expected":revision,"project":job.project,"job":job.job,
                    "worker":job.worker,"slot":job.slot,"role":job.role,"private":job.private,
                    "team":job.team,"order":job.order,"capabilities":job.capabilities
                }),
                &evidence,
                at,
            )?
        }
        None => json!({"enabled":false,"source":"default","revision":revision,
            "order":["native"],"checks":[],"reason":"Routing off. Native availability is checked at launch."}),
    };
    data["nativeSelector"] = json!(selector);
    let mut row = json!({"task":t["id"],"revision":t["revision"],"data":data});
    if pending(t) && (data["enabled"] == false || data["lane"].is_string()) {
        // Include the full assignment, policy revision, effective order, selected
        // model and evidence result. Peer activity alone need not invalidate it.
        row["stamp"] = json!(hash(serde_json::to_vec(&json!([
            run["id"],
            run["revision"],
            run["options"],
            project["permission"],
            t,
            data
        ]))?));
    }
    Ok(row)
}

pub(crate) fn preview(tx: &Tx, q: &Value) -> Result<Value> {
    let project = tx.get("projects", s(q, "project"))?;
    let chat = tx.get("chats", s(q, "chat"))?;
    let run = scoped(tx, &project, &chat, s(q, "run"))?;
    ensure!(
        q["branch"] == run["branch"] && q["revision"] == run["revision"],
        "Plan changed. Preview again."
    );
    let at = provider_host::now();
    let offers = provider_host::offers(tx.1, s(&project, "id"), at);
    let rows = for_run(tx, &run)?
        .iter()
        .filter(|t| eligible(t))
        .map(|t| {
            inspect(tx, &project, &run, t, &offers, at).unwrap_or_else(
                |e| json!({"task":t["id"],"revision":t["revision"],"hold":e.to_string()}),
            )
        })
        .collect::<Vec<_>>();
    Ok(json!({"revision":providers::revision(&tx.0)?,"rows":rows}))
}

pub(crate) fn resume(
    tx: &Tx,
    project: &Value,
    chat: &Value,
    id: &str,
    reviews: &[Receipt],
) -> Result<()> {
    let mut run = scoped(tx, project, chat, id)?;
    ensure!(
        yes(&run["options"], "reviewRoutes") && (1..=33).contains(&reviews.len()),
        "Choose one or more reviewed workers."
    );
    dependency::require(tx, &run)?;
    let at = provider_host::now();
    let offers = provider_host::offers(tx.1, s(project, "id"), at);
    let mut unique = HashSet::new();
    for receipt in reviews {
        let mut t = tx.get("tasks", &receipt.task)?;
        ensure!(
            unique.insert(&receipt.task)
                && pending(&t)
                && !tx.0.query_row(
                    "SELECT EXISTS(SELECT 1 FROM leases WHERE owner=?)",
                    [&receipt.task],
                    |r| r.get::<_, bool>(0)
                )?,
            "Only workers waiting for route review can resume here."
        );
        let row = inspect(tx, project, &run, &t, &offers, at)?;
        ensure!(
            row["stamp"].as_str() == Some(receipt.stamp.as_str()),
            "The assignment, provider settings or availability changed. Preview again."
        );
        t["routeReceipt"] = binding(tx, project, &run, &t)?;
        t["routeReview"] = json!(false);
        if t["usageWait"].is_object() {
            // Route approval never supplies or extends funding evidence.
            for field in ["verifiedUntil", "verifiedLane", "checkedAt"] {
                t["usageWait"][field] = Value::Null;
            }
        }
        t["status"] = json!("queued");
        t["reason"] = json!("Routes reviewed. Waiting for dependencies or capacity.");
        tx.put("tasks", &t)?;
    }
    crate::scheduler::aggregate(tx, &mut run)?;
    checkpoint(tx, &run)?;
    tx.audit(
        &run,
        "Worker routes",
        &format!("Resumed {} reviewed workers.", reviews.len()),
    )
}
