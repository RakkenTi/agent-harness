pub(crate) mod goals;
pub(crate) mod host;
pub(crate) mod limits;
pub(crate) mod notifications;
pub(crate) mod startup;
use crate::{Harness, plan, store::*};
use anyhow::{Context, Result};
use host::Sample;
use limits::Environment;
use serde_json::{Value, json};
use std::{sync::atomic::Ordering, thread, time::Duration};

fn allowed_power(tx: &Tx, g: &Value, sample: &Sample) -> Result<bool> {
    if !yes(g, "keepAwake") || sample.ac != Some(true) {
        return Ok(false);
    }
    let e = Environment::load(g);
    let enabled = |id: &str| e.awake.iter().any(|v| v == id);
    let jobs = |kind: &str, state: &str| -> Result<bool> {
        Ok(tx.0.query_row("SELECT EXISTS(SELECT 1 FROM records WHERE collection=?1 AND json_extract(body,'$.status')=?2)",rusqlite::params![kind,state],|r|r.get(0))?)
    };
    if enabled("media") && jobs("captures", "running")? {
        return Ok(true);
    }
    if enabled("release") && (jobs("releases", "sending")? || jobs("releases", "staging")?) {
        return Ok(true);
    }
    let mut stmt=tx.0.prepare_cached("SELECT json_extract(body,'$.run') FROM records WHERE collection='tasks' AND json_extract(body,'$.status') IN ('working','verifying')")?;
    for v in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let run = tx.get("runs", &v?)?;
        if enabled(if limits::proactive(&run) {
            "proactive"
        } else {
            "assigned"
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}
pub(crate) fn pause(tx: &Tx, paused: bool) -> Result<()> {
    for mut r in tx
        .list("runs")?
        .into_iter()
        .filter(|r| limits::proactive(r) && crate::intent::active(s(r, "status")))
    {
        let mut updated = false;
        for mut t in plan::for_run(tx, &r)? {
            if yes(&t, "committing") {
                continue;
            }
            let state = match (paused, s(&t, "status")) {
                (true, "working" | "redirecting" | "verifying") => "pausing",
                (true, "queued") => "paused",
                (false, "paused") if yes(&t, "trayPaused") => "queued",
                (false, "pausing") if yes(&t, "trayPaused") => {
                    t["revision"] = json!(n(&t, "revision") + 1);
                    "redirecting"
                }
                _ => continue,
            };
            t["status"] = json!(state);
            t["trayPaused"] = json!(paused);
            t["reason"] = json!(if paused {
                "Proactive work paused."
            } else {
                "Proactive work resumed."
            });
            tx.put("tasks", &t)?;
            updated = true;
        }
        if updated {
            crate::scheduler::aggregate(tx, &mut r)?;
            plan::checkpoint(tx, &r)?;
        }
    }
    Ok(())
}
pub(crate) fn notify(tx: &Tx, r: &Value) -> Result<()> {
    let kind = match s(r, "status") {
        "blocked" => "blocked",
        "ready_to_test" => "ready",
        "paused" if notifications::routes_pending(tx, r)? => "routes",
        "completed" if r["commit"].is_string() || yes(r, "background") => "milestone",
        _ => return Ok(()),
    };
    let g = tx.get("settings", "global")?;
    let config = Environment::load(&g);
    if !yes(&g, "notify") || !config.alerts.iter().any(|v| v == kind) {
        return Ok(());
    }
    let key = hash(serde_json::to_vec(&json!([
        r["id"],
        r["revision"],
        kind,
        r["commit"]
    ]))?);
    if tx.find("notifications", &key)?.is_none() {
        tx.put("notifications",&json!({"id":key,"kind":kind,"project":r["project"],"chat":r["chat"],"branch":r["branch"],"run":r["id"],"revision":r["revision"],"at":now(),"status":"pending"}))?;
    }
    Ok(())
}
pub(crate) fn alerts(tx: &Tx, sample: &Sample) -> Result<Option<Value>> {
    let g = tx.get("settings", "global")?;
    let config = Environment::load(&g);
    let mut count = json!({"milestone":0,"blocked":0,"ready":0});
    if config.muted(sample) {
        return Ok(None);
    }
    let mut latest = 0;
    let mut notices = vec![];
    for mut row in tx
        .list("notifications")?
        .into_iter()
        .filter(|v| v["status"] == "pending")
    {
        let k = s(&row, "kind");
        if !yes(&g, "notify")
            || !config.alerts.iter().any(|v| v == k)
            || !notifications::current(tx, &row)?
        {
            row["status"] = json!("superseded");
            tx.put("notifications", &row)?;
            continue;
        }
        latest = latest.max(n(&row, "at"));
        count[k] = json!(n(&count, k) + 1);
        notices.push(row);
    }
    if notices.is_empty() {
        return crate::update::notification(tx, &g, sample.at);
    }
    if sample.at - latest < 4_000 {
        return Ok(None);
    }
    let identity = id();
    for mut item in notices {
        item["batch"] = json!(identity);
        item["status"] = json!("grouped");
        item["groupedAt"] = json!(sample.at);
        tx.put("notifications", &item)?;
    }
    Ok(Some(
        json!({"id":identity,"at":sample.at,"counts":count,"tray":g["tray"]}),
    ))
}
impl Harness {
    pub(crate) fn resources(&self) -> Sample {
        self.0
            .resources
            .lock()
            .map(|s| s.sample.clone())
            .unwrap_or_default()
    }
    pub(crate) fn headroom(&self) -> crate::scheduler::Headroom {
        self.0
            .resources
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }
    pub(crate) fn operating_status(&self, project: &str) -> Result<Value> {
        let headroom = self.headroom();
        let sample = &headroom.sample;
        self.write(|tx|{
            tx.get("projects",project)?;
            let g=tx.get("settings","global")?;
            let environment=Environment::load(&g);
            let hard=n(&g,"workers").clamp(1,32) as usize;
            let slots=headroom.slots(&environment,hard);
            let pressure=sample.pressure().or_else(|| {
                (slots<environment.slots(sample,hard)).then_some("Waiting for stable machine headroom before starting more workers.")
            });
            Ok(json!({"sample":sample,"usage":limits::summary(tx,project)?,"environment":environment,"profile":environment.name(sample),"slots":slots,"pressure":pressure,"alertsMuted":environment.muted(sample)}))
        })
    }
    pub(crate) fn sample_loop(&self, mut display: impl FnMut(Value)) {
        let mut monitor = host::Monitor::new();
        let mut power = host::Power::default();
        let mut error = String::new();
        while !self.0.stopping.load(Ordering::Acquire) {
            for _ in 0..10 {
                if self.0.stopping.load(Ordering::Acquire) {
                    return;
                }
                thread::sleep(Duration::from_millis(200));
            }
            let step = (|| -> Result<()> {
                let g = self.write(|tx| tx.get("settings", "global"))?;
                let environment = Environment::load(&g);
                let mut sample = monitor.read(self.profile(), !environment.foreground.is_empty());
                let active = self.write(|tx| allowed_power(tx, &g, &sample))?;
                if !cfg!(feature = "rehearsal") {
                    sample.power_error = !power.update(active);
                }
                sample.power_active = power.active;
                self
                    .0
                    .resources
                    .lock()
                    .ok()
                    .context("Resource monitor stopped.")?
                    .observe(&sample, &environment, n(&g, "workers").clamp(1, 32) as usize);
                if let Some(batch) = self.write(|tx| alerts(tx, &sample))? {
                    display(batch);
                }
                Ok(())
            })();
            if let Err(e) = step {
                power.update(false);
                if error != e.to_string() {
                    error = e.to_string();
                    let _ = self.write(|tx| tx.audit(&json!({}), "Resource monitor", &error));
                }
            } else {
                error.clear();
            }
        }
    }
}
#[cfg(test)]
mod tests;
