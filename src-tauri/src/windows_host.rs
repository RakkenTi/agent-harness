pub mod artifacts;
mod background;
pub mod broker;
pub mod codex;
mod commands;
pub mod context;
pub mod decisions;
pub mod board;
pub mod library;
mod knowledge;
mod strategy;
mod delivery;
pub mod execution;
mod external;
mod feed;
pub mod connector;
pub mod game;
mod history;
mod identity;
pub mod integration;
mod intent;
mod partials;
mod plan;
pub mod policy;
mod process;
pub mod projects;
mod roblox;
mod provision;
pub mod publication;
mod scheduler;
mod secrets;
mod settings;
pub mod storage;
mod store;
pub mod terminal;
#[cfg(any(test, feature = "rehearsal"))]
pub mod test_desktop;
pub mod update;
pub mod verification;
use anyhow::{Context, Result, ensure};
pub use intent::{Action, Options, Request};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};
use store::*;

#[derive(Clone)]
pub struct Harness(Arc<Core>);
struct Core {
    db: Mutex<Connection>,
    root: PathBuf,
    connector_locks: Mutex<std::collections::HashMap<String, Arc<Mutex<()>>>>,
    resources: Mutex<scheduler::Headroom>,
    render: Mutex<()>,
    maintenance: Arc<update::idle::Gate>,
    provision: Mutex<()>,
    transfers: Mutex<()>,
    allocations: Mutex<()>,
    terminals: terminal::Terminals,
    stopping: AtomicBool,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    completions: Mutex<Vec<scheduler::Pending>>,
    _owner: fs::File,
}
impl Harness {
    pub fn open(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        let root = root.canonicalize()?;
        let owner = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("supervisor.lock"))?;
        owner.try_lock().context(
            "Another supervisor owns this profile. Open the running window from the tray.",
        )?;
        #[cfg(not(test))]
        crate::extensions::startup(&root);
        let db = store::open(&root.join("workspace.sqlite"))?;
        let home = root.join("Personal");
        fs::create_dir_all(&home)?;
        let h = Self(Arc::new(Core {
            db: Mutex::new(db),
            root,
            resources: Default::default(),
            connector_locks: Default::default(),
            render: Mutex::default(),
            maintenance: Default::default(),
            provision: Mutex::default(),
            transfers: Mutex::default(),
            allocations: Mutex::default(),
            stopping: AtomicBool::new(false),
            threads: Mutex::new(vec![]),
            completions: Mutex::default(),
            terminals: Default::default(),
            _owner: owner,
        }));
        h.write(|tx|{
            if tx.list("projects")?.is_empty(){
                let (_held, folder_id) = projects::identity::identify(&home)?;
                tx.put("projects",&json!({"id":id(),"name":"Personal","root":home,"folderId":folder_id,"personal":true,"permission":1,"trusted":false,"at":now()}))?;
                tx.put("settings",&json!({"id":"global","workers":4,"threshold":0,"performance":"maximum","usage":"unrestricted","updates":"auto","resumeAssigned":true,"resumeProactive":false,"notify":true,"keepAwake":true}))?;
            }
            Ok(())
        })?;
        // A trial must not resume external writes before the updater accepts it.
        if std::env::args_os().any(|a| a == "--trial") {
            let db = h.db()?;
            ensure!(
                update::idle::persisted(&db)?.is_none(),
                "The update trial would need to recover pending work."
            );
        } else {
            h.recover_manual_reviews()?;
            h.recover_integrations()?;
        }
        h.recover()?;
        Ok(h)
    }
    fn db(&self) -> Result<MutexGuard<'_, Connection>> {
        self.0
            .db
            .lock()
            .map_err(|_| anyhow::anyhow!("Profile write failed. Restart to recover."))
    }
    pub(crate) fn write<T>(&self, f: impl FnOnce(&Tx) -> Result<T>) -> Result<T> {
        let mut db = self.db()?;
        ensure!(
            !self.0.maintenance.blocked(),
            "Maintenance is in progress. No changes were made."
        );
        let tx = Tx(db.transaction()?, self.profile());
        let output = f(&tx)?;
        tx.commit()?;
        Ok(output)
    }
    pub fn profile(&self) -> &Path {
        &self.0.root
    }
    pub fn snapshot(&self) -> Result<Value> {
        store::snapshot(&*self.db()?)
    }
    pub fn replay(&self, after: i64) -> Result<Value> {
        store::replay(&*self.db()?, after)
    }
    pub fn backup(&self, path: &Path) -> Result<()> {
        store::backup(&*self.db()?, path)
    }
    pub fn apply(&self, req: Request) -> Result<Value> {
        self.apply_checked(req, false)
    }
    fn prior_receipt(db: &Connection, id: &str, fingerprint: &str) -> Result<Option<Value>> {
        let prior: Option<(String, Value)> = db
            .query_row(
                "SELECT fingerprint,receipt FROM requests WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((bound, receipt)) = prior else {
            return Ok(None);
        };
        ensure!(
            bound == fingerprint,
            "Request ID is already bound to a different operation."
        );
        Ok(Some(receipt))
    }
    // An IPC retry may arrive after the original window lost its response.
    // Check before prompting, then check atomically in the write as well.
    pub(crate) fn recorded_request(&self, req: &Request) -> Result<Option<Value>> {
        let fingerprint = hash(serde_json::to_vec(req)?);
        Self::prior_receipt(&*self.db()?, &req.id, &fingerprint)
    }
    pub(crate) fn apply_checked(&self, req: Request, consent: bool) -> Result<Value> {
        self.apply_local(req, consent, None)
    }
    fn apply_local(&self, req: Request, consent: bool, lookup: Option<&connector::lookup::Answer>) -> Result<Value> {
        ensure!(
            !self.0.stopping.load(Ordering::SeqCst),
            "Harness is stopping. Your draft has been kept."
        );
        let fingerprint = hash(serde_json::to_vec(&req)?);
        let (receipt, applied) = self.write(|tx| {
            if let Some(receipt) = Self::prior_receipt(&tx.0, &req.id, &fingerprint)? {
                return Ok((receipt, false));
            }
            let receipt = intent::handle_local(tx, &req, self.profile(), consent, lookup)?;
            tx.0.execute(
                "INSERT INTO requests VALUES(?,?,?,?)",
                params![req.id, fingerprint, receipt, now()],
            )?;
            Ok((receipt, true))
        })?;
        if applied {
            if let Some(key) = receipt["reconcileIntegration"].as_str() {
                self.reconcile_claimed(key, &req.id)?;
            }
            match &req.action {
                Action::Configure { target, key, .. }
                    if matches!(key.as_str(), "denied" | "plugins" | "pluginPackages") => {
                    let scope = (target != "global").then_some(req.project.as_str());
                    if key == "denied" { self.recheck_terminals(scope) }
                    if let Some(project) = scope { roblox::disconnect(project) } else { roblox::shutdown() }
                }
                Action::Link { enabled: false, .. } => self.recheck_terminals(Some(&req.project)),
                _ => {}
            }
        }
        Ok(receipt)
    }
}
mod desktop;
mod panels;
mod plugins;
mod extensions;
mod side;
mod webview;
pub use desktop::run;

#[cfg(test)]
#[test]
fn terminal_restriction_receipt_precedes_another_prompt_even_after_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = Harness::open(dir.path())?;
    let project = h.snapshot()?["projects"][0]["id"].clone();
    let req: Request = serde_json::from_value(serde_json::json!({
        "id":"permission","project":project,"chat":"q","branch":"b","expected":0,
        "action":{"kind":"configure","target":"global","key":"denied","version":0,"value":["terminal"]}
    }))?;
    assert!(h.recorded_request(&req)?.is_none());
    let receipts = std::thread::scope(|s| {
        let group: Vec<_> = (0..8)
            .map(|_| s.spawn(|| h.apply_checked(req.clone(), true)))
            .collect();
        group
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Result<Vec<_>>>()
    })?;
    assert_eq!(receipts.len(), 8);
    assert!(receipts.iter().all(|r| r == &receipts[0]));
    drop(h);
    let h = Harness::open(dir.path())?;
    assert_eq!(h.recorded_request(&req)?, Some(receipts[0].clone()));
    let mut other = req.clone();
    other.chat = "another".into();
    assert!(h.recorded_request(&other).is_err());
    assert_eq!(h.snapshot()?["settings"][0]["preferencesRevision"], 1);
    Ok(())
}
