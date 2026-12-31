mod access;
mod combined;
mod documented;
mod live;
mod mixed;
mod references;
mod routing_tests;
mod route_review;
mod regression;
mod restart;
use super::*;
use crate::integration::{baseline, collect, git, isolate, prepare};
use std::fs;
use std::path::Path;

struct Lab {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    trees: PathBuf,
    h: Harness,
}
impl Lab {
    fn new() -> Result<Self> {
        let (lab, p) = Self::project()?;
        let h = &lab.h;
        h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
            "action":{"kind":"send","text":"Add the timing rule in rules.txt.","options":{"mode":"solo","access":"write","paths":["rules.txt"]}}}))?)?;
        Ok(lab)
    }
    fn project() -> Result<(Self, Value)> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("git test");
        fs::create_dir(&repo)?;
        git(&repo, &["init", "-b", "main"])?;
        git(&repo, &["config", "user.name", "Fixture"])?;
        git(&repo, &["config", "user.email", "qa@example.invalid"])?;
        git(&repo, &["config", "core.autocrlf", "false"])?;
        fs::write(repo.join("rules.txt"), "Title\nOriginal\nFooter\n")?;
        commit(&repo, "rules.txt")?;
        let h = Harness::open(&tmp.path().join("workspace"))?;
        let p = h.write(|tx| crate::projects::add(tx, repo.to_str().unwrap(), h.profile()))?;
        h.set_trust(p.as_str().unwrap(), 1, true)?;
        let trees = tmp.path().join("worktrees");
        Ok((
            Self {
                _dir: tmp,
                repo,
                trees,
                h,
            },
            p,
        ))
    }
    fn claim(&self, expected: &str) -> Result<Job> {
        let worker = self
            .h
            .write(|tx| queue::claim(tx, 0))?
            .context("Expected a queued worker")?;
        assert_eq!(worker.task["role"], expected);
        Ok(worker)
    }
    fn checkpoint(&self) -> Result<integration::Patch> {
        let job = self.claim("implementer")?;
        let base = baseline(&self.repo)?;
        let mut work = isolate(
            &self.repo,
            &self.trees,
            "author",
            &base,
            &["rules.txt".to_owned()],
        )?;
        fs::write(
            work.path.join("rules.txt"),
            "Title\nLaunch at noon\nFooter\n",
        )?;
        let patch = collect(&mut work)?;
        self.h.write(|tx| {
            let mut run = tx.get("runs", s(&job.run, "id"))?;
            run["base"] = json!(base);
            tx.put("runs", &run)
        })?;
        self.h
            .finish(&job, Ok(json!({"text":"Simulated worker","patch":patch})))?;
        Ok(patch)
    }
}
fn commit(repo: &Path, name: &str) -> Result<()> {
    git(repo, &["add", "--", name])?;
    git(repo, &["commit", "-m", "Add fixture", "--", name])?;
    Ok(())
}

#[test]
fn concurrent_commit_requeues_verification_and_critic_without_repeating_authorship() -> Result<()> {
    let f = Lab::new()?;
    f.checkpoint()?;
    let verify = f.claim("verification")?;
    let v = f.h.verify_candidate(&verify)?;
    let old = v["candidate"]["tree"].clone();
    f.h.finish(&verify, Ok(v))?;
    let critic = f.claim("critic")?;
    let review = json!({"id":id(),"status":"current","worker":critic.task["worker"],"task":critic.task["id"],"tree":old,
        "run":critic.run["id"],"project":critic.project["id"],"chat":critic.run["chat"]});
    f.h.write(|tx| tx.put("reviews", &review))?;
    f.h.finish(
        &critic,
        Ok(json!({"text":"Simulated reviewer","review":review})),
    )?;
    let acceptance = f.claim("coordinator")?;
    fs::write(f.repo.join("second.md"), "Another contribution")?;
    commit(&f.repo, "second.md")?;
    let latest = baseline(&f.repo)?;
    let response = f.h.accept(&acceptance)?;
    f.h.finish(&acceptance, Ok(response))?;
    let rows = f.h.snapshot()?;
    assert!(
        rows["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["status"] == "stale")
    );
    assert_eq!(
        f.h.write(|tx| tx.get("reviews", s(&review, "id")))?["status"],
        "stale"
    );
    assert_eq!(rows["tasks"][0]["attempts"], 1);
    assert_eq!(rows["tasks"][0]["status"], "completed");
    assert_eq!(rows["tasks"][0]["revision"], 1);
    let next = f.claim("verification")?;
    assert_eq!(next.run["revision"], 2);
    let renewed = f.h.verify_candidate(&next)?;
    assert_ne!(renewed["candidate"]["tree"], old);
    assert_eq!(renewed["candidate"]["base"]["sha"], latest.sha);
    let dir = Path::new(s(&renewed["candidate"], "path"));
    assert_eq!(
        fs::read_to_string(dir.join("second.md"))?,
        "Another contribution"
    );
    assert!(fs::read_to_string(dir.join("rules.txt"))?.contains("Launch at noon"));
    f.h.finish(&next, Ok(renewed))?;
    assert_eq!(f.claim("critic")?.task["revision"], 2);
    assert_eq!(
        fs::read_to_string(f.repo.join("rules.txt"))?,
        "Title\nOriginal\nFooter\n"
    );
    assert_eq!(baseline(&f.repo)?.sha, latest.sha);
    Ok(())
}

#[test]
fn different_branch_or_changed_instructions_require_review() -> Result<()> {
    let f = Lab::new()?;
    let patch = f.checkpoint()?;
    git(&f.repo, &["switch", "-c", "new-development"])?;
    fs::write(f.repo.join("rules.txt"), "Another branch\n")?;
    commit(&f.repo, "rules.txt")?;
    assert!(integration::advanced(&patch.base).is_err());
    assert!(prepare(&f.repo, &f.trees, "wrong", std::slice::from_ref(&patch)).is_err());
    git(&f.repo, &["switch", "main"])?;
    fs::write(f.repo.join("AGENTS.md"), "A user instruction\n")?;
    commit(&f.repo, "AGENTS.md")?;
    assert!(integration::advanced(&patch.base).is_err());
    assert_eq!(
        fs::read_to_string(f.repo.join("AGENTS.md"))?,
        "A user instruction\n"
    );
    Ok(())
}
#[test]
fn conflicting_swarms_keep_both_patches_and_repeat_verification_without_sharing_chat() -> Result<()>
{
    let f = Lab::new()?;
    let original = f.checkpoint()?;
    let verify = f.claim("verification")?;
    let other = "Title\nReturn at dusk\nFooter\n";
    fs::write(f.repo.join("rules.txt"), other)?;
    commit(&f.repo, "rules.txt")?;
    let sha = git(&f.repo, &["rev-parse", "HEAD"])?.trim().to_owned();
    let tree = git(&f.repo, &["rev-parse", "HEAD^{tree}"])?
        .trim()
        .to_owned();
    let first = f.h.verify_candidate(&verify).unwrap_err();
    assert!(format!("{first:#}").contains("user commit"), "{first:#}");
    assert_eq!(fs::read_to_string(f.repo.join("rules.txt"))?, other);
    f.h.write(|tx|{
        let p=&verify.project["id"];
        tx.put("runs",&json!({"id":"earlier","chat":"private","project":p,"testedTree":tree,"commit":sha,
            "technical":"verified","objective":"Other chat secret"}))?;
        tx.put("receipts",&json!({"id":"proof","chat":"private","project":p,"kind":"integration","commit":sha,"tree":tree,"run":"earlier"}))
    })?;
    f.h.finish(&verify, Err(first))?;
    f.h.write(|tx| {
        let mut task = tx.get("tasks", s(&verify.task, "id"))?;
        task["status"] = json!("queued");
        tx.put("tasks", &task)?;
        let mut run = tx.get("runs", s(&verify.run, "id"))?;
        queue::aggregate(tx, &mut run)
    })?;
    let retry = f.claim("verification")?;
    let answer = f.h.verify_candidate(&retry)?;
    f.h.finish(&retry, Ok(answer))?;
    let repaired = f.claim("implementer")?;
    assert_eq!(repaired.task["revision"], 2);
    assert_eq!(repaired.task["merges"], 1);
    assert_eq!(repaired.task["merge"]["previous"][0]["commit"], sha);
    assert!(!repaired.task.to_string().contains("Other chat secret"));
    let mut w: integration::WorkerTree = serde_json::from_value(repaired.task["worktree"].clone())?;
    let conflict = fs::read_to_string(w.path.join("rules.txt"))?;
    assert!(
        conflict.contains("Return at dusk")
            && conflict.contains("Launch at noon")
            && conflict.contains("<<<<<<<"),
        "{conflict}"
    );
    let combined = "Title\nLaunch at noon\nReturn at dusk\nFooter\n";
    fs::write(w.path.join("rules.txt"), combined)?;
    let patch = collect(&mut w)?;
    assert_ne!(patch.digest, original.digest);
    assert_eq!(crate::artifacts::digest(&original.file)?, original.digest);
    f.h.finish(
        &repaired,
        Ok(json!({"patch":patch,"text":"Simulated resolution"})),
    )?;
    let v = f.claim("verification")?;
    let result = f.h.verify_candidate(&v)?;
    let path = Path::new(s(&result["candidate"], "path"));
    assert_eq!(fs::read_to_string(path.join("rules.txt"))?, combined);
    f.h.finish(&v, Ok(result))?;
    assert_eq!(f.claim("critic")?.task["revision"], 2);
    assert_eq!(fs::read_to_string(f.repo.join("rules.txt"))?, other);
    assert_eq!(baseline(&f.repo)?.sha, sha);
    Ok(())
}

#[test]
fn assertion_failure_repairs_only_the_responsible_numbered_file_once() -> Result<()> {
    let f = Lab::new()?;
    let setup = f.claim("implementer")?;
    f.h.finish(&setup, Err(anyhow::anyhow!("No contribution made")))?;
    let project = setup.project["id"].clone();
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":project,"chat":"numbers","branch":"numbers","expected":0,
        "action":{"kind":"send","text":"Create docs/temp/N.txt with digits","options":{"mode":"swarm","count":2,"access":"write","assignments":[{"objective":"Create file 1 with digit 1","paths":["docs/temp/1.txt"],"checks":["exact-bytes"]},{"objective":"Create file 2 with digit 2","paths":["docs/temp/2.txt"],"checks":["exact-bytes"]}]}}}))?)?;
    let mut initial = vec![];
    for _ in 0..2 {
        let a = f.claim("implementer")?;
        let index = n(&a.task, "number");
        let mut tree = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &plan::paths(&a.task),
        )?;
        fs::create_dir_all(tree.path.join("docs/temp"))?;
        fs::write(
            tree.path.join(format!("docs/temp/{index}.txt")),
            if index == 1 { "1" } else { "typo" },
        )?;
        let patch = collect(&mut tree)?;
        f.h.finish(&a, Ok(json!({"patch":patch,"text":"Fixture contribution"})))?;
        initial.push((a, patch));
    }
    let verification = f.claim("verification")?;
    let check = f.h.verify_candidate(&verification);
    f.h.finish(&verification, check)?;
    let repair = f.claim("implementer")?;
    let (original, bad) = initial.iter().find(|(t, _)| t.task["number"] == 2).unwrap();
    assert_eq!(repair.task["paths"], json!(["docs/temp/2.txt"]));
    assert_ne!(repair.task["worker"], original.task["worker"]);
    assert_eq!(repair.run["revision"], 2);
    let untouched = f.h.write(|tx| {
        tx.get(
            "tasks",
            s(
                &initial
                    .iter()
                    .find(|(t, _)| t.task["number"] == 1)
                    .unwrap()
                    .0
                    .task,
                "id",
            ),
        )
    })?;
    assert_eq!(untouched["attempts"], 1);
    assert_eq!(untouched["status"], "completed");
    assert!(!f.repo.join("docs/temp").exists());
    f.h.finish(
        &repair,
        Ok(json!({"patch":bad,"text":"The same failure, deliberately repeated."})),
    )?;
    let repeat = f.claim("verification")?;
    let check = f.h.verify_candidate(&repeat);
    assert!(check.is_err());
    f.h.finish(&repeat, check)?;
    assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
    let saved = f.h.snapshot()?;
    let records = saved["evidence"].as_array().unwrap();
    assert!(
        records
            .iter()
            .any(|e| e["kind"] == "exact-bytes" && e["status"] == "failed")
    );
    assert!(
        records
            .iter()
            .any(|e| e["kind"] == "exact-bytes" && e["status"] == "stale")
    );
    assert!(
        saved["inbox"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["from"] == "verification" && v["task"] == repair.task["id"])
    );
    Ok(())
}

#[test]
fn deferred_editor_rechecks_only_the_coordinator() -> Result<()> {
    let f = Lab::new()?;
    f.checkpoint()?;
    let v = f.claim("verification")?;
    let data = f.h.verify_candidate(&v)?;
    f.h.finish(&v, Ok(data))?;
    let critic = f.claim("critic")?;
    f.h.finish(&critic, Ok(json!({"text":"Fixture critic"})))?;
    let acceptance = f.claim("coordinator")?;
    f.h.finish(&acceptance, Err(crate::game::editor::InUse::Editor.into()))?;
    assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
    f.h.write(|tx| {
        let mut t = tx.get("tasks", s(&acceptance.task, "id"))?;
        assert_eq!(t["status"], "queued");
        assert_eq!(t["editorDelay"], 15_000);
        assert_eq!(
            tx.get("attempts", s(&acceptance.attempt, "id"))?["status"],
            "deferred"
        );
        t["retryAt"] = json!(0);
        tx.put("tasks", &t)
    })?;
    let next = f.claim("coordinator")?;
    assert_eq!(next.run["revision"], 1);
    assert_eq!(next.task["attempts"], 2);
    assert_eq!(next.task["id"], acceptance.task["id"]);
    Ok(())
}

#[test]
fn auto_polish_checks_the_reviewed_bytes_again_at_dispatch() -> Result<()> {
    let (f, p) = Lab::project()?;
    let asset = "art/mark.svg";
    let planned = r"ART\Mark.SVG";
    let path = f.repo.join(asset);
    let original = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect width="20" height="20" fill="#118855"/></svg>"##;
    let base = baseline(&f.repo)?;
    let mut author = isolate(&f.repo, &f.trees, "author", &base, &[asset.into()])?;
    fs::create_dir(author.path.join("art"))?;
    fs::write(author.path.join(asset), original)?;
    let c = prepare(&f.repo, &f.trees, "candidate", &[collect(&mut author)?])?;
    let receipt = json!(integration::integrate(&c, "Reviewed asset", &c.tree)?);
    f.h.write(|tx|{
        tx.put("runs",&json!({"project":p,"chat":"old","branch":"old","id":"prior","technical":"verified","status":"completed","commit":receipt["commit"],"reviewedAssets":receipt["assets"]}))?;
        tx.put("tasks",&json!({"project":p,"chat":"old","branch":"old","id":"prior-worker","role":"implementer","status":"completed","run":"prior","paths":[asset]}))
    })?;
    let mode = || {
        f.h.write(|tx|{
        let mut task=json!({"project":p,"role":"implementer","number":1,"objective":"Polish the icon slightly","paths":[planned]});
        crate::execution::assign(tx,&mut task,&json!({"id":"next","project":p}))?;
        Ok(task["resolvedMode"].clone())
    })
    };
    assert_eq!(mode()?, "standard");
    fs::write(&path, "other draft")?;
    assert_eq!(mode()?, "persistent");
    fs::remove_file(&path)?;
    assert_eq!(mode()?, "persistent");
    fs::write(&path, "a different image")?;
    assert_eq!(mode()?, "persistent");
    fs::write(&path, original)?;
    assert_eq!(mode()?, "standard");
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,"action":{"kind":"send","text":"Polish the icon slightly","options":{"mode":"solo","access":"write","paths":[planned]}}}))?)?;
    let initial = f.h.snapshot()?;
    let worker = initial["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["chat"] == "fixture" && t["role"] == "implementer")
        .unwrap();
    assert_eq!(worker["resolvedMode"], "standard");
    fs::write(&path, "unreviewed replacement")?;
    let j = f.claim("implementer")?;
    assert_eq!(j.attempt["resolvedMode"], "persistent");
    assert!(j.attempt["effort"].is_null());
    Ok(())
}

#[test]
fn mixed_creation_dispatch_retains_native_mode_on_retry() -> Result<()> {
    for brief in [
        "Create a new sprite from scratch and add unit tests",
        "Create a new sprite from scratch and then add unit tests",
        "Add unit tests and draw an original dragon sprite from scratch",
        "Create a new dragon sprite from scratch including unit tests.",
        "Design original artwork from scratch along with a test harness.",
        "Add unit tests, then implement a new dragon sprite from scratch.",
        "Draw an original dragon sprite from scratch and build a new loader.",
        "Add documentation alongside creating a new sprite from scratch.",
        "Make a new sprite from scratch including a small playback test.",
    ] {
        let (f, p) = Lab::project()?;
        f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
            "action":{"kind":"send","text":"Deliver artwork and coverage.","options":{"mode":"swarm","access":"write","count":2,"assignments":[
                {"objective":brief,"paths":["art/dragon.png"]},
                {"objective":"Write unit tests for the original dragon sprite","paths":["tests/assets.py"]}
            ]}}}))?)?;
        let a = f.claim("implementer")?;
        assert_eq!(a.task["astra"], "auto");
        assert_eq!(a.attempt["resolvedMode"], "persistent", "{brief}");
        assert!(a.attempt["effort"].is_null());
        f.h.finish(&a, Err(crate::codex::check_native(None).unwrap_err()))?;
        let b = f.claim("implementer")?;
        assert_eq!(b.attempt["resolvedMode"], "standard");
        assert!(b.attempt["effort"].is_string());
        let usable = json!({"authenticated":true,"supported":true,"available":[crate::codex::MODEL],"persistent":true});
        assert_eq!(f.h.wake_available(p.as_str().unwrap(), &usable)?, 1);
        let retry = f.claim("implementer")?;
        assert_eq!(retry.task["id"], a.task["id"]);
        assert_eq!(retry.task["worker"], a.task["worker"]);
        assert_eq!(retry.attempt["resolvedMode"], "persistent");
        assert!(retry.attempt["effort"].is_null());
    }
    Ok(())
}

#[test]
fn retained_worker_blocks_automatic_retry_and_reuses_files() -> Result<()> {
    let f = Lab::new()?;
    let first = f.claim("implementer")?;
    let work = f.h.worktree(&first)?;
    fs::write(work.path.join("rules.txt"), "retained partial")?;
    f.h.progress(&first, Progress::Usage(json!({"total_tokens":123})))?;
    f.h.finish(
        &first,
        Err(codex::provider_error("temporarily unavailable")),
    )?;
    f.h.write(|tx| {
        let task = tx.get("tasks", s(&first.task, "id"))?;
        assert_eq!(task["status"], "blocked");
        assert!(s(&task, "reason").contains("Automatic retry stopped"));
        assert_eq!(
            tx.get("attempts", s(&first.attempt, "id"))?["usage"]["total_tokens"],
            123
        );
        assert!(queue::claim(tx, 0)?.is_none());
        let mut run = tx.get("runs", s(&first.run, "id"))?;
        crate::plan::control(
            tx,
            &first.project,
            &mut run,
            Some(s(&first.task, "id")),
            "retry",
        )
    })?;
    let retry = f.claim("implementer")?;
    let retained = f.h.worktree(&retry)?;
    assert_eq!(retained.path, work.path);
    assert_eq!(
        fs::read_to_string(retained.path.join("rules.txt"))?,
        "retained partial"
    );
    let inventory = crate::scheduler::worker::resume_inventory(&retained)?;
    assert!(inventory.contains("rules.txt") && inventory.contains("16"));
    fs::write(retained.path.join("unexpected.txt"), "unowned")?;
    assert!(crate::scheduler::worker::resume_inventory(&retained).is_err());
    Ok(())
}

#[test]
fn cache_heavy_stop_retries_without_losing_checkout_or_resetting_usage() -> Result<()> {
    let f = Lab::new()?;
    let first = f.claim("implementer")?;
    let work = f.h.worktree(&first)?;
    fs::write(work.path.join("rules.txt"), "saved progress")?;
    let meter = json!({"total_tokens":326748,"input_tokens":309865,"cached_input_tokens":270190,"output_tokens":16883});
    f.h.progress(&first, Progress::Usage(meter.clone()))?;
    f.h.finish(
        &first,
        Err(anyhow::anyhow!(
            "Worker token budget reached (326748 of 300000, including cached input)."
        )),
    )?;
    f.h.write(|tx| {
        assert!(queue::claim(tx, 0)?.is_none());
        let mut run = tx.get("runs", s(&first.run, "id"))?;
        assert_eq!(run["status"], "blocked");
        crate::plan::control(
            tx,
            &first.project,
            &mut run,
            Some(s(&first.task, "id")),
            "retry",
        )
    })?;
    let second = f.claim("implementer")?;
    assert_eq!(f.h.worktree(&second)?.path, work.path);
    assert_eq!(
        fs::read_to_string(work.path.join("rules.txt"))?,
        "saved progress"
    );
    f.h.write(|tx| {
        assert_eq!(tx.get("attempts", s(&first.attempt, "id"))?["usage"], meter);
        assert!(
            budget::hold(
                tx,
                &json!({"workerTokens":300000}),
                &second.task,
                &second.run
            )?
            .is_some()
        );
        Ok(())
    })?;
    let more = json!({"total_tokens":970828,"input_tokens":947496,"output_tokens":23332,"cached_input_tokens":887006});
    f.h.progress(&second, Progress::Usage(more.clone()))?;
    f.h.write(|tx| {
        assert!(budget::hold(tx, &json!({}), &second.task, &second.run)?.is_none());
        assert!(
            budget::hold(
                tx,
                &json!({"workerTokens":1200000}),
                &second.task,
                &second.run
            )?
            .is_some()
        );
        assert!(
            budget::hold(tx, &json!({"runTokens":1200000}), &second.task, &second.run)?.is_some()
        );
        let mut unattended = second.run.clone();
        unattended["background"] = json!(true);
        assert!(budget::hold(tx, &json!({}), &second.task, &unattended)?.is_some());
        Ok(())
    })?;
    f.h.finish(
        &second,
        Err(anyhow::anyhow!(
            "Worker token budget reached (1297576 of 1200000 total tokens including cached input)."
        )),
    )?;
    f.h.write(|tx| {
        let mut run = tx.get("runs", s(&second.run, "id"))?;
        crate::plan::control(
            tx,
            &second.project,
            &mut run,
            Some(s(&second.task, "id")),
            "retry",
        )
    })?;
    let third = f.claim("implementer")?;
    assert_eq!(f.h.worktree(&third)?.path, work.path);
    assert_eq!(
        fs::read_to_string(work.path.join("rules.txt"))?,
        "saved progress"
    );
    f.h.progress(
        &third,
        Progress::Usage(json!({"total_tokens":4000000,"cached_input_tokens":0})),
    )?;
    f.h.write(|tx| {
        assert_eq!(tx.get("attempts", s(&second.attempt, "id"))?["usage"], more);
        assert!(budget::hold(tx, &json!({}), &third.task, &third.run)?.is_none());
        assert!(
            budget::hold(tx, &json!({"runTokens":5000000}), &third.task, &third.run)?.is_some()
        );
        Ok(())
    })
}

#[test]
fn eof_retry_recollects_retained_worker_locally() -> Result<()> {
    for already_corrected in [false, true] {
        let (f, p) = Lab::project()?;
        f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,"action":{"kind":"send","text":"Create generator.py","options":{"mode":"solo","access":"write","paths":["generator.py"]}}}))?)?;
        let first = f.claim("implementer")?;
        let mut work = f.h.worktree(&first)?;
        let file = work.path.join("generator.py");
        fs::write(&file, b"print(1)\n\n\n\n")?;
        let err = collect(&mut work).unwrap_err();
        assert!(
            integration::eof::diagnostic(&format!("{err:#}")).is_some(),
            "{err:#}"
        );
        f.h.finish(&first, Err(err))?;
        if already_corrected {
            fs::write(&file, b"print(1)\n")?;
            git(&work.path, &["add", "--", "generator.py"])?;
        }
        f.h.write(|tx| {
            let mut run = tx.get("runs", s(&first.run, "id"))?;
            crate::plan::control(
                tx,
                &first.project,
                &mut run,
                Some(s(&first.task, "id")),
                "retry",
            )
        })?;
        let retry = f.claim("implementer")?;
        assert!(retry.task["retryCollection"].is_object());
        assert_eq!(retry.attempt["model"], "local");
        let result = f.h.perform(&retry)?;
        assert_eq!(result["localCollection"], true);
        assert_eq!(fs::read(&file)?, b"print(1)\n");
        f.h.finish(&retry, Ok(result))?;
        let attempt =
            f.h.write(|tx| tx.get("attempts", s(&retry.attempt, "id")))?;
        assert!(
            attempt["thread"].is_null() && attempt["pid"].is_null() && attempt["usage"].is_null()
        );
        assert_eq!(f.claim("verification")?.task["role"], "verification");
    }
    Ok(())
}
