//! Paired releases use a project-approved, digest-pinned extension. The host
//! owns channel selection, all Butler commands and reconciliation.
use super::*;
use crate::{artifacts::digest, integration::WorkerTree};
use std::{
    fs,
    path::{Path, PathBuf},
};
mod channels;
mod provider;
pub(super) use provider::Provider;

pub(super) fn approved(p: &Value, adapter: &Value) -> Result<Provider> {
    let provider = Provider::load(p)?;
    provider.verify(adapter)?;
    Ok(provider)
}

pub(super) fn require(tx: &Tx, project: &Value) -> Result<()> {
    ensure!(
        crate::plugins::enabled(project, "extension")
            && crate::plugins::enabled(project, "connector")
            && yes(project, "connector"),
        "Enable the release extension and reconnect the project connector."
    );
    let scope = Policy::load(tx, project, None)?;
    for op in [
        Operation::GameTest,
        Operation::Integrate,
        Operation::ConnectorRead,
        Operation::ConnectorWrite,
        Operation::IsolatedEdit,
    ] {
        scope.require(op, true)?;
    }
    Ok(())
}

fn tools(h: &Harness, p: &Value, provider: &Provider) -> Result<(PathBuf, PathBuf, PathBuf)> {
    ensure!(
        !cfg!(test) && !cfg!(feature = "rehearsal"),
        "Live extension publishing is disabled in test and rehearsal builds."
    );
    let project = s(p, "id");
    let scope = h.write(|tx| {
        let current = policy(tx, project)?;
        ensure!(
            current["permission"] == p["permission"]
                && current["connectorRevision"] == p["connectorRevision"]
                && current["root"] == p["root"]
                && Provider::load(&current)?.fingerprint == provider.fingerprint,
            "Permissions changed."
        );
        require(tx, &current)?;
        Ok(current)
    })?;
    crate::connector::verified_release_bridge(&scope)?;
    let repo = Path::new(s(&scope, "root"));
    provider.sources(repo)?;
    let butler = projects::within(repo, &provider.butler, true)?;
    ensure!(
        digest(&butler)? == provider.butler_digest,
        "The approved Butler installation is missing or changed."
    );
    let python = process::find("python").context("Install Python for this project's publisher.")?;
    let godot = process::find("godot").context("Choose the tested Godot installation.")?;
    Ok((butler, python, godot))
}
pub(super) fn prepare(h: &Harness, p: &Value, spec: &Proposal) -> Result<(String, Value)> {
    ensure!(
        spec.folder.is_empty() && spec.artifact.is_empty(),
        "A paired release cannot include another file or destination."
    );
    let provider = Provider::load(p)?;
    let (butler, python, godot) = tools(h, p, &provider)?;
    let channels = channels::status(&butler, &provider)?;
    let bound = channels::existing(&channels, &provider.channels)?;
    let label = format!(
        "Paired release · {} · {} and {} · both builds, history at {} and connector sync. The existing page visibility stays unchanged.",
        provider.target,
        s(&bound[0], "name"),
        s(&bound[1], "name"),
        provider.notes
    );
    Ok((
        label,
        json!({"provider":provider.fingerprint,"target":provider.target,"channels":bound,"python":digest(&python)?,"godot":digest(&godot)?}),
    ))
}

fn execute(
    h: &Harness,
    r: &check::Ready,
    work: &WorkerTree,
    key: &str,
    version: &str,
    op: &str,
    input: &Value,
) -> Result<Value> {
    let bound = &r.bound["adapter"];
    let provider = approved(&r.project, bound)?;
    let (_, python, godot) = tools(h, &r.project, &provider)?;
    ensure!(
        digest(&python)? == bound["python"] && digest(&godot)? == bound["godot"],
        "The selected publisher tools changed."
    );
    provider.sources(&work.path)?;
    let original = Path::new(s(&r.project, "root"));
    ensure!(
        work.base.repo == original
            && work.base.sha == r.sha
            && work.paths == [provider.notes.as_str()]
            && projects::canonical_root(&work.path)? == work.path,
        "The release worktree changed."
    );
    ensure!(
        git(&work.path, &["rev-parse", "HEAD"])?.trim() == r.sha,
        "The build checkout moved."
    );
    if op == "stage" {
        ensure!(
            git(&work.path, &["status", "--porcelain"])?.is_empty(),
            "The detached release source changed."
        );
    }
    valid_id(key)?;
    let stage = projects::within(original, &format!("{}/{key}", provider.stage), false)?;
    ensure!(
        matches!(op, "stage" | "validate" | "record"),
        "Unknown package operation."
    );
    check::unchanged(h, r)?;
    let mut cmd = process::hidden(python);
    cmd.current_dir(process::display(&work.path)).args([
        "-I",
        "-B",
        "-c",
        provider.script.as_str(),
    ]);
    let request = json!({"op":op,"root":process::display(original),"tree":process::display(&work.path),"stage":process::display(&stage),"godot":process::display(&godot),"version":version,"sha":r.sha,"previous":input,"pins":provider.pins});
    let output=process::input(&mut cmd,&serde_json::to_vec(&request)?,3600).map_err(|_|anyhow::anyhow!("Release {op} did not finish. Check the private staging report. Check channel receipts before retrying."))?;
    let result = output
        .lines()
        .rev()
        .find_map(|s| s.strip_prefix("HARNESS_RESULT "))
        .context("Missing release report.")?;
    let report: Value = serde_json::from_str(result)?;
    ensure!(
        report["version"] == version && report["sha"] == r.sha,
        "Release evidence references different work."
    );
    Ok(report)
}

fn stamp(
    h: &Harness,
    r: &check::Ready,
    work: &mut WorkerTree,
    version: &str,
    expected: &str,
    proof: &Value,
) -> Result<String> {
    let provider = approved(&r.project, &r.bound["adapter"])?;
    let notes = projects::within(&work.path, &provider.notes, true)?;
    ensure!(
        digest(&notes)? == expected,
        "The stamped patch history changed."
    );
    let history: Value = serde_json::from_slice(&fs::read(notes)?)?;
    ensure!(
        history[0]["version"] == version,
        "Wrong patch history version."
    );
    let patch = integration::collect(work)?;
    ensure!(
        patch.touched == [provider.notes.as_str()],
        "The stamp includes changes outside patch history."
    );
    let lab = h.storage_path(s(&r.project, "id"), "worktrees", 64 * 1024 * 1024)?;
    let candidate = integration::prepare(&work.base.repo, &lab, &id(), &[patch])?;
    ensure!(
        candidate.base.sha == r.sha
            && candidate.touched == [provider.notes.as_str()]
            && digest(&projects::within(&candidate.path, &provider.notes, true)?)? == expected,
        "The verified release history cannot be applied separately."
    );
    check::unchanged(h, r)?;
    let result = integration::integrate_recorded(
        &candidate,
        &format!("Record verified paired release {version}"),
        &candidate.tree,
        |receipt, digest| {
            h.write(|tx|{
            let mut row=check::live(tx,r)?;
            row["stamp"]=json!({"receipt":receipt,"digest":digest,"folder":candidate.folder,"proof":proof,"scope":row["digest"]});
            tx.put("releases",&row)
        })
        },
    )?;
    Ok(result.commit)
}

pub(super) fn publish(h: &Harness, r: &check::Ready) -> Result<Value> {
    let _scope = h.tool_scope(s(&r.project, "id"), None, &["godot", "python"])?;
    let adapter = &r.bound["adapter"];
    let provider = approved(&r.project, adapter)?;
    let (butler, _, _) = tools(h, &r.project, &provider)?;
    let root = Path::new(s(&r.project, "root"));
    let manifest = if r.row["transfer"].is_object() {
        r.row["transfer"].clone()
    } else {
        let base = integration::baseline(root)?;
        ensure!(base.sha == r.sha, "The selected revision has changed.");
        let key = id();
        let lab = h.storage_path(s(&r.project, "id"), "worktrees", 1024 * 1024 * 1024)?;
        let work = integration::isolate(root, &lab, &key, &base, &[provider.notes.clone()])?;
        let version: String = h.write(|tx| {
            Ok(tx.0.query_row(
                "SELECT strftime('%Y%m%d-%H%M%S','now','localtime')",
                [],
                |row| row.get(0),
            )?)
        })?;
        let packages = execute(h, r, &work, &key, &version, "stage", &Value::Null)?;
        ensure!(
            packages["archives"]
                .as_array()
                .is_some_and(|pair| pair.len() == 2
                    && pair
                        .iter()
                        .all(|v| v.as_str().is_some_and(crate::broker::is_digest)))
                && crate::broker::is_digest(s(&packages, "notes")),
            "Missing paired export fingerprints."
        );
        json!({"key":key,"work":work,"version":version,"sha":r.sha,"packages":packages})
    };
    let key = s(&manifest, "key");
    let version = s(&manifest, "version");
    let mut work: WorkerTree = serde_json::from_value(manifest["work"].clone())?;
    ensure!(
        manifest["sha"] == r.sha && work.base.repo == root,
        "Release identity changed."
    );
    let packets = &manifest["packages"];
    check::unchanged(h, r)?;
    let before = channels::status(&butler, &provider)?;
    channels::compare(&before, &adapter["channels"], version)?;
    h.start_transfer(r, &manifest)?;
    for (i, aliases) in provider.channels.iter().enumerate() {
        let name = &aliases[0];
        let _ = execute(h, r, &work, key, version, "validate", packets)?;
        let path = projects::within(root, &format!("{}/{key}/{name}.zip", provider.stage), true)?;
        ensure!(
            digest(&path)? == packets["archives"][i],
            "The {name} export changed."
        );
        channels::deliver(
            h,
            r,
            &adapter["channels"][i],
            &path,
            version,
            &packets["archives"][i],
        )?;
    }
    let current = channels::status(&butler, &provider)?;
    let receipts = channels::complete(&current, &adapter["channels"], version)?;
    check::unchanged(h, r)?;
    let book = execute(h, r, &work, key, version, "record", packets)?;
    ensure!(
        provider.confirmed(&book["connector"], version),
        "Both uploads are confirmed. Connector confirmation is pending. Retry the receipt only."
    );
    let mut proof = json!({"confirmed":true,"target":provider.target,"version":version,"channels":receipts,"connector":book["connector"]});
    let commit = stamp(h, r, &mut work, version, s(packets, "notes"), &proof)?;
    proof["historyCommit"] = json!(commit);
    Ok(proof)
}

// After a completed stamp HEAD is one commit past the approved revision.
// Reconcile the saved journal and receipts without sending anything again.
pub(super) fn reconcile(
    repo: &Path,
    bound: &Value,
    row: &Value,
    provider: &Provider,
) -> Result<Option<Value>> {
    provider.verify(&bound["adapter"])?;
    let stamp = &row["stamp"];
    let mut proof = stamp["proof"].clone();
    let version = s(&row["transfer"], "version");
    let receipt: integration::Receipt = serde_json::from_value(stamp["receipt"].clone())?;
    ensure!(
        stamp["scope"] == row["digest"]
            && row["commit"] == receipt.previous
            && row["transfer"]["sha"] == receipt.previous
            && receipt.branch == bound["branch"]
            && proof["target"] == provider.target
            && !version.is_empty()
            && proof["version"] == version
            && proof["confirmed"] == true
            && provider.confirmed(&proof["connector"], version)
            && proof["channels"].as_array().is_some_and(|v| v.len() == 2),
        "Unmatched release receipt."
    );
    for i in 0..2 {
        let channel = &proof["channels"][i];
        let target = &bound["adapter"]["channels"][i];
        ensure!(
            channel["version"] == version
                && channel["status"] == "completed"
                && n(channel, "build") > 0
                && channel["channel"] == target["name"]
                && channel["upload"] == target["uploadId"]
                && channel["build"] != target["head"],
            "Incomplete channel evidence."
        );
    }
    let dir = &receipt.journal;
    ensure!(
        dir.parent() == Some(Path::new(s(stamp, "folder")))
            && digest(&projects::within(dir, "journal.json", true)?)? == stamp["digest"],
        "The saved integration journal changed."
    );
    let tip = integration::recover(repo, dir)?;
    if tip == receipt.previous {
        return Ok(None);
    }
    ensure!(tip == receipt.commit, "Unexpected release history commit.");
    proof["historyCommit"] = json!(tip);
    Ok(Some(proof))
}

#[cfg(test)]
pub(super) fn validate_provider(p: &Value) -> Result<()> {
    provider::Provider::load(p).map(|_| ())
}
