use crate::{Harness, projects, store::*};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    Read,
    IsolatedEdit,
    Integrate,
    Push,
    Terminal,
    Editor,
    GameTest,
    ConnectorRead,
    ConnectorWrite,
    InstallLocal,
    InstallMachine,
    Publish,
    Announce,
    Irreversible,
    ApproveWriting,
    ElevatedShell,
    ForcePush,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Allow,
    Verify,
    Approval,
    Helper,
    Deny,
}
#[derive(Clone, Default, Debug)]
pub struct Policy {
    pub trusted: bool,
    pub denied: Vec<Operation>,
}
impl Policy {
    fn restriction(&self, op: Operation) -> Option<Operation> {
        use Operation::*;
        if self.denied.contains(&Read)
            && matches!(
                op,
                Read | Editor
                    | IsolatedEdit
                    | Integrate
                    | Push
                    | Terminal
                    | GameTest
                    | Publish
                    | InstallLocal
            )
        {
            return Some(Read);
        }
        self.denied.contains(&op).then_some(op)
    }
    pub fn decide(&self, op: Operation, verified: bool) -> Decision {
        use Decision::*;
        use Operation::*;
        if self.restriction(op).is_some() {
            return Deny;
        }
        match op {
            ApproveWriting | ElevatedShell | ForcePush => Deny,
            Irreversible | Publish | Announce => Approval,
            Read | Editor => Allow,
            _ if !self.trusted => Approval,
            InstallMachine => Helper,
            Integrate | Push | ConnectorWrite | InstallLocal if !verified => Verify,
            _ => Allow,
        }
    }
    pub fn load(tx: &Tx, p: &Value, task: Option<&Value>) -> Result<Self> {
        let _held = projects::identity::pin(p)?;
        projects::independent_root(tx, std::path::Path::new(s(p, "root")))?;
        let global = tx.get("settings", "global")?;
        let mut denied = Vec::new();
        for scope in [Some(&global), Some(p), task].into_iter().flatten() {
            let list = &scope["denied"];
            if !list.is_null() {
                denied.extend(serde_json::from_value::<Vec<Operation>>(list.clone())?);
            }
        }
        let grant = tx.find("approvals", s(p, "trustId"))?;
        let trusted = yes(p, "trusted")
            && grant.is_some_and(|g| {
                g["project"] == p["id"]
                    && g["status"] == "active"
                    && g["source"] == "desktop"
                    && g["operation"] == "trust"
                    && g["root"] == hash(s(p, "root"))
                    && g["folderId"] == p["folderId"]
            });
        Ok(Self { trusted, denied })
    }
    pub fn require(&self, op: Operation, verified: bool) -> Result<()> {
        match self.decide(op, verified) {
            Decision::Allow => Ok(()),
            Decision::Approval => bail!("{op:?} needs explicit approval in project permissions."),
            Decision::Deny => bail!(
                "{:?} is prohibited by your restrictions.",
                self.restriction(op).unwrap_or(op)
            ),
            Decision::Helper => {
                bail!("Request the approved package through the restricted helper.")
            }
            Decision::Verify => bail!("{op:?} is waiting for verification."),
        }
    }
}

/// A coordinator acts on the implementers' work. Every contributor must allow
/// the effect, including when the coordinator revisits a durable receipt.
pub(crate) fn require_contributors(
    tx: &Tx,
    project: &Value,
    run: &Value,
    operation: Operation,
) -> Result<()> {
    ensure!(
        project["id"] == run["project"],
        "The project no longer owns this work."
    );
    let tasks = crate::plan::for_run(tx, run)?;
    let mut authors = 0;
    for task in &tasks {
        let writer = task["role"] == "implementer";
        if !(writer || task["role"] == "verification" && task["guidance"].is_object()) {
            continue;
        }
        if writer {
            authors += 1;
        }
        Policy::load(tx, project, Some(task))?
            .require(operation, true)
            .map_err(|err| {
                anyhow::anyhow!(
                    "Contributor {} must allow {operation:?}. {err}",
                    n(task, "number")
                )
            })?;
    }
    ensure!(
        !yes(run, "editing") || authors > 0,
        "No contributor policy is available for this revision."
    );
    Ok(())
}

pub(crate) fn require_transfer(
    tx: &Tx,
    project: &Value,
    run: &Value,
    task: &Value,
    operation: Operation,
) -> Result<()> {
    let actor = tx.get("tasks", s(task, "id"))?;
    ensure!(
        actor["run"] == run["id"]
            && actor["project"] == project["id"]
            && actor["chat"] == run["chat"]
            && actor["role"] == "coordinator",
        "No current coordinator for this revision."
    );
    Policy::load(tx, project, Some(&actor))?.require(operation, true)?;
    require_contributors(tx, project, run, operation)
}

pub fn invalidate(tx: &Tx, project: &str, reason: &str) -> Result<()> {
    crate::addons::revoke_project(&tx.0, project)?;
    for mut row in tx.scoped("approvals", project, None)? {
        if row["operation"] != "trust"
            && matches!(
                s(&row, "status"),
                "active" | "granted" | "pending" | "inspect" | "running"
            )
        {
            row["status"] = json!("revoked");
            tx.put("approvals", &row)?;
        }
    }
    hold_work(tx, project, None, reason)?;
    // This project's permission revision is changing. Only other jobs that
    // actually consumed this project should lose their active authority.
    for link in tx
        .list("links")?
        .into_iter()
        .filter(|l| l["target"] == project)
    {
        hold_work(
            tx,
            s(&link, "project"),
            Some(project),
            "A referenced project changed access. Review its Reading setting before retrying.",
        )?;
    }
    Ok(())
}

fn hold_work(tx: &Tx, project: &str, source: Option<&str>, reason: &str) -> Result<()> {
    for mut task in tx.scoped("tasks", project, None)? {
        if crate::intent::active(s(&task, "status"))
            || (task["status"] == "blocked" && task["nativeMissing"].is_string())
        {
            task["nativeMissing"] = Value::Null;
            let mut run = tx.get("runs", s(&task, "run"))?;
            if let Some(origin) = source
                && !projects::sessions::uses(tx, &run, origin)?
            {
                continue;
            }
            task["status"] = json!("blocked");
            task["revision"] = json!(n(&task, "revision") + 1);
            task["reason"] = json!(reason);
            run["status"] = json!("blocked");
            run["reason"] = json!(reason);
            tx.put("tasks", &task)?;
            tx.put("runs", &run)?;
        }
    }
    for mut effect in tx.scoped("effects", project, None)? {
        if matches!(
            s(&effect, "status"),
            "pending" | "queued" | "approved" | "sending"
        ) {
            if let Some(origin) = source {
                let Some(run) = tx.find("runs", s(&effect, "run"))? else {
                    continue;
                };
                if !projects::sessions::uses(tx, &run, origin)? {
                    continue;
                }
            }
            effect["status"] = json!("hold");
            effect["reason"] = json!(reason);
            tx.put("effects", &effect)?;
        }
    }
    Ok(())
}
impl Harness {
    pub fn set_trust(&self, project: &str, expected: i64, trusted: bool) -> Result<Value> {
        let result=self.write(|tx|{
            let mut p=tx.get("projects",project)?;
            ensure!(n(&p,"permission")==expected,"Project permissions changed. Review the current folder first.");
            ensure!(!yes(&p,"personal"),"Personal stays read-only. Add a project folder instead.");
            let _held = trusted.then(|| projects::identity::pin(&p)).transpose()?;
            if let Some(mut old)=tx.find("approvals",s(&p,"trustId"))?{old["status"]=json!("revoked");tx.put("approvals",&old)?;}
            invalidate(tx,project,"Project trust changed. Review access and retry this task.")?;
            crate::connector::lookup::clear(tx,&mut p)?;
            let grant=id();
            tx.put("approvals",&json!({"id":grant,"project":project,"root":hash(s(&p,"root")),"folderId":p["folderId"],"operation":"trust","source":"desktop","status":if trusted{"active"}else{"revoked"},"version":expected+1,"at":now()}))?;
            p["trusted"]=json!(trusted);p["permission"]=json!(expected+1);p["trustId"]=json!(grant);
            if !trusted{p["proactive"]=json!(false);p["helper"]=json!(false);p["connector"]=json!(false);p["extensionDigest"]=Value::Null;}
            tx.put("projects",&p)?;
            tx.audit(&json!({"project":project}),"Permissions",if trusted{"Trusted for ordinary development."}else{"Trust and outstanding actions revoked."})?;
            Ok(p)
        });
        if result.is_ok() {
            crate::roblox::disconnect(project);
            self.recheck_terminals(Some(project));
        }
        result
    }
    pub fn require(&self, project: &str, op: Operation, verified: bool) -> Result<Value> {
        self.write(|tx| {
            let p = tx.get("projects", project)?;
            Policy::load(tx, &p, None)?.require(op, verified)?;
            Ok(p)
        })
    }
}
