use super::*;

#[test]
fn diagnosis_separates_unavailable_tools_and_missing_media_from_concrete_defects() {
    let failed = classify_failure(
        "node",
        "✖ breaks the rule\nAssertionError [ERR_ASSERTION]: changed\n✖ tests 2\n✖ fail 1\n",
    );
    assert!(failed.is::<Defect>());
    assert!(
        classify_failure(
            "python",
            "FAIL: test_len\nAssertionError: 3 != 4\nRan 1 test\nFAILED (failures=1)"
        )
        .is::<Defect>()
    );
    assert!(
        classify_failure(
            "cargo",
            "thread 'case' panicked at src/lib.rs:6\n\ntest result: FAILED. 1 passed; 1 failed;"
        )
        .is::<Defect>()
    );
    for diagnostic in [
        "Error: Cannot find module 'missing'\nERR_MODULE_NOT_FOUND\n✖ fail 1",
        "No tests were collected",
        "EPERM: permission denied\nAssertionError\n✖ fail 1",
        "AssertionError\n✖ fail 0",
        "AssertionError\n✖ fail 10\nConnection timed out",
        "A headless success is insufficient.",
    ] {
        assert!(
            !classify_failure("node", diagnostic).is::<Defect>(),
            "unexpected retry for {diagnostic}"
        );
    }
    assert!(!classify_failure("python", "Ran 1 test\nFAILED (errors=1)").is::<Defect>());
    assert!(!classify_failure("cargo", "test result: ok. 51 passed; 0 failed;").is::<Defect>());
}

#[test]
fn test_diagnostics_redact_and_bound_before_reuse() {
    let sample = format!(
        "{} Authorization: Bearer abcdefghijklmno123456789\nAssertionError: failure in api.js\n✖ fail 1",
        "a".repeat(20_000)
    );
    let msg = classify_failure("node", &sample).to_string();
    assert!(!msg.contains("abcdefghijklmno123456789"));
    assert!(msg.contains("api.js"));
    assert!(msg.len() < 6_000);
}

struct Sample {
    candidate: Candidate,
    _dir: tempfile::TempDir,
}
impl std::ops::Deref for Sample {
    type Target = Candidate;
    fn deref(&self) -> &Candidate {
        &self.candidate
    }
}
impl std::ops::DerefMut for Sample {
    fn deref_mut(&mut self) -> &mut Candidate {
        &mut self.candidate
    }
}

fn sample(paths: &[&str]) -> Sample {
    let dir = tempfile::tempdir().unwrap();
    for path in paths {
        if asset(path).is_some() {
            let file = dir.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "presence fixture").unwrap();
        }
    }
    let base = integration::Baseline {
        repo: ".".into(),
        branch: "refs/heads/main".into(),
        sha: "a".repeat(40),
        instructions: "safe".into(),
        dirty: vec![],
        worktrees: String::new(),
    };
    let candidate = Candidate {
        base,
        path: dir.path().to_owned(),
        folder: ".".into(),
        tree: "b".repeat(40),
        touched: paths.iter().map(|s| s.to_string()).collect(),
        patches: vec![],
    };
    Sample {
        candidate,
        _dir: dir,
    }
}

#[test]
fn neutral_overall_request_still_checks_each_assignment_and_observable_criterion() {
    let run = json!({"objective":"Finish each assigned output","options":{"assignments":[
        {"objective":"Make a new visual particle effect","paths":["first.cpp"],"checks":["Confirm the hitbox timing"]},
        {"objective":"Implement the second deliverable","paths":["second.cpp"],"checks":["verify sound","performance"]}
    ]}});
    let checks = requirements(&run, &sample(&["first.cpp", "second.cpp"]));
    for name in [
        "motion",
        "visual",
        "audio",
        "hitbox",
        "performance",
        "runtime",
    ] {
        assert!(
            checks.contains(&name.to_owned()),
            "missing {name} in {checks:?}"
        );
    }
    assert!(
        !checks.contains(&"audiovisual".to_owned()),
        "separate jobs with no shared timing"
    );
}

#[test]
fn all_model_formats_recognized_by_routing_require_a_visual_check() {
    for ext in [
        "obj", "glb", "GLTF", "blend", "fbx", "dae", "tga", "aseprite", "material", "JPEG",
    ] {
        let path = format!("piece.{ext}");
        let checks = requirements(&json!({"objective":"Finish one item"}), &sample(&[&path]));
        assert!(checks.contains(&"visual".to_owned()), "missed {ext}");
    }
    let checks = requirements(
        &json!({"objective":"Finish one item"}),
        &sample(&["tap.aiff"]),
    );
    assert!(checks.contains(&"audio".to_owned()));
}

#[test]
fn separate_assets_require_direct_checks_and_only_related_cues_require_timing() {
    let run = json!({"objective":"Build the four outputs","options":{"assignments":[
        {"paths":["crystal.obj"],"objective":"Create an original 3D model"},
        {"paths":["comet.svg"],"objective":"Illustrate a comet"},
        {"paths":["tap.wav"],"objective":"Design a noise click"},
        {"paths":["helper.py"],"objective":"Clamp a value"}]}});
    let c = sample(&["crystal.obj", "comet.svg", "tap.wav", "helper.py"]);
    let checks = requirements(&run, &c);
    assert!(
        ["visual", "audio", "runtime"]
            .iter()
            .all(|n| checks.iter().any(|k| k == n))
    );
    assert!(!checks.contains(&"audiovisual".into()));
    let mut linked = run;
    linked["objective"] = json!("Synchronize the visual impact with the sound.");
    assert!(requirements(&linked, &c).contains(&"audiovisual".into()));
}

#[test]
fn routine_application_work_has_no_game_capture_requirements() {
    for (path, request) in [
        ("src/dashboard.ts", "Fix dashboard pagination"),
        (
            "src/network-client.ts",
            "Reconnect the network client after a timeout",
        ),
        (
            "src/performance.rs",
            "Improve database performance and benchmark query latency",
        ),
        (
            "src/mainScreen.tsx",
            "Fix pagination logic on the account screen",
        ),
        (
            "src/promotion.ts",
            "Correct a promotion transition in the discount engine",
        ),
        ("src/soundness.rs", "Fix an unsound interface"),
        (
            "tests/configuration.py",
            "Check spelling and parse the network settings",
        ),
    ] {
        let result = requirements(&json!({"objective":request}), &sample(&[path]));
        let language = if path.ends_with(".rs") {
            "runtime-cargo"
        } else if path.ends_with(".py") {
            "runtime-python"
        } else {
            "runtime-node"
        };
        assert_eq!(result, ["diff", "ownership", "runtime", language], "{path}");
    }
}

#[test]
fn require_real_playback_and_game_evidence_only_for_applicable_work() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut game = sample(&["src/player_controller.cs"]);
    game.path = dir.path().to_owned();
    fs::write(game.path.join("project.godot"), "config_version=5")?;
    let criteria = json!({"objective":"Tune dash timing, network reconnect and frame time"});
    let actual = requirements(&criteria, &game);
    for item in ["motion", "visual", "multiplayer", "performance"] {
        assert!(actual.iter().any(|v| v == item), "{item}");
    }
    for (objective, expected) in [
        ("Render the new animation in code", "motion"),
        (
            "Check both multiplayer players after joining",
            "multiplayer",
        ),
        ("Verify hitbox timing", "hitbox"),
        ("Build an original player portrait", "visual"),
        ("Synthesize the new SFX", "audio"),
    ] {
        let checks = required(&["engine.cpp".into()], objective, &[]);
        assert!(checks.iter().any(|key| key == expected), "{expected}");
    }
    let explicit = requirements(
        &json!({"objective":"Change a constant",
        "options":{"checks":["multiplayer","performance","motion"]}}),
        &sample(&["test.cpp"]),
    );
    assert!(
        ["multiplayer", "performance", "motion"]
            .iter()
            .all(|name| explicit.iter().any(|s| s == name))
    );
    Ok(())
}

#[test]
fn normal_text_and_build_manifests_have_different_requirements() {
    let run = json!({"objective":"Update one file"});
    for path in [
        "docs/temp/1.txt",
        "notes.txt",
        "docs/README.md",
        "guide.rst",
    ] {
        assert_eq!(
            requirements(&run, &sample(&[path])),
            ["diff", "ownership"],
            "{path}"
        );
    }
    for (file, kind) in [
        ("requirements.txt", "dependencies-python"),
        ("requirements/dev.txt", "dependencies-python"),
        ("constraints-test.txt", "dependencies-python"),
        ("src/CMakeLists.txt", "build-cmake"),
        ("meson_options.txt", "build-meson"),
        ("package-lock.json", "dependencies-node"),
    ] {
        let checks = requirements(&run, &sample(&[file]));
        for key in ["runtime", kind] {
            assert!(
                checks.iter().any(|v| v == key),
                "{file} missing {key}: {checks:?}"
            );
        }
    }
}

#[test]
fn a_generic_runtime_receipt_cannot_replace_a_missing_language_result() -> Result<()> {
    let c = sample(&["src/value.rs", "value.py", "src/value.cjs"]);
    let checks = requirements(&json!({"objective":"Fix returned values"}), &c);
    let review = json!({"tree": c.tree, "revision":1, "verdict":"accept","critic":"independent","issues":[],
        "observations":"Checked each affected test suite and its outputs.", "checks":checks});
    let evidence=checks.iter().map(|key|json!({"kind":key,"revision":1,"tree":c.tree,"fingerprint":"current",
        "status":"passed","accessible":true,"environment":"isolated","observed":"All test assertions passed."})).collect::<Vec<_>>();
    let verify = |items: &[Value]| {
        decide(
            &checks,
            items,
            &review,
            1,
            &c.tree,
            "current",
            &["author".into()],
        )
    };
    verify(&evidence)?;
    for key in ["runtime-cargo", "runtime-python", "runtime-node"] {
        let mut missing = evidence.clone();
        missing.retain(|row| row["kind"] != key);
        assert!(verify(&missing).unwrap_err().to_string().contains(key));
    }
    Ok(())
}

#[test]
fn artwork_drawn_in_source_requires_visual_proof_but_renderer_maintenance_does_not() {
    let c = sample(&["dragon.js"]);
    for (objective, visual) in [
        (
            "Draw an original dragon from scratch using HTML Canvas paths.",
            true,
        ),
        (
            "Create a new dragon entirely with HTML Canvas paths, starting from a blank canvas.",
            true,
        ),
        ("Create a dragon with Canvas", true),
        ("Create a new Canvas renderer from scratch", false),
        ("Generate a landscape using WebGL", true),
        ("Sketch a bird with Path2D", true),
        ("Write a script that draws a castle in WebGL", true),
        ("Generate an original island using Three.js", true),
        (
            "Maintain the existing Canvas renderer. Fix path cache invalidation only.",
            false,
        ),
        (
            "Write unit tests for code that draws a dragon from scratch with Canvas",
            false,
        ),
        ("Benchmark the WebGL render loop", false),
        ("Fix the existing WebGL draw loop", false),
        (
            "Create a Canvas renderer from scratch for unit tests",
            false,
        ),
        ("Reduce the WebGL draw call count", false),
    ] {
        let gates = requirements(&json!({"objective":objective}), &c);
        assert!(
            gates.iter().any(|gate| gate == "runtime-node"),
            "{objective}"
        );
        assert_eq!(
            gates.iter().any(|gate| gate == "visual"),
            visual,
            "{objective}"
        );
    }
}

#[test]
fn artwork_in_code_cannot_borrow_another_assignments_preview() {
    let mut run = json!({"objective":"Complete both tasks", "options":{"assignments":[
        {"objective":"Create a dragon with Canvas","paths":["dragon.js"]},
        {"objective":"Polish the existing flag","paths":["flag.png"]}
    ]}});
    let mut c = sample(&["dragon.js", "flag.png"]);
    assert!(requirements(&run, &c).iter().any(|k| k == "visual-export"));
    run["options"]["assignments"][0]["paths"] = json!(["dragon.js", "dragon.png"]);
    assert!(requirements(&run, &c).iter().any(|k| k == "visual-export"));
    c.touched.push("dragon.png".into());
    assert!(requirements(&run, &c).iter().any(|k| k == "visual-export"));
    fs::write(c.path.join("dragon.png"), "presence fixture").unwrap();
    let gates = requirements(&run, &c);
    assert!(gates.iter().any(|k| k == "visual"));
    assert!(!gates.iter().any(|k| k == "visual-export"));
}

#[test]
fn mixed_shared_data_includes_nested_python_godot_and_cargo() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    std::fs::create_dir_all(root.join("tests/feature"))?;
    for path in [
        "project.godot",
        "tests/feature/test_value.py",
        "Cargo.toml",
        "package.json",
    ] {
        std::fs::write(root.join(path), "")?;
    }
    let mut checks = std::collections::BTreeSet::new();
    runtime::expand(
        root,
        &["value.cjs".to_owned(), "shared.json".to_owned()],
        &mut checks,
    );
    for expected in ["parser", "runtime-cargo", "runtime-node", "runtime-python"] {
        assert!(checks.contains(expected), "{expected}");
    }
    Ok(())
}

#[test]
fn text_data_requires_suites_but_conventional_docs_and_numbered_files_stay_lightweight()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("package.json"), "{}")?;
    std::fs::write(dir.path().join("pyproject.toml"), "")?;
    for (path, data) in [
        ("break-py.txt", true),
        ("data/values.md", true),
        ("config/options.rst", true),
        ("assets/README.txt", true),
        ("docs/guide.md", false),
        ("README.md", false),
        ("docs/temp/1.txt", false),
        ("notes.txt", false),
    ] {
        let mut c = sample(&[path]);
        c.path = dir.path().to_owned();
        let checks = requirements(
            &json!({"objective":"Change one input","numbered":path=="docs/temp/1.txt"}),
            &c,
        );
        for gate in ["runtime", "runtime-python", "runtime-node"] {
            assert_eq!(checks.iter().any(|v| v == gate), data, "{path}: {gate}");
        }
        if path == "docs/temp/1.txt" {
            assert!(checks.contains(&"exact-bytes".to_owned()));
        }
    }
    Ok(())
}
#[test]
fn coded_animation_has_consistent_mode_and_motion_requirements() {
    use crate::execution::{Mode, resolve};
    for brief in [
        "Create an original looping GIF from scratch using Python",
        "Create a new animated APNG in JavaScript.",
        "Render an original WebM from scratch.",
        "Build an original video clip from scratch in Python.",
        "Animate a spinning sword using Python.",
        "Make a looping effect from scratch in code.",
    ] {
        let paths = vec!["generator.py".to_owned()];
        assert_eq!(
            resolve(Mode::Auto, "implementer", brief, &paths, false).resolved_mode,
            Mode::Persistent,
            "{brief}"
        );
        let check = required(&paths, brief, &[]);
        assert!(
            ["motion", "visual"]
                .iter()
                .all(|v| check.iter().any(|k| k == v)),
            "{brief}: {check:?}"
        );
        let run = json!({"options":{"assignments":[{"paths":paths,"objective":brief}]}});
        let output = requirements(&run, &sample(&["generator.py", "still.png"]));
        assert!(
            output.iter().any(|k| k == "motion-export"),
            "{brief}: {output:?}"
        );
    }
    for brief in [
        "Test the GIF reader.",
        "Create a GIF decoder from scratch.",
        "Build a video player for existing animations.",
        "Fix looping in the existing parser.",
        "Refactor the MP4 loader.",
        "Document the animation API.",
    ] {
        let paths = vec!["helper.py".to_owned()];
        assert_eq!(
            resolve(Mode::Auto, "implementer", brief, &paths, false).resolved_mode,
            Mode::Standard,
            "{brief}"
        );
        assert!(
            !required(&paths, brief, &[]).iter().any(|k| media(k)),
            "{brief}"
        );
    }
}

#[test]
fn scoped_replacements_keep_the_run_wide_checks() {
    let run = json!({"objective":"Verify multiplayer and frame timing across all changes. Keep animation and audio synchronized.",
        "corrections":[{"targets":["doc"],"text":"Instead, only add tests for the existing documentation examples."}]});
    let author = json!({"role":"implementer","objective":"Update the calculation.","paths":["math.gd"],"id":"owner"});
    let docs = json!({"role":"implementer","objective":"Write the examples.","paths":["sample.gd"],"id":"doc"});
    let needs = requirements_for(&run, &sample(&["math.gd", "sample.gd"]), &[author, docs]);
    for kind in [
        "multiplayer",
        "performance",
        "motion",
        "audio",
        "audiovisual",
    ] {
        assert!(needs.iter().any(|k| k == kind), "{kind}: {needs:?}");
    }
}

#[test]
fn an_explicit_replacement_retires_old_exports_but_preserves_sibling_checks() {
    let old = "Draw a new portrait from scratch in Python.";
    let change = "Instead, only add tests for the existing portrait.";
    let addon = "Also check invalid dimensions.";
    let task = json!({"id":"portrait","number":1,"role":"implementer","objective":old,"criteria":["visual",change,addon],"paths":["portrait.py","portrait.png","tests/test_portrait.py"]});
    let sibling = json!({"id":"echo","number":2,"role":"implementer","objective":"Create an original sound effect in code.","paths":["sound.py"]});
    let mut run = json!({"objective":old,"options":{"assignments":[{"objective":old,"checks":["visual"],"paths":task["paths"]},{"objective":sibling["objective"],"paths":sibling["paths"]}]},"corrections":[
      {"targets":["portrait"],"text":"Also check that the renderer works."},
      {"targets":["portrait"],"text":change},
      {"targets":["portrait"],"text":addon}
    ]});
    let c = sample(&["tests/test_portrait.py", "sound.py"]);
    let checks = requirements_for(&run, &c, &[task.clone(), sibling.clone()]);
    assert!(
        !checks.iter().any(|k| k.starts_with("visual")),
        "Obsolete artwork remained: {checks:?}"
    );
    assert!(checks.iter().any(|k| k == "audio-export"));
    run["corrections"] = json!([{"targets":["portrait"],"text":"Also add tests."}]);
    let active = requirements_for(&run, &c, &[task, sibling]);
    assert!(
        active.iter().any(|k| k == "visual-export") && active.iter().any(|k| k == "audio-export")
    );
}

#[test]
fn coded_dimensions_and_synthesis_describe_the_output_not_the_tool() {
    use crate::execution::{Mode, resolve};
    for (brief, kind) in [
        ("Create a new 3D sword from scratch in Python.", "visual"),
        ("Synthesize a thunderclap from scratch in Python.", "audio"),
        (
            "Construct a new 3-D lantern from scratch using code.",
            "visual",
        ),
        ("Synthesise a whoosh in Python.", "audio"),
    ] {
        let code = vec!["generator.py".into()];
        assert_eq!(
            resolve(Mode::Auto, "implementer", brief, &code, false).resolved_mode,
            Mode::Persistent,
            "{brief}"
        );
        assert!(
            required(&code, brief, &[]).iter().any(|k| k == kind),
            "{brief}"
        );
    }
    for brief in [
        "Create a new 3D array utility for indexing data.",
        "Unit test the 3D sword importer.",
        "Synthesize new test data from scratch.",
        "Synthesize a report from the measurements.",
        "Fix the existing sound effect loader.",
        "Write a parser for a 3D file format.",
    ] {
        let code = vec!["helper.py".into()];
        assert_eq!(
            resolve(Mode::Auto, "implementer", brief, &code, false).resolved_mode,
            Mode::Standard,
            "{brief}"
        );
        assert!(
            !required(&code, brief, &[])
                .iter()
                .any(|k| matches!(k.as_str(), "audio" | "visual")),
            "{brief}"
        );
    }
}

#[test]
fn all_coded_visuals_need_an_owned_render_even_after_a_directed_correction() {
    for (objective, code) in [
        (
            "Create an original watercolor from scratch using Python.",
            "view.py",
        ),
        ("Design original typography in JavaScript.", "letters.js"),
        ("Create a new 3D sword from scratch in Python.", "sword.py"),
        (
            "Without using Pillow draw a new portrait from scratch in Python.",
            "portrait.py",
        ),
        (
            "Create an original dragon image from scratch using Python and Pillow. Generate every pixel procedurally.",
            "dragon.py",
        ),
        (
            "Create a new dragon sprite from scratch entirely in JavaScript",
            "dragon.js",
        ),
        (
            "Generate a new illustration entirely through Rust code",
            "src/lib.rs",
        ),
        (
            "Produce an original landscape as a procedurally painted bitmap",
            "view.py",
        ),
        (
            "Create an original picture in code using only standard libraries",
            "view.py",
        ),
    ] {
        let mut task =
            json!({"id":"art","role":"implementer","objective":objective,"paths":[code]});
        let flag = json!({"id":"other","role":"implementer","objective":"Polish the approved flag","paths":["flag.png"]});
        let neutral = json!({"objective":"Finish each assignment"});
        let has = |run: &Value, c: &Candidate, tasks: &[Value], k: &str| {
            requirements_for(run, c, tasks).iter().any(|v| v == k)
        };
        assert!(
            has(&neutral, &sample(&[code]), &[task.clone()], "visual"),
            "{objective}"
        );
        let c = sample(&[code, "flag.png"]);
        assert!(
            has(&neutral, &c, &[task.clone(), flag.clone()], "visual-export"),
            "{objective}"
        );
        task["objective"] = json!("Implement the assigned function.");
        let update = json!({"objective":"Finish the assignments","corrections":[{"targets":["art"],"text":objective}]});
        assert!(
            has(&update, &c, &[task.clone(), flag.clone()], "visual-export"),
            "Correction: {objective}"
        );
        task["paths"] = json!([code, "own.png"]);
        assert!(
            has(&update, &c, &[task.clone(), flag.clone()], "visual-export"),
            "Missing {objective}"
        );
        let valid = sample(&[code, "flag.png", "own.png"]);
        assert!(
            !has(
                &update,
                &valid,
                &[task.clone(), flag.clone()],
                "visual-export"
            ),
            "{objective}"
        );
        assert!(has(&update, &valid, &[task, flag], "visual"));
    }
}

#[test]
fn support_references_do_not_require_new_exports() {
    for (objective, path) in [
        (
            "Write a unit test for an existing sprite parser.",
            "tests/test_sprite.py",
        ),
        (
            "Test the existing sound effect loader.",
            "tests/test_sound_effect.py",
        ),
        (
            "Add a unit test for animation import.",
            "tests/test_animation.py",
        ),
        ("Document the texture parser.", "docs/texture.md"),
        ("Fix the existing sprite parser.", "src/sprite_parser.py"),
        (
            "Update the sound effect loader.",
            "src/sound_effect_loader.py",
        ),
        (
            "Write tests for the existing VFX renderer.",
            "tests/test_vfx.py",
        ),
        (
            "Do not draw a new portrait. Test the existing decoder.",
            "tests/test_portrait.py",
        ),
    ] {
        let task = json!({"role":"implementer","objective":objective,"paths":[path]});
        let run = json!({"objective":objective,"options":{"assignments":[task]}});
        let checks = requirements_for(&run, &sample(&[path]), &[task]);
        assert!(
            !checks.iter().any(|k| media(k) || k.ends_with("-export")),
            "{objective}: {checks:?}"
        );
        if path.ends_with(".py") {
            assert!(checks.iter().any(|k| k == "runtime-python"));
        }
        assert_eq!(
            crate::execution::resolve(
                crate::execution::Mode::Auto,
                "implementer",
                objective,
                &[path.to_owned()],
                false
            )
            .resolved_mode,
            crate::execution::Mode::Standard,
            "{objective}"
        );
    }
}

#[test]
fn directory_ownership_attributes_only_changed_descendant_exports() {
    let run = json!({"objective":"Complete each assignment."});
    for (brief, file, kind) in [
        (
            "Draw an original portrait from scratch using Python.",
            "portrait.png",
            "visual",
        ),
        (
            "Synthesize an original sound effect from scratch using Python.",
            "boom.wav",
            "audio",
        ),
        (
            "Model a new crystal from scratch using Python.",
            "crystal.obj",
            "visual",
        ),
    ] {
        for paths in [json!(["script.py", "Art\\Output"]), json!(["Art\\Output"])] {
            let task = json!({"role":"implementer","objective":brief,"paths":paths});
            for (folder, owned) in [
                ("art/output/nested", true),
                ("art/output-other", false),
                ("other/output", false),
            ] {
                let actual = format!("{folder}/{file}");
                let script = if paths.as_array().unwrap().len() == 2 {
                    "script.py"
                } else {
                    "art/output/script.py"
                };
                let checks = requirements_for(
                    &run,
                    &sample(&[script, &actual]),
                    std::slice::from_ref(&task),
                );
                assert!(checks.iter().any(|k| k == kind));
                assert_eq!(
                    checks.contains(&format!("{kind}-export")),
                    !owned,
                    "{brief} {actual}: {checks:?}"
                );
                let missing =
                    requirements_for(&run, &sample(&[script]), std::slice::from_ref(&task));
                assert!(
                    missing.contains(&format!("{kind}-export")),
                    "{brief} {paths}: {missing:?}"
                );
            }
        }
    }
}

#[test]
fn owned_exports_use_windows_file_identity_without_borrowing_siblings() {
    for (brief, output, check) in [
        (
            "Draw a new portrait from scratch in Python.",
            "portrait.png",
            "visual",
        ),
        (
            "Model an original crystal from scratch in Python.",
            "crystal.obj",
            "visual",
        ),
        (
            "Synthesize a new rumble sound effect from scratch in Python.",
            "tap.wav",
            "audio",
        ),
    ] {
        let owned = format!("art/{output}");
        let other = format!("archive/{output}");
        let similar = format!("art/other-{output}");
        let neutral = json!({"objective":"Complete the kit."});
        for declared in [
            owned.to_string(),
            owned.replace('/', "\\"),
            owned.to_uppercase(),
            format!("Art\\{output}"),
        ] {
            let task = json!({"role":"implementer","id":"maker","objective":brief,"paths":["render.py",declared]});
            let sibling = json!({"role":"implementer","id":"peer","objective":"Polish the approved deliverable.","paths":[other,similar]});
            for actual in [&owned, &other, &similar] {
                // Keep the peer's own output present in the positive control too.
                let candidate = if actual == &owned {
                    sample(&["render.py", actual.as_str(), other.as_str()])
                } else {
                    sample(&["render.py", actual.as_str()])
                };
                let checks =
                    requirements_for(&neutral, &candidate, &[task.clone(), sibling.clone()]);
                assert!(checks.iter().any(|v| v == check), "{brief}");
                assert_eq!(
                    checks.contains(&format!("{check}-export")),
                    actual != &owned,
                    "{declared} with {actual}"
                );
            }
        }
    }
}

#[test]
fn coded_sound_needs_its_own_measured_export_through_corrections() {
    let brief = "Synthesize a thunderclap from scratch in Python.";
    let mut task =
        json!({"id":"effect","role":"implementer","objective":brief,"paths":["thunder.py"]});
    let sibling = json!({"id":"other","role":"implementer","objective":"Trim the approved bell","paths":["bell.wav"]});
    let neutral = json!({"objective":"Complete the assigned work."});
    let candidate = sample(&["thunder.py", "bell.wav"]);
    let holds = |run: &Value, c: &Candidate, job: &Value| {
        let checks = requirements_for(run, c, &[job.clone(), sibling.clone()]);
        assert!(checks.iter().any(|k| k == "audio"));
        checks.iter().any(|k| k == "audio-export")
    };
    assert!(
        holds(&neutral, &candidate, &task),
        "A sibling's sound cannot prove the coded assignment"
    );
    task["objective"] = json!("Maintain a Python helper");
    assert!(!holds(&neutral, &candidate, &task));
    let updated = json!({"objective":"Finish both assignments","corrections":[{"targets":["effect"],"text":brief}]});
    assert!(holds(&updated, &candidate, &task));
    task["paths"] = json!(["thunder.py", "thunder.ogg"]);
    assert!(
        holds(&updated, &candidate, &task),
        "A declared but unmodified file is not an export"
    );
    let complete = sample(&["thunder.py", "thunder.ogg", "bell.wav"]);
    assert!(!holds(&updated, &complete, &task));
    assert!(runtime::unavailable("audio-export").is_some());
}

#[test]
fn coded_original_sound_uses_native_creative_routing_and_audio_checks() {
    use crate::execution::{Mode, resolve};
    let code = vec!["thunder.py".to_owned()];
    for brief in [
        "Synthesize a thunderclap from scratch in Python.",
        "Make an original thunder sound from scratch using Python.",
        "Synthesize a new rumble in code as procedural audio.",
        "Generate an original chime using the Web Audio API from scratch.",
    ] {
        assert_eq!(
            resolve(Mode::Auto, "implementer", brief, &code, false).resolved_mode,
            Mode::Persistent,
            "{brief}"
        );
        assert_eq!(
            resolve(Mode::Standard, "implementer", brief, &code, false).resolved_mode,
            Mode::Standard
        );
        assert!(
            required(&code, brief, &[]).iter().any(|k| k == "audio"),
            "{brief}"
        );
    }
    for support in [
        "Add tests for an existing Web Audio API sound generator.",
        "Check the sound file metadata.",
        "Make a small adjustment to the already good sound.",
    ] {
        assert_eq!(
            resolve(Mode::Auto, "implementer", support, &code, false).resolved_mode,
            Mode::Standard,
            "{support}"
        );
    }
}

#[test]
fn documented_media_requires_an_owned_changed_export() {
    let run = json!({"objective":"Complete the two assignments."});
    for (check, own, other, brief) in [
        (
            "audio",
            "thunder.wav",
            "bell.wav",
            "Produce thunder.wav and document the sound in docs/thunder.md.",
        ),
        (
            "visual",
            "dragon.png",
            "flag.png",
            "Create a dragon image and document it in docs/dragon.md.",
        ),
        (
            "visual",
            "dragon.obj",
            "flag.png",
            "Make a dragon model and document it.",
        ),
        (
            "motion",
            "dragon.gif",
            "flag.gif",
            "Create a looping animation and document it.",
        ),
    ] {
        let first = json!({"role":"implementer","id":"maker","objective":brief,"paths":[own,"docs/design.md"]});
        let second = json!({"role":"implementer","id":"peer","objective":"Polish the approved asset.","paths":[other]});
        for actual in [
            vec!["docs/design.md", other],
            vec!["docs/design.md", other, own],
        ] {
            let c = sample(&actual);
            let tasks = [first.clone(), second.clone()];
            let checks = requirements_for(&run, &c, &tasks);
            if actual.contains(&own) {
                fs::remove_file(c.path.join(own)).unwrap();
                assert!(requirements_for(&run, &c, &tasks).contains(&format!("{check}-export")));
            }
            assert_eq!(
                checks.contains(&format!("{check}-export")),
                !actual.contains(&own),
                "{brief} {checks:?}"
            );
        }
    }
}

#[test]
fn cleanup_is_not_available_for_missing_requested_exports_or_borrowed_proof() {
    let c = sample(&["art/old.svg"]);
    let file = c.path.join("art/old.svg");
    let request = "Remove the obsolete SVG art/old.svg without a replacement.";
    let task = json!({"role":"implementer","objective":request,"paths":["art/old.svg"]});
    let run = json!({"objective":request,"options":{"paths":["art/old.svg"]}});
    let requirements =
        |run: &Value, task: &Value| requirements_for(run, &c, std::slice::from_ref(task));
    let current = requirements(&run, &task);
    assert!(current.iter().any(|k| k == "asset-removal"));
    assert!(inspect(&c, &run, "asset-removal", &|| Ok(())).is_err());
    fs::remove_file(file).unwrap();
    let cleanup = requirements(&run, &task);
    let planned = json!({"role":"implementer","paths":["art/old.svg"],"objective":"Delete art/old.svg.","outputs":[],"criteria":["asset-removal"]});
    assert_eq!(
        cleanup,
        requirements(&json!({"objective":request}), &planned)
    );
    assert_eq!(
        cleanup,
        requirements(
            &json!({"objective":"Remove the obsolete SVG with no replacement.","options":{"paths":["art/old.svg"]}}),
            &planned
        )
    );
    assert!(!cleanup.iter().any(|k| media(k) || k.ends_with("-export")));
    for objective in [
        "Create an original icon in art/old.svg.",
        "Remove art/old.svg and draw a new one.",
        "Do not delete art/old.svg.",
        "Remove art/other.svg.",
        "Delete the obsolete icon art/old.svg, then replace it.",
    ] {
        let denied = requirements(&json!({"objective":objective}), &task);
        assert!(
            denied.iter().any(|k| k == "visual-export"),
            "{objective} {denied:?}"
        );
        assert!(!denied.iter().any(|k| k == "asset-removal"));
    }
    let mut required = task.clone();
    required["outputs"] = json!(["visual"]);
    assert!(
        requirements(&run, &required)
            .iter()
            .any(|k| k == "visual-export")
    );
    let mut checked = run.clone();
    checked["options"]["checks"] = json!(["visual"]);
    assert!(
        requirements(&checked, &task)
            .iter()
            .any(|k| k == "visual-export")
    );
    let mut linked = run.clone();
    linked["corrections"] = json!([{"text":"Add a new icon.","targets":["w"]}]);
    let mut changed = task.clone();
    changed["id"] = json!("w");
    assert!(
        requirements(&linked, &changed)
            .iter()
            .any(|k| k == "visual-export")
    );
}

#[test]
fn silent_blender_export_is_not_game_timing_or_audio() {
    let objective = "Create an animated Blender model. Avoid synchronized movement across every limb. No text overlays, music, unnecessary scenery or elaborate intros. Render a 45-second showcase at 24 FPS.";
    let paths = ["Project.blend", "Project_Showcase.mp4", "project.py"];
    let job = json!({"role":"implementer","objective":"Build the scene and render a silent video","paths":paths,"outputs":["visual","motion"],"outputChecks":["visual","motion"]});
    let run = json!({"objective":objective,"runChecks":{"standalone":["performance"],"game":["performance"],"synchronized":true}});
    let checks = requirements_for(&run, &sample(&paths), &[job.clone()]);
    assert!(
        !checks
            .iter()
            .any(|x| matches!(x.as_str(), "performance" | "audio" | "audiovisual")),
        "{checks:?}"
    );
    for k in ["visual", "motion", "runtime", "diff", "ownership"] {
        assert!(checks.contains(&k.to_string()));
    }
    let explicit =
        json!({"objective":objective,"options":{"checks":["performance","audio","audiovisual"]}});
    let checks = requirements_for(&explicit, &sample(&paths), &[job]);
    for k in ["performance", "audio", "audiovisual"] {
        assert!(checks.contains(&k.to_string()), "{checks:?}");
    }
    assert!(
        required(
            &["clip.mp4".into()],
            "Create music and a video with synchronized audio at 24 fps.",
            &[]
        )
        .contains(&"audiovisual".into())
    );
    assert!(
        required(&["app.py".into()], "Measure FPS and frame pacing", &[])
            .contains(&"performance".into())
    );
}

#[test]
fn preview_image_cannot_replace_blender_geometry(){
    let c=sample(&["output.blend","poster.png","show.mp4"]);
    let keys=requirements_for(&json!({}),&c,&[]);
    for k in ["visual","blend-geometry","motion"]{assert!(keys.contains(&k.to_string()),"{keys:?}");}
}
