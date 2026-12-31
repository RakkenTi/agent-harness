//! When another chat lands a change, reuse verified worker contributions and
//! repeat integration checks on the current branch. Never follow a different
//! branch, replay an uncertain effect or silently accept a previous review.
use super::*;
use crate::integration::{self, Candidate};
use std::collections::HashSet;

const MAX_HEAD_CHANGES: i64 = 3;

impl Harness {
    pub(super) fn refresh_candidate(&self, j: &Job, c: &Candidate) -> Result<bool> {
        let Some(head) = integration::advanced(&c.base)? else {
            return Ok(false);
        };
        self.write(|tx|{
            let t=j.check(tx)?;
            let mut run=tx.get("runs",s(&j.run,"id"))?;
            ensure!(run["revision"]==j.run["revision"]&&run["commit"].is_null(),"The assignment changed during verification.");
            ensure!(n(&run,"rebuilt")<MAX_HEAD_CHANGES,"The branch changed during three consecutive reviews. Wait for the other changes to finish, then retry.");
            let effects=tx.scoped("effects",s(&j.project,"id"),Some(s(&j.run,"chat")))?;
            ensure!(!yes(&t,"committing")&&effects.iter().all(|e|e["run"]!=run["id"]||e["kind"]!="integration"||e["status"]=="rolled_back"),
                "Reconcile the integration receipt before rebuilding.");
            let tasks=plan::for_run(tx,&run)?;
            let checked=tasks.iter().find(|t|t["role"]=="verification"&&t["candidate"]["tree"]==c.tree&&t["candidate"]["base"]["sha"]==c.base.sha)
                .context("This candidate was already replaced.")?;
            let why=format!("Branch advanced from {} to {}. Rebuilding the candidate and repeating verification and independent review.",&c.base.sha[..10],&head[..10]);
            run["rebuilt"]=json!(n(&run,"rebuilt")+1);
            run["revision"]=json!(n(&run,"revision")+1);
            run["technical"]=json!("pending");
            run["testedTree"]=Value::Null;
            let roots=HashSet::from([s(checked,"id").to_owned()]);
            plan::invalidate(tx,&run,&roots,&why)?;
            tx.put("runs",&run)?;
            plan::checkpoint(tx,&run)?;
            tx.audit(&run,"Verification renewed",&why)?;
            Ok(true)
        })
    }
}

#[cfg(test)]
mod tests;
fn provenance(
    tx: &Tx,
    j: &Job,
    conflict: &integration::merge::Conflict,
) -> Result<(Value, Vec<Value>)> {
    let run = tx.get("runs", s(&j.run, "id"))?;
    ensure!(
        run["revision"] == j.run["revision"]
            && run["reverse"].is_null()
            && run["writerChange"].is_null(),
        "This kind of change needs an explicit conflict decision."
    );
    let owner = plan::for_run(tx, &run)?
        .into_iter()
        .find(|t| {
            t["role"] == "implementer"
                && t["status"] == "completed"
                && t["patch"]["digest"] == conflict.patch.digest
        })
        .context("The conflicting worker assignment changed.")?;
    ensure!(
        n(&owner, "merges") < 2,
        "The same contribution still conflicts after two repairs. Review both proposals."
    );
    let receipts = tx.scoped("receipts", s(&j.project, "id"), None)?;
    let mut inputs = vec![];
    for sha in &conflict.commits {
        let receipt = receipts
            .iter()
            .find(|r| r["kind"] == "integration" && r["commit"] == *sha && r["run"] != run["id"])
            .context(
                "A user commit overlaps these changes. Review both sides in the isolated tree.",
            )?;
        let prior = tx.get("runs", s(receipt, "run"))?;
        ensure!(
            prior["technical"] == "verified"
                && prior["project"] == run["project"]
                && prior["commit"] == *sha
                && prior["testedTree"] == receipt["tree"]
                && receipt["tree"].is_string(),
            "The prior contribution does not have a verified project receipt."
        );
        // Give the worker a public Git reference, never content from another
        // chat, its private instructions, credentials or unrelated history.
        inputs.push(json!({"commit":sha,"tree":receipt["tree"]}));
    }
    ensure!(
        !inputs.is_empty(),
        "No verified change explains this conflict."
    );
    Ok((owner, inputs))
}

impl Harness {
    pub(super) fn resolve_overlap(
        &self,
        j: &Job,
        conflict: &integration::merge::Conflict,
        base: &std::path::Path,
    ) -> Result<Value> {
        let (author, history) = self.write(|tx| {
            j.check(tx)?;
            provenance(tx, j, conflict)
        })?;
        let work = integration::merge::reconcile(conflict, base, &id(), &plan::paths(&author))?;
        let why = format!(
            "Reconcile overlapping verified changes to {}. Preserve both outcomes, then repeat verification and review.",
            conflict.paths.join(", ")
        );
        self.write(|tx|{
            j.check(tx)?;
            let (current,latest)=provenance(tx,j,conflict)?;
            ensure!(current==author&&latest==history,"The reconciliation inputs changed.");
            let mut run=tx.get("runs",s(&j.run,"id"))?;
            let key=s(&author,"id");
            run["revision"]=json!(n(&run,"revision")+1);
            run["technical"]=json!("pending");
            plan::invalidate(tx,&run,&HashSet::from([key.to_owned()]),&why)?;
            let mut task=tx.get("tasks",key)?;
            let context=json!({"paths":conflict.paths,"previous":history,"head":conflict.head.sha,"original":conflict.patch.digest});
            task["merges"]=json!(n(&task,"merges")+1);
            task["merge"]=context.clone();
            task["tree"]=json!(work.path);
            task["worktree"]=json!(work);
            let checks=task["criteria"].as_array_mut().context("Missing original criteria.")?;
            let check=json!("Verify the original request and retain the previously reviewed behavior in the overlapping files.");
            if !checks.contains(&check){checks.push(check);}
            tx.put("tasks",&task)?;
            tx.put("runs",&run)?;
            plan::checkpoint(tx,&run)?;
            tx.put("reconciliations",&json!({"id":id(),"project":run["project"],"chat":run["chat"],"run":run["id"],"task":key,
                "revision":task["revision"],"original":author["worktree"],"patch":conflict.patch,"inspection":conflict.inspection,"context":context,"at":now()}))?;
            tx.audit(&task,"Coordinating overlapping changes",&why)?;
            Ok(json!({"text":why}))
        })
    }
}
