use super::*;
use crate::integration::Baseline;

struct Fixture {
    _temp: tempfile::TempDir,
    h: Harness,
    c: Candidate,
    task: Value,
    run: Value,
}
impl Fixture {
    fn new() -> Result<Self> {
        let d = tempfile::Builder::new().prefix("agent-assets-").tempdir()?;
        let path = d.path().join("sources");
        fs::create_dir(&path)?;
        let h = Harness::open(&d.path().join("profile"))?;
        let project = h.write(|tx| projects::add(tx, path.to_str().unwrap(), h.profile()))?;
        h.set_trust(project.as_str().unwrap(), 1, true)?;
        let run = json!({"id":id(),"project":project,"revision":1,"chat":"art"});
        let task = json!({"id":id(),"role":"verification","run":run["id"],"project":project});
        let base = Baseline {
            repo: path.clone(),
            branch: "refs/heads/main".into(),
            sha: "a".repeat(40),
            instructions: "".into(),
            dirty: vec![],
            worktrees: String::new(),
        };
        let c = Candidate {
            base,
            path,
            folder: d.path().to_owned(),
            tree: "b".repeat(40),
            touched: vec![],
            patches: vec![],
        };
        Ok(Self {
            _temp: d,
            h,
            c,
            task,
            run,
        })
    }
    fn add(&mut self, name: &str, bytes: impl AsRef<[u8]>) -> Result<()> {
        fs::write(self.c.path.join(name), bytes)?;
        self.c.touched.push(name.into());
        Ok(())
    }
    fn check(&self, kind: &str) -> Result<Value> {
        let result = self.h.prove_asset(&self.task, &self.c, kind, &|| Ok(()))?;
        let row = json!({"assetProof":result,"project":self.run["project"],"run":self.run["id"],"tree":self.c.tree,"revision":1,"status":"passed","kind":kind,"accessible":true,"observed":result.observed,"artifacts":result.artifacts,"captureFingerprint":result.binding(&self.c,&self.run,kind)?});
        self.h.validate_asset(&self.run, &self.c, &row)?;
        Ok(row)
    }
}

#[test]
fn unsupported_external_or_incomplete_media_cannot_pass() -> Result<()> {
    let mut f = Fixture::new()?;
    for (path, data) in [
        ("model.fbx", "unsupported"),
        ("unsafe.svg", "<svg><image href='file:///forbidden'/></svg>"),
        ("bad.obj", "mtllib ../outside.mtl\nv 0 0 1\n"),
        (
            "dep.gltf",
            r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"../wrong"}]}"#,
        ),
    ] {
        f.c.touched.clear();
        f.add(path, data)?;
        assert!(f.check("visual").is_err(), "{path}");
    }
    for kind in [
        "audio",
        "motion",
        "hitbox",
        "audiovisual",
        "multiplayer",
        "performance",
    ] {
        assert!(f.check(kind).is_err(), "{kind}");
    }
    Ok(())
}

fn click(silent: bool) -> Vec<u8> {
    let rate = 24000i32;
    let samples = rate * 80 / 1000;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + samples * 2).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend((samples * 2).to_le_bytes());
    let mut seed = 137u32;
    for i in 0..samples {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let v = if silent {
            0
        } else {
            ((seed >> 17) as i32 - 16384) * (samples - i) / samples
        };
        out.extend((v as i16).to_le_bytes());
    }
    out
}

#[test]
#[ignore = "real FFmpeg and FFprobe on a disposable noise click"]
fn standalone_audio_measures_each_file_and_refuses_missing_stale_or_silent_evidence() -> Result<()>
{
    let mut f = Fixture::new()?;
    f.add("tap.wav", click(false))?;
    let row = f.check("audio")?;
    assert!(s(&row, "observed").contains("\"durationMs\":80"));
    println!("{}", row["observed"]);
    let mut changed = row.clone();
    changed["artifacts"] = json!([]);
    assert!(f.h.validate_asset(&f.run, &f.c, &changed).is_err());
    fs::write(f.c.path.join("tap.wav"), click(true))?;
    assert!(f.h.validate_asset(&f.run, &f.c, &row).is_err());
    assert!(f.check("audio").is_err());
    fs::write(f.c.path.join("tap.wav"), click(false))?;
    let path =
        f.h.object(s(&f.run, "project"), row["artifacts"][0].as_str().unwrap())?;
    fs::write(path, "withdrawn")?;
    assert!(f.h.validate_asset(&f.run, &f.c, &row).is_err());
    Ok(())
}

#[test]
#[ignore = "real Godot isolated display, one model and two resolution passes"]
fn standalone_visual_renders_deliverables_and_rechecks_raw_pixels_and_dependency_identity()
-> Result<()> {
    let mut f = Fixture::new()?;
    f.add(
        "kite.obj",
        "v 0 1 0\nv 1 0 0\nv -1 0 0\nv 0 0 1\nf 1 2 3\nf 1 3 4\nf 1 4 2\nf 2 4 3\n",
    )?;
    f.add("badge.svg",r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48"><path fill="#55d6b0" d="M24 1L47 32L3 43Z"/></svg>"##)?;
    let row = f.check("visual")?;
    assert_eq!(row["assetProof"]["images"].as_array().unwrap().len(), 8);
    println!("{} {}", row["observed"], row["captureFingerprint"]);
    let mut stale = row.clone();
    stale["revision"] = json!(2);
    assert!(f.h.validate_asset(&f.run, &f.c, &stale).is_err());
    let path = f.c.path.join("kite.obj");
    let data = fs::read(&path)?;
    fs::write(&path, "changed during review")?;
    assert!(f.h.validate_asset(&f.run, &f.c, &row).is_err());
    fs::write(path, &data)?;
    let shot = f.h.object(
        s(&f.run, "project"),
        row["assetProof"]["images"][0].as_str().unwrap(),
    )?;
    fs::write(&shot, "invalidated frame")?;
    assert!(f.h.validate_asset(&f.run, &f.c, &row).is_err());
    Ok(())
}

fn export(f: &mut Fixture, format: &str, frozen: bool) -> Result<String> {
    let name = format!("sample.{format}");
    let path = f.c.path.join(&name);
    let source = if frozen {
        "color=blue:size=64x48:rate=5:duration=1"
    } else {
        "testsrc=size=64x48:rate=5:duration=1"
    };
    let mut cmd = process::hidden(process::find("ffmpeg").context("Missing FFmpeg")?);
    cmd.args([
        "-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", source, "-threads", "1",
    ]);
    match format {
        "mp4" => {
            cmd.args(["-c:v", "mpeg4"]);
        }
        "apng" => {
            cmd.args(["-plays", "0", "-f", "apng"]);
        }
        _ => {}
    }
    cmd.arg(process::display(&path));
    let (status, _, error) = process::completed_while(&mut cmd, &[], 30, || Ok(()))?;
    ensure!(
        status.success(),
        "Cannot create synthetic {format} fixture: {error}"
    );
    if !f.c.touched.contains(&name) {
        f.c.touched.push(name.clone());
    }
    Ok(name)
}
#[test]
fn standalone_timing_requires_the_delivered_effect_at_the_measured_motion() -> Result<()> {
    let mut f = Fixture::new()?;
    f.add("tap.wav",click(false))?;
    let path=f.c.path.join("action.mp4");
    let make = |delay: &str| -> Result<()> {
        let mut cmd = process::hidden(process::find("ffmpeg").context("Missing FFmpeg")?);
        cmd.current_dir(&f.c.path).args(["-nostdin","-v","error","-y","-f","lavfi","-i",
            "color=c=black:s=96x64:r=24:d=1,drawbox=x=16:y=16:w=40:h=32:c=white:t=fill:enable=gte(t\\,0.5)",
            "-itsoffset",delay,"-i","tap.wav","-c:v","mpeg4","-threads","1","-c:a","aac","-b:a","128k","action.mp4"]);
        let (status, _, error) = process::completed_while(&mut cmd, &[], 30, || Ok(()))?;
        ensure!(status.success(),"Unable to mux timing fixture {error}");
        Ok(())
    };
    make("0.5")?;
    f.c.touched.push("action.mp4".into());
    let row=f.check("audiovisual")?;
    assert!(s(&row,"observed").contains("\"firstMovementFrame\":12"));
    let proof:Observation=serde_json::from_value(row["assetProof"].clone())?;
    motion::verify(&f.h,s(&f.run,"project"),&f.c,&proof,false)?;
    let mut wrong=proof.clone();
    wrong.fingerprint=String::new();
    assert!(motion::verify(&f.h,s(&f.run,"project"),&f.c,&wrong,true).is_err());
    make("0.7")?;
    assert!(f.h.validate_asset(&f.run,&f.c,&row).is_err());
    let reason=f.check("audiovisual").unwrap_err();
    assert!(format!("{reason:#}").contains("Align the cue"),"{reason:#}");
    fs::write(f.c.path.join("tap.wav"),click(true))?;
    assert!(f.check("audiovisual").is_err());
    fs::remove_file(path)?;
    assert!(f.check("audiovisual").is_err());
    Ok(())
}

#[test]
fn standalone_motion_decodes_animated_formats_and_rechecks_each_export() -> Result<()> {
    let mut f = Fixture::new()?;
    for format in ["gif", "apng", "mp4"] {
        f.c.touched.clear();
        export(&mut f, format, false)?;
        let row = f.check("motion")?;
        let report = s(&row, "observed");
        assert!(
            report.contains("\"frames\":5") && report.contains("\"durationMs\":1000"),
            "{report}"
        );
        let frames = row["assetProof"]["images"].as_array().unwrap();
        assert!(frames.len() >= 2);
        for frame in frames {
            let file = f.h.object(s(&f.run, "project"), frame.as_str().unwrap())?;
            let decoded = image::load_from_memory(&fs::read(file)?)?;
            assert_eq!((decoded.width(), decoded.height()), (64, 48));
        }
        export(&mut f, format, true)?;
        assert!(f.h.validate_asset(&f.run, &f.c, &row).is_err());
        let frozen = f.check("motion").expect_err("Frozen sequence passed");
        assert!(frozen.to_string().contains("frozen"), "{frozen:#}");
    }
    export(&mut f, "gif", false)?;
    assert!(
        f.check("motion").is_err(),
        "An animated sibling must not cover a frozen movie"
    );
    f.c.touched.retain(|p| p.ends_with(".gif"));
    let mut row = f.check("motion")?;
    f.c.tree = "c".repeat(40);
    assert!(f.h.validate_asset(&f.run, &f.c, &row).is_err());
    f.c.tree = "b".repeat(40);
    row["assetProof"]["images"][0] = json!("other");
    assert!(f.h.validate_asset(&f.run, &f.c, &row).is_err());
    f.add("other.gif", b"not motion")?;
    assert!(f.check("motion").is_err());
    Ok(())
}

#[test]
#[ignore = "real isolated Blender with synthetic cube only"]
fn blender_companion_and_projected_mesh() -> Result<()> {
    let mut f = Fixture::new()?;
    let sample = blender::fixture(&f.c.path)?;
    f.add("sample.blend", sample)?;
    f.add(
        "Sample.py",
        "import bpy\nprint(bpy.context.scene)\nraise RuntimeError('Do not execute a generator')\n",
    )?;
    export(&mut f,"mp4",false)?;
    let checks = requirements_for(&f.run, &f.c, &[]);
    assert!(
        checks.iter().any(|k| k == "blender-source")
            && !checks.iter().any(|k| k == "runtime-python"),
        "{checks:?}"
    );
    inspect(&f.c, &f.run, "blender-source", &|| Ok(()))?;
    let video=f.check("motion")?;
    assert!(s(&video,"observed").contains("\"audioStreams\":0"));
    let proof = f.check("visual")?;
    assert_eq!(proof["artifacts"].as_array().unwrap().len(), 3);
    fs::write(f.c.path.join("sample.blend"), b"corrupt")?;
    assert!(f.h.validate_asset(&f.run, &f.c, &proof).is_err());
    fs::create_dir(f.c.path.join("tests"))?;
    assert!(
        requirements_for(&f.run, &f.c, &[])
            .iter()
            .any(|k| k == "runtime-python")
    );
    Ok(())
}
