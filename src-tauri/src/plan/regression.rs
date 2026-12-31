//! Reported regressions keep the user's original scope. A failed repair may only
//! prepare a new, independently checked reverse patch for that exact contribution.
use super::*;
use crate::integration::{self, Candidate};
use std::path::Path;

pub(crate) fn authorize(
    tx: &Tx,
    origin: &Value,
    selected: &[String],
    approval: &str,
) -> Result<Value> {
    let pid = s(origin, "project");
    let commit = s(origin, "commit");
    let tree = s(origin, "testedTree");
    ensure!(
        integration::is_sha(commit) && integration::is_sha(tree),
        "A verified integration is required."
    );
    ensure!(
        origin["writerChange"].is_null(),
        "Use the writing workflow for a managed draft."
    );
    let effects = tx.scoped("effects", pid, Some(s(origin, "chat")))?;
    let effect = effects
        .iter()
        .find(|e| {
            e["kind"] == "integration"
                && e["status"] == "delivered"
                && e["run"] == origin["id"]
                && e["revision"] == origin["revision"]
                && e["receipt"]["tree"] == tree
                && e["receipt"]["commit"] == commit
        })
        .context("Reconcile the integration before reporting a regression.")?;
    let receipt = &effect["receipt"];
    ensure!(
        integration::is_sha(s(receipt, "previous"))
            && s(receipt, "branch").starts_with("refs/heads/"),
        "Missing recovery point."
    );
    let records = tx.scoped("receipts", pid, Some(s(origin, "chat")))?;
    ensure!(
        records.iter().any(|v| v["kind"] == "integration"
            && v["run"] == origin["id"]
            && v["commit"] == commit
            && v["tree"] == tree
            && v["previous"] == receipt["previous"]),
        "No matching ownership receipt."
    );
    let tasks = for_run(tx, origin)?;
    let checked = tasks
        .iter()
        .find(|t| {
            t["role"] == "verification"
                && t["status"] == "completed"
                && t["candidate"]["tree"] == tree
        })
        .context("No verified file inventory.")?;
    let inventory = checked["candidate"]["touched"]
        .as_array()
        .context("Missing contribution paths.")?;
    let owned = tasks
        .iter()
        .filter(|t| role(t) == "implementer")
        .flat_map(paths)
        .collect::<Vec<_>>();
    ensure!(
        selected.iter().all(|v| owned.contains(v)),
        "Choose files from the accepted assignment."
    );
    let allowed = if selected.is_empty() {
        &owned
    } else {
        selected
    };
    let files = inventory
        .iter()
        .filter_map(Value::as_str)
        .filter(|path| allowed.iter().any(|a| integration::matches_path(a, path)))
        .collect::<Vec<_>>();
    ensure!(
        !files.is_empty()
            && files.len() <= 64
            && selected
                .iter()
                .all(|a| files.iter().any(|p| integration::matches_path(a, p))),
        "Choose up to 64 files changed by this exact contribution."
    );
    for name in &files {
        validate_relative(name)?;
    }
    let checks = checked["criteria"]
        .as_array()
        .context("Restore the acceptance criteria first.")?
        .iter()
        .filter_map(Value::as_str)
        .filter(|v| *v != "exact-bytes")
        .collect::<Vec<_>>();
    Ok(
        json!({"approval":approval,"source":origin["id"],"revision":origin["revision"],"effect":effect["id"],"permission":origin["permission"],
        "branch":receipt["branch"],"previous":receipt["previous"],"commit":commit,"tree":tree,"paths":files,"checks":checks}),
    )
}
pub(crate) fn verify(tx: &Tx, run: &Value) -> Result<()> {
    let recovery = &run["recovery"];
    if !recovery.is_object() {
        return Ok(());
    }
    let source = tx.get("runs", s(recovery, "source"))?;
    let approved = tx.get("approvals", s(recovery, "approval"))?;
    ensure!(
        source["followup"] == run["id"]
            && source["project"] == run["project"]
            && source["chat"] == run["chat"]
            && source["branch"] == run["branch"]
            && source["status"] == "reopened"
            && run["permission"] == recovery["permission"]
            && tx.get("projects", s(run, "project"))?["permission"] == run["permission"],
        "Recovery access changed. Review the current project before proceeding."
    );
    ensure!(
        approved["operation"] == "regression"
            && approved["source"] == "user"
            && approved["status"] == "repair_requested"
            && approved["run"] == source["id"]
            && approved["project"] == run["project"]
            && approved["chat"] == run["chat"]
            && approved["scope"] == *recovery,
        "Recovery authorization changed."
    );
    ensure!(
        authorize(tx, &source, &paths(&approved), s(recovery, "approval"))? == *recovery,
        "The accepted contribution changed."
    );
    let tasks = for_run(tx, run)?;
    let authors = tasks
        .iter()
        .filter(|t| role(t) == "implementer")
        .collect::<Vec<_>>();
    ensure!(
        authors.len() == 1
            && authors[0]["paths"] == recovery["paths"]
            && run["options"]["checks"] == recovery["checks"],
        "The repair scope changed."
    );
    if run["reverse"].is_array() {
        ensure!(
            run["reverse"] == target(recovery),
            "The proposed rollback changed."
        );
    }
    Ok(())
}
pub(crate) fn repository(run: &Value, repo: &Path) -> Result<()> {
    let recovery = &run["recovery"];
    if !recovery.is_object() {
        return Ok(());
    }
    let commit = s(recovery, "commit");
    ensure!(
        integration::is_sha(commit)
            && integration::git(repo, &["symbolic-ref", "HEAD"])?.trim() == s(recovery, "branch"),
        "Return to the original branch to recover this contribution."
    );
    integration::git(repo, &["merge-base", "--is-ancestor", commit, "HEAD"])
        .context("The reported commit is outside this branch.")?;
    ensure!(
        integration::git(repo, &["rev-parse", &format!("{commit}^")])?.trim()
            == s(recovery, "previous")
            && integration::git(repo, &["rev-parse", &format!("{commit}^{{tree}}")])?.trim()
                == s(recovery, "tree"),
        "The tested commit and recovery point differ."
    );
    Ok(())
}
pub(crate) fn check_candidate(r: &Value, c: &Candidate) -> Result<()> {
    if !r["recovery"].is_object() {
        return Ok(());
    }
    let approved = paths(&r["recovery"]);
    ensure!(
        c.base.branch == r["recovery"]["branch"] && c.touched.iter().all(|p| approved.contains(p)),
        "Repair must stay inside the original branch and selected files."
    );
    if r["reverse"].is_array() {
        ensure!(
            approved.len() == c.touched.len(),
            "The reversal no longer covers the selected change. Inspect the original commit."
        );
    }
    Ok(())
}
fn target(recovery: &Value) -> Value {
    json!([{"run":recovery["source"],"commit":recovery["commit"],"paths":recovery["paths"],"path":"","digest":"","hunk":null}])
}
pub(super) fn fallback(tx: &Tx, r: &mut Value, tree: &str, summary: &str) -> Result<bool> {
    // A transient failure, an unchanged candidate, or fresh steering must never
    // be interpreted as two distinct failed attempts to repair a regression.
    if !integration::is_sha(tree)
        || !integration::is_sha(s(r, "lastFailedTree"))
        || r["lastFailedTree"] == tree
        || r["corrections"].as_array().is_none_or(|v| !v.is_empty())
        || r["reverse"].is_array()
    {
        return Ok(false);
    }
    verify(tx, r)?;
    let tasks = for_run(tx, r)?;
    let t = tasks
        .iter()
        .find(|t| role(t) == "implementer")
        .context("Missing repair owner.")?;
    let owner = s(t, "id");
    let recovery = &r["recovery"];
    let text = format!(
        "Two distinct repair candidates failed. Restore only the selected contribution from {} with a new commit. Preserve later changes. Verify against the reported regression and the original checks.\nOriginal repair request: {}",
        s(recovery, "commit"),
        s(r, "objective")
    );
    r["reverse"] = target(recovery);
    r["lastFailedTree"] = json!(tree);
    r["revision"] = json!(n(r, "revision") + 1);
    r["repairCount"] = json!(2);
    r["base"] = Value::Null;
    r["status"] = json!("redirecting");
    r["technical"] = json!("pending");
    r["objective"] = json!(text);
    invalidate(
        tx,
        r,
        &HashSet::from([owner.to_owned()]),
        "Two repair candidates failed. Preparing a reviewed reversal in isolation.",
    )?;
    let mut task = tx.get("tasks", owner)?;
    task["worker"] = json!(id());
    task["worktree"] = Value::Null;
    task["tree"] = Value::Null;
    task["objective"] = r["objective"].clone();
    task["criteria"] = json!([text]);
    tx.put("tasks", &task)?;
    tx.put("runs", r)?;
    checkpoint(tx, r)?;
    tx.audit(r, "Reversal queued after failed repairs", summary)?;
    Ok(true)
}
