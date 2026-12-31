//! Desktop-only placement advice. Nothing in this sample is sent to the Hub.
//! A user may choose to publish a smaller reservation limit or a busy status.
use super::*;
use crate::{background::limits::Environment, scheduler::Headroom};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Advertisement {
    status: String,
    capabilities: Vec<String>,
    capacity: Option<u8>,
    write_protocol: Option<u8>,
}

pub(super) fn inspect(
    root: &Path,
    a: &Account,
    device: String,
    update: Option<Advertisement>,
    client: &impl Client,
) -> Result<Value> {
    ensure!(device == a.id, "Pairing changed. Reopen the Hub.");
    // Opening a panel must never silently resume a paused machine, remove a
    // negotiated capability, or overwrite a limit selected before restart.
    let req = match update {
        None => Request::Refresh { device },
        Some(changes) => Request::Sync {
            status: changes.status,
            write_protocol: changes.write_protocol,
            capabilities: changes.capabilities,
            capacity: changes.capacity,
        },
    };
    act(root, a, req, client)
}

fn availability(
    headroom: &Headroom,
    settings: &Value,
    active: usize,
    measuring: bool,
    now: i64,
) -> Value {
    let sample = &headroom.sample;
    let env = Environment::load(settings);
    let hard = settings["workers"].as_u64().unwrap_or(1).clamp(1, 32) as usize;
    let fresh = sample.at > 0 && (0..=15_000).contains(&now.saturating_sub(sample.at));
    let capacity = if measuring {
        Some(0)
    } else if fresh {
        Some(headroom.slots(&env, hard))
    } else {
        None
    };
    let available = capacity.map(|c| c.saturating_sub(active));
    let reason = if measuring {
        Some("Local performance capture in progress")
    } else if !fresh {
        Some("Waiting for a current scheduler sample")
    } else if available == Some(0) {
        Some(
            sample
                .pressure()
                .unwrap_or("No local worker slot available"),
        )
    } else {
        None
    };
    // Never expose the foreground application, CPU counters, current task
    // data, project names, settings or files to the placement control.
    json!({"slots":capacity,"available":available,"active":active,"reason":reason,
        "renderHold":fresh.then_some(headroom.render_wait() || env.gpu_busy(sample))})
}

pub(super) fn sample(h: &crate::Harness) -> Result<Value> {
    let headroom = h.headroom();
    h.write(|tx|{
        let settings=tx.get("settings","global")?;
        let (active,measuring) = tx.0.query_row(
            "SELECT (SELECT count(*) FROM records WHERE collection='tasks'
                AND json_extract(body,'$.status') IN ('working','pausing','stopping','redirecting')),
            EXISTS(SELECT 1 FROM records WHERE collection='captures'
                AND json_extract(body,'$.status') IN ('running','stopping')
                AND json_extract(body,'$.request.performance')=1)",
            [],|row|Ok((row.get::<_,usize>(0)?,row.get::<_,bool>(1)?))
        )?;
        Ok(availability(&headroom,&settings,active,measuring,crate::store::now()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::host::Sample;
    #[test]
    fn headroom_respects_active_workers_holds_stale_samples_and_privacy() {
        let settings = json!({"workers":4,"unrelated":"hidden"});
        let mut state = Headroom::default();
        let mut sample = Sample {
            at: 10_000,
            cpu: Some(8.),
            foreground: "private.exe".into(),
            ..Sample::default()
        };
        let env = Environment::load(&settings);
        state.observe(&sample, &env, 4);
        let result = availability(&state, &settings, 1, false, 10_500);
        assert_eq!(result["available"], 3);
        assert!(!result.to_string().contains("private") && !result.to_string().contains("hidden"));
        assert_eq!(
            availability(&state, &settings, 5, false, 10_500)["available"],
            0
        );
        assert!(availability(&state, &settings, 0, false, 30_000)["available"].is_null());
        assert!(availability(&state, &settings, 0, false, 8_000)["available"].is_null());
        assert_eq!(
            availability(&state, &settings, 0, true, 33_000)["available"],
            0
        );
        sample.available = Some(32 * 1024 * 1024);
        state.observe(&sample, &env, 4);
        let low = availability(&state, &settings, 0, false, 10_500);
        assert_eq!(low["available"], 0);
        assert_eq!(low["renderHold"], true);
    }
}
