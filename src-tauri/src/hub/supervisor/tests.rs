use super::*;
use std::sync::mpsc::channel;

// Synthetic leases and a local capture transport. Do not touch the OS
// credential store, the network or a workspace.
static SERIAL: Mutex<()> = Mutex::new(());
const WAIT: Duration = Duration::from_secs(3);
struct Claim {
    root: PathBuf,
    work: String,
    stop: Arc<AtomicBool>,
}
impl Claim {
    fn new(age: Duration) -> Self {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let work = uuid::Uuid::new_v4().simple().to_string();
        let mut deadline = Deadline::start();
        deadline.wall -= age;
        GRANTS
            .lock()
            .unwrap()
            .insert((root.clone(), work.clone()), (7, deadline));
        confirmed(
            &root,
            &json!({"id":work,"fence":7,"status":"working","meter":24,"tokens":250,
            "progress":38,"detail":"never share","title":"remote text"}),
        );
        Self {
            root,
            work,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }
    fn launch(
        &self,
        post: impl Fn(&Path, Request) -> Result<()> + Send + 'static,
    ) -> Result<Assignment> {
        launch(&self.root, &self.work, 7, self.stop.clone(), PERIOD, post)
    }
    fn launch_until_renewal(
        &self,
        post: impl Fn(&Path, Request) -> Result<()> + Send + 'static,
    ) -> Result<Assignment> {
        let initial = AtomicBool::new(true);
        launch(
            &self.root,
            &self.work,
            7,
            self.stop.clone(),
            Duration::from_millis(50),
            move |root, req| {
                if initial.swap(false, Ordering::AcqRel) {
                    startup(req);
                    return Ok(());
                }
                post(root, req)
            },
        )
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        invalidate(&self.root);
    }
}
fn progress(req: Request) -> (String, u8, u64, String) {
    let Request::Progress {
        fence,
        status,
        progress,
        tokens,
        summary,
        ..
    } = req
    else {
        panic!("Unexpected Hub action")
    };
    assert_eq!(fence, 7);
    (status, progress, tokens, summary)
}

fn startup(req: Request) {
    let (state, percent, tokens, summary) = progress(req);
    assert_eq!((state.as_str(), percent, tokens), ("working", 38, 24));
    assert_eq!(
        summary,
        "Checking read-only assignment before local launch."
    );
}

#[test]
fn revocation_or_sleep_during_confirmation_blocks_launch() -> Result<()> {
    let _serial = SERIAL.lock().unwrap();
    for suspended in [false, true] {
        let c = Claim::new(Duration::from_secs(70));
        let work = c.work.clone();
        let (tx, rx) = channel();
        let result = c.launch(move |root, req| {
            tx.send(req).ok().context("Capture closed")?;
            if !suspended {
                anyhow::bail!("Synthetic revoked reservation");
            }
            let live = LOCAL.lock().unwrap().active[&(root.to_owned(), work.clone())].clone();
            live.tick.lock().unwrap().wall -= GAP + Duration::from_secs(1);
            Ok(())
        });
        assert!(result.is_err());
        startup(rx.recv_timeout(WAIT)?);
        assert!(rx.try_recv().is_err());
        assert!(c.stop.load(Ordering::Acquire));
        assert!(!in_use(&c.root, &c.work));
        assert!(!lease_valid(&c.root, &c.work, 7));
        assert!(c.launch(|_, _| panic!("Spent launch ticket")).is_err());
    }
    Ok(())
}

#[test]
fn local_stop_during_confirmation_releases_without_launch() -> Result<()> {
    let _serial = SERIAL.lock().unwrap();
    let c = Claim::new(Duration::ZERO);
    let work = c.work.clone();
    let (tx, rx) = channel();
    let result = c.launch(move |root, req| {
        if matches!(&req, Request::Progress {status, ..} if status == "working") {
            cancel(root, &work, 7)?;
        }
        tx.send(req).ok().context("Capture closed")?;
        Ok(())
    });
    assert!(result.is_err());
    startup(rx.recv_timeout(WAIT)?);
    assert_eq!(progress(rx.recv_timeout(WAIT)?).0, "stopped");
    assert!(rx.try_recv().is_err());
    assert!(!in_use(&c.root, &c.work));
    assert!(!lease_valid(&c.root, &c.work, 7));
    Ok(())
}

#[test]
fn one_attempt_per_claim_and_only_reported_usage_reaches_review() -> Result<()> {
    let _serial = SERIAL.lock().unwrap();
    let c = Claim::new(Duration::ZERO);
    let (tx, rx) = channel();
    let job = c.launch(move |_, req| tx.send(req).ok().context("Capture closed"))?;
    startup(rx.recv_timeout(WAIT)?);
    assert!(in_use(&c.root, &c.work));
    assert!(!in_use(&c.root.join("different"), &c.work));
    assert!(c.launch(|_, _| Ok(())).is_err());
    assert_eq!(
        status(&c.root),
        json!([{"work":c.work,"fence":7,"stopping":false}])
    );
    job.tokens(7)?;
    job.tokens(7)?;
    job.tokens(11)?;
    assert!(job.tokens(10).is_err());
    assert!(job.tokens(MAX).is_err());
    job.check()?;
    job.finish(Outcome::Review)?;
    let (state, percent, tokens, summary) = progress(rx.recv_timeout(WAIT)?);
    assert_eq!((state.as_str(), percent, tokens), ("review", 38, 35));
    assert_eq!(summary, "Read-only work finished. Local review required.");
    assert!(!c.stop.load(Ordering::Acquire));
    assert!(!in_use(&c.root, &c.work));
    assert!(!lease_valid(&c.root, &c.work, 7));
    assert!(c.launch(|_, _| Ok(())).is_err());
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn cancellation_is_local_fenced_and_cannot_release_output_as_review() -> Result<()> {
    let _serial = SERIAL.lock().unwrap();
    let c = Claim::new(Duration::ZERO);
    let (tx, rx) = channel();
    let job = c.launch(move |_, req| tx.send(req).ok().context("Capture closed"))?;
    startup(rx.recv_timeout(WAIT)?);
    assert!(cancel(&c.root, &c.work, 8).is_err());
    assert!(check_running(&c.work, 8, &c.root).is_err());
    assert!(check_running(&c.work, 7, &c.root.join("other")).is_err());
    check_running(&c.work, 7, &c.root)?;
    assert!(cancel(&c.root.join("other"), &c.work, 7).is_err());
    job.check()?;
    cancel(&c.root, &c.work, 7)?;
    assert!(check_running(&c.work, 7, &c.root).is_err());
    assert!(c.stop.load(Ordering::Acquire));
    assert!(job.check().is_err());
    assert_eq!(status(&c.root)[0]["stopping"], true);
    assert!(rx.try_recv().is_err());
    assert!(job.finish(Outcome::Review).is_err());
    assert_eq!(progress(rx.recv_timeout(WAIT)?).0, "stopped");
    assert!(!in_use(&c.root, &c.work));
    Ok(())
}

#[test]
fn failed_renewal_loses_the_grant_and_never_retries() -> Result<()> {
    let _serial = SERIAL.lock().unwrap();
    let c = Claim::new(PERIOD);
    let (tx, rx) = channel();
    let (release, hold) = channel();
    let job = c.launch_until_renewal(move |_, req| {
        tx.send(req).ok().context("Capture closed")?;
        hold.recv_timeout(WAIT)?;
        anyhow::bail!("Synthetic disconnect")
    })?;
    let (state, percent, tokens, _) = progress(rx.recv_timeout(WAIT)?);
    assert_eq!((state.as_str(), percent, tokens), ("working", 38, 24));
    release.send(())?;
    assert!(job.finish(Outcome::Review).is_err());
    assert!(c.stop.load(Ordering::Acquire));
    assert!(!lease_valid(&c.root, &c.work, 7));
    assert!(rx.try_recv().is_err());
    Ok(())
}

#[test]
fn independent_watchdog_stops_during_a_blocked_renewal() -> Result<()> {
    let _serial = SERIAL.lock().unwrap();
    let c = Claim::new(PERIOD);
    let (started, enter) = channel();
    let (release, hold) = channel();
    let job = c.launch_until_renewal(move |_, _| {
        started.send(())?;
        hold.recv_timeout(WAIT)?;
        Ok(())
    })?;
    enter.recv_timeout(WAIT)?;
    invalidate(&c.root);
    let until = Instant::now() + Duration::from_secs(2);
    while !c.stop.load(Ordering::Acquire) && Instant::now() < until {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(c.stop.load(Ordering::Acquire));
    assert!(job.check().is_err());
    // Drop must return before the transport is released.
    drop(job);
    release.send(())?;
    let _gate = GATE.lock().unwrap();
    assert!(!in_use(&c.root, &c.work));
    Ok(())
}

#[test]
fn no_start_from_snapshot_pause_or_wrong_fence_and_no_resume_after_suspend() -> Result<()> {
    let _serial = SERIAL.lock().unwrap();
    let c = Claim::new(Duration::ZERO);
    assert!(launch(&c.root, &c.work, 8, c.stop.clone(), PERIOD, |_, _| Ok(())).is_err());
    for reply in [
        json!({"id":c.work,"fence":7,"status":"paused","progress":1,"meter":0}),
        json!({"id":c.work,"fence":7,"status":"working","progress":1}),
    ] {
        confirmed(&c.root, &reply);
        assert!(c.launch(|_, _| Ok(())).is_err());
    }
    confirmed(
        &c.root,
        &json!({"id":c.work,"fence":7,"status":"working","progress":1,"meter":5}),
    );
    let job = c.launch(|_, _| Ok(()))?;
    job.live.tick.lock().unwrap().wall -= GAP + Duration::from_secs(1);
    assert!(job.check().is_err());
    assert!(c.stop.load(Ordering::Acquire));
    drop(job);
    assert!(!lease_valid(&c.root, &c.work, 7));
    Ok(())
}

#[test]
fn renewal_preserves_prior_progress_without_minting_a_second_ticket() -> Result<()> {
    let _serial = SERIAL.lock().unwrap();
    let c = Claim::new(PERIOD);
    let (tx, rx) = channel();
    let work = c.work.clone();
    let job = c.launch(move |root, req| {
        let data = progress(req);
        if data.0 == "working" {
            GRANTS
                .lock()
                .unwrap()
                .insert((root.into(), work.clone()), (7, Deadline::start()));
            confirmed(
                root,
                &json!({"id":work,"fence":7,"status":"working","progress":data.1,"meter":data.2}),
            );
        } else {
            GRANTS.lock().unwrap().remove(&(root.into(), work.clone()));
        }
        tx.send(data).ok().context("Capture closed")
    })?;
    let (state, pct, meter, _) = rx.recv_timeout(WAIT)?;
    assert_eq!((state.as_str(), pct, meter), ("working", 38, 24));
    job.tokens(6)?;
    job.finish(Outcome::Review)?;
    let (state, pct, meter, _) = rx.recv_timeout(WAIT)?;
    assert_eq!((state.as_str(), pct, meter), ("review", 38, 30));
    assert!(
        !LOCAL
            .lock()
            .unwrap()
            .ready
            .contains_key(&(c.root.clone(), c.work.clone()))
    );
    Ok(())
}

#[test]
fn explicit_failure_and_stop_are_terminal_without_completion() -> Result<()> {
    let _serial = SERIAL.lock().unwrap();
    for (outcome, expected) in [(Outcome::Failed, "failed"), (Outcome::Stopped, "stopped")] {
        let c = Claim::new(Duration::ZERO);
        let (tx, rx) = channel();
        let job = c.launch(move |_, req| tx.send(req).ok().context("Capture closed"))?;
        startup(rx.recv_timeout(WAIT)?);
        job.finish(outcome)?;
        assert_eq!(progress(rx.recv_timeout(WAIT)?).0, expected);
        assert!(!lease_valid(&c.root, &c.work, 7));
        assert_eq!(status(&c.root), json!([]));
    }
    Ok(())
}
