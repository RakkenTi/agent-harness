use anyhow::{Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use agent_workspace::integration::*;

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "core.hooksPath=NUL", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
fn init() -> Result<(tempfile::TempDir, PathBuf, PathBuf)> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("my project");
    let lab = dir.path().join("isolated");
    fs::create_dir(&path)?;
    fs::create_dir(&lab)?;
    git(&path, &["init", "-b", "main"]);
    git(&path, &["config", "user.name", "Fixture"]);
    git(&path, &["config", "user.email", "qa@example.invalid"]);
    git(&path, &["config", "core.autocrlf", "false"]);
    fs::write(
        path.join("rules.txt"),
        "one\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n15\n16\n17\n18\n19\nend\n",
    )?;
    fs::write(path.join("other.txt"), "original")?;
    git(&path, &["add", "."]);
    git(&path, &["commit", "-m", "base"]);
    Ok((dir, path, lab))
}
#[test]
fn staged_executable_bit_survives_worker_deletion_and_late_edits() -> Result<()> {
    for (base_mode, user_mode, flag) in [
        ("100644", "100755", "--chmod=+x"),
        ("100755", "100644", "--chmod=-x"),
    ] {
        for when in ["before", "verifying", "prepared"] {
            let (_tmp, repo, lab) = init()?;
            let file = repo.join("tool.sh");
            let original = b"echo fixture\n";
            fs::write(&file, original)?;
            git(&repo, &["config", "core.filemode", "false"]);
            git(&repo, &["add", "--chmod=-x", "--", "tool.sh"]);
            if base_mode == "100755" {
                git(&repo, &["update-index", "--chmod=+x", "tool.sh"]);
            }
            git(&repo, &["commit", "-m", "script"]);
            let entry = || git(&repo, &["ls-files", "--stage", "--", "tool.sh"]);
            let base_entry = entry();
            assert!(base_entry.starts_with(base_mode));
            let expected = base_entry.replacen(base_mode, user_mode, 1);
            let stage = || {
                git(&repo, &["update-index", flag, "tool.sh"]);
                assert_eq!(entry(), expected);
                assert_eq!(fs::read(&file).unwrap(), original);
            };
            if when == "before" {
                stage();
            }
            let start = baseline(&repo)?;
            let mut worker = isolate(&repo, &lab, "writer", &start, &["tool.sh".into()])?;
            fs::remove_file(worker.path.join("tool.sh"))?;
            let candidate = prepare(&repo, &lab, "combined", &[collect(&mut worker)?])?;
            if when == "verifying" {
                stage();
            }
            let mut recorded = false;
            let result =
                integrate_recorded(&candidate, "Remove script", &candidate.tree, |_, _| {
                    recorded = true;
                    if when == "prepared" {
                        stage();
                    }
                    Ok(())
                });
            assert!(
                result.is_err(),
                "{base_mode} {when}: deletion took a staged mode change"
            );
            assert_eq!(recorded, when == "prepared");
            assert_eq!(entry(), expected);
            assert_eq!(fs::read(&file)?, original);
            assert_eq!(git(&repo, &["rev-parse", "HEAD"]).trim(), start.sha);
            assert!(!repo.join(".git/index.lock").exists());
        }
    }
    Ok(())
}

#[test]
fn same_file_separable_staged_and_working_edits_survive_verified_integration() -> Result<()> {
    let (_tmp, repo, lab) = init()?;
    let start = baseline(&repo)?;
    let user_file = repo.join("rules.txt");
    let original = fs::read_to_string(&user_file)?;
    let staged = original.replacen("one", "user staged", 1);
    fs::write(&user_file, &staged)?;
    git(&repo, &["add", "rules.txt"]);
    let mut work = isolate(&repo, &lab, "writer", &start, &["rules.txt".into()])?;
    fs::write(
        work.path.join("rules.txt"),
        original.replace("\n10\n", "\nworker\n"),
    )?;
    let working = staged.replace("end", "user working");
    fs::write(&user_file, &working)?;
    fs::write(repo.join("other.txt"), "unrelated")?;
    fs::write(repo.join("untracked"), "only user")?;
    let patch = collect(&mut work)?;
    let candidate = prepare(&repo, &lab, "combined", &[patch])?;
    assert!(integrate(&candidate, "fixture", "wrong").is_err());
    assert_eq!(fs::read_to_string(&user_file)?, working);
    let receipt = integrate(
        &candidate,
        "Preserve user edits while changing line ten",
        &candidate.tree,
    )?;
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]).trim(), receipt.commit);
    assert_eq!(
        git(&repo, &["show", "HEAD:rules.txt"]),
        original.replace("\n10\n", "\nworker\n")
    );
    assert_eq!(
        git(&repo, &["show", ":rules.txt"]),
        staged.replace("\n10\n", "\nworker\n")
    );
    assert_eq!(
        fs::read_to_string(&user_file)?,
        working.replace("\n10\n", "\nworker\n")
    );
    assert_eq!(fs::read_to_string(repo.join("other.txt"))?, "unrelated");
    assert_eq!(fs::read_to_string(repo.join("untracked"))?, "only user");
    assert!(integrate(&candidate, "duplicate", &candidate.tree).is_err());
    Ok(())
}
#[test]
fn rejects_out_of_scope_changes_and_late_conflicts_and_changed_branch() -> Result<()> {
    let (_tmp, repo, lab) = init()?;
    let start = baseline(&repo)?;
    let mut worker = isolate(&repo, &lab, "w1", &start, &["other.txt".into()])?;
    fs::write(worker.path.join("unowned"), "surprise")?;
    assert!(collect(&mut worker).is_err());
    fs::remove_file(worker.path.join("unowned"))?;
    fs::write(worker.path.join("other.txt"), "from worker")?;
    let patch = collect(&mut worker)?;
    let candidate = prepare(&repo, &lab, "test", &[patch])?;
    fs::write(repo.join("other.txt"), "from user")?;
    assert!(integrate(&candidate, "conflict", &candidate.tree).is_err());
    assert_eq!(fs::read_to_string(repo.join("other.txt"))?, "from user");
    git(&repo, &["switch", "-c", "elsewhere"]);
    assert!(integrate(&candidate, "branch", &candidate.tree).is_err());
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]).trim(), start.sha);
    Ok(())
}
#[test]
fn isolated_remote_includes_earlier_commits_and_divergence_never_forces() -> Result<()> {
    let (tmp, repo, lab) = init()?;
    let remote = tmp.path().join("remote.git");
    git(&repo, &["init", "--bare", remote.to_str().unwrap()]);
    git(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&repo, &["push", "-u", "origin", "main"]);
    fs::write(repo.join("early.txt"), "user")?;
    git(&repo, &["add", "early.txt"]);
    git(&repo, &["commit", "-m", "earlier unpushed"]);
    let base = baseline(&repo)?;
    let mut work = isolate(&repo, &lab, "w1", &base, &["docs/temp/1.txt".into()])?;
    fs::create_dir_all(work.path.join("docs/temp"))?;
    fs::write(work.path.join("docs/temp/1.txt"), "1")?;
    let candidate = prepare(&repo, &lab, "one", &[collect(&mut work)?])?;
    let receipt = integrate(&candidate, "Add first assigned text", &candidate.tree)?;
    let destination = destination(&repo)?;
    let receipt = push(&repo, &destination, &receipt.commit)?;
    ensure!(receipt.confirmed, "Expected confirmed push");
    assert_eq!(git(&repo, &["rev-parse", "origin/main^"]).trim(), base.sha);
    let foreign = tmp.path().join("other");
    git(
        &repo,
        &[
            "clone",
            "-b",
            "main",
            remote.to_str().unwrap(),
            foreign.to_str().unwrap(),
        ],
    );
    git(
        &foreign,
        &[
            "-c",
            "user.name=Guest",
            "-c",
            "user.email=guest@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "other",
        ],
    );
    git(&foreign, &["push", "origin", "main"]);
    git(&repo, &["commit", "--allow-empty", "-m", "local"]);
    assert!(
        push(
            &repo,
            &destination,
            git(&repo, &["rev-parse", "HEAD"]).trim()
        )
        .is_err()
    );
    assert_eq!(
        git(&remote, &["rev-parse", "main"]),
        git(&foreign, &["rev-parse", "HEAD"])
    );
    Ok(())
}
#[test]
fn crash_after_branch_update_reconciles_one_receipt_and_no_duplicate_commit() -> Result<()> {
    for later_save in [false, true] {
        check_landed_receipt(later_save)?;
    }
    Ok(())
}

fn check_landed_receipt(later_save: bool) -> Result<()> {
    use serde_json::{Value, json};
    use agent_workspace::{Harness, Request, artifacts::digest};
    let (tmp, repo, lab) = init()?;
    let profile = tmp.path().join("profile");
    let h = Harness::open(&profile)?;
    let req = |project: &Value, action: Value| -> Request {
        serde_json::from_value(json!({"id":uuid::Uuid::new_v4(),"project":project,"chat":"test","branch":"b","expected":0,"action":action})).unwrap()
    };
    let own = h.snapshot()?["projects"][0]["id"].clone();
    let p = h.apply(req(&own, json!({"kind":"addProject","root":repo})))?["project"].clone();
    h.set_trust(p.as_str().unwrap(), 1, true)?;
    let run=h.apply(req(&p,json!({"kind":"send","text":"Test single integration","options":{"access":"write","paths":["other.txt"]}})))?["run"].clone();
    let snap = h.snapshot()?;
    let task = snap["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["role"] == "coordinator")
        .unwrap();
    let mut w = isolate(&repo, &lab, "set", &baseline(&repo)?, &["other.txt".into()])?;
    fs::write(w.path.join("other.txt"), "accepted")?;
    let c = prepare(&repo, &lab, "combine", &[collect(&mut w)?])?;
    let receipt = integrate(&c, "Verified integration", &c.tree)?;
    h.shutdown()?;
    drop(h);
    // Simulate power loss immediately after the Git update and before storing the receipt.
    let effect = json!({"id":"pending","project":p,"permission":2,"chat":"test","task":task["id"],"kind":"integration","status":"sending","revision":snap["runs"][0]["revision"],"workspace":receipt.workspace,"run":run,"folder":c.folder,"prepared":receipt,"digest":digest(&receipt.journal.join("journal.json"))?,"tree":c.tree});
    {
        let db = rusqlite::Connection::open(profile.join("workspace.sqlite"))?;
        db.execute("UPDATE records SET body=json_set(body,'$.status',CASE WHEN id=? THEN 'working' ELSE 'completed' END,'$.committing',json(CASE WHEN id=? THEN 'true' ELSE 'false' END)) WHERE collection='tasks'",rusqlite::params![task["id"].as_str().unwrap(),task["id"].as_str().unwrap()])?;
        db.execute("INSERT INTO records(collection,id,project,chat,body) VALUES('effects','pending',?,'test',?)",rusqlite::params![p.as_str().unwrap(),effect])?;
    }
    // The journal alone cannot repair a missing, mismatched or obsolete
    // authorization. Reopening must hold the commit without marking it verified.
    let update_effect = |value: &Value| -> Result<()> {
        let db = rusqlite::Connection::open(profile.join("workspace.sqlite"))?;
        db.execute(
            "UPDATE records SET body=? WHERE collection='effects' AND id='pending'",
            rusqlite::params![value],
        )?;
        Ok(())
    };
    for (field, value) in [
        ("workspace", Value::Null),
        ("workspace", json!("0".repeat(64))),
        ("revision", json!(90)),
    ] {
        let mut altered = effect.clone();
        altered[field] = value;
        update_effect(&altered)?;
        let h = Harness::open(&profile)?;
        let state = h.snapshot()?;
        assert_eq!(state["effects"][0]["status"], "hold", "{field}");
        assert_ne!(state["runs"][0]["technical"], "verified");
        assert!(state["receipts"].as_array().unwrap().is_empty());
        assert_eq!(git(&repo, &["rev-parse", "HEAD"]).trim(), receipt.commit);
        h.shutdown()?;
    }
    // Replay the original, intact record. A save after the branch moved
    // changes the checkout proof, not the identity of the landed commit.
    update_effect(&effect)?;
    if later_save {
        fs::write(repo.join("rules.txt"), "New edits after the crash")?;
    }
    for _ in 0..2 {
        let h = Harness::open(&profile)?;
        let snap = h.snapshot()?;
        assert_eq!(snap["runs"][0]["commit"], receipt.commit);
        assert_eq!(snap["runs"][0]["status"], "completed");
        if later_save {
            assert_ne!(snap["runs"][0]["technical"], "verified");
            assert_eq!(
                fs::read_to_string(repo.join("rules.txt"))?,
                "New edits after the crash"
            );
            assert!(
                !snap["effects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v["kind"] == "push" && v["allowed"] == true)
            );
        } else {
            assert_eq!(snap["runs"][0]["technical"], "verified");
        }
        assert_eq!(snap["effects"][0]["status"], "delivered");
        assert_eq!(snap["receipts"].as_array().unwrap().len(), 1);
        assert_eq!(snap["messages"].as_array().unwrap().len(), 2);
        assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]).trim(), "2");
        h.shutdown()?;
    }
    Ok(())
}
#[test]
fn selected_hunk_staging_restoration_and_undo_verify_the_actual_bytes() -> Result<()> {
    use serde_json::json;
    use agent_workspace::{Harness, Request};
    let (tmp, repo, _lab) = init()?;
    let h = Harness::open(&tmp.path().join("profile"))?;
    let own = h.snapshot()?["projects"][0]["id"].clone();
    let req: Request = serde_json::from_value(
        json!({"id":"open","project":own,"chat":"test","branch":"branch","expected":0,"action":{"kind":"addProject","root":repo}}),
    )?;
    let p = h.apply(req)?["project"].as_str().unwrap().to_owned();
    let run = |op: &str, source: &str, digest: &str, hunk: Option<usize>, token: &str| {
        h.review(
            &p,
            review::ReviewRequest {
                op: op.into(),
                path: "rules.txt".into(),
                source: source.into(),
                digest: digest.into(),
                hunk,
                token: token.into(),
                ..Default::default()
            },
        )
    };
    let inspect = |source| run("inspect", source, "", None, "");
    assert!(inspect("working").is_err());
    h.set_trust(&p, 1, true)?;
    let path = repo.join("rules.txt");
    let base = fs::read_to_string(&path)?;
    let both = base
        .replace("one", "USER FIRST")
        .replace("end", "USER LAST");
    fs::write(&path, &both)?;
    let display = inspect("working")?;
    assert_eq!(display["hunks"].as_array().unwrap().len(), 2);
    let action = |op, source, v: &serde_json::Value, index| {
        run(op, source, v["digest"].as_str().unwrap(), Some(index), "")
    };
    action("stage", "working", &display, 1)?;
    assert_eq!(
        git(&repo, &["show", ":rules.txt"]),
        base.replace("end", "USER LAST")
    );
    assert_eq!(fs::read_to_string(&path)?, both);
    assert!(action("restore", "working", &display, 0).is_err());
    let staged = inspect("staged")?;
    action("unstage", "staged", &staged, 0)?;
    let r = action("restore", "working", &inspect("working")?, 0)?;
    assert_eq!(fs::read_to_string(&path)?, base.replace("end", "USER LAST"));
    run(
        "undoRestore",
        "working",
        "",
        None,
        r["id"].as_str().unwrap(),
    )?;
    assert_eq!(fs::read_to_string(&path)?, both);
    let r = action("restore", "working", &inspect("working")?, 1)?;
    fs::write(&path, "later edit")?;
    assert!(
        run(
            "undoRestore",
            "working",
            "",
            None,
            r["id"].as_str().unwrap()
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(&path)?, "later edit");
    Ok(())
}

#[test]
fn reverse_verified_hunk_in_new_history_and_keep_unrelated_user_edits() -> Result<()> {
    use serde_json::{Value, json};
    use agent_workspace::{Harness, Request};
    let (tmp, repo, lab) = init()?;
    let profile = tmp.path().join("profile");
    let h = Harness::open(&profile)?;
    let request = |p: &Value, rev: i64, a: Value| -> Request {
        serde_json::from_value(json!({"id":uuid::Uuid::new_v4(),"project":p,"chat":"one","branch":"b","expected":rev,"action":a})).unwrap()
    };
    let p = h.apply(request(
        &h.snapshot()?["projects"][0]["id"],
        0,
        json!({"kind":"addProject","root":repo}),
    ))?["project"]
        .clone();
    h.set_trust(p.as_str().unwrap(), 1, true)?;
    let run=h.apply(request(&p,0,json!({"kind":"send","text":"Change first and last","options":{"access":"write","paths":["rules.txt"]}})))?["run"].clone();
    let mut w = isolate(
        &repo,
        &lab,
        "writer",
        &baseline(&repo)?,
        &["rules.txt".into()],
    )?;
    let original = fs::read_to_string(w.path.join("rules.txt"))?;
    let both = original
        .replace("one", "harness 1")
        .replace("end", "harness 2");
    fs::write(w.path.join("rules.txt"), &both)?;
    let c = prepare(&repo, &lab, "proposal", &[collect(&mut w)?])?;
    let receipt = integrate(&c, "Change first and last", &c.tree)?;
    let snap = h.snapshot()?;
    h.shutdown()?;
    drop(h);
    // Attach the isolated integration to the ordinary UI records with a simulated acceptance.
    {
        let db = rusqlite::Connection::open(profile.join("workspace.sqlite"))?;
        let mut accepted = snap["runs"][0].clone();
        accepted["status"] = json!("completed");
        accepted["technical"] = json!("verified");
        accepted["commit"] = json!(receipt.commit);
        accepted["testedTree"] = json!(c.tree);
        db.execute(
            "UPDATE records SET body=? WHERE collection='runs'",
            [accepted],
        )?;
        for mut task in snap["tasks"].as_array().unwrap().clone() {
            task["status"] = json!("completed");
            if task["role"] == "verification" {
                task["candidate"] = json!(c);
            }
            db.execute(
                "UPDATE records SET body=? WHERE collection='tasks' AND id=?",
                rusqlite::params![task, task["id"].as_str().unwrap()],
            )?;
        }
        for (kind, item) in [
            (
                "receipts",
                json!({"id":"receipt","run":run,"project":p,"chat":"one","kind":"integration","commit":receipt.commit}),
            ),
            (
                "messages",
                json!({"id":"answer","run":run,"project":p,"chat":"one","branch":"b","role":"assistant","text":"Integrated.","revision":1}),
            ),
        ] {
            db.execute(
                "INSERT INTO records(collection,id,project,chat,body) VALUES(?,?,?,'one',?)",
                rusqlite::params![
                    kind,
                    item["id"].as_str().unwrap(),
                    p.as_str().unwrap(),
                    item
                ],
            )?;
        }
    }
    let h = Harness::open(&profile)?;
    let query = review::ReviewRequest {
        op: "inspect".into(),
        path: "rules.txt".into(),
        source: "commit".into(),
        revision: receipt.commit.clone(),
        ..Default::default()
    };
    let r = h.review(p.as_str().unwrap(), query)?;
    let response = h.apply(request(
        &p,
        1,
        json!({"kind":"revert","path":"rules.txt","hunk":0,"digest":r["digest"],"run":run}),
    ))?;
    assert_ne!(response["chat"], "one");
    let candidate_id = response["run"].clone();
    let task = h.snapshot()?["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["run"] == candidate_id && t["role"] == "verification")
        .unwrap()
        .clone();
    let pause: Request = serde_json::from_value(
        json!({"id":"pause","project":p,"chat":response["chat"],"branch":response["branch"],"expected":1,"action":{"kind":"control","run":candidate_id,"task":task["id"],"command":"pause"}}),
    )?;
    h.apply(pause)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let wc = loop {
        h.tick()?;
        let snap = h.snapshot()?;
        let first = snap["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["run"] == candidate_id && t["role"] == "implementer")
            .unwrap();
        ensure!(
            first["status"] != "blocked" && std::time::Instant::now() < deadline,
            "Recovery failed: {}",
            first["reason"]
        );
        if first["status"] == "completed" {
            break first.clone();
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    assert_eq!(
        fs::read_to_string(Path::new(wc["tree"].as_str().unwrap()).join("rules.txt"))?,
        original.replace("end", "harness 2")
    );
    assert_eq!(fs::read_to_string(repo.join("rules.txt"))?, both);
    let user = both.replace("\n10\n", "\nunrelated\n");
    fs::write(repo.join("rules.txt"), &user)?;
    let selected = prepare(
        &repo,
        &lab,
        "reversal",
        &[serde_json::from_value(wc["patch"].clone())?],
    )?;
    let reverse = integrate(&selected, "Revert just the first hunk", &selected.tree)?;
    assert_eq!(reverse.previous, receipt.commit);
    assert_eq!(
        fs::read_to_string(repo.join("rules.txt"))?,
        user.replace("harness 1", "one")
    );
    assert_eq!(git(&repo, &["rev-list", "--count", "HEAD"]).trim(), "3");
    assert_eq!(git(&repo, &["show", "HEAD^:rules.txt"]), both);
    h.shutdown()?;
    Ok(())
}
#[test]
fn assistance_updates_ownership_without_retroactive_access_or_user_overlap() -> Result<()> {
    let (_dir, repo, lab) = init()?;
    let start = baseline(&repo)?;
    let mut work = isolate(&repo, &lab, "pending", &start, &["rules.txt".into()])?;
    fs::write(work.path.join("rules.txt"), "first checkpoint\n")?;
    resume(&work, &repo, &work.paths)?;
    let extended = vec!["rules.txt".into(), "other.txt".into()];
    assert!(resume(&work, &repo, &extended).is_err());
    work.paths = extended;
    fs::write(work.path.join("other.txt"), "touched before approval\n")?;
    assert!(resume(&work, &repo, &work.paths).is_err());
    fs::write(work.path.join("other.txt"), "original")?;
    fs::write(repo.join("other.txt"), "concurrent edit")?;
    assert!(resume(&work, &repo, &work.paths).is_err());
    assert_eq!(
        fs::read_to_string(repo.join("other.txt"))?,
        "concurrent edit"
    );
    fs::write(repo.join("other.txt"), "original")?;
    resume(&work, &repo, &work.paths)?;
    let stored: WorkerTree =
        serde_json::from_slice(&fs::read(work.folder.join("ownership.json"))?)?;
    assert_eq!(stored.paths, work.paths);
    assert_eq!(
        fs::read_to_string(work.path.join("rules.txt"))?,
        "first checkpoint\n"
    );
    fs::write(work.path.join("other.txt"), "authorized update\n")?;
    resume(&work, &repo, &work.paths)?;
    assert_eq!(collect(&mut work)?.touched.len(), 2);
    assert_eq!(fs::read_to_string(repo.join("other.txt"))?, "original");
    Ok(())
}
#[test]
fn private_values_stop_before_worker_staging_and_in_prior_unpushed_commits() -> Result<()> {
    let (dir, repo, lab) = init()?;
    let start = baseline(&repo)?;
    let mut isolated = isolate(&repo, &lab, "privacy", &start, &["rules.txt".into()])?;
    let fake = "Authorization: Bearer synthetic-value-835645784";
    fs::write(isolated.path.join("rules.txt"), fake)?;
    let error = collect(&mut isolated).unwrap_err();
    assert!(!format!("{error:#}").contains("synthetic-value"));
    assert!(
        git(&isolated.path, &["diff", "--cached", "--name-only"])
            .trim()
            .is_empty()
    );
    assert_eq!(fs::read_to_string(isolated.path.join("rules.txt"))?, fake);
    let target = dir.path().join("remote.git");
    git(
        dir.path(),
        &["init", "--bare", "-b", "main", target.to_str().unwrap()],
    );
    git(
        &repo,
        &["remote", "add", "origin", target.to_str().unwrap()],
    );
    git(&repo, &["config", "branch.main.remote", "origin"]);
    git(&repo, &["config", "branch.main.merge", "refs/heads/main"]);
    let destination = destination(&repo)?;
    push(&repo, &destination, &start.sha)?;
    fs::write(repo.join("readme.md"), fake)?;
    git(&repo, &["add", "readme.md"]);
    git(&repo, &["commit", "-m", "earlier local change"]);
    fs::write(repo.join("readme.md"), "Harmless final content")?;
    git(&repo, &["add", "readme.md"]);
    git(&repo, &["commit", "-m", "later local change"]);
    let latest = baseline(&repo)?;
    let error = push(&repo, &destination, &latest.sha).unwrap_err();
    let message = format!("{error:#}");
    assert!(
        message.contains("Possible embedded credential") && !message.contains("synthetic-value"),
        "{message}"
    );
    assert_eq!(remote_tip(&repo, &destination)?, start.sha);
    assert_eq!(baseline(&repo)?.sha, latest.sha);
    Ok(())
}

#[test]
fn multiword_sample_stays_out_of_worker_index() -> Result<()> {
    let (_dir, repo, lab) = init()?;
    let start = baseline(&repo)?;
    let fake = "password = 'two word fixture'";
    let mut isolated = isolate(&repo, &lab, "privacy", &start, &["rules.txt".into()])?;
    fs::write(isolated.path.join("rules.txt"), fake)?;
    let error = collect(&mut isolated).unwrap_err();
    assert!(!format!("{error:#}").contains(fake.split_whitespace().last().unwrap()));
    assert!(
        git(&isolated.path, &["diff", "--cached", "--name-only"])
            .trim()
            .is_empty()
    );
    assert_eq!(fs::read_to_string(isolated.path.join("rules.txt"))?, fake);
    Ok(())
}

#[test]
fn multiword_sample_in_an_earlier_revision_keeps_local_remote_unchanged() -> Result<()> {
    let (dir, repo, _lab) = init()?;
    let start = baseline(&repo)?;
    let fake = "password = 'two word fixture'";
    let target = dir.path().join("remote.git");
    git(
        dir.path(),
        &["init", "--bare", "-b", "main", target.to_str().unwrap()],
    );
    git(
        &repo,
        &["remote", "add", "origin", target.to_str().unwrap()],
    );
    git(&repo, &["config", "branch.main.remote", "origin"]);
    git(&repo, &["config", "branch.main.merge", "refs/heads/main"]);
    let destination = destination(&repo)?;
    push(&repo, &destination, &start.sha)?;
    fs::write(repo.join("readme.md"), fake)?;
    git(&repo, &["add", "readme.md"]);
    git(&repo, &["commit", "-m", "earlier local change"]);
    fs::write(repo.join("readme.md"), "Harmless final content")?;
    git(&repo, &["add", "readme.md"]);
    git(&repo, &["commit", "-m", "later local change"]);
    let latest = baseline(&repo)?;
    let error = push(&repo, &destination, &latest.sha).unwrap_err();
    let message = format!("{error:#}");
    assert!(
        message.contains("Possible embedded credential")
            && !message.contains(fake.split_whitespace().last().unwrap()),
        "{message}"
    );
    assert_eq!(remote_tip(&repo, &destination)?, start.sha);
    assert_eq!(baseline(&repo)?.sha, latest.sha);
    Ok(())
}

#[test]
fn mixed_endings_survive_separate_staged_and_working_edits_byte_for_byte() -> Result<()> {
    let (_tmp, repo, lab) = init()?;
    let name = "mixed.txt";
    let path = repo.join(name);
    let base = "one\r\n2\n3\n4\r\n5\n6\n7\n8\n9\r\n10\n11\n12\r\n13\n14\nend";
    fs::write(&path, base)?;
    git(&repo, &["add", name]);
    git(&repo, &["commit", "-m", "Mixed endings"]);
    let mut work = isolate(&repo, &lab, "mixed", &baseline(&repo)?, &[name.into()])?;
    fs::write(work.path.join(name), base.replace("\n7\n", "\nworker\n"))?;
    let c = prepare(&repo, &lab, "combine", &[collect(&mut work)?])?;
    let staged = base.replacen("one", "staged", 1);
    fs::write(&path, &staged)?;
    git(&repo, &["add", name]);
    let current = staged
        .replace("end", "unstaged")
        .replace("\n13\n", "\n13\r\n");
    fs::write(&path, &current)?;
    integrate(&c, "Update seventh line", &c.tree)?;
    assert_eq!(
        fs::read(&path)?,
        current.replace("\n7\n", "\nworker\n").as_bytes()
    );
    assert_eq!(
        git(&repo, &["show", ":mixed.txt"]),
        staged.replace("\n7\n", "\nworker\n")
    );
    assert_eq!(
        git(&repo, &["show", "HEAD:mixed.txt"]),
        base.replace("\n7\n", "\nworker\n")
    );
    Ok(())
}

#[test]
fn windows_worker_keeps_crlf_bytes_and_still_checks_whitespace() -> Result<()> {
    let (_tmp, repo, lab) = init()?;
    let base = baseline(&repo)?;
    let mut work = isolate(&repo, &lab, "docs", &base, &["preview.txt".into()])?;
    let line = "Open dragon.svg at 64 by 64 pixels.";
    let file = work.path.join("preview.txt");
    for suffix in [" \r\n", "\t\r\n", " \n", "\r\n\r\n"] {
        fs::write(&file, format!("{line}{suffix}"))?;
        let failure = collect(&mut work).unwrap_err();
        assert!(
            format!("{failure:#}").contains("whitespace")
                || format!("{failure:#}").contains("blank line"),
            "{failure:#}"
        );
    }
    let expected = format!("{line}\r\n");
    fs::write(&file, &expected)?;
    let c = prepare(&repo, &lab, "line-ending", &[collect(&mut work)?])?;
    validate(&c, &c.tree)?;
    integrate(&c, "Deliver the preview guide", &c.tree)?;
    assert_eq!(fs::read(repo.join("preview.txt"))?, expected.as_bytes());
    assert_eq!(git(&repo, &["show", "HEAD:preview.txt"]), expected);
    assert_eq!(
        git(&repo, &["config", "--get", "core.autocrlf"]).trim(),
        "false"
    );
    Ok(())
}

#[test]
fn explicit_project_whitespace_policy_still_controls_worker_edits() -> Result<()> {
    let (_tmp, repo, lab) = init()?;
    git(
        &repo,
        &["config", "core.whitespace", "-cr-at-eol,blank-at-eol"],
    );
    let mut work = isolate(
        &repo,
        &lab,
        "docs",
        &baseline(&repo)?,
        &["preview.txt".into()],
    )?;
    fs::write(work.path.join("preview.txt"), b"preview\r\n")?;
    let failure = collect(&mut work).unwrap_err();
    assert!(format!("{failure:#}").contains("whitespace"), "{failure:#}");
    Ok(())
}

#[test]
fn windows_checkout_with_staged_only_edit_keeps_index_lf_and_worktree_crlf() -> Result<()> {
    let (_tmp, repo, lab) = init()?;
    git(&repo, &["config", "core.autocrlf", "true"]);
    let path = repo.join("rules.txt");
    let base = fs::read_to_string(&path)?;
    let stage = base.replacen("one", "mine", 1);
    let working = stage.replace('\n', "\r\n");
    fs::write(&path, &working)?;
    agent_workspace::integration::git(&repo, &["add", "--", "rules.txt"])?;
    let mut work = isolate(
        &repo,
        &lab,
        "converted",
        &baseline(&repo)?,
        &["rules.txt".into()],
    )?;
    let checked_out = fs::read_to_string(work.path.join("rules.txt"))?;
    assert_eq!(checked_out, base.replace('\n', "\r\n"));
    fs::write(
        work.path.join("rules.txt"),
        checked_out.replace("10\r", "ten\r"),
    )?;
    let c = prepare(&repo, &lab, "linecheck", &[collect(&mut work)?])?;
    integrate(&c, "Change ten", &c.tree)?;
    assert_eq!(
        fs::read(&path)?,
        working.replace("10\r", "ten\r").as_bytes()
    );
    assert_eq!(
        git(&repo, &["show", ":rules.txt"]),
        stage.replace("10\n", "ten\n")
    );
    assert_eq!(
        git(&repo, &["show", "HEAD:rules.txt"]),
        base.replace("10\n", "ten\n")
    );
    Ok(())
}

#[test]
fn unrelated_late_save_after_proposal_blocks_index_transfer_and_preserves_all_files() -> Result<()>
{
    let (_tmp, repo, lab) = init()?;
    let start = baseline(&repo)?;
    let mut w = isolate(&repo, &lab, "proposed", &start, &["rules.txt".into()])?;
    let old = fs::read_to_string(repo.join("rules.txt"))?;
    fs::write(w.path.join("rules.txt"), old.replace("one", "accepted"))?;
    let c = prepare(&repo, &lab, "combine", &[collect(&mut w)?])?;
    let staged = git(&repo, &["ls-files", "--stage"]);
    for name in ["other.txt", "late-dependency.txt"] {
        let result = integrate_recorded(&c, "Candidate checked", &c.tree, |receipt, _| {
            assert!(!receipt.workspace.is_empty());
            fs::write(repo.join(name), "Saved after the check")?;
            Ok(())
        });
        let failure = result.unwrap_err();
        assert!(
            format!("{failure:#}").contains("combined workspace changed"),
            "{failure:#}"
        );
        assert_eq!(
            fs::read_to_string(repo.join(name))?,
            "Saved after the check"
        );
        assert_eq!(fs::read_to_string(repo.join("rules.txt"))?, old);
        assert_eq!(git(&repo, &["ls-files", "--stage"]), staged);
        assert_eq!(git(&repo, &["rev-parse", "HEAD"]).trim(), start.sha);
        assert!(!repo.join(".git/index.lock").exists());
    }
    Ok(())
}

#[test]
fn regression_bare_private_values_stop_staging_and_local_history_transfer() -> Result<()> {
    for (key, example) in [
        ("token", "example-sunrise-17"),
        ("secret", "pine"),
        ("password", "t2"),
    ] {
        let (dir, repo, lab) = init()?;
        let fake = format!("{key}={example}\n");
        let start = baseline(&repo)?;
        let mut isolated = isolate(&repo, &lab, "bare", &start, &["rules.txt".into()])?;
        fs::write(isolated.path.join("rules.txt"), &fake)?;
        let err = collect(&mut isolated).expect_err("literal must stay out of the index");
        assert!(format!("{err:#}").contains("Possible embedded credential"));
        assert!(
            git(&isolated.path, &["diff", "--cached", "--name-only"])
                .trim()
                .is_empty()
        );
        assert_eq!(fs::read_to_string(isolated.path.join("rules.txt"))?, fake);
        let target = dir.path().join("remote.git");
        git(
            dir.path(),
            &["init", "--bare", "-b", "main", target.to_str().unwrap()],
        );
        git(
            &repo,
            &["remote", "add", "origin", target.to_str().unwrap()],
        );
        git(&repo, &["config", "branch.main.remote", "origin"]);
        git(&repo, &["config", "branch.main.merge", "refs/heads/main"]);
        let destination = destination(&repo)?;
        push(&repo, &destination, &start.sha)?;
        fs::write(repo.join("readme.md"), &fake)?;
        git(&repo, &["add", "readme.md"]);
        git(&repo, &["commit", "-m", "first local edit"]);
        fs::write(repo.join("readme.md"), "safe final text")?;
        git(&repo, &["add", "readme.md"]);
        git(&repo, &["commit", "-m", "second local edit"]);
        let latest = baseline(&repo)?;
        let err =
            push(&repo, &destination, &latest.sha).expect_err("local history includes a fixture");
        assert!(format!("{err:#}").contains("Possible embedded credential"));
        assert_eq!(remote_tip(&repo, &destination)?, start.sha);
        assert_eq!(baseline(&repo)?.sha, latest.sha);
    }
    Ok(())
}

#[test]
fn outgoing_lfs_requires_separate_transfer_before_a_push() -> Result<()> {
    let (tmp, repo, _) = init()?;
    let remote = tmp.path().join("local.git");
    git(&repo, &["init", "--bare", remote.to_str().unwrap()]);
    git(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&repo, &["push", "-u", "origin", "main"]);
    let original = git(&repo, &["rev-parse", "HEAD"]);
    fs::write(
        repo.join("model.ptr"),
        format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 24\n",
            "0".repeat(64)
        ),
    )?;
    git(&repo, &["add", "model.ptr"]);
    git(&repo, &["commit", "-m", "Fixture pointer"]);
    git(&repo, &["rm", "model.ptr"]);
    git(&repo, &["commit", "-m", "Later removal"]);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    let error = push(&repo, &destination(&repo)?, head.trim()).unwrap_err();
    assert!(format!("{error:#}").contains("Git LFS"));
    assert_eq!(git(&remote, &["rev-parse", "refs/heads/main"]), original);
    Ok(())
}

#[test]
fn shared_hunks_are_not_commit_authority() -> Result<()> {
    for staged in [true, false] {
        for late in [false, true] {
            let (tmp, repo, lab) = init()?;
            let remote = tmp.path().join("copy.git");
            git(&repo, &["init", "--bare", remote.to_str().unwrap()]);
            git(
                &repo,
                &["remote", "add", "origin", remote.to_str().unwrap()],
            );
            git(&repo, &["push", "-u", "origin", "main"]);
            let start = baseline(&repo)?;
            let file = repo.join("rules.txt");
            let old = fs::read_to_string(&file)?;
            let common = old.replace("\n2\n", "\nshared\n");
            let save = || -> Result<()> {
                fs::write(&file, &common)?;
                if staged {
                    git(&repo, &["add", "rules.txt"]);
                }
                fs::write(&file, common.replace("\n10\n", "\nuser only\n"))?;
                Ok(())
            };
            if !late {
                save()?;
            }
            let mut worker = isolate(&repo, &lab, "writer", &start, &["rules.txt".into()])?;
            fs::write(
                worker.path.join("rules.txt"),
                common.replace("end", "worker"),
            )?;
            let patch = collect(&mut worker)?;
            let c = prepare(&repo, &lab, "verified", &[patch])?;
            if late {
                save()?;
            }
            let index = fs::read(repo.join(".git/index"))?;
            let bytes = fs::read(&file)?;
            let before = git(&remote, &["rev-parse", "refs/heads/main"]);
            let err = integrate(&c, "shared contribution", &c.tree)
                .expect_err("a matching user hunk needs review");
            assert!(format!("{err:#}").contains("ownership"), "{err:#}");
            assert_eq!(git(&repo, &["rev-parse", "HEAD"]).trim(), start.sha);
            assert_eq!(fs::read(repo.join(".git/index"))?, index);
            assert_eq!(fs::read(file)?, bytes);
            assert_eq!(git(&remote, &["rev-parse", "refs/heads/main"]), before);
        }
    }
    Ok(())
}

#[test]
fn branch_delivery_does_not_forward_unapproved_push_options() -> Result<()> {
    let (tmp, repo, _lab) = init()?;
    let remote = tmp.path().join("recipient.git");
    git(&repo, &["init", "--bare", remote.to_str().unwrap()]);
    git(&remote, &["config", "receive.advertisePushOptions", "true"]);
    let hooks = remote.join("hooks");
    fs::create_dir_all(&hooks)?;
    fs::write(
        hooks.join("pre-receive"),
        b"#!/bin/sh\nprintf '%s' \"$GIT_PUSH_OPTION_COUNT\" > received-count\n",
    )?;
    git(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(
        &repo,
        &["config", "--add", "push.pushOption", "example-action"],
    );
    git(
        &repo,
        &["config", "--add", "push.pushOption", "example-setting"],
    );
    let send = Command::new("git")
        .args(["push", "--no-verify", "-u", "origin", "main"])
        .current_dir(&repo)
        .output()?;
    ensure!(send.status.success(), "Local baseline delivery failed");
    let count = remote.join("received-count");
    assert_eq!(fs::read_to_string(&count)?, "2", "Check receiver fixture");
    git(
        &repo,
        &["commit", "--allow-empty", "-m", "authorized change"],
    );
    let d = destination(&repo)?;
    let head = baseline(&repo)?.sha;
    let receipt = push(&repo, &d, &head)?;
    assert!(receipt.confirmed);
    assert_eq!(remote_tip(&repo, &d)?, head);
    assert_eq!(
        fs::read_to_string(&count)?,
        "0",
        "Coordinator must clear configured server options"
    );
    assert_eq!(
        git(&repo, &["config", "--get-all", "push.pushOption"])
            .lines()
            .count(),
        2
    );
    Ok(())
}
