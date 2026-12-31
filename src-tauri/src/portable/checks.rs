//! Fixed local checks. No shell, environment expansion or project commands.
//! Session records contain only the approved paths, diagnostics and metadata.
use super::{files::Slot, *};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
mod python;
#[cfg(test)]
mod tests;

const TIMEOUT: Duration = Duration::from_secs(12);
const KEEP: i64 = 24;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Text,
    Json,
    Python,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    project: String,
    chat: String,
    kind: Kind,
    paths: Vec<String>,
}

pub(super) struct Session {
    key: String,
    request: Check,
    folder: String,
    identity: String,
    results: Vec<Value>,
}

fn scope(db: &Connection, profile: &Path, project: &str, chat: &str) -> Result<(String, String)> {
    let pair:(String,String)=db.query_row(
        "SELECT folder,identity FROM projects JOIN chats ON projects.id=chats.project WHERE projects.id=? AND chats.id=?",
        params![project,chat],|r|Ok((r.get(0)?,r.get(1)?))
    ).context("Choose a conversation in this project.")?;
    ensure!(
        project != "local" && runner::folder(Path::new(&pair.0), profile)? == pair,
        "Reopen the original project folder."
    );
    Ok(pair)
}

impl Desk {
    pub fn prepare_check(&self, profile: &Path, request: Check) -> Result<Session> {
        let (folder, identity) = scope(&self.db, profile, &request.project, &request.chat)?;
        ensure!(
            (1..=8).contains(&request.paths.len()),
            "Choose one to eight project files."
        );
        let mut names = HashSet::new();
        for path in &request.paths {
            Slot::validate_path(path)?;
            ensure!(
                names.insert(path.to_lowercase())
                    && secrets::inspect(path.as_bytes()).is_ok()
                    && secrets::redact(path) == *path,
                "Choose distinct files without confidential names."
            );
            let ext = Path::new(path)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            ensure!(
                match request.kind {
                    Kind::Text => true,
                    Kind::Json =>
                        matches!(ext.as_str(), "json" | "jsonl" | "ndjson" | "webmanifest"),
                    Kind::Python => matches!(ext.as_str(), "py" | "pyi"),
                },
                "Choose files supported by this check."
            );
        }
        Ok(Session {
            key: id(),
            request,
            folder,
            identity,
            results: Vec::new(),
        })
    }

    pub fn check_history(&self, profile: &Path, project: &str, chat: &str) -> Result<Value> {
        scope(&self.db, profile, project, chat)?;
        let mut q=self.db.prepare(
            "SELECT id,started,ended,status,body FROM check_sessions WHERE chat=? ORDER BY seq DESC LIMIT ?"
        )?;
        let records = q
            .query_map(params![chat, KEEP], |r| {
                let mut row = r.get::<_, Value>(4)?;
                row["id"] = json!(r.get::<_, String>(0)?);
                row["started"] = json!(r.get::<_, i64>(1)?);
                row["ended"] = json!(r.get::<_, Option<i64>>(2)?);
                row["status"] = json!(r.get::<_, String>(3)?);
                Ok(row)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!({"sessions":records,"python":cfg!(target_os="linux")}))
    }

    pub fn active_check(&self, project: &str, chat: &str, key: &str) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM check_sessions s JOIN chats c ON c.id=s.chat WHERE c.project=? AND s.chat=? AND s.id=? AND s.status='running')",
            params![project,chat,key],|r|r.get(0))?)
    }
}

impl Session {
    fn body(&self) -> Value {
        json!({"kind":self.request.kind,"paths":self.request.paths,"results":self.results})
    }
    pub fn token(&self) -> String {
        format!("check:{}", self.key)
    }

    pub fn description(&self) -> String {
        let operation = match self.request.kind {
            Kind::Text => {
                "Built-in text check for conflict markers, mixed line endings and whitespace."
            }
            Kind::Json => {
                "Built-in JSON syntax check. JSON Lines and NDJSON require one value per line."
            }
            Kind::Python => {
                "System /usr/bin/python3 -I -S -B runs a fixed syntax check on UTF-8 text. It does not run the source or import project modules."
            }
        };
        format!(
            "{}\n\n{}\n\n{}\n\nRead up to 16 KiB per file, 12 seconds total. Keep paths, digests and diagnostics for this chat locally. No project edits or model requests.",
            self.folder,
            operation,
            self.request.paths.join("\n")
        )
    }

    pub fn begin(&self, db: &Connection, profile: &Path) -> Result<()> {
        let tx = db.unchecked_transaction()?;
        ensure!(
            scope(&tx, profile, &self.request.project, &self.request.chat)?
                == (self.folder.clone(), self.identity.clone()),
            "Project changed after approval."
        );
        tx.execute(
            "INSERT INTO check_sessions(id,chat,started,status,body) VALUES(?,?,?,'running',?)",
            params![self.key, self.request.chat, now(), self.body()],
        )?;
        tx.execute("DELETE FROM check_sessions WHERE chat=? AND seq NOT IN (SELECT seq FROM check_sessions WHERE chat=? ORDER BY seq DESC LIMIT ?)",
            params![self.request.chat,self.request.chat,KEEP])?;
        tx.commit()?;
        Ok(())
    }
    pub fn save(&self, db: &Connection, state: &str) -> Result<()> {
        ensure!(db.execute("UPDATE check_sessions SET status=?,ended=?,body=? WHERE id=? AND chat=? AND status='running'",
            params![state,(state!="running").then(now),self.body(),self.key,self.request.chat])?==1,"Check session changed.");
        Ok(())
    }

    fn file(&self, path: &str, cancel: &AtomicBool, end: Instant) -> Result<Value> {
        let open = || Slot::open(&self.folder, &self.identity, path);
        let slot = open()?;
        let before = slot.read_for_check()?;
        let issue = match self.request.kind {
            Kind::Text => text_issue(&before),
            Kind::Json => json_issue(path, &before),
            Kind::Python => {
                #[cfg(target_os = "linux")]
                {
                    python::check(&before, cancel, end)?
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let _ = (cancel, end);
                    anyhow::bail!("Python checks require the Linux desktop.")
                }
            }
        };
        let current = open()?;
        ensure!(
            slot.parent()? == current.parent()? && current.read_for_check()? == before,
            "The source changed. Run a new check."
        );
        Ok(
            json!({"path":path,"bytes":before.len(),"lines":before.lines().count(),"digest":format!("{:x}",Sha256::digest(&before)),
            "issue":issue}),
        )
    }

    pub fn run(
        &mut self,
        cancel: &AtomicBool,
        save: impl Fn(&Self, &str) -> Result<()>,
    ) -> Result<()> {
        let end = Instant::now() + TIMEOUT;
        let state = || {
            if cancel.load(Ordering::Acquire) {
                Some("stopped")
            } else if Instant::now() >= end {
                Some("timeout")
            } else {
                None
            }
        };
        for path in &self.request.paths {
            if let Some(reason) = state() {
                return save(self, reason);
            }
            let result = self.file(path, cancel, end);
            if let Some(reason) = state() {
                return save(self, reason);
            }
            self.results
                .push(result.unwrap_or_else(|e| json!({"path":path,"issue":failure(e)})));
            if self.results.len() < self.request.paths.len() {
                save(self, "running")?;
            }
        }
        save(
            self,
            if self.results.iter().any(|r| r["issue"].is_string()) {
                "issues"
            } else {
                "passed"
            },
        )
    }
}

fn text_issue(input: &str) -> Option<String> {
    let mut issues = Vec::new();
    let mut trailing = 0;
    let mut marker = None;
    for (i, line) in input.lines().enumerate() {
        if line.ends_with([' ', '\t']) {
            trailing += 1;
        }
        if line.starts_with("<<<<<<<") || line.starts_with(">>>>>>>") || line == "=======" {
            marker.get_or_insert(i + 1);
        }
    }
    if let Some(line) = marker {
        issues.push(format!("Possible merge marker at line {line}."));
    }
    if trailing > 0 {
        issues.push(format!("Trailing spaces or tabs on {trailing} line(s)."));
    }
    let lf = input.matches('\n').count();
    let crlf = input.matches("\r\n").count();
    if (crlf > 0 && crlf != lf) || input.matches('\r').count() != crlf {
        issues.push("Mixed or standalone carriage returns.".into())
    }
    if !input.is_empty() && !input.ends_with('\n') {
        issues.push("Missing final newline.".into())
    }
    (!issues.is_empty()).then(|| issues.join(" "))
}

fn json_issue(path: &str, text: &str) -> Option<String> {
    let path = path.to_ascii_lowercase();
    if path.ends_with(".jsonl") || path.ends_with(".ndjson") {
        if text.is_empty() {
            return Some("No JSON records found.".into());
        }
        for (i, line) in text.lines().enumerate() {
            if let Err(err) = serde_json::from_str::<Value>(line) {
                return Some(format!(
                    "Invalid JSON at line {}, column {}.",
                    i + 1,
                    err.column().max(1)
                ));
            }
        }
        return None;
    }
    serde_json::from_str::<Value>(text).err().map(|err| {
        format!(
            "Invalid JSON at line {}, column {}.",
            err.line().max(1),
            err.column().max(1)
        )
    })
}
