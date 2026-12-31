//! Real disposable Git repositories, coordinator, SQLite and verification.
//! The two failing proposals and structured critic verdicts are deterministic.
use super::*;

fn check_and_review(f: &Lab, accept: bool) -> Result<Value> {
    check_and_review_with(f, accept, |_| Ok(()))
}

fn check_and_review_with(
    f: &Lab,
    accept: bool,
    before_integration: impl FnOnce(&Job) -> Result<()>,
) -> Result<Value> {
    let check = f.claim("verification")?;
    let data = f.h.perform(&check)?;
    let tree = data["candidate"]["tree"].clone();
    assert!(tree.is_string(), "{data}");
    f.h.finish(&check, Ok(data))?;
    let critic = f.claim("critic")?;
    let run = s(&critic.run, "id");
    let mut report = json!({"id":id(),"status":"current","worker":critic.task["worker"],"critic":critic.task["worker"],"task":critic.task["id"],"tree":tree,
        "revision":critic.run["revision"],"run":run,"project":critic.project["id"],"chat":critic.run["chat"],
        "checks":["ownership","diff"],"verdict":"accept","observations":"Fixture examined staged rules.txt and the current ownership inventory.","issues":[]});
    if !accept {
        report["verdict"] = json!("reject");
        report["issues"] =
            json!(["rules.txt still schedules the launch during the prohibited interval."]);
    }
    f.h.write(|tx| {
        tx.put("reviews", &report)?;
        let mut r = tx.get("runs", run)?;
        if !accept {
            let mut unknown = report.clone();
            unknown["issues"] = json!(["rules.txt was not tested. The tool was unavailable."]);
            assert!(!plan::request_repairs(tx, &mut r, &unknown)?);
            assert!(plan::request_repairs(tx, &mut r, &report)?);
        }
        Ok(())
    })?;
    if accept {
        f.h.finish(
            &critic,
            Ok(json!({"text":"Simulated independent opinion","review":report})),
        )?;
        let acceptance = f.claim("coordinator")?;
        before_integration(&acceptance)?;
        let result = f.h.perform(&acceptance)?;
        assert!(s(&result, "text").contains("Verified and committed"));
        f.h.finish(&acceptance, Ok(result))?;
    } else {
        f.h.finish(
            &critic,
            Err(anyhow::anyhow!("Fixture review requires changes")),
        )?;
    }
    f.h.write(|tx| tx.get("runs", run))
}

fn report(f: &Lab, original: &Value) -> Result<Value> {
    let request = |path: &str| -> Result<crate::Request> {
        Ok(serde_json::from_value(
            json!({"id":id(),"project":original["project"],"chat":"fixture","branch":"primary","expected":1,"action":{
                "kind":"feedback","run":original["id"],"revision":original["revision"],"verdict":"regression","text":"The rule triggers twice. Reproduce this with two timers.","paths":[path]
            }}),
        )?)
    };
    assert!(f.h.apply(request("other.txt")?).is_err());
    let req = request("rules.txt")?;
    let receipt = f.h.apply(req.clone())?;
    assert_eq!(f.h.apply(req)?, receipt);
    assert!(f.h.apply(request("rules.txt")?).is_err());
    let next = f.h.write(|tx| tx.get("runs", s(&receipt, "run")))?;
    assert_eq!(next["recovery"]["commit"], original["commit"]);
    assert_eq!(next["recovery"]["paths"], json!(["rules.txt"]));
    assert!(next["reverse"].is_null());
    Ok(next)
}

fn queued_board_revision() -> Result<(Lab, Value)> {
    let f = Lab::new()?;
    f.checkpoint()?;
    let original = check_and_review(&f, true)?;
    let owner = f.h.write(|tx| {
        plan::for_run(tx, &original)?
            .into_iter()
            .find(|t| t["role"] == "implementer")
            .context("Fixture owner")
    })?;
    let request = |action: Value| -> Result<crate::Request> {
        Ok(serde_json::from_value(
            json!({"id":id(),"project":original["project"],"chat":"fixture",
            "branch":"primary","expected":1,"action":action}),
        )?)
    };
    let board = |item: Value| {
        f.h.apply(request(json!({"kind":"board","change":{"items":[item]}}))?)
    };
    let entry = board(
        json!({"op":"create","source":"run","reference":original["id"],
        "sourceVersion":original["revision"]}),
    )?["board"]["entries"][0]
        .clone();
    board(json!({"op":"review","entry":entry,"version":1}))?;
    board(json!({"op":"revise","entry":entry,"version":2,"note":"Use 12:01 instead"}))?;
    let receipt = f.h.apply_checked(
        request(json!({"kind":"boardRevisions","change":{
        "permission":original["permission"],"items":[{"entry":entry,"version":3,
        "task":owner["id"],"revision":owner["revision"],"commit":original["commit"],
        "text":"Use 12:01 instead","paths":["rules.txt"]}]}}))?,
        true,
    )?;
    let next =
        f.h.write(|tx| tx.get("runs", receipt["board"]["runs"][0].as_str().unwrap()))?;
    assert_eq!(next["boardRevision"]["branch"], "refs/heads/main");
    assert_eq!(next["boardRevision"]["commit"], original["commit"]);
    assert_eq!(
        next["boardRevision"]["files"]["rules.txt"],
        original["reviewedAssets"]["rules.txt"]
    );
    Ok((f, next))
}

#[test]
fn board_revision_blocks_switched_branch_and_superseded_file_before_lease() -> Result<()> {
    for switch in [true, false] {
        let (f, run) = queued_board_revision()?;
        if switch {
            git(&f.repo, &["switch", "-c", "another"])?;
        } else {
            fs::write(f.repo.join("rules.txt"), "A newer user contribution")?;
            commit(&f.repo, "rules.txt")?;
        }
        f.h.write(|tx| {
            assert!(queue::claim(tx, 0)?.is_none());
            let worker = plan::for_run(tx, &run)?
                .into_iter()
                .find(|t| t["role"] == "implementer")
                .unwrap();
            assert_eq!(worker["status"], "blocked");
            assert!(
                s(&worker, "reason").contains(if switch {
                    "original Git branch"
                } else {
                    "changed in Git"
                }),
                "{worker}"
            );
            assert_eq!(worker["attempts"], 0);
            assert_eq!(
                tx.0.query_row(
                    "SELECT count(*) FROM leases WHERE owner=?",
                    [s(&worker, "id")],
                    |r| r.get::<_, i64>(0)
                )?,
                0
            );
            Ok(())
        })?;
        if !switch {
            fs::write(f.repo.join("rules.txt"), "Title\nLaunch at noon\nFooter\n")?;
            assert!(crate::board::revision::recheck(&run, &f.repo, None, None).is_err());
        }
    }
    Ok(())
}

#[test]
fn board_revision_respects_literal_brackets_and_rejects_wider_paths() -> Result<()> {
    let (f, _) = Lab::project()?;
    fs::write(f.repo.join("[a].txt"), "Literal")?;
    commit(&f.repo, "[a].txt")?;
    let base = baseline(&f.repo)?;
    let run = json!({"boardRevision":{"source":"original","revision":1,"commit":base.sha,
        "branch":base.branch,"files":{"[a].txt":hash("Literal")}},"options":{"paths":["[a].txt"]}});
    fs::write(f.repo.join("a.txt"), "Sibling")?;
    commit(&f.repo, "a.txt")?;
    let check = |path: &str| {
        crate::board::revision::recheck(&run, &f.repo, Some(&base), Some(&[path.to_owned()]))
    };
    check("[a].txt")?;
    assert!(check("a.txt").is_err());
    fs::write(f.repo.join("[a].txt"), "New version")?;
    commit(&f.repo, "[a].txt")?;
    fs::write(f.repo.join("[a].txt"), "Literal")?;
    assert!(check("[a].txt").is_err());
    Ok(())
}

#[test]
fn board_revision_accepts_unrelated_commit_and_rechecks_checkout_after_claim() -> Result<()> {
    let (f, run) = queued_board_revision()?;
    fs::write(f.repo.join("other.txt"), "Unrelated")?;
    commit(&f.repo, "other.txt")?;
    let job = f.claim("implementer")?;
    assert_eq!(job.run["id"], run["id"]);
    git(&f.repo, &["switch", "-c", "another"])?;
    assert!(f.h.worktree(&job).is_err());
    git(&f.repo, &["switch", "main"])?;
    let mut tree = f.h.worktree(&job)?;
    assert_eq!(tree.base.sha, baseline(&f.repo)?.sha);
    fs::write(
        tree.path.join("rules.txt"),
        "Title\nLaunch at 12:01\nFooter\n",
    )?;
    let patch = collect(&mut tree)?;
    f.h.finish(&job, Ok(json!({"text":"Revised time","patch":patch})))?;
    let done = check_and_review_with(&f, true, |coordinator| {
        let path = f.repo.join("rules.txt");
        let approved = fs::read(&path)?;
        fs::write(&path, "Uncommitted user change")?;
        let err = f.h.accept(coordinator).unwrap_err();
        assert!(
            err.to_string().contains("changed since verification"),
            "{err:#}"
        );
        assert_eq!(fs::read_to_string(&path)?, "Uncommitted user change");
        fs::write(&path, approved)?;
        Ok(())
    })?;
    assert_eq!(done["technical"], "verified");
    assert_eq!(fs::read_to_string(f.repo.join("other.txt"))?, "Unrelated");
    assert_eq!(
        fs::read_to_string(f.repo.join("rules.txt"))?,
        "Title\nLaunch at 12:01\nFooter\n"
    );
    Ok(())
}
fn attempt(f: &Lab, label: &str) -> Result<()> {
    let author = f.claim("implementer")?;
    assert!(author.run["reverse"].is_null());
    f.h.write(|tx| plan::regression::verify(tx, &author.run))?;
    plan::regression::repository(&author.run, &f.repo)?;
    let mut work = isolate(
        &f.repo,
        &f.trees,
        &id(),
        &baseline(&f.repo)?,
        &plan::paths(&author.task),
    )?;
    fs::write(
        work.path.join("rules.txt"),
        format!("Title\n{label}\nFooter\n"),
    )?;
    let patch = collect(&mut work)?;
    f.h.finish(
        &author,
        Ok(json!({"text":"Fixture proposed repair","patch":patch})),
    )
}
#[test]
fn reported_regression_reverses_only_after_two_failed_repairs_and_new_review() -> Result<()> {
    let mut f = Lab::new()?;
    f.checkpoint()?;
    let original = check_and_review(&f, true)?;
    assert_eq!(original["status"], "completed");
    assert_eq!(
        fs::read_to_string(f.repo.join("rules.txt"))?,
        "Title\nLaunch at noon\nFooter\n"
    );
    fs::write(f.repo.join("unrelated.md"), "Later contribution")?;
    commit(&f.repo, "unrelated.md")?;
    let parent = baseline(&f.repo)?.sha;
    let pending = f.repo.join("side.txt");
    fs::write(&pending, "user staged")?;
    git(&f.repo, &["add", "side.txt"])?;
    fs::write(&pending, "user working copy")?;
    fs::write(f.repo.join("untracked.txt"), "personal")?;
    let followup = report(&f, &original)?;
    git(&f.repo, &["switch", "-c", "another"])?;
    assert!(plan::regression::repository(&followup, &f.repo).is_err());
    git(&f.repo, &["switch", "main"])?;
    attempt(&f, "Launch at 12:01")?;
    let first = check_and_review(&f, false)?;
    assert_eq!(first["repairCount"], 1);
    assert!(first["reverse"].is_null());
    attempt(&f, "Launch at 12:02")?;
    let second = check_and_review(&f, false)?;
    assert_eq!(second["repairCount"], 2);
    assert_ne!(second["lastFailedTree"], first["lastFailedTree"]);
    assert_eq!(second["reverse"][0]["commit"], original["commit"]);
    let mut tampered = second.clone();
    tampered["reverse"][0]["paths"] = json!(["side.txt"]);
    assert!(
        f.h.write(|tx| plan::regression::verify(tx, &tampered))
            .is_err()
    );
    f.h.shutdown()?;
    drop(f.h);
    f.h = Harness::open(&f._dir.path().join("workspace"))?;
    let reverse = f.claim("implementer")?;
    assert_eq!(reverse.run["id"], followup["id"]);
    let result = f.h.perform(&reverse)?;
    assert_eq!(result["patch"]["touched"], json!(["rules.txt"]));
    assert_eq!(
        fs::read_to_string(f.repo.join("rules.txt"))?,
        "Title\nLaunch at noon\nFooter\n"
    );
    assert_eq!(baseline(&f.repo)?.sha, parent);
    f.h.finish(&reverse, Ok(result))?;
    let complete = check_and_review(&f, true)?;
    assert_eq!(complete["status"], "completed");
    assert_eq!(complete["technical"], "verified");
    assert_eq!(complete["publication"], "none");
    assert_eq!(git(&f.repo, &["rev-parse", "HEAD^"])?.trim(), parent);
    assert!(
        git(&f.repo, &["log", "-1", "--format=%s"])?
            .contains("Revert selected changes after failed repairs")
    );
    assert_eq!(
        fs::read_to_string(f.repo.join("rules.txt"))?,
        "Title\nOriginal\nFooter\n"
    );
    assert_eq!(
        fs::read_to_string(f.repo.join("unrelated.md"))?,
        "Later contribution"
    );
    assert_eq!(git(&f.repo, &["show", ":side.txt"])?.trim(), "user staged");
    assert_eq!(fs::read_to_string(&pending)?, "user working copy");
    assert_eq!(
        fs::read_to_string(f.repo.join("untracked.txt"))?,
        "personal"
    );
    let db = f.h.snapshot()?;
    assert_eq!(
        f.h.write(|tx| tx.list("receipts"))?
            .iter()
            .filter(|v| v["kind"] == "integration")
            .count(),
        2
    );
    assert!(
        db["approvals"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| !matches!(s(v, "operation"), "publish" | "writing"))
    );
    Ok(())
}

#[test]
fn verified_first_repair_ends_recovery_without_reversal() -> Result<()> {
    let f = Lab::new()?;
    f.checkpoint()?;
    let original = check_and_review(&f, true)?;
    report(&f, &original)?;
    attempt(&f, "Launch at dusk")?;
    let fixed = check_and_review(&f, true)?;
    assert!(fixed["reverse"].is_null());
    assert_eq!(fixed["technical"], "verified");
    assert_eq!(
        git(&f.repo, &["rev-parse", "HEAD^"])?.trim(),
        s(&original, "commit")
    );
    assert_eq!(
        fs::read_to_string(f.repo.join("rules.txt"))?,
        "Title\nLaunch at dusk\nFooter\n"
    );
    Ok(())
}
