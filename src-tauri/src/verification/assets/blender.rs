//! Run only the bundled inspection script, inside the same Windows isolation
//! boundary as the media decoders. No installation or project is made writable.
use super::*;
use crate::codex::inventory;

pub(super) fn scene(p: &str) -> bool {
    p.to_ascii_lowercase().ends_with(".blend")
}

fn execute(
    tool: &Path,
    input: Option<&Path>,
    guard: &dyn Fn() -> Result<()>,
) -> Result<tempfile::TempDir> {
    guard()?;
    let isolated = process::Isolation::new()?;
    let private = tempfile::tempdir()?;
    let scratch = tempfile::tempdir()?;
    isolated.initialize(&private, false)?;
    isolated.initialize(&scratch, true)?;
    let home = scratch.path().join("home");
    isolated.home(&home)?;
    let script = private.path().join("inspect_scene.py");
    fs::write(&script, include_bytes!("blender_check.py"))?;
    // Store builds can live outside Program Files. Copy the bundled runtime
    // into the AppContainer's own read-only directory, never change host ACLs.
    let base = tool.parent().context("Missing Blender location.")?;
    let [major, minor, _, _] = inventory::version(tool).context("Missing Blender version.")?;
    let release = format!("{major}.{minor}");
    let dest = private.path().join("Blender");
    let last = std::cell::Cell::new(std::time::Instant::now());
    let pulse = || {
        if last.get().elapsed().as_millis() >= 300 {
            guard()?;
            last.set(std::time::Instant::now());
        }
        Ok(())
    };
    use crate::verification::runner::tools::copy_selected;
    copy_selected(
        base,
        &dest,
        |name, dir| {
            !dir && (name == "blender.exe" || name.ends_with(".dll") || name.ends_with(".manifest"))
        },
        &pulse,
    )?;
    for dir in [
        "blender.shared",
        "blender.crt",
        &format!("{release}/datafiles"),
        &format!("{release}/scripts"),
        &format!("{release}/python"),
    ] {
        if base.join(dir).is_dir() {
            let src = projects::within(base, dir, true)?;
            copy_selected(
                &src,
                &dest.join(dir),
                |name, _| {
                    !matches!(
                        name,
                        "__pycache__" | "addons" | "addons_core" | "tests" | "test" | "ensurepip"
                    ) && !name.ends_with(".pdb")
                },
                &pulse,
            )?;
        }
    }
    let exe = dest.join("blender.exe");
    ensure!(
        artifacts::digest(&exe)? == artifacts::digest(tool)?,
        "Blender changed during staging."
    );
    let mut cmd = isolated.command(&exe, &home);
    for (key, dir) in [
        ("BLENDER_USER_RESOURCES", "resources"),
        ("BLENDER_USER_EXTENSIONS", "extensions"),
        ("BLENDER_USER_CONFIG", "config"),
        ("BLENDER_USER_SCRIPTS", "scripts"),
        ("BLENDER_USER_CACHE", "cache"),
    ] {
        fs::create_dir_all(home.join(dir))?;
        cmd.env(key, process::display(&home.join(dir)));
    }
    cmd.args([
        "--background",
        "--factory-startup",
        "--disable-autoexec",
        "--offline-mode",
        "--threads",
        "2",
        "--python-exit-code",
        "1",
        "--python",
    ])
    .arg(process::display(&script))
    .arg("--");
    if let Some(from) = input {
        let dest = private.path().join("input.blend");
        ensure!(
            from.metadata()?.len() <= 1024 * 1024 * 1024,
            "Use a packed scene under 1 GB."
        );
        fs::copy(from, &dest)?;
        ensure!(
            artifacts::digest(from)? == artifacts::digest(&dest)?,
            "Scene changed during inspection."
        );
        cmd.arg(process::display(&dest));
    } else {
        cmd.arg("fixture");
    }
    cmd.arg(process::display(scratch.path()));
    let (status, stdout, stderr) = process::completed_isolated(&mut cmd, 150, guard, &isolated)
        .context("Cannot start isolated Blender for the scene check.")?;
    #[cfg(test)]
    if !status.success() {
        eprintln!(
            "Synthetic Blender check {status} {} {}",
            stdout.chars().take(650).collect::<String>(),
            stderr.chars().take(500).collect::<String>()
        );
    }
    if stdout.contains("Pack external data") || stderr.contains("Pack external data") {
        bail!("The scene needs external data. Pack resources before verification.")
    }
    ensure!(
        status.success(),
        "Isolated Blender could not inspect this scene ({status}). Check the version and packed mesh geometry."
    );
    Ok(scratch)
}

fn project(points: &[u8], angle: f32) -> Result<image::RgbImage> {
    let (sn, cs) = angle.sin_cos();
    let mut low = [f32::MAX; 2];
    let mut high = [f32::MIN; 2];
    let mut coords = vec![];
    for p in points.chunks_exact(12) {
        let f = |i: usize| f32::from_le_bytes(p[i..i + 4].try_into().unwrap());
        let (x, y, z) = (f(0), f(4), f(8));
        let xy = [x * cs - y * sn, z * 0.92 - (x * sn + y * cs) * 0.39];
        for j in 0..2 {
            ensure!(xy[j].is_finite(), "Invalid mesh position.");
            low[j] = low[j].min(xy[j]);
            high[j] = high[j].max(xy[j]);
        }
        coords.push(xy);
    }
    let span = (high[0] - low[0]).max(high[1] - low[1]);
    ensure!(span.is_finite() && span > 0.0000001, "Collapsed mesh.");
    let mut view = image::RgbImage::from_pixel(448, 448, image::Rgb([25, 29, 36]));
    let mut visible = 0;
    for p in coords {
        let pixel = |j: usize| {
            (224.0 + ((p[j] - low[j]) - (high[j] - low[j]) * 0.5) / span * 400.0).clamp(3.0, 444.0)
                as u32
        };
        let (x, y) = (pixel(0), 447 - pixel(1));
        if view.get_pixel(x, y)[0] == 25 {
            visible += 1;
        }
        for u in x - 1..=x + 1 {
            for v in y - 1..=y + 1 {
                view.put_pixel(u, v, image::Rgb([156, 195, 223]));
            }
        }
    }
    ensure!(visible >= 3, "No distinct projected surface points.");
    Ok(view)
}
fn inputs(h: &Harness, pid: &str, c: &Candidate) -> Result<(std::path::PathBuf, String)> {
    ensure!(
        crate::plugins::enabled(&h.project(pid)?, "blender"),
        "Enable Blender for this project to check the scene."
    );
    let (tool, version, _) = inventory::blender(&c.base.repo)
        .context("Install a compatible Blender to inspect the scene.")?;
    let mut sources = vec![];
    for name in c.touched.iter().filter(|name| scene(name)) {
        sources.push((
            name,
            artifacts::digest(&projects::within(&c.path, name, true)?)?,
        ));
    }
    ensure!(
        !sources.is_empty() && sources.len() <= 8,
        "Inspect one to eight Blender scenes per update."
    );
    let digest = hash(serde_json::to_vec(&(
        sources,
        version,
        artifacts::digest(&tool)?,
        hash(include_bytes!("blender_check.py")),
    ))?);
    Ok((tool, digest))
}

pub(super) fn run(
    h: &Harness,
    pid: &str,
    c: &Candidate,
    guard: &dyn Fn() -> Result<()>,
) -> Result<Observation> {
    let (tool, fingerprint) = inputs(h, pid, c)?;
    ensure!(
        crate::storage::free(&std::env::temp_dir())? >= 1536 * 1024 * 1024,
        "Free 1.5 GB of temporary disk space for isolated Blender verification."
    );
    let mut images = vec![];
    let mut report = vec![];
    for name in c.touched.iter().filter(|name| scene(name)) {
        let input = projects::within(&c.path, name, true)?;
        let result = execute(&tool, Some(&input), guard)?;
        let file = projects::within(result.path(), "proof.json", true)?;
        ensure!(
            file.metadata()?.len() < 4096,
            "Invalid Blender observation."
        );
        let rows: Vec<Value> = serde_json::from_slice(&fs::read(file)?)?;
        ensure!((1..=3).contains(&rows.len()), "Missing scene samples.");
        for (i, row) in rows.iter().enumerate() {
            guard()?;
            let data = projects::within(result.path(), &format!("{i}.xyz"), true)?;
            let size = data.metadata()?.len();
            ensure!(
                (36..=20_000_000).contains(&size)
                    && size % 12 == 0
                    && size / 12 == n(row, "points") as u64
                    && n(row, "faces") > 0
                    && n(row, "meshes") > 0,
                "Invalid evaluated geometry."
            );
            let preview = project(&fs::read(&data)?, 0.36 + i as f32 * 0.7)?;
            let output = tempfile::Builder::new()
                .suffix(".png")
                .tempfile_in(&c.folder)?;
            preview.save(output.path())?;
            let item = h.retain_file(
                pid,
                "verification",
                &format!("mesh-{}-{i}.png", &hash(name)[..12]),
                output.path(),
                false,
                &format!(
                    "Projected mesh vertices of {name}, frame {}",
                    n(row, "frame")
                ),
            )?;
            images.push(s(&item, "id").to_owned());
        }
        report.push(json!({"file":name,"samples":rows}));
    }
    ensure!(
        fingerprint == inputs(h, pid, c)?.1,
        "Scene or tool changed during inspection."
    );
    Ok(Observation {
        observed: format!(
            "Opened isolated Blender scenes and projected mesh vertices. Material and motion quality require preview review. {}",
            json!(report)
        ),
        artifacts: images.clone(),
        images,
        capture: None,
        fingerprint,
    })
}
pub(super) fn verify(h: &Harness, pid: &str, c: &Candidate, proof: &Observation) -> Result<()> {
    ensure!(
        proof.fingerprint == inputs(h, pid, c)?.1
            && proof.capture.is_none()
            && !proof.images.is_empty(),
        "Scene or reader changed. Repeat verification."
    );
    Ok(())
}

#[cfg(test)]
pub(super) fn fixture(root: &Path) -> Result<Vec<u8>> {
    let (exe, _, _) = inventory::blender(root).context("Blender fixture missing")?;
    let dir = execute(&exe, None, &|| Ok(()))?;
    Ok(fs::read(dir.path().join("sample.blend"))?)
}
