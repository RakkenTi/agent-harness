use super::*;

/// One invocation, including any native renderer it launches. A job's CPU
/// percentage is a share of the whole machine, not a per-core percentage.
#[derive(Default)]
pub(crate) struct Watch {
    pub cpu: u32,
    pub minutes: u64,
    pub media: bool,
    pub outputs: Vec<String>,
    pub required_tools: Vec<(&'static str, inventory::Stamp)>,
}

// Sample only declared files in this checkout. Never enumerate a directory,
// follow redirects, open the content, or mistake a retained file for progress.
fn output_sizes(root: &Path, paths: &[String]) -> Vec<Option<u64>> {
    paths
        .iter()
        .take(64)
        .map(|path| {
            let file = crate::projects::within(root, path, true).ok()?;
            let meta = fs::symlink_metadata(file).ok()?;
            meta.is_file().then_some(meta.len())
        })
        .collect()
}

pub(crate) fn frame_path(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    let Some((stem, ext)) = path.rsplit_once('.') else {
        return false;
    };
    if !matches!(ext, "png" | "jpg" | "jpeg" | "webp") {
        return false;
    }
    let prefix = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    if prefix.len() == stem.len() {
        return false;
    }
    let prefix = prefix.trim_end_matches(['.', '-', '_', ' ']);
    prefix.ends_with("/frame")
        || prefix.ends_with("/frames/")
        || prefix == "frame"
        || prefix == "frames/"
}

// Count only explicitly assigned image sequences. Existence is not proof that
// a frame decodes or that a movie is finished. No directory scans or extra I/O.
fn frame_files(paths: &[String], sizes: &[Option<u64>]) -> Option<(usize, usize)> {
    if paths.len() != sizes.len() || paths.len() >= 64 {
        return None;
    }
    let mut files = std::collections::HashSet::new();
    let mut present = 0;
    for (path, size) in paths.iter().zip(sizes) {
        if frame_path(path)
            && files.insert(path.to_ascii_lowercase())
            && size.is_some_and(|bytes| bytes > 0)
        {
            present += 1;
        }
    }
    (files.len() > 1).then_some((present, files.len()))
}

#[derive(Default)]
struct Activity {
    previous: Option<(u32, i64, u64)>,
    advanced: Option<Duration>,
    sizes: Vec<Option<u64>>,
    largest: Vec<u64>,
    last_growth: Option<Duration>,
}

impl Activity {
    fn growth(&mut self, elapsed: Duration, sizes: Vec<Option<u64>>) -> bool {
        // An unreadable sample, temporary rename or repeated truncate/write
        // cycle must not make a retained file appear to grow again.
        let mut changed = false;
        if self.largest.is_empty() {
            self.largest = sizes.iter().map(|v| v.unwrap_or(0)).collect();
        }
        for (size, peak) in sizes.iter().zip(&mut self.largest) {
            if let Some(bytes) = size
                && *bytes > *peak
            {
                *peak = *bytes;
                changed = true;
            }
        }
        if changed {
            self.last_growth = Some(elapsed);
            self.advanced = Some(elapsed);
        }
        self.sizes = sizes;
        changed
    }
    fn observe(&mut self, elapsed: Duration, sample: Option<(u32, i64, u64)>) -> bool {
        let previous = self.previous;
        self.previous = sample;
        if let (Some((_, cpu, bytes)), Some((live, now, written))) = (previous, sample)
            && live > 1
            && (now.saturating_sub(cpu) >= 10_000_000 || written.saturating_sub(bytes) >= 64 * 1024)
        {
            // CPU use alone can be a loop. Allow a single quiet grace period,
            // then require actual new writes or a fresh CLI event.
            if written.saturating_sub(bytes) >= 65536 || self.advanced.is_none() {
                self.advanced = Some(elapsed);
            }
            return true;
        }
        false
    }
    fn check(&self, elapsed: Duration, silent: Duration, minutes: u64) -> Result<()> {
        ensure!(
            minutes == 0 || elapsed < Duration::from_secs(minutes * 60),
            "Worker time budget reached ({minutes} minutes). Inspect retained files before resuming."
        );
        ensure!(
            silent < Duration::from_secs(900)
                || self
                    .advanced
                    .is_some_and(|last| elapsed.saturating_sub(last) < Duration::from_secs(900)),
            "Codex stopped reporting for 15 minutes without measurable render progress. Inspect the retained files before retrying."
        );
        Ok(())
    }
}

pub(super) fn delta(total: &Value, prior: &Value, resumed: bool) -> Value {
    if !total.is_object() || (resumed && !prior.is_object()) {
        return Value::Null;
    }
    let mut result = json!({});
    for k in [
        "input_tokens",
        "output_tokens",
        "cached_input_tokens",
        "reasoning_output_tokens",
        "total_tokens",
    ] {
        if let Some(v) = total[k].as_i64() {
            if resumed && !prior[k].is_i64() {
                continue;
            }
            let old = n(prior, k);
            if old >= 0 && v >= old {
                result[k] = json!(v - old);
            }
        }
    }
    result
}

pub(super) struct Monitor {
    pub policy: Watch,
    start: Instant,
    next: Duration,
    activity: Activity,
    last_usage: Value,
    last_limits: Value,
    last_note: Duration,
    gpu: Option<crate::background::host::Engines>,
    vram: Option<crate::background::host::Engines>,
    path: Option<PathBuf>,
    size: u64,
}
impl Monitor {
    pub fn new(policy: Watch) -> Self {
        Self {
            start: Instant::now(),
            next: Duration::ZERO,
            activity: Activity::default(),
            last_usage: Value::Null,
            last_limits: Value::Null,
            last_note: Duration::ZERO,
            gpu: policy
                .media
                .then(|| crate::background::host::Engines::job(false))
                .flatten(),
            vram: policy
                .media
                .then(|| crate::background::host::Engines::job(true))
                .flatten(),
            path: None,
            size: 0,
            policy,
        }
    }
    fn usage(&mut self, tid: &str, turn: &Turn, prior: &Value) -> Option<Value> {
        if uuid::Uuid::parse_str(tid).is_err() {
            return None;
        }
        if self.path.is_none() {
            self.path =
                home().and_then(|p| transcript(&p.join("sessions"), &format!("-{tid}.jsonl"), 3));
        }
        let file = fs::File::open(self.path.as_ref()?).ok()?;
        let size = file.metadata().ok()?.len();
        if size == self.size {
            return None;
        }
        self.size = size;
        let record = receipt::read(BufReader::new(file), tid, Some(&turn.cwd));
        if !usage::matches_turn(&record, prior, turn.mode.selector().ok()?, turn.writable) {
            return None;
        }
        self.sample(&record, prior, turn.resume.is_some())
    }
    fn sample(&mut self, record: &Value, prior: &Value, resumed: bool) -> Option<Value> {
        let mut usage = delta(&record["cumulative"], &prior["cumulative"], resumed);
        let mut sample = json!({});
        // The total can stay fixed while a cache breakdown, compaction or
        // context receipt arrives. Keep the high water mark across a reset.
        let reset = usage::regressed(&usage, &self.last_usage)
            || (resumed && usage::regressed(&record["cumulative"], &prior["cumulative"]))
            || record["usageStatus"] == "reset";
        if let Some(count) = usage["total_tokens"].as_i64()
            && count > 0
            && count >= n(&self.last_usage, "total_tokens")
        {
            for key in ["context", "window", "compactions", "usageStatus"] {
                if !record[key].is_null() {
                    usage[key] = record[key].clone();
                }
            }
            if reset || self.last_usage["usageStatus"] == "reset" {
                usage["usageStatus"] = json!("reset");
            }
            if usage != self.last_usage {
                self.last_usage = usage.clone();
                sample = usage;
            }
        } else if reset && self.last_usage["usageStatus"] != "reset" {
            self.last_usage["usageStatus"] = json!("reset");
            sample["usageStatus"] = json!("reset");
        }
        // Capacity windows may arrive independently of token receipts.
        // Publish them before another worker is admitted to the same lane.
        if record["limits"].is_object() && record["limits"] != self.last_limits {
            self.last_limits = record["limits"].clone();
            sample["limits"] = self.last_limits.clone();
        }
        (sample != json!({})).then_some(sample)
    }
    pub fn poll(
        &mut self,
        p: &Managed,
        tid: &str,
        turn: &Turn,
        prior: &Value,
        last: Instant,
        report: &mut impl FnMut(Progress) -> Result<()>,
    ) -> Result<()> {
        let elapsed = self.start.elapsed();
        if elapsed >= self.next {
            self.next = elapsed + Duration::from_secs(10);
            let sample = p.child.workload().ok();
            let previous = self.activity.previous;
            let activity = self.activity.observe(elapsed, sample);
            let growing = self.policy.media
                && turn.writable
                && !self.policy.outputs.is_empty()
                && self
                    .activity
                    .growth(elapsed, output_sizes(&turn.cwd, &self.policy.outputs));
            let advanced = activity || growing;
            let writing = sample
                .zip(previous)
                .is_some_and(|((_, _, bytes), (_, _, before))| {
                    bytes.saturating_sub(before) >= 65536
                });
            if let Some((processes, cpu, written)) = sample
                && (self.policy.media || elapsed.as_secs() % 30 < 10)
            {
                let (peak, ids) = p.child.usage_detail();
                let gpu = self.gpu.as_ref().and_then(|g| g.for_job(Some(&ids), false));
                let vram = self.vram.as_ref().and_then(|g| g.for_job(Some(&ids), true));
                let signal = if growing {
                    "Assigned output grew"
                } else if advanced && writing {
                    "File writes"
                } else if advanced {
                    "CPU activity only"
                } else {
                    "Sampling"
                };
                let frames = frame_files(&self.policy.outputs, &self.activity.sizes);
                report(Progress::Load(
                    json!({"observed":now(),"processes":processes,"cpuMs":cpu/10_000,"written":written,"peakBytes":peak,"gpu":gpu,"vram":vram,"progress":signal,
                        "frame":frames.map(|v|v.0),"frames":frames.map(|v|v.1),
                        "lastOutputGrowthMs":self.activity.last_growth.map(|v|v.as_millis() as u64)}),
                ))?;
            }
            if self.policy.media
                && advanced
                && last.elapsed() >= Duration::from_secs(60)
                && elapsed.saturating_sub(self.last_note) >= Duration::from_secs(60)
            {
                self.last_note = elapsed;
                report(Progress::Activity(
                    "Media job active".into(),
                    format!(
                        "{}. {} min elapsed. No duplicate render scheduled.",
                        if growing {
                            "An assigned media output grew"
                        } else if writing {
                            "Worker file writes advanced. Assigned output growth is unconfirmed"
                        } else {
                            "CPU activity only. No confirmed output progress"
                        },
                        elapsed.as_secs() / 60
                    ),
                ))?;
            }
            if let Some(usage) = self.usage(tid, turn, prior) {
                report(Progress::Usage(usage))?;
            }
        }
        self.activity
            .check(elapsed, last.elapsed(), self.policy.minutes)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_breakdowns_and_context_refresh_without_new_tokens() {
        let mut monitor = Monitor::new(Watch::default());
        let mut record = json!({"cumulative":{"total_tokens":25},"context":14});
        let prior = Value::Null;
        assert_eq!(
            monitor.sample(&record, &prior, false).unwrap()["total_tokens"],
            25
        );
        assert!(monitor.sample(&record, &prior, false).is_none());
        record["cumulative"]["cached_input_tokens"] = json!(6);
        assert_eq!(
            monitor.sample(&record, &prior, false).unwrap()["cached_input_tokens"],
            6
        );
        record["context"] = json!(12);
        assert_eq!(
            monitor.sample(&record, &prior, false).unwrap()["context"],
            12
        );
        record["cumulative"]["total_tokens"] = json!(20);
        assert_eq!(
            monitor.sample(&record, &prior, false).unwrap(),
            json!({"usageStatus":"reset"})
        );
        assert!(monitor.sample(&record, &prior, false).is_none());
        record["limits"] = json!({"primary":{"used_percent":83}});
        assert_eq!(
            monitor.sample(&record, &prior, false).unwrap(),
            json!({"limits":record["limits"]})
        );
        record["cumulative"]["total_tokens"] = json!(35);
        assert_eq!(
            monitor.sample(&record, &prior, false).unwrap()["usageStatus"],
            "reset"
        );
    }
    #[test]
    fn frame_counter_uses_nonempty_declared_sequence_files_only() {
        let paths = [
            "frame_001.png",
            "frames/002.jpg",
            "poster3.png",
            "frame_001.png",
            "frame-04.png",
            "frame_2.mp4",
        ]
        .map(String::from);
        let sizes = [Some(4), None, Some(12), Some(4), Some(0), Some(99)];
        assert_eq!(frame_files(&paths, &sizes), Some((1, 3)));
        assert_eq!(frame_files(&paths, &[]), None);
        assert_eq!(frame_files(&paths[..1], &sizes[..1]), None);
        assert_eq!(
            frame_files(&vec!["frame_001.png".into(); 64], &[Some(1); 64]),
            None
        );
    }
    #[test]
    fn lost_samples_and_rewritten_bytes_do_not_extend_silence() {
        let d = Duration::from_secs;
        let mut activity = Activity::default();
        assert!(!activity.growth(d(0), vec![Some(100), None]));
        assert!(!activity.growth(d(300), vec![None, None]));
        assert!(!activity.growth(d(600), vec![Some(10), None]));
        assert!(!activity.growth(d(890), vec![Some(100), None]));
        assert!(activity.check(d(901), d(901), 90).is_err());
        assert!(activity.growth(d(910), vec![Some(110), Some(1)]));
        assert!(!activity.growth(d(920), vec![Some(110), Some(1)]));
        assert!(activity.check(d(930), d(930), 90).is_ok());
        assert_eq!(activity.last_growth, Some(d(910)));
    }

    #[test]
    fn quiet_media_only_counts_new_owned_output_growth() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("job");
        fs::create_dir(&root)?;
        let paths = vec!["take.wav".into(), "../unowned.wav".into()];
        fs::write(root.join("take.wav"), "old")?;
        fs::write(tmp.path().join("unowned.wav"), "outside")?;
        assert_eq!(output_sizes(&root, &paths), vec![Some(3), None]);
        let mut a = Activity::default();
        let d = Duration::from_secs;
        assert!(!a.growth(d(0), output_sizes(&root, &paths)));
        fs::write(tmp.path().join("unowned.wav"), "outside change")?;
        assert!(!a.growth(d(800), output_sizes(&root, &paths)));
        fs::write(root.join("take.wav"), "tiny but growing")?;
        assert!(a.growth(d(890), output_sizes(&root, &paths)));
        assert!(a.check(d(1000), d(1000), 90).is_ok());
        assert!(!a.growth(d(1700), output_sizes(&root, &paths)));
        assert!(a.check(d(1790), d(1790), 90).is_err());
        assert!(a.check(d(5400), d(0), 90).is_err());
        Ok(())
    }
    #[test]
    fn render_progress_delays_silence_only_while_work_advances() {
        let d = Duration::from_secs;
        let mut a = Activity::default();
        assert!(!a.observe(d(0), Some((3, 0, 0))));
        assert!(a.observe(d(890), Some((3, 20_000_000, 0))));
        assert!(a.check(d(1000), d(1000), 90).is_ok());
        assert!(a.observe(d(1600), Some((3, 20_000_000, 100_000))));
        assert!(!a.observe(d(2490), Some((3, 20_000_000, 100_000))));
        assert!(a.check(d(2500), d(2500), 90).is_err());
        assert!(a.check(d(5400), d(0), 90).is_err());
        assert!(!a.observe(d(5401), Some((1, 99_000_000, 900_000))));
    }
    #[test]
    fn resumed_usage_subtracts_the_previous_turn_and_retains_cache_counts() {
        let total = json!({"total_tokens":600,"cached_input_tokens":510});
        assert_eq!(
            delta(
                &total,
                &json!({"total_tokens":490,"cached_input_tokens":460}),
                true
            ),
            json!({"total_tokens":110,"cached_input_tokens":50})
        );
        assert!(delta(&total, &Value::Null, true).is_null());
        assert_eq!(
            delta(&total, &json!({"total_tokens":490}), true),
            json!({"total_tokens":110})
        );
    }
    #[test]
    fn private_cpu_limit_and_counters_work_without_a_model() -> Result<()> {
        let mut cmd = process::hidden(
            PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32/sort.exe"),
        );
        let mut job = Managed::launch(&mut cmd)?;
        job.child.cpu_cap(35)?;
        assert!(job.child.workload()?.0 >= 1);
        job.feed(b"fixture\n".to_vec());
        assert!(job.child.wait()?.success());
        Ok(())
    }
}
