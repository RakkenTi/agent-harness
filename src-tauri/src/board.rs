//! Project-local human decisions. These records never dispatch work or modify linked sources.
#[cfg(not(windows))]
use crate::portable::{id, now};
use crate::secrets::redact;
#[cfg(windows)]
use crate::store::{Tx, id, n, now, s, yes};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

mod checkpoints;
#[cfg(windows)]
pub(crate) mod worker;
#[cfg(windows)]
pub(crate) mod revision;

#[cfg(not(windows))]
fn s<'a>(obj: &'a Value, field: &str) -> &'a str {
    obj[field].as_str().unwrap_or_default()
}
#[cfg(not(windows))]
fn n(obj: &Value, field: &str) -> i64 {
    obj[field].as_i64().unwrap_or_default()
}

// Each host supplies one transaction. It authorizes the project and resolves
// only its supported links. Both hosts use the same mutation and graph checks.
pub(crate) trait BoardStore {
    fn authorize(&self, project: &str, chat: &str, permission: Option<i64>) -> Result<()>;
    fn cards(&self, project: &str) -> Result<Vec<Value>>;
    fn record(&self, project: &str, kind: &str, key: &str) -> Result<Value>;
    fn store_card(&self, card: &Value) -> Result<()>;
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    items: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    permission: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Item {
    op: String,
    entry: String,
    version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    requirements: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    acceptance_criteria: Option<String>,
    source: String,
    reference: String,
    source_version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    run: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dependencies: Option<Vec<String>>,
    checked: bool,
    note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    draft_decision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    imported: Option<ImportedReview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checkpoint_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checkpoint_version: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    restore_fields: Option<Vec<String>>,
}

// A Markdown file describes an earlier review. It can never approve a card,
// attach a source, import a draft or set the local version.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportedReview {
    version: i64,
    status: String,
    decision: String,
}

impl ImportedReview {
    fn lane(&self, checked: bool) -> Result<&'static str> {
        ensure!(
            self.version > 0
                && matches!(
                    (self.status.as_str(), self.decision.as_str()),
                    ("complete", "approve" | "reject")
                        | (
                            "backlog" | "review" | "working",
                            "" | "incomplete" | "reopen"
                        )
                ),
            "Check the imported review state."
        );
        Ok(match (checked, self.status.as_str()) {
            (true, _) | (_, "review" | "complete") => "review",
            (_, "working") => "working",
            _ => "backlog",
        })
    }
}

fn text(v: &mut Value, item: &Item) -> Result<()> {
    let title = item.title.as_deref().unwrap_or_else(|| s(v, "title"));
    let body = item.body.as_deref().unwrap_or_else(|| s(v, "body"));
    ensure!(
        !title.trim().is_empty() && title.chars().count() <= 220 && body.len() <= 16000,
        "Include a short title and limit details to 16 KB."
    );
    if let Some(title) = &item.title {
        v["title"] = json!(redact(title.trim()));
    }
    if let Some(body) = &item.body {
        v["body"] = json!(redact(body.trim()));
    }
    Ok(())
}

// Local descriptions only. The owner is a display label, never a worker
// identity, assignment, destination, or authority to perform an action.
fn fields(row: &mut Value, item: &Item) -> Result<()> {
    for (key, value) in [
        ("owner", &item.owner),
        ("requirements", &item.requirements),
        ("acceptanceCriteria", &item.acceptance_criteria),
    ] {
        if let Some(value) = value {
            ensure!(
                if key == "owner" {
                    value.chars().count() <= 100 && !value.chars().any(char::is_control)
                } else {
                    value.len() <= 4096
                },
                "Use one owner line up to 100 characters and up to 4096 bytes each for requirements and acceptance criteria."
            );
            ensure!(
                !value
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t')
                        || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
                "Remove hidden control characters from the card."
            );
            ensure!(
                crate::secrets::inspect(value.as_bytes()).is_ok() && redact(value) == *value,
                "Remove private values from the card fields."
            );
            row[key] = json!(value.trim());
        } else if row[key].is_null() {
            row[key] = json!("");
        }
    }
    if let Some(dependencies) = &item.dependencies {
        ensure!(dependencies.len() <= 64, "Choose at most 64 prerequisites.");
        row["dependencies"] = json!(dependencies);
    }
    Ok(())
}

fn previous(row: &Value) -> Value {
    // Never copy a linked source, review decision, draft, or nested history.
    json!({"version":row["version"],"title":row["title"],"body":row["body"],
        "owner":s(row,"owner"),"requirements":s(row,"requirements"),
        "acceptanceCriteria":s(row,"acceptanceCriteria"),"dependencies":row["dependencies"],
        "run":s(row,"run"),"sourceVersion":n(row,"sourceVersion")})
}

fn local(tx: &dyn BoardStore, project: &str, kind: &str, key: &str) -> Result<Value> {
    let r = tx.record(project, kind, key)?;
    ensure!(
        r["project"] == project,
        "This source belongs to a different project."
    );
    Ok(r)
}

fn linked(tx: &dyn BoardStore, project: &str, r: &Value) -> Result<Value> {
    let link = local(tx, project, "connector", s(r, "reference"))?;
    ensure!(
        link["removed"] != true && link["stale"] != true,
        "Refresh this record in Connector first."
    );
    Ok(link)
}

fn sync(tx: &dyn BoardStore, project: &str, r: &mut Value, version: i64) -> Result<()> {
    let source = match s(r, "source") {
        "message" => local(tx, project, "messages", s(r, "reference"))?,
        "connector" => linked(tx, project, r)?,
        _ => local(tx, project, "runs", s(r, "run"))?,
    };
    ensure!(
        n(&source, "revision") == version,
        "The linked source has changed. Inspect it again."
    );
    r["sourceVersion"] = json!(version);
    Ok(())
}

fn create(tx: &dyn BoardStore, project: &str, chat: &str, item: &Item) -> Result<Value> {
    ensure!(
        item.entry.is_empty() && item.version == 0,
        "Add a new item without an existing identifier."
    );
    let mut row = json!({"id":id(),"project":project,"chat":chat,"title":"","body":"","source":item.source,
        "reference":item.reference,"sourceVersion":0,"run":"","version":0,"draft":"","decision":"",
        "dependencies":[],"status":"backlog","history":[]});
    match item.source.as_str() {
        "manual" | "checklist" => {
            ensure!(item.reference.is_empty(), "Choose an unlinked item.");
            text(&mut row, item)?;
            if let Some(origin) = &item.imported {
                row["status"] = json!(origin.lane(item.checked)?);
            } else if item.checked {
                row["status"] = json!("review");
            }
        }
        "connector" => {
            sync(tx, project, &mut row, item.source_version)?;
            // Keep a reference only. Never persist plugin content in a generic card or export.
            row["title"] = json!("Linked record");
        }
        "message" | "run" => {
            let kind = if item.source == "message" {
                "messages"
            } else {
                "runs"
            };
            let src = local(tx, project, kind, &item.reference)?;
            if kind == "messages" {
                ensure!(
                    src["chat"] == chat && src["role"] == "user",
                    "Choose your own message in the current chat."
                );
            } else {
                row["run"] = json!(item.reference);
                if matches!(
                    s(&src, "status"),
                    "working" | "queued" | "verifying" | "redirecting"
                ) {
                    row["status"] = json!("working");
                }
                if s(&src, "status") == "ready_to_test" {
                    row["status"] = json!("review");
                }
            }
            sync(tx, project, &mut row, item.source_version)?;
            // A reference survives without copying generated answers, attachments or restricted context.
            row["title"] = json!(if kind == "messages" {
                "Chat request"
            } else {
                "Linked run"
            });
        }
        _ => bail!("Unknown board source."),
    }
    Ok(row)
}

fn ensure_current(tx: &dyn BoardStore, project: &str, row: &Value) -> Result<()> {
    let source = match s(row, "source") {
        "connector" => linked(tx, project, row)?,
        "message" => local(tx, project, "messages", s(row, "reference"))?,
        _ if !s(row, "run").is_empty() => local(tx, project, "runs", s(row, "run"))?,
        _ => return Ok(()),
    };
    ensure!(
        source["revision"].as_i64().unwrap_or_default() == n(row, "sourceVersion"),
        "The source changed. Inspect the new revision before reviewing."
    );
    Ok(())
}

fn apply(
    tx: &dyn BoardStore,
    project: &str,
    chat: &str,
    item: &Item,
    batch: &str,
) -> Result<Value> {
    ensure!(
        item.imported.is_none() || (item.op == "create" && item.source == "checklist"),
        "Only a new checklist copy can record an imported review."
    );
    ensure!(
        item.checkpoint_name.is_none() || matches!(item.op.as_str(), "checkpoint" | "revise"),
        "Only a checkpoint or revision request can save a named version."
    );
    let mut row = if item.op == "create" {
        create(tx, project, chat, item)?
    } else {
        let row = local(tx, project, "board", &item.entry)?;
        ensure!(
            n(&row, "version") == item.version,
            "A card changed. Recheck the selected versions before saving."
        );
        row
    };
    let prior = matches!(item.op.as_str(), "edit" | "restore").then(|| previous(&row));
    let mut checkpoint = None;
    let old = s(&row, "status").to_owned();
    let note = redact(
        item.note
            .as_deref()
            .unwrap_or_else(|| s(&row, "draft"))
            .trim(),
    );
    ensure!(note.len() <= 4000, "Limit each review note to 4 KB.");
    let mut status = old.as_str();
    match item.op.as_str() {
        "create" => fields(&mut row, item)?,
        "checkpoint" | "branch" | "restore" | "retire" => {
            checkpoint = Some(checkpoints::apply(tx, project, chat, &mut row, item)?);
            match item.op.as_str() {
                "branch" => status = "backlog",
                "restore" => status = "review",
                _ => {}
            }
        }
        "draft" => row["draft"] = json!(note),
        "annotate" => ensure!(!note.is_empty(), "Write a note first."),
        "revise" => {
            ensure!(
                old == "review"
                    || (old == "complete" && row["decision"] == "reject")
                    || (old == "working" && row["decision"] == "incomplete"),
                "Request revisions during review or on rejected or incomplete work."
            );
            ensure!(!note.is_empty(), "Describe the requested revision.");
            ensure_current(tx, project, &row)?;
            if item.checkpoint_name.is_some() {
                // Bookmark the original card in the same event as the request,
                // before changing its lane or consuming the feedback draft.
                checkpoint = Some(checkpoints::apply(tx, project, chat, &mut row, item)?);
            }
            // A pending request is local feedback. It can wait for another
            // revision in the same batch without starting or assigning work.
            row["decision"] = json!("incomplete");
            status = "backlog";
        }
        "reopen" => {
            ensure!(old == "complete", "Only a closed card can be reopened.");
            status = "backlog";
        }
        _ if old == "complete" => bail!("Reopen this card before changing it."),
        "edit" => {
            text(&mut row, item)?;
            fields(&mut row, item)?;
            if !matches!(s(&row, "source"), "connector" | "message" | "run")
                && let Some(run) = &item.run
                && s(&row, "run") != run
            {
                row["run"] = json!(run);
                if run.is_empty() {
                    row["sourceVersion"] = json!(0);
                } else {
                    sync(tx, project, &mut row, item.source_version)?;
                }
            }
        }
        "sync" => sync(tx, project, &mut row, item.source_version)?,
        "backlog" => status = "backlog",
        "working" => status = "working",
        "review" => status = "review",
        "approve" => {
            ensure!(
                old == "review",
                "Move all proposed approvals to Review first."
            );
            ensure_current(tx, project, &row)?;
            row["approvalBatch"] = json!(batch);
            status = "complete";
        }
        "incomplete" => {
            ensure!(old == "review", "Mark an item incomplete during review.");
            status = "working";
        }
        "reject" => status = "complete",
        _ => bail!("Unknown board action."),
    }
    if matches!(
        item.op.as_str(),
        "reopen" | "approve" | "incomplete" | "reject"
    ) {
        row["decision"] = json!(item.op);
    }
    row["version"] = json!(n(&row, "version") + 1);
    row["status"] = json!(status);
    row["at"] = json!(now());
    if item.op != "draft" {
        let feedback = matches!(
            item.op.as_str(),
            "annotate" | "approve" | "incomplete" | "reject" | "reopen" | "revise"
        );
        let mut event = json!({"at":row["at"],"batch":batch,"op":item.op,"from":if matches!(item.op.as_str(), "create" | "branch"){""}else{&old},
            "to":status,"note":if feedback {note.as_str()}else{""},"sourceVersion":row["sourceVersion"],"version":row["version"]});
        if let Some(origin) = &item.imported {
            event["imported"] = json!(origin);
        }
        if let Some(details) = checkpoint {
            event["checkpoint"] = details;
        }
        if feedback && !s(&row, "run").is_empty() {
            event["sourceRun"] = row["run"].clone();
        }
        let history = row["history"]
            .as_array_mut()
            .context("Missing card history.")?;
        if let Some(prior) = prior {
            // Keep the complete audit trail, but bound large field snapshots.
            event["previous"] = prior;
            for old in history
                .iter_mut()
                .rev()
                .filter(|e| e["previous"].is_object())
                .skip(11)
            {
                old.as_object_mut().unwrap().remove("previous");
            }
        }
        history.push(event);
        if feedback {
            row["draft"] = json!("");
        }
    }
    Ok(row)
}

// Check the final graph once. A batch may approve both a prerequisite and its dependent.
fn validate(
    tx: &dyn BoardStore,
    project: &str,
    rows: &HashMap<String, Value>,
    approving: &HashSet<String>,
) -> Result<()> {
    let mut count = HashMap::new();
    let mut dependents: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut ready = Vec::new();
    for (key, row) in rows {
        let deps = row["dependencies"]
            .as_array()
            .context("Invalid prerequisites.")?;
        let mut seen = HashSet::new();
        for dep in deps {
            let other = dep.as_str().context("Invalid prerequisite.")?;
            ensure!(
                rows.contains_key(other) && seen.insert(other),
                "Choose distinct prerequisites from this project."
            );
            dependents.entry(other).or_default().push(key.as_str());
        }
        if deps.is_empty() {
            ready.push(key.as_str());
        }
        count.insert(key.as_str(), deps.len());
    }
    let mut done = HashSet::new();
    let mut visited = 0;
    while let Some(key) = ready.pop() {
        visited += 1;
        let row = &rows[key];
        let clear = row["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| done.contains(d.as_str().unwrap()));
        ensure!(
            clear || !approving.contains(key),
            "Approve the prerequisites before completing this card."
        );
        // A fresh approval upstream requires human review downstream, even
        // after the upstream card returns to Complete. Notes and checkpoints
        // never change the approval identity. Legacy approvals use "".
        let current = row["dependencies"].as_array().unwrap().iter().all(|dep| {
            let id = dep.as_str().unwrap();
            s(&row["prerequisiteApprovals"], id) == s(&rows[id], "approvalBatch")
        });
        if clear && current && row["decision"] == "approve" && row["status"] == "complete" {
            done.insert(key);
        }
        for next in dependents.get(key).into_iter().flatten() {
            let left = count.get_mut(next).unwrap();
            *left -= 1;
            if *left == 0 {
                ready.push(*next);
            }
        }
    }
    ensure!(
        visited == rows.len(),
        "This dependency would create a cycle."
    );
    // Approval depends on the exact linked revisions throughout this
    // prerequisite chain. A stale unrelated link does not block local edits.
    let mut pending = approving.iter().map(String::as_str).collect::<Vec<_>>();
    let mut visited = HashSet::new();
    while let Some(key) = pending.pop() {
        if !visited.insert(key) {
            continue;
        }
        let row = &rows[key];
        if !approving.contains(key) {
            ensure_current(tx, project, row)?;
        }
        pending.extend(
            row["dependencies"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str),
        );
    }
    Ok(())
}

#[cfg(windows)]
impl BoardStore for Tx<'_> {
    fn authorize(&self, project: &str, chat: &str, permission: Option<i64>) -> Result<()> {
        use crate::policy::{Operation, Policy};
        let p = self.get("projects", project)?;
        ensure!(
            permission.is_none_or(|revision| p["permission"] == revision),
            "Project permissions changed. Reopen the board."
        );
        Policy::load(self, &p, None)?.require(Operation::Read, false)?;
        if let Some(c) = self.find("chats", chat)? {
            ensure!(
                c["project"] == project && !yes(&c, "archived") && !c["side"].is_object(),
                "Open an active conversation in this project."
            );
        }
        Ok(())
    }
    fn record(&self, project: &str, kind: &str, key: &str) -> Result<Value> {
        if kind == "connector" {
            let p = self.get("projects", project)?;
            ensure!(
                yes(&p, "connector") && crate::plugins::enabled(&p, "connector"),
                "Check access to this project in Connector first."
            );
        }
        self.get(kind, key)
    }
    fn cards(&self, project: &str) -> Result<Vec<Value>> {
        self.scoped("board", project, None)
    }
    fn store_card(&self, card: &Value) -> Result<()> {
        self.put("board", card)
    }
}

pub(crate) fn save(tx: &dyn BoardStore, project: &str, chat: &str, v: &Change) -> Result<Value> {
    tx.authorize(project, chat, v.permission)?;
    ensure!(
        (1..=100).contains(&v.items.len()),
        "Choose between 1 and 100 cards."
    );
    let batch = id();
    let review = v.items.iter().any(|item| item.draft_decision.is_some());
    if review {
        ensure!(
            v.items.iter().all(|item| item.op == "draft"
                && matches!(item.draft_decision.as_deref(),
                    Some("approve" | "reject" | "revise" | "annotate"))),
            "Save proposed decisions separately from board changes."
        );
    }
    let mut rows = tx
        .cards(project)?
        .into_iter()
        .map(|r| (s(&r, "id").to_string(), r))
        .collect::<HashMap<_, _>>();
    let mut refs = rows
        .values()
        .filter(|r| !s(r, "reference").is_empty())
        .map(|r| (s(r, "source").to_string(), s(r, "reference").to_string()))
        .collect::<HashSet<_>>();
    let mut changed = HashSet::new();
    let mut ordered = Vec::new();
    let mut approving = HashSet::new();
    for item in &v.items {
        if item.op == "create" && !item.reference.is_empty() {
            ensure!(
                refs.insert((item.source.clone(), item.reference.clone())),
                "A card for this source already exists."
            );
        }
        let mut row = apply(tx, project, chat, item, &batch)?;
        // A draft is a suggestion for this exact card version, never approval
        // authority. Any subsequent mutation invalidates that suggestion.
        if review {
            ensure!(row["decision"] != "approve", "Reopen approved work before review.");
            row["draftReview"] = json!({"batch":batch, "count":v.items.len(),
                "decision":item.draft_decision, "version":row["version"]});
        } else {
            row.as_object_mut().context("Invalid board card.")?.remove("draftReview");
        }
        let key = s(&row, "id").to_string();
        ensure!(changed.insert(key.clone()), "Choose each card once.");
        if item.op == "approve" {
            approving.insert(key.clone());
        }
        ordered.push(key.clone());
        rows.insert(key, row);
    }
    // @N denotes a new copy in this batch, including forward references. Only
    // locally generated IDs enter storage. Validate the resolved graph before
    // writing any part of it, just as for ordinary edits.
    for (item, key) in v.items.iter().zip(&ordered) {
        if !matches!(item.op.as_str(), "create" | "edit") || item.dependencies.is_none() {
            continue;
        }
        let row = rows.get_mut(key).context("Missing imported card.")?;
        for dep in row["dependencies"]
            .as_array_mut()
            .context("Invalid prerequisites.")?
        {
            if let Some(index) = dep.as_str().and_then(|value| value.strip_prefix('@')) {
                let i = index
                    .parse::<usize>()
                    .context("Invalid import reference.")?;
                ensure!(
                    v.items.get(i).is_some_and(|entry| entry.imported.is_some()),
                    "Include the copied prerequisite in this import."
                );
                *dep = json!(ordered[i]);
            }
        }
    }
    // Bind each approval to the final state so the order of items in a
    // parent/child batch does not matter.
    for key in &approving {
        let mut accepted = json!({});
        for dep in rows[key]["dependencies"]
            .as_array()
            .context("Invalid prerequisites.")?
        {
            let id = dep.as_str().context("Invalid prerequisite.")?;
            let source = rows.get(id).context("Missing prerequisite.")?;
            accepted[id] = json!(s(source, "approvalBatch"));
        }
        rows.get_mut(key).unwrap()["prerequisiteApprovals"] = accepted;
    }
    validate(tx, project, &rows, &approving)?;
    for key in &changed {
        tx.store_card(&rows[key])?;
    }
    Ok(json!({"batch":batch,"entries":changed}))
}

#[cfg(all(test, windows))]
mod tests;
