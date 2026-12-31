use super::*;

const SCENE: &str = r#"[gd_scene load_steps=2 format=3]
[ext_resource type="Script" path="res://viewer.gd" id="1"]
[node name="Sheet" type="Control"]
anchor_right = 1.0
anchor_bottom = 1.0
script = ExtResource("1")
"#;
const PROJECT: &str = r#"config_version=5
[application]
config/name="Standalone asset review"
run/main_scene="res://viewer.tscn"
[rendering]
renderer/rendering_method="gl_compatibility"
environment/defaults/default_clear_color=Color(0.097, 0.12, 0.16, 1.0)
"#;

fn self_contained(path: &Path, ext: &str) -> Result<()> {
    let size = path.metadata()?.len();
    ensure!(
        (1..=256 * 1024 * 1024).contains(&size),
        "Review a nonempty asset up to 256 MiB per file."
    );
    match ext {
        "png" | "jpg" | "jpeg" | "tga" | "bmp" | "webp" | "exr" => {}
        "obj" => {
            let source = fs::read_to_string(path)?;
            for line in source
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.starts_with('#'))
            {
                let directive = line.split_whitespace().next().unwrap_or("");
                ensure!(
                    matches!(directive, "v" | "vt" | "vn" | "f" | "o" | "g" | "s" | "vp"),
                    "Export one self-contained OBJ mesh without material references, or use a self-contained GLB."
                );
            }
        }
        "svg" => {
            ensure!(
                size <= 8 * 1024 * 1024,
                "Simplify the SVG before previewing it."
            );
            let svg = fs::read_to_string(path)?.to_ascii_lowercase();
            ensure!(
                ![
                    "<!entity",
                    "<!doctype",
                    "<script",
                    "<foreignobject",
                    "<image",
                    "href",
                    "@import",
                    "<animate",
                    "<set ",
                    "<?xml-stylesheet",
                    "<style",
                    "javascript:",
                    "file:",
                    "data:"
                ]
                .iter()
                .any(|f| svg.contains(f))
                    && svg
                        .split("url(")
                        .skip(1)
                        .all(|part| part.trim_start().starts_with('#')),
                "Use a static SVG with internal paths, colours and gradients. External sources, scripts and animation need a separate review."
            );
        }
        "gltf" | "glb" => {
            let data = fs::read(path)?;
            let doc: Value = if ext == "glb" {
                ensure!(
                    data.len() >= 20 && &data[0..4] == b"glTF" && &data[16..20] == b"JSON",
                    "Malformed GLB header."
                );
                let len = u32::from_le_bytes(data[12..16].try_into()?) as usize;
                serde_json::from_slice(data.get(20..20 + len).context("Missing GLB metadata.")?)?
            } else {
                serde_json::from_slice(&data)?
            };
            ensure!(doc["asset"]["version"] == "2.0", "Choose a glTF 2.0 model.");
            for section in ["buffers", "images"] {
                for entry in doc[section].as_array().into_iter().flatten() {
                    if let Some(url) = entry["uri"].as_str() {
                        ensure!(
                            url.starts_with("data:") && url.contains(";base64,"),
                            "External model dependencies need a self-contained glTF or GLB export."
                        );
                    }
                }
            }
            ensure!(
                doc["animations"].as_array().is_none_or(Vec::is_empty),
                "An animated model needs an active project scene for motion verification."
            );
        }
        _ => bail!(
            "No isolated visual reader for .{ext}. Supply a supported static image, a self-contained OBJ or glTF export, or an active project scene for this format."
        ),
    }
    Ok(())
}

struct Sheet {
    temp: tempfile::TempDir,
    ordered: Vec<String>,
}
impl Sheet {
    fn prepare(c: &Candidate) -> Result<Self> {
        let temp = tempfile::Builder::new()
            .prefix("asset-")
            .tempdir_in(&c.folder)?;
        let dir = temp.path();
        fs::write(dir.join("project.godot"), PROJECT)?;
        fs::write(dir.join("viewer.tscn"), SCENE)?;
        fs::write(dir.join("viewer.gd"), include_str!("viewer.gd"))?;
        let mut items = vec![];
        let mut ordered = vec![];
        for name in &c.touched {
            let Some(kind) = asset(name) else { continue };
            if matches!(kind, Asset::Sound | Asset::Motion)
                || (blender::scene(name) && mixed_blender(c))
            {
                continue;
            }
            let source = projects::within(&c.path, name, true)
                .with_context(|| format!("No current file for visual verification of {name}."))?;
            let ext = name
                .rsplit('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            self_contained(&source, &ext).with_context(|| format!("Cannot render {name}."))?;
            let file = format!("item-{:03}.{ext}", items.len());
            let copy = dir.join(&file);
            fs::copy(&source, &copy)?;
            let digest = artifacts::digest(&source)?;
            ensure!(
                digest == artifacts::digest(&copy)?,
                "Visual source changed during staging."
            );
            ordered.push(name.clone());
            items.push(json!({"file":file,"source":name,"digest":digest}));
        }
        ensure!(
            !items.is_empty(),
            "No directly renderable visual file was delivered. For artwork drawn in code, include a rendered export with the source and a test matching the two. For an interface, material or effect, supply an active scene."
        );
        fs::write(dir.join("gallery.json"), serde_json::to_vec(&items)?)?;
        Ok(Self { temp, ordered })
    }
}

fn observation(sheet: &Sheet, record: &Value) -> Result<Observation> {
    let report = &record["report"];
    let details = crate::game::checks::assess(record, "visual")?;
    crate::game::checks::assess(record, "runtime")?;
    let mut images = Vec::new();
    for seat in report["seats"]
        .as_array()
        .context("No rendered asset views.")?
    {
        let metrics = &seat["metrics"];
        for i in 0..sheet.ordered.len() {
            let key = format!("visible {i}");
            ensure!(
                n(&metrics["assertions"]["checks"], &key) == 4,
                "Missing per-asset pixels for {}.",
                sheet.ordered[i]
            );
        }
        for shot in metrics["screens"]
            .as_array()
            .context("Frame evidence unavailable.")?
        {
            images.push(s(shot, "artifact").to_owned());
        }
    }
    Ok(Observation {
        observed: format!(
            "Actual files, left to right then top to bottom {}. Neutral lighting and multiple model angles. {details}",
            json!(sheet.ordered)
        ),
        artifacts: serde_json::from_value(report["artifacts"].clone())?,
        images,
        capture: Some(s(record, "id").to_owned()),
        fingerprint: s(report, "fingerprint").to_owned(),
    })
}

pub(super) fn run(
    h: &Harness,
    project: &str,
    c: &Candidate,
    run: &str,
    guard: &(dyn Fn() -> Result<()> + Sync),
) -> Result<Observation> {
    let sheet = Sheet::prepare(c)?;
    let request = crate::game::CaptureRequest {
        frames: 48,
        ..Default::default()
    };
    let settings = crate::game::CapturePlan {
        request: &request,
        previous: None,
    };
    let record = h.capture_at(project, &id(), sheet.temp.path(), settings, run, guard)?;
    observation(&sheet, &record)
}

pub(super) fn verify(
    h: &Harness,
    project: &str,
    c: &Candidate,
    row: &Value,
    proof: &Observation,
) -> Result<()> {
    let sheet = Sheet::prepare(c)?;
    let key = proof.capture.as_deref().context("Missing asset capture.")?;
    let record = h.validate_capture(project, key, sheet.temp.path())?;
    ensure!(
        record["run"] == row["run"] && observation(&sheet, &record)? == *proof,
        "Standalone image evidence changed."
    );
    Ok(())
}
