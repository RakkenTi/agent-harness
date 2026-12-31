//! Project reference cards. No implicit sharing, prompts or file writes.
//! Private records use the same local storage as the library, outside the
//! workspace event stream. A record digest also binds the observed source.
use crate::{
    Harness,
    policy::{Operation, Policy},
    projects, secrets,
    store::*,
};
use anyhow::{Context, Result, ensure};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
mod files;
mod history;
#[cfg(test)]
mod tests;

const CARDS: &str = "knowledge";
const META: &str = "knowledge-refresh";
type Rows = BTreeMap<String, Value>;

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Op {
    List,
    Refresh,
    ReviewSource,
    UseSource,
    Save,
    Pin,
    Remove,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    op: Op,
    project: String,
    chat: String,
    branch: String,
    permission: i64,
    expected: i64,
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

fn clean(text: &str, max: usize) -> bool {
    !text.trim().is_empty()
        && text.len() <= max
        && !text.chars().any(|c| {
            c.is_control() && !matches!(c, '\n' | '\r' | '\t')
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        && secrets::inspect(text.as_bytes()).is_ok()
        && secrets::redact(text) == text
}
fn valid(title: &str, body: &str) -> bool {
    clean(title, 100) && !title.chars().any(char::is_control) && clean(body, 4096)
}
fn authorize(tx: &Tx, r: &Request) -> Result<Value> {
    for key in [&r.project, &r.chat, &r.branch] {
        valid_id(key)?;
    }
    let p = tx.get("projects", &r.project)?;
    ensure!(
        p["permission"] == r.permission,
        "Project permission changed. Reopen knowledge."
    );
    Policy::load(tx, &p, None)?.require(Operation::Read, false)?;
    let chat = tx.find("chats", &r.chat)?;
    ensure!(
        !r.branch.starts_with("side-")
            && match chat {
                Some(c) =>
                    c["project"] == r.project
                        && c["branch"] == r.branch
                        && c["revision"] == r.expected
                        && !yes(&c, "archived")
                        && !yes(&c, "background")
                        && !c["side"].is_object(),
                None => r.expected == 0,
            },
        "Conversation changed. Reopen knowledge in the selected project."
    );
    Ok(p)
}

fn stored(tx: &Tx, r: &Request) -> Result<Rows> {
    let mut query = tx.0.prepare_cached(
        "SELECT id,body FROM records WHERE collection=?1 AND project=?2
        AND (chat='' OR (chat=?3 AND json_extract(body,'$.branch')=?4))",
    )?;
    Ok(query
        .query_map(params![CARDS, r.project, r.chat, r.branch], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

fn derived_id(project: &str, origin: &str, key: &str) -> String {
    hash(json!([project, origin, key]).to_string())
}

fn observed(row: &Value, sources: &Rows) -> Value {
    let mut view = row.clone();
    // Recovery links are re-authorized on every read. Never serve cached
    // proof from a pinned or manually edited record after its scope changes.
    if row["origin"] == "failure" {
        if let Some(source) = sources.get(s(row, "id")) {
            view["history"] = source["history"].clone();
        }
    }
    let seen = sources
        .get(s(row, "id"))
        .map(|r| (&r["sourceDigest"], &r["source"]));
    let freshness = match seen {
        _ if row["origin"] == "manual" => "manual",
        Some((digest, source)) if digest == &row["sourceDigest"] && source == &row["source"] => {
            "current"
        }
        Some(_) => "stale",
        None => "missing",
    };
    view["freshness"] = json!(freshness);
    if row["origin"] == "file"
        && freshness == "current"
        && let Some(source) = sources.get(s(row, "id"))
    {
        // Attach newly supported manifest hints to an older owner-edited
        // note without rewriting the note or manufacturing a new revision.
        view["signals"] = source["signals"].clone();
    }
    // A comparison exists only on this authorized read. Never retain an
    // additional copy of the source alongside an owner's edited note.
    if freshness == "stale"
        && matches!(s(row, "origin"), "file" | "decision")
        && let Some(source) = sources.get(s(row, "id"))
    {
        view["comparison"] = json!({
            "title":source["title"],"body": source["body"], "line": source["line"], "source": source["source"],
            "digest": source["sourceDigest"]
        });
    }
    view["digest"] = json!(hash(serde_json::to_vec(&(row, seen)).expect("JSON values")));
    view
}

fn refresh(
    tx: &Tx,
    r: &Request,
    rows: &mut Rows,
    sources: &Rows,
    partial: &mut bool,
) -> Result<()> {
    let at = now();
    for (key, source) in sources {
        if r.op == Op::List && source["origin"] != "failure" {
            continue;
        }
        let empty = Value::Null;
        let previous = rows.get(key).unwrap_or(&empty);
        if (previous["sourceDigest"] == source["sourceDigest"]
            && previous["source"] == source["source"]
            && previous["signals"] == source["signals"])
            || yes(previous, "edited")
        {
            continue;
        }
        if previous.is_null() && rows.len() >= 160 {
            *partial = true;
            continue;
        }
        let mut next = source.clone();
        next.as_object_mut().unwrap().remove("history");
        next["id"] = json!(key);
        next["project"] = json!(r.project);
        next["pinned"] = json!(yes(previous, "pinned"));
        next["edited"] = json!(false);
        next["revision"] = json!(n(previous, "revision") + 1);
        next["at"] = json!(at);
        tx.put(CARDS, &next)?;
        rows.insert(key.clone(), next);
    }
    if r.op == Op::List {
        return Ok(());
    }
    tx.put(
        META,
        &json!({"id":r.project,"project":r.project,"at":at,"partial":partial}),
    )
}

fn change(tx: &Tx, r: &Request, rows: &mut Rows, sources: &Rows) -> Result<()> {
    let mut item = if r.op == Op::Save && r.id.is_empty() {
        ensure!(
            r.digest.is_empty() && rows.values().filter(|v| v["origin"] == "manual").count() < 64,
            "Up to 64 manual notes are supported per project."
        );
        json!({"id":id(),"origin":"manual","kind":"note","project":r.project,"edited":false})
    } else {
        let row = rows
            .get(&r.id)
            .context("Refresh the project knowledge list.")?;
        ensure!(
            !yes(row, "hidden") && observed(row, sources)["digest"] == r.digest,
            "This record or its source changed. Refresh before editing."
        );
        row.clone()
    };
    match r.op {
        Op::ReviewSource | Op::UseSource => {
            let source = sources.get(&r.id).context("The source is unavailable.")?;
            // The optimistic digest above covers the note and the current
            // source bytes. Replacing the owner's text is a distinct action.
            ensure!(
                matches!(s(&item, "origin"), "file" | "decision")
                    && (r.op == Op::UseSource || yes(&item, "edited"))
                    && source["origin"] == item["origin"]
                    && (item["sourceDigest"] != source["sourceDigest"]
                        || item["source"] != source["source"]),
                "Review the changed source before updating this entry."
            );
            if r.op == Op::UseSource {
                item["title"] = source["title"].clone();
                item["body"] = source["body"].clone();
                item["edited"] = json!(false);
            }
            for field in ["source", "line", "sourceDigest", "signals", "run"] {
                item[field] = source[field].clone();
            }
        }
        Op::Save => {
            let title = r.title.trim();
            ensure!(
                valid(title, &r.body),
                "Use a single line title up to 100 bytes, text up to 4096 bytes and no credentials or hidden controls."
            );
            item["title"] = json!(title);
            item["body"] = json!(r.body);
            item["pinned"] = json!(r.pinned.context("Choose the pin state.")?);
            item["edited"] = json!(true);
        }
        Op::Pin => item["pinned"] = json!(r.pinned.context("Choose the pin state.")?),
        Op::Remove => {
            if item["origin"] == "manual" {
                tx.remove(CARDS, &r.id)?;
                rows.remove(&r.id);
                return Ok(());
            }
            // Hide this revision only. Discard any user edits and source
            // excerpt rather than keeping a second copy of deleted material.
            if let Some(source) = sources.get(&r.id) {
                item["sourceDigest"] = source["sourceDigest"].clone();
                if source["source"].is_string() {
                    item["source"] = source["source"].clone();
                }
            }
            for key in ["body", "title", "line", "signals"] {
                item.as_object_mut().unwrap().remove(key);
            }
            item["hidden"] = json!(true);
            item["edited"] = json!(false);
            item["pinned"] = json!(false);
        }
        _ => unreachable!(),
    }
    item["at"] = json!(now());
    item["revision"] = json!(n(&item, "revision") + 1);
    tx.put(CARDS, &item)?;
    rows.insert(s(&item, "id").into(), item);
    Ok(())
}

pub(crate) fn dispatch(h: &Harness, r: Request) -> Result<Value> {
    let (p, mut rows, indexed, excluded) = h.write(|tx| {
        let p = authorize(tx, &r)?;
        let indexed = if !yes(&p, "personal") && r.op == Op::Refresh {
            files::indexed(tx, &r.project)?
        } else {
            vec![]
        };
        let rows = stored(tx, &r)?;
        let mut excluded = Vec::new();
        for row in rows.values().filter(|row| row["origin"] == "file") {
            let path = s(row, "source");
            if !files::still_indexed(tx, &r.project, path)? {
                excluded.push(path.to_owned());
            }
        }
        Ok((p, rows, indexed, excluded))
    })?;
    let can_scan = !yes(&p, "personal");
    // Keep the verified root pinned, but never hold a SQLite transaction
    // while reading project files. Recheck authorization and optimistic state.
    let _held = projects::identity::pin(&p)?;
    let (mut sources, mut partial) = if can_scan {
        files::discover(&p, &rows, indexed, &excluded, r.op == Op::Refresh)?
    } else {
        (Rows::new(), false)
    };
    h.write(|tx|{
        let current=authorize(tx,&r)?;
        ensure!(p["folderId"]==current["folderId"] && p["root"]==current["root"]
            && p["personal"]==current["personal"] && stored(tx,&r)?==rows,
            "The project or its knowledge changed. Refresh and retry.");
        for source in sources.values() {
            ensure!(files::still_indexed(tx, &r.project, s(source, "source"))?,
                    "The project index changed. Refresh and retry.");
        }
        history::collect(tx,&r,&rows,&mut sources,&mut partial)?;
        // Never disclose a removed, archived or newly restricted chat source.
        let obsolete=rows.iter().filter(|(key,row)|row["chat"].is_string()&&!sources.contains_key(*key))
            .map(|(key,_)|key.clone()).collect::<Vec<_>>();
        for key in obsolete{
            // Absence can mean an archive, permission change or oversized
            // source. Keep user changes private until this source is eligible
            // again. Removing it from the working set also denies mutations.
            if let Some(row) = rows.remove(&key) {
                if (r.op == Op::Refresh || (r.op == Op::List && row["origin"] == "failure"))
                    && !yes(&row, "edited") && !yes(&row, "pinned") && !yes(&row, "hidden") {
                    tx.remove(CARDS,&key)?;
                }
            }
        }
        match r.op{
            Op::Refresh | Op::List=>refresh(tx,&r,&mut rows,&sources,&mut partial)?,
            _=>change(tx,&r,&mut rows,&sources)?,
        }
        let meta=tx.find(META,&r.project)?.unwrap_or_default();
        let mut items=rows.values().filter(|row|!yes(row,"hidden")).map(|row|observed(row,&sources)).collect::<Vec<_>>();
        items.sort_by_key(|row|std::cmp::Reverse((yes(row,"pinned"),n(row,"at"))));
        Ok(json!({"items":items,"refreshedAt":meta["at"],"canScan":can_scan,"partial":partial||yes(&meta,"partial")}))
    })
}
