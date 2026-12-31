use super::*;
use crate::{integration::Candidate, plan, verification};

pub(super) struct Ready {
    pub row: Value,
    pub spec: Proposal,
    pub project: Value,
    pub sha: String,
    pub bound: Value,
}
struct Proof {
    run: Value,
    candidate: Candidate,
    required: Vec<String>,
}

fn proof(tx: &Tx, r: &Value) -> Result<Proof> {
    crate::projects::sessions::require(tx, r)?;
    let pid = s(r, "project");
    let rid = s(r, "id");
    ensure!(
        r["status"] == "completed"
            && r["technical"] == "verified"
            && matches!(s(r, "user"), "accepted" | "not_required"),
        "An assignment is still awaiting verification or playtest acceptance."
    );
    ensure!(
        integration::is_sha(s(r, "commit")),
        "The selected milestone has no integrated commit."
    );
    let receipt = tx.get(
        "receipts",
        &hash(format!("{rid}/{}:integrate", n(r, "revision"))),
    )?;
    ensure!(
        receipt["kind"] == "integration"
            && receipt["project"] == pid
            && receipt["run"] == rid
            && receipt["commit"] == r["commit"]
            && receipt["tree"] == r["testedTree"],
        "The tested commit does not match its integration receipt."
    );
    let workspace = s(r, "testedWorkspace");
    ensure!(
        crate::broker::is_digest(workspace)
            && receipt["chat"] == r["chat"]
            && receipt["workspace"] == workspace,
        "The workspace verification receipt is incomplete or inconsistent."
    );
    let tasks = plan::for_run(tx, r)?;
    ensure!(
        !tasks.is_empty() && tasks.iter().all(|t| t["status"] == "completed"),
        "Incomplete or cancelled work cannot ship."
    );
    let selected = |name: &str| tasks.iter().find(|t| plan::role(t) == name);
    let candidate: Candidate = serde_json::from_value(
        selected("verification").context("Missing verification assignment.")?["candidate"].clone(),
    )?;
    ensure!(
        candidate.tree == receipt["tree"] && candidate.base.sha == receipt["previous"],
        "Commit history differs from the tested baseline."
    );
    let critic = selected("critic").context("Missing independent critic.")?;
    let review = tx.get("reviews", s(&critic["review"], "id"))?;
    let authors = tasks
        .iter()
        .filter(|t| t["role"] == "implementer")
        .map(|t| s(t, "worker").into())
        .collect::<Vec<String>>();
    ensure!(
        !authors.is_empty()
            && review["status"] == "current"
            && review["worker"] == critic["worker"]
            && review["run"] == rid
            && review["project"] == pid,
        "This review is missing or superseded."
    );
    let checks = verification::requirements_for(r, &candidate, &tasks);
    let hash = verification::fingerprint(&candidate)?;
    let records = tx
        .scoped("evidence", pid, Some(s(r, "chat")))?
        .into_iter()
        .filter(|v| v["run"] == rid)
        .collect::<Vec<_>>();
    verification::decide(
        &checks,
        &records,
        &review,
        n(r, "revision"),
        &candidate.tree,
        &hash,
        &authors,
    )?;
    // The test belongs to this milestone. Later authorized commits can change
    // the current checkout, so compare the preserved records for each revision.
    let approvals = tx.scoped("approvals", pid, Some(s(r, "chat")))?;
    let mut verified = records.iter().filter(|e| {
        e["kind"] == "workspace" && e["revision"] == r["revision"] && e["status"] != "stale"
    });
    let checkout = verified
        .next()
        .context("No current workspace verification.")?;
    ensure!(
        verified.next().is_none()
            && checkout["status"] == "passed"
            && yes(checkout, "accessible")
            && checkout["workspace"] == workspace
            && checkout["fingerprint"] == hash
            && checkout["tree"] == candidate.tree,
        "Workspace evidence is ambiguous, absent or changed."
    );
    ensure!(
        approvals.iter().any(|a| a["operation"] == "integrate"
            && a["status"] == "accepted"
            && a["source"] == "coordinator"
            && a["review"] == review["id"]
            && a["run"] == rid
            && a["tree"] == candidate.tree
            && a["revision"] == r["revision"]
            && a["fingerprint"] == hash
            && a["workspace"] == workspace
            && a["evidence"]
                .as_array()
                .is_some_and(|keys| keys.contains(&checkout["id"]))),
        "Missing matching coordinator approval for the tested workspace."
    );
    if checks.iter().any(|v| verification::media(v)) || r["user"] == "accepted" {
        ensure!(
            r["user"] == "accepted"
                && approvals.iter().any(|a| a["operation"] == "playtest"
                    && a["status"] == "accepted"
                    && a["source"] == "user"
                    && a["run"] == rid
                    && a["commit"] == r["commit"]
                    && a["revision"] == r["revision"]),
            "Missing playtest decision for this commit."
        );
    }
    Ok(Proof {
        run: r.clone(),
        candidate,
        required: checks,
    })
}
fn proofs(tx: &Tx, row: &Value) -> Result<(Value, Value, Proposal, Vec<Proof>)> {
    let (p, b, spec) = access(tx, row)?;
    let all = spec
        .review(tx, &p)?
        .iter()
        .map(|r| proof(tx, r))
        .collect::<Result<Vec<_>>>()?;
    if spec.target == "folder" {
        ensure!(
            all.iter()
                .any(|v| v.candidate.touched.contains(&spec.artifact)),
            "The selected work did not produce that deliverable."
        );
    }
    Ok((p, b, spec, all))
}
fn tip(repo: &Path, branch: &str) -> Result<String> {
    ensure!(
        projects::canonical_root(repo)? == repo,
        "The release checkout changed."
    );
    ensure!(
        git(repo, &["symbolic-ref", "--quiet", "HEAD"])?.trim() == branch,
        "Restore the approved branch before publishing."
    );
    let sha = git(repo, &["rev-parse", "--verify", "HEAD"])?
        .trim()
        .to_owned();
    ensure!(integration::is_sha(&sha), "Missing branch tip.");
    Ok(sha)
}
pub(super) fn ready(h: &Harness, row: &Value) -> Result<Ready> {
    let (p, b, spec, proofs) = h.write(|tx| proofs(tx, row))?;
    let repo = Path::new(s(&p, "root"));
    let sha = tip(repo, s(&b, "branch"))?;
    if row["commit"].is_string() {
        ensure!(
            row["commit"] == sha,
            "The branch has changed since delivery started. Reconcile the original revision."
        );
    }
    let log = git(
        repo,
        &[
            "log",
            "--first-parent",
            &format!("-{}", proofs.len()),
            "--format=%H %T %P",
            &sha,
        ],
    )?;
    let mut matched = HashSet::new();
    let mut base = false;
    for line in log.lines() {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        ensure!(
            fields.len() == 3,
            "Merge or incomplete history. Verify a new release candidate first."
        );
        let proof = proofs
            .iter()
            .find(|proof| proof.run["commit"] == fields[0])
            .context("The candidate includes work outside the authorized milestones.")?;
        ensure!(
            matched.insert(fields[0])
                && fields[1] == proof.candidate.tree
                && fields[2] == proof.candidate.base.sha
                && proof.candidate.base.branch == b["branch"]
                && proof.candidate.base.repo == repo,
            "Candidate history or scope changed."
        );
        base |= b["base"] == fields[0] || b["base"] == fields[2];
    }
    ensure!(
        base && matched.len() == proofs.len(),
        "Recheck the selected branch and its exact revision sequence."
    );
    if let Some(last) = &spec.refinement {
        ensure!(
            proofs
                .iter()
                .any(|v| v.run["id"] == last.run && v.run["commit"] == sha),
            "The refinement pass must be the final verified change."
        );
    }
    for proof in &proofs {
        h.verify_captures(&proof.run, &proof.candidate, &proof.required)?;
        h.connector_validate(&p, &proof.run)?;
    }
    Ok(Ready {
        row: row.clone(),
        project: p,
        bound: b,
        spec,
        sha,
    })
}
pub(super) fn unchanged(h: &Harness, ready: &Ready) -> Result<()> {
    ensure!(
        !h.0.stopping.load(Ordering::Acquire),
        "Supervisor is stopping."
    );
    ensure!(
        tip(
            Path::new(s(&ready.project, "root")),
            s(&ready.bound, "branch")
        )? == ready.sha,
        "The branch changed during release verification."
    );
    h.write(|tx| live(tx, ready).map(|_| ()))
}
pub(super) fn live(tx: &Tx, ready: &Ready) -> Result<Value> {
    let row = tx.get("releases", s(&ready.row, "id"))?;
    ensure!(
        row["attempt"] == ready.row["attempt"]
            && matches!(s(&row, "status"), "checking" | "staging" | "sending"),
        "Publication was cancelled or superseded."
    );
    let (_, bound, _, _) = proofs(tx, &row)?;
    ensure!(bound == ready.bound, "Release scope has changed.");
    Ok(row)
}
