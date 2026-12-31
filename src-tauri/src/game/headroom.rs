//! Frame timings are meaningful only with sustained headroom. Require two
//! independent samples before launch and one after the separate timed process.
use crate::background::host::{Monitor, Sample};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Window {
    previous: Option<Sample>,
    observations: u32,
    last_busy: Option<Sample>,
}
impl Window {
    fn observe(&mut self, sample: Sample) -> Option<Value> {
        self.observations += 1;
        if sample.interference().is_some() {
            self.previous = None;
            self.last_busy = Some(sample);
            return None;
        }
        self.previous.replace(sample.clone()).map(|first|json!({
            "observations":self.observations,"lastBusy":self.last_busy,"first":first,"before":sample
        }))
    }
}

pub(super) fn wait(root: &Path, poll: &dyn Fn() -> Result<()>) -> Result<Value> {
    let mut window = Window::default();
    let mut probe = Monitor::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(55) {
        for _ in 0..3 {
            poll()?;
            thread::sleep(Duration::from_millis(225));
        }
        let sample = probe.read(root, false);
        if let Some(load) = window.observe(sample) {
            return Ok(load);
        }
    }
    let reason = window
        .last_busy
        .as_ref()
        .and_then(Sample::interference)
        .unwrap_or("Insufficient stable performance samples");
    Ok(
        json!({"deferred":true,"reason":reason,"observations":window.observations,"lastBusy":window.last_busy}),
    )
}

pub(super) fn validate(load: &Value) -> Result<()> {
    for label in ["first", "before", "after"] {
        let sample: Sample = serde_json::from_value(load[label].clone())
            .map_err(|_| anyhow::anyhow!("Missing {label} benchmark counters."))?;
        if let Some(reason) = sample.interference() {
            anyhow::bail!("{reason}. Wait for other loads to finish.");
        }
    }
    ensure!(
        load["first"]["at"].as_i64() < load["before"]["at"].as_i64()
            && load["before"]["at"].as_i64() < load["after"]["at"].as_i64(),
        "The benchmark sample order is invalid."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn good(at: i64) -> Sample {
        Sample {
            cpu: Some(49.),
            gpu: Some(10.),
            available: Some(4 << 30),
            memory: Some(16 << 30),
            at,
            ..Default::default()
        }
    }
    #[test]
    fn busy_or_missing_restarts_the_headroom_window() {
        let mut w = Window::default();
        assert!(w.observe(good(1)).is_none());
        assert!(
            w.observe(Sample {
                cpu: Some(90.),
                ..good(2)
            })
            .is_none()
        );
        assert!(w.observe(good(3)).is_none());
        assert!(w.observe(Sample::default()).is_none());
        assert!(w.observe(good(5)).is_none());
        let mut load = w.observe(good(6)).unwrap();
        assert_eq!(load["observations"], 6);
        assert_eq!(load["first"]["at"], 5);
        assert!(validate(&load).is_err());
        load["after"] = json!(good(7));
        validate(&load).unwrap();
        load["after"]["gpu"] = json!(95);
        assert!(validate(&load).is_err());
        load["after"] = json!(good(5));
        assert!(validate(&load).is_err());
    }
    #[test]
    fn a_busy_machine_keeps_other_evidence_but_cannot_pass_timing() {
        let mut row = json!({"status":"captured","request":{"minFps":60},"report":{
            "benchmark":{"deferred":true,"reason":"High competing CPU use"},
            "seats":[{"driver":"Windows","drawn":60,"metrics":{"assertions":{"checks":{"runtime":1},"failures":[]}}}],
            "artifacts":["log"]
        }});
        let check = super::super::checks::assess;
        assert!(check(&row, "runtime").is_ok());
        assert!(
            check(&row, "performance")
                .unwrap_err()
                .to_string()
                .contains("High competing CPU")
        );
        row["report"]["benchmark"] = Value::Null;
        let mut seat = row["report"]["seats"][0].clone();
        seat["performance"] = json!(true);
        seat["load"] = json!({"first":good(1),"before":good(2),"after":good(3)});
        seat["contended"] = json!(false);
        seat["metrics"]["timing"] = json!({"count":210,"p95Micros":7000});
        row["report"]["seats"].as_array_mut().unwrap().push(seat);
        assert!(check(&row, "performance").is_ok());
        row["report"]["seats"][1]["metrics"]["timing"]["p95Micros"] = json!(18000);
        assert!(check(&row, "performance").is_err());
        row["report"]["seats"][1]["metrics"]["timing"]["p95Micros"] = json!(7000);
        row["report"]["seats"][1]["load"]["before"]["cpu"] = Value::Null;
        assert!(check(&row, "performance").is_err());
    }
}
