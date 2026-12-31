//! Real SQLite scheduling and admission with a closed model budget. Never
//! launch a worker or change the host clock, power settings or user profile.
use super::*;
use std::time::{Duration, Instant};

const HOUR: i64 = 3_600_000;
const WINDOWS: i64 = 8;

fn exercise(wall_clock: bool) -> Result<()> {
    let (dir, mut h, project) = setup()?;
    apply(&h, &project, &configure(), true)?;
    let start = now();
    let elapsed = Instant::now();
    h.write(|tx| {
        tx.put(
            "capacity",
            &json!({
                "id":"account", "until":start + 24 * HOUR,
                "reason":"Offline scheduler exercise"
            }),
        )
    })?;
    for i in 0..WINDOWS {
        let mut spec = serde_json::to_value(window_request(1, 1)?)?;
        spec["schedule"]["afterHours"] = json!(i);
        spec["paths"] = json!([format!("src/probe-{i}.txt")]);
        apply(&h, &project, &serde_json::from_value(spec)?, true)?;
    }
    let last = h.write(|tx| {
        Ok(tx
            .list("goals")?
            .iter()
            .map(|g| n(g, "nextAt"))
            .max()
            .unwrap())
    })? + HOUR;
    let mut at = now();
    let mut reopened = false;
    let mut previous = None;
    let mut ticks = 0;
    loop {
        if !reopened && at >= start + 4 * HOUR {
            h.shutdown()?;
            drop(h);
            h = Harness::open(&dir.path().join("profile"))?;
            h.write(|tx| {
                let mut settings = tx.get("settings", "global")?;
                assert!(yes(&settings, "pauseProactive"));
                assert_eq!(goals::dispatch(tx, at)?, 0);
                assert!(!crate::scheduler::test_admission(tx)?);
                settings["pauseProactive"] = json!(false);
                tx.put("settings", &settings)?;
                pause(tx, false)
            })?;
            reopened = true;
        }
        let (started, expired, missed) = h.write(|tx| {
            assert!(goals::dispatch(tx, at)? <= 1);
            assert_eq!(goals::dispatch(tx, at)?, 0);
            assert!(!crate::scheduler::test_admission(tx)?);
            assert!(tx.list("attempts")?.is_empty());
            assert!(tx.list("effects")?.is_empty());
            assert_eq!(
                tx.0.query_row("SELECT count(*) FROM leases", [], |r| r.get::<_, i64>(0))?,
                0
            );
            assert!(n(&tx.get("capacity", "account")?, "until") > at);
            let rows = tx.list("goals")?;
            let runs = tx.list("runs")?;
            let mut expired = 0;
            let mut missed = 0;
            for g in &rows {
                if g["status"] == "paused" {
                    assert_eq!(g["started"], 0);
                    missed += 1;
                } else if g["status"] == "assigned" {
                    let run = tx.get("runs", s(g, "run"))?;
                    assert_eq!(g["started"], 1);
                    assert_eq!(run["goal"], g["id"]);
                    assert_eq!(run["windowUntil"], g["windowUntil"]);
                    if n(g, "windowUntil") <= at {
                        assert!(yes(g, "windowExpired"));
                        assert_eq!(run["status"], "paused");
                        expired += 1;
                    } else {
                        assert_eq!(run["status"], "queued");
                    }
                } else {
                    assert_eq!(g["status"], "pending");
                }
            }
            assert!(runs.len() <= expired + 1);
            assert_eq!(
                runs.len(),
                rows.iter().filter(|g| g["status"] == "assigned").count()
            );
            Ok((runs.len(), expired, missed))
        })?;
        ticks += 1;
        let counts = (started, expired, missed);
        if previous != Some(counts) || ticks % 15 == 0 || at >= last {
            eprintln!(
                "elapsed_ms={} tick={ticks} started={started} expired={expired} missed={missed} reopened={reopened} attempts=0",
                at - start
            );
            previous = Some(counts);
        }
        if at >= last {
            assert!(reopened);
            assert_eq!(started, expired);
            assert_eq!(expired + missed, WINDOWS as usize);
            if !wall_clock {
                assert_eq!(missed, 0);
            }
            h.write(|tx| {
                let check: String = tx.0.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
                assert_eq!(check, "ok");
                Ok(())
            })?;
            return h.shutdown();
        }
        if wall_clock {
            anyhow::ensure!(
                elapsed.elapsed() < Duration::from_secs(10 * 3600),
                "Check the host clock."
            );
            thread::sleep(Duration::from_millis((last - at).min(60_000) as u64));
            at = now();
        } else {
            at = (at + HOUR / 2).min(last);
        }
    }
}

#[test]
fn scheduled_windows_preserve_capacity_and_pause_independently() -> Result<()> {
    exercise(false)
}

#[test]
#[ignore = "Eight hours elapsed, with no provider or network access"]
fn overnight_scheduled_windows_on_wall_clock() -> Result<()> {
    exercise(true)
}
