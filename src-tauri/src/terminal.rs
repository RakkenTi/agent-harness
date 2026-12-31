use crate::{
    Harness,
    policy::{Operation, Policy},
    process, projects,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
};
use windows_sys::Win32::System::Console::COORD;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct TerminalRequest {
    pub op: String,
    pub task: String,
    pub tab: String,
    pub text: String,
    pub cursor: u64,
    pub rows: u16,
    pub cols: u16,
}
#[derive(Default)]
struct Scrollback {
    start: u64,
    data: Vec<u8>,
}
impl Scrollback {
    fn push(&mut self, bytes: &[u8]) {
        self.data.extend_from_slice(bytes);
        if self.data.len() > 1_048_576 {
            let discard = self.data.len() - 786432;
            self.data.drain(..discard);
            self.start += discard as u64;
        }
    }
    fn after(&self, cursor: u64) -> Value {
        let offset = cursor
            .saturating_sub(self.start)
            .min(self.data.len() as u64) as usize;
        let slice = &self.data[offset..];
        let valid = match std::str::from_utf8(slice) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => slice.len(),
        };
        let text = String::from_utf8_lossy(&slice[..valid]);
        json!({"cursor":self.start+offset as u64+valid as u64,"text":text,"truncated":cursor<self.start})
    }
}
struct Terminal {
    scope: Value,
    child: process::Child,
    input: std::io::PipeWriter,
    master: process::Console,
    output: Arc<Mutex<Scrollback>>,
}
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}
#[derive(Default)]
pub(crate) struct Terminals(Mutex<HashMap<String, Terminal>>);
impl Terminals {
    pub(crate) fn stop(&self, project: Option<&str>) {
        if let Ok(mut all) = self.0.lock() {
            all.retain(|_, v| project.is_some_and(|p| v.scope["project"] != p));
        }
    }
}
fn size(r: &TerminalRequest) -> COORD {
    COORD {
        X: r.cols.clamp(20, 500) as i16,
        Y: r.rows.clamp(5, 220) as i16,
    }
}
impl Harness {
    pub(crate) fn tool_directory(
        &self,
        project: &str,
        task: &str,
        operation: Operation,
    ) -> Result<(Value, PathBuf)> {
        self.write(|tx| {
            let p = tx.get("projects", project)?;
            let task = if task.is_empty() {
                None
            } else {
                Some(tx.get("tasks", task)?)
            };
            Policy::load(tx, &p, task.as_ref())?.require(operation, false)?;
            let base = Path::new(s(&p, "root"));
            let target = if let Some(t) = &task {
                ensure!(
                    t["project"] == project,
                    "Worktree belongs to another project."
                );
                let tree = Path::new(s(t, "tree"));
                ensure!(
                    tree.is_absolute()
                        && tree.is_dir()
                        && crate::storage::known_workspace(tx, self.profile(), project, tree)?
                        && tree.file_name().is_some_and(|n| n == "tree"),
                    "Unknown worktree. Select the project folder."
                );
                tree
            } else {
                base
            };
            let root = projects::canonical_root(target)?;
            ensure!(
                root == target,
                "Workspace folder changed. Check project access."
            );
            Ok((p, root))
        })
    }
    fn check_terminal(&self, scope: &Value) -> Result<()> {
        let (project, root) =
            self.tool_directory(s(scope, "project"), s(scope, "task"), Operation::Terminal)?;
        ensure!(
            project["permission"] == scope["permission"]
                && process::display(&root) == s(scope, "directory"),
            "Terminal permission or working directory changed."
        );
        Ok(())
    }

    // A new tab can appear between committing a restriction and locking
    // the registry. Keep tabs authorized by the current scope, including
    // other tasks in the same project. Never call this inside a DB write.
    pub(crate) fn recheck_terminals(&self, project: Option<&str>) {
        let mut all = self.0.terminals.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, entry| {
            project.is_some_and(|p| entry.scope["project"] != p)
                || self.check_terminal(&entry.scope).is_ok()
        });
    }
    pub fn terminals_active(&self) -> bool {
        self.0
            .terminals
            .0
            .lock()
            .map(|mut all| {
                all.values_mut()
                    .any(|t| t.child.try_wait().ok().flatten().is_none())
            })
            .unwrap_or(true)
    }
    pub fn terminal(&self, project: &str, r: TerminalRequest) -> Result<Value> {
        ensure!(
            !self.0.stopping.load(std::sync::atomic::Ordering::Acquire),
            "The workspace is stopping."
        );
        if r.op == "open" {
            ensure!(
                !crate::broker::elevated()?,
                "Run the terminal as an ordinary Windows user."
            );
            let (p, root) = self.tool_directory(project, &r.task, Operation::Terminal)?;
            let mut shell =
                process::hidden(process::system("WindowsPowerShell\\v1.0\\powershell.exe"));
            shell.args(["-NoLogo","-NoProfile","-NoExit","-Command","if (Get-Module PSReadLine) { Set-PSReadLineOption -HistorySaveStyle SaveNothing }; [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)"]);
            shell
                .current_dir(process::display(&root))
                .env("TERM", "xterm-256color");
            let (master, child, input, mut reader) = process::Console::launch(&shell, size(&r))?;
            let output = Arc::new(Mutex::new(Scrollback::default()));
            let stream = output.clone();
            thread::spawn(move || {
                let mut buffer = [0; 8192];
                while let Ok(read) = reader.read(&mut buffer) {
                    if read == 0 {
                        break;
                    }
                    if let Ok(mut scroll) = stream.lock() {
                        scroll.push(&buffer[..read]);
                    } else {
                        break;
                    }
                }
            });
            let tab = id();
            let scope = json!({"id":tab,"project":project,"task":r.task,"directory":process::display(&root),"pid":child.id(),"permission":p["permission"],"at":now()});
            let entry = Terminal {
                child,
                input,
                master,
                output,
                scope: scope.clone(),
            };
            let mut all = self
                .0
                .terminals
                .0
                .lock()
                .map_err(|_| anyhow::anyhow!("Terminal registry unavailable."))?;
            ensure!(all.len() < 24, "Close an unused terminal first.");
            ensure!(
                !self.0.stopping.load(std::sync::atomic::Ordering::Acquire),
                "The workspace is stopping."
            );
            self.check_terminal(&scope)?;
            all.insert(tab, entry);
            return Ok(scope);
        }
        let mut all = self
            .0
            .terminals
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("Terminal registry unavailable."))?;
        if r.op == "list" {
            // Enforce the same current restrictions before disclosing a tab,
            // even if another window has just changed a worker permission.
            all.retain(|_, entry| {
                entry.scope["project"] != project || self.check_terminal(&entry.scope).is_ok()
            });
            return Ok(json!(
                all.values()
                    .filter(|v| v.scope["project"] == project)
                    .map(|v| v.scope.clone())
                    .collect::<Vec<_>>()
            ));
        }
        let entry = all
            .get_mut(&r.tab)
            .context("Terminal closed. Start a new session.")?;
        ensure!(
            entry.scope["project"] == project,
            "Terminal belongs to a different project."
        );
        if r.op == "close" {
            all.remove(&r.tab);
            return Ok(Value::Null);
        }
        if self.check_terminal(&entry.scope).is_err() {
            all.remove(&r.tab);
            bail!("Terminal closed after a permission change.");
        }
        match r.op.as_str() {
            "resize" => entry.master.resize(size(&r))?,
            "write" => {
                ensure!(
                    r.text.len() <= 32768,
                    "Paste smaller blocks into the terminal."
                );
                ensure!(
                    entry.child.try_wait()?.is_none(),
                    "Shell exited. Open another terminal."
                );
                entry.input.write_all(r.text.as_bytes())?;
                entry.input.flush()?;
            }
            "read" => {
                let mut v = entry
                    .output
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Terminal stream unavailable."))?
                    .after(r.cursor);
                v["exit"] = json!(entry.child.try_wait()?.and_then(|code| code.code()));
                return Ok(v);
            }
            _ => bail!("Unsupported terminal operation."),
        }
        Ok(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Request;

    #[test]
    fn restricting_one_task_stops_only_its_worktree_terminal() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("Project");
        std::fs::create_dir(&root)?;
        let h = Harness::open(&temp.path().join("profile"))?;
        let home = h.snapshot()?["projects"][0]["id"].clone();
        let req = |id: &str, p: &Value, expected: i64, action: Value| -> Request {
            serde_json::from_value(json!({"id":id,"project":p,"chat":"q","branch":"b","expected":expected,"action":action})).unwrap()
        };
        let added = h.apply(req(
            "add",
            &home,
            0,
            json!({"kind":"addProject","root":root}),
        ))?;
        let p = added["project"].as_str().unwrap();
        h.set_trust(p, 1, true)?;
        h.apply(req(
            "chat",
            &added["project"],
            0,
            json!({"kind":"send","text":"Examine the test file."}),
        ))?;
        let work = h.profile().join("worktrees").join("example").join("tree");
        std::fs::create_dir_all(&work)?;
        let task = h.write(|tx| {
            let mut t = tx.scoped("tasks", p, Some("q"))?.pop().unwrap();
            t["tree"] = json!(work);
            tx.put("tasks", &t)?;
            Ok(s(&t, "id").to_owned())
        })?;
        let open = |task: &str| {
            h.terminal(
                p,
                TerminalRequest {
                    op: "open".into(),
                    task: task.into(),
                    rows: 24,
                    cols: 80,
                    ..Default::default()
                },
            )
        };
        let project_tab = open("")?;
        let worker_tab = open(&task)?;
        assert_ne!(worker_tab["pid"], project_tab["pid"]);
        let restrict = req(
            "restrict",
            &added["project"],
            1,
            json!({"kind":"configure","target":task,"key":"denied","version":0,"value":["terminal"]}),
        );
        let receipt = h.apply(restrict.clone())?;
        assert_eq!(h.apply(restrict)?, receipt);
        assert!(open(&task).is_err());
        let tabs = h.terminal(
            p,
            TerminalRequest {
                op: "list".into(),
                ..Default::default()
            },
        )?;
        assert_eq!(tabs, json!([project_tab]));
        h.shutdown()
    }
}
