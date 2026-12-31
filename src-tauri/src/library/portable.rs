//! A project ID is bound to the selected directory identity. Unlike the
//! Windows supervisor, this host asks for native consent for each edit batch.
use super::*;
use crate::portable::{
    files::{at, folder_id},
    runner,
};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};
use std::{
    ffi::{CStr, CString},
    fs::File,
    io::Read,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};

pub(super) fn hash(input: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(input))
}
pub(super) fn s<'a>(o: &'a Value, key: &str) -> &'a str {
    o[key].as_str().unwrap_or_default()
}
pub(super) fn n(o: &Value, key: &str) -> i64 {
    o[key].as_i64().unwrap_or_default()
}

impl Catalog for Connection {
    fn items(&self, project: &str) -> Result<Vec<Value>> {
        let mut stmt =
            self.prepare("SELECT body FROM library_items WHERE project=? ORDER BY rowid DESC")?;
        Ok(stmt
            .query_map([project], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    fn find_item(&self, project: &str, key: &str) -> Result<Value> {
        self.query_row(
            "SELECT body FROM library_items WHERE project=? AND id=?",
            params![project, key],
            |r| r.get(0),
        )
        .context("Library item unavailable. Refresh the library.")
    }
    fn save_item(&self, item: &Value) -> Result<()> {
        self.execute("INSERT INTO library_items(project,id,body) VALUES(?,?,?) ON CONFLICT(project,id) DO UPDATE SET body=excluded.body",params![s(item,"project"),s(item,"id"),item])?;
        Ok(())
    }
    fn delete_item(&self, project: &str, key: &str) -> Result<()> {
        self.execute(
            "DELETE FROM library_items WHERE project=? AND id=?",
            params![project, key],
        )?;
        Ok(())
    }
}

fn scope(db: &Connection, profile: &Path, project: &str, chat: &str) -> Result<(String, String)> {
    let pair:(String,String)=db.query_row("SELECT folder,identity FROM projects JOIN chats ON projects.id=chats.project WHERE projects.id=? AND chats.id=?",params![project,chat],|r|Ok((r.get(0)?,r.get(1)?))).context("Open a conversation in this project.")?;
    ensure!(
        project != "local" && runner::folder(Path::new(&pair.0), profile)? == pair,
        "Select the original project folder."
    );
    Ok(pair)
}

fn subdir(parent: &File, name: &str) -> Result<File> {
    let f = at(
        parent,
        &CString::new(name)?,
        libc::O_DIRECTORY | libc::O_RDONLY,
    )?;
    folder_id(&f)?;
    Ok(f)
}

// Enumerate the pinned directory, never a path which could have been replaced
// since approval. The stream owns a new descriptor and names are copied before
// calling readdir again.
fn names(dir: &File) -> Result<Vec<String>> {
    let fd = at(dir, &CString::new(".")?, libc::O_DIRECTORY | libc::O_RDONLY)?;
    let stream = unsafe { libc::fdopendir(fd.as_raw_fd()) };
    ensure!(!stream.is_null(), "Cannot open library directory.");
    std::mem::forget(fd);
    struct Stream(*mut libc::DIR);
    impl Drop for Stream {
        fn drop(&mut self) {
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
    let stream = Stream(stream);
    let mut entries = Vec::new();
    for _ in 0..67 {
        let next = unsafe { libc::readdir(stream.0) };
        if next.is_null() {
            break;
        }
        let name = unsafe { CStr::from_ptr((*next).d_name.as_ptr()) }.to_str()?;
        if !matches!(name, "." | "..") {
            entries.push(name.to_owned());
        }
    }
    Ok(entries)
}

fn candidate(dir: &File, base: &str, name: &str, skill: bool) -> Result<Value> {
    text(name, 110)?;
    ensure!(
        !name.starts_with('.') && !name.contains(['/', '\\']) && !secrets::private(name),
        "Invalid file name."
    );
    let (root, file, relative, kind, title);
    let nested;
    if skill {
        nested = subdir(dir, name)?;
        (root, file, relative, kind, title) = (
            &nested,
            "SKILL.md",
            format!("{base}/{name}/SKILL.md"),
            "skill",
            name,
        );
    } else {
        (root, file, relative, kind, title) = (
            dir,
            name,
            format!("{base}/{name}"),
            "prompt",
            name.strip_suffix(".md").context("Not Markdown.")?,
        );
    }
    let f = at(root, &CString::new(file)?, libc::O_RDONLY)?;
    let m = f.metadata()?;
    ensure!(
        m.is_file()
            && m.nlink() == 1
            && m.uid() == unsafe { libc::geteuid() }
            && m.len() <= MAX_BODY as u64,
        "Skip unsafe library file."
    );
    let mut body = String::new();
    f.take(MAX_BODY as u64 + 1).read_to_string(&mut body)?;
    let mut item = entry(kind, title, &body)?;
    item["id"] = json!(format!("file-{}", hash(&relative)));
    item["source"] = json!(relative);
    item["scope"] = json!("project");
    seal(&mut item);
    Ok(item)
}

fn discover(pair: &(String, String)) -> Result<(Vec<Value>, bool)> {
    let root = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&pair.0)?;
    ensure!(folder_id(&root)? == pair.1, "Project folder changed.");
    let mut items = Vec::new();
    let mut skipped = false;
    for base in [".agents", ".agent-harness"] {
        for dir in ["skills", "prompts"] {
            let path = format!("{base}/{dir}");
            let folder = match subdir(&root, base).and_then(|p| subdir(&p, dir)) {
                Ok(v) => v,
                Err(e) => {
                    if !e
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|x| x.kind() == std::io::ErrorKind::NotFound)
                    {
                        skipped = true;
                    }
                    continue;
                }
            };
            let Ok(entries) = names(&folder) else {
                skipped = true;
                continue;
            };
            for (i, name) in entries.iter().enumerate() {
                if i >= 64 || items.len() >= 32 {
                    skipped = true;
                    break;
                }
                if dir == "prompts" && !name.ends_with(".md") {
                    continue;
                }
                match candidate(&folder, &path, name, dir == "skills") {
                    Ok(item) => items.push(item),
                    Err(_) => skipped = true,
                }
            }
        }
    }
    items.sort_by_cached_key(|v| s(v, "source").to_owned());
    Ok((items, skipped))
}

pub(crate) fn dispatch(db: &mut Connection, profile: &Path, request: Value) -> Result<Value> {
    let mut r: Request = serde_json::from_value(request).context("Invalid library action.")?;
    ensure!(
        r.branch.is_empty() && r.expected == 0 && r.permission == 0,
        "Reopen the project library."
    );
    ensure!(
        r.origin.is_none() || (r.op == "save" && r.kind == "skill"),
        "Choose a project skill."
    );
    r.permission = 1;
    let tx = db.transaction()?;
    let pair = scope(&tx, profile, &r.project, &r.chat)?;
    let run = |file: Option<&Value>| apply(&*tx, &r, file, true, true);
    let mut result = if r.op == "list"
        || r.origin.is_some()
        || (r.op == "render" && r.id.starts_with("file-"))
    {
        let (files, skipped) = discover(&pair)?;
        with_files(&r, files, skipped, run)?
    } else {
        run(None)?
    };
    if r.op == "list" {
        let mut q=tx.prepare("SELECT seq,worker,at,entries FROM library_receipts WHERE chat=? ORDER BY seq DESC LIMIT 50")?;
        let rows=q.query_map([&r.chat],|row|Ok(json!({"id":row.get::<_,i64>(0)?.to_string(),"worker":row.get::<_,i64>(1)?,"at":row.get::<_,i64>(2)?,"entries":row.get::<_,Value>(3)?})))?.collect::<rusqlite::Result<Vec<Value>>>()?;
        result["receipts"] = json!(rows);
    }
    scope(&tx, profile, &r.project, &r.chat)?;
    tx.commit()?;
    Ok(result)
}

pub(crate) fn packet(
    db: &Connection,
    profile: &Path,
    project: &str,
    chat: &str,
) -> Result<(String, Value)> {
    scope(db, profile, project, chat)?;
    let items: Vec<_> = db
        .items(project)?
        .into_iter()
        .filter(|v| v["kind"] == "skill" && v["shared"] == 1 && visible(v, chat, ""))
        .collect();
    check_budget(&items)?;
    Ok(payload(&items))
}

pub(crate) fn recheck(
    db: &Connection,
    profile: &Path,
    project: &str,
    chat: &str,
    approved: &(String, Value),
) -> Result<()> {
    ensure!(
        &packet(db, profile, project, chat)? == approved,
        "Shared skills changed. Review the batch again."
    );
    Ok(())
}

pub(crate) fn record(db: &Connection, chat: &str, slot: usize, entries: &Value) -> Result<()> {
    if entries.as_array().is_some_and(|a| !a.is_empty()) {
        db.execute(
            "INSERT INTO library_receipts(chat,worker,at,entries) VALUES(?,?,?,?)",
            params![chat, slot + 1, crate::portable::now(), entries],
        )?;
    }
    Ok(())
}
