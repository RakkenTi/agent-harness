use super::{CaptureRequest, headroom, windows};
use crate::{artifacts, process, projects, secrets, store::*};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    net::UdpSocket,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const PROBE: &str = include_str!("probe.gd");
pub(super) struct Seat {
    pub output: PathBuf,
    folder: PathBuf,
    home: PathBuf,
    options: Value,
}
pub(super) struct Run {
    pub out: PathBuf,
    pub data: Value,
    pub log: String,
    pub seat: String,
}

pub(super) fn dependencies(root: &Path) -> Result<BTreeMap<String, String>> {
    ensure!(
        root.join("project.godot").is_file(),
        "Open a Godot project containing project.godot."
    );
    let mut deps = BTreeMap::new();
    for entry in projects::tree(root) {
        let entry = entry?;
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let name = entry
            .path()
            .strip_prefix(root)?
            .to_str()
            .context("Unsupported project path")?
            .replace('\\', "/");
        ensure!(
            !matches!(
                name.as_str(),
                "agent_probe_main.gd" | "agent_probe_options.json"
            ),
            "Reserved probe name already exists in the project."
        );
        let file = projects::within(root, &name, true)?;
        deps.insert(name, artifacts::digest(&file)?);
    }
    ensure!(
        deps.contains_key("project.godot"),
        "The Godot manifest is excluded from the isolated copy."
    );
    Ok(deps)
}
pub(super) fn fingerprint(
    deps: &BTreeMap<String, String>,
    req: &CaptureRequest,
    exe: &Path,
    recipe: Option<&crate::extensions::Game>,
) -> Result<String> {
    Ok(hash(serde_json::to_vec(&json!([
        deps,
        req,
        hash(PROBE),
        recipe.map(|_| crate::extensions::metadata()["digest"].clone()),
        "appcontainer-1",
        artifacts::digest(exe)?,
        env!("CARGO_PKG_VERSION")
    ]))?))
}
fn clean_log(path: &Path) -> String {
    let Ok(raw) = fs::read_to_string(path) else {
        return String::new();
    };
    secrets::redact(&raw).chars().take(128_000).collect()
}
fn launch(
    seat: &Seat,
    exe: (&Path, &process::Isolation),
    args: &[String],
    label: &str,
    live: bool,
    poll: &dyn Fn() -> Result<()>,
) -> Result<(u32, String)> {
    let path = seat.output.join(format!("{label}.log"));
    let mut flags = vec![
        "--path".into(),
        process::display(&seat.folder),
        "--log-file".into(),
        process::display(&path),
    ];
    flags.extend_from_slice(args);
    let result = windows::launch(
        exe,
        &seat.folder,
        &seat.home,
        &flags,
        seat.options["preview"].as_str(),
        live,
        if label == "import" { 240 } else { 90 },
        poll,
    );
    let log = clean_log(&path);
    let diag = log
        .lines()
        .filter(|l| l.contains("ERROR") || l.contains("Error") || l.contains("WARNING"))
        .take(10)
        .collect::<Vec<_>>()
        .join("\n");
    let pid = result.with_context(|| format!("Godot {label}. {diag}"))?;
    ensure!(
        !super::engine_failed(&log),
        "Godot {label} reported errors. {diag}"
    );
    Ok((pid, log))
}
fn copy(
    root: &Path,
    dest: &Path,
    deps: &BTreeMap<String, String>,
    poll: &dyn Fn() -> Result<()>,
) -> Result<()> {
    fs::create_dir_all(dest)?;
    for (index, (name, sha)) in deps.iter().enumerate() {
        if index % 100 == 0 {
            poll()?;
        }
        let from = projects::within(root, name, true)?;
        let to = dest.join(name);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut src = fs::File::open(from)?;
        let mut out = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&to)?;
        std::io::copy(&mut src, &mut out)?;
        drop(out);
        ensure!(
            artifacts::digest(&to)? == *sha,
            "Dependency changed while preparing {name}. Retry with a current copy."
        );
    }
    Ok(())
}
pub(super) struct Environment<'a> {
    pub recipe: Option<&'a crate::extensions::Game>,
    pub folder: &'a Path,
    pub homes: &'a Path,
    pub source: &'a Path,
    pub deps: &'a BTreeMap<String, String>,
    pub capture: &'a CaptureRequest,
    pub exe: (&'a Path, &'a process::Isolation),
    pub poll: &'a (dyn Fn() -> Result<()> + Sync),
    pub progress: &'a (dyn Fn(&str) -> Result<()> + Sync),
}
impl Environment<'_> {
    fn stage(&self, seat: &str, width: u32, height: u32, performance: bool) -> Result<Seat> {
        let r = self.capture;
        let dir = self
            .folder
            .join(format!("{seat}-{width}-{height}-{performance}-{}", id()));
        let folder = dir.join("scene");
        let home = self.homes.join(id());
        let output = dir.join("out");
        fs::create_dir(&dir)?;
        self.exe.1.home(&home)?;
        fs::create_dir_all(&output)?;
        copy(self.source, &folder, self.deps, self.poll)?;
        let name = format!("Extension-Test-{}", id());
        let mut override_file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join("override.cfg"))?;
        writeln!(
            override_file,
            "\n[application]\nconfig/use_custom_user_dir=true\nconfig/custom_user_dir_name=\"{name}\"\n[display]\nwindow/size/mode=0\nwindow/size/window_width_override={width}\nwindow/size/window_height_override={height}\nwindow/size/always_on_top=false"
        )?;
        drop(override_file);
        let scene = if r.scene.is_empty() {
            String::new()
        } else {
            format!("res://{}", r.scene.replace('\\', "/"))
        };
        let options = json!({"probe":self.recipe.map_or("agent_probe",|c|&c.probe),"peer":self.recipe.map_or("agent_peer_input",|c|&c.peer),"preview":self.recipe.map(|c|&c.preview),"user":name,"scene":scene,"action":r.action,"seat":seat,"out":process::display(&output).replace('\\',"/"),"frames":if performance{r.frames.max(240)}else{r.frames},"performance":performance,"width":width,"height":height});
        let seat = Seat {
            folder,
            home,
            output,
            options,
        };
        // Text-only scenes without class caches or UIDs need no repeated editor pass.
        let simple = self.deps.keys().all(|name| {
            name == "project.godot" || name.ends_with(".tscn") || name.ends_with(".gd")
        }) && self.deps.keys().all(|name| {
            fs::read_to_string(seat.folder.join(name))
                .is_ok_and(|s| !s.contains("uid://") && !s.contains("class_name"))
        });
        let import =
            if simple && (performance || width != r.width || seat.options["seat"] == "guest") {
                "Same text-only dependencies as first clean import.".to_owned()
            } else {
                launch(
                    &seat,
                    self.exe,
                    &["--headless".into(), "--editor".into(), "--import".into()],
                    "import",
                    false,
                    self.poll,
                )?
                .1
            };
        fs::write(seat.output.join("import.txt"), import)?;
        Ok(seat)
    }
    fn exercise(&self, seat: Seat) -> Result<Run> {
        let r = self.capture;
        let v = &seat.options;
        fs::write(seat.folder.join("agent_probe_main.gd"), PROBE)?;
        fs::write(
            seat.folder.join("agent_probe_options.json"),
            serde_json::to_vec(v)?,
        )?;
        let mut args = vec![
            "--windowed".to_owned(),
            "--resolution".into(),
            format!("{}x{}", n(v, "width"), n(v, "height")),
            "--audio-driver".into(),
            "Dummy".into(),
            "--script".into(),
            "res://agent_probe_main.gd".into(),
        ];
        if yes(v, "performance") {
            args.extend(["--disable-vsync".to_owned(), "--max-fps".into(), "0".into()]);
        } else if r.record {
            args.extend([
                "--write-movie".to_owned(),
                process::display(&seat.output.join("capture.avi")),
                "--fixed-fps".into(),
                "30".into(),
            ]);
        }
        let before = v.get("headroom").cloned();
        let (pid, log) = launch(&seat, self.exe, &args, "scene", r.live, self.poll)?;
        let file = seat.output.join("report.json");
        ensure!(
            file.is_file() && file.metadata()?.len() <= 8 * 1024 * 1024,
            "Godot produced no bounded telemetry. {}",
            log.chars().take(900).collect::<String>()
        );
        let mut data: Value = serde_json::from_slice(&fs::read(file)?)?;
        ensure!(
            data["process"] == pid
                && data["seat"] == v["seat"]
                && s(&data, "user").contains(s(v, "user")),
            "Godot instance identity or private user directory did not match. {}",
            data["user"]
        );
        ensure!(
            data["driver"] == "Windows"
                && !s(&data, "gpu").is_empty()
                && n(&data, "drawn") >= n(v, "frames")
                && data["usec"]
                    .as_array()
                    .is_some_and(|a| a.len() == n(v, "frames") as usize),
            "No confirmed active rendering on this desktop. Driver {}, adapter {}, frames {}.",
            data["driver"],
            data["gpu"],
            data["drawn"]
        );
        ensure!(
            r.action.is_empty()
                || data["input"].as_array().is_some_and(|a| a.len() == 2
                    && yes(&a[0], "pressed")
                    && !yes(&a[1], "pressed")),
            "The input sequence was incomplete."
        );
        if let Some(mut load) = before {
            let end = crate::background::host::benchmark(self.folder);
            let conflict = end.interference();
            load["after"] = json!(end);
            load["reason"] = json!(conflict);
            data["contended"] = json!(conflict.is_some());
            data["load"] = load;
        }
        data["performance"] = v["performance"].clone();
        data["resolution"] = json!([v["width"], v["height"]]);
        data["user"] = v["user"].clone();
        let name = s(v, "seat").to_owned();
        Ok(Run {
            out: seat.output,
            data,
            log,
            seat: name,
        })
    }
    fn writing_tests(&self, seat: &Seat) -> Result<Value> {
        let scenario = |name: &str, person: &str, port: u16| -> Result<Value> {
            let file = format!("tests/{name}.tscn");
            ensure!(
                projects::within(&seat.folder, &file, true)?.is_file(),
                "The required {name} scene is missing."
            );
            let mut args = vec![
                "--windowed".into(),
                "--audio-driver".into(),
                "Dummy".into(),
                format!("res://{file}"),
            ];
            let label = if person.is_empty() {
                name.to_owned()
            } else {
                args.extend(["--".into(), person.into(), port.to_string()]);
                format!("{name}-{person}")
            };
            let instance = Seat {
                folder: seat.folder.clone(),
                output: seat.output.clone(),
                home: seat.home.join(&label),
                options: seat.options.clone(),
            };
            self.exe.1.home(&instance.home)?;
            let (pid, log) = launch(&instance, self.exe, &args, &label, false, self.poll)?;
            let passed = log
                .lines()
                .filter(|line| line.trim_start().starts_with("PASS "))
                .count();
            ensure!(
                passed > 0 && !log.contains("Assertion failed") && !log.contains("FAIL "),
                "The {label} scenario produced no passing result or reported a failure."
            );
            Ok(json!({"name":label,"process":pid,"passed":passed,"log":log}))
        };
        let mut results = vec![];
        let recipe = self
            .recipe
            .context("Install and enable the scenario provider for this check.")?;
        for name in &recipe.scenarios {
            results.push(scenario(name, "", 0)?);
        }
        let port = UdpSocket::bind(("127.0.0.1", 0))?.local_addr()?.port();
        let pair = thread::scope(|s| -> Result<_> {
            let host = s.spawn(|| scenario(&recipe.paired, "host", port));
            let limit = Instant::now() + Duration::from_secs(25);
            loop {
                ensure!(
                    !host.is_finished() && Instant::now() < limit,
                    "The local party host did not bind its test port."
                );
                if UdpSocket::bind(("127.0.0.1", port)).is_err() {
                    break;
                }
                (self.poll)()?;
                thread::sleep(Duration::from_millis(80));
            }
            let guest = scenario(&recipe.paired, "guest", port);
            Ok((
                host.join()
                    .map_err(|_| anyhow::anyhow!("Host stopped."))??,
                guest?,
            ))
        })?;
        results.extend([pair.0, pair.1]);
        Ok(json!(results))
    }
    pub(super) fn run(&self) -> Result<(Vec<Run>, Value)> {
        let r = self.capture;
        let mut results = vec![];
        if r.multiplayer {
            let mut host = self.stage("host", r.width, r.height, false)?;
            let mut guest = self.stage("guest", r.width, r.height, false)?;
            let port = UdpSocket::bind(("127.0.0.1", 0))?.local_addr()?.port();
            let token = id();
            for seat in [&mut host, &mut guest] {
                seat.options["token"] = json!(token);
                seat.options["port"] = json!(port);
            }
            let listening = host.output.join("listening");
            let (a, b) = thread::scope(|scope| -> Result<_> {
                let a = scope.spawn(|| self.exercise(host));
                let start = Instant::now();
                while !listening.is_file() {
                    if a.is_finished() {
                        a.join().map_err(|_| anyhow::anyhow!("Host crashed."))??;
                        bail!("Host did not listen.");
                    }
                    (self.poll)()?;
                    ensure!(
                        start.elapsed() < Duration::from_secs(22),
                        "Host did not become ready."
                    );
                    thread::sleep(Duration::from_millis(30));
                }
                let b = self.exercise(guest);
                Ok((a.join().map_err(|_| anyhow::anyhow!("Host crashed."))??, b?))
            })?;
            ensure!(
                a.data["user"] != b.data["user"]
                    && a.data["process"] != b.data["process"]
                    && [&a.data, &b.data]
                        .iter()
                        .all(|v| n(v, "packets") == 2 && yes(v, "peerAcknowledged")),
                "Both isolated seats must exchange a greeting and confirm the other seat’s input."
            );
            results.extend([a, b]);
        } else {
            let seat = self.stage("solo", r.width, r.height, false)?;
            let focused = if r.writing_suite {
                self.writing_tests(&seat)?
            } else {
                Value::Null
            };
            let mut result = self.exercise(seat)?;
            result.data["focused"] = focused;
            results.push(result);
        }
        if r.second {
            let (w, h) = if r.width >= 960 {
                (640, 360)
            } else {
                (1280, 720)
            };
            results.push(self.exercise(self.stage("solo", w, h, false)?)?);
        }
        let (timings, benchmark) = self.timing()?;
        results.extend(timings);
        Ok((results, benchmark))
    }
    pub(super) fn timing(&self) -> Result<(Vec<Run>, Value)> {
        let r = self.capture;
        let mut results = vec![];
        let mut benchmark = Value::Null;
        if r.performance {
            for attempt in 1..=2 {
                (self.poll)()?;
                let mut seat = self.stage("solo", r.width, r.height, true)?;
                (self.progress)("Waiting for two stable resource samples before timing")?;
                let load = headroom::wait(self.folder, self.poll)?;
                if yes(&load, "deferred") {
                    benchmark = load;
                    break;
                }
                (self.progress)("Measuring frame times without recording")?;
                seat.options["headroom"] = load;
                let run = self.exercise(seat)?;
                let busy = yes(&run.data, "contended");
                benchmark =
                    json!({"attempts":attempt,"deferred":busy,"reason":run.data["load"]["reason"]});
                results.push(run);
                // Never retry a valid slow pass. Keep any rejected trace for inspection.
                if !busy {
                    break;
                }
            }
        }
        Ok((results, benchmark))
    }
}
