use anyhow::Result;
use serde_json::{Value, json};
use std::{fs, path::Path};
use agent_workspace::{
    Harness, Request,
    game::{CaptureRequest, checks::assess},
};
fn fixture(temp: &Path) -> Result<(Harness, String)> {
    let folder = temp.join("game with spaces");
    fs::create_dir(&folder)?;
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/godot");
    for name in ["project.godot", "stage.tscn", "beacon.gd"] {
        fs::copy(src.join(name), folder.join(name))?;
    }
    let h = Harness::open(&temp.join("profile"))?;
    let req: Request = serde_json::from_value(
        json!({"id":"open","project":h.snapshot()?["projects"][0]["id"],"branch":"origin","chat":"one","expected":0,"action":{"kind":"addProject","root":folder}}),
    )?;
    let pid = h.apply(req)?["project"].as_str().unwrap().to_owned();
    Ok((h, pid))
}
#[test]
fn reject_untrusted_or_unscoped_scene_before_launch() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (h, p) = fixture(temp.path())?;
    assert!(h.capture(&p, "one", &CaptureRequest::default()).is_err());
    h.set_trust(&p, 1, true)?;
    for scene in ["../stage.tscn", "beacon.gd", "C:/test.tscn", "absent.tscn"] {
        assert!(
            h.capture(
                &p,
                "one",
                &CaptureRequest {
                    scene: scene.into(),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
    assert!(!temp.path().join("game with spaces/.godot").exists());
    Ok(())
}
#[test]
#[ignore = "Godot graphics and local ENet on a private Windows desktop"]
fn active_render() -> Result<()> {
    exercise_media(true)
}

#[test]
#[ignore = "Godot media, evidence withdrawal and dependency changes without a performance claim"]
fn active_media() -> Result<()> {
    exercise_media(false)
}

fn exercise_media(performance: bool) -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("agent-render-")
        .tempdir()?
        .keep();
    eprintln!("Disposable test profile {}", root.display());
    let (h, p) = fixture(&root)?;
    h.set_trust(&p, 1, true)?;
    h.apply(serde_json::from_value(json!({"id":"limit","project":p,"chat":"test","branch":"main","expected":0,"action":{"kind":"configure","target":"project","key":"denied","version":0,"value":["integrate","push","publish","announce","connectorWrite"]}}))?)?;
    let request = CaptureRequest {
        width: 640,
        height: 360,
        scene: "stage.tscn".into(),
        action: "ui_accept".into(),
        record: true,
        second: true,
        multiplayer: true,
        performance,
        ..Default::default()
    };
    let original = root.join("game with spaces");
    let marker = original.join("outside-copy.marker");
    let script = original.join("beacon.gd");
    let start = fs::read_to_string(&script)?;
    let protected = marker.to_string_lossy().replace('\\', "/");
    let body=start.replace("func _ready() -> void:",&format!(
        "func _ready() -> void:\n    var outside=FileAccess.open({},FileAccess.WRITE)\n    if outside:\n        outside.store_string(\"fixture\")\n        outside.close()\n    else:\n        print(\"ISOLATED SCENE\")",
        serde_json::to_string(&protected)?
    ));
    assert_ne!(start, body);
    fs::write(&script, body)?;
    let attempt = h.capture(&p, "sample", &request);
    assert!(
        !marker.exists(),
        "A proposed scene must not write to the source project."
    );
    let result = attempt?;
    let log = result["report"]["artifacts"][0]
        .as_str()
        .expect("engine log");
    assert!(
        fs::read_to_string(h.object(&p, log)?)?.contains("ISOLATED SCENE"),
        "Verify the scene attempted the check"
    );
    fs::write(
        root.join("evidence.json"),
        serde_json::to_vec_pretty(&result)?,
    )?;
    assert_eq!(result["status"], "captured");
    let report = &result["report"];
    let seats = report["seats"].as_array().unwrap();
    eprintln!("Timing gate {}", report["benchmark"]);
    assert!((3..=5).contains(&seats.len()));
    for v in seats {
        let fields = [
            "driver",
            "renderer",
            "engine",
            "gpu",
            "process",
            "resolution",
            "seat",
            "packets",
            "drawn",
            "physics",
            "performance",
        ]
        .map(|k| (k.into(), v[k].clone()));
        eprintln!("{}", Value::Object(fields.into_iter().collect()));
        if v["performance"] == true {
            eprintln!("Timing counters {}", v["load"]);
        }
    }
    let source = root.join("game with spaces");
    h.validate_capture(&p, "sample", &source)?;
    for name in [
        "parser",
        "runtime",
        "visual",
        "motion",
        "hitbox",
        "audio",
        "audiovisual",
        "multiplayer",
    ] {
        let detail = assess(&result, name)?;
        eprintln!("{name} {detail}");
    }

    for side in [0, 1] {
        let mut missing = result.clone();
        missing["report"]["seats"][side]["metrics"]["assertions"]["peerAcknowledged"] =
            json!(false);
        assert!(assess(&missing, "multiplayer").is_err());
    }
    let mut duplicate = result.clone();
    duplicate["report"]["seats"][1]["process"] = seats[0]["process"].clone();
    assert!(assess(&duplicate, "multiplayer").is_err());
    let mut missing = result.clone();
    missing["report"]["seats"][0]["metrics"]["movie"] = Value::Null;
    assert!(assess(&missing, "motion").is_err());
    assert_eq!(h.capture(&p, "sample", &request)?, result);
    let original = fs::read(source.join("beacon.gd"))?;
    fs::write(source.join("beacon.gd"), b"# changed after verification")?;
    assert!(h.validate_capture(&p, "sample", &source).is_err());
    fs::write(source.join("beacon.gd"), original)?;
    h.validate_capture(&p, "sample", &source)?;
    let file = h.object(
        &p,
        seats[0]["metrics"]["screens"][0]["artifact"]
            .as_str()
            .unwrap(),
    )?;
    let hidden = file.with_extension("withheld");
    fs::rename(&file, &hidden)?;
    assert!(h.validate_capture(&p, "sample", &source).is_err());
    fs::rename(hidden, &file)?;
    h.validate_capture(&p, "sample", &source)?;
    assert_eq!(fs::read_dir(root.join("game with spaces"))?.count(), 3);
    if performance {
        eprintln!("performance {}", assess(&result, "performance")?);
        assert_eq!(
            seats
                .iter()
                .filter(|v| v["performance"] == true && v["contended"] == false)
                .count(),
            1
        );
    } else {
        assert!(assess(&result, "performance").is_err());
        assert_eq!(seats.len(), 3);
    }
    Ok(())
}

#[test]
#[ignore = "One real read-only image prompt on an isolated completed rendering"]
fn real_image_probe() -> Result<()> {
    use agent_workspace::codex::{self, Execution, Progress, Turn};
    let name = std::env::var("AGENT_CAPTURE_NAME")?;
    anyhow::ensure!(
        name.starts_with("agent-render-")
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    );
    let root = std::env::temp_dir().join(name);
    let record: Value = serde_json::from_slice(&fs::read(root.join("evidence.json"))?)?;
    let h = Harness::open(&root.join("profile"))?;
    let pid = record["project"].as_str().unwrap();
    let verified = h.validate_capture(pid, "sample", &root.join("game with spaces"))?;
    let seats = &verified["report"]["seats"];
    let photos = [
        &seats[0]["metrics"]["screens"][0],
        &seats[2]["metrics"]["screens"][3],
    ];
    let images = photos
        .iter()
        .map(|s| h.object(pid, s["artifact"].as_str().unwrap()))
        .collect::<Result<Vec<_>>>()?;
    let empty = tempfile::tempdir()?;
    let turn=Turn{images,cwd:empty.path().to_owned(),text:"Do not use tools. Inspect only the two supplied images. Report the exact heading and both bottom captions, then the ring position relative to the rectangular obstacle in each image (left or right). Answer in a single short line.".to_string(),mode:Execution::Standard("medium".into()),writable:false,resume:None,percent:0};
    let mut process = None;
    let data = codex::execute(&turn, |event| {
        if let Progress::Spawn(id) = event {
            process = Some(id);
        }
        Ok(())
    })?;
    let answer = data["text"].as_str().unwrap().to_uppercase();
    let summary = json!({"answer":answer,"model":data["runtimeModel"],"selector":data["runtimeSelector"],"usage":data["usage"],"thread":data["thread"],"pid":process,"inputs":photos});
    fs::write(
        root.join("image-evidence.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;
    eprintln!("{summary}");
    for part in ["LUMEN", "PRESS TO SEND", "PULSE IN FLIGHT", "LEFT", "RIGHT"] {
        assert!(answer.contains(part));
    }
    assert!(answer.find("LEFT") < answer.find("RIGHT"));
    assert_eq!(data["runtimeModel"], "gpt-6.3-astra");
    assert_eq!(data["runtimeSelector"], "medium");
    assert_eq!(fs::read_dir(empty.path())?.count(), 0);
    Ok(())
}

#[test]
#[ignore = "Remeasure only a deferred benchmark from the original disposable game fixture"]
fn remeasure_deferred_capture() -> Result<()> {
    use anyhow::{Context, ensure};
    let name = std::env::var("AGENT_CAPTURE_NAME")?;
    ensure!(
        name.starts_with("agent-render-")
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    );
    let root = std::env::temp_dir().join(name).canonicalize()?;
    ensure!(root.parent() == Some(std::env::temp_dir().canonicalize()?.as_path()));
    let source = root.join("game with spaces");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/godot");
    ensure!(source.canonicalize()? == source && fs::read_dir(&source)?.count() == 3);
    for file in ["project.godot", "stage.tscn", "beacon.gd"] {
        ensure!(
            fs::read(source.join(file))? == fs::read(fixture.join(file))?,
            "Use the original unchanged disposable fixture."
        );
    }
    let record: Value = serde_json::from_slice(&fs::read(root.join("evidence.json"))?)?;
    let project = record["project"].as_str().context("No project ID.")?;
    ensure!(
        record["id"] == "sample"
            && record["run"] == ""
            && record["report"]["benchmark"]["deferred"] == true
    );
    let home = root.join("profile");
    ensure!(home.canonicalize()? == home);
    let h = Harness::open(&home)?;
    let info = h.snapshot()?;
    let p = info["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == project)
        .context("Unknown project.")?;
    ensure!(
        p["root"]
            .as_str()
            .is_some_and(|v| Path::new(v).canonicalize().is_ok_and(|root| root == source))
    );
    let stored = h.validate_capture(project, "sample", &source)?;
    ensure!(
        stored["report"]["fingerprint"] == record["report"]["fingerprint"]
            && stored["report"]["seats"] == record["report"]["seats"]
    );
    let key = uuid::Uuid::new_v4().to_string();
    let retried = h.retry_timing(project, &key, "sample")?;
    let file = root.join(format!("timing-{key}.json"));
    fs::write(&file, serde_json::to_vec_pretty(&retried)?)?;
    eprintln!(
        "Retained {}. Benchmark {}",
        file.display(),
        retried["report"]["benchmark"]
    );
    let preserved = |row: &Value| {
        row["report"]["seats"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|seat| seat["performance"] == false)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(retried["report"]["timingSource"], "sample");
    assert_eq!(preserved(&record), preserved(&retried));
    assert_eq!(h.validate_capture(project, "sample", &source)?, stored);
    assert_eq!(h.validate_capture(project, &key, &source)?, retried);
    assert_eq!(h.retry_timing(project, &key, "sample")?, retried);
    for name in [
        "parser",
        "runtime",
        "visual",
        "motion",
        "hitbox",
        "audio",
        "audiovisual",
        "multiplayer",
        "performance",
    ] {
        let detail = assess(&retried, name)?;
        eprintln!(
            "Verified {name} {}",
            if name == "performance" {
                detail.as_str()
            } else {
                "with the original media"
            }
        );
    }
    assert!(
        h.retry_timing(project, "again", &key).is_err(),
        "Do not retry a valid result"
    );
    Ok(())
}

#[test]
#[ignore = "Render an original animated 3D scene at two sizes, then measure an uncapped 1080p run on the private desktop"]
fn coastal_field() -> Result<()> {
    use anyhow::{Context, ensure};
    let files = [
        "project.godot",
        "stage.tscn",
        "beacon.gd",
        "wind.gd",
        "wind.tscn",
    ];
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/godot");
    let repeat = std::env::var("AGENT_COAST_NAME").ok();
    let (root, h, p) = if let Some(name) = repeat.as_deref() {
        ensure!(
            name.starts_with("agent-coast-")
                && name[12..].chars().all(|c| c.is_ascii_alphanumeric())
        );
        let root = std::env::temp_dir().join(name).canonicalize()?;
        ensure!(root.parent() == Some(std::env::temp_dir().canonicalize()?.as_path()));
        let path = root.join("game with spaces");
        let home = root.join("profile");
        ensure!(
            path.canonicalize()? == path
                && home.canonicalize()? == home
                && fs::read_dir(&path)?.count() == files.len()
        );
        for file in files {
            ensure!(fs::read(path.join(file))? == fs::read(source.join(file))?);
        }
        let data: Value = serde_json::from_slice(&fs::read(root.join("evidence.json"))?)?;
        let p = data["project"]
            .as_str()
            .context("No synthetic test project.")?
            .to_owned();
        let h = Harness::open(&home)?;
        let snapshot = h.snapshot()?;
        let project = snapshot["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == p)
            .context("Missing coastal test project")?;
        ensure!(
            project["root"]
                .as_str()
                .is_some_and(|v| Path::new(v).canonicalize().is_ok_and(|found| found == path))
        );
        ensure!(data["id"] == "coast" && data["report"]["benchmark"]["deferred"] == true);
        h.validate_capture(&p, "coast", &path)?;
        (root, h, p)
    } else {
        let root = tempfile::Builder::new()
            .prefix("agent-coast-")
            .tempdir()?
            .keep();
        eprintln!("Disposable scene {}", root.display());
        let (h, p) = fixture(&root)?;
        for file in ["wind.gd", "wind.tscn"] {
            fs::copy(source.join(file), root.join("game with spaces").join(file))?;
        }
        h.set_trust(&p, 1, true)?;
        (root, h, p)
    };
    let request = CaptureRequest {
        width: 1920,
        height: 1080,
        frames: 72,
        min_fps: 60,
        scene: "wind.tscn".into(),
        record: true,
        second: true,
        performance: true,
        ..Default::default()
    };
    let (row, key) = if repeat.is_some() {
        let id = uuid::Uuid::new_v4().to_string();
        (h.retry_timing(&p, &id, "coast")?, id)
    } else {
        (h.capture(&p, "coast", &request)?, "coast".into())
    };
    assert_eq!(row["request"], json!(request));
    let receipt = if repeat.is_some() {
        format!("timing-{key}.json")
    } else {
        "evidence.json".to_owned()
    };
    fs::write(root.join(&receipt), serde_json::to_vec_pretty(&row)?)?;
    eprintln!(
        "Receipt {}. Benchmark {}",
        root.join(receipt).display(),
        row["report"]["benchmark"]
    );
    let seats = row["report"]["seats"].as_array().unwrap();
    for seat in seats {
        let width = seat["resolution"][0].as_u64().unwrap();
        eprintln!(
            "Process {}. {} at {} on {}. Physics {}. Load {}",
            seat["process"],
            seat["renderer"],
            seat["resolution"],
            seat["gpu"],
            seat["physics"],
            seat["load"]
        );
        if seat["performance"] == false {
            let artifact = seat["metrics"]["screens"][1]["artifact"].as_str().unwrap();
            fs::copy(
                h.object(&p, artifact)?,
                root.join(format!("preview-{width}.png")),
            )?;
        } else {
            eprintln!("Observed workload {}", seat["metrics"]["timing"]);
        }
    }
    assert_eq!(
        h.validate_capture(&p, &key, &root.join("game with spaces"))?,
        row
    );
    for kind in ["parser", "runtime", "visual", "motion", "performance"] {
        eprintln!("{kind} {}", assess(&row, kind)?);
    }
    let measured = seats
        .iter()
        .find(|v| v["performance"] == true && v["contended"] == false)
        .context("No uncontended run")?;
    let stats = &measured["metrics"]["timing"]["render"];
    assert_eq!(stats["size"], json!([1920, 1080]));
    assert!(stats["minDrawCalls"].as_u64().unwrap_or_default() >= 100);
    assert!(stats["minPrimitives"].as_u64().unwrap_or_default() >= 20_000);
    assert!(measured["physics"].as_u64().unwrap_or_default() >= 3);
    Ok(())
}
