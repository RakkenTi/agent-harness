use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use agent_workspace::{
    Harness, Request,
    codex::{self, Execution},
};

fn req(p: &Value, rev: i64, a: Value) -> Request {
    serde_json::from_value(json!({"id":uuid::Uuid::new_v4(),"project":p,"chat":"creative","branch":"art","expected":rev,"action":a})).unwrap()
}
fn git(root: &Path, args: &[&str]) -> Result<()> {
    let out = Command::new("git")
        .args(["-c", "core.hooksPath=NUL"])
        .args(args)
        .current_dir(root)
        .output()?;
    ensure!(out.status.success(), "Git fixture setup failed.");
    Ok(())
}
fn fixture(root: &Path) -> Result<(Harness, Value)> {
    let repo = root.join("Creative fixture");
    fs::create_dir(&repo)?;
    git(&repo, &["init", "-b", "main"])?;
    fs::write(
        repo.join("approved.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" rx="4" fill="#117788"/></svg>"##,
    )?;
    git(&repo, &["config", "user.name", "Testing"])?;
    git(&repo, &["config", "user.email", "qa@example.invalid"])?;
    git(&repo, &["config", "core.autocrlf", "false"])?;
    fs::create_dir(repo.join("tests"))?;
    fs::write(
        repo.join("tests/test_assets.py"),
        include_str!("fixtures/creative.py"),
    )?;
    git(&repo, &["add", "approved.svg", "tests/test_assets.py"])?;
    git(
        &repo,
        &[
            "-c",
            "user.name=Testing",
            "-c",
            "user.email=qa@example.invalid",
            "commit",
            "-m",
            "Approved design",
        ],
    )?;
    let h = Harness::open(&root.join("profile"))?;
    let own = h.snapshot()?["projects"][0]["id"].clone();
    let p = h.apply(req(&own, 0, json!({"kind":"addProject","root":repo})))?["project"].clone();
    h.set_trust(p.as_str().unwrap(), 1, true)?;
    Ok((h, p))
}
fn assignments() -> Value {
    let work = [
        (
            "Create a new 3D model from scratch. Write crystal.obj with a single closed, tiny faceted crystal using OBJ vertices and consistently wound triangle faces, no material references or other files.",
            "crystal.obj",
        ),
        (
            "Generate original graphics through code. Write a small, original SVG with explicit width and height 64x64 of a comet from scratch, using just paths and a simple gradient, with no text or external references.",
            "comet.svg",
        ),
        (
            "Create an original nonmusical SFX from scratch. Use Python standard library to synthesize a single 80 ms decaying noise click and write only tap.wav, PCM 16-bit mono 22050 Hz. No melody or samples.",
            "tap.wav",
        ),
        (
            "Polish the already-good approved icon. Only change its fill from #117788 to #127788 in approved.svg. Keep every other attribute unchanged.",
            "approved.svg",
        ),
        (
            "Supporting code. Create one Python function clamp01(x) in helper.py that returns x clamped to [0,1].",
            "helper.py",
        ),
    ];
    json!({"kind":"send","text":"Work on your one assigned fixture output. Use no external sources. Follow the per-worker instructions, check the output locally and finish with one concise sentence. No additional files. The existing tests/test_assets.py covers the whole team. Only inspect the checks for your assignment.","options":{"mode":"swarm","count":5,"access":"write","assignments":work.into_iter().map(|(objective,path)|json!({"objective":objective,"paths":[path]})).collect::<Vec<_>>()}})
}
#[test]
fn mixed_modes_and_persistent_overrides_survive_retry_and_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (h, p) = fixture(dir.path())?;
    let mut options = assignments();
    options["options"]["assignments"][0]["objective"] =
        json!("Create a new 3D model from scratch and add unit tests");
    options["options"]["assignments"][1]["objective"] =
        json!("Draw an original graphic and then add regression tests");
    options["options"]["assignments"][4]["objective"] =
        json!("Write unit tests for the original graphics");
    let run = h.apply(req(&p, 0, options))?["run"].clone();
    let snap = h.snapshot()?;
    let tasks = snap["tasks"].as_array().unwrap();
    for (i, t) in tasks[..5].iter().enumerate() {
        assert_eq!(t["astra"], "auto");
        assert_eq!(
            t["resolvedMode"],
            if i < 3 { "persistent" } else { "standard" }
        );
        assert!(t["modeReason"].is_string());
    }
    for (i, mode) in [(1, "standard"), (4, "persistent")] {
        let key = &tasks[i]["id"];
        let r = h.apply(req(
            &p,
            1,
            json!({"kind":"setMode","task":key,"revision":1,"mode":mode}),
        ))?;
        assert!(r["operation"].is_string());
        for cmd in ["cancel", "retry"] {
            h.apply(req(
                &p,
                1,
                json!({"kind":"control","run":run,"task":key,"command":cmd}),
            ))?;
        }
    }
    assert!(h.apply(req(&p,1,json!({"kind":"configure","target":tasks[4]["id"],"version":0,"key":"effort","value":"high"}))).is_err());
    h.shutdown()?;
    drop(h);
    let h = Harness::open(&dir.path().join("profile"))?;
    let snap = h.snapshot()?;
    for (i, mode) in [(1, "standard"), (4, "persistent")] {
        assert_eq!(snap["tasks"][i]["astra"], mode);
        assert_eq!(snap["tasks"][i]["resolvedMode"], mode);
        assert_eq!(snap["tasks"][i]["status"], "queued");
    }
    assert!(Execution::Standard("persistent".into()).selector().is_err());
    assert_eq!(Execution::Persistent.selector()?, "persistent");
    assert!(!codex::supports_persistent(
        &json!({"slug":codex::MODEL,"supported_reasoning_levels":[{"effort":"max"}]})
    ));
    assert!(!codex::supports_persistent(
        &json!({"slug":"gpt-99","supported_reasoning_levels":[{"effort":"persistent"}]})
    ));
    Ok(())
}

#[test]
#[ignore = "real independent Codex Standard and native Persistent creative workers on local synthetic assets"]
fn mixed_creative_live() -> Result<()> {
    let cap = codex::capabilities();
    ensure!(
        cap["persistent"] == true,
        "This installation does not advertise native Persistent for Astra."
    );
    // The CLI receives ordinary prose. No worker, ownership or mode is set
    // by the harness test. Check the real proposal before starting any edits.
    let text = "Build a small art kit with five independent workers, one per file. Write only the five outputs. No external sources or extra files. Existing tests/test_assets.py covers the entire kit, check only the relevant part locally. Keep the plan short, retain the exact constraints in the individual objectives and use one observable check per file.
1. Model a new 3D crystal from scratch in crystal.obj. Use one closed faceted convex crystal of consistently wound OBJ triangles with positive indices. No material references.
2. Draw a new small comet graphic in the approved style in comet.svg. Create it from scratch using SVG paths and a simple gradient, with an original readable silhouette. Explicit width and height 64 by 64, no text or external references.
3. Create an original nonmusical SFX from scratch in tap.wav. Use Python standard library to synthesize one 80 ms decaying noise click, 1764 frames of PCM 16-bit mono at 22050 Hz. No samples, melody or clipping.
4. Polish the already-good approved icon in approved.svg. Only change #117788 to #127788 and leave every other byte untouched.
5. Add supporting Python code in helper.py, one function clamp01(x) returning x clamped to [0,1].";
    let (root, h, p, run, snap) = if let Ok(name) = std::env::var("AGENT_MIXED_PLAN") {
        // A stopped test can resume its still-queued, unmodified plan. Never
        // reuse an implementation attempt, a different request or a remote.
        let temp = std::env::temp_dir().canonicalize()?;
        ensure!(
            name.starts_with("agent-creative-")
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        );
        let root = temp.join(name).canonicalize()?;
        ensure!(root.parent() == Some(temp.as_path()));
        let repo = root.join("Creative fixture");
        let profile = root.join("profile");
        ensure!(repo.canonicalize()? == repo && profile.canonicalize()? == profile);
        ensure!(
            fs::read_to_string(repo.join("tests/test_assets.py"))?
                == include_str!("fixtures/creative.py")
        );
        for args in [&["remote"][..], &["status", "--porcelain"][..]] {
            ensure!(
                agent_workspace::integration::git(&repo, args)?
                    .trim()
                    .is_empty()
            );
        }
        let h = Harness::open(&profile)?;
        let state = h.snapshot()?;
        assert_eq!(state["runs"].as_array().unwrap().len(), 1);
        let r = &state["runs"][0];
        assert_eq!(r["status"], "queued");
        assert_eq!(r["objective"], text);
        assert_eq!(r["revision"], 1);
        assert!(r["options"]["assignments"].as_array().unwrap().is_empty());
        let p = r["project"].clone();
        let project = state["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == p)
            .context("No fixture project")?;
        ensure!(Path::new(project["root"].as_str().unwrap()).canonicalize()? == repo);
        let run = r["id"].clone();
        verify_routes(&run, &state)?;
        println!("Reopened the queued plan before its first implementation attempt.");
        (root, h, p, run, state)
    } else {
        let root = tempfile::Builder::new()
            .prefix("agent-creative-")
            .tempdir()?
            .keep();
        let (h, p) = fixture(&root)?;
        let (run, state) = planned_routes(&h, &p, text)?;
        (root, h, p, run, state)
    };
    println!("Fixture {}", root.display());
    let verification = snap["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["role"] == "verification")
        .context("Missing gate")?;
    h.apply(req(
        &p,
        1,
        json!({"kind":"control","task":verification["id"],"run":run,"command":"pause"}),
    ))?;
    let start = Instant::now();
    let mut status = String::new();
    loop {
        h.tick()?;
        let snap = h.snapshot()?;
        let jobs = [
            "crystal.obj",
            "comet.svg",
            "tap.wav",
            "approved.svg",
            "helper.py",
        ]
        .map(|name| {
            snap["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["role"] == "implementer" && v["paths"] == json!([name]))
                .expect("Missing owner")
        });
        for column in ["id", "worker"] {
            assert_eq!(
                jobs.iter()
                    .filter_map(|job| job[column].as_str())
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                5
            );
        }
        let latest = jobs
            .iter()
            .map(|v| format!("{} {}", v["resolvedMode"], v["status"]))
            .collect::<Vec<_>>()
            .join(" | ");
        if latest != status {
            println!("{latest}");
            status = latest;
            fs::write(
                root.join("evidence.json"),
                serde_json::to_vec_pretty(&snap)?,
            )?;
        }
        if jobs
            .iter()
            .all(|j| j["status"] == "completed" || j["status"] == "blocked")
        {
            for (i, j) in jobs.iter().enumerate() {
                let a = snap["attempts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["id"] == j["attempt"])
                    .context("Missing worker attempt")?;
                println!(
                    "Worker {}. Status {} PID {} actual {} {} token usage {} reason {}",
                    i + 1,
                    j["status"],
                    a["pid"],
                    a["runtimeModel"],
                    a["runtimeSelector"],
                    a["usage"],
                    j["reason"]
                );
            }
            for (i, j) in jobs.iter().enumerate() {
                ensure!(
                    j["status"] == "completed",
                    "Worker {} failed: {}",
                    i + 1,
                    j["reason"]
                );
                let a = snap["attempts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["id"] == j["attempt"])
                    .unwrap();
                println!(
                    "Measured worker {}",
                    json!({
                        "path":j["paths"][0],"assignment":j["objective"],"criteria":j["criteria"],
                        "worker":j["worker"],"attempt":a["id"],"pid":a["pid"],
                        "mode":j["resolvedMode"],"override":j["astra"],"effort":a["effort"],
                        "model":a["runtimeModel"],"selector":a["runtimeSelector"],
                        "sandbox":a["runtimeSandbox"],"thread":a["thread"],"turn":a["runtimeTurn"],
                        "usage":a["usage"]["total_tokens"]
                    })
                );
                assert_eq!(a["runtimeModel"], codex::MODEL);
                assert_eq!(j["attempts"], 1);
                assert_eq!(a["revision"], j["revision"]);
                println!(
                    "Accepted assignment {}. Revision {}. Worker {}. PID {}. Native thread {}. Mode {}. Usage {}.",
                    j["paths"],
                    j["revision"],
                    j["worker"],
                    a["pid"],
                    a["thread"],
                    a["runtimeSelector"],
                    a["usage"]["total_tokens"]
                );
                uuid::Uuid::parse_str(
                    a["runtimeTurn"]
                        .as_str()
                        .context("No verified runtime turn")?,
                )?;
                assert_eq!(a["runtimeSandbox"], "workspace-write");
                assert_eq!(
                    a["runtimeSelector"],
                    if i < 3 { "persistent" } else { "medium" }
                );
                if i < 3 {
                    assert!(a["effort"].is_null());
                }
                assert!(a["usage"]["total_tokens"].as_i64().is_some_and(|n| n > 0));
                let file =
                    Path::new(j["tree"].as_str().unwrap()).join(j["paths"][0].as_str().unwrap());
                let bytes = fs::read(&file)?;
                let text = String::from_utf8_lossy(&bytes);
                match i {
                    0 => assert!(
                        text.lines().filter(|l| l.starts_with("v ")).count() >= 4
                            && text.lines().filter(|l| l.starts_with("f ")).count() >= 4
                    ),
                    1 => assert!(text.contains("<svg") && text.contains("<path")),
                    2 => assert!(
                        bytes.starts_with(b"RIFF")
                            && bytes.get(8..12) == Some(b"WAVE")
                            && bytes.len() >= 3500
                    ),
                    3 => assert!(text.contains("#127788") && !text.contains("#117788")),
                    _ => assert!(text.contains("def clamp01")),
                }
            }
            for key in ["thread", "pid", "runtimeTurn"] {
                let unique = snap["attempts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|a| a["role"] == "implementer" && !a[key].is_null())
                    .map(|a| a[key].to_string())
                    .collect::<std::collections::HashSet<_>>();
                assert_eq!(unique.len(), 5);
            }
            assert!(snap["receipts"].as_array().unwrap().is_empty());
            break;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(720),
            "Fixture timed out"
        );
        std::thread::sleep(Duration::from_millis(350));
    }
    // Pause only at the assignment boundary. Continue the same run, evidence,
    // worker identities and proposals through review and actual Git transfer.
    h.apply(req(
        &p,
        1,
        json!({"kind":"control","task":verification["id"],"run":run,"command":"resume"}),
    ))?;
    let path = root.join("Creative fixture");
    let git_value = |args: &[&str]| agent_workspace::integration::git(&path, args);
    let original = git_value(&["rev-parse", "HEAD"])?;
    let mut progress = String::new();
    loop {
        h.tick()?;
        let state = h.snapshot()?;
        let tasks = state["tasks"].as_array().unwrap();
        let r = state["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == run)
            .context("Creative run missing.")?;
        let latest = tasks
            .iter()
            .map(|t| format!("{} {} {}", t["role"], t["status"], t["reason"]))
            .collect::<Vec<_>>()
            .join(" / ");
        if progress != latest {
            println!("Acceptance {latest}");
            fs::write(
                root.join("evidence.json"),
                serde_json::to_vec_pretty(&state)?,
            )?;
            progress = latest;
        }
        if r["status"] == "ready_to_test" {
            assert_eq!(r["technical"], "verified");
            assert_eq!(r["user"], "required");
            let list = state["evidence"].as_array().unwrap();
            for kind in [
                "runtime",
                "visual",
                "audio",
                "ownership",
                "diff",
                "workspace",
            ] {
                let proof = list
                    .iter()
                    .find(|v| {
                        v["kind"] == kind
                            && v["status"] == "passed"
                            && v["tree"] == r["testedTree"]
                            && v["revision"] == r["revision"]
                    })
                    .with_context(|| format!("Missing {kind} receipt."))?;
                assert_eq!(proof["accessible"], true);
                println!("{kind} {}", proof["observed"]);
                if matches!(kind, "visual" | "audio") {
                    let images = proof["assetProof"]["images"]
                        .as_array()
                        .context("Missing previews")?;
                    assert_eq!(images.len(), if kind == "visual" { 8 } else { 1 });
                    for (i, object) in images.iter().enumerate() {
                        let image = h.object(p.as_str().unwrap(), object.as_str().unwrap())?;
                        fs::copy(image, root.join(format!("{kind}-{i}.png")))?;
                    }
                }
            }
            let critic = tasks.iter().find(|v| v["role"] == "critic").unwrap();
            assert_eq!(critic["review"]["verdict"], "accept");
            assert_eq!(critic["review"]["images"], 9);
            let attempts = state["attempts"].as_array().unwrap();
            let reviewer = attempts
                .iter()
                .find(|v| v["id"] == critic["attempt"])
                .unwrap();
            assert_eq!(reviewer["runtimeSandbox"], "read-only");
            assert_eq!(reviewer["runtimeSelector"], "medium");
            println!(
                "Reviewed mixed kit {}",
                json!({"thread":reviewer["thread"],"turn":reviewer["runtimeTurn"],"pid":reviewer["pid"],"model":reviewer["runtimeModel"],"selector":reviewer["runtimeSelector"],"sandbox":reviewer["runtimeSandbox"],"usage":reviewer["usage"]["total_tokens"],"commit":r["commit"],"images":critic["review"]["images"],"user":r["user"]})
            );
            assert!(attempts.iter().filter(|a|a["role"]=="implementer").all(|a|a["thread"]!=reviewer["thread"]&&a["worker"]!=reviewer["worker"]));
            assert_eq!(git_value(&["rev-list", "--count", "HEAD"])?.trim(), "2");
            assert_eq!(git_value(&["rev-parse", "HEAD^"])?.trim(), original.trim());
            assert_eq!(
                git_value(&["rev-parse", "HEAD"])?.trim(),
                r["commit"].as_str().unwrap()
            );
            assert_eq!(
                git_value(&["rev-parse", "HEAD^{tree}"])?.trim(),
                r["testedTree"].as_str().unwrap()
            );
            let files = git_value(&["diff", "--name-only", "HEAD^", "HEAD"])?;
            assert_eq!(
                files.lines().collect::<Vec<_>>(),
                [
                    "approved.svg",
                    "comet.svg",
                    "crystal.obj",
                    "helper.py",
                    "tap.wav"
                ]
            );
            assert!(git_value(&["status", "--porcelain"])?.is_empty());
            assert_eq!(state["receipts"].as_array().unwrap().len(), 1);
            for name in files.lines() {
                let digest = agent_workspace::artifacts::digest(&path.join(name))?;
                assert_eq!(r["reviewedAssets"][name], digest);
            }
            println!(
                "Critic {} thread {} reviewed {} frames. Verified commit {}. {}",
                reviewer["pid"],
                reviewer["thread"],
                critic["review"]["images"],
                r["commit"],
                critic["review"]["observations"]
            );
            break;
        }
        if tasks.iter().any(|t| t["status"] == "blocked") {
            fs::write(
                root.join("evidence.json"),
                serde_json::to_vec_pretty(&state)?,
            )?;
            anyhow::bail!("Acceptance held. {progress}");
        }
        ensure!(
            start.elapsed() < Duration::from_secs(960),
            "Acceptance timed out."
        );
        std::thread::sleep(Duration::from_millis(350));
    }
    h.shutdown()?;
    Ok(())
}

#[test]
fn targeted_follow_up_reassesses_only_the_chosen_worker() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (h, p) = fixture(dir.path())?;
    let original = h.apply(req(&p, 0, assignments()))?["run"].clone();
    let initial = h.snapshot()?;
    let workers = initial["tasks"].as_array().unwrap();
    let target = &workers[0]["id"];
    let other = &workers[1]["id"];
    let check = |key: &Value, mode: &str, revision: i64| -> Result<()> {
        let snapshot = h.snapshot()?;
        let selected = snapshot["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| &x["id"] == key)
            .context("Worker disappeared")?;
        assert_eq!(selected["revision"], revision);
        assert_eq!(selected["resolvedMode"], mode, "{}", selected["modeReason"]);
        if mode == "persistent" {
            assert!(selected["effort"].is_null());
        }
        Ok(())
    };
    let steer = |expected: i64, text: &str| -> Result<()> {
        let receipt = h.apply(req(
            &p,
            expected,
            json!({"kind":"send","text":text,"options":{"access":"write","route":"steer","target":target}}),
        ))?;
        assert_eq!(receipt["run"], original);
        assert_eq!(receipt["route"], "steer");
        check(other, "persistent", 1)
    };
    check(target, "persistent", 1)?;
    // Supply the model the user is approving. A queued assignment alone
    // leaves no previous asset to adjust.
    let repo = dir.path().join("Creative fixture");
    fs::write(
        repo.join("crystal.obj"),
        "v 1 1 1\nv -1 -1 1\nv -1 1 -1\nv 1 -1 -1\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n",
    )?;
    git(&repo, &["add", "--", "crystal.obj"])?;
    git(&repo, &["commit", "-m", "Model available for review"])?;
    steer(1, "This looks good. Just adjust the angle a little.")?;
    check(target, "standard", 2)?;
    steer(2, "Another small tweak. Rotate it one more degree.")?;
    check(target, "standard", 3)?;
    steer(
        3,
        "Actually, rebuild it from scratch with a different silhouette.",
    )?;
    check(target, "persistent", 4)?;
    steer(
        4,
        "This is still an unfinished first draft. Just adjust the angle.",
    )?;
    check(target, "persistent", 5)?;
    h.apply(req(
        &p,
        5,
        json!({"kind":"setMode","task":target,"revision":5,"mode":"standard"}),
    ))?;
    check(target, "standard", 6)?;
    steer(5, "Start over and create a new 3D model.")?;
    check(target, "standard", 7)?;
    h.apply(req(
        &p,
        6,
        json!({"kind":"setMode","task":target,"revision":7,"mode":"auto"}),
    ))?;
    check(target, "persistent", 8)?;
    h.shutdown()?;
    drop(h);
    let h = Harness::open(&dir.path().join("profile"))?;
    let state = h.snapshot()?;
    let first = state["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| &x["id"] == target)
        .unwrap();
    assert_eq!(first["astra"], "auto");
    assert_eq!(first["resolvedMode"], "persistent");
    assert_ne!(first["worker"], workers[1]["worker"]);
    Ok(())
}

#[test]
#[ignore = "one real read-only planning turn, synthetic project, no implementation dispatch"]
fn natural_mixed_plan_live() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let (h, p) = fixture(folder.path())?;
    let text = "I need a small art kit. Use five independent workers, one for each separate file below. Create a new faceted 3D crystal from scratch in crystal.obj. Draw an original comet from scratch in comet.svg. Make a new short nonmusical noise click from scratch in tap.wav. My existing approved.svg icon already looks good. Only lighten its fill slightly. Add a supporting Python clamp01 function in helper.py. No other files. Keep the plan brief with one short check per file.";
    planned_routes(&h, &p, text)?;
    h.shutdown()?;
    Ok(())
}

fn planned_routes(h: &Harness, p: &Value, text: &str) -> Result<(Value, Value)> {
    let run = h.apply(req(
        p,
        0,
        json!({"kind":"send","text":text,"options":{"access":"write","mode":"swarm","count":5}}),
    ))?["run"]
        .clone();
    let initial = h.snapshot()?;
    let jobs = initial["tasks"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["role"], "planner");
    assert_eq!(jobs[0]["resolvedMode"], "standard");
    assert!(
        initial["runs"][0]["options"]["assignments"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    // One tick starts the sole planner. Never tick the resulting work graph.
    h.tick()?;
    let start = Instant::now();
    let state = loop {
        let s = h.snapshot()?;
        if s["tasks"][0]["status"] != "working" {
            break s;
        }
        if start.elapsed() > Duration::from_secs(155) {
            h.shutdown()?;
            anyhow::bail!("Planner timed out");
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    verify_routes(&run, &state)?;
    Ok((run, state))
}

fn verify_routes(run: &Value, state: &Value) -> Result<()> {
    assert_eq!(state["tasks"][0]["status"], "completed");
    let receipts = state["attempts"].as_array().unwrap();
    assert_eq!(receipts.len(), 1);
    let one = &receipts[0];
    assert_eq!(one["role"], "planner");
    assert_eq!(one["runtimeModel"], codex::MODEL);
    assert_eq!(one["runtimeSelector"], "medium");
    assert_eq!(one["runtimeSandbox"], "read-only");
    assert!(one["usage"]["total_tokens"].as_i64().is_some_and(|v| v > 0));
    let mut routes = std::collections::BTreeMap::new();
    for t in state["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["role"] == "implementer")
    {
        assert_eq!(&t["run"], run);
        assert_eq!(t["status"], "queued");
        assert_eq!(t["attempts"], 0);
        let files = t["paths"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        assert!(
            routes
                .insert(
                    files[0].as_str().unwrap(),
                    t["resolvedMode"].as_str().unwrap()
                )
                .is_none()
        );
    }
    println!(
        "Planner receipt {}",
        json!({"pid":one["pid"],"thread":one["thread"],"turn":one["runtimeTurn"],"model":one["runtimeModel"],"effort":one["runtimeSelector"],"sandbox":one["runtimeSandbox"],"usage":one["usage"],"routes":routes})
    );
    assert_eq!(
        routes,
        std::collections::BTreeMap::from([
            ("crystal.obj", "persistent"),
            ("comet.svg", "persistent"),
            ("tap.wav", "persistent"),
            ("approved.svg", "standard"),
            ("helper.py", "standard")
        ])
    );
    Ok(())
}
