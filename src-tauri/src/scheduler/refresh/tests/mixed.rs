//! Local mixed-project checks. Only authorship and the critic are fixtures.
use super::*;

fn submit(f: &Lab, p: &Value, options: Value) -> Result<()> {
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Change only the assigned files. No other edits.","options":options}}))?)?;
    Ok(())
}

fn contribute(f: &Lab, edits: &[(&str, &str)]) -> Result<Value> {
    let job = f.claim("implementer")?;
    finish_edits(f, &job, edits)
}

pub(super) fn finish_edits(f: &Lab, job: &Job, edits: &[(&str, &str)]) -> Result<Value> {
    let base = baseline(&f.repo)?;
    let mut copy = isolate(&f.repo, &f.trees, &id(), &base, &plan::paths(&job.task))?;
    for (file, body) in edits {
        fs::write(copy.path.join(file), body)?;
    }
    let patch = collect(&mut copy)?;
    f.h.write(|tx| {
        let mut r = tx.get("runs", s(&job.run, "id"))?;
        r["base"] = json!(base);
        tx.put("runs", &r)
    })?;
    f.h.finish(job, Ok(json!({"text":"Local fixture","patch":patch})))?;
    Ok(job.task["id"].clone())
}

pub(super) fn reviewed(f: &Lab, verify: Job, verified: Value) -> Result<Job> {
    let tree = verified["candidate"]["tree"].clone();
    ensure!(tree.is_string(), "No verified candidate.");
    f.h.finish(&verify, Ok(verified))?;
    let critic = f.claim("critic")?;
    let checks =
        f.h.write(|tx| Ok(tx.get("tasks", s(&verify.task, "id"))?["criteria"].clone()))?;
    let review = json!({"id":id(),"status":"current","worker":critic.task["worker"],"critic":critic.task["worker"],"task":critic.task["id"],"tree":tree,
        "revision":critic.run["revision"],"verdict":"accept","issues":[],"observations":"Fixture confirmed the intended outputs and runtime evidence.","checks":checks,
        "run":critic.run["id"],"project":critic.project["id"],"chat":critic.run["chat"]});
    f.h.write(|tx| tx.put("reviews", &review))?;
    f.h.finish(
        &critic,
        Ok(json!({"text":"Fixture confirmation","review":review})),
    )?;
    f.claim("coordinator")
}

const PY: &str = "import unittest, value\nfrom pathlib import Path\nclass Values(unittest.TestCase):\n    def test_value(self):\n        self.assertEqual(value.number,42)\n        self.assertFalse(Path('break-py.txt').exists())\n";
const JS: &str = "require('node:test')('value',()=>{const assert=require('node:assert/strict');assert.equal(require('./value.cjs'),42);assert.ok(!require('node:fs').existsSync('break-js.txt'))})\n";

fn mixed(edits: &[(&str, &str)], python: bool) -> Result<(Lab, Job)> {
    mixed_project(edits, python, false)
}

fn mixed_project(edits: &[(&str, &str)], python: bool, publish: bool) -> Result<(Lab, Job)> {
    let (f, p) = Lab::project()?;
    fs::write(f.repo.join("package.json"), "{}")?;
    fs::write(f.repo.join("value.py"), "number=42\n")?;
    fs::write(f.repo.join("value.cjs"), "module.exports=42\n")?;
    fs::write(f.repo.join("value.test.cjs"), JS)?;
    if python {
        fs::create_dir(f.repo.join("tests"))?;
        fs::write(f.repo.join("tests/test_value.py"), PY)?;
    }
    git(&f.repo, &["add", "."])?;
    git(
        &f.repo,
        &["commit", "-m", "Two independent application runtimes"],
    )?;
    if publish {
        remote(&f)?;
    }
    let paths = edits.iter().map(|(path, _)| *path).collect::<Vec<_>>();
    submit(
        &f,
        &p,
        json!({"mode":"solo","access":"write","paths":paths}),
    )?;
    contribute(&f, edits)?;
    let job = f.claim("verification")?;
    Ok((f, job))
}

#[test]
fn changed_runtime_is_required_even_when_an_unrelated_suite_passes() -> Result<()> {
    for (path, invalid, kind, other) in [
        ("value.py", "number=19\n", "runtime-python", "runtime-node"),
        (
            "value.cjs",
            "module.exports=19\n",
            "runtime-node",
            "runtime-python",
        ),
    ] {
        let (f, job) = mixed(&[(path, invalid)], true)?;
        let outcome = f.h.verify_candidate(&job);
        assert!(
            outcome.as_ref().is_err() || outcome.as_ref().unwrap()["candidate"].is_null(),
            "Unrelated suite accepted {path}"
        );
        let snap = f.h.snapshot()?;
        let records = snap["evidence"].as_array().unwrap();
        assert!(
            records.iter().any(|e| e["kind"] == kind
                && e["status"] != "passed"
                && s(e, "observed").contains("AssertionError")),
            "{kind} did not run"
        );
        assert!(!records.iter().any(|e| e["kind"] == other));
        assert_ne!(snap["runs"][0]["technical"], "verified");
    }
    Ok(())
}

#[test]
fn mixed_candidate_and_combination_require_both_runtimes() -> Result<()> {
    for (file, status) in [
        ("break-py.txt", false),
        ("break-js.txt", false),
        ("unrelated.txt", true),
    ] {
        let (f, verify) = mixed(
            &[
                ("value.py", "number=6*7\n"),
                ("value.cjs", "module.exports=6*7\n"),
            ],
            true,
        )?;
        let result = f.h.verify_candidate(&verify)?;
        let coordinator = reviewed(&f, verify, result)?;
        let prior = baseline(&f.repo)?.sha;
        let snap = f.h.snapshot()?;
        for key in ["runtime-python", "runtime-node"] {
            assert!(
                snap["evidence"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["kind"] == key
                        && e["status"] == "passed"
                        && s(e, "observed").contains("1 passed"))
            );
        }
        fs::write(f.repo.join(file), "user input")?;
        let result = f.h.accept(&coordinator);
        assert_eq!(result.is_ok(), status, "{file} {result:?}");
        assert_eq!(fs::read_to_string(f.repo.join(file))?, "user input");
        assert_eq!(baseline(&f.repo)?.sha != prior, status);
        if status {
            let snap = f.h.snapshot()?;
            assert!(snap["evidence"].as_array().unwrap().iter().any(|r| {
                r["kind"] == "workspace"
                    && ["runtime-node", "runtime-python"]
                        .iter()
                        .all(|key| s(r, "observed").contains(key))
            }));
        } else {
            assert!(format!("{:#}", result.unwrap_err()).contains("Combined"));
        }
    }
    Ok(())
}

#[test]
fn missing_python_and_build_inputs_cannot_use_the_passing_node_suite() -> Result<()> {
    for (file, body, kind) in [
        ("value.py", "number=0\n", "runtime-python"),
        (
            "requirements.txt",
            "unavailable-library==0.0.0\n",
            "dependencies-python",
        ),
        ("CMakeLists.txt", "this_is_not_a_command(\n", "build-cmake"),
    ] {
        let (f, job) = mixed(&[(file, body)], false)?;
        let result = f.h.verify_candidate(&job);
        assert!(result.is_err(), "Unexpected verification of {file}");
        let snap = f.h.snapshot()?;
        assert!(
            snap["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["kind"] == kind && v["status"] == "missing"),
            "Missing hold for {file}"
        );
    }
    Ok(())
}

fn restrict(f: &Lab, p: &Value, task: &Value, denied: &str, chat: &str) -> Result<()> {
    f.h.apply(serde_json::from_value(
        json!({"id":id(),"project":p,"chat":chat,"branch":"primary","expected":1,
        "action":{"kind":"configure","target":task,"key":"denied","value":[denied],"version":0}}),
    )?)?;
    Ok(())
}

pub(super) fn remote(f: &Lab) -> Result<()> {
    let remote = f._dir.path().join("private.git");
    git(&f.repo, &["init", "--bare", remote.to_str().unwrap()])?;
    git(
        &f.repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    )?;
    git(&f.repo, &["push", "-u", "origin", "main"])?;
    Ok(())
}

fn paired(denial: &str) -> Result<(Lab, String, Value, Value)> {
    let (f, p) = Lab::project()?;
    remote(&f)?;
    let base = baseline(&f.repo)?.sha;
    submit(
        &f,
        &p,
        json!({"mode":"swarm","count":2,"access":"write","assignments":[
            {"objective":"Create one note","paths":["first.md"]},
            {"objective":"Create another note","paths":["second.md"]}
        ]}),
    )?;
    let first = contribute(&f, &[("first.md", "first contribution\n")])?;
    if !denial.is_empty() {
        restrict(&f, &p, &first, denial, "fixture")?;
    }
    contribute(&f, &[("second.md", "second contribution\n")])?;
    Ok((f, base, p, first))
}

fn accept_pair(f: &Lab) -> Result<()> {
    let verify = f.claim("verification")?;
    let output = f.h.verify_candidate(&verify)?;
    let coordinator = reviewed(f, verify, output)?;
    let result = f.h.accept(&coordinator);
    let outcome = result
        .as_ref()
        .map(|_| ())
        .map_err(|e| anyhow::anyhow!("{e:#}"));
    f.h.finish(&coordinator, result)?;
    outcome
}

pub(super) fn tip(f: &Lab) -> Result<String> {
    integration::remote_tip(&f.repo, &integration::destination(&f.repo)?)
}

pub(super) fn reopen(mut f: Lab) -> Result<Lab> {
    let home = f.h.profile().to_path_buf();
    drop(f.h);
    f.h = Harness::open(&home)?;
    Ok(f)
}

#[test]
fn contributor_denial_applies_to_integration_and_push_across_restart() -> Result<()> {
    for denied in ["integrate", "push", ""] {
        let (f, base, _, first) = paired(denied)?;
        let outcome = accept_pair(&f);
        if denied == "integrate" {
            assert!(format!("{:#}", outcome.unwrap_err()).contains("Integrate"));
            assert_eq!(baseline(&f.repo)?.sha, base);
            assert!(!f.repo.join("first.md").exists() && !f.repo.join("second.md").exists());
        } else {
            outcome?;
            assert_ne!(baseline(&f.repo)?.sha, base);
            assert!(f.repo.join("first.md").exists() && f.repo.join("second.md").exists());
        }
        let wanted = if denied.is_empty() {
            baseline(&f.repo)?.sha
        } else {
            base
        };
        assert_eq!(tip(&f)?, wanted);
        // Exercise a pending delivery from a previous authorization. A saved
        // flag on a queued transfer cannot override current contributor policy.
        let pending = if denied == "push" {
            Some(f.h.write(|tx| {
                let mut effect = tx
                    .list("effects")?
                    .into_iter()
                    .find(|v| v["kind"] == "push")
                    .context("Missing delivery")?;
                assert_eq!(effect["status"], "local");
                assert_eq!(effect["allowed"], false);
                effect["allowed"] = json!(true);
                effect["status"] = json!("hold");
                effect["checkAt"] = json!(0);
                tx.put("effects", &effect)?;
                Ok(s(&effect, "id").to_owned())
            })?)
        } else {
            None
        };
        let f = reopen(f)?;
        if !denied.is_empty() {
            f.h.write(|tx| {
                let t = tx.get("tasks", first.as_str().unwrap())?;
                assert_eq!(t["denied"], json!([denied]));
                if denied == "integrate" {
                    let task = plan::for_run(tx, &tx.get("runs", s(&t, "run"))?)?
                        .into_iter()
                        .find(|v| v["role"] == "coordinator")
                        .unwrap();
                    let mut run = tx.get("runs", s(&t, "run"))?;
                    let project = tx.get("projects", s(&run, "project"))?;
                    plan::control(tx, &project, &mut run, Some(s(&task, "id")), "retry")?;
                }
                Ok(())
            })?;
            if denied == "integrate" {
                let next = f.claim("coordinator")?;
                assert!(f.h.accept(&next).is_err());
                assert_eq!(baseline(&f.repo)?.sha, wanted);
            }
        }
        f.h.retry_pushes(now() + 600_000)?;
        if let Some(key) = pending {
            f.h.write(|tx| {
                let e = tx.get("effects", &key)?;
                assert_eq!(e["status"], "blocked");
                assert!(s(&e, "reason").contains("Push"));
                assert!(tx.find("receipts", &key)?.is_none());
                Ok(())
            })?;
        }
        assert_eq!(tip(&f)?, wanted);
    }
    Ok(())
}

#[test]
fn a_newer_delivery_cannot_include_a_restricted_earlier_contribution() -> Result<()> {
    let (f, base, p, _) = paired("push")?;
    accept_pair(&f)?;
    assert_eq!(tip(&f)?, base);
    let f = reopen(f)?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"later","branch":"later","expected":0,
        "action":{"kind":"send","text":"Create only later.md.","options":{"mode":"solo","access":"write","paths":["later.md"]}}}))?)?;
    contribute(&f, &[("later.md", "another job\n")])?;
    accept_pair(&f)?;
    assert!(f.repo.join("later.md").is_file());
    f.h.retry_pushes(now() + 600_000)?;
    assert_eq!(
        tip(&f)?,
        base,
        "The earlier contribution was transferred through a later branch tip"
    );
    Ok(())
}

const SHARED: [(&str, &str, &str, &str); 2] = [
    (
        "value.cjs",
        "module.exports=6*7\n",
        "break-py.txt",
        "runtime-python",
    ),
    ("value.py", "number=6*7\n", "break-js.txt", "runtime-node"),
];

#[test]
fn shared_candidate_input_requires_the_other_runtime() -> Result<()> {
    for (code, edit, marker, other) in SHARED {
        let (f, verify) = mixed(&[(code, edit), (marker, "shared input\n")], true)?;
        let outcome = f.h.verify_candidate(&verify);
        assert!(
            !matches!(outcome, Ok(ref output) if !output["candidate"].is_null()),
            "{code} masked {other}"
        );
        let snap = f.h.snapshot()?;
        assert!(
            snap["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == other
                    && e["status"] != "passed"
                    && s(e, "observed").contains("AssertionError")),
            "{other} did not detect the shared input"
        );
        assert_ne!(snap["runs"][0]["technical"], "verified");
    }
    Ok(())
}

#[test]
fn shared_user_input_rechecks_the_other_runtime_before_delivery() -> Result<()> {
    for (code, edit, marker, other) in SHARED {
        let (f, verify) = mixed_project(&[(code, edit)], true, true)?;
        let checked = f.h.verify_candidate(&verify)?;
        let coordinator = reviewed(&f, verify, checked)?;
        let original = fs::read(f.repo.join(code))?;
        let before = baseline(&f.repo)?.sha;
        assert_eq!(tip(&f)?, before);
        if other == "runtime-node" {
            fs::write(f.repo.join(marker), "staged bytes\n")?;
            git(&f.repo, &["add", marker])?;
        }
        fs::write(f.repo.join(marker), "user work in progress\r\n")?;
        let index = git(&f.repo, &["write-tree"])?;
        let status = git(&f.repo, &["status", "--porcelain"])?;
        let result = f.h.accept(&coordinator);
        assert!(
            result.is_err(),
            "{code} masked {other} in the combined tree"
        );
        assert!(format!("{:#}", result.unwrap_err()).contains("Combined"));
        assert_eq!(baseline(&f.repo)?.sha, before);
        assert_eq!(tip(&f)?, before);
        assert_eq!(git(&f.repo, &["write-tree"])?, index);
        assert_eq!(git(&f.repo, &["status", "--porcelain"])?, status);
        assert_eq!(fs::read(f.repo.join(marker))?, b"user work in progress\r\n");
        assert_eq!(fs::read(f.repo.join(code))?, original);
    }
    Ok(())
}

#[test]
fn canvas_art_requires_persistent_and_visual_evidence_across_retry() -> Result<()> {
    canvas_dispatch("Draw an original dragon from scratch using HTML Canvas paths.")
}

const CANVAS: &str =
    "Create a new dragon entirely with HTML Canvas paths, starting from a blank canvas.";

#[test]
fn blank_canvas_art_requires_persistent_and_visual_evidence_across_retry() -> Result<()> {
    canvas_dispatch(CANVAS)
}

const PORTRAIT: &str = "Without using Pillow draw a new portrait from scratch in Python.";
const PILLOW: &str = "Create an original dragon image from scratch using Python and Pillow. Generate every pixel procedurally.";
const SPRITE: &str = "Create a new dragon sprite from scratch entirely in JavaScript";
const MAINTAIN: &str =
    "Maintain the existing Pillow image loader. Fix path cache invalidation only.";

#[test]
fn pillow_original_and_javascript_sprite_keep_visual_holds_on_retry() -> Result<()> {
    for objective in [PILLOW, SPRITE] {
        canvas_dispatch(objective)?;
    }
    Ok(())
}

fn must_stay_local_without(f: &Lab, verify: Job, base: &str, missing: &[&str]) -> Result<()> {
    let outcome = f.h.verify_candidate(&verify);
    assert!(outcome.is_err(), "Missing checks accepted: {outcome:?}");
    let task = f.h.write(|tx| tx.get("tasks", s(&verify.task, "id")))?;
    let rows = f.h.write(|tx| tx.list("evidence"))?;
    let candidate: Candidate = serde_json::from_value(task["candidate"].clone())?;
    let from_plan = crate::verification::requirements(&verify.run, &candidate);
    for check in missing {
        assert!(
            task["criteria"].as_array().unwrap().contains(&json!(check)),
            "{}",
            task["criteria"]
        );
        assert!(from_plan.iter().any(|kind| kind == check), "{from_plan:?}");
        assert!(
            rows.iter()
                .any(|e| e["kind"] == *check
                    && (e["status"] == "missing" || e["status"] == "failed")),
            "{check}: {outcome:?}"
        );
    }
    assert_ne!(f.h.snapshot()?["runs"][0]["technical"], "verified");
    // Even an affirmative fixture critic cannot supply missing observations.
    let coordinator = reviewed(
        f,
        verify,
        json!({"text":"Fixture claim only","candidate":candidate}),
    )?;
    assert!(f.h.accept(&coordinator).is_err());
    assert!(
        f.h.write(|tx| tx.list("receipts"))?
            .iter()
            .all(|r| r["kind"] != "integration" && r["kind"] != "push")
    );
    assert_eq!(baseline(&f.repo)?.sha, base);
    assert_eq!(tip(f)?, base);
    Ok(())
}

#[test]
fn run_wide_verification_survives_a_documentation_replacement_and_restart() -> Result<()> {
    let (f, p) = Lab::project()?;
    fs::write(
        f.repo.join("project.godot"),
        "config_version=5\n[application]\nconfig/name=\"Isolated test\"\n",
    )?;
    git(&f.repo, &["add", "."])?;
    git(&f.repo, &["commit", "-m", "No game capture configured"])?;
    remote(&f)?;
    let base = baseline(&f.repo)?;
    let text = "Update the calculation and documentation. Verify multiplayer and frame timing across all changes.";
    let options = json!({"access":"write","mode":"swarm","count":2,"assignments":[
        {"objective":"Update combat calculations.","paths":["calculation.gd"]},
        {"objective":"Write the example documentation.","paths":["examples.md","example_test.gd"]}]});
    f.h.apply(serde_json::from_value(
        json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":text,"options":options}}),
    )?)?;
    let start = f.h.snapshot()?;
    let target = &start["tasks"][1];
    let change = "Instead, only add tests for the existing documentation examples.";
    let response=f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":1,
        "action":{"kind":"send","text":change,"options":{"access":"write","route":"steer","target":target["id"]}}}))?)?;
    assert_eq!(response["route"], "steer");
    let f = reopen(f)?;
    let peer = f.claim("implementer")?;
    assert_eq!(peer.task["revision"], 1);
    assert_eq!(peer.task["id"], start["tasks"][0]["id"]);
    assert_eq!(peer.run["runChecks"], start["runs"][0]["runChecks"]);
    assert!(
        peer.run["runChecks"]["game"]
            .as_array()
            .unwrap()
            .contains(&json!("performance"))
    );
    finish_edits(
        &f,
        &peer,
        &[("calculation.gd", "extends RefCounted\nconst DAMAGE = 10\n")],
    )?;
    let doc = f.claim("implementer")?;
    assert_eq!(doc.task["objective"], change);
    finish_edits(
        &f,
        &doc,
        &[(
            "example_test.gd",
            "extends RefCounted\nfunc test_example():\n    assert(5 + 5 == 10)\n",
        )],
    )?;
    let verify = f.claim("verification")?;
    must_stay_local_without(&f, verify, &base.sha, &["multiplayer", "performance"])?;
    assert!(!f.repo.join("calculation.gd").exists());
    Ok(())
}

#[test]
fn looping_gif_waits_for_native_capacity_and_cannot_ship_as_only_code() -> Result<()> {
    let brief = "Create an original looping GIF from scratch using Python";
    media_dispatch(brief, "generator.py", "playable animation export")?;
    for (objective, mode, outputs) in [
        (brief, "auto", json!([])),
        (
            "Create an original metronome cycle from scratch.",
            "standard",
            json!(["motion"]),
        ),
    ] {
        let (f, p) = Lab::project()?;
        fs::create_dir(f.repo.join("tests"))?;
        fs::write(
            f.repo.join("tests/test_generator.py"),
            "import unittest, generator\nclass Generator(unittest.TestCase):\n    def test_cycle(self):\n        self.assertEqual(generator.frames(),[0,1,2,1])\n",
        )?;
        git(&f.repo, &["add", "."])?;
        git(&f.repo, &["commit", "-m", "Frame sequence check"])?;
        remote(&f)?;
        let base = baseline(&f.repo)?;
        submit(
            &f,
            &p,
            json!({"mode":"swarm","count":2,"access":"write","workerModes":{"1":mode},"assignments":[
            {"objective":objective,"outputs":outputs,"paths":["generator.py"]},
            {"objective":"Add the example constant.","paths":["example.py"]}]}),
        )?;
        let f = reopen(f)?;
        let worker = f.claim("implementer")?;
        assert_eq!(worker.task["outputChecks"], json!(["visual", "motion"]));
        let work = isolate(&f.repo, &f.trees, &id(), &base, &plan::paths(&worker.task))?;
        let turn = f.h.turn(&worker, Some(&work), true)?;
        assert_eq!(turn.mode.selector()? == "persistent", mode == "auto");
        assert_eq!(worker.attempt["effort"].is_null(), mode == "auto");
        assert!(turn.text.contains("playable animation export"));
        finish_edits(
            &f,
            &worker,
            &[("generator.py", "def frames():\n    return [0,1,2,1]\n")],
        )?;
        contribute(&f, &[("example.py", "LENGTH = 4\n")])?;
        let verify = f.claim("verification")?;
        must_stay_local_without(&f, verify, &base.sha, &["motion", "motion-export"])?;
        let rows = f.h.write(|tx| tx.list("evidence"))?;
        assert!(
            rows.iter()
                .any(|e| e["kind"] == "runtime-python" && e["status"] == "passed")
        );
        assert!(
            rows.iter()
                .any(|e| e["kind"] == "motion" && s(e, "observed").contains("active scene"))
        );
        assert!(!f.repo.join("generator.py").exists());
    }
    Ok(())
}

#[test]
fn real_parent_and_remote_keep_unassigned_content_despite_local_replacement() -> Result<()> {
    let (f, p) = Lab::project()?;
    fs::write(f.repo.join("value.py"), "number=10\n")?;
    fs::create_dir(f.repo.join("tests"))?;
    fs::write(f.repo.join("tests/test_value.py"), PY)?;
    git(&f.repo, &["add", "."])?;
    git(&f.repo, &["commit", "-m", "Main project"])?;
    remote(&f)?;
    let parent = baseline(&f.repo)?.sha;
    let original = fs::read(f.repo.join("rules.txt"))?;
    git(&f.repo, &["switch", "-c", "alternate"])?;
    fs::write(f.repo.join("rules.txt"), "Unrelated branch content\n")?;
    commit(&f.repo, "rules.txt")?;
    let other = baseline(&f.repo)?.sha;
    git(&f.repo, &["switch", "main"])?;
    git(&f.repo, &["replace", &parent, &other])?;
    assert_eq!(
        git(&f.repo, &["rev-parse", &format!("refs/replace/{parent}")])?.trim(),
        other
    );
    submit(
        &f,
        &p,
        json!({"mode":"solo","access":"write","paths":["value.py"]}),
    )?;
    let worker = f.claim("implementer")?;
    let base = baseline(&f.repo)?;
    assert_eq!(base.sha, parent);
    let work = isolate(&f.repo, &f.trees, &id(), &base, &plan::paths(&worker.task))?;
    assert_eq!(fs::read(work.path.join("rules.txt"))?, original);
    finish_edits(&f, &worker, &[("value.py", "number=42\n")])?;
    let verify = f.claim("verification")?;
    let checked = f.h.verify_candidate(&verify)?;
    let candidate: Candidate = serde_json::from_value(checked["candidate"].clone())?;
    assert_eq!(candidate.touched, ["value.py"]);
    // Even mutually consistent inventory claims cannot add a path not present
    // in the real delta. The immutable parent and tree decide independently.
    let mut mismatch = candidate.clone();
    mismatch.touched.push("rules.txt".into());
    mismatch.patches[0].touched.push("rules.txt".into());
    let err = integration::validate(&mismatch, &mismatch.tree).unwrap_err();
    assert!(err.to_string().contains("parent-to-tree"), "{err}");
    assert_eq!(fs::read(candidate.path.join("rules.txt"))?, original);
    let coordinator = reviewed(&f, verify, checked)?;
    let result = f.h.accept(&coordinator)?;
    f.h.finish(&coordinator, Ok(result))?;
    let current = baseline(&f.repo)?.sha;
    assert_ne!(current, parent);
    assert_eq!(tip(&f)?, current);
    for repo in [f.repo.clone(), f._dir.path().join("private.git")] {
        assert_eq!(
            git(
                &repo,
                &["--no-replace-objects", "rev-parse", &format!("{current}^")]
            )?
            .trim(),
            parent
        );
        assert_eq!(
            git(
                &repo,
                &[
                    "--no-replace-objects",
                    "diff-tree",
                    "-r",
                    "--no-commit-id",
                    "--name-only",
                    "--no-renames",
                    &parent,
                    &current
                ]
            )?
            .trim(),
            "value.py"
        );
        assert_eq!(
            git(
                &repo,
                &[
                    "--no-replace-objects",
                    "show",
                    &format!("{current}:rules.txt")
                ]
            )?
            .as_bytes(),
            original
        );
    }
    assert_eq!(fs::read(f.repo.join("rules.txt"))?, original);
    assert_eq!(
        git(&f.repo, &["rev-parse", &format!("refs/replace/{parent}")])?.trim(),
        other
    );
    Ok(())
}

#[test]
fn named_tool_assignment_and_targeted_correction_survive_restart() -> Result<()> {
    media_dispatch(PORTRAIT, "portrait.py", "renderable export")
}

const SWORD: &str = "Create a new 3D sword from scratch in Python.";
const SYNTH: &str = "Synthesize a thunderclap from scratch in Python.";

#[test]
fn dimensional_and_synthesized_assignments_keep_native_retry_across_restart() -> Result<()> {
    media_dispatch(SWORD, "sword.py", "renderable export")?;
    media_dispatch(SYNTH, "thunder.py", "playable audio file")
}

fn media_dispatch(objective: &str, code: &str, instruction: &str) -> Result<()> {
    for corrected in [false, true] {
        let (f, p) = Lab::project()?;
        fs::write(f.repo.join("existing.svg"), "<svg><path/></svg>\n")?;
        commit(&f.repo, "existing.svg")?;
        let brief = if corrected {
            "Implement the assigned function."
        } else {
            objective
        };
        submit(
            &f,
            &p,
            json!({"mode":"swarm","access":"write","count":2,"assignments":[
                {"objective":brief,"paths":[code]},
                {"objective":"Make a small adjustment to the approved icon.","paths":["existing.svg"]}
            ]}),
        )?;
        let before = f.h.snapshot()?;
        let task = &before["tasks"][0];
        if corrected {
            assert_eq!(task["resolvedMode"], "standard");
            let response=f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":1,
                "action":{"kind":"send","text":objective,"options":{"access":"write","route":"steer","target":task["id"]}}}))?)?;
            assert_eq!(response["route"], "steer");
        }
        let job = f.claim("implementer")?;
        assert_eq!(job.task["id"], task["id"]);
        assert_eq!(job.attempt["resolvedMode"], "persistent");
        assert!(job.attempt["effort"].is_null());
        f.h.finish(&job, Err(crate::codex::check_native(None).unwrap_err()))?;
        let sibling = f.claim("implementer")?;
        assert_eq!(sibling.attempt["resolvedMode"], "standard");
        finish_edits(&f, &sibling, &[("existing.svg", "<svg/>\n")])?;
        let f = reopen(f)?;
        let mut capacity = json!({"authenticated":true,"supported":true,"available":[crate::codex::MODEL],"persistent":false});
        assert_eq!(f.h.wake_available(p.as_str().unwrap(), &capacity)?, 0);
        capacity["persistent"] = json!(true);
        assert_eq!(f.h.wake_available(p.as_str().unwrap(), &capacity)?, 1);
        let retry = f.claim("implementer")?;
        assert_eq!(retry.task["worker"], task["worker"]);
        assert_eq!(retry.task["id"], task["id"]);
        assert!(retry.attempt["effort"].is_null());
        let tree = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &plan::paths(&retry.task),
        )?;
        let turn = f.h.turn(&retry, Some(&tree), true)?;
        assert_eq!(turn.mode.selector()?, "persistent");
        assert!(turn.text.contains(objective) && turn.text.contains(instruction));
    }
    Ok(())
}

#[test]
fn tests_only_replacement_survives_restart_and_integrates_without_an_export() -> Result<()> {
    let (f, p) = Lab::project()?;
    fs::write(f.repo.join("portrait.py"), "width = 32\n")?;
    fs::create_dir(f.repo.join("tests"))?;
    fs::write(f.repo.join("tests/test_portrait.py"), "# Existing tests\n")?;
    git(&f.repo, &["add", "."])?;
    git(&f.repo, &["commit", "-m", "Existing portrait source"])?;
    remote(&f)?;
    let base = baseline(&f.repo)?;
    let sibling = "Add the shared width constant.";
    let change = "Instead, only add tests for the existing portrait.";
    let latest = "Also check the expected width is positive.";
    let prior = "Also add a pale green background.";
    submit(
        &f,
        &p,
        json!({"mode":"swarm","count":2,"access":"write","assignments":[
            {"objective":PORTRAIT,"specialty":"Illustration","paths":["portrait.py","portrait.png","tests/test_portrait.py"],"checks":["visual"]},
            {"objective":sibling,"paths":["width.py"]}
        ]}),
    )?;
    let before = f.h.snapshot()?;
    let target = &before["tasks"][0];
    assert_eq!(target["resolvedMode"], "persistent");
    for (revision, text, mode) in [
        (1, prior, "persistent"),
        (2, change, "standard"),
        (3, latest, "standard"),
    ] {
        let result=f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":revision,
            "action":{"kind":"send","text":text,"options":{"access":"write","route":"steer","target":target["id"]}}}))?)?;
        assert_eq!(result["route"], "steer");
        let current = f.h.write(|tx| tx.get("tasks", s(target, "id")))?;
        assert_eq!(
            current["resolvedMode"], mode,
            "{text} {}",
            current["modeReason"]
        );
        if revision == 1 {
            assert_eq!(current["objective"], PORTRAIT);
            assert!(
                current["criteria"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("visual"))
            );
        }
    }
    let f = reopen(f)?;
    let job = f.claim("implementer")?;
    assert_eq!(job.task["id"], target["id"]);
    assert_eq!(job.task["initialAssignment"]["objective"], PORTRAIT);
    assert_eq!(job.run["options"]["assignments"][0]["objective"], PORTRAIT);
    assert_eq!(job.run["corrections"][0]["text"], prior);
    assert_eq!(job.task["assignmentSince"], 3);
    assert_eq!(job.task["objective"], change);
    assert_eq!(job.task["criteria"], json!([change, latest]));
    assert_eq!(job.task["paths"], target["paths"]);
    assert_eq!(job.task["astra"], "auto");
    assert_eq!(job.attempt["resolvedMode"], "standard");
    let copy = isolate(&f.repo, &f.trees, &id(), &base, &plan::paths(&job.task))?;
    let turn = f.h.turn(&job, Some(&copy), true)?;
    assert_ne!(turn.mode.selector()?, "persistent");
    assert!(turn.text.contains(change) && turn.text.contains(latest));
    assert!(
        !turn.text.contains("renderable export")
            && !turn.text.contains(PORTRAIT)
            && !turn.text.contains(prior),
        "{}",
        turn.text
    );
    let tests = "import portrait, unittest\nclass Portrait(unittest.TestCase):\n    def test_width(self):\n        self.assertEqual(portrait.width,32)\n        self.assertGreater(portrait.width,0)\n";
    finish_edits(&f, &job, &[("tests/test_portrait.py", tests)])?;
    let other = f.claim("implementer")?;
    assert_eq!(other.task["revision"], 1);
    assert_eq!(other.task["objective"], sibling);
    assert_eq!(other.task["id"], before["tasks"][1]["id"]);
    finish_edits(&f, &other, &[("width.py", "WIDTH = 32\n")])?;
    let verify = f.claim("verification")?;
    let checked = f.h.verify_candidate(&verify)?;
    let candidate: Candidate = serde_json::from_value(checked["candidate"].clone())?;
    let required = crate::verification::requirements(&verify.run, &candidate);
    assert!(
        required.iter().any(|v| v == "runtime-python"),
        "{required:?}"
    );
    assert!(!required.iter().any(|v| v.starts_with("visual")));
    let coordinator = reviewed(&f, verify, checked)?;
    let result = f.h.accept(&coordinator)?;
    f.h.finish(&coordinator, Ok(result))?;
    let new = baseline(&f.repo)?.sha;
    assert_ne!(new, base.sha);
    assert_eq!(tip(&f)?, new);
    assert_eq!(
        fs::read_to_string(f.repo.join("tests/test_portrait.py"))?,
        tests
    );
    assert_eq!(
        fs::read_to_string(f.repo.join("portrait.py"))?,
        "width = 32\n"
    );
    assert!(!f.repo.join("portrait.png").exists());
    Ok(())
}

#[test]
fn manual_modes_override_image_creation_and_pillow_maintenance() -> Result<()> {
    let (f, p) = Lab::project()?;
    submit(
        &f,
        &p,
        json!({"mode":"swarm","access":"write","count":2,"workerModes":{"1":"standard","2":"persistent"},"assignments":[
            {"objective":PILLOW,"paths":["dragon.py"]},
            {"objective":MAINTAIN,"paths":["loader.py"]}
        ]}),
    )?;
    let a = f.claim("implementer")?;
    assert_eq!(a.attempt["resolvedMode"], "standard");
    assert!(a.attempt["effort"].is_string());
    finish_edits(&f, &a, &[("dragon.py", "value=42\n")])?;
    let b = f.claim("implementer")?;
    assert_eq!(b.attempt["resolvedMode"], "persistent");
    assert!(b.attempt["effort"].is_null());
    Ok(())
}

fn canvas_dispatch(brief: &str) -> Result<()> {
    let (f, p) = Lab::project()?;
    let (code, body, other, maintenance, runtime) = if brief == PILLOW {
        fs::create_dir(f.repo.join("tests"))?;
        fs::write(
            f.repo.join("tests/test_draw.py"),
            "import unittest, dragon\nclass Draw(unittest.TestCase):\n    def test_image(self):self.assertEqual(dragon.value,42)\n",
        )?;
        (
            "dragon.py",
            "value=42\n",
            "loader.py",
            MAINTAIN,
            "runtime-python",
        )
    } else {
        fs::write(f.repo.join("package.json"), "{}")?;
        fs::write(
            f.repo.join("dragon.test.cjs"),
            "require('node:test')('dragon',()=>require('node:assert/strict').equal(require('./dragon.js'),42))\n",
        )?;
        (
            "dragon.js",
            "module.exports=42\n",
            "renderer.js",
            "Maintain the existing Canvas renderer. Fix path cache invalidation only.",
            "runtime-node",
        )
    };
    fs::write(f.repo.join(other), "value=0\n")?;
    git(&f.repo, &["add", "."])?;
    git(
        &f.repo,
        &["commit", "-m", "Coded visual and maintenance fixture"],
    )?;
    submit(
        &f,
        &p,
        json!({"mode":"swarm","access":"write","count":2,"assignments":[
            {"objective":brief,"paths":[code]},
            {"objective":maintenance,"paths":[other]}
        ]}),
    )?;
    let art = f.claim("implementer")?;
    assert_eq!(art.task["astra"], "auto");
    assert_eq!(art.attempt["resolvedMode"], "persistent");
    assert!(art.attempt["effort"].is_null());
    f.h.finish(&art, Err(crate::codex::check_native(None).unwrap_err()))?;
    let maintenance = f.claim("implementer")?;
    assert_eq!(maintenance.attempt["resolvedMode"], "standard");
    assert!(maintenance.attempt["effort"].is_string());
    finish_edits(&f, &maintenance, &[(other, "value=1\n")])?;
    let f = reopen(f)?;
    let mut capability = json!({"authenticated":true,"supported":true,"available":[crate::codex::MODEL],"persistent":false});
    assert_eq!(f.h.wake_available(p.as_str().unwrap(), &capability)?, 0);
    capability["persistent"] = json!(true);
    assert_eq!(f.h.wake_available(p.as_str().unwrap(), &capability)?, 1);
    let retry = f.claim("implementer")?;
    assert_eq!(retry.task["id"], art.task["id"]);
    assert_eq!(retry.task["worker"], art.task["worker"]);
    assert_eq!(retry.attempt["resolvedMode"], "persistent");
    assert!(retry.attempt["effort"].is_null());
    let base = baseline(&f.repo)?;
    let mut copy = isolate(&f.repo, &f.trees, &id(), &base, &plan::paths(&retry.task))?;
    let turn = f.h.turn(&retry, Some(&copy), true)?;
    assert_eq!(turn.mode.selector()?, "persistent");
    assert!(turn.writable && turn.text.contains(brief));
    assert!(turn.text.contains("renderable export"));
    fs::write(copy.path.join(code), body)?;
    let patch = collect(&mut copy)?;
    f.h.finish(&retry, Ok(json!({"text":"Code only","patch":patch})))?;
    let verify = f.claim("verification")?;
    let outcome = f.h.verify_candidate(&verify);
    assert!(
        !matches!(outcome,Ok(ref output) if !output["candidate"].is_null()),
        "Source alone passed visual verification"
    );
    let snap = f.h.snapshot()?;
    let records = snap["evidence"].as_array().unwrap();
    assert!(
        records
            .iter()
            .any(|e| e["kind"] == runtime && e["status"] == "passed")
    );
    assert!(
        records
            .iter()
            .any(|e| e["kind"] == "visual" && e["status"] != "passed")
    );
    assert!(
        records
            .iter()
            .any(|e| e["kind"] == "visual-export" && e["status"] == "missing")
    );
    assert!(!f.repo.join(code).exists());
    assert_ne!(snap["runs"][0]["technical"], "verified");
    Ok(())
}

fn check_restricted_reader(mut f: Lab, role: &str, rid: &str, pid: &str) -> Result<()> {
    let marker = "LANTERN-SYNTHETIC-821";
    crate::connector::RunSource::card(&f.h, pid, rid, marker)?;
    let allowed = f.claim(role)?;
    assert!(f.h.turn(&allowed, None, false)?.text.contains(marker));
    let tid = allowed.task["id"].clone();
    f.h.finish(&allowed, Err(anyhow::anyhow!("Fixture pause")))?;
    restrict(&f, &json!(pid), &tid, "connectorRead", "fixture")?;
    for restart in [false, true] {
        if restart {
            f = reopen(f)?;
        }
        f.h.write(|tx| {
            let mut run = tx.get("runs", rid)?;
            plan::control(
                tx,
                &tx.get("projects", pid)?,
                &mut run,
                tid.as_str(),
                "retry",
            )
        })?;
        let worker = f.claim(role)?;
        assert_eq!(worker.task["denied"], json!(["connectorRead"]));
        let request = f.h.turn(&worker, None, false)?;
        assert!(
            !request.text.contains(marker) && !request.text.contains("Linked Connector data"),
            "{role} received a restricted card"
        );
        f.h.finish(&worker, Err(anyhow::anyhow!("Fixture pause")))?;
        let cache = f.h.write(|tx| tx.get("connectorContext", rid))?;
        assert!(cache["sources"].to_string().contains(marker));
    }
    Ok(())
}

#[test]
fn cached_connector_is_authorized_for_each_critic_and_each_retry() -> Result<()> {
    let f = Lab::new()?;
    f.checkpoint()?;
    let verify = f.claim("verification")?;
    let result = f.h.verify_candidate(&verify)?;
    f.h.finish(&verify, Ok(result))?;
    check_restricted_reader(f, "critic", s(&verify.run, "id"), s(&verify.project, "id"))
}

#[test]
fn cached_connector_is_authorized_for_each_advisor_and_each_retry() -> Result<()> {
    let f = Lab::new()?;
    let author = f.claim("implementer")?;
    let request =
        serde_json::from_value(json!({"question":"Which existing rule mentions timing?"}))?;
    f.h.write(|tx| plan::assistance::ask(tx, &author.task, &request))?;
    f.h.finish(&author, Ok(json!({"text":"Requested guidance"})))?;
    check_restricted_reader(f, "advisor", s(&author.run, "id"), s(&author.project, "id"))
}

#[test]
fn quoted_cards_stay_in_local_history_but_not_revoked_pins_forks_or_restricted_turns() -> Result<()>
{
    let (f, p) = Lab::project()?;
    let pid = p.as_str().unwrap();
    let apply = |f: &Lab, chat: &str, branch: &str, expected: i64, action: Value| {
        f.h.apply(serde_json::from_value(json!({
            "id":id(),"project":p,"chat":chat,"branch":branch,"expected":expected,"action":action
        }))?)
    };
    let send = |text: &str| json!({"kind":"send","text":text,"options":{"mode":"solo","access":"read","astra":"standard","effort":"medium"}});
    let reply = |f: &Lab, j: &Job, text: &str| {
        f.h.finish(j,Ok(json!({"text":text,"thread":id(),"runtimeModel":crate::codex::MODEL,"runtimeSandbox":"read-only","resumeVersion":"0".repeat(64)})))
    };
    apply(
        &f,
        "fixture",
        "primary",
        0,
        send("Remember the public rule."),
    )?;
    let initial = f.claim("assistant")?;
    f.h.turn(&initial, None, false)?;
    reply(&f, &initial, "PUBLIC-PIER-42")?;
    let receipt = apply(
        &f,
        "fixture",
        "primary",
        1,
        send("Summarize the linked note."),
    )?;
    let secret = "QUOTED-SYNTHETIC-731";
    crate::connector::RunSource::card(&f.h, pid, s(&receipt, "run"), secret)?;
    let source = f.claim("assistant")?;
    assert!(f.h.turn(&source, None, true)?.text.contains(secret));
    reply(&f, &source, &format!("The note says {secret}."))?;
    let pin = f.h.write(|tx| {
        Ok(tx.scoped("messages", pid, Some("fixture"))?.last().unwrap()["id"].clone())
    })?;
    apply(
        &f,
        "fixture",
        "primary",
        2,
        json!({"kind":"pin","message":pin}),
    )?;
    let branch = apply(
        &f,
        "fixture",
        "primary",
        2,
        json!({"kind":"fork","message":pin,"include":true}),
    )?;
    let fc = s(&branch, "chat");
    let fb = s(&branch, "branch");
    apply(&f, fc, fb, 0, send("Use prior permitted notes."))?;
    let permitted = f.claim("assistant")?;
    let authorized = f.h.turn(&permitted, None, true)?;
    assert!(authorized.text.contains(secret) && authorized.text.contains("PUBLIC-PIER-42"));
    reply(&f, &permitted, "DERIVED-PRIVATE-614")?;
    let restricted = apply(&f, "fixture", "primary", 2, send("Check ordinary notes."))?;
    let tid = f.h.write(|tx| {
        Ok(plan::for_run(tx, &tx.get("runs", s(&restricted, "run"))?)?[0]["id"].clone())
    })?;
    apply(
        &f,
        "fixture",
        "primary",
        3,
        json!({"kind":"configure","target":tid,"key":"denied","value":["connectorRead"],"version":0}),
    )?;
    apply(
        &f,
        "fixture",
        "primary",
        3,
        json!({"kind":"control","task":tid,"run":restricted["run"],"command":"retry"}),
    )?;
    let member = f.claim("assistant")?;
    let clean = |f: &Lab, j: &Job| -> Result<()> {
        let req = f.h.turn(j, None, true)?;
        assert!(req.resume.is_none());
        assert!(req.text.contains("PUBLIC-PIER-42"));
        assert!(
            !req.text.contains(secret) && !req.text.contains("DERIVED-PRIVATE-614"),
            "private reply reached a different reader"
        );
        f.h.write(|tx| {
            let mut compact = j.task.clone();
            compact["role"] = json!("compact");
            let packet = crate::context::continuity(tx, &compact, &j.run)?.to_string();
            assert!(!packet.contains(secret) && !packet.contains("DERIVED-PRIVATE-614"));
            Ok(())
        })
    };
    clean(&f, &member)?;
    reply(&f, &member, "Shared material only.")?;
    f.h.connector_action(
        pid,
        &id(),
        &crate::connector::ConnectorAction {
            op: "configure".into(),
            version: 1,
            ..Default::default()
        },
        false,
    )?;
    let f = reopen(f)?;
    for (chat, branch, turn) in [("fixture", "primary", 3), (fc, fb, 1)] {
        apply(&f, chat, branch, turn, send("Continue the public task."))?;
        let j = f.claim("assistant")?;
        clean(&f, &j)?;
        reply(&f, &j, "Public follow-up.")?;
        let history = f.h.write(|tx| tx.scoped("messages", pid, Some(chat)))?;
        assert!(
            history
                .iter()
                .any(|m| yes(m, "pinned") && s(m, "text").contains(secret))
        );
        let preview = f.h.preview(pid, &json!({"type":"session","id":chat}), "")?;
        assert!(preview.to_string().contains("PUBLIC-PIER-42"));
        assert!(
            !preview.to_string().contains(secret)
                && !preview.to_string().contains("DERIVED-PRIVATE-614")
        );
    }
    Ok(())
}

fn check_connector_continuation(live: bool) -> Result<()> {
    let (mut f, p) = Lab::project()?;
    let pid = p.as_str().unwrap();
    let mut prior = Value::Null;
    let mut threads = std::collections::HashSet::new();
    let send = |h: &Harness, i: i64, text: &str| -> Result<Value> {
        h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":i,
          "action":{"kind":"send","text":text,"options":{"mode":"solo","access":"read","astra":"standard","effort":"medium"}}}))?)
    };
    for (i, marker) in ["MICA-SYNTHETIC-417", "", "CLOVER-SYNTHETIC-503"]
        .iter()
        .enumerate()
    {
        if i == 1 {
            f.h.connector_action(
                pid,
                &id(),
                &crate::connector::ConnectorAction {
                    op: "configure".into(),
                    version: 1,
                    ..Default::default()
                },
                false,
            )?;
        }
        if i > 0 {
            f = reopen(f)?;
            if i == 1 {
                assert!(
                    send(&f.h, i as i64, "/compact").is_err(),
                    "old compaction target survived disconnect"
                );
            }
        }
        let reply = ["MICA-SYNTHETIC-417", "PIER56", "STONE82"][i];
        let prompt = if i == 0 {
            "Use no tools. Return only the exact value of the description field of the attached card, including both hyphens. No punctuation or explanation.".to_owned()
        } else {
            format!("Use no tools. Return only this exact token without punctuation\n{reply}")
        };
        let run = send(&f.h, i as i64, &prompt)?;
        if !marker.is_empty() {
            crate::connector::RunSource::card(&f.h, pid, s(&run, "run"), marker)?;
            f = reopen(f)?;
        }
        let worker = f.claim("assistant")?;
        if i > 0 {
            let mut compact = worker.task.clone();
            compact["role"] = json!("compact");
            assert!(
                f.h.write(|tx| crate::context::continuation::for_compaction(
                    tx,
                    &compact,
                    &worker.run
                ))
                .is_err()
            );
            assert_ne!(worker.attempt["scope"], prior["scope"]);
            let packet =
                f.h.write(|tx| crate::context::continuity(tx, &worker.task, &worker.run))?;
            assert!(!f.h.write(|tx| crate::context::valid_for(tx, &prior, &packet))?);
        }
        let request = f.h.turn(&worker, None, false)?;
        assert!(request.resume.is_none());
        assert_eq!(request.text.contains("MICA-SYNTHETIC-417"), i == 0);
        assert_eq!(request.text.contains("CLOVER-SYNTHETIC-503"), i == 2);
        let data = if live {
            let actual = f.h.perform(&worker)?;
            assert_eq!(s(&actual, "text").trim(), reply);
            actual
        } else {
            json!({"thread":id(),"text":reply,"runtimeModel":crate::codex::MODEL,"runtimeSandbox":"read-only","resumeVersion":"0".repeat(64)})
        };
        f.h.finish(&worker, Ok(data))?;
        prior =
            f.h.write(|tx| tx.get("attempts", s(&worker.attempt, "id")))?;
        assert!(prior["thread"].is_string() && threads.insert(prior["thread"].clone()));
        let next =
            json!({"project":p,"chat":"fixture","branch":"primary","role":"compact","id":id()});
        let mut following = worker.run.clone();
        following["id"] = json!(id());
        following["turn"] = json!(i + 2);
        let target =
            f.h.write(|tx| crate::context::continuation::for_compaction(tx, &next, &following))?;
        assert_eq!(target["id"], prior["id"]);
        if live {
            assert_eq!(prior["runtimeModel"], crate::codex::MODEL);
            assert_eq!(prior["runtimeSandbox"], "read-only");
            assert_eq!(prior["runtimeSelector"], "medium");
            println!(
                "Connector scope {}",
                json!({"stage":i,"thread":prior["thread"],"turn":prior["runtimeTurn"],"pid":prior["pid"],"model":prior["runtimeModel"],"mode":prior["runtimeSelector"],"sandbox":prior["runtimeSandbox"],"usage":prior["usage"],"fresh":prior["reconstructed"],"scope":prior["scope"]})
            );
        }
    }
    Ok(())
}

#[test]
fn completed_connector_threads_and_compaction_are_scoped_on_reconnect() -> Result<()> {
    check_connector_continuation(false)
}

#[test]
#[ignore = "Three marker-only native Medium turns with a synthetic Connector connection"]
fn live_connector_thread_scope_changes_after_disconnect_and_reconnect() -> Result<()> {
    check_connector_continuation(true)
}

fn linked_delivery(denied: &str) -> Result<()> {
    use crate::connector::RunSource;
    let (f, base, p, first) = paired(if denied == "contributor" {
        "connectorWrite"
    } else {
        ""
    })?;
    let pid = p.as_str().unwrap();
    let (rid, actor) = f.h.write(|tx| {
        let worker = tx.get("tasks", first.as_str().unwrap())?;
        let run = tx.get("runs", s(&worker, "run"))?;
        let actor = plan::for_run(tx, &run)?
            .into_iter()
            .find(|t| t["role"] == "coordinator")
            .context("No coordinator")?;
        Ok((s(&run, "id").to_owned(), actor["id"].clone()))
    })?;
    if denied == "coordinator" {
        restrict(&f, &p, &actor, "connectorWrite", "fixture")?;
        // Changing an active task's access intentionally pauses that task.
        // Resume it through the same control used from the worker panel.
        f.h.write(|tx| {
            let mut run = tx.get("runs", &rid)?;
            let project = tx.get("projects", pid)?;
            plan::control(tx, &project, &mut run, actor.as_str(), "retry")
        })?;
    }
    let source = RunSource::synthetic(&f.h, pid, &rid)?;
    let verify = f.claim("verification")?;
    let checked = f.h.verify_candidate(&verify)?;
    let coordinator = reviewed(&f, verify, checked)?;
    let result = f.h.accept_using(&coordinator, &source)?;
    let message = s(&result, "text").to_owned();
    f.h.finish(&coordinator, Ok(result))?;
    let commit = baseline(&f.repo)?.sha;
    assert_ne!(base, commit);
    assert_eq!(tip(&f)?, commit);
    assert!(f.repo.join("first.md").is_file() && f.repo.join("second.md").is_file());
    let allowed = denied.is_empty();
    assert_eq!(
        source.counts(),
        (usize::from(allowed), 0),
        "{denied} {message}"
    );
    if !allowed {
        assert!(message.contains("ConnectorWrite"), "{message}");
    }
    let f = reopen(f)?;
    let project = RunSource::link_revision(&f.h, pid, &rid)?;
    let attempt = f.h.connector_after(&project, &rid, &source);
    if allowed {
        attempt?;
    } else {
        assert!(format!("{:#}", attempt.unwrap_err()).contains("ConnectorWrite"));
    }
    assert_eq!(
        source.counts(),
        if allowed { (1, 1) } else { (0, 0) },
        "{denied}"
    );
    f.h.write(|tx| {
        for table in ["effects", "receipts"] {
            let count = tx
                .list(table)?
                .iter()
                .filter(|e| e["run"] == rid && e["kind"] == "connector")
                .count();
            assert_eq!(count, if allowed { 2 } else { 0 }, "{denied} {table}");
        }
        Ok(())
    })?;
    assert_eq!(baseline(&f.repo)?.sha, commit);
    Ok(())
}

#[test]
fn automatic_connector_contributor_denial_survives_restart() -> Result<()> {
    linked_delivery("contributor")
}

#[test]
fn automatic_connector_coordinator_denial_survives_restart() -> Result<()> {
    linked_delivery("coordinator")
}

#[test]
fn automatic_connector_unrestricted_delivery_has_one_receipt_per_channel() -> Result<()> {
    linked_delivery("")
}

#[test]
fn ambiguous_text_alone_runs_every_applicable_suite_before_review() -> Result<()> {
    for (_, _, marker, other) in SHARED {
        let (f, verify) = mixed_project(&[(marker, "data\n")], true, true)?;
        let before = baseline(&f.repo)?.sha;
        let output = f.h.verify_candidate(&verify);
        assert!(
            !matches!(output,Ok(ref checked) if !checked["candidate"].is_null()),
            "Text-only {marker} skipped {other}"
        );
        let snap = f.h.snapshot()?;
        let evidence = snap["evidence"].as_array().unwrap();
        for kind in ["runtime-python", "runtime-node"] {
            assert!(
                evidence.iter().any(|e| e["kind"] == kind
                    && if kind == other {
                        s(e, "observed").contains("AssertionError") && e["status"] != "passed"
                    } else {
                        // Routing a failure for repair makes the sibling pass
                        // stale. Its original observation must still be present.
                        matches!(s(e, "status"), "passed" | "stale")
                            && s(e, "observed").contains("1 passed")
                    }),
                "{marker} {kind} {evidence:?}"
            );
        }
        assert_eq!(baseline(&f.repo)?.sha, before);
        assert_eq!(tip(&f)?, before);
        assert!(!f.repo.join(marker).exists());
    }
    Ok(())
}

#[test]
fn documentation_rechecks_ambiguous_user_data_before_acceptance() -> Result<()> {
    for (_, _, marker, other) in SHARED {
        let (f, verify) = mixed_project(&[("README.md", "Only documentation.\n")], true, true)?;
        let before = baseline(&f.repo)?.sha;
        let outcome = f.h.verify_candidate(&verify)?;
        let job = reviewed(&f, verify, outcome)?;
        let snap = f.h.snapshot()?;
        assert!(
            !snap["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| s(e, "kind").starts_with("runtime"))
        );
        if other == "runtime-node" {
            fs::write(f.repo.join(marker), "staged")?;
            git(&f.repo, &["add", marker])?;
        }
        fs::write(f.repo.join(marker), "preserve\r\n")?;
        let index = git(&f.repo, &["write-tree"])?;
        let result = f.h.accept(&job);
        assert!(result.is_err(), "Docs masked {other}");
        assert!(format!("{:#}", result.unwrap_err()).contains("Combined"));
        assert_eq!(baseline(&f.repo)?.sha, before);
        assert_eq!(tip(&f)?, before);
        assert_eq!(fs::read(f.repo.join(marker))?, b"preserve\r\n");
        assert_eq!(git(&f.repo, &["write-tree"])?, index);
        assert!(!f.repo.join("README.md").exists());
    }
    Ok(())
}

#[test]
#[ignore = "Uses the fixed offline HTML Canvas fixture in Edge and an isolated Godot render"]
fn rendered_canvas_preview_is_bound_to_the_verified_javascript() -> Result<()> {
    use crate::{artifacts::digest, process};
    use base64::{Engine, engine::general_purpose::STANDARD};
    // Only the fixed probe is rendered by a browser. No user-supplied script
    // or project is sent to the desktop or run outside the verification sandbox.
    let script =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/canvas-fixture.mjs");
    let mut cmd = process::hidden(process::find("node").context("Node required")?);
    cmd.arg(process::display(&script));
    let sample: Value = serde_json::from_str(&process::output(&mut cmd, 65)?)?;
    let image = STANDARD.decode(s(&sample, "png"))?;
    assert!(sample["pixels"].as_u64().unwrap() > 8000);
    let (f, p) = Lab::project()?;
    fs::write(f.repo.join("package.json"), "{}")?;
    let test = format!(
        "const assert=require('node:assert/strict'); const hash=f=>require('node:crypto').createHash('sha256').update(require('node:fs').readFileSync(f)).digest('hex'); require('node:test')('Canvas and rendered export',()=>{{ assert.equal(require('./dragon.js').name,'drawDragon'); assert.equal(hash('dragon.js'),'{}'); assert.equal(hash('dragon.png'),'{}'); }});\n",
        s(&sample, "codeHash"),
        s(&sample, "previewHash")
    );
    fs::write(f.repo.join("dragon.test.cjs"), test)?;
    git(&f.repo, &["add", "."])?;
    git(
        &f.repo,
        &[
            "commit",
            "-m",
            "Pin expected Canvas implementation and export",
        ],
    )?;
    submit(
        &f,
        &p,
        json!({"mode":"solo","access":"write","assignments":[{"objective":CANVAS,"paths":["dragon.js","dragon.png"]}]}),
    )?;
    let art = f.claim("implementer")?;
    assert_eq!(art.attempt["resolvedMode"], "persistent");
    assert!(art.attempt["effort"].is_null());
    let base = baseline(&f.repo)?;
    let mut copy = isolate(&f.repo, &f.trees, &id(), &base, &plan::paths(&art.task))?;
    fs::write(copy.path.join("dragon.js"), s(&sample, "source"))?;
    fs::write(copy.path.join("dragon.png"), image)?;
    let patch = collect(&mut copy)?;
    f.h.write(|tx| {
        let mut r = tx.get("runs", s(&art.run, "id"))?;
        r["base"] = json!(base);
        tx.put("runs", &r)
    })?;
    f.h.finish(
        &art,
        Ok(json!({"text":"Fixed Canvas fixture and its actual export.","patch":patch})),
    )?;
    let verify = f.claim("verification")?;
    let result = f.h.verify_candidate(&verify)?;
    let c: Candidate = serde_json::from_value(result["candidate"].clone())?;
    assert_eq!(digest(&c.path.join("dragon.js"))?, sample["codeHash"]);
    assert_eq!(digest(&c.path.join("dragon.png"))?, sample["previewHash"]);
    let rows = f.h.write(|tx| tx.list("evidence"))?;
    for kind in ["runtime-node", "visual", "runtime", "ownership", "diff"] {
        assert!(
            rows.iter()
                .any(|e| e["status"] == "passed" && e["tree"] == c.tree && e["kind"] == kind),
            "{kind}"
        );
    }
    let row = rows.iter().find(|r| r["kind"] == "visual").unwrap();
    assert!(s(row, "observed").contains("dragon.png"));
    let images = row["assetProof"]["images"]
        .as_array()
        .context("Missing rendered preview")?;
    assert!(!images.is_empty());
    f.h.validate_asset(&verify.run, &c, row)?;
    println!(
        "Canvas export verified {}",
        json!({"browser":sample["browser"],"pixels":sample["pixels"],"source":sample["codeHash"],"preview":sample["previewHash"],"tree":c.tree,"screens":images.len()})
    );
    Ok(())
}

#[test]
fn linked_worktree_rechecks_origin_before_pushing_shared_history() -> Result<()> {
    for denial in ["push", ""] {
        let (mut f, base, origin, _) = paired(denial)?;
        // Leave both control and denied contributions unpublished on main.
        if denial.is_empty() {
            git(&f.repo, &["branch", "--unset-upstream", "main"])?;
        }
        accept_pair(&f)?;
        let earlier = baseline(&f.repo)?.sha;
        assert_ne!(earlier, base);
        let remote = f._dir.path().join("private.git");
        assert!(git(&remote, &["cat-file", "-e", &earlier]).is_err());
        git(
            &f.repo,
            &["push", "origin", &format!("{base}:refs/heads/second")],
        )?;
        let other = f._dir.path().join("linked");
        git(
            &f.repo,
            &[
                "worktree",
                "add",
                "-b",
                "second",
                other.to_str().unwrap(),
                "HEAD",
            ],
        )?;
        git(
            &other,
            &["branch", "--set-upstream-to", "origin/second", "second"],
        )?;
        let project =
            f.h.write(|tx| crate::projects::add(tx, other.to_str().unwrap(), f.h.profile()))?;
        assert_ne!(origin, project);
        f.h.set_trust(project.as_str().unwrap(), 1, true)?;
        f.repo = other;
        let f = reopen(f)?;
        assert_eq!(tip(&f)?, base);
        f.h.apply(serde_json::from_value(json!({"id":id(),"project":project,"chat":"second","branch":"new","expected":0,
            "action":{"kind":"send","text":"Create only later.md.","options":{"mode":"solo","access":"write","paths":["later.md"]}}}))?)?;
        contribute(&f, &[("later.md", "unrelated worktree contribution\n")])?;
        accept_pair(&f)?;
        let latest = baseline(&f.repo)?.sha;
        assert_ne!(latest, earlier);
        let allowed = denial.is_empty();
        let check = |f: &Lab| -> Result<()> {
            assert_eq!(
                tip(f)?,
                if allowed { &latest } else { &base }.as_str(),
                "Unapproved shared history left the original worktree"
            );
            for commit in [&earlier, &latest] {
                assert_eq!(git(&remote, &["cat-file", "-e", commit]).is_ok(), allowed);
                assert_eq!(
                    git(
                        &remote,
                        &["merge-base", "--is-ancestor", commit, "refs/heads/second"]
                    )
                    .is_ok(),
                    allowed
                );
            }
            Ok(())
        };
        check(&f)?;
        let key = f.h.write(|tx| {
            let mut e = tx
                .list("effects")?
                .into_iter()
                .find(|e| e["commit"] == latest && e["kind"] == "push")
                .context("Missing second delivery")?;
            assert_eq!(e["status"], if allowed { "delivered" } else { "blocked" });
            if !allowed {
                assert!(s(&e, "reason").contains("earlier contribution"));
                e["status"] = json!("hold");
                e["checkAt"] = json!(0);
                tx.put("effects", &e)?;
            }
            Ok(s(&e, "id").to_owned())
        })?;
        let f = reopen(f)?;
        f.h.retry_pushes(now() + 600000)?;
        check(&f)?;
        f.h.write(|tx| {
            assert_eq!(tx.find("receipts", &key)?.is_some(), allowed);
            if !allowed {
                assert_eq!(tx.get("effects", &key)?["status"], "blocked");
            }
            Ok(())
        })?;
    }
    Ok(())
}

// Render only the fixed local fixture. Project scripts never run in the
// unisolated renderer. The isolated tests pin both source and preview bytes.
// A portable portrait uses only the Python standard library. Its own
// export must be present even when another worker delivers a valid image.
fn portrait_sample() -> Result<(String, Vec<u8>)> {
    use crate::process;
    use base64::{Engine, engine::general_purpose::STANDARD};
    let source = r#"import base64, struct, zlib

def pixel(x, y):
    u, v = x - 48, y - 45
    if (abs(u)-8)**2 + (v+2)**2 < 6: return (32,34,57)
    if abs(u) < 6 and v == 11-u*u//10: return (151,59,58)
    if abs(u) < 8 and v == -6: return (250,190,41)
    if 5*u*u+3*v*v < 1900 and v > -14+u//3: return (227,157,113)
    if u*u+v*v < 27**2: return (46,34,65)
    if u*u+(v-64)**2 < 38**2: return (23,99,102)
    return (248,234,183)

def chunk(tag, body):
    return struct.pack('>I', len(body)) + tag + body + struct.pack('>I', zlib.crc32(tag+body))

def portrait():
    rows = b''.join(b'\0'+bytes(c for x in range(96) for c in pixel(x,y)) for y in range(96))
    header = struct.pack('>IIBBBBB',96,96,8,2,0,0,0)
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR',header) + chunk(b'IDAT',zlib.compress(rows)) + chunk(b'IEND',b'')

if __name__ == '__main__':
    print(base64.b64encode(portrait()).decode())
"#;
    let mut cmd = process::hidden(process::find("python").context("Python required")?);
    cmd.args(["-I", "-B", "-c", source]);
    Ok((
        source.into(),
        STANDARD.decode(process::output(&mut cmd, 30)?.trim())?,
    ))
}

fn coded_sample(python: bool) -> Result<(String, Vec<u8>)> {
    use crate::process;
    use base64::{Engine, engine::general_purpose::STANDARD};
    if python {
        let source = r#"def pixel(x, y):
    u, v = x - 51, y - 47
    if (u - 4) ** 2 + (v + 8) ** 2 < 12: return (250,190,41)
    if 15 < x < 75 and abs(y-26) < 13 and (x-15)%18 > abs(y-26): return (39,106,96)
    if u*u*4 + v*v*3 < 2300 or (4<u<37 and -4<v<11): return (28,173,123)
    if u < 1 and 0 < v < 27 and abs(u+30) < v: return (21,104,113)
    return (244,235,211)

if __name__ == '__main__':
    from PIL import Image
    import base64,io
    image=Image.new('RGB',(96,96))
    image.putdata([pixel(x,y) for y in range(96) for x in range(96)])
    buffer=io.BytesIO()
    image.save(buffer,format='PNG')
    print(base64.b64encode(buffer.getvalue()).decode())
"#;
        let mut command =
            process::hidden(process::find("python").context("Python and Pillow required")?);
        command.args(["-I", "-B", "-c", source]);
        return Ok((
            source.into(),
            STANDARD.decode(process::output(&mut command, 30)?.trim())?,
        ));
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/canvas-fixture.mjs");
    let mut cmd = process::hidden(process::find("node").context("Node required")?);
    cmd.arg(process::display(&script));
    let sample: Value = serde_json::from_str(&process::output(&mut cmd, 65)?)?;
    Ok((
        s(&sample, "source").into(),
        STANDARD.decode(s(&sample, "png"))?,
    ))
}

// A closed, tapered blade, guard and grip. Regenerate the OBJ with Python
// and compare bytes to the exact model imported by the visual inspection.
fn sword_sample() -> Result<(String, Vec<u8>)> {
    let source = r#"def sword():
    mesh=['o Sword']
    rings=[(-3,0.17,0.16),(-1.2,0.17,0.16),(-1.15,1,0.24),(-0.94,1,0.24),(-0.90,0.38,0.10),(2.1,0.30,0.07),(3,0.015,0.01)]
    for y,w,d in rings:
        for x,z in ((-w,-d),(w,-d),(w,d),(-w,d)):
            mesh.append(f'v {x} {y} {z}')
    mesh.extend(['f 1 2 3','f 1 3 4'])
    for ring in range(len(rings)-1):
        for edge in range(4):
            a=4*ring+edge+1
            b=4*ring+(edge+1)%4+1
            mesh.extend([f'f {a} {a+4} {b}', f'f {b} {a+4} {b+4}'])
    mesh.extend(['f 25 27 26','f 25 28 27'])
    return ('\n'.join(mesh)+'\n').encode('ascii')
if __name__=='__main__':
    import sys
    sys.stdout.buffer.write(sword())
"#;
    let mut command =
        crate::process::hidden(crate::process::find("python").context("Python required")?);
    command.args(["-I", "-B", "-c", source]);
    let text = crate::process::output(&mut command, 30)?;
    Ok((
        source.to_owned(),
        format!("{}\n", text.trim_end()).into_bytes(),
    ))
}

#[test]
#[ignore = "Requires local Pillow, offline Edge and isolated Godot, Python and Node runtimes"]
fn only_the_coded_artists_own_render_allows_integration_and_delivery() -> Result<()> {
    for mode in ["auto", "standard"] {
        let (source, output) = sword_sample()?;
        check_coded_delivery(ExportCase {
            mode,
            objective: SWORD,
            code: "sword.py",
            runner: "runtime-python",
            source,
            output,
            export: "exports/sword.obj",
            check: "visual",
            sibling: "flag.png",
            sibling_brief: "Polish the existing approved flag image slightly.",
            other: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/32x32.png")),
        })?;
        let (source, output) = portrait_sample()?;
        check_coded_delivery(ExportCase {
            mode,
            objective: PORTRAIT,
            code: "portrait.py",
            runner: "runtime-python",
            source,
            output,
            export: "exports/portrait.png",
            check: "visual",
            sibling: "flag.png",
            sibling_brief: "Polish the existing approved flag image slightly.",
            other: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/32x32.png")),
        })?;
    }
    for python in [true, false] {
        let (source, png) = coded_sample(python)?;
        let (objective, code, runner) = if python {
            (PILLOW, "dragon.py", "runtime-python")
        } else {
            (SPRITE, "dragon.js", "runtime-node")
        };
        check_coded_delivery(ExportCase {
            mode: "auto",
            objective,
            code,
            runner,
            source,
            output: png,
            export: "exports/dragon.png",
            check: "visual",
            sibling: "flag.png",
            sibling_brief: "Polish the existing approved flag image slightly.",
            other: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/32x32.png")),
        })?;
    }
    Ok(())
}

#[test]
#[ignore = "Requires FFprobe, FFmpeg and an isolated Python runtime"]
fn only_the_sound_producers_own_export_allows_delivery() -> Result<()> {
    use crate::process;
    use base64::{Engine, engine::general_purpose::STANDARD};
    // Fixed short test impulses with distinct decays, independent of any project.
    let source = r#"import io, struct, wave
def impulse(seed=17):
    b=io.BytesIO()
    with wave.open(b, 'wb') as out:
        out.setparams((1,2,24000,0,'NONE',''))
        samples=bytearray()
        for i in range(7200):
            seed=(seed*48271)%2147483647
            samples.extend(struct.pack('<h',((seed%20001)-10000)*(7200-i)//7200))
        out.writeframes(bytes(samples))
    return b.getvalue()
if __name__=='__main__':
    import base64
    for seed in (17,311): print(base64.b64encode(impulse(seed)).decode())
"#;
    let mut command = process::hidden(process::find("python").context("Python required")?);
    command.args(["-I", "-B", "-c", source]);
    let clips = process::output(&mut command, 30)?;
    let (own, other) = clips
        .trim()
        .split_once('\n')
        .context("Missing sibling clip")?;
    let output = STANDARD.decode(own.trim())?;
    let sibling = STANDARD.decode(other.trim())?;
    assert_ne!(output, sibling);
    for (mode, objective) in [
        ("auto", SYNTH),
        ("standard", SYNTH),
        (
            "auto",
            "Make an original thunder sound from scratch in Python.",
        ),
    ] {
        check_coded_delivery(ExportCase {
            mode,
            objective,
            code: "thunder.py",
            runner: "runtime-python",
            source: source.into(),
            output: output.clone(),
            export: "exports/thunder.wav",
            check: "audio",
            sibling: "click.wav",
            sibling_brief: "Trim the already good click sound slightly.",
            other: &sibling,
        })?;
    }
    Ok(())
}

#[test]
fn only_the_animation_owners_current_playable_export_can_ship() -> Result<()> {
    // Write a small looping GIF in pure Python. Each pair of LZW codes
    // resets the dictionary, then emits the color of one frame pixel.
    const SOURCE: &str = r#"def loop(reverse=False):
    result=bytearray(b'GIF89a\x10\0\x10\0\x80\0\0\x0e\x22\x38\xff\xd0\x46')
    result+=b'\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0'
    for left in (1,5,10,5):
        result+=b'\x21\xf9\x04\x04\x0a\0\0\0\x2c\0\0\0\0\x10\0\x10\0\0\x02'
        bits=0
        for k in range(256):
            x,y=k%16,k//16
            if reverse: x,y=y,x
            color=int(left<=x<left+4 and 6<=y<10)
            bits|=(4+(color<<3))<<(k*6)
        data=(bits|(5<<1536)).to_bytes(193,'little')
        result+=bytes([len(data)])+data+b'\0'
    return bytes(result)+b';'

if __name__=='__main__':
    import base64
    for reverse in (False,True):
        print(base64.b64encode(loop(reverse)).decode())
"#;
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut cmd = crate::process::hidden(crate::process::find("python").context("Missing Python")?);
    cmd.args(["-I", "-B", "-S", "-c", SOURCE]);
    let text = crate::process::output(&mut cmd, 30)?;
    let (first, second) = text
        .trim()
        .split_once('\n')
        .context("Missing animation samples")?;
    let output = STANDARD.decode(first.trim())?;
    let other = STANDARD.decode(second.trim())?;
    assert_ne!(output, other);
    check_coded_delivery(ExportCase {
        mode: "auto",
        objective: "Create an original looping GIF from scratch using Python.",
        code: "generator.py",
        runner: "runtime-python",
        source: SOURCE.to_owned(),
        output,
        export: "exports/loop.gif",
        check: "motion",
        sibling: "flag.gif",
        sibling_brief: "Polish the already good flag animation slightly.",
        other: &other,
    })
}

struct ExportCase<'a> {
    mode: &'a str,
    objective: &'a str,
    code: &'a str,
    runner: &'a str,
    source: String,
    output: Vec<u8>,
    export: &'a str,
    check: &'a str,
    sibling: &'a str,
    sibling_brief: &'a str,
    other: &'a [u8],
}

fn check_coded_delivery(case: ExportCase<'_>) -> Result<()> {
    let ExportCase {
        mode,
        objective,
        code,
        runner,
        source,
        output,
        export,
        check,
        sibling,
        sibling_brief,
        other,
    } = case;
    let source_id = hash(source.as_bytes());
    let export_id = hash(&output);
    for own in [false, true] {
        let (f, p) = Lab::project()?;
        // This participant polishes a file that already exists. A new
        // output would instead require a fresh creative assignment.
        if check == "motion" {
            let mut prior = other.to_vec();
            prior[13] ^= 16;
            fs::write(f.repo.join(sibling), prior)?;
            if !own {
                fs::create_dir(f.repo.join("exports"))?;
                fs::write(f.repo.join(export), other)?;
            }
        } else if check == "audio" {
            let mut prior = other.to_vec();
            prior[44] ^= 1;
            fs::write(f.repo.join(sibling), prior)?;
        } else {
            image::load_from_memory(other)?
                .fliph()
                .save(f.repo.join(sibling))?;
        }
        let export_check = if own { export_id.as_str() } else { "" };
        if check == "motion" {
            fs::create_dir(f.repo.join("tests"))?;
            fs::write(
                f.repo.join("tests/test_animation.py"),
                format!(
                    "import unittest,hashlib,generator\nfrom pathlib import Path\nclass Motion(unittest.TestCase):\n    def test_loop(self):\n        self.assertEqual(hashlib.sha256(Path('generator.py').read_bytes()).hexdigest(),'{source_id}')\n        self.assertEqual(hashlib.sha256(generator.loop()).hexdigest(),'{export_id}')\n        if '{export_check}': self.assertEqual(Path('{export}').read_bytes(),generator.loop())\n"
                ),
            )?;
        } else if check == "audio" {
            fs::create_dir(f.repo.join("tests"))?;
            fs::write(
                f.repo.join("tests/test_sound.py"),
                format!(
                    "import unittest,hashlib,thunder\nfrom pathlib import Path\nclass Sound(unittest.TestCase):\n    def test_thunder(self):\n        self.assertEqual(hashlib.sha256(Path('thunder.py').read_bytes()).hexdigest(),'{source_id}')\n        self.assertEqual(hashlib.sha256(thunder.impulse()).hexdigest(),'{export_id}')\n        if '{export_check}': self.assertEqual(Path('{export}').read_bytes(),thunder.impulse())\n"
                ),
            )?;
        } else if code == "sword.py" {
            fs::create_dir(f.repo.join("tests"))?;
            fs::write(
                f.repo.join("tests/test_sword.py"),
                format!(
                    "import unittest,hashlib,sword\nfrom pathlib import Path\nclass Model(unittest.TestCase):\n    def test_sword(self):\n        self.assertEqual(hashlib.sha256(Path('sword.py').read_bytes()).hexdigest(),'{source_id}')\n        self.assertEqual(hashlib.sha256(sword.sword()).hexdigest(),'{export_id}')\n        if '{export_check}': self.assertEqual(Path('{export}').read_bytes(),sword.sword())\n"
                ),
            )?;
        } else if code == "portrait.py" {
            fs::create_dir(f.repo.join("tests"))?;
            fs::write(
                f.repo.join("tests/test_portrait.py"),
                format!(
                    "import unittest,hashlib,portrait\nfrom pathlib import Path\nclass Draw(unittest.TestCase):\n    def test_portrait(self):\n        self.assertEqual(hashlib.sha256(Path('portrait.py').read_bytes()).hexdigest(),'{source_id}')\n        self.assertEqual(hashlib.sha256(portrait.portrait()).hexdigest(),'{export_id}')\n        if '{export_check}': self.assertEqual(Path('{export}').read_bytes(),portrait.portrait())\n"
                ),
            )?;
        } else if runner == "runtime-python" {
            fs::create_dir(f.repo.join("tests"))?;
            fs::write(
                f.repo.join("tests/test_drawing.py"),
                format!(
                    "import unittest,hashlib,dragon\nfrom pathlib import Path\nclass Draw(unittest.TestCase):\n    def test_dragon(self):\n        self.assertEqual(dragon.pixel(55,39),(250,190,41))\n        self.assertEqual(hashlib.sha256(Path('dragon.py').read_bytes()).hexdigest(),'{source_id}')\n        if '{export_check}': self.assertEqual(hashlib.sha256(Path('{export}').read_bytes()).hexdigest(),'{export_check}')\n"
                ),
            )?;
        } else {
            fs::write(f.repo.join("package.json"), "{}")?;
            fs::write(
                f.repo.join("dragon.test.cjs"),
                format!(
                    "const assert=require('node:assert/strict');const hash=f=>require('node:crypto').createHash('sha256').update(require('node:fs').readFileSync(f)).digest('hex');require('node:test')('drawing',()=>{{assert.equal(require('./dragon.js').name,'drawDragon');assert.equal(hash('dragon.js'),'{source_id}');if('{export_check}')assert.equal(hash('{export}'),'{export_check}');}});\n"
                ),
            )?;
        }
        git(&f.repo, &["add", "."])?;
        git(&f.repo, &["commit", "-m", "Pin the isolated media fixture"])?;
        remote(&f)?;
        let base = baseline(&f.repo)?;
        // The plan uses Windows spelling. Git records the spelling on disk.
        let declared = if runner == "runtime-python" {
            // Directory scopes authorize descendants, including nested exports.
            "EXPORTS".to_owned()
        } else {
            export.to_ascii_uppercase().replace('/', "\\")
        };
        let paths = if own || check == "motion" {
            json!([code, declared])
        } else {
            json!([code])
        };
        submit(
            &f,
            &p,
            json!({"mode":"swarm","count":2,"access":"write","workerModes":{"1":mode},"assignments":[
                {"objective":objective,"paths":paths},
                {"objective":sibling_brief,"paths":[sibling]}
            ]}),
        )?;
        for first in [true, false] {
            let worker = f.claim("implementer")?;
            assert_eq!(
                worker.attempt["resolvedMode"],
                if first && mode == "auto" {
                    "persistent"
                } else {
                    "standard"
                }
            );
            let mut copy = isolate(&f.repo, &f.trees, &id(), &base, &plan::paths(&worker.task))?;
            let turn = f.h.turn(&worker, Some(&copy), true)?;
            if first {
                assert_eq!(worker.attempt["effort"].is_null(), mode == "auto");
                assert_eq!(turn.mode.selector()? == "persistent", mode == "auto");
                assert!(
                    turn.text.contains(if check == "motion" {
                        "playable animation export"
                    } else if check == "audio" {
                        "playable audio file"
                    } else {
                        "renderable export"
                    }),
                    "{objective}"
                );
                fs::write(copy.path.join(code), &source)?;
                if own {
                    fs::create_dir(copy.path.join("exports"))?;
                    fs::write(copy.path.join(export), &output)?;
                }
            } else {
                assert_ne!(turn.mode.selector()?, "persistent");
                fs::write(copy.path.join(sibling), other)?;
            }
            let patch = collect(&mut copy)?;
            f.h.write(|tx| {
                let mut r = tx.get("runs", s(&worker.run, "id"))?;
                r["base"] = json!(base);
                tx.put("runs", &r)
            })?;
            f.h.finish(
                &worker,
                Ok(json!({"text":"Fixed media proof fixture","patch":patch})),
            )?;
        }
        let verify = f.claim("verification")?;
        let result = f.h.verify_candidate(&verify);
        let rows = f.h.write(|tx| tx.list("evidence"))?;
        let passed = |kind: &str| {
            rows.iter()
                .any(|e| e["kind"] == kind && e["status"] == "passed")
        };
        assert!(
            passed(runner) && passed(check),
            "{runner}, own={own}, {result:?}"
        );
        let proof = rows.iter().find(|e| e["kind"] == check).unwrap();
        assert!(s(proof, "observed").contains(sibling));
        if check == "motion" {
            assert!(passed("visual"));
            assert_eq!(s(proof, "observed").contains(export), own);
            assert!(s(proof, "observed").contains("\"frames\":4"));
        }
        if !own {
            assert!(result.is_err());
            assert!(
                rows.iter()
                    .any(|e| e["kind"] == format!("{check}-export") && e["status"] == "missing")
            );
            assert_eq!(tip(&f)?, base.sha);
            assert_eq!(baseline(&f.repo)?.sha, base.sha);
            assert!(!f.repo.join(code).exists());
            let snap = f.h.snapshot()?;
            assert_ne!(snap["runs"][0]["technical"], "verified");
            assert!(
                f.h.write(|tx| tx.list("receipts"))?
                    .iter()
                    .all(|e| e["kind"] != "integration" && e["kind"] != "push")
            );
        } else {
            assert!(s(proof, "observed").contains(export));
            let checked = result?;
            let c: Candidate = serde_json::from_value(checked["candidate"].clone())?;
            f.h.validate_asset(&verify.run, &c, proof)?;
            let coordinator = reviewed(&f, verify, checked)?;
            let result = f.h.accept(&coordinator)?;
            f.h.finish(&coordinator, Ok(result))?;
            let sha = baseline(&f.repo)?.sha;
            assert_ne!(sha, base.sha);
            assert_eq!(tip(&f)?, sha);
            assert_eq!(crate::artifacts::digest(&f.repo.join(code))?, source_id);
            assert_eq!(crate::artifacts::digest(&f.repo.join(export))?, export_id);
            assert_eq!(f.h.snapshot()?["runs"][0]["user"], "required");
        }
        println!(
            "Coded {} {}",
            match check {
                "motion" => "animation",
                "audio" => "sound",
                _ => "artwork",
            },
            json!({"code":code,"objective":objective,"mode":mode,"runner":runner,"own":own,"declared":own.then_some(&declared),"actual":own.then_some(export),"source":source_id,"preview":export_id,"branch":baseline(&f.repo)?.sha,"remote":tip(&f)?,"base":base.sha})
        );
    }
    Ok(())
}

// Synthetic briefs captured during the five-worker desktop trial. Recreate
// the queue and Turn without opening a provider session or replaying output.
#[test]
fn mixed_auto_replays_five_native_briefs_with_and_without_constraints() -> Result<()> {
    let briefs = [
        (
            "crystal.obj",
            "Model an original 3D crystal from scratch in crystal.obj. Create one closed, faceted, convex crystal using consistently wound OBJ triangles with positive indices and no material references.",
            "Delivery.test_closed_crystal passes locally.",
            "persistent",
        ),
        (
            "comet.svg",
            "Draw an original comet from scratch in comet.svg using SVG paths and a simple gradient in the approved style. Give it a readable silhouette, explicit width and height of 64 by 64, no text and no external references.",
            "The comet-specific assertions in Delivery.test_art pass locally.",
            "persistent",
        ),
        (
            "tap.wav",
            "Create an original nonmusical SFX from scratch in tap.wav. Own both the inline Python standard-library synthesis code and its exported WAV, saving only tap.wav. Synthesize one 80 ms decaying noise click with 1764 frames of PCM 16-bit mono at 22050 Hz, without samples, melody or clipping.",
            "Delivery.test_tap passes locally.",
            "persistent",
        ),
        (
            "approved.svg",
            "Polish the already-good approved icon in approved.svg. Change only #117788 to #127788 and preserve every other byte.",
            "The resulting bytes equal the original bytes with only #117788 replaced by #127788.",
            "medium",
        ),
        (
            "helper.py",
            "Add supporting Python engineering code in helper.py consisting of one function clamp01(x) returning x clamped to [0,1].",
            "Delivery.test_helper passes locally with bytecode generation disabled.",
            "medium",
        ),
    ];
    for constrained in [false, true] {
        let (f, p) = Lab::project()?;
        fs::write(
            f.repo.join("approved.svg"),
            "<svg><rect fill='#117788'/></svg>",
        )?;
        commit(&f.repo, "approved.svg")?;
        let assignments = briefs
            .iter()
            .map(|(path, objective, check, _)| {
                let mut checks = vec![*check];
                if constrained {
                    checks.extend(["No new dependencies.", "Do not create any other files."]);
                }
                json!({"objective":objective,"paths":[path],"checks":checks})
            })
            .collect::<Vec<_>>();
        submit(
            &f,
            &p,
            json!({"mode":"swarm","count":5,"access":"write","assignments":assignments}),
        )?;
        let f = reopen(f)?;
        let mut seen = std::collections::HashSet::new();
        for _ in &briefs {
            let job = f.claim("implementer")?;
            let paths = plan::paths(&job.task);
            let (path, objective, _, expected) = briefs
                .iter()
                .copied()
                .find(|(name, ..)| paths.len() == 1 && *name == paths[0])
                .context("Missing planned export")?;
            assert!(seen.insert(path));
            assert_eq!(job.task["objective"], objective);
            assert_eq!(job.task["astra"], "auto");
            let persistent = expected == "persistent";
            assert_eq!(
                job.attempt["resolvedMode"],
                if persistent { "persistent" } else { "standard" }
            );
            assert_eq!(job.attempt["effort"].is_null(), persistent);
            let copy = isolate(&f.repo, &f.trees, &id(), &baseline(&f.repo)?, &paths)?;
            let turn = f.h.turn(&job, Some(&copy), true)?;
            assert_eq!(
                turn.mode.selector()?,
                expected,
                "{path}, constraints={constrained}"
            );
            if constrained {
                assert!(turn.text.contains("No new dependencies."));
            }
            println!(
                "Local brief {}",
                json!({"assignment":objective,"path":path,"constrained":constrained,"selector":turn.mode.selector()?,"effort":job.attempt["effort"]})
            );
            f.h.finish(
                &job,
                Ok(json!({"text":"Routing fixture. No live implementation."})),
            )?;
        }
        assert_eq!(seen.len(), 5);
    }
    Ok(())
}

#[test]
fn manual_selection_overrides_both_sides_of_constrained_assignment() -> Result<()> {
    let (f, p) = Lab::project()?;
    let brief = "Do not add dependencies but draw a new portrait from scratch.";
    submit(
        &f,
        &p,
        json!({"mode":"swarm","access":"write","count":2,
            "workerModes":{"1":"standard","2":"persistent"},"assignments":[
            {"objective":brief,"paths":["portrait.png"]},
            {"objective":"Do not create a new sprite but test the existing parser.","paths":["tests/test_sprite.py"]}
        ]}),
    )?;
    let f = reopen(f)?;
    for (mode, path) in [
        ("standard", "portrait.png"),
        ("persistent", "tests/test_sprite.py"),
    ] {
        let claim = f.claim("implementer")?;
        assert_eq!(claim.attempt["resolvedMode"], mode);
        assert_eq!(claim.attempt["effort"].is_null(), mode == "persistent");
        let tree = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &plan::paths(&claim.task),
        )?;
        let turn = f.h.turn(&claim, Some(&tree), true)?;
        if mode == "persistent" {
            assert_eq!(turn.mode.selector()?, "persistent");
        } else {
            assert_ne!(turn.mode.selector()?, "persistent");
            assert!(turn.text.contains(brief));
        }
        if mode == "standard" {
            finish_edits(&f, &claim, &[(path, "fixture")])?;
        }
    }
    Ok(())
}

#[test]
fn new_small_work_and_additive_steering_preserve_native_mode_on_retry() -> Result<()> {
    for (brief, steer, criteria) in [
        (
            "Do not add dependencies but draw a new portrait from scratch.",
            false,
            vec![],
        ),
        (
            "Draw a new small portrait in the approved style.",
            false,
            vec![],
        ),
        ("Draw an original portrait from scratch.", true, vec![]),
        (
            "Draw a new small portrait from scratch in the approved style. No new dependencies.",
            false,
            vec![],
        ),
        (
            "Draw a new small portrait from scratch in the approved style.",
            true,
            vec![
                "No new dependencies.",
                "Do not create tools.",
                "No new files outside art.",
            ],
        ),
    ] {
        let (f, p) = Lab::project()?;
        fs::write(f.repo.join("existing.svg"), "<svg><path/></svg>\n")?;
        commit(&f.repo, "existing.svg")?;
        submit(
            &f,
            &p,
            json!({"mode":"swarm","access":"write","count":2,"assignments":[
                {"objective":brief,"paths":["portrait.png"],"checks":criteria},
                {"objective":"Make a small adjustment to the approved icon.","paths":["existing.svg"]}
            ]}),
        )?;
        let initial = f.h.snapshot()?;
        let task = &initial["tasks"][0];
        assert_eq!(task["resolvedMode"], "persistent", "{brief}");
        if steer {
            let changed=f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":1,
                "action":{"kind":"send","text":"Also add tests","options":{"access":"write","route":"steer","target":task["id"]}}}))?)?;
            assert_eq!(changed["route"], "steer");
        }
        let artist = f.claim("implementer")?;
        assert_eq!(artist.task["id"], task["id"]);
        assert_eq!(artist.attempt["resolvedMode"], "persistent", "{brief}");
        assert!(artist.attempt["effort"].is_null());
        f.h.finish(&artist, Err(crate::codex::check_native(None).unwrap_err()))?;
        let polish = f.claim("implementer")?;
        assert_eq!(polish.attempt["resolvedMode"], "standard");
        finish_edits(&f, &polish, &[("existing.svg", "<svg/>\n")])?;
        let f = reopen(f)?;
        let mut available = json!({"authenticated":true,"supported":true,"available":[crate::codex::MODEL],"persistent":false});
        assert_eq!(f.h.wake_available(p.as_str().unwrap(), &available)?, 0);
        available["persistent"] = json!(true);
        assert_eq!(f.h.wake_available(p.as_str().unwrap(), &available)?, 1);
        let resumed = f.claim("implementer")?;
        assert_eq!(resumed.task["id"], task["id"]);
        assert_eq!(resumed.task["worker"], task["worker"]);
        assert!(resumed.attempt["effort"].is_null());
        let tree = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &plan::paths(&resumed.task),
        )?;
        let turn = f.h.turn(&resumed, Some(&tree), true)?;
        assert_eq!(turn.mode.selector()?, "persistent");
        assert!(turn.text.contains(brief));
        if steer {
            assert!(turn.text.contains("Also add tests"));
        }
    }
    Ok(())
}

#[test]
fn pending_completion_after_delivery_does_not_repeat_an_effect() -> Result<()> {
    let (f, base, _, _) = paired("")?;
    let verify = f.claim("verification")?;
    let checked = f.h.verify_candidate(&verify)?;
    let coordinator = reviewed(&f, verify, checked)?;
    let result = f.h.accept(&coordinator)?;
    let delivered = tip(&f)?;
    assert_ne!(base, delivered);
    assert_eq!(baseline(&f.repo)?.sha, delivered);
    let receipts = f.h.write(|tx| {
        tx.0.execute_batch(
            "CREATE TEMP TRIGGER fail_receipt_finish BEFORE UPDATE ON records
        WHEN NEW.collection='tasks' AND json_extract(NEW.body,'$.role')='coordinator'
        AND json_extract(NEW.body,'$.status')='completed'
        BEGIN SELECT RAISE(ABORT,'save after delivery'); END;",
        )?;
        tx.list("receipts")
    })?;
    for kind in ["integration", "push"] {
        assert_eq!(receipts.iter().filter(|r| r["kind"] == kind).count(), 1);
    }
    let fault = f.h.finish(&coordinator, Ok(result.clone())).unwrap_err();
    assert!(format!("{fault:#}").contains("save after delivery"));
    assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
    f.h.write(|tx| {
        tx.0.execute_batch("DROP TRIGGER fail_receipt_finish")?;
        Ok(())
    })?;
    f.h.tick()?;
    f.h.finish(&coordinator, Ok(result))?;
    f.h.tick()?;
    let f = reopen(f)?;
    f.h.write(|tx| {
        assert_eq!(
            tx.get("tasks", s(&coordinator.task, "id"))?["status"],
            "completed"
        );
        assert_eq!(
            tx.get("attempts", s(&coordinator.attempt, "id"))?["status"],
            "completed"
        );
        assert_eq!(tx.list("receipts")?, receipts);
        assert_eq!(
            tx.0.query_row("SELECT count(*) FROM leases", [], |row| row
                .get::<_, i64>(0))?,
            0
        );
        assert!(queue::claim(tx, 0)?.is_none());
        assert_eq!(
            tx.list("messages")?
                .iter()
                .filter(|m| m["role"] == "assistant")
                .count(),
            1
        );
        Ok(())
    })?;
    assert_eq!(baseline(&f.repo)?.sha, delivered);
    assert_eq!(tip(&f)?, delivered);
    println!(
        "Retained delivery {}",
        json!({"before":base,"after":delivered,"pushes":1,"integrations":1,"replies":1,"leases":0})
    );
    Ok(())
}

#[test]
fn ordinary_delivery_keeps_private_objective_out_of_both_histories() -> Result<()> {
    let (f, p) = Lab::project()?;
    remote(&f)?;
    let marker = "PersonalBriefAmberHeron";
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":format!("{marker} is private background.\nCreate only release.md."),
        "options":{"mode":"solo","access":"write","paths":["release.md"]}}}))?)?;
    contribute(&f, &[("release.md", "Documented change\n")])?;
    accept_pair(&f)?;
    let current = baseline(&f.repo)?.sha;
    assert_eq!(tip(&f)?, current);
    for repo in [f.repo.clone(), f._dir.path().join("private.git")] {
        let body = git(&repo, &["log", "-1", "--format=%B", &current])?;
        assert!(
            !body.contains(marker),
            "Private request leaked into history"
        );
        assert!(body.contains("release.md"));
        assert_eq!(
            git(&repo, &["show", &format!("{current}:release.md")])?.trim(),
            "Documented change"
        );
    }
    Ok(())
}

#[test]
fn auto_binds_plural_originals_to_native_creation_and_existing_polish_to_standard() -> Result<()> {
    for (brief, paths) in [
        (
            "Draw two small portraits in the approved style.",
            ["one.png", "two.png"],
        ),
        (
            "Paint 3 small icons using an approved palette.",
            ["icons.png", "more.png"],
        ),
        (
            "Make small sprites with the approved palette.",
            ["sprite.png", "other.png"],
        ),
        (
            "Design tiny portraits. Use only the accepted reference.",
            ["one.png", "extra.png"],
        ),
    ] {
        let (f, p) = Lab::project()?;
        fs::write(f.repo.join("accepted.svg"), "<svg/>")?;
        commit(&f.repo, "accepted.svg")?;
        let tasks = json!({"mode":"swarm","access":"write","count":2,"assignments":[
            {"objective":brief,"paths":paths},
            {"objective":"Make a small adjustment to the approved icon.","paths":["accepted.svg"]}
        ]});
        submit(&f, &p, tasks)?;
        let artist = f.claim("implementer")?;
        assert_eq!(artist.task["resolvedMode"], "persistent", "{brief}");
        assert!(artist.task["effort"].is_null() && artist.attempt["effort"].is_null());
        let tree = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &plan::paths(&artist.task),
        )?;
        assert_eq!(
            f.h.turn(&artist, Some(&tree), true)?.mode.selector()?,
            "persistent"
        );
        f.h.finish(&artist, Err(crate::codex::check_native(None).unwrap_err()))?;
        let edit = f.claim("implementer")?;
        let copy = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &plan::paths(&edit.task),
        )?;
        assert_eq!(edit.task["resolvedMode"], "standard");
        assert_eq!(
            f.h.turn(&edit, Some(&copy), true)?.mode.selector()?,
            "medium"
        );
        f.h.finish(&edit, Ok(json!({"text":"Routing check only."})))?;
        let f = reopen(f)?;
        let mut caps = json!({"authenticated":true,"supported":true,"available":[crate::codex::MODEL],"persistent":false});
        assert_eq!(f.h.wake_available(p.as_str().unwrap(), &caps)?, 0);
        assert!(f.h.write(|tx| queue::claim(tx, 0))?.is_none());
        caps["persistent"] = json!(true);
        assert_eq!(f.h.wake_available(p.as_str().unwrap(), &caps)?, 1);
        let retry = f.claim("implementer")?;
        assert_eq!(retry.task["worker"], artist.task["worker"]);
        assert_eq!(retry.attempt["resolvedMode"], "persistent");
        assert!(retry.attempt["effort"].is_null());
    }
    Ok(())
}

#[test]
fn interrupted_commit_records_history_without_reusing_stale_checkout_or_trust() -> Result<()> {
    for revoke in [false, true] {
        let (f, p) = Lab::project()?;
        remote(&f)?;
        let initial = tip(&f)?;
        submit(
            &f,
            &p,
            json!({"mode":"solo","access":"write","paths":["first.md"]}),
        )?;
        contribute(&f, &[("first.md", "reviewed change\n")])?;
        let validation = f.claim("verification")?;
        let output = f.h.verify_candidate(&validation)?;
        let j = reviewed(&f, validation, output)?;
        f.h.write(|tx| {
            tx.0.execute_batch(
                "CREATE TEMP TRIGGER stop_receipt BEFORE UPDATE ON records
              WHEN NEW.collection='effects' AND json_extract(NEW.body,'$.kind')='integration'
              AND json_extract(NEW.body,'$.status')='delivered'
              BEGIN SELECT RAISE(ABORT,'stop after branch advanced'); END;",
            )?;
            Ok(())
        })?;
        let failed = f.h.accept(&j).unwrap_err();
        assert!(
            format!("{failed:#}").contains("stop after branch advanced"),
            "{failed:#}"
        );
        let landed = baseline(&f.repo)?.sha;
        assert_ne!(initial, landed);
        fs::write(f.repo.join("first.md"), "later editor save\n")?;
        let project = p.as_str().unwrap();
        if revoke {
            f.h.set_trust(project, 2, false)?;
        }
        let f = reopen(f)?;
        let retry = |h: &Harness, token: &str| {
            h.apply(serde_json::from_value(
                json!({"id":token,"project":p,"chat":"fixture","branch":"primary","expected":1,
             "action":{"kind":"control","command":"retry","run":j.run["id"]}}),
            )?)
        };
        let status = |h: &Harness| {
            h.write(|tx| {
                Ok(tx
                    .scoped("effects", project, None)?
                    .into_iter()
                    .find(|e| e["kind"] == "integration")
                    .unwrap()["status"]
                    .clone())
            })
        };
        if revoke {
            assert_eq!(status(&f.h)?, "hold");
            assert!(retry(&f.h, &id()).is_err());
            f.h.set_trust(project, 3, true)?;
            let token = id();
            let receipt = retry(&f.h, &token)?;
            assert_eq!(receipt, retry(&f.h, &token)?);
        }
        assert_eq!(
            status(&f.h)?,
            "delivered",
            "Landed commit remained an active transfer"
        );
        f.h.write(|tx| {
            assert_eq!(
                tx.0.query_row("SELECT count(*) FROM leases", [], |row| row
                    .get::<_, i64>(0))?,
                0
            );
            for kind in ["reviews", "evidence"] {
                let rows = tx.scoped(kind, project, Some("fixture"))?;
                assert!(!rows.is_empty() && rows.iter().all(|row| row["status"] == "stale"));
            }
            assert!(
                tx.scoped("approvals", project, Some("fixture"))?
                    .iter()
                    .any(|row| row["operation"] == "integrate" && row["status"] == "superseded")
            );
            Ok(())
        })?;
        let f = reopen(f)?;
        f.h.write(|tx| {
            let r = tx.get("runs", s(&j.run, "id"))?;
            assert_eq!(r["commit"], landed);
            assert_ne!(r["technical"], "verified");
            assert!(
                r["testedWorkspace"].is_null()
                    && r["testedTree"].is_null()
                    && r["reviewedAssets"].is_null()
            );
            assert!(!s(&r, "reason").contains("Verified and integrated"));
            assert_eq!(
                tx.list("receipts")?
                    .iter()
                    .filter(|v| v["kind"] == "integration" && v["commit"] == landed)
                    .count(),
                1
            );
            assert!(
                !tx.list("effects")?
                    .iter()
                    .any(|v| v["kind"] == "push" && yes(v, "allowed"))
            );
            assert!(queue::claim(tx, 0)?.is_none());
            Ok(())
        })?;
        f.h.retry_pushes(now() + 5000)?;
        assert_eq!(tip(&f)?, initial);
        assert_eq!(baseline(&f.repo)?.sha, landed);
        f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"next","branch":"next-branch","expected":0,
             "action":{"kind":"send","text":"Create only second.md.","options":{"mode":"solo","access":"write","paths":["second.md"]}}}))?)?;
        contribute(&f, &[("second.md", "next revision\n")])?;
        accept_pair(&f)?;
        let last = baseline(&f.repo)?.sha;
        assert_ne!(last, landed);
        assert_eq!(git(&f.repo, &["rev-parse", "HEAD^"])?.trim(), landed);
        assert_eq!(git(&f.repo, &["rev-parse", "HEAD^^"])?.trim(), initial);
        assert_eq!(
            fs::read_to_string(f.repo.join("first.md"))?,
            "later editor save\n"
        );
        assert_eq!(
            tip(&f)?,
            initial,
            "Push carried an unverified earlier commit"
        );
    }
    Ok(())
}

#[test]
fn encoded_windows_settings_stop_before_collection_and_history_delivery() -> Result<()> {
    for (big, structured) in [(false, false), (true, false), (false, true), (true, true)] {
        let (f, _) = Lab::project()?;
        remote(&f)?;
        let initial = tip(&f)?;
        let file = if structured {
            "settings.json"
        } else {
            "settings.ini"
        };
        let mut tree = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &[file.into()],
        )?;
        let value = "sample-otter-457";
        let input = if structured {
            format!("\u{feff}{{\"password\" \r\n: \r\n    \"{value}\"}}")
        } else {
            format!("\u{feff}[test]\r\npassword={value}\r\n")
        };
        let bytes = input
            .encode_utf16()
            .flat_map(|w| {
                if big {
                    w.to_be_bytes()
                } else {
                    w.to_le_bytes()
                }
            })
            .collect::<Vec<_>>();
        fs::write(tree.path.join(file), &bytes)?;
        let error = collect(&mut tree)
            .err()
            .context("Encoded input reached staging")?;
        assert!(!format!("{error:#}").contains(value));
        assert!(
            git(&tree.path, &["diff", "--cached", "--name-only"])?
                .trim()
                .is_empty()
        );
        fs::write(f.repo.join(file), &bytes)?;
        commit(&f.repo, file)?;
        fs::remove_file(f.repo.join(file))?;
        commit(&f.repo, file)?;
        let after = baseline(&f.repo)?.sha;
        let failure = integration::push(&f.repo, &integration::destination(&f.repo)?, &after)
            .err()
            .context("Deleted private input reached history delivery")?;
        assert!(!format!("{failure:#}").contains(value));
        assert_eq!(tip(&f)?, initial);
        assert_eq!(baseline(&f.repo)?.sha, after);
    }
    Ok(())
}

#[test]
fn ordinary_program_text_round_trips_and_filtered_input_is_held_before_send() -> Result<()> {
    let (f, p) = Lab::project()?;
    let req = |action: Value| {
        serde_json::from_value(
            json!({"id":id(),"project":p,"chat":"dev","branch":"primary","expected":0,"action":action}),
        )
    };
    let text = "  Improve basic accessibility before changing the layout.\nWrite basic documentation.\n  let token = next_token();\nconst secret = settings.secret;\ntype Request = { authorization: string; token: string };\nconst apiKey = process.env.API_KEY;\n";
    let draft = |v: &str, stamp: i32| {
        req(json!({"kind":"draft","text":v,"selection":[0,0],"attachments":[],"stamp":stamp}))
    };
    let send =
        |v: &str| req(json!({"kind":"send","text":v,"options":{"mode":"solo","access":"read"}}));
    f.h.apply(draft(text, 1)?)?;
    let f = reopen(f)?;
    assert_eq!(f.h.snapshot()?["drafts"][0]["text"], text);
    let fake = "sample-otter-457";
    for (stamp, protected) in [
        format!("password={fake}"),
        format!("{{\"password\" \n :\r\n \"{fake}\"}}"),
        format!("Authorization: Basic {fake}"),
    ]
    .into_iter()
    .enumerate()
    {
        f.h.apply(draft(&protected, 2 + stamp as i32)?)?;
        let error =
            f.h.apply(send(&protected)?)
                .expect_err("Silently submitted filtered content");
        assert!(error.to_string().contains("before sending") && !error.to_string().contains(fake));
        let state = f.h.snapshot()?;
        assert!(state["runs"].as_array().unwrap().is_empty() && !state.to_string().contains(fake));
        assert!(s(&state["drafts"][0], "text").contains("[redacted]"));
    }
    let f = reopen(f)?;
    assert!(!f.h.snapshot()?.to_string().contains(fake));
    f.h.apply(draft(text, 6)?)?;
    f.h.apply(send(text)?)?;
    let f = reopen(f)?;
    let snapshot = f.h.snapshot()?;
    assert_eq!(snapshot["messages"][0]["text"], text);
    let j = f.claim("assistant")?;
    assert_eq!(j.run["objective"], text);
    assert!(f.h.turn(&j, None, false)?.text.contains(text));
    Ok(())
}

#[test]
fn proactive_original_and_documentation_keep_separate_obligations_after_restart() -> Result<()> {
    for export in [false, true] {
        let (f, p) = Lab::project()?;
        for path in ["docs", "art"] {
            fs::create_dir_all(f.repo.join(path))?;
            let keep = format!("{path}/readme.txt");
            fs::write(f.repo.join(&keep), "Example folder\n")?;
            commit(&f.repo, &keep)?;
        }
        if !export {
            fs::write(f.repo.join("art/comet.svg"), "placeholder")?;
            commit(&f.repo, "art/comet.svg")?;
        }
        remote(&f)?;
        let original = tip(&f)?;
        let goal = |change: Value| -> Result<Value> {
            f.h.apply_checked(serde_json::from_value(json!({"id":id(),"project":p,"chat":"goals","branch":"main","expected":0,"action":{"kind":"goal","change":change}}))?,true)
        };
        goal(
            json!({"op":"configure","enabled":true,"allowed":["creative"],"within":["art","docs"],"boundaries":"Keep the rest of the project unchanged."}),
        )?;
        goal(
            json!({"op":"save","objective":"Create an original comet icon from scratch and write documentation for its use. Use 2 workers.","paths":["art/comet.svg","docs/usage.md"],"category":"creative","priority":"normal","checks":["visual","diff"]}),
        )?;
        assert_eq!(
            f.h.write(|tx| crate::background::goals::dispatch(tx, now()))?,
            1
        );
        let snap = f.h.snapshot()?;
        let initial = snap["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["role"] == "implementer")
            .collect::<Vec<_>>();
        assert_eq!(initial.len(), 2);
        assert_ne!(initial[0]["objective"], initial[1]["objective"]);
        assert_ne!(initial[0]["criteria"], initial[1]["criteria"]);
        // This test profile explicitly opts into automatic recovery of assigned goals.
        f.h.write(|tx| {
            let mut g = tx.get("settings", "global")?;
            g["resumeProactive"] = json!(true);
            tx.put("settings", &g)
        })?;
        let f = reopen(f)?;
        let base = baseline(&f.repo)?;
        for _ in 0..2 {
            let j = f.claim("implementer")?;
            let owned = plan::paths(&j.task);
            let artist = owned == ["art/comet.svg"];
            assert_eq!(
                j.attempt["resolvedMode"],
                if artist { "persistent" } else { "standard" }
            );
            let mut tree = isolate(&f.repo, &f.trees, &id(), &base, &owned)?;
            let turn = f.h.turn(&j, Some(&tree), true)?;
            assert_eq!(turn.mode.selector()? == "persistent", artist);
            assert_eq!(turn.text.contains("directly renderable export"), artist);
            if artist {
                if export {
                    fs::write(
                        tree.path.join(&owned[0]),
                        r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><path fill="orange" d="M4 24L58 2L28 46Z"/></svg>"#,
                    )?;
                } else {
                    fs::remove_file(tree.path.join(&owned[0]))?;
                }
            } else {
                assert_eq!(owned, ["docs/usage.md"]);
                fs::write(
                    tree.path.join(&owned[0]),
                    "Use the comet icon in the toolbar.\n",
                )?;
            }
            let patch = collect(&mut tree)?;
            f.h.write(|tx| {
                let mut run = tx.get("runs", s(&j.run, "id"))?;
                run["base"] = json!(base);
                tx.put("runs", &run)
            })?;
            f.h.finish(&j, Ok(json!({"text":"Assigned output only","patch":patch})))?;
        }
        let verify = f.claim("verification")?;
        let result = f.h.verify_candidate(&verify);
        if export {
            let coordinator = reviewed(&f, verify, result?)?;
            let outcome = f.h.accept(&coordinator)?;
            f.h.finish(&coordinator, Ok(outcome))?;
            assert_ne!(tip(&f)?, original);
            assert_eq!(baseline(&f.repo)?.sha, tip(&f)?);
            assert!(f.repo.join("docs/usage.md").exists() && f.repo.join("art/comet.svg").exists());
        } else {
            assert!(
                result.is_err() || result?.get("candidate").is_none(),
                "Missing export accepted"
            );
            let records = f.h.write(|tx| tx.list("evidence"))?;
            assert!(
                records
                    .iter()
                    .any(|e| e["kind"] == "visual-export" && e["status"] == "missing")
            );
            assert_eq!(tip(&f)?, original);
            assert_eq!(baseline(&f.repo)?.sha, original);
        }
    }
    Ok(())
}

pub(super) fn edit_goal(f: &Lab, p: &Value, change: Value) -> Result<Value> {
    f.h.apply_checked(serde_json::from_value(json!({"id":id(),"project":p,"chat":"goals","branch":"main","expected":0,"action":{"kind":"goal","change":change}}))?,true)
}

#[test]
fn goal_text_is_authorized_unchanged_or_held_without_a_job() -> Result<()> {
    let (f, p) = Lab::project()?;
    let raw = "example-lagoon-1243";
    let secret = format!("{{\"password\"\r\n:\n  \"{raw}\"}}");
    let config = |boundaries: &str| json!({"op":"configure","enabled":true,"allowed":["creative"],"within":["docs"],"boundaries":boundaries});
    let goal = |objective: &str, check: &str| json!({"op":"save","category":"creative","priority":"normal","objective":objective,"paths":["docs/start.md"],"checks":[check]});
    let ordinary = "  Improve basic accessibility before changing the layout.\n";
    let boundaries = "Allow only basic documentation work. Preserve all instructions.\n";
    let refused = |change| -> Result<()> {
        let err = edit_goal(&f, &p, change).expect_err("Changed an authorized instruction.");
        assert!(!err.to_string().contains(raw));
        let state = f.h.snapshot()?;
        assert!(!state.to_string().contains(raw));
        assert!(state["goals"].as_array().unwrap().is_empty());
        assert_eq!(
            f.h.write(|tx| crate::background::goals::dispatch(tx, now()))?,
            0
        );
        Ok(())
    };
    refused(config(&secret))?;
    edit_goal(&f, &p, config(boundaries))?;
    refused(goal(&secret, "diff"))?;
    refused(goal(ordinary, &secret))?;
    refused(goal(&format!("Authorization: Basic {raw}"), "diff"))?;
    edit_goal(&f, &p, goal(ordinary, "diff"))?;
    let f = reopen(f)?;
    // Proactive work pauses on restart until the user explicitly resumes it.
    assert_eq!(
        f.h.write(|tx| crate::background::goals::dispatch(tx, now()))?,
        0
    );
    f.h.write(|tx| {
        let mut g = tx.get("settings", "global")?;
        g["pauseProactive"] = json!(false);
        tx.put("settings", &g)
    })?;
    let snapshot = f.h.snapshot()?;
    assert_eq!(snapshot["goals"][0]["objective"], ordinary);
    assert_eq!(
        f.h.project(p.as_str().unwrap())?["proactivePolicy"]["boundaries"],
        boundaries
    );
    assert_eq!(
        f.h.write(|tx| crate::background::goals::dispatch(tx, now()))?,
        1
    );
    let j = f.claim("implementer")?;
    let tree = isolate(
        &f.repo,
        &f.trees,
        &id(),
        &baseline(&f.repo)?,
        &plan::paths(&j.task),
    )?;
    let turn = f.h.turn(&j, Some(&tree), true)?;
    assert!(
        turn.text.contains(ordinary) && turn.text.contains(boundaries) && !turn.text.contains(raw)
    );
    Ok(())
}

pub(super) const COMET: &str = "Create an original comet icon from scratch in art/comet.svg";
pub(super) const POLISH: &str = "polish the already-good approved icon in art/approved.svg";
fn submit_paths(
    f: &Lab,
    p: &Value,
    brief: &str,
    paths: &[&str],
    count: usize,
    modes: Value,
) -> Result<()> {
    let options =
        json!({"mode":"swarm","access":"write","count":count,"paths":paths,"workerModes":modes});
    f.h.apply(serde_json::from_value(
        json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":brief,"options":options}}),
    )?)?;
    Ok(())
}

#[test]
fn shared_visual_goal_scopes_turns_after_restart_and_capacity_hold() -> Result<()> {
    let (f, p) = Lab::project()?;
    fs::create_dir_all(f.repo.join("art"))?;
    fs::write(f.repo.join("art/approved.svg"), "<svg/>")?;
    commit(&f.repo, "art/approved.svg")?;
    edit_goal(
        &f,
        &p,
        json!({"op":"configure","enabled":true,"allowed":["creative"],"within":["art"],"boundaries":"Preserve the rest of this project."}),
    )?;
    let objective = format!("{COMET} and {POLISH}. Use 2 workers.");
    edit_goal(
        &f,
        &p,
        json!({"op":"save","objective":objective,"paths":["art/comet.svg","art/approved.svg"],"category":"creative","priority":"normal","checks":["diff","Check the shape in art/comet.svg","Keep colors in art/approved.svg"]}),
    )?;
    assert_eq!(
        f.h.write(|tx| crate::background::goals::dispatch(tx, now()))?,
        1
    );
    f.h.write(|tx| {
        let mut g = tx.get("settings", "global")?;
        g["resumeProactive"] = json!(true);
        tx.put("settings", &g)
    })?;
    let f = reopen(f)?;
    for (path, brief, selector, check, other) in [
        (
            "art/comet.svg",
            COMET,
            "persistent",
            "Check the shape",
            POLISH,
        ),
        ("art/approved.svg", POLISH, "medium", "Keep colors", COMET),
    ] {
        let j = f.claim("implementer")?;
        assert_eq!(plan::paths(&j.task), [path]);
        assert_eq!(j.task["objective"], brief);
        let tree = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &plan::paths(&j.task),
        )?;
        let turn = f.h.turn(&j, Some(&tree), true)?;
        assert_eq!(turn.mode.selector()?, selector);
        let own = turn
            .text
            .split_once("overrides general distribution instructions: ")
            .unwrap()
            .1;
        assert!(own.contains(brief) && own.contains(check) && !own.contains(other));
        assert_ne!(own.contains("Check the shape"), own.contains("Keep colors"));
        assert!(turn.text.contains("Preserve the rest of this project."));
        if selector == "persistent" {
            f.h.finish(
                &j,
                Err(crate::codex::provider_error(
                    "Persistent Astra capacity is temporarily unavailable",
                )),
            )?;
            assert!(f.h.write(|tx| tx.find("capacity", "persistent"))?.is_some());
        }
    }
    Ok(())
}

#[test]
fn path_only_turns_follow_named_owners_in_reverse_and_honor_manual_modes() -> Result<()> {
    for manual in [false, true] {
        let (f, p) = Lab::project()?;
        fs::create_dir_all(f.repo.join("art"))?;
        fs::write(f.repo.join("art/approved.svg"), "<svg/>")?;
        commit(&f.repo, "art/approved.svg")?;
        let third = "draw a new moon icon from scratch in art/unapproved.svg";
        let modes = if manual {
            json!({"1":"persistent","2":"standard"})
        } else {
            json!({})
        };
        let order = ["art/approved.svg", "art/comet.svg", "art/unapproved.svg"];
        submit_paths(
            &f,
            &p,
            &format!("{third}, {POLISH} and {COMET}."),
            &order,
            3,
            modes,
        )?;
        let f = reopen(f)?;
        for (i, expected) in [POLISH, COMET, third].iter().enumerate() {
            let j = f.claim("implementer")?;
            assert_eq!(plan::paths(&j.task), [order[i]]);
            assert_eq!(j.task["objective"], *expected);
            let tree = isolate(
                &f.repo,
                &f.trees,
                &id(),
                &baseline(&f.repo)?,
                &plan::paths(&j.task),
            )?;
            let turn = f.h.turn(&j, Some(&tree), true)?;
            let persistent = if manual { i != 1 } else { i != 0 };
            assert_eq!(
                turn.mode.selector()?,
                if persistent { "persistent" } else { "medium" }
            );
            assert_eq!(j.attempt["effort"].is_null(), persistent);
            finish_edits(&f, &j, &[(order[i], "<svg>fixture</svg>")])?;
        }
    }
    Ok(())
}

#[test]
fn path_only_coded_art_keeps_source_export_and_support_separate() -> Result<()> {
    for with_export in [false, true] {
        let (f, p) = Lab::project()?;
        let mut paths = vec!["draw.py", "tools.py"];
        let mut paint = "Draw an original portrait from scratch using Pillow in draw.py".to_owned();
        if with_export {
            paint.push_str(" with output preview.png");
            paths.push("preview.png");
        }
        let support = "refactor the existing command parser in tools.py";
        submit_paths(
            &f,
            &p,
            &format!("{paint} and {support}."),
            &paths,
            2,
            json!({}),
        )?;
        let artist = f.claim("implementer")?;
        assert_eq!(artist.task["objective"], paint);
        assert_eq!(
            plan::paths(&artist.task).contains(&"preview.png".into()),
            with_export
        );
        let tree = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &plan::paths(&artist.task),
        )?;
        let turn = f.h.turn(&artist, Some(&tree), true)?;
        assert_eq!(turn.mode.selector()?, "persistent");
        assert!(turn.text.contains("directly renderable export"));
        finish_edits(&f, &artist, &[("draw.py", "# fixture")])?;
        let helper = f.claim("implementer")?;
        assert_eq!(helper.task["objective"], support);
        let tree = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &plan::paths(&helper.task),
        )?;
        let turn = f.h.turn(&helper, Some(&tree), true)?;
        assert_eq!(turn.mode.selector()?, "medium");
        assert!(!turn.text.contains("directly renderable export"));
    }
    Ok(())
}

#[test]
fn ambiguous_path_only_work_requires_a_complete_scoped_plan() -> Result<()> {
    let (f, p) = Lab::project()?;
    let brief = "Draw a new original icon and polish the previously approved one.";
    let (other, project) = Lab::project()?;
    submit_paths(
        &other,
        &project,
        "Draw new icons from scratch in a.svg and b.svg.",
        &["a.svg", "b.svg"],
        2,
        json!({}),
    )?;
    other.claim("planner")?;
    submit_paths(
        &f,
        &p,
        brief,
        &["a.svg", "b.svg"],
        2,
        json!({"1":"standard"}),
    )?;
    let f = reopen(f)?;
    let j = f.claim("planner")?;
    let turn = f.h.turn(&j, None, true)?;
    assert!(
        turn.text.contains("a.svg")
            && turn.text.contains("b.svg")
            && turn.text.contains("exactly once")
    );
    let proposal = |a: &str, b: &str| json!({"tasks":[{"objective":"Draw a new original icon","paths":[a]},{"objective":"Polish the approved icon","paths":[b]}]});
    for invalid in [
        json!({"answer":"done"}),
        proposal("a.svg", "other.svg"),
        proposal("a.svg", "a.svg"),
        proposal("b.svg", "a.svg"),
        json!({"tasks":[{"objective":brief,"paths":["a.svg"]},{"objective":brief,"paths":["b.svg"]}]}),
        json!({"tasks":[{"objective":brief,"paths":["a.svg","b.svg"]}]}),
    ] {
        assert!(
            f.h.write(|tx| crate::scheduler::worker::complete_plan(
                tx,
                &j.task,
                &mut j.run.clone(),
                &mut json!({"text":invalid.to_string()})
            ))
            .is_err()
        );
        assert_eq!(f.h.write(|tx| plan::for_run(tx, &j.run))?.len(), 1);
    }
    f.h.finish(
        &j,
        Ok(json!({"text":proposal("a.svg","b.svg").to_string()})),
    )?;
    let author = f.claim("implementer")?;
    assert_eq!(plan::paths(&author.task), ["a.svg"]);
    assert_eq!(author.attempt["resolvedMode"], "standard");
    Ok(())
}

#[test]
fn explicit_asset_cleanup_checks_absence_references_and_runtime_before_delivery() -> Result<()> {
    for (path, request, referenced, python) in [
        (
            "old.svg",
            "Delete the obsolete SVG old.svg with no replacement.",
            false,
            false,
        ),
        ("unused.wav", "Remove unused.wav.", false, true),
        ("old.svg", "Remove old.svg.", true, false),
        (
            "unused.wav",
            "Delete the obsolete sound file unused.wav.",
            true,
            false,
        ),
    ] {
        let (f, p) = Lab::project()?;
        fs::write(f.repo.join(path), "outdated asset")?;
        commit(&f.repo, path)?;
        if referenced {
            let mention = format!("loads res://{}", path.to_ascii_uppercase());
            let bytes = if path.ends_with("wav") {
                mention.encode_utf16().flat_map(u16::to_le_bytes).collect()
            } else {
                mention.into_bytes()
            };
            fs::write(f.repo.join("rules.txt"), bytes)?;
            commit(&f.repo, "rules.txt")?;
        }
        if python {
            fs::create_dir(f.repo.join("tests"))?;
            fs::write(
                f.repo.join("tests/test_inventory.py"),
                "import unittest\nfrom pathlib import Path\nclass Files(unittest.TestCase):\n    def test_assets(self):\n        self.assertEqual(list(Path('.').glob('*.wav')), [])\n",
            )?;
            commit(&f.repo, "tests/test_inventory.py")?;
        }
        remote(&f)?;
        let old = tip(&f)?;
        submit_paths(&f, &p, request, &[path], 1, json!({}))?;
        let job = f.claim("implementer")?;
        assert_eq!(job.attempt["resolvedMode"], "standard");
        let base = baseline(&f.repo)?;
        let mut tree = isolate(&f.repo, &f.trees, &id(), &base, &plan::paths(&job.task))?;
        fs::remove_file(tree.path.join(path))?;
        let patch = collect(&mut tree)?;
        f.h.write(|tx| {
            let mut r = tx.get("runs", s(&job.run, "id"))?;
            r["base"] = json!(base);
            tx.put("runs", &r)
        })?;
        f.h.finish(
            &job,
            Ok(json!({"text":"Removed obsolete file","patch":patch})),
        )?;
        let verify = f.claim("verification")?;
        let result = f.h.verify_candidate(&verify);
        let evidence = f.h.write(|tx| tx.list("evidence"))?;
        let absent = evidence
            .iter()
            .find(|e| e["kind"] == "asset-removal")
            .context("Missing explicit deletion check")?;
        if referenced {
            assert_ne!(absent["status"], "passed");
            assert!(result.is_err() || result?.get("candidate").is_none());
            assert_eq!(old, tip(&f)?);
            assert!(f.repo.join(path).exists());
        } else {
            assert_eq!(absent["status"], "passed");
            assert_eq!(
                evidence
                    .iter()
                    .any(|e| e["kind"] == "runtime-python" && e["status"] == "passed"),
                python
            );
            let accept = reviewed(&f, verify, result?)?;
            let accepted = f.h.accept(&accept)?;
            f.h.finish(&accept, Ok(accepted))?;
            assert_ne!(old, tip(&f)?);
            assert_eq!(baseline(&f.repo)?.sha, tip(&f)?);
            assert!(!f.repo.join(path).exists());
        }
    }
    Ok(())
}

type PrivateConfigSample = (&'static str, &'static str, &'static [&'static str]);

fn private_config_samples() -> [PrivateConfigSample; 6] {
    [
        (
            "config.py",
            r#"password = """synthetic-private-value""""#,
            &["synthetic-private-value"],
        ),
        ("settings.ini", "password=River(Blue)42", &["River(Blue)42"]),
        (
            "service.yaml",
            "password: \"\n  synthetic-private-value\"",
            &["synthetic-private-value"],
        ),
        (
            "client.yml",
            "client_secret: 'first\r\n  continued-private-value'",
            &["continued-private-value"],
        ),
        (
            "paired.yaml",
            "password: 'first-private-marker\\'\nclient_secret: 'first\n  continued-private-value'",
            &["first-private-marker", "continued-private-value"],
        ),
        (
            "escaped.py",
            r"password = 'source-private-marker\',part=continued-private-value'",
            &["source-private-marker", "continued-private-value"],
        ),
    ]
}
#[test]
fn private_config_drafts_files_prompts_and_submissions() -> Result<()> {
    for (name, line, values) in private_config_samples() {
        let clean = |s: &str| values.iter().all(|value| !s.contains(value));
        let (f, p) = Lab::project()?;
        let req = |action: Value| {
            serde_json::from_value(
                json!({"id":id(),"project":p,"chat":"dev","branch":"primary","expected":0,"action":action}),
            )
        };
        let input = format!("Public fixture\n{line}\nPublic ending\n");
        let mut attachments = vec![];
        for raw in [
            input.as_bytes().to_vec(),
            format!("\u{feff}{input}")
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
            format!("\u{feff}{input}")
                .encode_utf16()
                .flat_map(u16::to_be_bytes)
                .collect(),
        ] {
            let chip = f.h.store_file(p.as_str().unwrap(), name, raw.as_slice())?;
            let object = fs::read_to_string(f.h.object(p.as_str().unwrap(), s(&chip, "id"))?)?;
            assert!(clean(&chip.to_string()) && clean(&object));
            assert!(object.contains("[redacted]") && object.contains("Public ending"));
            attachments.push(chip);
        }
        for wide in [
            input
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
            input.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        ] {
            assert!(
                f.h.store_file(p.as_str().unwrap(), name, wide.as_slice())
                    .is_err()
            );
        }
        attachments.truncate(1);
        f.h.apply(req(json!({"kind":"draft","text":input,"selection":[0,0],"attachments":attachments,"stamp":1}))?)?;
        let f = reopen(f)?;
        let state = f.h.snapshot()?;
        assert!(s(&state["drafts"][0], "text").contains("[redacted]") && clean(&state.to_string()));
        let send = |v: &str| {
            req(
                json!({"kind":"send","text":v,"attachments":attachments,"options":{"mode":"solo","access":"read"}}),
            )
        };
        let error =
            f.h.apply(send(&input)?)
                .expect_err("Private material was submitted");
        assert!(error.to_string().contains("before sending") && clean(&error.to_string()));
        assert!(f.h.snapshot()?["runs"].as_array().unwrap().is_empty());
        f.h.apply(send("Read the public fixture.")?)?;
        let f = reopen(f)?;
        let j = f.claim("assistant")?;
        let prompt = f.h.turn(&j, None, false)?.text;
        assert!(
            prompt.contains("Public ending") && prompt.contains("[redacted]") && clean(&prompt)
        );
        assert!(clean(&f.h.snapshot()?.to_string()));
    }
    Ok(())
}

#[test]
fn private_config_patches_and_deleted_history_stop_at_both_windows_boundaries() -> Result<()> {
    for big in [false, true] {
        for (file, input, values) in private_config_samples() {
            let clean = |s: &str| values.iter().all(|value| !s.contains(value));
            let (f, _) = Lab::project()?;
            remote(&f)?;
            let initial = tip(&f)?;
            let mut tree = isolate(
                &f.repo,
                &f.trees,
                &id(),
                &baseline(&f.repo)?,
                &[file.into()],
            )?;
            let bytes = format!("\u{feff}{}\r\n{input}\r\n", " ".repeat(34809))
                .encode_utf16()
                .flat_map(|w| {
                    if big {
                        w.to_be_bytes()
                    } else {
                        w.to_le_bytes()
                    }
                })
                .collect::<Vec<_>>();
            fs::write(tree.path.join(file), &bytes)?;
            let error = collect(&mut tree)
                .err()
                .context("Encoded input reached staging")?;
            assert!(clean(&format!("{error:#}")));
            assert!(
                git(&tree.path, &["diff", "--cached", "--name-only"])?
                    .trim()
                    .is_empty()
            );
            fs::write(f.repo.join(file), &bytes)?;
            commit(&f.repo, file)?;
            fs::remove_file(f.repo.join(file))?;
            commit(&f.repo, file)?;
            let after = baseline(&f.repo)?.sha;
            let failure = integration::push(&f.repo, &integration::destination(&f.repo)?, &after)
                .err()
                .context("Deleted private input reached history delivery")?;
            assert!(clean(&format!("{failure:#}")));
            assert_eq!(tip(&f)?, initial);
            assert_eq!(baseline(&f.repo)?.sha, after);
        }
    }
    Ok(())
}

#[test]
fn saved_proactive_criteria_require_an_independent_finding_per_line() -> Result<()> {
    const TEXT: &str = "The setup guide explains offline startup";
    const SECOND: &str = "The setup guide names the menu command";
    const PATH: &str = "docs/setup.md";
    for (checks, complete) in [
        (vec![TEXT], true),
        (vec!["diff"], true),
        (vec![TEXT, "diff", SECOND], true),
        (vec![TEXT, "diff"], false),
    ] {
        let (f, p) = Lab::project()?;
        fs::create_dir_all(f.repo.join("docs"))?;
        fs::write(f.repo.join(PATH), "Setup\n")?;
        commit(&f.repo, PATH)?;
        remote(&f)?;
        let original = tip(&f)?;
        edit_goal(
            &f,
            &p,
            json!({"op":"configure","enabled":true,"allowed":["documentation"],"within":["docs"],"boundaries":"Only update the setup guide."}),
        )?;
        edit_goal(
            &f,
            &p,
            json!({"op":"save","category":"documentation","priority":"normal","objective":"Update the setup guide.","paths":[PATH],"checks":checks}),
        )?;
        f.h.write(|tx| {
            let mut settings = tx.get("settings", "global")?;
            settings["resumeProactive"] = json!(true);
            tx.put("settings", &settings)
        })?;
        let f = reopen(f)?;
        assert_eq!(
            f.h.write(|tx| crate::background::goals::dispatch(tx, now()))?,
            1
        );
        let f = reopen(f)?;
        let job = f.claim("implementer")?;
        assert_eq!(job.run["options"]["checks"], json!(checks));
        let tree = isolate(
            &f.repo,
            &f.trees,
            &id(),
            &baseline(&f.repo)?,
            &plan::paths(&job.task),
        )?;
        let turn = f.h.turn(&job, Some(&tree), true)?;
        assert!(checks.iter().all(|line| turn.text.contains(line)));
        let body = if complete {
            "Setup\nSelect File > Open Offline to start without a connection.\n"
        } else {
            "Setup\nConnect to the internet to start.\n"
        };
        fs::write(tree.path.join(PATH), body)?;
        let mut tree = tree;
        let patch = collect(&mut tree)?;
        f.h.write(|tx| {
            let mut run = tx.get("runs", s(&job.run, "id"))?;
            run["base"] = json!(tree.base);
            tx.put("runs", &run)
        })?;
        f.h.finish(
            &job,
            Ok(json!({"text":"Updated setup instructions.","patch":patch})),
        )?;
        let verify = f.claim("verification")?;
        let verified = f.h.verify_candidate(&verify)?;
        let c: crate::integration::Candidate =
            serde_json::from_value(verified["candidate"].clone())?;
        f.h.finish(&verify, Ok(verified))?;
        let critic = f.claim("critic")?;
        let turn = f.h.turn(&critic, None, false)?;
        let required =
            f.h.write(|tx| Ok(tx.get("tasks", s(&verify.task, "id"))?["criteria"].clone()))?;
        assert!(required.as_array().unwrap().contains(&json!("diff")));
        assert!(!required.to_string().contains(TEXT) && !required.to_string().contains(SECOND));
        let prose = checks
            .iter()
            .copied()
            .filter(|line| *line != "diff")
            .collect::<Vec<_>>();
        assert!(prose.iter().all(|line| turn.text.contains(line)));
        assert_eq!(turn.text.contains("criterionReviews"), !prose.is_empty());
        let observed = fs::read_to_string(turn.cwd.join(PATH))?;
        let pass = observed.contains("File > Open Offline");
        let findings=prose.iter().map(|line|json!({"criterion":line,"path":PATH,"passed":pass,"observed":observed.trim()})).collect::<Vec<_>>();
        let mut review = json!({"tree":c.tree,"verdict":"accept","observations":"docs/setup.md was checked against the requested setup workflow.","issues":[],"checks":required});
        let record = |review: &Value| {
            f.h.record_review(
                &critic,
                &json!({"text":review.to_string(),"thread":"fixture"}),
                turn.images.len(),
            )
        };
        if !prose.is_empty() {
            assert!(record(&review).is_err(), "Accepted missing assessment");
            review["criterionReviews"] = json!(findings);
            let mut stale = review.clone();
            stale["criterionReviews"][0]["criterion"] = json!("A different goal");
            assert!(record(&stale).is_err());
            stale = review.clone();
            stale["criterionReviews"][0]["path"] = json!("docs/unrelated.md");
            assert!(record(&stale).is_err());
        }
        if !pass {
            assert!(record(&review).is_err(), "Negative assessment was accepted");
            review["verdict"] = json!("reject");
            review["issues"] =
                json!(["docs/setup.md requires a connection and omits offline startup."]);
            assert!(record(&review).is_err());
            assert!(
                f.h.write(|tx| tx.list("reviews"))?
                    .iter()
                    .any(|r| r["verdict"] == "reject")
            );
            assert_eq!(tip(&f)?, original);
            assert_eq!(baseline(&f.repo)?.sha, original);
            let repair = f.claim("implementer")?;
            assert_eq!(plan::paths(&repair.task), [PATH]);
            assert_eq!(repair.run["options"]["checks"], json!(checks));
            continue;
        }
        let stored = record(&review)?;
        f.h.finish(
            &critic,
            Ok(json!({"text":"Reviewed setup.","review":stored})),
        )?;
        let coordinator = f.claim("coordinator")?;
        if !prose.is_empty() {
            let mut changed = stored.clone();
            changed["criterionReviews"] = json!([]);
            f.h.write(|tx| tx.put("reviews", &changed))?;
            assert!(
                f.h.accept(&coordinator).is_err(),
                "Coordinator skipped independent findings"
            );
            assert_eq!(tip(&f)?, original);
            f.h.write(|tx| tx.put("reviews", &stored))?;
        }
        let outcome = f.h.accept(&coordinator)?;
        f.h.finish(&coordinator, Ok(outcome))?;
        assert_ne!(tip(&f)?, original);
        assert_eq!(baseline(&f.repo)?.sha, tip(&f)?);
        assert_eq!(fs::read_to_string(f.repo.join(PATH))?, body);
    }
    Ok(())
}

#[test]
fn broadcast_updates_only_the_selected_current_workers_and_preserves_draft() -> Result<()> {
    let (f, p) = Lab::project()?;
    let options = json!({"access":"write","mode":"swarm","count":3,"assignments":[
        {"objective":"Correct first file.","paths":["first.txt"]},
        {"objective":"Correct second file.","paths":["second.txt"]},
        {"objective":"Correct third file.","paths":["third.txt"]}]});
    let apply = |revision: i64, action: Value| {
        f.h.apply(serde_json::from_value(json!({
        "id":id(),"project":p,"chat":"fixture","branch":"primary","expected":revision,"action":action
    }))?)
    };
    apply(
        0,
        json!({"kind":"send","text":"Update all three documents.","options":options}),
    )?;
    let state = f.h.snapshot()?;
    let run = &state["runs"][0];
    let workers = state["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["role"] == "implementer")
        .collect::<Vec<_>>();
    assert_eq!(workers.len(), 3);
    let targets = workers
        .iter()
        .take(2)
        .map(|t| json!({"id":t["id"],"revision":t["revision"]}))
        .collect::<Vec<_>>();
    let msg = json!({"kind":"broadcast","run":run["id"],"revision":run["revision"],"permission":state["projects"].as_array().unwrap().iter().find(|v|v["id"]==p).unwrap()["permission"],
        "access":"write","members":targets,"text":"Preserve the original terminology."});
    let mut stale = msg.clone();
    stale["members"][1]["revision"] = json!(-1);
    assert!(apply(1, stale).is_err());
    let mut duplicate = msg.clone();
    duplicate["members"][1] = targets[0].clone();
    assert!(apply(1, duplicate).is_err());
    let mut readonly = msg.clone();
    readonly["access"] = json!("read");
    assert!(apply(1, readonly).is_err());
    assert!(f.h.snapshot()?["inbox"].as_array().unwrap().is_empty());
    f.h.write(|tx|tx.put("drafts",&json!({"id":"fixture","chat":"fixture","branch":"primary","project":p,"text":"Keep this draft","attachments":[]})))?;
    apply(1, msg.clone())?;
    assert!(apply(2, msg).is_err());
    let result = f.h.snapshot()?;
    let inbox = result["inbox"].as_array().unwrap();
    assert_eq!(inbox.len(), 2);
    for (i, t) in workers.iter().enumerate() {
        let after = f.h.write(|tx| tx.get("tasks", s(t, "id")))?;
        assert_eq!(n(&after, "revision"), n(t, "revision") + i64::from(i < 2));
        assert_eq!(after["paths"], t["paths"]);
        assert_eq!(after["objective"], t["objective"]);
        assert_eq!(inbox.iter().any(|m| m["task"] == t["id"]), i < 2);
        let current = f.h.write(|tx| tx.get("runs", s(run, "id")))?;
        let mut as_researcher = after.clone();
        as_researcher["role"] = json!("researcher");
        let packet =
            f.h.write(|tx| crate::context::continuity(tx, &as_researcher, &current))?;
        assert_eq!(
            packet["corrections"].as_array().unwrap().len(),
            usize::from(i < 2)
        );
    }
    assert_eq!(
        f.h.write(|tx| tx.get("drafts", "fixture"))?["text"],
        "Keep this draft"
    );
    let response = apply(
        2,
        json!({"kind":"send","text":"Summarize the task list.","options":{"mode":"solo","route":"queue","access":"read"}}),
    )?;
    let next = f.h.write(|tx| tx.get("runs", s(&response, "run")))?;
    let incoming = f.h.write(|tx| crate::plan::for_run(tx, &next))?;
    assert!(!incoming.is_empty());
    for t in incoming {
        let later = f.h.write(|tx| crate::context::continuity(tx, &t, &next))?;
        assert!(
            !later
                .to_string()
                .contains("Preserve the original terminology.")
        );
    }
    Ok(())
}
