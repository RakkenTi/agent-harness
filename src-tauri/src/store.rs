use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;
pub(crate) mod timeline;

pub fn id() -> String {
    Uuid::new_v4().to_string()
}
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
pub fn hash(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data))
}
pub fn s<'a>(obj: &'a Value, field: &str) -> &'a str {
    obj[field].as_str().unwrap_or_default()
}
pub fn n(obj: &Value, field: &str) -> i64 {
    obj[field].as_i64().unwrap_or_default()
}
pub fn yes(obj: &Value, field: &str) -> bool {
    obj[field].as_bool().unwrap_or(false)
}
pub fn valid_id(value: &str) -> Result<()> {
    ensure!(
        (1..=100).contains(&value.len())
            && value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)),
        "Invalid identifier"
    );
    Ok(())
}

pub const COLLECTIONS: &[&str] = &[
    "projects",
    "chats",
    "messages",
    "drafts",
    "runs",
    "tasks",
    "attempts",
    "activity",
    "checkpoints",
    "memory",
    "evidence",
    "effects",
    "decisions",
    "board",
    "settings",
    "approvals",
    "artifacts",
    "goals",
    "comments",
    "links",
    "commands",
    "inbox",
    "receipts",
    "reviews",
    "notifications",
    "updates",
    "releases",
    "versions",
    "plans",
    "captures",
    "connector",
    "writing",
];

pub fn open(path: &Path) -> Result<Connection> {
    let mut db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;")?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(
        version <= 1,
        "This profile needs a newer Harness version. Restore its matching build."
    );
    if version == 0 {
        let t = db.transaction()?;
        t.execute_batch(include_str!("schema.sql"))?;
        t.commit()?;
    }
    let integrity: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    ensure!(
        integrity == "ok",
        "Profile integrity check failed. Keep the original and restore a verified backup."
    );
    Ok(db)
}

// One brief SQLite transaction per state transition. No subprocess or network waits while holding it.
pub struct Tx<'a>(pub Transaction<'a>, pub &'a Path);
impl Tx<'_> {
    pub fn find(&self, kind: &str, key: &str) -> Result<Option<Value>> {
        Ok(self
            .0
            .query_row(
                "SELECT body FROM records WHERE collection=? AND id=?",
                params![kind, key],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub fn get(&self, kind: &str, key: &str) -> Result<Value> {
        self.find(kind, key)?
            .with_context(|| format!("Missing {kind} record. Refresh and retry."))
    }
    pub fn list(&self, kind: &str) -> Result<Vec<Value>> {
        list(&self.0, kind)
    }
    pub fn scoped(&self, kind: &str, project: &str, chat: Option<&str>) -> Result<Vec<Value>> {
        let mut q=self.0.prepare_cached("SELECT body FROM records WHERE collection=?1 AND project=?2 AND (?3 IS NULL OR chat=?3) ORDER BY rowid")?;
        Ok(q.query_map(params![kind, project, chat], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn put(&self, kind: &str, obj: &Value) -> Result<()> {
        self.put_record(kind, obj, None)
    }
    pub(crate) fn put_attempt(&self, obj: &Value, sample: timeline::Sample) -> Result<()> {
        self.put_record("attempts", obj, Some(sample))
    }
    fn put_record(&self, kind: &str, obj: &Value, sample: Option<timeline::Sample>) -> Result<()> {
        let key = s(obj, "id");
        valid_id(key)?;
        let is_new=self.0.execute("INSERT INTO records(collection,id,project,chat,body) VALUES(?,?,?,?,?)
              ON CONFLICT(collection,id) DO UPDATE SET body=excluded.body,project=excluded.project,chat=excluded.chat WHERE body<>excluded.body",
              params![kind,key,s(obj,"project"),s(obj,"chat"),obj])?;
        if is_new > 0 && COLLECTIONS.contains(&kind) {
            self.event(kind, obj, "put")?;
            timeline::capture(self, self.0.last_insert_rowid(), kind, obj, sample)?;
            if kind == "tasks" {
                crate::background::notifications::worker(self, obj)?;
            }
        }
        Ok(())
    }
    pub fn remove(&self, kind: &str, key: &str) -> Result<()> {
        if let Some(old) = self.find(kind, key)? {
            self.0.execute(
                "DELETE FROM records WHERE collection=? AND id=?",
                params![kind, key],
            )?;
            if COLLECTIONS.contains(&kind) {
                self.event(kind, &old, "remove")?;
            }
        }
        Ok(())
    }
    fn event(&self, kind: &str, obj: &Value, action: &str) -> Result<()> {
        self.0.execute(
            "INSERT INTO events(collection,id,run,event,status,at) VALUES(?,?,?,?,?,?)",
            params![
                kind,
                s(obj, "id"),
                if kind == "runs" {
                    s(obj, "id")
                } else {
                    s(obj, "run")
                },
                action,
                s(obj, "status"),
                now()
            ],
        )?;
        Ok(())
    }
    pub fn audit(&self, scope: &Value, label: &str, body: &str) -> Result<()> {
        let actor = scope["worker"].is_string() && scope["role"].is_string();
        let task = if actor && scope["task"].is_null() {
            &scope["id"]
        } else {
            &scope["task"]
        };
        let attempt = if actor && scope["task"].is_string() {
            &scope["id"]
        } else {
            &scope["attempt"]
        };
        let mut row = json!({"id":id(),"project":scope["project"],"chat":scope["chat"],"branch":scope["branch"],"run":if scope["run"].is_string(){&scope["run"]}else{&scope["id"]},"task":task,"attempt":attempt,"revision":scope["revision"],"at":now(),"label":label,"text":crate::secrets::redact(body)});
        if label == "command_execution · completed"
            && scope["tools"]["recent"]
                .as_array()
                .is_some_and(|events| !events.is_empty())
            && !yes(&scope["tools"], "truncated")
        {
            row["measuredCommand"] = json!(true);
        }
        self.put("activity", &row)
    }
    pub fn commit(self) -> Result<()> {
        self.0.commit()?;
        Ok(())
    }
}

pub fn list(db: &Connection, kind: &str) -> Result<Vec<Value>> {
    let mut q = db.prepare_cached("SELECT body FROM records WHERE collection=? ORDER BY rowid")?;
    Ok(q.query_map([kind], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
pub fn seq(db: &Connection) -> Result<i64> {
    Ok(db.query_row("SELECT coalesce(max(seq),0) FROM events", [], |r| r.get(0))?)
}
pub fn snapshot(db: &Connection) -> Result<Value> {
    let mut out = json!({"seq":seq(db)?,"version":crate::feed::installed(),"provider":crate::extensions::metadata()});
    for &kind in COLLECTIONS {
        let mut rows = list(db, kind)?;
        if kind == "projects" {
            for row in &mut rows {
                row["provider"] = crate::extensions::metadata();
            }
        }
        out[kind] = Value::Array(rows);
    }
    Ok(out)
}
/// Retrieve only state transitions. Worker output and messages stay in the
/// normal snapshot and are never copied into the playback response.
fn swarm_history(db: &Connection, run: &str) -> Result<Value> {
    valid_id(run)?;
    let mut query = db.prepare(
        "SELECT collection,id,status,at FROM (
           SELECT seq,collection,id,at,
              CASE WHEN event='remove' THEN '' WHEN collection='plans' THEN 'recorded' ELSE status END AS status,
              lag(CASE WHEN event='remove' THEN '' WHEN collection='plans' THEN 'recorded' ELSE status END)
                 OVER (PARTITION BY collection,id ORDER BY seq) AS previous
           FROM events WHERE run=?1 AND collection IN ('runs','tasks','inbox','plans')
             AND EXISTS(SELECT 1 FROM records WHERE collection='runs' AND id=?1)
         ) WHERE status IS NOT previous ORDER BY seq LIMIT 20001",
    )?;
    let events = query
        .query_map([run], |row| {
            Ok(
                json!({"kind":row.get::<_,String>(0)?,"id":row.get::<_,String>(1)?,
            "status":row.get::<_,String>(2)?,"at":row.get::<_,i64>(3)?}),
            )
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(
        events.len() <= 20000,
        "This run is too long to replay. Open Diagnostics for its recorded events."
    );
    Ok(Value::Array(events))
}

#[test]
fn swarm_history_keeps_retries_and_isolates_runs() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let h = crate::Harness::open(dir.path())?;
    h.write(|tx| {
        tx.put("runs", &json!({"id":"active","status":"working"}))?;
        tx.put("plans", &json!({"id":"first","run":"active","objective":"privateNote"}))?;
        tx.put(
            "tasks",
            &json!({"id":"other","run":"unrelated","status":"working"}),
        )?;
        for (n, status) in [
            "queued",
            "working",
            "working",
            "blocked",
            "working",
            "completed",
        ]
        .iter()
        .enumerate()
        {
            tx.put(
                "tasks",
                &json!({"id":"a","run":"active","status":status,"privateNote":n}),
            )?;
        }
        tx.put(
            "inbox",
            &json!({"id":"msg","run":"active","status":"pending","text":"privateNote"}),
        )?;
        tx.remove("tasks", "a")
    })?;
    let events = swarm_history(&*h.db()?, "active")?;
    assert_eq!(events[1]["kind"], "plans");
    assert_eq!(events[1]["id"], "first");
    assert!(!events.to_string().contains("privateNote"));
    let states: Vec<_> = events
        .as_array()
        .unwrap()
        .iter()
        .map(|e| s(e, "status"))
        .collect();
    assert_eq!(
        states,
        [
            "working",
            "recorded",
            "queued",
            "working",
            "blocked",
            "working",
            "completed",
            "pending",
            ""
        ]
    );
    assert_eq!(swarm_history(&*h.db()?, "unrelated")?, json!([]));
    Ok(())
}

// Each cursor is a committed watermark. Coalesce superseded rows, retain ordered event metadata.
pub fn replay(db: &Connection, after: i64) -> Result<Value> {
    let head = seq(db)?;
    if after < 0 || after > head || head - after > 2000 {
        return Ok(json!({"snapshot":snapshot(db)?}));
    }
    let mut q = db.prepare_cached(
        "SELECT e.seq,e.collection,e.id,e.event,e.run,e.status,e.at,r.body FROM events e
       LEFT JOIN records r ON e.id=r.id AND e.collection=r.collection
       WHERE e.seq>? ORDER BY e.seq",
    )?;
    let mut changes = serde_json::Map::new();
    let mut events = Vec::new();
    let mut rows = q.query([after])?;
    while let Some(r) = rows.next()? {
        let kind: String = r.get(1)?;
        let key: String = r.get(2)?;
        let mut row = r.get::<_, Option<Value>>(7)?;
        if kind == "projects" {
            if let Some(value) = &mut row {
                value["provider"] = crate::extensions::metadata();
            }
        }
        changes.insert(
            format!("{kind}:{key}"),
            json!({"kind":kind,"key":key,"row":row}),
        );
        events.push(json!({"seq":r.get::<_,i64>(0)?,"kind":kind,"key":key,"event":r.get::<_,String>(3)?,"run":r.get::<_,String>(4)?,"status":r.get::<_,String>(5)?,"at":r.get::<_,i64>(6)?}));
    }
    Ok(
        json!({"after":after,"seq":head,"events":events,"changes":changes.into_values().collect::<Vec<_>>()}),
    )
}

pub fn backup(db: &Connection, path: &Path) -> Result<()> {
    ensure!(!path.exists(), "Backup destination already exists");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    db.backup(rusqlite::MAIN_DB, path, None)?;
    let test = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    ensure!(
        test.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? == "ok"
            && seq(&test)? == seq(db)?,
        "Backup failed validation"
    );
    Ok(())
}

#[cfg(test)]
#[test]
fn telemetry_roundtrips_without_changing_retry_receipts() -> Result<()> {
    let original =
        serde_json::json!({"id":"trace","gpu":3.2305825_f32,"meanFps":3565.365025466893_f64});
    let root = tempfile::tempdir()?;
    {
        let h = crate::Harness::open(root.path())?;
        h.write(|tx| tx.put("captures", &original))?;
    }
    let reopened = crate::Harness::open(root.path())?;
    assert_eq!(reopened.write(|tx| tx.get("captures", "trace"))?, original);
    Ok(())
}
