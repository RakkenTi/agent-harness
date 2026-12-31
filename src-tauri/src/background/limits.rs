use super::host::Sample;
use crate::{plan, store::*};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const DAY: i64 = 86_400_000;
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Lane {
    reserve: u8,
    daily_tokens: u64,
    temporary_reserve: u8,
    until: i64,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Limits {
    mode: String,
    assigned: Lane,
    proactive: Lane,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            mode: "unrestricted".into(),
            assigned: Lane::default(),
            proactive: Lane::default(),
        }
    }
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Environment {
    pub profile: String,
    pub custom_workers: usize,
    cpu: u8,
    gpu: u8,
    memory_mib: u64,
    pub foreground: Vec<String>,
    pub alternate: String,
    pub awake: Vec<String>,
    pub alerts: Vec<String>,
    pub quiet: bool,
    pub start: i64,
    pub end: i64,
    pub suppress_fullscreen: bool,
}
impl Default for Environment {
    fn default() -> Self {
        Self {
            profile: "maximum".into(),
            custom_workers: 4,
            cpu: 85,
            gpu: 90,
            memory_mib: 1536,
            foreground: vec![],
            alternate: "background".into(),
            awake: vec![
                "assigned".into(),
                "proactive".into(),
                "media".into(),
                "release".into(),
            ],
            alerts: vec!["milestone".into(), "blocked".into(), "ready".into()],
            quiet: false,
            start: 1320,
            end: 480,
            suppress_fullscreen: true,
        }
    }
}
impl Environment {
    pub(crate) fn load(settings: &Value) -> Self {
        serde_json::from_value(settings["environment"].clone()).unwrap_or_default()
    }
    pub(super) fn name<'a>(&'a self, sample: &Sample) -> &'a str {
        if self
            .foreground
            .iter()
            .any(|v| v.eq_ignore_ascii_case(&sample.foreground))
        {
            &self.alternate
        } else {
            &self.profile
        }
    }
    pub(crate) fn gpu_busy(&self, sample: &Sample) -> bool {
        let threshold = match self.name(sample) {
            "custom" => self.gpu,
            "balanced" => 85,
            "background" => 70,
            _ => 96,
        };
        sample.gpu.is_some_and(|v| v >= threshold as f32)
    }
    pub(crate) fn constrained(&self, sample: &Sample) -> bool {
        self.name(sample) == "maximum" && sample.cpu.is_some_and(|v| v >= 92.)
    }
    pub(crate) fn slots(&self, sample: &Sample, hard: usize) -> usize {
        if sample.exhausted().is_some() {
            return 0;
        }
        let cap = hard.clamp(1, 32);
        let (mut slots, cpu, gpu, mb) = match self.name(sample) {
            "balanced" => (cap.div_ceil(2), 80., 85., 1536),
            "background" => (1, 65., 70., 2048),
            "custom" => (
                cap.min(self.custom_workers),
                self.cpu as f32,
                self.gpu as f32,
                self.memory_mib,
            ),
            _ => (cap, 92., 96., 768),
        };
        if sample.cpu.is_some_and(|v| v >= cpu) {
            return usize::from(self.constrained(sample));
        }
        if sample.cpu.is_some_and(|v| v > cpu * 0.8) {
            slots = slots.div_ceil(2);
        }
        if let Some(bytes) = sample.available {
            let mib = bytes / 1_048_576;
            if mib < mb {
                return 0;
            }
            slots = slots.min(1 + ((mib - mb) / 512) as usize)
        }
        if sample.gpu.is_some_and(|v| v >= gpu) {
            slots = slots.min(1);
        }
        slots
    }
    pub(crate) fn muted(&self, sample: &Sample) -> bool {
        if self.suppress_fullscreen && sample.suppressed {
            return true;
        }
        self.quiet
            && if self.start < self.end {
                (self.start..self.end).contains(&sample.minute)
            } else {
                sample.minute >= self.start || sample.minute < self.end
            }
    }
}
pub(crate) fn validate(key: &str, value: &Value, global: bool) -> Result<bool> {
    if key == "usagePlan" {
        if value.is_null() && !global {
            return Ok(true);
        }
        let limits: Limits = serde_json::from_value(value.clone())?;
        ensure!(
            matches!(limits.mode.as_str(), "adaptive" | "custom" | "unrestricted"),
            "Choose an available usage policy."
        );
        for rule in [limits.assigned, limits.proactive] {
            ensure!(
                rule.daily_tokens <= 1_000_000_000_000
                    && rule.reserve <= 100
                    && rule.temporary_reserve <= 100
                    && (0..=now() + DAY * 366).contains(&rule.until),
                "Choose valid token, reserve and expiry limits."
            );
        }
        return Ok(true);
    }
    if key == "environment" && global {
        let e: Environment = serde_json::from_value(value.clone())?;
        let profile = |p: &str| matches!(p, "maximum" | "balanced" | "background" | "custom");
        ensure!(
            profile(&e.profile)
                && profile(&e.alternate)
                && (1..=32).contains(&e.custom_workers)
                && (20..=100).contains(&e.cpu)
                && (20..=100).contains(&e.gpu)
                && (768..=1_048_576).contains(&e.memory_mib),
            "Check the resource thresholds."
        );
        ensure!(
            e.foreground.len() <= 30
                && e.foreground.iter().all(|p| p.len() <= 180
                    && p.to_lowercase().ends_with(".exe")
                    && !p.contains(['\\', '/', ':', '*', '?'])
                    && !p.chars().any(char::is_control)),
            "Enter application names ending in .exe without paths."
        );
        ensure!(
            e.awake
                .iter()
                .all(|k| matches!(k.as_str(), "assigned" | "proactive" | "media" | "release"))
                && e.alerts
                    .iter()
                    .all(|k| matches!(k.as_str(), "milestone" | "blocked" | "ready" | "decision" | "limit" | "routes"))
                && (0..1440).contains(&e.start)
                && (0..1440).contains(&e.end),
            "Choose supported workloads, alert types and times."
        );
        return Ok(true);
    }
    Ok(false)
}

#[derive(Debug, PartialEq)]
pub(crate) struct Hold {
    pub reason: String,
    pub until: i64,
    pub subscription: bool,
    pub reset: Option<i64>,
}
impl Hold {
    fn new(reason: &str, until: i64) -> Self {
        Self {
            reason: reason.into(),
            subscription: false,
            reset: None,
            until,
        }
    }
}
fn reset(window: &Value) -> i64 {
    let at = n(window, "resets_at");
    if at < 100_000_000_000 {
        at.saturating_mul(1000)
    } else {
        at
    }
}
fn wait_window(plan: &Limits, bg: bool, limits: &Value, stamp: i64) -> Option<Hold> {
    let lane = if bg { &plan.proactive } else { &plan.assigned };
    let mut hold = None;
    for k in ["primary", "secondary"] {
        let w = &limits[k];
        let Some(used) = w["used_percent"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.)
        else {
            continue;
        };
        let until = reset(w);
        if until <= stamp && !(until == 0 && used >= 100.) {
            continue;
        }
        let prolonged = plan.mode != "unrestricted" && lane.until > stamp;
        let reserve = if prolonged {
            lane.temporary_reserve as f64
        } else if plan.mode == "custom" {
            lane.reserve as f64
        } else if plan.mode == "adaptive" {
            // Preserve more headroom early in a provider window. A reported
            // reset is required, and its duration is never inferred from billing.
            let minutes = n(w, "window_minutes");
            let fraction = if minutes > 0 {
                ((until - stamp) as f64 / (minutes as f64 * 60000.)).clamp(0., 1.)
            } else {
                1.
            };
            (lane.reserve as f64).max(fraction * if bg { 30. } else { 5. })
        } else {
            0.
        };
        if used + reserve >= 100. {
            let recheck = if prolonged {
                until.min(lane.until)
            } else if plan.mode == "adaptive" && used < 100. {
                until.min(stamp + 60_000)
            } else {
                until
            };
            let why = if used >= 100. {
                "Reported usage limit reached"
            } else {
                "Preserving the configured usage reserve"
            };
            if hold.as_ref().is_none_or(|h: &Hold| h.until < recheck) {
                hold = Some(Hold {
                    subscription: true,
                    reset: (used >= 100. && until > stamp).then_some(until),
                    ..Hold::new(why, recheck)
                });
            }
        }
    }
    hold
}
pub(crate) fn proactive(r: &Value) -> bool {
    r["origin"] == "proactive"
}
pub(crate) fn native_worker(t: &Value, r: &Value) -> bool {
    !matches!(plan::role(t), "verification" | "coordinator")
        && !(plan::role(t) == "implementer"
            && (r["writerChange"].is_string() || r["reverse"].is_array()))
}
fn measured(tx: &Tx, scope: &str, auto: bool, stamp: i64) -> Result<(u64, i64)> {
    let mut q=tx.0.prepare_cached("SELECT coalesce(sum(json_extract(body,'$.usage.total_tokens')),0),coalesce(min(coalesce(json_extract(body,'$.ended'),json_extract(body,'$.at'))),0) FROM records
        WHERE collection='attempts' AND (?1='global' OR project=?1) AND coalesce(json_extract(body,'$.proactive'),0)=?2 AND coalesce(json_extract(body,'$.ended'),json_extract(body,'$.at'))>?3 AND json_type(body,'$.usage.total_tokens')='integer'")?;
    Ok(
        q.query_row(rusqlite::params![scope, auto, stamp - DAY], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?,
    )
}
pub(crate) fn usage(
    tx: &Tx,
    g: &Value,
    p: &Value,
    task: &Value,
    r: &Value,
    stamp: i64,
) -> Result<Option<Hold>> {
    if !native_worker(task, r) {
        return Ok(None);
    }
    let auto = proactive(r);
    for key in [
        "account",
        if task["resolvedMode"] == "persistent" {
            "persistent"
        } else {
            "standard"
        },
    ] {
        if let Some(wait) = tx.find("capacity", key)?.filter(|v| n(v, "until") > stamp) {
            return Ok(Some(Hold {
                subscription: yes(&wait, "subscription"),
                reset: wait["reset"].as_i64(),
                ..Hold::new(s(&wait, "reason"), n(&wait, "until"))
            }));
        }
    }
    let sample = tx.find("capacity", "windows")?.unwrap_or_default();
    // A narrower project preference must never lift the account reserve.
    // Both lanes use the same provider windows and the later hold wins.
    if let Some(held) = [g, p]
        .into_iter()
        .map(|scope| {
            serde_json::from_value::<Limits>(scope["usagePlan"].clone()).unwrap_or_default()
        })
        .filter_map(|rule| wait_window(&rule, auto, &sample["limits"], stamp))
        .max_by_key(|h| h.until)
    {
        return Ok(Some(held));
    }
    daily(tx, g, p, r, stamp)
}
pub(crate) fn daily(tx: &Tx, g: &Value, p: &Value, r: &Value, stamp: i64) -> Result<Option<Hold>> {
    let auto = proactive(r);
    // A project cap cannot exceed a chosen aggregate allowance.
    for (scope, plan) in [("global", g), (s(p, "id"), p)] {
        let Ok(plan) = serde_json::from_value::<Limits>(plan["usagePlan"].clone()) else {
            continue;
        };
        if plan.mode == "unrestricted" {
            continue;
        }
        let lane = if auto {
            &plan.proactive
        } else {
            &plan.assigned
        };
        if lane.daily_tokens == 0 {
            continue;
        }
        let (spent, first) = measured(tx, scope, auto, stamp)?;
        if spent >= lane.daily_tokens {
            return Ok(Some(Hold::new(
                "Measured rolling 24-hour token allowance reached",
                first + DAY,
            )));
        }
    }
    Ok(None)
}
pub(crate) fn observe(tx: &Tx, attempt: &Value) -> Result<()> {
    if !attempt["limits"].is_object() {
        return Ok(());
    }
    // Workers report independently. A late final receipt can contain just
    // one window, or a lower sample for the same reset. Neither may release
    // another worker's hold before the provider's reset.
    let stamp = now();
    let previous = tx.find("capacity", "windows")?.unwrap_or_default();
    let mut limits = previous["limits"].clone();
    let mut changed = false;
    for key in ["primary", "secondary"] {
        let fresh = &attempt["limits"][key];
        let Some(percent) = fresh["used_percent"].as_f64().filter(|p| *p >= 0.) else {
            continue;
        };
        let old = &limits[key];
        let prior = reset(old);
        let next = reset(fresh);
        if prior > stamp
            && (next < prior
                || next == prior && old["used_percent"].as_f64().is_some_and(|v| v >= percent))
        {
            continue;
        }
        if next > 0 && next <= stamp {
            continue;
        }
        if old != fresh {
            limits[key] = fresh.clone();
            changed = true;
        }
    }
    if changed {
        tx.put(
            "capacity",
            &json!({"id":"windows","at":stamp,"limits":limits}),
        )?;
    }
    Ok(())
}
pub(crate) fn exhausted(
    tx: &Tx,
    task: &mut Value,
    r: &Value,
    message: &str,
    stamp: i64,
) -> Result<Option<Hold>> {
    let lower = message.to_lowercase();
    // An unscoped credit error does not identify a subscription or
    // a refillable pool. Keep it on manual review.
    if lower.contains("credits exhausted") || lower.contains("insufficient_quota") {
        return Ok(None);
    }
    let capacity = [
        "usage limit",
        "rate limit",
        "quota exceeded",
        "too many requests",
        "rate_limit_exceeded",
    ]
    .iter()
    .any(|part| lower.contains(part));
    let mode = if task["resolvedMode"] == "persistent" {
        "persistent"
    } else {
        "standard"
    };
    let specific = lower.contains(mode)
        && [
            "capacity",
            "temporarily unavailable",
            "quota",
            "rate limit",
            "usage limit",
        ]
        .iter()
        .any(|v| lower.contains(v));
    if (!specific && !capacity) || !native_worker(task, r) {
        return Ok(None);
    }
    let latest = tx.find("capacity", "windows")?.unwrap_or_default();
    let known = wait_window(&Limits::default(), proactive(r), &latest["limits"], stamp);
    let lane = if specific && known.is_none() {
        mode
    } else {
        "account"
    };
    let failures = n(task, "quotaWaits") + 1;
    let known_reset = known.as_ref().and_then(|h| h.reset);
    let retry = if let Some(known) = known {
        known
    } else {
        if failures > 3 {
            return Ok(None);
        }
        let reason = match lane {
            "persistent" => {
                "Persistent Astra capacity unavailable. Keeping this mode and retrying with backoff."
            }
            "standard" => {
                "Standard Astra capacity unavailable. Keeping this mode and retrying with backoff."
            }
            _ => "Provider capacity unavailable. Waiting for verified allowance.",
        };
        Hold::new(reason, stamp + 60_000 * 5i64.pow(failures as u32))
    };
    let subscription = capacity || known_reset.is_some();
    if subscription {
        crate::scheduler::allowance::native(tx, task, known_reset, stamp)?;
    }
    task["quotaWaits"] = json!(failures);
    tx.put(
        "capacity",
        &json!({"id":lane,"until":retry.until,"reason":retry.reason,"at":stamp,"subscription":subscription,"reset":known_reset}),
    )?;
    plan::checkpoint(tx, r)?;
    Ok(Some(retry))
}
pub(crate) fn summary(tx: &Tx, project: &str) -> Result<Value> {
    let at = now();
    let stats = |scope: &str| -> Result<Value> {
        Ok(
            json!({"assigned":measured(tx,scope,false,at)?.0,"proactive":measured(tx,scope,true,at)?.0}),
        )
    };
    let throughput:i64=tx.0.query_row("SELECT count(*) FROM records WHERE collection='attempts' AND json_extract(body,'$.status')='completed' AND json_extract(body,'$.ended')>?",[at-3_600_000],|v|v.get(0))?;
    Ok(
        json!({"provider":tx.find("capacity","windows")?,"cooldown":tx.find("capacity","account")?,"persistent":tx.find("capacity","persistent")?,"standard":tx.find("capacity","standard")?,"global":stats("global")?,"project":stats(project)?,"throughput":throughput}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_use_reported_percent_and_real_resets_and_independent_lanes() {
        let at = 1_830_000_000_000i64;
        let sample =
            json!({"primary":{"used_percent":82,"window_minutes":300,"resets_at":at/1000+18000}});
        let mut rule = Limits::default();
        assert!(wait_window(&rule, true, &sample, at).is_none());
        rule.mode = "adaptive".into();
        assert!(wait_window(&rule, true, &sample, at).is_some());
        assert!(wait_window(&rule, false, &sample, at).is_none());
        assert!(wait_window(&rule, true, &sample, at + 17_000_000).is_none());
        rule.mode = "custom".into();
        rule.assigned.temporary_reserve = 20;
        rule.assigned.until = at + 60000;
        assert_eq!(
            wait_window(&rule, false, &sample, at).unwrap().until,
            at + 60000
        );
        assert!(wait_window(&rule, false, &sample, at + 60000).is_none());
        assert!(wait_window(&rule, true, &json!({}), at).is_none());
        assert!(
            wait_window(
                &rule,
                false,
                &json!({"primary":{"used_percent":100,"resets_at":at/1000+1}}),
                at + 1000
            )
            .is_none()
        );
    }
    #[test]
    fn profile_switch_exhaustion_and_quiet_hours() {
        let mut e = Environment::default();
        let mut sample = Sample {
            cpu: Some(20.),
            minute: 10,
            ..Sample::default()
        };
        assert_eq!(e.slots(&sample, 8), 8);
        sample.cpu = Some(100.);
        assert_eq!(e.slots(&sample, 8), 1);
        sample.free = Some(1024);
        assert_eq!(e.slots(&sample, 8), 0);
        sample.free = None;
        e.profile = "background".into();
        assert_eq!(e.slots(&sample, 8), 0);
        sample.cpu = Some(20.);
        e.profile = "balanced".into();
        assert_eq!(e.slots(&sample, 8), 4);
        e.foreground.push("capture.exe".into());
        sample.foreground = "capture.exe".into();
        assert_eq!(e.slots(&sample, 8), 1);
        sample.available = Some(300 * 1_048_576);
        assert_eq!(e.slots(&sample, 8), 0);
        assert!(!e.muted(&sample));
        e.quiet = true;
        assert!(e.muted(&sample));
        sample.minute = 600;
        assert!(!e.muted(&sample));
        sample.suppressed = true;
        assert!(e.muted(&sample));
    }
}
