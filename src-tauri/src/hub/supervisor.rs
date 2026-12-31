//! One explicit, read-only attempt per locally confirmed Hub claim.
//! The caller obtains separate local consent, chooses the project and limits,
//! and uses the SAME stop flag for the child. Check immediately before launch
//! and each consequential step. Retain results privately until Review succeeds.
//! Never start, finish or perform Hub I/O under a workspace database lock.
use super::{
    Deadline, GATE, GRANTS, Native, Request, WINDOW, invalidate, key, lease_valid, process,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, TryLockError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
#[cfg(test)]
mod tests;

const LOST: &str =
    "The Hub assignment stopped. Keep results private and refresh the Hub before continuing.";
const BUSY: &str = "This Hub assignment is already supervised or needs a fresh working claim.";
const MAX: u64 = 9_007_199_254_740_991;
const PERIOD: Duration = Duration::from_secs(30);
const GAP: Duration = Duration::from_secs(4);

type Key = (PathBuf, String);
#[derive(Default)]
struct Registry {
    ready: HashMap<Key, Receipt>,
    active: HashMap<Key, Arc<Live>>,
}
static LOCAL: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);

struct Receipt {
    fence: u64,
    progress: u8,
    meter: u64,
    working: bool,
    write: bool,
}

/// Called only for validated native claim/progress replies under the Hub
/// gate, after releasing GRANTS. A snapshot or UI value cannot create one.
pub(super) fn confirmed(root: &Path, out: &Value) {
    let Some(work) = out["id"].as_str().filter(|id| key(id)) else {
        return;
    };
    let Ok(mut registry) = LOCAL.lock() else {
        return;
    };
    let k = (root.to_owned(), work.to_owned());
    // Renewals must never turn an already consumed grant into a launch ticket.
    if registry.active.contains_key(&k) {
        return;
    }
    registry.ready.remove(&k);
    let (Some(fence), Some(progress), Some(meter)) = (
        out["fence"].as_u64(),
        out["progress"].as_u64(),
        out["meter"].as_u64(),
    ) else {
        return;
    };
    if fence > 0
        && progress <= 100
        && meter <= MAX
        && matches!(out["status"].as_str(), Some("working" | "paused"))
    {
        registry.ready.insert(
            k,
            Receipt {
                fence,
                progress: progress as u8,
                meter,
                working: out["status"] == "working",
                write: out["access"] == "write",
            },
        );
    }
}

/// Check under GATE before a manual Claim or Progress, returning early on
/// conflict. The supervised path uses process() directly under the same gate.
pub(crate) fn in_use(root: &Path, work: &str) -> bool {
    LOCAL.lock().map_or(true, |registry| {
        registry
            .active
            .contains_key(&(root.to_owned(), work.to_owned()))
    })
}

/// For process polling callbacks. Never takes the network gate or opens a DB.
pub(crate) fn check_running(work: &str, fence: u64, root: &Path) -> Result<()> {
    let live = LOCAL
        .lock()
        .ok()
        .context(LOST)?
        .active
        .get(&(root.to_owned(), work.to_owned()))
        .filter(|entry| entry.receipt.fence == fence)
        .cloned()
        .context(LOST)?;
    live.check()
}

pub(crate) fn status(root: &Path) -> Value {
    let Ok(registry) = LOCAL.lock() else {
        return json!([]);
    };
    let mut items=registry.active.iter().filter(|((path,_),_)|path==root)
        .map(|((_,work),live)|json!({"work":work,"fence":live.receipt.fence,"stopping":live.stop.load(Ordering::Acquire)}))
        .collect::<Vec<_>>();
    items.sort_by(|a, b| a["work"].as_str().cmp(&b["work"].as_str()));
    Value::Array(items)
}

/// Local cancellation never waits for a transport or a database operation.
pub(crate) fn cancel(root: &Path, work: &str, fence: u64) -> Result<()> {
    let registry = LOCAL.lock().ok().context(LOST)?;
    let live = registry
        .active
        .get(&(root.to_owned(), work.to_owned()))
        .context(LOST)?;
    ensure!(
        live.receipt.fence == fence && !live.sealed.load(Ordering::Acquire),
        LOST
    );
    live.stop.store(true, Ordering::Release);
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Review,
    Failed,
    Stopped,
}

struct Live {
    key: Key,
    receipt: Receipt,
    tokens: AtomicU64,
    stop: Arc<AtomicBool>,
    lost: AtomicBool,
    sealed: AtomicBool,
    closed: AtomicBool,
    tick: Mutex<Deadline>,
}
impl Live {
    fn check(&self) -> Result<()> {
        if !self.valid(false) {
            self.lose();
        }
        ensure!(
            !self.lost.load(Ordering::Acquire)
                && !self.stop.load(Ordering::Acquire)
                && !self.sealed.load(Ordering::Acquire),
            LOST
        );
        Ok(())
    }
    fn lose(&self) {
        self.lost.store(true, Ordering::Release);
        self.stop.store(true, Ordering::Release);
        self.revoke();
    }
    fn revoke(&self) {
        if let Ok(mut grants) = GRANTS.lock()
            && grants
                .get(&self.key)
                .is_some_and(|(f, _)| *f == self.receipt.fence)
        {
            grants.remove(&self.key);
        }
    }
    // Deadline uses the larger of monotonic and wall-clock elapsed time.
    // Only the independent monitor advances this heartbeat. A suspended
    // reporter or worker cannot grant itself extra time on wake-up.
    fn fresh(&self, pulse: bool) -> bool {
        let Ok(mut last) = self.tick.lock() else {
            return false;
        };
        if last.remaining() < WINDOW - GAP {
            return false;
        }
        if pulse {
            *last = Deadline::start();
        }
        true
    }
    fn valid(&self, pulse: bool) -> bool {
        !self.lost.load(Ordering::Acquire)
            && !self.closed.load(Ordering::Acquire)
            && self.fresh(pulse)
            && (lease_valid(&self.key.0, &self.key.1, self.receipt.fence)
                || self.sealed.load(Ordering::Acquire))
    }

    fn message(&self, outcome: Option<Outcome>) -> Request {
        let (status, summary) = match outcome {
            None => ("working", "Read-only local assignment in progress."),
            Some(Outcome::Review) => ("review", "Read-only work finished. Local review required."),
            Some(Outcome::Failed) => ("failed", "Read-only local assignment failed."),
            Some(Outcome::Stopped) => ("stopped", "Read-only local assignment stopped."),
        };
        let summary = if self.receipt.write {
            match outcome {
                None => "Isolated project edit and local verification in progress.",
                Some(Outcome::Review) => "Verified local edit committed. Review before any transfer.",
                Some(Outcome::Failed) => "Edit stopped after a failed check. Inspect local work before retrying.",
                Some(Outcome::Stopped) => "Edit cancelled. Check retained local work.",
            }
        } else { summary };
        Request::Progress {
            work: self.key.1.clone(),
            fence: self.receipt.fence,
            status: status.into(),
            summary: summary.into(),
            progress: self.receipt.progress,
            tokens: self.receipt.meter + self.tokens.load(Ordering::Acquire),
        }
    }
    fn send(
        &self,
        terminal: Option<Outcome>,
        post: &impl Fn(&Path, Request) -> Result<()>,
    ) -> Result<Option<Outcome>> {
        let waiting = Instant::now();
        let _gate = loop {
            ensure!(
                self.valid(false) && waiting.elapsed() < Duration::from_secs(4),
                LOST
            );
            match GATE.try_lock() {
                Ok(gate) => break gate,
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(25)),
                Err(TryLockError::Poisoned(_)) => anyhow::bail!(LOST),
            }
        };
        // The terminal response consumes the grant in hub::report. Retain
        // its original deadline and check it after the blocking call too.
        let until = GRANTS
            .lock()
            .ok()
            .context(LOST)?
            .get(&self.key)
            .copied()
            .filter(|(f, d)| *f == self.receipt.fence && !d.remaining().is_zero())
            .context(LOST)?
            .1;
        let outcome = {
            let _registry = LOCAL.lock().ok().context(LOST)?;
            ensure!(
                !self.closed.load(Ordering::Acquire) && !self.lost.load(Ordering::Acquire),
                LOST
            );
            if terminal.is_some() {
                self.sealed.store(true, Ordering::Release);
            }
            if self.stop.load(Ordering::Acquire) {
                if terminal.is_none() {
                    return Ok(None);
                }
                Some(Outcome::Stopped)
            } else {
                terminal
            }
        };
        post(&self.key.0, self.message(outcome))?;
        ensure!(self.valid(false) && !until.remaining().is_zero(), LOST);
        Ok(outcome)
    }
}

pub(crate) struct Assignment {
    live: Arc<Live>,
    finish: mpsc::Sender<Outcome>,
    reply: Mutex<mpsc::Receiver<Result<Outcome>>>,
    acknowledged: bool,
}

impl Assignment {
    pub(crate) fn check(&self) -> Result<()> {
        self.live.check()
    }
    /// Cumulative measured tokens of this local attempt only. The prior
    /// confirmed claim meter is added exactly once when building a report.
    pub(crate) fn tokens(&self, cumulative: u64) -> Result<()> {
        ensure!(
            cumulative <= MAX - self.live.receipt.meter
                && self
                    .live
                    .tokens
                    .fetch_update(Ordering::AcqRel, Ordering::Acquire, |prev| (cumulative
                        >= prev)
                        .then_some(cumulative))
                    .is_ok(),
            "Invalid cumulative assignment usage."
        );
        Ok(())
    }
    pub(crate) fn finish(mut self, outcome: Outcome) -> Result<()> {
        if matches!(outcome, Outcome::Stopped) {
            self.live.stop.store(true, Ordering::Release);
        }
        self.finish.send(outcome).ok().context(LOST)?;
        let sent = self
            .reply
            .get_mut()
            .ok()
            .context(LOST)?
            .recv_timeout(Duration::from_secs(60))
            .ok()
            .context(LOST)??;
        self.acknowledged = true;
        ensure!(
            sent == outcome
                && self.live.fresh(false)
                && !self.live.lost.load(Ordering::Acquire)
                && (sent != Outcome::Review || !self.live.stop.load(Ordering::Acquire)),
            LOST
        );
        Ok(())
    }
}
impl Drop for Assignment {
    fn drop(&mut self) {
        self.live.closed.store(true, Ordering::Release);
        if !self.acknowledged {
            self.live.lose();
        } else {
            self.live.revoke();
        }
        if let Ok(mut registry) = LOCAL.lock() {
            registry.active.remove(&self.live.key);
        }
        // Never join a transport thread here. Disconnecting the sender wakes
        // the reporter, and any already-issued renewal has lost its grant.
    }
}

pub(crate) fn start(
    root: &Path,
    work: &str,
    fence: u64,
    stop: Arc<AtomicBool>,
) -> Result<Assignment> {
    launch(root, work, fence, stop, PERIOD, |root, req| {
        // GATE is held by Live::send; calling run here would deadlock.
        if process(root, req, &Native).is_err() {
            invalidate(root);
            anyhow::bail!(LOST)
        }
        Ok(())
    })
}

fn launch(
    root: &Path,
    work: &str,
    fence: u64,
    stop: Arc<AtomicBool>,
    period: Duration,
    post: impl Fn(&Path, Request) -> Result<()> + Send + 'static,
) -> Result<Assignment> {
    ensure!(
        root.is_absolute() && key(work) && fence > 0 && !stop.load(Ordering::Acquire),
        BUSY
    );
    let key = (root.to_owned(), work.to_owned());
    let live = {
        let _gate = GATE
            .try_lock()
            .ok()
            .context("Hub busy. Refresh the assignment before starting.")?;
        let remaining = GRANTS
            .lock()
            .ok()
            .context(LOST)?
            .get(&key)
            .filter(|(f, _)| *f == fence)
            .map(|(_, d)| d.remaining())
            .context(LOST)?;
        ensure!(!remaining.is_zero(), LOST);
        let mut registry = LOCAL.lock().ok().context(LOST)?;
        ensure!(
            !registry.active.contains_key(&key)
                && registry
                    .ready
                    .get(&key)
                    .is_some_and(|receipt| receipt.fence == fence && receipt.working),
            BUSY
        );
        let live = Arc::new(Live {
            receipt: registry.ready.remove(&key).unwrap(),
            key: key.clone(),
            tokens: AtomicU64::new(0),
            stop,
            lost: AtomicBool::new(false),
            sealed: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            tick: Mutex::new(Deadline::start()),
        });
        registry.active.insert(key, live.clone());
        live
    };
    let (finish, commands) = mpsc::channel();
    let (ack, reply) = mpsc::channel();
    let job = Assignment {
        live: live.clone(),
        finish,
        reply: Mutex::new(reply),
        acknowledged: false,
    };
    let watch = live.clone();
    thread::Builder::new()
        .name("hub-watch".into())
        .spawn(move || {
            while !watch.closed.load(Ordering::Acquire) {
                if !watch.valid(true) {
                    if !watch.closed.load(Ordering::Acquire) {
                        watch.lose();
                    }
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        })?;
    // Local consent or scheduling can outlast remote ownership. Check the
    // exact fence and reservation before the caller can launch any worker.
    // The watchdog is already armed during this blocking round trip.
    let first = Instant::now() + period;
    live.send(None, &|root, mut request| {
        if let Request::Progress { summary, .. } = &mut request {
            *summary = if live.receipt.write {
                "Checking exclusive project reservation before local launch."
            } else {
                "Checking read-only assignment before local launch."
            }.into();
        }
        post(root, request)
    })?;
    thread::Builder::new()
        .name("hub-report".into())
        .spawn(move || {
            let mut due = first;
            loop {
                let outcome =
                    match commands.recv_timeout(due.saturating_duration_since(Instant::now())) {
                        Ok(outcome) => Some(outcome),
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    };
                due = Instant::now() + period;
                let result = live.send(outcome, &post);
                if result.is_err() {
                    live.lose();
                }
                match result {
                    Ok(None) => (),
                    Ok(Some(actual)) => {
                        let _ = ack.send(Ok(actual));
                        return;
                    }
                    Err(_) => {
                        let _ = ack.send(Err(anyhow::anyhow!(LOST)));
                        return;
                    }
                }
            }
        })?;
    if job.live.stop.load(Ordering::Acquire) {
        // A local cancellation can arrive while the initial check is in
        // flight. Release the confirmed assignment without launching work.
        job.finish(Outcome::Stopped)?;
        anyhow::bail!(LOST);
    }
    job.check()?;
    Ok(job)
}

#[cfg(windows)]
pub(crate) fn confirm_edit(root:&Path, work:&str, fence:u64) -> Result<()> {
    let live = LOCAL.lock().ok().context(LOST)?.active.get(&(root.to_owned(),work.to_owned()))
        .filter(|v|v.receipt.write && v.receipt.fence==fence).cloned().context(LOST)?;
    live.check()?;
    if live.send(None,&|root,request| process(root,request,&Native).map(|_|())).is_err() {
        live.lose();
        anyhow::bail!(LOST)
    }
    live.check()
}

#[cfg(all(windows, test))]
pub(crate) mod fixture {
    use super::*;
    pub(crate) fn grant_edit(root: &Path, work: &str, alias: &str) {
        let mut deadline = Deadline::start();
        deadline.write = true;
        deadline.scope = Some(super::super::Reservation::exclusive(alias).unwrap());
        GRANTS.lock().unwrap().insert((root.to_path_buf(), work.to_owned()), (3, deadline));
        confirmed(root, &json!({"id":work,"fence":3,"status":"working","meter":0,
            "access":"write","progress":0}));
    }
    pub(crate) fn grant(root: &Path, work: &str) {
        GRANTS.lock().unwrap().insert(
            (root.to_path_buf(), work.to_owned()),
            (3, Deadline::start()),
        );
        confirmed(
            root,
            &json!({"id":work,"fence":3,"status":"working","meter":0,"progress":0}),
        );
    }
    pub(crate) fn start(
        root: &Path,
        work: &str,
        fence: u64,
        stop: Arc<AtomicBool>,
        out: mpsc::Sender<String>,
    ) -> Result<Assignment> {
        launch(root, work, fence, stop, PERIOD, move |_, req| {
            let Request::Progress {
                status, summary, ..
            } = req
            else {
                anyhow::bail!("Expected status only")
            };
            assert!(!summary.contains("Local-only"));
            if status != "working" {
                out.send(status)?;
            }
            Ok(())
        })
    }
}
