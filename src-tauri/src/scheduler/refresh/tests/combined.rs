//! The reviewer is a fixture. Git, Node and the combined checks are real.
use super::*;

fn ready(f: &Lab) -> Result<Job> {
    fs::write(f.repo.join("package.json"), "{}")?;
    fs::write(f.repo.join("schedule.txt"), "noon\n")?;
    fs::write(
        f.repo.join("schedule.test.cjs"),
        r#"
        const fs=require('node:fs')
        const assert=require('node:assert/strict')
        require('node:test')('launch and schedule agree',()=>{
          let timing=fs.readFileSync('schedule.txt','utf8').trim()
          if (fs.existsSync('override.txt')) timing=fs.readFileSync('override.txt','utf8').trim()
          const rule=fs.readFileSync('rules.txt','utf8')
          assert.ok(rule.includes('Original') || rule.includes('Launch at '+timing))
        })
    "#,
    )?;
    git(
        &f.repo,
        &[
            "add",
            "--",
            "schedule.test.cjs",
            "package.json",
            "schedule.txt",
        ],
    )?;
    git(
        &f.repo,
        &["commit", "-m", "Check real schedule compatibility"],
    )?;
    f.checkpoint()?;
    f.h.write(|tx| {
        let mut r = tx.list("runs")?.remove(0);
        r["options"]["checks"] = json!(["runtime"]);
        tx.put("runs", &r)
    })?;
    let verify = f.claim("verification")?;
    let verified = f.h.verify_candidate(&verify)?;
    let tree = verified["candidate"]["tree"].clone();
    f.h.finish(&verify, Ok(verified))?;
    let critic = f.claim("critic")?;
    let checks =
        f.h.write(|tx| Ok(tx.get("tasks", s(&verify.task, "id"))?["criteria"].clone()))?;
    assert!(checks.as_array().unwrap().contains(&json!("runtime")));
    let review = json!({"id":id(),"status":"current","worker":critic.task["worker"],"critic":critic.task["worker"],"task":critic.task["id"],"tree":tree,
        "revision":critic.run["revision"],"verdict":"accept","issues":[],"observations":"Fixture confirms the clean noon schedule.","checks":checks,
        "run":critic.run["id"],"project":critic.project["id"],"chat":critic.run["chat"]});
    f.h.write(|tx| tx.put("reviews", &review))?;
    f.h.finish(
        &critic,
        Ok(json!({"text":"Fixture review","review":review})),
    )?;
    f.claim("coordinator")
}

#[test]
fn clean_candidate_passes_but_changes_to_tracked_and_untracked_dependencies_hold_installation()
-> Result<()> {
    for file in ["schedule.txt", "override.txt"] {
        let f = Lab::new()?;
        let acceptance = ready(&f)?;
        let head = baseline(&f.repo)?.sha;
        if file == "schedule.txt" {
            fs::write(f.repo.join(file), "staged timing\n")?;
            git(&f.repo, &["add", "--", file])?;
        }
        fs::write(f.repo.join(file), "evening\n")?;
        let index = git(&f.repo, &["ls-files", "--stage"])?;
        let result = f.h.accept(&acceptance);
        assert!(result.is_err(), "Installed incompatible {file}");
        let err = result.unwrap_err();
        assert!(
            format!("{err:#}").to_ascii_lowercase().contains("combined"),
            "{err:#}"
        );
        f.h.finish(&acceptance, Err(err))?;
        assert_eq!(baseline(&f.repo)?.sha, head);
        assert_eq!(git(&f.repo, &["ls-files", "--stage"])?, index);
        assert_eq!(fs::read_to_string(f.repo.join(file))?, "evening\n");
        assert_eq!(
            fs::read_to_string(f.repo.join("rules.txt"))?,
            "Title\nOriginal\nFooter\n"
        );
        let state = f.h.snapshot()?;
        assert_ne!(state["runs"][0]["technical"], "verified");
        assert!(state["receipts"].as_array().unwrap().is_empty());
        assert!(
            state["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == "workspace" && e["status"] == "failed")
        );
    }
    Ok(())
}

#[test]
fn compatible_combination_checks_real_user_workspace_but_commits_only_owned_changes() -> Result<()>
{
    let f = Lab::new()?;
    let acceptance = ready(&f)?;
    fs::write(f.repo.join("schedule.txt"), "noon \n")?;
    git(&f.repo, &["add", "--", "schedule.txt"])?;
    fs::write(f.repo.join("schedule.txt"), "  noon\n")?;
    fs::write(f.repo.join("override.txt"), "noon\n")?;
    let response = f.h.accept(&acceptance)?;
    f.h.finish(&acceptance, Ok(response))?;
    assert_eq!(git(&f.repo, &["show", "HEAD:schedule.txt"])?, "noon\n");
    assert_eq!(git(&f.repo, &["show", ":schedule.txt"])?, "noon \n");
    assert_eq!(fs::read_to_string(f.repo.join("schedule.txt"))?, "  noon\n");
    assert_eq!(fs::read_to_string(f.repo.join("override.txt"))?, "noon\n");
    assert_eq!(
        git(&f.repo, &["diff", "--name-only", "HEAD^", "HEAD"])?.trim(),
        "rules.txt"
    );
    let snap = f.h.snapshot()?;
    let receipt = &snap["receipts"][0];
    assert!(receipt["workspace"].is_string());
    assert!(
        snap["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "workspace"
                && e["status"] == "passed"
                && e["workspace"] == receipt["workspace"]
                && s(e, "observed").contains("node"))
    );
    Ok(())
}

#[test]
#[ignore = "Local editor and decoder tools with an offline synthetic media package"]
fn reviewed_synchronized_export_with_icon_and_surrounding_work() -> Result<()> {
    let root = std::path::PathBuf::from(std::env::var_os("AGENT_TEST_MEDIA_FIXTURE").context("Specify a synthetic test folder.")?);
    let names = ["clasp.blend","closed.png","open.png","icon.png","click.wav","opening.mp4"];
    let (f, p) = Lab::project()?;
    let other = f.repo.join("draft.wav");
    fs::write(&other, b"Unrelated user draft")?;
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Create a 3D model, two images, matching icon, sound effect and video. Synchronize the sound with the first visible motion.",
        "options":{"mode":"solo","access":"write","paths":names,"checks":["audiovisual"]}}}))?)?;
    let author = f.claim("implementer")?;
    let base = baseline(&f.repo)?;
    let mut work = isolate(&f.repo,&f.trees,"artist",&base,&plan::paths(&author.task))?;
    for name in names {
        fs::copy(root.join(name),work.path.join(name))?;
    }
    let patch = collect(&mut work)?;
    f.h.write(|tx| {
        let mut run = tx.get("runs",s(&author.run,"id"))?;
        run["base"] = json!(base);
        tx.put("runs",&run)
    })?;
    f.h.finish(&author,Ok(json!({"text":"Synthetic media sequence","patch":patch})))?;
    let verify = f.claim("verification")?;
    let verified = f.h.verify_candidate(&verify);
    let snapshot = f.h.snapshot()?;
    for row in snapshot["evidence"].as_array().unwrap() {
        if row["status"] != "passed" || row["kind"] == "audiovisual" {
            println!("{} {}",row["kind"],row["observed"]);
        }
    }
    let verified = verified?;
    let coordinator = mixed::reviewed(&f,verify,verified)?;
    let accepted = f.h.accept(&coordinator)?;
    f.h.finish(&coordinator,Ok(accepted))?;
    for name in names {
        assert!(fs::read(f.repo.join(name))? == fs::read(root.join(name))?, "{name}");
    }
    assert_eq!(fs::read(other)?,b"Unrelated user draft");
    let snapshot = f.h.snapshot()?;
    for key in ["audio","audiovisual","motion","visual","blend-geometry","workspace"] {
        assert!(snapshot["evidence"].as_array().unwrap().iter().any(|e|e["kind"]==key && e["status"]=="passed"),"{key}");
    }
    Ok(())
}

#[test]
#[ignore = "Local Blender installation, synthetic scene only"]
fn deliver_reviewed_scene_beside_another_untracked_export() -> Result<()> {
    let (f, p) = Lab::project()?;
    git(&f.repo, &["rm", "--", "rules.txt"])?;
    git(&f.repo, &["commit", "-m", "Start in an empty folder"])?;
    let existing = [
        ("chest_closed.png", "legacy image"),
        ("chest_scene.py", "raise RuntimeError('unrelated')"),
        ("chest_sound.py", "other audio"),
        ("chest.blend", "old model"),
    ];
    for (file, bytes) in existing {
        fs::write(f.repo.join(file), bytes)?;
    }
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,
        "action":{"kind":"send","text":"Create a Blender model with a companion generator.","options":{"mode":"solo","access":"write","paths":["Scene.blend","scene.py"]}}}))?)?;
    let author = f.claim("implementer")?;
    let base = baseline(&f.repo)?;
    let mut work = isolate(
        &f.repo,
        &f.trees,
        "artist",
        &base,
        &plan::paths(&author.task),
    )?;
    let scene = crate::verification::assets::sample_scene(&work.path)?;
    fs::write(work.path.join("Scene.blend"), &scene)?;
    fs::write(
        work.path.join("scene.py"),
        "import bpy\nprint(bpy.context.scene)\nraise RuntimeError('must never execute')\n",
    )?;
    let patch = collect(&mut work)?;
    f.h.write(|tx| {
        let mut run = tx.get("runs", s(&author.run, "id"))?;
        run["base"] = json!(base);
        tx.put("runs", &run)
    })?;
    f.h.finish(&author, Ok(json!({"text":"Fixture scene","patch":patch})))?;
    let verify = f.claim("verification")?;
    let verified = f.h.verify_candidate(&verify)?;
    let coordinator = mixed::reviewed(&f, verify, verified)?;
    let response = f.h.accept(&coordinator)?;
    f.h.finish(&coordinator, Ok(response))?;
    assert_eq!(fs::read(f.repo.join("Scene.blend"))?, scene);
    for (file, bytes) in existing {
        assert_eq!(fs::read_to_string(f.repo.join(file))?, bytes);
    }
    assert_eq!(
        git(&f.repo, &["ls-files"])?.lines().collect::<Vec<_>>(),
        ["Scene.blend", "scene.py"]
    );
    assert!(
        f.h.snapshot()?["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "workspace" && row["status"] == "passed")
    );
    Ok(())
}

#[test]
#[ignore = "32 synthetic Git worktrees with actual local verification and integration"]
fn routine_batch_uses_four_slots_and_delivers_32_reviewed_outputs_once() -> Result<()> {
    let (f, p) = Lab::project()?;
    for path in [
        "article.txt",
        "project.godot",
        "tools/connector/catalog.gd",
        "tools/connector/catalog.tscn",
        "tools/playtest/connector_sync.py",
    ] {
        let file = f.repo.join(path);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, "# Synthetic source layout\n")?;
    }
    git(&f.repo, &["add", "--", "article.txt", "project.godot", "tools"])?;
    git(
        &f.repo,
        &[
            "commit",
            "-m",
            "Synthetic linked layout without credentials",
        ],
    )?;
    f.h.write(|tx| {
        let mut settings = tx.get("settings", "global")?;
        settings["workers"] = json!(4);
        tx.put("settings", &settings)?;
        let mut project = tx.get("projects", p.as_str().unwrap())?;
        project["kind"] = json!("Godot");
        // Match the synthetic provider's markers as well as its approved digest.
        crate::extensions::fixture(&mut project);
        project["extensionMatch"] = json!(crate::plugins::extension_files(&f.repo));
        project["plugins"] = json!({"extension":true});
        assert!(crate::plugins::enabled(&project, "extension"));
        crate::plugins::require_match(&project)?;
        tx.put("projects", &project)
    })?;
    let assignments=(1..=32).map(|i|json!({"paths":[format!("docs/temp/{i}.txt")],"objective":format!("Write only the digits {i}"),"checks":["exact-bytes"]})).collect::<Vec<_>>();
    f.h.apply(serde_json::from_value(json!({"id":id(),"project":p,"chat":"fixture","branch":"primary","expected":0,"action":{"kind":"send","text":"Prepare the assigned numbered documents.","options":{"mode":"swarm","count":32,"access":"write","assignments":assignments}}}))?)?;
    let base = baseline(&f.repo)?;
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..8 {
        let jobs = f.h.write(|tx| {
            let jobs = (0..4)
                .map(|slot| queue::claim(tx, slot)?.context("Missing slot"))
                .collect::<Result<Vec<_>>>()?;
            assert!(queue::claim(tx, 4)?.is_none());
            Ok(jobs)
        })?;
        for job in jobs {
            assert_eq!(job.task["role"], "implementer");
            assert_eq!(job.attempt["resolvedMode"], "standard");
            assert_eq!(job.attempt["effort"], "medium");
            let paths = plan::paths(&job.task);
            assert!(seen.insert(paths[0].clone()));
            let mut tree = isolate(&f.repo, &f.trees, &id(), &base, &paths)?;
            fs::create_dir_all(tree.path.join("docs/temp"))?;
            fs::write(
                tree.path.join(&paths[0]),
                n(&job.task, "number").to_string(),
            )?;
            let patch = collect(&mut tree)?;
            f.h.finish(&job, Ok(json!({"text":"Synthetic output","patch":patch})))?;
        }
    }
    let verify = f.claim("verification")?;
    let verified = f.h.verify_candidate(&verify)?;
    let coordinator = mixed::reviewed(&f, verify, verified)?;
    let result = f.h.accept(&coordinator)?;
    f.h.finish(&coordinator, Ok(result))?;
    for i in 1..=32 {
        assert_eq!(
            fs::read(f.repo.join(format!("docs/temp/{i}.txt")))?,
            i.to_string().as_bytes()
        );
    }
    assert_eq!(
        git(&f.repo, &["diff", "--name-only", "HEAD^", "HEAD"])?
            .lines()
            .count(),
        32
    );
    assert_eq!(git(&f.repo, &["rev-parse", "HEAD^"])?.trim(), base.sha);
    assert_eq!(seen.len(), 32);
    assert_eq!(f.h.snapshot()?["attempts"].as_array().unwrap().len(), 35);
    Ok(())
}
