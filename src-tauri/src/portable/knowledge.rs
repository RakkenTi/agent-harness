//! Private project reference cards. No message text, prompts or worker context.
use super::{files, id, now, runner};
use crate::secrets;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, os::unix::fs::OpenOptionsExt, path::Path};

mod sources;
#[cfg(test)]
mod tests;

type Items = BTreeMap<String, Value>;

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Op {
    Refresh,
    Save,
    Pin,
    Remove,
    Restore,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Action {
    project: String,
    chat: String,
    op: Op,
    #[serde(default)]
    id: String,
    #[serde(default)]
    digest: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    body: String,
    pinned: Option<bool>,
}

fn hash(input: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(input))
}

fn valid(text: &str, limit: usize) -> bool {
    !text.trim().is_empty()
        && text.len() <= limit
        && !text.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        && secrets::inspect(text.as_bytes()).is_ok()
        && secrets::redact(text) == text
}

fn scope(db: &Connection, profile: &Path, r: &Action) -> Result<(String, String)> {
    let pair: (String, String) = db
        .query_row(
            "SELECT folder,identity FROM projects JOIN chats ON projects.id=chats.project
         WHERE projects.id=? AND chats.id=?",
            params![r.project, r.chat],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .context("Choose a conversation in this project.")?;
    ensure!(
        r.project != "local" && runner::folder(Path::new(&pair.0), profile)? == pair,
        "Reopen the original project folder to read knowledge."
    );
    Ok(pair)
}

// Bind each action to both the local revision and the file observed by the reader.
fn observed(row: &Value, current: Option<&Value>) -> Value {
    let mut item = row.clone();
    let digest = current.map(|src| &src["sourceDigest"]);
    let freshness = match digest {
        _ if row["kind"] == "note" => "manual",
        None => "unavailable",
        Some(d) if d == &row["sourceDigest"] => "current",
        Some(_) => "changed",
    };
    item["freshness"] = json!(freshness);
    item["digest"] = json!(hash(json!([row, digest]).to_string()));
    if freshness == "changed" {
        item["latest"] = current.unwrap()["body"].clone();
    }
    item
}

fn write(db: &Connection, rows: &mut Items, key: &str, mut item: Value) -> Result<()> {
    let revision = rows
        .get(key)
        .and_then(|v| v["revision"].as_u64())
        .unwrap_or(0);
    item["revision"] = json!(revision + 1);
    item["at"] = json!(now());
    db.execute(
        "INSERT INTO knowledge_items(project,id,body) VALUES(?,?,?)
        ON CONFLICT(project,id) DO UPDATE SET body=excluded.body",
        params![item["project"].as_str(), key, item],
    )?;
    rows.insert(key.to_owned(), item);
    Ok(())
}

fn change(db: &Connection, r: &Action, rows: &mut Items, sources: &Items) -> Result<()> {
    if r.op == Op::Refresh {
        for (key, src) in sources {
            let old = rows.get(key);
            if old.is_some_and(|v| v["edited"] == true || v["sourceDigest"] == src["sourceDigest"])
            {
                continue;
            }
            let mut next = src.clone();
            next["pinned"] = json!(old.is_some_and(|v| v["pinned"] == true));
            write(db, rows, key, next)?;
        }
        return Ok(());
    }
    let source = sources.get(&r.id);
    let mut item = if r.op == Op::Save && r.id.is_empty() {
        ensure!(
            r.digest.is_empty() && rows.values().filter(|v| v["kind"] == "note").count() < 64,
            "Keep up to 64 notes per project."
        );
        json!({"project":r.project,"id":id(),"kind":"note","edited":false})
    } else {
        let row = rows.get(&r.id).context("Reload project knowledge.")?;
        ensure!(
            row["hidden"] != true && observed(row, source)["digest"] == r.digest,
            "The entry or source changed. Refresh before editing."
        );
        row.clone()
    };
    match r.op {
        Op::Save => {
            let title = r.title.trim();
            ensure!(
                valid(title, 100) && !title.chars().any(char::is_control) && valid(&r.body, 4096),
                "Use a title up to 100 bytes, details up to 4096 bytes and no credentials or hidden controls."
            );
            item["title"] = json!(title);
            item["body"] = json!(r.body);
            item["edited"] = json!(true);
            item["pinned"] = json!(r.pinned.context("Choose the pin state.")?);
        }
        Op::Pin => item["pinned"] = json!(r.pinned.context("Choose the pin state.")?),
        Op::Restore => {
            ensure!(item["edited"] == true, "Choose an edited source.");
            let mut restored = source.context("Source unavailable.")?.clone();
            restored["pinned"] = item["pinned"].clone();
            item = restored;
        }
        Op::Remove => {
            if item["kind"] == "note" {
                db.execute(
                    "DELETE FROM knowledge_items WHERE project=? AND id=?",
                    params![r.project, r.id],
                )?;
                rows.remove(&r.id);
                return Ok(());
            }
            // Forget the excerpt and edits. A different revision may be rediscovered.
            let digest = source
                .map(|v| &v["sourceDigest"])
                .unwrap_or(&item["sourceDigest"]);
            item = json!({"id":r.id,"project":r.project,"sourceDigest":digest,"hidden":true});
        }
        Op::Refresh => unreachable!(),
    }
    let key = item["id"]
        .as_str()
        .context("Invalid knowledge entry.")?
        .to_owned();
    write(db, rows, &key, item)
}

pub(super) fn dispatch(db: &mut Connection, profile: &Path, r: Action) -> Result<Value> {
    let pair = scope(db, profile, &r)?;
    let root = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&pair.0)?;
    ensure!(
        files::folder_id(&root)? == pair.1,
        "Project folder changed."
    );
    let mut rows = db
        .prepare("SELECT id,body FROM knowledge_items WHERE project=?")?
        .query_map([&r.project], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Items>>()?;
    let scan = sources::discover(&root, &pair.0, &r.project, &rows);
    let tx = db.transaction()?;
    change(&tx, &r, &mut rows, &scan.items)?;
    let mut items = rows
        .iter()
        .filter(|(_, row)| row["hidden"] != true)
        .map(|(key, row)| observed(row, scan.items.get(key)))
        .collect::<Vec<_>>();
    items.sort_by_key(|v| std::cmp::Reverse((v["pinned"] == true, v["at"].as_i64())));
    let history = sources::history(&tx, &r)?;
    ensure!(
        scope(&tx, profile, &r)? == pair,
        "Project changed. Reopen knowledge."
    );
    tx.commit()?;
    Ok(
        json!({"items":items,"history":history,"tools":scan.tools,"skills":scan.skills,
        "partial":scan.partial,"checkedAt":now()}),
    )
}
