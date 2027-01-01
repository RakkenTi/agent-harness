//! Windows Rojo workspace. Inspection is read-only. Native approval applies to
//! one exact tool selection, snapshot, or one-use file review at a time.
use crate::{
    Harness,
    policy::Operation,
    process,
    store::{hash, id, now, s},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

mod checkpoints;
mod files;
mod mapping;
#[cfg(test)]
mod tests;
mod tools;

pub(crate) fn detect(root: &Path) -> bool {
    mapping::Index::detect(root)
}

const APPLY: &[Operation] = &[
    Operation::Read,
    Operation::IsolatedEdit,
    Operation::Integrate,
];
const BUILD: &[Operation] = &[Operation::Read, Operation::Terminal, Operation::GameTest];
const SERVE: &[Operation] = &[
    Operation::Read,
    Operation::Terminal,
    Operation::GameTest,
    Operation::Editor,
    Operation::ConnectorWrite,
];

struct Edit {
    ticket: String,
    path: String,
    identity: String,
    before: String,
    after: String,
    undo: Option<String>,
    expires: Instant,
}

impl Edit {
    fn new(
        path: String,
        identity: String,
        before: String,
        after: String,
        undo: Option<String>,
    ) -> Result<Self> {
        files::relative(&path)?;
        ensure!(
            mapping::script(&path).is_some() && before != after,
            "Review a changed Lua or Luau script."
        );
        files::validate_text(&before)?;
        files::validate_text(&after)?;
        Ok(Self {
            ticket: id(),
            path,
            identity,
            before,
            after,
            undo,
            expires: Instant::now() + Duration::from_secs(600),
        })
    }
    fn public(&self) -> Value {
        json!({"path":self.path,"before":self.before,"after":self.after,"ticket":self.ticket,"rollback":self.undo,
            "beforeHash":hash(&self.before),"afterHash":hash(&self.after)})
    }
    fn approval(&self) -> String {
        let action = if self.undo.is_some() {
            "Restore"
        } else {
            "Update"
        };
        format!(
            "{action} {} only.\n\nBefore  {} bytes  {}\nAfter  {} bytes  {}\n\nSave a private Git checkpoint before writing. No project staging, commit, reset or automatic Studio sync.",
            self.path,
            self.before.len(),
            hash(&self.before),
            self.after.len(),
            hash(&self.after)
        )
    }
}

#[derive(Default)]
struct State {
    tool: Option<tools::Tool>,
    server: Option<tools::Server>,
    edit: Option<Edit>,
}

impl State {
    fn prune(&mut self) {
        if self.server.as_ref().is_some_and(|s| !s.alive()) {
            self.server = None;
        }
        if self
            .edit
            .as_ref()
            .is_some_and(|e| e.expires <= Instant::now())
        {
            self.edit = None;
        }
    }
    fn status(&mut self) -> Value {
        self.prune();
        json!({"tool":self.tool.as_ref().map(tools::Tool::public),
            "server":self.server.as_ref().map(tools::Server::status)})
    }
    fn preview(&mut self, edit: Edit) -> Value {
        let value = edit.public();
        self.edit = Some(edit);
        value
    }
    fn take(&mut self, ticket: &str) -> Result<Edit> {
        self.prune();
        ensure!(
            self.edit.as_ref().is_some_and(|e| e.ticket == ticket),
            "This review expired or changed. Preview the current file again."
        );
        self.edit
            .take()
            .context("The review is no longer available.")
    }
}

struct Session {
    scope: String,
    closed: AtomicBool,
    gate: Mutex<()>,
    state: Mutex<State>,
}

impl Session {
    fn live(&self) -> Result<()> {
        ensure!(
            !self.closed.load(Ordering::Acquire),
            "The project disconnected. Reopen the workspace."
        );
        Ok(())
    }
    fn state(&self) -> Result<MutexGuard<'_, State>> {
        let state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("Reopen the Rojo workspace."))?;
        self.live()?;
        Ok(state)
    }
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = State::default();
    }
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Arc<Session>>>> = LazyLock::new(Mutex::default);

pub(super) fn disconnect(project: &str) {
    let session = SESSIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(project);
    if let Some(session) = session {
        session.close();
    }
}

pub(super) fn shutdown() {
    let active = std::mem::take(&mut *SESSIONS.lock().unwrap_or_else(|e| e.into_inner()));
    for session in active.into_values() {
        session.close();
    }
}

fn session(p: &Value) -> Result<Arc<Session>> {
    let project = s(p, "id");
    let folder = s(p, "folderId");
    ensure!(
        !project.is_empty() && !folder.is_empty(),
        "Reconnect the selected project."
    );
    let scope = format!("Roblox/Rojo/{}", hash(format!("{project}\0{folder}")));
    let mut sessions = SESSIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("Reopen the Rojo workspace."))?;
    let session = sessions.entry(project.to_owned()).or_insert_with(|| {
        Arc::new(Session {
            scope: scope.clone(),
            closed: AtomicBool::new(false),
            gate: Mutex::default(),
            state: Mutex::default(),
        })
    });
    ensure!(
        session.scope == scope,
        "The project folder changed. Reconnect this workspace."
    );
    Ok(session.clone())
}

fn review(root: &Path, input: &Value) -> Result<Edit> {
    let path = s(input, "path");
    let (before, identity) = files::version(root, path)?;
    ensure!(
        hash(&before) == s(input, "base"),
        "The script changed since you opened it. Keep your draft and reload the current version."
    );
    let after = input
        .get("content")
        .and_then(Value::as_str)
        .context("Provide the exact replacement script.")?;
    Edit::new(path.to_owned(), identity, before, after.to_owned(), None)
}

pub(super) fn dispatch(h: &Harness, p: &Value, op: &str, input: &Value) -> Result<Value> {
    let context = session(p)?;
    let root = Path::new(s(p, "root"));
    let scope = &context.scope;
    let check = |ops: &[Operation]| -> Result<()> {
        context.live()?;
        super::recheck(h, p, ops)?;
        context.live()
    };
    if op == "status" {
        return Ok(context.state()?.status());
    }
    let _gate = context
        .gate
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Finish the current Rojo review before starting another."))?;
    match op {
        "inspect" => {
            let mut result = mapping::inspect(root, s(input, "manifest"))?;
            match checkpoints::list(h.profile(), scope) {
                Ok(receipts) => result["checkpoints"] = json!(receipts),
                Err(_) => {
                    result["checkpoints"] = json!([]);
                    result["historyError"] = json!(
                        "A local Git receipt could not be verified. Check the profile before restoring a script."
                    );
                }
            }
            result["gitAvailable"] = json!(checkpoints::available());
            result["session"] = context.state()?.status();
            Ok(result)
        }
        "read" => {
            let path = s(input, "path");
            let text = files::source(root, path)?;
            Ok(json!({"path":path,"content":text,"base":hash(&text)}))
        }
        "preview" => {
            let edit = review(root, input)?;
            Ok(context.state()?.preview(edit))
        }
        "discard" => {
            let mut state = context.state()?;
            if state
                .edit
                .as_ref()
                .is_some_and(|e| e.ticket == s(input, "ticket"))
            {
                state.edit = None;
            }
            Ok(Value::Null)
        }
        "rollback" => {
            check(APPLY)?;
            let commit = s(input, "commit");
            ensure!(
                commit.len() == 40 && commit.bytes().all(|v| v.is_ascii_hexdigit()),
                "Select a local checkpoint."
            );
            super::confirm(
                "Inspect a local Git checkpoint?",
                &format!(
                    "Read checkpoint {commit} with Git for Windows in an isolated folder. Review the proposed restoration before any project file changes."
                ),
            )?;
            check(APPLY)?;
            let edit = checkpoints::rollback(h.profile(), scope, root, commit)?;
            Ok(context.state()?.preview(edit))
        }
        "apply" => {
            let edit = context.state()?.take(s(input, "ticket"))?;
            check(APPLY)?;
            super::confirm("Apply this reviewed Roblox change?", &edit.approval())?;
            check(APPLY)?;
            ensure!(
                edit.expires > Instant::now(),
                "This review expired. Preview the current file again."
            );
            let commit = files::change_bound(
                root,
                &edit.path,
                &edit.before,
                &edit.after,
                Some(&edit.identity),
                || {
                    check(APPLY)?;
                    let checkpoint = checkpoints::save(h.profile(), scope, &edit)?;
                    check(APPLY)?;
                    Ok(checkpoint)
                },
            )?;
            Ok(json!({"path":edit.path,"commit":commit,"digest":hash(&edit.after)}))
        }
        "choose" => {
            check(&[Operation::Terminal])?;
            ensure!(
                context.state()?.server.is_none(),
                "Stop the running Rojo server before changing tools."
            );
            let tool = tools::Tool::choose(root)?;
            super::confirm(
                "Trust this installed Rojo for this session?",
                &format!(
                    "{}\n\nOnly approve a standalone executable you obtained from a trusted source. Builds and serving each require another approval.",
                    tool.describe()
                ),
            )?;
            check(&[Operation::Terminal])?;
            let _pin = tool.pin()?;
            let mut state = context.state()?;
            state.tool = Some(tool);
            Ok(state.status())
        }
        "stop" => {
            let mut state = context.state()?;
            state.server = None;
            Ok(state.status())
        }
        "build" | "serve" | "sync" => {
            let ops = if op == "build" { BUILD } else { SERVE };
            check(ops)?;
            let manifest = s(input, "manifest");
            let revision = s(input, "revision");
            let plan = mapping::Snapshot::reviewed(root, manifest, revision)?;
            let (tool, action) = {
                let mut state = context.state()?;
                state.prune();
                let tool = state
                    .tool
                    .clone()
                    .context("Select and approve the installed Rojo executable first.")?;
                let action = match op {
                    "build" => format!(
                        "Create a new XML {} in the app profile. No project output will be replaced.",
                        if plan.place { "place" } else { "model" }
                    ),
                    "serve" => {
                        ensure!(
                            state.server.is_none(),
                            "Stop the existing Rojo session before serving a new snapshot."
                        );
                        format!(
                            "Serve a private copy to local clients on 127.0.0.1:{}. Local clients can read this copy. Check the place in Studio before connecting and accepting any Studio changes.",
                            plan.port
                        )
                    }
                    _ => {
                        let server = state
                            .server
                            .as_ref()
                            .context("Start the Rojo server first.")?;
                        let scripts = server.plan.changed_scripts(&plan)?;
                        format!(
                            "Send these reviewed scripts to the running local copy. Connected Studio clients may apply them immediately.\n{}",
                            scripts.join("\n")
                        )
                    }
                };
                (tool, action)
            };
            let message = format!(
                "{action}\n\nProject {manifest}\n{} files\nSnapshot {revision}\n\n{}",
                plan.count_files(),
                tool.describe()
            );
            drop(plan);
            super::confirm("Approve this Rojo action?", &message)?;
            check(ops)?;
            let plan = mapping::Snapshot::reviewed(root, manifest, revision)?;
            let folder = files::Folder::root(h.profile())?.descend(scope, true)?;
            let permitted = || check(ops);
            match op {
                "build" => tools::build(&folder.path, &tool, &plan, permitted),
                "serve" => {
                    let server = tools::Server::start(&folder.path, &tool, plan, permitted)?;
                    check(ops)?;
                    let mut state = context.state()?;
                    state.server = Some(server);
                    Ok(state.status())
                }
                _ => {
                    check(ops)?;
                    let mut state = context.state()?;
                    let server = state.server.as_mut().context("The Rojo server stopped.")?;
                    if let Err(error) = server.sync(plan) {
                        state.server = None;
                        bail!(
                            "{error} The local server stopped. Check connected Studio clients for partial updates."
                        );
                    }
                    Ok(state.status())
                }
            }
        }
        _ => bail!("Unknown Rojo request."),
    }
}
