pub(crate) mod editor;
mod headroom;
mod runner;
mod timing;
mod windows;
pub(crate) use timing::Deferred;
mod analysis;
pub(crate) use analysis::samples;
pub mod checks;
use crate::{Harness, policy::Operation, process, projects, secrets, store::*};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, sync::atomic::Ordering};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct CaptureRequest {
    pub scene: String,
    pub action: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub live: bool,
    pub record: bool,
    pub second: bool,
    pub multiplayer: bool,
    pub performance: bool,
    pub min_fps: u32,
    pub writing_suite: bool,
}
impl Default for CaptureRequest {
    fn default() -> Self {
        Self {
            scene: String::new(),
            action: String::new(),
            width: 960,
            height: 540,
            frames: 60,
            live: false,
            record: false,
            second: true,
            multiplayer: false,
            performance: false,
            min_fps: 30,
            writing_suite: false,
        }
    }
}
impl CaptureRequest {
    fn validate(&self, root: &Path) -> Result<()> {
        ensure!(
            (320..=2560).contains(&self.width)
                && (180..=1440).contains(&self.height)
                && (48..=600).contains(&self.frames)
                && (10..=240).contains(&self.min_fps),
            "Use a supported resolution, 48–600 frames and 10–240 minimum FPS."
        );
        ensure!(
            self.action.len() <= 100 && !self.action.chars().any(char::is_control),
            "Invalid input action."
        );
        if !self.scene.is_empty() {
            ensure!(
                self.scene.ends_with(".tscn")
                    && projects::within(root, &self.scene, true)?.is_file(),
                "Choose a project scene (.tscn)."
            );
        }
        Ok(())
    }
}

pub(crate) struct CapturePlan<'a> {
    pub request: &'a CaptureRequest,
    pub previous: Option<&'a Value>,
}
impl Harness {
    pub fn capture(&self, project: &str, key: &str, request: &CaptureRequest) -> Result<Value> {
        let p = self.require(project, Operation::GameTest, false)?;
        self.capture_at(
            project,
            key,
            Path::new(s(&p, "root")),
            CapturePlan {
                request,
                previous: None,
            },
            "",
            &|| Ok(()),
        )
    }
    pub fn stop_capture(&self, project: &str, key: &str) -> Result<()> {
        self.write(|tx| {
            let mut row = tx.get("captures", key)?;
            ensure!(
                row["project"] == project && row["status"] == "running",
                "This test has already finished."
            );
            row["status"] = json!("stopping");
            tx.put("captures", &row)
        })
    }
    pub(crate) fn capture_at(
        &self,
        project: &str,
        key: &str,
        source: &Path,
        plan: CapturePlan<'_>,
        run: &str,
        guard: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<Value> {
        valid_id(key)?;
        let p = self.require(project, Operation::GameTest, false)?;
        let CapturePlan { request, previous } = plan;
        request.validate(source)?;
        let binding = if let Some(prior) = previous {
            ensure!(
                request.performance
                    && !request.live
                    && prior["run"] == run
                    && prior["project"] == project
                    && prior["request"] == json!(request)
                    && prior["status"] == "captured"
                    && yes(&prior["report"]["benchmark"], "deferred"),
                "Only a matching deferred timing pass can be repeated."
            );
            hash(serde_json::to_vec(&json!([
                project,
                source,
                request,
                run,
                prior["id"]
            ]))?)
        } else {
            hash(serde_json::to_vec(&json!([project, source, request, run]))?)
        };
        let recording = request.record && previous.is_none();
        if let Some(previous)=self.write(|tx|{
            if let Some(row)=tx.find("captures",key)?{ensure!(row["binding"]==binding,"Different test already owns this request.");return Ok(Some(row));}
            if request.performance{
                let other=tx.list("tasks")?.iter().any(|t|matches!(s(t,"status"),"working"|"verifying")&&(s(t,"run")!=run||t["role"]!="verification"));
                if other{return Err(Deferred("Other work is active".to_owned()).into());}
            }
            tx.put("captures",&json!({"id":key,"run":run,"binding":binding,"project":project,"request":request,"status":"running","at":now()}))?;
            Ok(None)
        })?{return Ok(previous);}
        let poll = || {
            ensure!(!self.0.stopping.load(Ordering::Acquire), "Harness stopped.");
            guard()?;
            let current = self.require(project, Operation::GameTest, false)?;
            ensure!(
                p["permission"] == current["permission"]
                    && p["extensionDigest"] == current["extensionDigest"]
                    && p["plugins"] == current["plugins"],
                "Permission changed during game test."
            );
            ensure!(
                self.write(|tx| tx.get("captures", key))?["status"] == "running",
                "Game test cancelled."
            );
            Ok(())
        };
        let result = (|| -> Result<Value> {
            let _guard = self.0.render.try_lock().map_err(|_| {
                anyhow::anyhow!("The renderer is busy. Wait for the current game test.")
            })?;
            poll()?;
            let needs: &[&str] = if recording {
                &["godot", "ffmpeg", "ffprobe"]
            } else {
                &["godot"]
            };
            let owner = if run.is_empty() {
                None
            } else {
                self.write(|tx| {
                    Ok(tx.scoped("tasks", project, None)?.into_iter().find(|t| {
                        t["run"] == run && t["role"] == "verification" && t["status"] == "working"
                    }))
                })?
            };
            let _scope = self.tool_scope(project, owner.as_ref(), needs)?;
            let exe = process::find("godot")
                .context("Set GODOT_PATH to the external Godot 4 executable and retry.")?;
            let deps = runner::dependencies(source)?;
            let recipe = crate::extensions::game(&p);
            if recipe.is_some() {
                crate::plugins::require_match(&p)?;
            }
            let fingerprint = runner::fingerprint(&deps, request, &exe, recipe)?;
            if let Some(prior) = previous {
                ensure!(
                    prior["report"]["fingerprint"] == fingerprint,
                    "The scene or its dependencies changed. Run the scene again."
                );
            }
            let frames = request.width as u64 * request.height as u64 * request.frames as u64;
            let estimate = if recording {
                frames * (1 + request.multiplayer as u64 + request.second as u64)
            } else {
                16 * 1024 * 1024
            };
            let dir = self.storage_path(project, "renders", estimate)?;
            let temp = tempfile::Builder::new().prefix("game-").tempdir_in(&dir)?;
            // The Steam editor uses settings beside the binary, even with a private APPDATA.
            // Stage one byte-verified, self-contained engine for this test only.
            let engine = tempfile::Builder::new()
                .prefix("engine-")
                .tempdir_in(self.profile())?;
            let boundary = process::Isolation::new()?;
            // Windows appends a package-specific Temp path. A nested capture
            // archive can put this beyond MAX_PATH before the editor starts.
            let homes = tempfile::tempdir()?;
            boundary.initialize(&homes, true)?;
            boundary.initialize(&temp, true)?;
            boundary.initialize(&engine, false)?;
            let portable = engine.path().join("godot.exe");
            std::fs::copy(&exe, &portable)?;
            ensure!(
                crate::artifacts::digest(&portable)? == crate::artifacts::digest(&exe)?,
                "Incomplete engine copy."
            );
            // Settings belong in the isolated home, separate from the read-only engine.
            let progress = |msg: &str| {
                self.write(|tx| {
                    let mut row = tx.get("captures", key)?;
                    ensure!(row["status"] == "running", "Game test cancelled.");
                    row["progress"] = json!(msg);
                    tx.put("captures", &row)
                })
            };
            let env = runner::Environment {
                recipe,
                folder: temp.path(),
                source,
                deps: &deps,
                capture: request,
                exe: (&portable, &boundary),
                homes: homes.path(),
                poll: &poll,
                progress: &progress,
            };
            let (results, benchmark) = if previous.is_some() {
                env.timing()?
            } else {
                env.run()?
            };
            progress("Checking recorded evidence")?;
            poll()?;
            ensure!(
                deps == runner::dependencies(source)?,
                "Tested project changed. Capture a new revision."
            );
            let mut report = match analysis::measure(self, project, key, request, &results) {
                Ok(report) => report,
                Err(error) => {
                    // Some files may only exist here if the staging drive filled.
                    let retained = temp.keep();
                    return Err(error.context(format!(
                        "Capture retained for recovery in {}",
                        process::display(&retained)
                    )));
                }
            };
            report["fingerprint"] = json!(fingerprint);
            report["benchmark"] = benchmark;
            if let Some(prior) = previous {
                timing::preserve(prior, &mut report)?;
                for item in report["artifacts"]
                    .as_array()
                    .context("Missing evidence inventory.")?
                {
                    self.object(project, item.as_str().context("Invalid evidence link.")?)?;
                }
            }
            poll()?;
            Ok(report)
        })();
        let record = self.write(|tx| {
            let mut row = tx.get("captures", key)?;
            match &result {
                Ok(report) if row["status"] == "running" => {
                    row["status"] = json!("captured");
                    row["report"] = report.clone();
                }
                _ if row["status"] == "stopping" => row["status"] = json!("cancelled"),
                Err(e) => {
                    row["status"] = json!("failed");
                    row["reason"] = json!(secrets::redact(&format!("{e:#}")));
                }
                _ => row["status"] = json!("interrupted"),
            }
            row["progress"] = Value::Null;
            row["end"] = json!(now());
            tx.put("captures", &row)?;
            tx.audit(
                &row,
                "Game test",
                &format!("{} {}", s(&row, "status"), s(&row, "reason")),
            )?;
            Ok(row)
        })?;
        result?;
        ensure!(record["status"] == "captured", "Test did not finish.");
        Ok(record)
    }
}

// The AppContainer denies drive metadata and display change subscriptions.
// Godot 4.8 logs these optional queries as errors even after a clean import
// or render. Require the exact native call site. Keep both in the evidence.
pub(crate) fn engine_failed(log: &str) -> bool {
    let mut lines = log.lines().map(str::trim).peekable();
    while let Some(line) = lines.next() {
        if line.contains("SCRIPT ERROR") || line.contains("Parse Error") {
            return true;
        }
        if !line.contains("ERROR:") {
            continue;
        }
        let source = lines.peek().copied().unwrap_or_default();
        match (line, source) {
            (
                r#"ERROR: Method/function failed. Returning: """#,
                "at: get_filesystem_type (drivers/windows/dir_access_windows.cpp:419)",
            )
            | (
                r#"ERROR: Condition "((HRESULT)(wd->disp_info->add_AdvancedColorInfoChanged(wd->handler.Get(), &wd->token)) < 0)" is true. Returning: wd"#,
                "at: create_wd (platform/windows/winrt_utils.cpp:474)",
            ) => {
                lines.next();
            }
            _ => return true,
        }
    }
    false
}
#[cfg(test)]
mod diagnostics {
    #[test]
    fn only_known_metadata_queries_are_nonfatal() {
        let drive = "ERROR: Method/function failed. Returning: \"\"\n   at: get_filesystem_type (drivers/windows/dir_access_windows.cpp:419)";
        assert!(!super::engine_failed(drive));
        assert!(super::engine_failed(drive.lines().next().unwrap()));
        assert!(super::engine_failed(
            &drive.replace("dir_access_windows.cpp", "project.gd")
        ));
        assert!(super::engine_failed(&format!(
            "{drive}\nSCRIPT ERROR: Invalid scene."
        )));
        assert!(super::engine_failed(&format!(
            "{drive}\nERROR: missing texture"
        )));
    }
}
