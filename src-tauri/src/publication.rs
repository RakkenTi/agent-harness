//! One release binds the branch, its current base, each selected plan revision,
//! an optional final refinement and one destination. A prompt, file, push,
//! or previous release is never a release grant.
mod check;
mod folder;
mod paired;
use crate::{
    Harness,
    integration::{self, git},
    policy::{Decision, Operation, Policy},
    process, projects, secrets,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path, sync::atomic::Ordering};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Milestone {
    pub run: String,
    pub revision: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Proposal {
    pub milestones: Vec<Milestone>,
    pub refinement: Option<Milestone>,
    pub target: String,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub artifact: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Change {
    pub op: String,
    pub entry: String,
}
impl Proposal {
    fn selected(&self) -> impl Iterator<Item = &Milestone> {
        self.milestones.iter().chain(self.refinement.iter())
    }
    fn review(&self, tx: &Tx, p: &Value) -> Result<Vec<Value>> {
        match self.target.as_str() {
            "folder" => {}
            "extension" => {
                ensure!(
                    self.folder.is_empty() && self.artifact.is_empty(),
                    "A paired release cannot include another file or destination."
                );
                paired::require(tx, p)?;
            }
            _ => bail!("Choose an available release destination."),
        }
        ensure!(
            !self.milestones.is_empty() && self.milestones.len() <= 32,
            "Select one to 32 milestones for this release."
        );
        let mut seen = HashSet::new();
        let mut runs = vec![];
        for tag in self.selected() {
            let r = tx.get("runs", &tag.run)?;
            ensure!(
                r["project"] == p["id"]
                    && r["permission"] == p["permission"]
                    && r["revision"] == tag.revision
                    && seen.insert(&tag.run),
                "Each revision must be current, distinct and part of this project."
            );
            ensure!(
                yes(&r, "editing") && !matches!(s(&r, "status"), "cancelled" | "reopened"),
                "Choose an implementation assignment. Reopened or cancelled work cannot ship."
            );
            for t in crate::plan::for_run(tx, &r)? {
                ensure!(
                    Policy::load(tx, p, Some(&t))?.decide(Operation::Publish, true)
                        == Decision::Approval,
                    "This task prohibits publishing."
                );
            }
            runs.push(r);
        }
        Ok(runs)
    }
}
fn policy(tx: &Tx, project: &str) -> Result<Value> {
    let p = tx.get("projects", project)?;
    let scope = Policy::load(tx, &p, None)?;
    ensure!(
        scope.trusted
            && yes(&p, "git")
            && scope.decide(Operation::Publish, true) == Decision::Approval,
        "Publishing requires a trusted Git project with publishing enabled."
    );
    scope.require(Operation::Read, true)?;
    Ok(p)
}
fn preview(tx: &Tx, project: &str, key: &str) -> Result<Value> {
    let q = tx.get("releasePlans", key)?;
    ensure!(
        q["project"] == project && q["status"] == "preview" && n(&q, "expires") >= now(),
        "Review the release scope again."
    );
    let p = policy(tx, project)?;
    let bound = &q["bound"];
    ensure!(
        bound["project"] == p["id"]
            && bound["connector"] == p["connector"]
            && bound["permission"] == p["permission"]
            && bound["connectorRevision"] == p["connectorRevision"]
            && bound["root"] == hash(s(&p, "root"))
            && hash(serde_json::to_vec(bound)?) == q["digest"],
        "Project or release scope changed."
    );
    let spec: Proposal = serde_json::from_value(bound["spec"].clone())?;
    spec.review(tx, &p)?;
    if spec.target == "extension" {
        paired::approved(&p, &bound["adapter"])?;
    }
    Ok(q)
}
pub(crate) fn apply(tx: &Tx, project: &str, change: &Change, consent: bool) -> Result<Value> {
    let key = &change.entry;
    if change.op == "authorize" {
        ensure!(
            consent,
            "Only a native user decision can authorize a release."
        );
        let mut q = preview(tx, project, key)?;
        let bound = q["bound"].clone();
        let work = q["identity"].clone();
        ensure!(
            !tx.scoped("releases", project, None)?
                .iter()
                .any(|r| r["identity"] == work && r["status"] != "cancelled"),
            "This work already has a release for this destination. Review its receipt or resume its checks."
        );
        let grant = id();
        let record = json!({"id":key,"project":project,"identity":work,"approval":grant,"digest":q["digest"],"status":"waiting","target":bound["spec"]["target"],"label":q["label"],"reason":"Waiting for the selected revisions and checks","at":now(),"milestones":bound["spec"]["milestones"],"refinement":bound["spec"]["refinement"]});
        tx.put("approvals",&json!({"id":grant,"source":"desktop","operation":"publish","project":project,"release":key,"status":"active","digest":q["digest"],"permission":bound["permission"],"at":now()}))?;
        q["status"] = json!("authorized");
        tx.put("releasePlans", &q)?;
        tx.put("releases", &record)?;
        reflect(tx, &record, "authorized")?;
        tx.audit(&record, "Release authorized", s(&q, "label"))?;
        Ok(record)
    } else {
        let mut r = tx.get("releases", key)?;
        ensure!(
            r["project"] == project && !matches!(s(&r, "status"), "delivered" | "cancelled"),
            "This release is closed."
        );
        match change.op.as_str() {
            "cancel" => {
                ensure!(
                    r["started"].is_null(),
                    "This upload may have started. Reconcile it before taking other action."
                );
                let mut grant = tx.get("approvals", s(&r, "approval"))?;
                grant["status"] = json!("revoked");
                tx.put("approvals", &grant)?;
                r["status"] = json!("cancelled");
                r["reason"] = json!("Cancelled before sending.");
                reflect(tx, &r, "cancelled")?;
            }
            "recheck" => {
                ensure!(
                    !matches!(s(&r, "status"), "checking" | "sending" | "staging"),
                    "A check is in progress."
                );
                access(tx, &r)?;
                r["wakeAt"] = json!(0);
                r["failures"] = json!(0);
                r["status"] = json!(if r["started"].is_number() {
                    "reconciling"
                } else {
                    "waiting"
                });
                r["reason"] = json!("Rechecking permission, conditions and receipts.");
            }
            _ => bail!("Unknown release action."),
        }
        tx.put("releases", &r)?;
        tx.audit(&r, "Release", s(&r, "reason"))?;
        Ok(r)
    }
}
fn reflect(tx: &Tx, row: &Value, state: &str) -> Result<()> {
    for m in row["milestones"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(row["refinement"].is_object().then_some(&row["refinement"]))
    {
        let mut run = tx.get("runs", s(m, "run"))?;
        if run["revision"] == m["revision"] && run["project"] == row["project"] {
            run["publication"] = json!(state);
            tx.put("runs", &run)?;
        }
    }
    Ok(())
}
fn access(tx: &Tx, row: &Value) -> Result<(Value, Value, Proposal)> {
    let p = policy(tx, s(row, "project"))?;
    let q = tx.get("releasePlans", s(row, "id"))?;
    let grant = tx.get("approvals", s(row, "approval"))?;
    let b = &q["bound"];
    ensure!(
        q["status"] == "authorized"
            && q["project"] == row["project"]
            && grant["project"] == p["id"]
            && grant["operation"] == "publish"
            && grant["source"] == "desktop"
            && grant["release"] == row["id"]
            && grant["status"] == "active"
            && grant["permission"] == p["permission"]
            && b["project"] == p["id"]
            && b["spec"]["target"] == row["target"]
            && b["permission"] == p["permission"]
            && b["root"] == hash(s(&p, "root")),
        "This one-time publication grant is no longer active."
    );
    ensure!(
        q["digest"] == grant["digest"]
            && row["digest"] == q["digest"]
            && hash(serde_json::to_vec(b)?) == q["digest"]
            && b["connectorRevision"] == p["connectorRevision"]
            && b["connector"] == p["connector"],
        "Publication conditions changed. Review a new release."
    );
    let spec: Proposal = serde_json::from_value(b["spec"].clone())?;
    spec.review(tx, &p)?;
    if spec.target == "extension" {
        paired::approved(&p, &b["adapter"])?;
    }
    Ok((p, b.clone(), spec))
}

impl Harness {
    pub(crate) fn release_prompt(&self, project: &str, c: &Change) -> Result<Option<String>> {
        if c.op != "authorize" {
            return Ok(None);
        }
        self.write(|tx| {
            Ok(Some(
                s(&preview(tx, project, &c.entry)?, "prompt").to_owned(),
            ))
        })
    }
    pub(crate) fn preview_release(&self, project: &str, mut spec: Proposal) -> Result<Value> {
        let (p, runs) = self.write(|tx| {
            let p = policy(tx, project)?;
            Ok((p.clone(), spec.review(tx, &p)?))
        })?;
        let repo = Path::new(s(&p, "root"));
        let _scope = self.tool_scope(
            project,
            None,
            if spec.target == "extension" {
                &["git", "python", "godot"]
            } else {
                &["git"]
            },
        )?;
        let base = integration::baseline(repo)?;
        ensure!(base.repo == repo, "The checkout moved.");
        let (label, adapter) = match spec.target.as_str() {
            "folder" => folder::prepare(self, &mut spec)?,
            "extension" => paired::prepare(self, &p, &spec)?,
            _ => bail!("Choose an available release destination."),
        };
        let key = id();
        let summary = runs
            .iter()
            .enumerate()
            .map(|(i, r)| {
                format!(
                    "{} · revision {} · {} · {}",
                    if i == spec.milestones.len() {
                        "Refinement"
                    } else {
                        "Milestone"
                    },
                    n(r, "revision"),
                    s(r, "id"),
                    s(r, "objective")
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .chars()
                        .take(180)
                        .collect::<String>()
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let prompt = format!(
            "Authorize one release only after all selected work, independent checks and any required playtest acceptance pass?\n\nProject · {}\nBranch · {}\nStarting revision · {}\nDestination · {}\n\n{}\n\nOnly the selected revisions can extend this baseline. No announcement or recurring access. A Git push is separate.",
            process::display(repo),
            base.branch,
            base.sha,
            label,
            summary
        );
        let mut work = spec
            .selected()
            .map(|v| format!("{}@{}", v.run, v.revision))
            .collect::<Vec<_>>();
        work.sort();
        let identity = hash(serde_json::to_vec(&json!([
            project,
            work,
            spec.target,
            spec.folder.to_lowercase(),
            spec.artifact.to_lowercase()
        ]))?);
        let bound = json!({"project":project,"root":hash(s(&p,"root")),"branch":base.branch,"base":base.sha,"permission":p["permission"],"connectorRevision":p["connectorRevision"],"connector":p["connector"],"spec":spec,"adapter":adapter});
        let digest = hash(serde_json::to_vec(&bound)?);
        let quote = json!({"id":key,"project":project,"identity":identity,"label":label,"prompt":prompt,"status":"preview","at":now(),"expires":now()+300000,"bound":bound,"digest":digest});
        self.write(|tx| {
            tx.put("releasePlans", &quote)?;
            preview(tx, project, &key)?;
            Ok(json!({"id":key,"prompt":prompt,"digest":digest}))
        })
    }
}

pub(crate) fn interrupt(tx: &Tx) -> Result<()> {
    for mut item in tx
        .list("releases")?
        .into_iter()
        .filter(|r| matches!(s(r, "status"), "staging" | "sending" | "checking"))
    {
        item["status"] = json!(if item["started"].is_number() {
            "reconciling"
        } else {
            "waiting"
        });
        item["reason"] = json!("Restarted. Verify prior receipts before continuing.");
        item["wakeAt"] = json!(0);
        tx.put("releases", &item)?;
    }
    Ok(())
}

impl Harness {
    fn start_transfer(&self, ready: &check::Ready, record: &Value) -> Result<()> {
        ensure!(
            !self.0.stopping.load(Ordering::Acquire),
            "Stopping before publication."
        );
        self.write(|tx| {
            let mut row = check::live(tx, ready)?;
            ensure!(
                row["transfer"].is_null() || row["transfer"] == *record,
                "A different upload already started."
            );
            if row["started"].is_null() {
                row["started"] = json!(now());
            }
            row["status"] = json!("sending");
            row["reason"] = json!("Checking and delivering the approved release.");
            row["commit"] = json!(ready.sha);
            row["transfer"] = record.clone();
            tx.put("releases", &row)
        })
    }
    fn deliver_release(&self, item: &Value) -> Result<()> {
        let _scope = self.tool_scope(s(item, "project"), None, &["git"])?;
        if item["stamp"].is_object() {
            let (p, b, spec) = self.write(|tx| access(tx, item))?;
            ensure!(spec.target == "extension", "Unexpected history stamp.");
            let provider = paired::approved(&p, &b["adapter"])?;
            if let Some(outcome) = paired::reconcile(Path::new(s(&p, "root")), &b, item, &provider)?
            {
                return self.finish_release(item, s(item, "commit"), outcome);
            }
        }
        let ready = check::ready(self, item)?;
        self.write(|tx| {
            let mut row = check::live(tx, &ready)?;
            row["status"] = json!("staging");
            row["reason"] = json!("Preparing the tested revision for this destination.");
            tx.put("releases", &row)
        })?;
        let outcome = match ready.spec.target.as_str() {
            "folder" => folder::publish(self, &ready)?,
            "extension" => paired::publish(self, &ready)?,
            _ => bail!("Unsupported publication target."),
        };
        self.finish_release(item, &ready.sha, outcome)
    }
    fn finish_release(&self, item: &Value, sha: &str, outcome: Value) -> Result<()> {
        ensure!(
            yes(&outcome, "confirmed"),
            "Destination confirmation is still pending."
        );
        self.write(|tx|{
            let mut row=tx.get("releases",s(item,"id"))?;
            ensure!(row["attempt"]==item["attempt"]&&row["commit"]==sha&&row["transfer"].is_object(),"Missing transfer journal.");
            access(tx, &row)?;
            let mut grant=tx.get("approvals",s(&row,"approval"))?;
            ensure!(grant["digest"]==row["digest"]&&grant["release"]==row["id"],"Release receipt cannot be matched to the one-time grant.");
            let key=hash(format!("published/{}",s(item,"id")));
            let receipt=json!({"id":key,"kind":"publication","release":row["id"],"project":row["project"],"approval":row["approval"],"scope":row["digest"],"commit":sha,"at":now(),"destination":row["label"],"outcome":outcome});
            tx.put("receipts",&receipt)?;
            grant["status"]=json!("consumed");grant["consumed"]=json!(now());tx.put("approvals",&grant)?;
            row["status"]=json!("delivered");row["reason"]=json!("Destination verified. This release permission has been used.");
            row["receipt"]=json!(key);row["completed"]=json!(now());row["wakeAt"]=Value::Null;
            tx.put("releases",&row)?;
            reflect(tx,&row,"published")?;
            tx.audit(&row,"Verified release",s(&row,"label"))
        })
    }
    pub(crate) fn publication_pass(&self, stamp: i64) -> Result<()> {
        if self.0.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        let next=self.write(|tx|{
            if yes(&tx.get("settings","global")?,"maintenancePending"){return Ok(None);}
            let mut q=tx.0.prepare_cached("SELECT body FROM records WHERE collection='releases' AND json_extract(body,'$.status') IN ('waiting','reconciling') AND coalesce(json_extract(body,'$.wakeAt'),0)<=? ORDER BY rowid")?;
            for item in q.query_map([stamp],|row|row.get::<_,Value>(0))?{
                let mut v=item?;
                match access(tx,&v).and_then(|(p,_,spec)|spec.review(tx,&p)){
                    Err(e)=>{
                        v["status"]=json!("blocked");v["reason"]=json!(secrets::redact(&e.to_string()));
                        tx.put("releases",&v)?;continue;
                    }
                    Ok(conditions)=>{
                        if let Some(run)=conditions.iter().find(|r|r["status"]!="completed"){
                            let msg=format!("Waiting for {} · {}",s(run,"objective").lines().next().unwrap_or_default().chars().take(90).collect::<String>(),s(run,"reason"));
                            if v["reason"]!=msg{v["reason"]=json!(msg);tx.put("releases",&v)?;}
                            continue;
                        }
                    }
                }
                v["status"]=json!("checking");v["attempt"]=json!(id());
                v["reason"]=json!("Verifying branch, revisions, acceptance and connected inputs.");
                tx.put("releases",&v)?;return Ok(Some(v));
            }
            Ok(None)
        })?;
        let Some(item) = next else {
            return Ok(());
        };
        if let Err(error) = self.deliver_release(&item) {
            let reason = secrets::redact(&format!("{error:#}"))
                .chars()
                .take(900)
                .collect::<String>();
            self.write(|tx| {
                let mut row = tx.get("releases", s(&item, "id"))?;
                if row["attempt"] != item["attempt"]
                    || matches!(s(&row, "status"), "delivered" | "cancelled")
                {
                    return Ok(());
                }
                let retries = n(&row, "failures") + 1;
                let uncertain = row["started"].is_number();
                row["status"] = json!(if retries > 4 || access(tx, &row).is_err() {
                    "blocked"
                } else if uncertain {
                    "reconciling"
                } else {
                    "waiting"
                });
                row["failures"] = json!(retries);
                row["wakeAt"] = json!(
                    now()
                        + [30_000, 120_000, 600_000, 3_600_000][(retries - 1).clamp(0, 3) as usize]
                );
                row["reason"] = json!(reason);
                tx.put("releases", &row)?;
                tx.audit(
                    &row,
                    if uncertain {
                        "Release receipt pending"
                    } else {
                        "Release held"
                    },
                    &reason,
                )
            })?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) fn validate_provider(p: &Value) -> Result<()> {
    paired::validate_provider(p)
}
