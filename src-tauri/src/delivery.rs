//! A push and a release have separate grants and receipts. Re-read the
//! destination on every attempt, including recovery after an uncertain result.
use crate::{
    Harness,
    integration::{self, Destination},
    policy::{Operation, require_transfer},
    projects, secrets,
    store::*,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, sync::atomic::Ordering};

// Git sends the entire unpublished history. Check older contributions as well
// as the tip so a later, unrelated run cannot deliver restricted local work.
#[derive(Debug)]
struct RestrictedHistory(String);
impl std::fmt::Display for RestrictedHistory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for RestrictedHistory {}

// A commit can leave through a different branch, clone or registered worktree.
// Query only provenance keys here. Load the originating policy only for commits
// actually about to leave, without exposing another project's data in the UI.
fn authorize_history(tx: &Tx, tip: &Value, outgoing: &str) -> Result<()> {
    use std::collections::HashSet;
    let ids = outgoing.lines().collect::<HashSet<_>>();
    ensure!(
        ids.contains(s(tip, "commit")),
        "Could not identify the outgoing tip."
    );
    // Any of these three records can identify our work after an interruption.
    // A missing counterpart is not permission to push a partially recorded commit.
    let mut rows = tx.0.prepare_cached(
        "SELECT json_extract(body,'$.commit'),json_extract(body,'$.run'),id
           FROM records WHERE collection='receipts' AND json_extract(body,'$.kind')='integration'
         UNION ALL
         SELECT coalesce(json_extract(body,'$.receipt.commit'),json_extract(body,'$.prepared.commit')),
                json_extract(body,'$.run'),id FROM records
           WHERE collection='effects' AND json_extract(body,'$.kind')='integration'
             AND json_extract(body,'$.status') IS NOT 'rolled_back'
         UNION ALL
         SELECT json_extract(body,'$.commit'),id,NULL FROM records WHERE collection='runs'
         AND json_extract(body,'$.commit') IS NOT NULL"
    )?;
    let mut seen = HashSet::new();
    let mut entries = rows.query([])?;
    while let Some(row) = entries.next()? {
        let Some(commit) = row.get::<_, Option<String>>(0)? else {
            continue;
        };
        if !ids.contains(commit.as_str()) {
            continue;
        }
        let run_id: String = row.get(1)?;
        let run = tx.get("runs", &run_id)?;
        let key = hash(format!("{}/{}:integrate", run_id, n(&run, "revision")));
        if let Some(record) = row.get::<_, Option<String>>(2)? {
            ensure!(
                record == key,
                "An integration no longer identifies its original revision."
            );
        }
        if !seen.insert((run_id.clone(), commit.clone())) {
            continue;
        }
        if run_id == s(tip, "run") && commit == s(tip, "commit") {
            // valid() already checked this exact integration.
            continue;
        }
        let receipt = tx.get("receipts", &key)?;
        let origin = tx.get("projects", s(&run, "project"))?;
        ensure!(
            receipt["kind"] == "integration"
                && receipt["commit"] == commit
                && run["commit"] == commit
                && receipt["project"] == origin["id"]
                && receipt["chat"] == run["chat"]
                && receipt["run"] == run_id
                && receipt["workspace"] == run["testedWorkspace"]
                && crate::broker::is_digest(s(&receipt, "workspace"))
                && receipt["tree"] == run["testedTree"]
                && run["technical"] == "verified"
                && run["permission"] == origin["permission"],
            "Confirm the originating revision and permissions."
        );
        let tasks = crate::plan::for_run(tx, &run)?;
        let coordinator = tasks
            .iter()
            .find(|t| t["role"] == "coordinator")
            .context("An earlier commit has no coordinator.")?;
        // A missing contributor must never turn a restricted swarm into an
        // unrestricted subset. Check the original graph as well as trust.
        if yes(&run, "editing") {
            let authors = tasks.iter().filter(|t| t["role"] == "implementer").count();
            ensure!(
                authors > 0 && authors as i64 == n(&run, "count"),
                "Incomplete contributor information."
            );
        }
        crate::plan::dependency::require(tx, &run)?;
        crate::projects::sessions::require(tx, &run)?;
        require_transfer(tx, &origin, &run, coordinator, Operation::Push)?;
    }
    Ok(())
}

fn check_history(tx: &Tx, tip: &Value, outgoing: &str) -> Result<()> {
    authorize_history(tx,tip,outgoing).map_err(|_| RestrictedHistory(
        "An earlier contribution remains local. Confirm Push permission and the original integration record before retrying.".into(),
    ).into())
}

pub(crate) fn push_effect(
    tx: &Tx,
    run: &Value,
    task: &Value,
    dest: Option<Destination>,
    allowed: bool,
    immediate: bool,
) -> Result<String> {
    let key = hash(format!("{}/{}:push", s(run, "id"), s(run, "commit")));
    if tx.find("effects", &key)?.is_some() {
        return Ok(key);
    }
    let reason = if !allowed {
        "No authorized upstream at integration. The commit remains local."
    } else if immediate {
        "Confirming the upstream commit"
    } else {
        "Checking upstream after recovery"
    };
    tx.put("effects",&json!({"id":key,"project":run["project"],"chat":run["chat"],"run":run["id"],
        "task":task["id"],"permission":run["permission"],"revision":run["revision"],
        "kind":"push","workspace":run["testedWorkspace"],"commit":run["commit"],"destination":dest,"allowed":allowed,"at":now(),"tries":0,
        "reason":reason,"status":if !allowed{"local"}else if immediate{"sending"}else{"hold"},"checkAt":now()}))?;
    Ok(key)
}

fn valid(tx: &Tx, e: &Value) -> Result<Value> {
    let p = tx.get("projects", s(e, "project"))?;
    let run = tx.get("runs", s(e, "run"))?;
    let task = tx.get("tasks", s(e, "task"))?;
    ensure!(
        yes(e, "allowed")
            && e["permission"] == p["permission"]
            && s(e, "kind") == "push"
            && e["status"] == "sending",
        "Upstream authorization is no longer active."
    );
    ensure!(
        task["run"] == run["id"]
            && task["project"] == p["id"]
            && run["project"] == p["id"]
            && run["technical"] == "verified"
            && run["revision"] == e["revision"]
            && run["commit"] == e["commit"],
        "Only the verified revision may be pushed."
    );
    let receipt = tx.get(
        "receipts",
        &hash(format!(
            "{}/{}:integrate",
            s(&run, "id"),
            n(&run, "revision")
        )),
    )?;
    ensure!(
        receipt["project"] == p["id"]
            && receipt["run"] == run["id"]
            && receipt["chat"] == run["chat"]
            && e["chat"] == run["chat"]
            && task["chat"] == run["chat"]
            && run["permission"] == p["permission"]
            && receipt["workspace"]
                .as_str()
                .is_some_and(crate::broker::is_digest)
            && receipt["commit"] == e["commit"]
            && receipt["tree"] == run["testedTree"]
            && receipt["workspace"] == run["testedWorkspace"]
            && receipt["workspace"] == e["workspace"]
            && receipt["kind"] == "integration",
        "Integration receipt does not match."
    );
    crate::plan::dependency::require(tx, &run)?;
    crate::projects::sessions::require(tx, &run)?;
    require_transfer(tx, &p, &run, &task, Operation::Push)?;
    Ok(p)
}

pub(crate) fn interrupt(tx: &Tx) -> Result<()> {
    for mut e in tx
        .list("effects")?
        .into_iter()
        .filter(|v| v["kind"] == "push" && v["status"] == "sending")
    {
        e["status"] = json!("hold");
        e["reason"] = json!("Interrupted. Checking the upstream before any retry.");
        e["checkAt"] = json!(now());
        tx.put("effects", &e)?;
    }
    Ok(())
}

impl Harness {
    fn push_project(&self, key: &str) -> Result<Value> {
        ensure!(
            !self.0.stopping.load(Ordering::Acquire),
            "Stopping. Upstream confirmation is pending."
        );
        self.write(|tx| valid(tx, &tx.get("effects", key)?))
    }
    pub(crate) fn perform_push(&self, key: &str) -> Result<String> {
        let effect = self.write(|tx| tx.get("effects", key))?;
        let result = (|| -> Result<_> {
            let p = self.push_project(key)?;
            let task = self.write(|tx| tx.get("tasks", s(&effect, "task")))?;
            let _tools = self.tool_scope(s(&p, "id"), Some(&task), &["git"])?;
            let root = Path::new(s(&p, "root"));
            ensure!(
                projects::canonical_root(root)? == root,
                "Project folder moved."
            );
            let target: Destination = serde_json::from_value(effect["destination"].clone())
                .context("No authorized destination.")?;
            let result =
                integration::push_checked(root, &target, s(&effect, "commit"), |outgoing| {
                    integration::confirm_workspace(root, s(&effect, "workspace"))?;
                    self.push_project(key)?;
                    self.write(|tx| {
                        let e = tx.get("effects", key)?;
                        valid(tx, &e)?;
                        check_history(tx, &e, outgoing)
                    })
                })?;
            ensure!(
                result.confirmed,
                "The upstream did not confirm the revision."
            );
            Ok((target, result))
        })();
        self.write(|tx|{
            let mut e=tx.get("effects",key)?;
            let message=match result{
                Ok((d,receipt))=>{
                    e["status"]=json!("delivered");e["observed"]=json!(receipt.observed);
                    tx.put("receipts",&json!({"id":key,"run":e["run"],"chat":e["chat"],"project":e["project"],"kind":"push","at":now(),"commit":receipt.commit,"destination":d,"observed":receipt.observed}))?;
                    format!("Confirmed on {} {}.",d.remote,d.branch)
                }
                Err(error)=>{
                    let tries=n(&e,"tries")+1;
                    let retry=!error.is::<RestrictedHistory>()&&valid(tx,&e).is_ok()&&tries<=4;
                    e["tries"]=json!(tries);e["status"]=json!(if retry{"hold"}else{"blocked"});
                    e["checkAt"]=json!(now()+[30_000,120_000,600_000,3_600_000][(tries-1).clamp(0,3)as usize]);
                    let reason=secrets::redact(&format!("{error:#}")).chars().take(700).collect::<String>();
                    if retry{format!("Push pending. {reason}")}else{format!("Check the upstream and permissions. {reason}")}
                }
            };
            e["reason"]=json!(message);e["updated"]=json!(now());
            tx.put("effects",&e)?;
            tx.audit(&e,"Git push",&message)?;
            Ok(message)
        })
    }
    pub(crate) fn retry_pushes(&self, stamp: i64) -> Result<()> {
        let next=self.write(|tx|{
            if yes(&tx.get("settings","global")?,"maintenancePending"){return Ok(None);}
            let mut q=tx.0.prepare_cached("SELECT body FROM records WHERE collection='effects' AND json_extract(body,'$.kind')='push' AND json_extract(body,'$.allowed')=1 AND json_extract(body,'$.status')='hold' AND json_extract(body,'$.checkAt')<=? ORDER BY json_extract(body,'$.checkAt') LIMIT 1")?;
            let mut rows=q.query_map([stamp],|row|row.get::<_,Value>(0))?;
            let Some(mut e)=rows.next().transpose()?else{return Ok(None);};
            e["status"]=json!("sending");tx.put("effects",&e)?;
            Ok(Some(s(&e,"id").to_owned()))
        })?;
        if let Some(key) = next {
            self.perform_push(&key)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integration::{git, push_checked};
    use std::fs;
    #[test]
    fn delivery_requires_the_exact_remote_revision_that_was_inspected() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("repo");
        let bare = tmp.path().join("local.git");
        fs::create_dir(&repo)?;
        git(&repo, &["init", "-b", "main"])?;
        git(&repo, &["init", "--bare", bare.to_str().unwrap()])?;
        git(&repo, &["remote", "add", "origin", bare.to_str().unwrap()])?;
        let commit = |title: &str| -> Result<String> {
            git(
                &repo,
                &[
                    "-c",
                    "user.name=Local",
                    "-c",
                    "user.email=lab@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "--allow-empty",
                    "-m",
                    title,
                ],
            )?;
            Ok(git(&repo, &["rev-parse", "HEAD"])?.trim().to_owned())
        };
        let ancestor = commit("first")?;
        let inspected = commit("inspected")?;
        git(&repo, &["push", "-u", "origin", "main"])?;
        let forward = commit("another checked revision")?;
        git(&repo, &["push", "origin", "HEAD:refs/heads/fixture"])?;
        let proposed = commit("new local revision")?;
        let target = integration::destination(&repo)?;
        let set = |tip: &str| -> Result<()> {
            if tip.is_empty() {
                git(&bare, &["update-ref", "-d", &target.branch])?;
            } else {
                git(&bare, &["update-ref", &target.branch, tip])?;
            }
            Ok(())
        };
        for (start, moved) in [
            (inspected.as_str(), ancestor.as_str()),
            (&inspected, ""),
            (&inspected, &forward),
            ("", &inspected),
        ] {
            set(start)?;
            let mut saw = false;
            let result = push_checked(&repo, &target, &proposed, |outgoing| {
                assert!(outgoing.lines().any(|oid| oid == proposed));
                assert_eq!(
                    outgoing.lines().any(|oid| oid == inspected),
                    start.is_empty()
                );
                saw = true;
                set(moved)
            });
            assert!(
                saw && result.is_err(),
                "The inspected revision changed before transmission"
            );
            assert_eq!(integration::remote_tip(&repo, &target)?, moved);
            assert!(git(&bare, &["cat-file", "-e", &proposed]).is_err());
            let mut reviewed = false;
            assert!(
                push_checked(&repo, &target, &proposed, |outgoing| {
                    reviewed = true;
                    assert_eq!(
                        outgoing.lines().any(|oid| oid == inspected),
                        moved == ancestor || moved.is_empty()
                    );
                    assert_eq!(outgoing.lines().any(|oid| oid == forward), moved != forward);
                    assert_eq!(
                        outgoing.lines().any(|oid| oid == ancestor),
                        moved.is_empty()
                    );
                    anyhow::bail!("Stop after proving the updated range is inspected")
                })
                .is_err()
            );
            assert!(reviewed);
        }
        set(&inspected)?;
        let confirmed = push_checked(&repo, &target, &proposed, |_| Ok(()))?;
        assert!(confirmed.confirmed);
        assert_eq!(integration::remote_tip(&repo, &target)?, proposed);
        assert!(git(&bare, &["cat-file", "-e", &proposed]).is_ok());
        Ok(())
    }

    #[test]
    fn missing_shared_provenance_only_blocks_history_that_would_send_it() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let h = Harness::open(&tmp.path().join("private"))?;
        h.write(|tx|{
            let current="a".repeat(40);
            let earlier="b".repeat(40);
            let both=format!("{current}\n{earlier}");
            let tip=json!({"commit":current,"run":"latest"});
            for (kind,mark) in [
                ("effects",json!({"id":"old","kind":"integration","status":"hold","run":"earlier","prepared":{"commit":earlier}})),
                ("receipts",json!({"id":"old","kind":"integration","run":"earlier","commit":earlier})),
                ("runs",json!({"id":"earlier","project":"origin","commit":earlier,"revision":1})),
            ] {
                tx.put(kind,&mark)?;
                check_history(tx,&tip,&current)?;
                assert!(check_history(tx,&tip,&both).unwrap_err().is::<RestrictedHistory>());
                tx.remove(kind,s(&mark,"id"))?;
            }
            check_history(tx,&tip,&both)
        })
    }
    #[test]
    fn crash_after_remote_write_checks_receipt_without_repeating_or_redirecting() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("repository");
        let remote = tmp.path().join("remote.git");
        let profile = tmp.path().join("state");
        fs::create_dir(&repo)?;
        git(&repo, &["init", "-b", "main"])?;
        git(&repo, &["init", "--bare", remote.to_str().unwrap()])?;
        git(
            &repo,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        )?;
        let commit = |label: &str| -> Result<String> {
            git(
                &repo,
                &[
                    "-c",
                    "user.name=Local",
                    "-c",
                    "user.email=lab@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "--allow-empty",
                    "-m",
                    label,
                ],
            )?;
            Ok(git(&repo, &["rev-parse", "HEAD"])?.trim().into())
        };
        commit("baseline")?;
        git(&repo, &["push", "-u", "origin", "main"])?;
        let hooks = repo.join(".git").join("hooks");
        fs::create_dir_all(&hooks)?;
        let marker = repo.join(".git").join("hook-ran");
        fs::write(
            hooks.join("pre-push"),
            b"#!/bin/sh\necho unexpected > .git/hook-ran\n",
        )?;
        let sha = commit("selected")?;
        let tree = git(&repo, &["rev-parse", "HEAD^{tree}"])?.trim().to_owned();
        let d = integration::destination(&repo)?;
        assert!(
            push_checked(&repo, &d, &sha, |_| anyhow::bail!(
                "simulated permission revocation"
            ))
            .is_err()
        );
        assert_ne!(integration::remote_tip(&repo, &d)?, sha);
        let h = Harness::open(&profile)?;
        let project = h.write(|tx| projects::add(tx, repo.to_str().unwrap(), h.profile()))?;
        let pid = project.as_str().unwrap();
        h.set_trust(pid, 1, true)?;
        let mark = |h: &Harness, head: &str, mode: bool, workspace: &Value| -> Result<String> {
            h.write(|tx|{
              let run=json!({"id":id(),"permission":2,"chat":"test","project":project,"branch":"local","revision":1,"status":"completed","technical":"verified","commit":head,"testedTree":tree,"testedWorkspace":workspace});
              let task=json!({"id":id(),"project":project,"run":run["id"],"chat":"test","status":"completed","role":"coordinator"});
              tx.put("runs",&run)?;tx.put("tasks",&task)?;
              tx.put("receipts",&json!({"id":hash(format!("{}/1:integrate",s(&run,"id"))),"kind":"integration","project":project,"chat":"test","run":run["id"],"commit":head,"tree":tree,"workspace":workspace}))?;
              push_effect(tx,&run,&task,Some(d.clone()),true,mode)
            })
        };
        // This empty repository has an empty staged list and no working files.
        let seal = json!(hash(serde_json::to_vec(&(hash(""), json!({})))?));
        integration::confirm_workspace(&repo, seal.as_str().unwrap())?;
        for missing in [Value::Null, json!("not-a-workspace")] {
            let unverified = mark(&h, &sha, true, &missing)?;
            h.perform_push(&unverified)?;
            assert_ne!(
                integration::remote_tip(&repo, &d)?,
                sha,
                "An incomplete integration record was allowed to push"
            );
            assert_eq!(
                h.write(|tx| tx.get("effects", &unverified))?["status"],
                "blocked"
            );
        }
        let key = mark(&h, &sha, true, &seal)?;
        git(&repo, &["push", "origin", "main"])?;
        assert!(!marker.exists(), "Coordinator must not run a project hook.");
        drop(h);
        let h = Harness::open(&profile)?;
        assert_eq!(h.write(|tx| tx.get("effects", &key))?["status"], "hold");
        let next = commit("another local commit")?;
        push_checked(&repo, &d, &sha, |_| {
            panic!("The existing receipt must avoid a duplicate")
        })?;
        h.retry_pushes(now() + 1)?;
        h.retry_pushes(now() + 5000)?;
        let stored = h.write(|tx| tx.get("receipts", &key))?;
        assert_eq!(stored["observed"], sha);
        assert_eq!(
            h.write(|tx| tx.get("effects", &key))?["status"],
            "delivered"
        );
        assert_eq!(integration::remote_tip(&repo, &d)?, sha);
        let key = mark(&h, &next, false, &seal)?;
        let other = tmp.path().join("another.git");
        git(&repo, &["init", "--bare", other.to_str().unwrap()])?;
        git(
            &repo,
            &["remote", "set-url", "origin", other.to_str().unwrap()],
        )?;
        h.retry_pushes(now() + 1)?;
        let failed = h.write(|tx| tx.get("effects", &key))?;
        assert_eq!(failed["status"], "hold");
        assert!(git(&other, &["show-ref", "--verify", "refs/heads/main"]).is_err());
        git(
            &repo,
            &["remote", "set-url", "origin", remote.to_str().unwrap()],
        )?;
        // Restoring the intended remote must not hide a newly changed dependency.
        let input = repo.join("local-input.txt");
        fs::write(&input, b"new dependency")?;
        h.retry_pushes(n(&failed, "checkAt"))?;
        let held = h.write(|tx| tx.get("effects", &key))?;
        assert_eq!(held["status"], "hold");
        assert!(s(&held, "reason").contains("combined workspace changed"));
        assert_eq!(integration::remote_tip(&repo, &d)?, sha);
        assert_eq!(fs::read(&input)?, b"new dependency");
        fs::remove_file(&input)?;
        h.retry_pushes(n(&held, "checkAt"))?;
        assert_eq!(integration::remote_tip(&repo, &d)?, next);
        assert!(
            !marker.exists(),
            "Reconciliation must not run a project hook."
        );
        let revoked = commit("no permission")?;
        let key = mark(&h, &revoked, false, &seal)?;
        h.set_trust(pid, 2, false)?;
        h.retry_pushes(now() + 1)?;
        assert_eq!(h.write(|tx| tx.get("effects", &key))?["status"], "blocked");
        assert_eq!(integration::remote_tip(&repo, &d)?, next);
        Ok(())
    }
}
