//! Explicit, single-attempt native dispatch on synthetic files. No automatic
//! retries or external Git remotes. The documentation and offline delivery
//! cases integrate into disposable on-disk repositories only.
use super::*;
use std::time::{Duration, Instant};

#[test]
#[ignore = "Uses two signed-in Astra workers and a disposable local project"]
fn creative_including_tests_and_support_dispatch_live() -> Result<()> {
    let cap = crate::codex::capabilities();
    ensure!(
        cap["persistent"] == true && cap["authenticated"] == true,
        "Native Astra unavailable."
    );
    let (f, before, art, support) = assignments()?;
    native_pair(&f, art, support)?;
    verify_kit(&f, &before).map(drop)
}

#[test]
#[ignore = "Uses two signed-in Auto workers on disposable SVG files"]
fn shared_visual_paths_dispatch_live() -> Result<()> {
    let cap = crate::codex::capabilities();
    ensure!(
        cap["persistent"] == true && cap["authenticated"] == true,
        "Native Astra unavailable."
    );
    let (f, p) = Lab::project()?;
    fs::create_dir_all(f.repo.join("art"))?;
    let approved = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64"><path fill="#117788" d="M7 32L32 6L57 32L32 58Z"/></svg>"##;
    fs::write(f.repo.join("art/approved.svg"), approved)?;
    commit(&f.repo, "art/approved.svg")?;
    let before = baseline(&f.repo)?.sha;
    let rules = "No external sources, helper agents, scripts, commits or extra files. Each worker edits just its own file. For the new icon use a 64 by 64 static SVG with explicit width, height, viewBox, solid fills and paths only. For the existing icon change only #117788 to #127788 and preserve all other bytes including no final newline. The harness checks the result. Reply in one sentence.";
    mixed::edit_goal(
        &f,
        &p,
        json!({"op":"configure","enabled":true,"allowed":["creative"],"within":["art"],"boundaries":rules}),
    )?;
    let objective = format!("{} and {}. Use 2 workers.", mixed::COMET, mixed::POLISH);
    mixed::edit_goal(
        &f,
        &p,
        json!({"op":"save","objective":objective,"paths":["art/comet.svg","art/approved.svg"],"category":"creative","priority":"normal","checks":["diff"]}),
    )?;
    assert_eq!(
        f.h.write(|tx| crate::background::goals::dispatch(tx, now()))?,
        1
    );
    let artist = f.claim("implementer")?;
    let polish = f.claim("implementer")?;
    for (j, brief, path, mode) in [
        (&artist, mixed::COMET, "art/comet.svg", "persistent"),
        (&polish, mixed::POLISH, "art/approved.svg", "standard"),
    ] {
        assert_eq!(j.task["objective"], brief);
        assert_eq!(plan::paths(&j.task), [path]);
        assert_eq!(j.attempt["resolvedMode"], mode);
        assert_eq!(j.attempt["effort"].is_null(), mode == "persistent");
    }
    native_pair(&f, artist, polish)?;
    let verify = f.claim("verification")?;
    let checked = f.h.perform(&verify)?;
    let c: Candidate = serde_json::from_value(checked["candidate"].clone())?;
    assert_eq!(c.touched.len(), 2);
    let original = fs::read_to_string(c.path.join("art/comet.svg"))?;
    assert!(original.contains("<svg") && original.contains("<path") && original != approved);
    assert_eq!(
        fs::read_to_string(c.path.join("art/approved.svg"))?,
        approved.replace("#117788", "#127788")
    );
    let evidence = f.h.write(|tx| tx.list("evidence"))?;
    for key in ["ownership", "diff", "runtime", "visual"] {
        assert!(
            evidence.iter().any(|row| row["tree"] == c.tree
                && row["kind"] == key
                && row["status"] == "passed")
        );
    }
    assert_eq!(baseline(&f.repo)?.sha, before);
    println!(
        "Verified SVG pair {}",
        json!({"tree":c.tree,"original":before,"newIcon":crate::artifacts::digest(&c.path.join("art/comet.svg"))?,"approvedIcon":crate::artifacts::digest(&c.path.join("art/approved.svg"))?,"polishExact":true,"checks":evidence.iter().map(|row|&row["kind"]).collect::<Vec<_>>()})
    );
    Ok(())
}

fn native_pair(f: &Lab, art: Job, support: Job) -> Result<()> {
    let (first, second) = std::thread::scope(|scope| -> Result<_> {
        let end = Instant::now() + Duration::from_secs(240);
        let a = scope.spawn(|| f.h.perform(&art));
        let b = scope.spawn(|| f.h.perform(&support));
        while !a.is_finished() || !b.is_finished() {
            if Instant::now() >= end {
                f.h.0
                    .stopping
                    .store(true, std::sync::atomic::Ordering::Release);
                anyhow::bail!("Reached the two-worker time limit.");
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok((
            a.join().expect("creative worker"),
            b.join().expect("support worker"),
        ))
    })?;
    let mut receipts = Vec::new();
    for (job, output, selector) in [(&art, first, "persistent"), (&support, second, "medium")] {
        let result = output.with_context(|| format!("Native {selector} dispatch failed"))?;
        f.h.finish(job, Ok(result))?;
        let (a, t) = f.h.write(|tx| {
            Ok((
                tx.get("attempts", s(&job.attempt, "id"))?,
                tx.get("tasks", s(&job.task, "id"))?,
            ))
        })?;
        assert_eq!(t["status"], "completed");
        assert_eq!(t["attempts"], 1);
        assert_eq!(a["astra"], "auto");
        assert_eq!(a["runtimeModel"], crate::codex::MODEL);
        assert_eq!(a["runtimeSandbox"], "workspace-write");
        assert_eq!(a["runtimeSelector"], selector);
        assert_eq!(a["effort"], job.attempt["effort"]);
        assert!(n(&a, "pid") > 0 && n(&a["usage"], "total_tokens") > 0);
        for field in ["thread", "runtimeTurn"] {
            uuid::Uuid::parse_str(s(&a, field))?;
        }
        let mut record = json!({});
        for field in [
            "worker",
            "pid",
            "thread",
            "runtimeTurn",
            "runtimeModel",
            "runtimeSelector",
            "runtimeSandbox",
            "resolvedMode",
            "astra",
            "effort",
            "usage",
        ] {
            record[field] = a[field].clone();
        }
        println!("Native dispatch {record}");
        receipts.push(record);
    }
    for field in ["worker", "pid", "thread", "runtimeTurn"] {
        assert_ne!(receipts[0][field], receipts[1][field]);
    }
    Ok(())
}

pub(super) fn assignments() -> Result<(Lab, String, Job, Job)> {
    let (f, project) = Lab::project()?;
    let before = baseline(&f.repo)?.sha;
    f.h.apply(serde_json::from_value(json!({
        "id":id(),"project":project,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Produce a tiny disposable sprite kit. Do only your assigned files. No external resources, dependencies, helper agents, commits or extra files. Use simple text file edits. The harness runs the tests. Reply in one short sentence.",
            "options":{"mode":"swarm","count":2,"access":"write","assignments":[
                {"objective":"Create a new dragon sprite from scratch including unit tests. Draw a tiny original green dragon head as a 64 by 64 static SVG in dragon.svg, with matching width, height and viewBox, a bold silhouette, bright eye and horns. Use only solid fill paths or polygons, no links or scripts. In tests/test_dragon.py write one Python unittest.TestCase test using xml.etree.ElementTree and pathlib relative to __file__ to check the SVG root and viewBox. Keep both files short.","paths":["dragon.svg","tests/test_dragon.py"]},
                {"objective":"Write documentation only. Write the single line Open dragon.svg at 64 by 64 pixels. to preview.txt. No other content or work.","paths":["preview.txt"]}
            ]}
        }
    }))?)?;
    let art = f.claim("implementer")?;
    let support = f.claim("implementer")?;
    assert_eq!(art.attempt["resolvedMode"], "persistent");
    assert!(art.attempt["effort"].is_null());
    assert_eq!(support.attempt["resolvedMode"], "standard");
    assert_eq!(support.attempt["effort"], "medium");
    Ok((f, before, art, support))
}

fn verify_kit(f: &Lab, before: &str) -> Result<(Job, Value)> {
    let verify = f.claim("verification")?;
    let checked = f.h.perform(&verify)?;
    let c: Candidate = serde_json::from_value(checked["candidate"].clone())?;
    assert_eq!(c.touched.len(), 3);
    assert!(fs::read_to_string(c.path.join("dragon.svg"))?.contains("<svg"));
    assert!(fs::read_to_string(c.path.join("tests/test_dragon.py"))?.contains("unittest"));
    assert!(fs::read_to_string(c.path.join("preview.txt"))?.contains("dragon.svg"));
    let snap = f.h.snapshot()?;
    let results = snap["evidence"].as_array().context("No runtime results")?;
    for key in ["runtime-python", "visual", "runtime", "diff", "ownership"] {
        assert!(
            results
                .iter()
                .any(|e| e["tree"] == c.tree && e["kind"] == key && e["status"] == "passed"),
            "Missing {key}"
        );
    }
    assert_eq!(before, baseline(&f.repo)?.sha);
    let mut files = json!({});
    for path in &c.touched {
        files[path] = json!(crate::artifacts::digest(&c.path.join(path))?);
    }
    println!(
        "Verified creative dispatch {}",
        json!({"tree": c.tree, "files": files, "original": before, "checks":results.iter().map(|row|&row["kind"]).collect::<Vec<_>>()})
    );
    Ok((verify, checked))
}

// Replay only the synthetic outputs. No CLI sessions, live accounts or external
// files are inputs. The documentation worker used Windows Set-Content.
#[test]
#[ignore = "Uses a local Godot renderer and Python, without model calls"]
fn creative_kit_with_windows_documentation_replays_locally() -> Result<()> {
    let (f, before, art, support) = assignments()?;
    super::mixed::remote(&f)?;
    let base = baseline(&f.repo)?;
    f.h.write(|tx| {
        let mut r = tx.get("runs", s(&art.run, "id"))?;
        r["base"] = json!(base);
        tx.put("runs", &r)
    })?;
    for job in [&art, &support] {
        let mut copy = isolate(&f.repo, &f.trees, &id(), &base, &plan::paths(&job.task))?;
        if job.task["id"] == art.task["id"] {
            fs::create_dir(copy.path.join("tests"))?;
            fs::write(
                copy.path.join("dragon.svg"),
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">
  <path fill="#102e30" d="M3 4 25 13H30L25 1 45 13 51 26 61 29 62 40 57 45 55 51 46 56 32 55 18 62V51L3 53 11 40 1 38 11 28 3 22 15 20Z"/>
  <path fill="#ffbd52" d="M10 10 24 16 18 20ZM31 8 40 13H33Z"/>
  <path fill="#15935c" d="M10 24 21 22 30 16H43L49 28 58 31 59 39 54 42H35L27 38 33 45H54L52 49 45 53 31 52 21 57V48L9 49 15 38 7 36 15 28Z"/>
  <path fill="#53db67" d="M15 28 30 16H43L49 28 58 31 59 39 54 42H35L27 38 19 42 23 33Z"/>
  <path fill="#b2f58a" d="M33 45H54L52 49 45 53 31 52 24 45 34 48Z"/>
  <path fill="#102e30" d="M22 21 45 26 43 35H32L26 30ZM51 32 56 33 55 36 51 35Z"/>
  <path fill="#ffef43" d="M28 25 42 28 41 32H33Z"/>
  <path fill="#102e30" d="M36 26 39 27 38 33H36Z"/>
  <path fill="#fffde3" d="M35 27H37V29H35ZM43 42H50L46 49Z"/>
</svg>
"##,
            )?;
            fs::write(
                copy.path.join("tests/test_dragon.py"),
                r#"import unittest
import xml.etree.ElementTree as ET
from pathlib import Path


class DragonTest(unittest.TestCase):
    def test_svg_root_and_viewbox(self):
        root = ET.parse(Path(__file__).resolve().parents[1] / "dragon.svg").getroot()
        self.assertEqual(root.tag, "{http://www.w3.org/2000/svg}svg")
        self.assertEqual(root.get("viewBox"), "0 0 64 64")
"#,
            )?;
        } else {
            fs::write(
                copy.path.join("preview.txt"),
                b"Open dragon.svg at 64 by 64 pixels.\r\n",
            )?;
        }
        let patch = collect(&mut copy)?;
        f.h.finish(
            job,
            Ok(json!({"text":"Replayed fixture output.","patch":patch})),
        )?;
    }
    let (verify, checked) = verify_kit(&f, &before)?;
    let candidate: Candidate = serde_json::from_value(checked["candidate"].clone())?;
    let mut hashes = json!({});
    for path in &candidate.touched {
        hashes[path] = json!(crate::artifacts::digest(&candidate.path.join(path))?);
    }
    let coordinator = super::mixed::reviewed(&f, verify, checked)?;
    let accepted = f.h.accept(&coordinator)?;
    f.h.finish(&coordinator, Ok(accepted))?;
    let head = baseline(&f.repo)?.sha;
    assert_ne!(head, before);
    assert_eq!(
        git(
            &f.repo,
            &["rev-list", "--count", &format!("{before}..HEAD")]
        )?
        .trim(),
        "1"
    );
    assert_eq!(
        git(&f.repo, &["rev-parse", "HEAD^{tree}"])?.trim(),
        candidate.tree
    );
    assert_eq!(super::mixed::tip(&f)?, head);
    for path in &candidate.touched {
        assert_eq!(
            json!(crate::artifacts::digest(&f.repo.join(path))?),
            hashes[path]
        );
    }
    let f = super::mixed::reopen(f)?;
    f.h.retry_pushes(now() + 600_000)?;
    assert_eq!(baseline(&f.repo)?.sha, head);
    assert_eq!(super::mixed::tip(&f)?, head);
    f.h.write(|tx| {
        let receipts = tx.list("receipts")?;
        for kind in ["integration", "push"] {
            assert_eq!(
                receipts
                    .iter()
                    .filter(|r| r["run"] == coordinator.run["id"] && r["kind"] == kind)
                    .count(),
                1,
                "{kind}"
            );
        }
        Ok(())
    })?;
    println!(
        "Integrated and delivered creative replay {}",
        json!({"head":head,"remote":super::mixed::tip(&f)?,"tree":candidate.tree,"files":hashes,"integrations":1,"pushes":1,"restart":"unchanged"})
    );
    Ok(())
}

#[test]
#[ignore = "One signed-in documentation worker and one independent critic, disposable project only"]
fn written_criteria_live_after_restart() -> Result<()> {
    let (f, p) = Lab::project()?;
    const PATH: &str = "docs/setup.md";
    const CRITERION: &str = "The setup guide explains offline startup";
    const START: &str = "# Setup\n\nThis example editor works with local notes.\n";
    const LINE: &str = "For offline startup, select File > Open Offline and choose a local note.";
    fs::create_dir_all(f.repo.join("docs"))?;
    fs::write(f.repo.join(PATH), START)?;
    commit(&f.repo, PATH)?;
    mixed::remote(&f)?;
    let before = mixed::tip(&f)?;
    mixed::edit_goal(
        &f,
        &p,
        json!({"op":"configure","enabled":true,"allowed":["documentation"],"within":["docs"],
        "boundaries":"Confine work to docs/setup.md. Use no external sources, helpers, generated files or project code. Keep the reply concise."}),
    )?;
    mixed::edit_goal(
        &f,
        &p,
        json!({"op":"save","objective":format!("In docs/setup.md preserve the original text and append exactly this final paragraph separated by a blank line. {LINE}"),"paths":[PATH],"category":"documentation","priority":"normal","checks":[CRITERION,"diff"]}),
    )?;
    f.h.write(|tx| {
        let mut settings = tx.get("settings", "global")?;
        settings["resumeProactive"] = json!(true);
        tx.put("settings", &settings)
    })?;
    let f = mixed::reopen(f)?;
    assert_eq!(
        f.h.write(|tx| crate::background::goals::dispatch(tx, now()))?,
        1
    );
    let f = mixed::reopen(f)?;
    let perform = |job: &Job| {
        std::thread::scope(|scope| -> Result<Value> {
            let end = Instant::now() + Duration::from_secs(180);
            let task = scope.spawn(|| f.h.perform(job));
            while !task.is_finished() {
                if Instant::now() >= end {
                    f.h.0
                        .stopping
                        .store(true, std::sync::atomic::Ordering::Release);
                    anyhow::bail!("Reached the documentation trial time limit.");
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            task.join().expect("documentation trial")
        })
    };
    let author = f.claim("implementer")?;
    assert_eq!(author.run["options"]["checks"], json!([CRITERION, "diff"]));
    f.h.finish(&author, Ok(perform(&author)?))?;
    let verify = f.claim("verification")?;
    let checked = f.h.perform(&verify)?;
    let c: Candidate = serde_json::from_value(checked["candidate"].clone())?;
    assert_eq!(c.touched, [PATH]);
    let expected = format!("{START}\n{LINE}");
    let inspect = |root: &Path| -> Result<()> {
        assert_eq!(
            fs::read_to_string(root.join(PATH))?
                .replace("\r\n", "\n")
                .trim_end(),
            expected
        );
        Ok(())
    };
    inspect(&c.path)?;
    f.h.finish(&verify, Ok(checked))?;
    let critic = f.claim("critic")?;
    let independent = perform(&critic)?;
    let review = &independent["review"];
    assert_eq!(review["criterionReviews"][0]["criterion"], CRITERION);
    assert_eq!(review["criterionReviews"][0]["passed"], true);
    assert_eq!(review["criterionReviews"][0]["path"], PATH);
    assert!(
        review["checks"]
            .as_array()
            .unwrap()
            .contains(&json!("diff"))
    );
    f.h.finish(&critic, Ok(independent))?;
    let mut receipts = vec![];
    for (job, sandbox) in [(&author, "workspace-write"), (&critic, "read-only")] {
        let a = f.h.write(|tx| tx.get("attempts", s(&job.attempt, "id")))?;
        assert_eq!(a["runtimeModel"], crate::codex::MODEL);
        assert_eq!(a["runtimeSandbox"], sandbox);
        assert!(n(&a, "pid") > 0 && n(&a["usage"], "total_tokens") > 0);
        uuid::Uuid::parse_str(s(&a, "thread"))?;
        receipts.push(json!({"role":job.task["role"],"pid":a["pid"],"worker":a["worker"],"thread":a["thread"],"model":a["runtimeModel"],"mode":a["runtimeSelector"],"sandbox":sandbox}));
    }
    for k in ["pid", "thread", "worker"] {
        assert_ne!(receipts[0][k], receipts[1][k]);
    }
    let coordinator = f.claim("coordinator")?;
    let outcome = f.h.accept(&coordinator)?;
    f.h.finish(&coordinator, Ok(outcome))?;
    let after = baseline(&f.repo)?.sha;
    assert_ne!(before, after);
    assert_eq!(mixed::tip(&f)?, after);
    inspect(&f.repo)?;
    println!(
        "Written acceptance {}",
        json!({"before":before,"after":after,"remote":mixed::tip(&f)?,"tree":c.tree,"workers":receipts,"criterion":CRITERION,"passed":true,"diff":true,"output":crate::artifacts::digest(&f.repo.join(PATH))?})
    );
    Ok(())
}
