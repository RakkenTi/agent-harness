use crate::{integration::Candidate, projects, secrets, store::*};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Change {
    pub entry: String,
    pub version: i64,
    pub title: String,
    pub requirement: String,
    pub rationale: String,
    pub lore: Vec<String>,
    pub paths: Vec<String>,
    pub artifacts: Vec<String>,
    pub run: String,
    pub archived: bool,
}
pub fn save(tx: &Tx, project: &str, chat: &str, v: &Change) -> Result<Value> {
    ensure!(
        !v.title.trim().is_empty()
            && v.title.len() <= 240
            && !v.rationale.trim().is_empty()
            && !v.requirement.trim().is_empty()
            && v.rationale.len() + v.requirement.len() <= 25000,
        "Include a short title, requirement and rationale."
    );
    ensure!(
        v.lore.len() + v.paths.len() + v.artifacts.len() <= 200,
        "Narrow the linked evidence."
    );
    for path in v.paths.iter().chain(&v.lore) {
        projects::validate_relative(path)?;
    }
    for key in &v.artifacts {
        let a = tx.get("artifacts", key)?;
        ensure!(
            a["project"] == project && !yes(&a, "expired"),
            "Choose current evidence from this project."
        );
    }
    let old = if v.entry.is_empty() {
        Value::Null
    } else {
        tx.get("decisions", &v.entry)?
    };
    ensure!(
        n(&old, "version") == v.version && (old.is_null() || old["project"] == project),
        "This decision changed. Reload its current version."
    );
    let run = if v.run.is_empty() {
        Value::Null
    } else {
        tx.get("runs", &v.run)?
    };
    ensure!(
        run.is_null() || run["project"] == project,
        "Link a requirement in the current project."
    );
    let chat = if run.is_object() {
        s(&run, "chat")
    } else {
        chat
    };
    let key = if old.is_null() { id() } else { v.entry.clone() };
    let mut row = json!({"id":key,"version":v.version+1,"project":project,"chat":chat,"run":v.run,"title":secrets::redact(v.title.trim()),"requirement":secrets::redact(&v.requirement),"rationale":secrets::redact(&v.rationale),"lore":v.lore,"paths":v.paths,"artifacts":v.artifacts,"commit":run["commit"],"at":now(),"source":"user","status":if v.archived{"archived"}else{"current"}});
    row["sessionOrigins"] = old["sessionOrigins"].clone();
    row["connectorSource"] = old["connectorSource"].clone();
    crate::projects::sessions::derive(&run, &mut row)?;
    if old.is_object() {
        tx.put("versions",&json!({"id":id(),"project":project,"kind":"decision","decision":key,"version":v.version,"value":old,"at":now()}))?;
    }
    tx.put("decisions", &row)?;
    tx.audit(&row, "Design decision", s(&row, "title"))?;
    Ok(row)
}

pub fn accepted(tx: &Tx, run: &Value, review: &Value, c: &Candidate) -> Result<()> {
    if yes(run, "numbered") || run["reverse"].is_array() {
        return Ok(());
    }
    let key = hash(format!("decision/{}/{}", run["id"], run["revision"]));
    let evidence = tx
        .scoped("evidence", s(run, "project"), Some(s(run, "chat")))?
        .into_iter()
        .filter(|e| e["run"] == run["id"] && e["tree"] == c.tree && e["status"] == "passed")
        .collect::<Vec<_>>();
    let ids = evidence.iter().map(|e| &e["id"]).collect::<Vec<_>>();
    let artifacts = evidence
        .iter()
        .flat_map(|e| e["artifacts"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    let title = s(run, "objective")
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(112)
        .collect::<String>();
    let lore = run["connectorSources"].as_array().cloned().unwrap_or_default();
    let mut decision = json!({"id":key,"project":run["project"],"chat":run["chat"],"run":run["id"],"version":1,"at":now(),"source":"verified implementation","title":title,"requirement":run["objective"],"rationale":review["observations"],"connectorSource":review["connectorSource"],"lore":lore,"paths":c.touched,"artifacts":artifacts,"evidence":ids,"review":review["id"],"commit":run["commit"],"status":"current"});
    crate::projects::sessions::derive(run, &mut decision)?;
    tx.put("decisions", &decision)
}
