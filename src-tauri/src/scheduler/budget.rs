use super::*;

pub(super) const PER_WORKER: i64 = 300_000;
pub(super) const PER_RUN: i64 = 900_000;
// perform() routes this marker exclusively to local Git collection. A
// stale marker fails closed there, without falling through to dispatch.
pub(super) fn local_collection(t: &Value) -> bool {
    plan::role(t) == "implementer" && t["retryCollection"].is_object()
}
pub(super) fn render(t: &Value) -> bool {
    if plan::role(t) != "implementer" || local_collection(t) {
        return false;
    }
    let mut still = false;
    let mut frames = 0;
    for p in plan::paths(t) {
        let ext = std::path::Path::new(&p)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "blend" | "glb" | "gltf" | "fbx" | "mp4" | "mkv" | "webm" | "avi" | "mov" | "exr" => {
                return true;
            }
            "png" | "jpg" | "jpeg" | "webp" | "tif" | "tiff" | "hdr" => {
                still = true;
                frames += usize::from(codex::frame_path(&p));
            }
            _ => {}
        }
    }
    // A scene can be generated in memory with only its frames assigned.
    // Keep an ordinary independent icon eligible while a 3D job runs.
    frames >= 2
        || (still
            && s(t, "objective")
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word.eq_ignore_ascii_case("blender")))
}
fn unattended(run: &Value) -> bool {
    yes(run, "background") || crate::background::limits::proactive(run)
}

pub(super) fn watch(j: &Job) -> codex::Watch {
    let editing = plan::role(&j.task) == "implementer";
    let side = j.run["side"].is_object();
    let bounded = editing || j.run["mode"] == "swarm" || side || unattended(&j.run);
    // Lightweight media assignments need the same disposable writes as
    // heavy renders, even when no explicit verification contract was added.
    let outputs = if editing {
        plan::paths(&j.task)
            .into_iter()
            .filter(|p| crate::partials::asset(p))
            .take(64)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    codex::Watch {
        cpu: if bounded {
            j.settings["workerCpu"]
                .as_u64()
                .unwrap_or(35)
                .clamp(10, 100) as u32
        } else {
            0
        },
        minutes: if side {
            5
        } else if bounded {
            j.settings["workerMinutes"]
                .as_u64()
                .unwrap_or(90)
                .clamp(5, 360)
        } else {
            0
        },
        media: editing
            && (!outputs.is_empty()
                || render(&j.task)
                || j.task["resolvedMode"] == "persistent"
                || j.task["outputs"].as_array().is_some_and(|v| !v.is_empty())),
        outputs,
        required_tools: Vec::new(),
    }
}

/// For chat work, Auto is advisory. A model can reread the same context
/// on every tool call, so cumulative token traffic cannot establish a stall.
/// Explicit budgets include all attempts. Unattended work retains both caps.
pub(super) fn hold(tx: &Tx, settings: &Value, task: &Value, run: &Value) -> Result<Option<String>> {
    let automated = unattended(run);
    if local_collection(task)
        || !crate::background::limits::native_worker(task, run)
        || !(automated || run["mode"] == "swarm" || yes(run, "editing") || run["side"].is_object())
    {
        return Ok(None);
    }
    let enabled = |key: &str| match settings[key].as_i64() {
        Some(limit) => limit > 0,
        None => automated,
    };
    if !enabled("workerTokens") && !enabled("runTokens") {
        return Ok(None);
    }
    let mut query = tx.0.prepare_cached(
        "SELECT json_extract(body,'$.task')=?2, json_extract(body,'$.usage')
         FROM records WHERE collection='attempts' AND project=?3 AND chat=?4
         AND json_extract(body,'$.run')=?1 AND json_type(body,'$.usage')='object'",
    )?;
    let mut rows = query.query(params![
        s(run, "id"),
        s(task, "id"),
        s(run, "project"),
        s(run, "chat")
    ])?;
    let (mut worker, mut all) = (Meter::default(), Meter::default());
    while let Some(row) = rows.next()? {
        let usage: Value = row.get(1)?;
        all.add(&usage);
        if row.get::<_, bool>(0)? {
            worker.add(&usage);
        }
    }
    if enabled("runTokens")
        && let Some(reason) = all.stop("Run", &settings["runTokens"], PER_RUN)
    {
        return Ok(Some(reason));
    }
    Ok(if enabled("workerTokens") {
        worker.stop("Worker", &settings["workerTokens"], PER_WORKER)
    } else {
        None
    })
}

#[derive(Default)]
struct Meter {
    total: i64,
    fresh: i64,
}

impl Meter {
    fn add(&mut self, usage: &Value) {
        let total = n(usage, "total_tokens").max(0);
        let output = n(usage, "output_tokens").clamp(0, total);
        let input = usage["input_tokens"]
            .as_i64()
            .unwrap_or(total - output)
            .clamp(0, total - output);
        // Reject inconsistent cache data instead of erasing reported output.
        let cached = usage["cached_input_tokens"]
            .as_i64()
            .filter(|v| (0..=input).contains(v))
            .unwrap_or(0);
        self.total = self.total.saturating_add(total);
        self.fresh = self.fresh.saturating_add(total - cached);
    }
    fn stop(&self, scope: &str, setting: &Value, default: i64) -> Option<String> {
        let (used, limit, basis) = match setting.as_i64() {
            Some(0) => return None,
            Some(limit) => (self.total, limit, "total tokens including cached input"),
            None if self.fresh >= default => {
                (self.fresh, default, "uncached input and output tokens")
            }
            None => (
                self.total,
                default * 4,
                "total tokens including cached input",
            ),
        };
        (used>=limit).then(||format!("{scope} token budget reached ({used} of {limit} {basis}). Check Activity for retained work. Adjust Tokens per {} in Settings → Workers and context → Swarm and editing limits before retrying.",scope.to_lowercase()))
    }
}

impl Harness {
    pub(super) fn monitored_turn(&self, j: &Job, turn: &Turn, policy: codex::Watch) -> Result<Value> {
        codex::monitored(
            turn,
            |event| {
                let metered = matches!(event, Progress::Usage(_));
                self.progress(j, event)?;
                if metered {
                    // Save the counters in the preceding transaction even if this
                    // callback stops the native process.
                    self.write(|tx| {
                        let task = j.check(tx)?;
                        let settings = tx.get("settings", "global")?;
                        if let Some(reason) = hold(tx, &settings, &task, &j.run)? {
                            anyhow::bail!("{reason}");
                        }
                        if let Some(limit) = crate::background::limits::daily(
                            tx,
                            &settings,
                            &j.project,
                            &j.run,
                            now(),
                        )? {
                            anyhow::bail!(
                                "{}. Work retained. Review usage before retrying.",
                                limit.reason
                            );
                        }
                        Ok(())
                    })?;
                }
                Ok(())
            },
            None,
            policy,
            j.restricted_login(),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lightweight_media_gets_setup_checks_without_reserving_a_render_slot() {
        let mut job = Job {
            project: json!({}),
            task: json!({"role":"implementer","resolvedMode":"standard"}),
            run: json!({"mode":"swarm"}),
            attempt: json!({}),
            settings: json!({}),
        };
        for path in ["icon.png", "voice.wav"] {
            job.task["paths"] = json!([path]);
            assert!(!render(&job.task));
            let policy = watch(&job);
            assert!(policy.media);
            assert_eq!(policy.outputs, vec![path]);
        }
        job.task["paths"] = json!(["code.rs"]);
        assert!(!watch(&job).media);
        job.task = json!({"role":"reviewer","paths":["clip.wav"]});
        assert!(!watch(&job).media && watch(&job).outputs.is_empty());
    }
    #[test]
    fn unattended_watch_respects_manual_bounds_including_solo_work() {
        let mut job = Job {
            project: json!({}),
            task: json!({"role":"assistant"}),
            run: json!({"mode":"solo"}),
            attempt: json!({}),
            settings: json!({}),
        };
        let chat = watch(&job);
        assert_eq!((chat.cpu, chat.minutes), (0, 0));
        job.run["origin"] = json!("proactive");
        let overnight = watch(&job);
        assert_eq!((overnight.cpu, overnight.minutes), (35, 90));
        job.settings = json!({"workerCpu":25,"workerMinutes":17});
        let bounded = watch(&job);
        assert_eq!((bounded.cpu, bounded.minutes), (25, 17));
        job.run = json!({"mode":"solo","background":true,"side":{}});
        let side = watch(&job);
        assert_eq!((side.cpu, side.minutes), (25, 5));
    }
    #[test]
    fn render_slots_cover_stills_and_frame_sequences_without_blocking_light_work() {
        let task = |paths: &[&str], objective: &str| json!({"role":"implementer","paths":paths,"objective":objective});
        assert!(render(&task(
            &["poster.PNG", "make.py"],
            "Render a still in Blender."
        )));
        assert!(render(&task(
            &["Frames/01.png", "frames/02.png"],
            "Create a sequence"
        )));
        assert!(!render(&task(&["icon1.png", "icon2.png"], "Create icons")));
        assert!(!render(&task(&["tips.md"], "Document Blender commands")));
        let mut retained = task(&["poster.png"], "Blender render");
        retained["retryCollection"] = json!({"files":["poster.png"]});
        assert!(!render(&retained));
    }
    #[test]
    fn unattended_auto_preserves_a_total_guard_and_counts_output_once() {
        let mut meter = Meter::default();
        meter.add(&json!({"total_tokens":326748,"input_tokens":309865,"output_tokens":16883,"cached_input_tokens":270190,"reasoning_output_tokens":4988}));
        assert_eq!((meter.total, meter.fresh), (326748, 56558));
        assert!(meter.stop("Worker", &Value::Null, PER_WORKER).is_none());
        assert!(meter.stop("Worker", &json!(300000), PER_WORKER).is_some());
        meter.add(&json!({"total_tokens":873252,"cached_input_tokens":873252}));
        assert!(
            meter
                .stop("Worker", &Value::Null, PER_WORKER)
                .unwrap()
                .contains("1200000 total")
        );
        assert!(meter.stop("Run", &Value::Null, PER_RUN).is_none());
        assert!(meter.stop("Worker", &json!(0), PER_WORKER).is_none());
        meter.add(&json!({"total_tokens":2400000,"cached_input_tokens":2400000}));
        assert!(
            meter
                .stop("Run", &Value::Null, PER_RUN)
                .unwrap()
                .contains("3600000 total")
        );
        let mut conservative = Meter::default();
        conservative.add(
            &json!({"total_tokens":300000,"cached_input_tokens":300000,"output_tokens":15400}),
        );
        assert_eq!(conservative.fresh, 300000);
        assert!(
            conservative
                .stop("Worker", &Value::Null, PER_WORKER)
                .unwrap()
                .contains("uncached")
        );
    }

    #[test]
    fn metered_workers_include_live_and_failed_attempts_without_double_counting() -> Result<()> {
        let d = tempfile::tempdir()?;
        let h = Harness::open(d.path())?;
        h.write(|tx|{
            let r=json!({"project":"p","chat":"c","id":"r","mode":"swarm"});
            let t=json!({"id":"sound","role":"implementer","paths":["clip.wav"]});
            for (id,task,status,tokens) in [("a","sound","failed",120),("b","sound","working",40),("c","model","working",50)]{
                tx.put("attempts",&json!({"id":id,"project":"p","chat":"c","task":task,"run":"r","status":status,"at":now(),"usage":{"total_tokens":tokens,"cached_input_tokens":25}}))?;
            }
            assert!(hold(tx,&json!({"workerTokens":160}),&t,&r)?.unwrap().starts_with("Worker"));
            assert!(hold(tx,&json!({"runTokens":210}),&t,&r)?.unwrap().starts_with("Run"));
            assert!(hold(tx,&json!({"workerTokens":161,"runTokens":211}),&t,&r)?.is_none());
            // Configuring one scope must never enable an implicit cap at the other.
            tx.put("attempts",&json!({"id":"big","project":"p","chat":"c","task":"sound","run":"r","status":"working","at":now(),"usage":{"total_tokens":5000000}}))?;
            for selection in [json!({}),json!({"workerTokens":6000000}),json!({"runTokens":6000000}),json!({"runTokens":0,"workerTokens":0})] {
                assert!(hold(tx,&selection,&t,&r)?.is_none());
            }
            assert!(!render(&t));
            assert!(render(&json!({"role":"implementer","paths":["Scene.BLEND"]})));
            // A one-worker overnight objective can route to a read-only turn.
            // It still needs unattended limits even without a swarm or an edit.
            let assistant = json!({"id":"sound","role":"assistant"});
            let mut single = r.clone();
            single["mode"] = json!("auto");
            assert!(hold(tx,&json!({}),&assistant,&single)?.is_none());
            for (key, value) in [("origin",json!("proactive")),("background",json!(true))] {
                let mut automated=single.clone();
                automated[key]=value;
                assert!(hold(tx,&json!({}),&assistant,&automated)?.is_some());
                assert!(hold(tx,&json!({"workerTokens":0,"runTokens":0}),&assistant,&automated)?.is_none());
            }
            Ok(())
        })
    }
}
