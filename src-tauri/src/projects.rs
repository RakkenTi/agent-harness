use crate::{Harness, process, secrets, store::*};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::params;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader, Read},
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::atomic::Ordering,
    time::UNIX_EPOCH,
};

pub(crate) mod identity;
pub(crate) mod sessions;

pub fn canonical_root(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.is_absolute() && path.is_dir(),
        "Choose an existing local project folder"
    );
    let resolved = path.canonicalize()?;
    ensure!(
        resolved.parent().is_some() && !process::display(&resolved).starts_with(r"\\"),
        "Choose a project folder on a local drive."
    );
    ensure!(
        !secrets::private(&resolved.to_string_lossy()),
        "Private directories cannot be opened as projects."
    );
    Ok(resolved)
}
pub fn validate_relative(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && !path.starts_with(['/', '\\', '-'])
            && !path.contains([':', '*', '?', '|', '"', '<', '>'])
            && !path.chars().any(char::is_control)
            && !secrets::private(path),
        "Choose a relative, non-private project path."
    );
    for part in path.split(['\\', '/']) {
        ensure!(
            !part.is_empty()
                && !part.ends_with([' ', '.'])
                && Path::new(part)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_))),
            "Invalid path segment"
        );
        let base = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(' ')
            .to_uppercase();
        let port = base
            .strip_prefix("COM")
            .or_else(|| base.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                matches!(suffix.as_bytes(), [b'0'..=b'9']) || matches!(suffix, "¹" | "²" | "³")
            });
        ensure!(
            !matches!(
                base.as_str(),
                "NUL" | "CON" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
            ) && !port,
            "Device name is not allowed"
        );
    }
    Ok(())
}
pub fn within(root: &Path, path: &str, exists: bool) -> Result<PathBuf> {
    validate_relative(path)?;
    let root = canonical_root(root)?;
    let mut dest = root.clone();
    for part in path.split(['\\', '/']) {
        dest.push(part);
        match fs::symlink_metadata(&dest) {
            Ok(m) => ensure!(
                m.file_attributes() & 0x400 == 0,
                "Links and path redirections require an explicit project link."
            ),
            Err(e) if !exists && e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    ensure!(dest.starts_with(root), "Outside project");
    Ok(dest)
}
// Windows may vary spelling and case between selections. Compare complete
// components so a sibling such as "Game test" is independent of "Game".
pub(crate) fn overlaps(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| PathBuf::from(process::display(p).to_lowercase());
    let (a, b) = (key(a), key(b));
    a.starts_with(&b) || b.starts_with(&a)
}

// Check persisted registrations too. Older profiles could already contain
// intersecting folders, with indexes and credentials for different scopes.
// An exact replaced path is handled by the pinned directory identity.
pub(crate) fn independent_root(tx: &Tx, root: &Path) -> Result<()> {
    crate::storage::independent(tx, root)?;
    for p in tx.list("projects")? {
        let peer = Path::new(s(&p, "root"));
        ensure!(
            peer == root || !overlaps(root, peer),
            "Project folders overlap. Choose separate folders before opening or linking these projects."
        );
    }
    Ok(())
}

pub(crate) fn attachment_source(tx: &Tx, project: &str, input: &Path) -> Result<()> {
    crate::storage::independent(tx, input)?;
    for other in tx.list("projects")? {
        if other["id"] == project || !overlaps(input, Path::new(s(&other, "root"))) {
            continue;
        }
        ensure!(
            linked(tx, project, s(&other, "id"))?,
            "This selection includes another project. Link the projects before attaching it."
        );
        crate::policy::Policy::load(tx, &other, None)?
            .require(crate::policy::Operation::Read, true)?;
    }
    Ok(())
}

pub(crate) fn prepare_edit(tx: &Tx, project: &str) -> Result<()> {
    use crate::policy::{Operation, Policy};
    let mut p = tx.get("projects", project)?;
    let _held = identity::pin(&p)?;
    Policy::load(tx, &p, None)?.require(Operation::IsolatedEdit, false)?;
    crate::integration::ensure_edit_base(Path::new(s(&p, "root")))?;
    if !yes(&p, "git") {
        p["git"] = json!(true);
        tx.put("projects", &p)?;
    }
    Ok(())
}

pub fn add(tx: &Tx, root: &str, profile: &Path) -> Result<Value> {
    let path = canonical_root(Path::new(root))?;
    independent_root(tx, &path)?;
    ensure!(
        !overlaps(&path, profile),
        "Keep project and private profile separate."
    );
    let (_held, folder_id) = identity::identify(&path)?;
    let mut selected = None;
    for mut p in tx
        .list("projects")?
        .into_iter()
        .filter(|p| Path::new(s(p, "root")) == path)
    {
        if p["folderId"] == folder_id {
            selected = Some(p["id"].clone());
            let git = path.join(".git").exists();
            if yes(&p, "git") != git || p["indexError"].is_string() {
                p["git"] = json!(git);
                p["indexError"] = Value::Null;
                p["indexing"] = json!(true);
                tx.put("projects", &p)?;
            }
        } else {
            p["indexError"] = json!(
                "Original folder disconnected. This project's permissions and history stay with the original."
            );
            p["indexing"] = json!(false);
            tx.put("projects", &p)?;
        }
    }
    if let Some(id) = selected {
        return Ok(id);
    }
    let name = path
        .file_name()
        .context("Missing project name")?
        .to_string_lossy();
    let kind = if path.join("project.godot").exists() {
        "Godot"
    } else if path.join("Cargo.toml").exists() {
        "Rust"
    } else if path.join("package.json").exists() {
        "Node"
    } else {
        "Folder"
    };
    let mut p = json!({"id":id(),"name":name,"root":path,"folderId":folder_id,"trusted":false,"permission":1,"at":now(),"kind":kind,"git":path.join(".git").exists(),"indexing":true,"group":""});
    if crate::policy::Policy::load(tx, &p, None)?.require(crate::policy::Operation::Read, true).is_ok() {
        p["extensionMatch"] = json!(crate::plugins::extension_files(&path));
        if kind != "Godot" && crate::roblox::detect(&path) {
            p["kind"] = json!("Roblox");
        }
    }
    tx.put("projects", &p)?;
    Ok(p["id"].clone())
}
#[test]
fn ordinary_comp_paths_and_reserved_port_names() {
    for path in [
        "comp/art.png",
        "src/Comp.rs",
        "lptx/file.md",
        "composition",
        "my/coms.txt",
    ] {
        assert!(validate_relative(path).is_ok(), "{path}");
    }
    for path in [
        "com1/file",
        "LPT9.md",
        "src/COM0",
        "Com².txt",
        "lPt³",
        "com1 .png",
        "AUX.zip",
    ] {
        assert!(validate_relative(path).is_err(), "{path}");
    }
}

#[cfg(test)]
#[test]
fn overlapping_legacy_registrations_cannot_read_the_old_index_or_dispatch() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path().join("home");
    let parent = tmp.path().join("work");
    let nested = parent.join("cards");
    fs::create_dir_all(&nested)?;
    fs::write(
        nested.join("note.txt"),
        "Record visible only inside the child",
    )?;
    let h = Harness::open(&home)?;
    let key = h.write(|tx| add(tx, parent.to_str().unwrap(), h.profile()))?;
    let pid = key.as_str().unwrap();
    let chip = json!({"type":"file","id":"cards/note.txt"});
    h.index(pid)?;
    assert!(h.preview(pid, &chip, "").is_ok());
    assert!(!h.search(pid, "note", 5)?.as_array().unwrap().is_empty());
    // Represent an older profile which already has two intersecting grants.
    let path = canonical_root(&nested)?;
    let (_, folder) = identity::identify(&path)?;
    let sub = id();
    h.write(|tx| {
        tx.put(
            "projects",
            &json!({"id":sub,"root":path,"folderId":folder,"denied":["read"],"permission":2}),
        )
    })?;
    drop(h);
    let h = Harness::open(&home)?;
    for revoke in [true, false] {
        h.write(|tx| {
            let mut p = tx.get("projects", &sub)?;
            p["denied"] = if revoke { json!(["read"]) } else { json!([]) };
            p["permission"] = json!(n(&p, "permission") + 1);
            tx.put("projects", &p)
        })?;
        assert!(h.index(pid).is_err());
        assert!(h.children(pid, "cards", 0, 10).is_err());
        assert!(h.search(pid, "note", 5).is_err());
        assert!(h.preview(pid, &chip, "").is_err());
        assert!(h.import(pid, &nested.join("note.txt")).is_err());
        assert!(
            h.require(pid, crate::policy::Operation::Read, false)
                .is_err()
        );
        assert!(
            h.apply(serde_json::from_value(
                json!({"id":id(),"project":pid,"chat":"test","branch":"main","expected":0,
             "action":{"kind":"send","text":"Read my project."}})
            )?)
            .is_err()
        );
    }
    Ok(())
}

pub fn linked(tx: &Tx, project: &str, target: &str) -> Result<bool> {
    if project == target {
        return Ok(true);
    }
    Ok(tx
        .scoped("links", project, None)?
        .iter()
        .any(|l| l["target"] == target))
}
pub fn link(tx: &Tx, project: &str, target: &str, enabled: bool) -> Result<()> {
    ensure!(project != target, "Choose a different project");
    tx.get("projects", target)?;
    let key = hash(format!("{project}/{target}"));
    if enabled {
        tx.put(
            "links",
            &json!({"id":key,"project":project,"target":target,"at":now()}),
        )?;
    } else {
        tx.remove("links", &key)?;
    }
    let mut p = tx.get("projects", project)?;
    if !enabled {
        crate::policy::invalidate(
            tx,
            project,
            "A project link was revoked. Review the attachments and retry.",
        )?;
        p["permission"] = json!(n(&p, "permission") + 1);
    }
    tx.put("projects", &p)
}

pub fn tree(root: &Path) -> ignore::Walk {
    let mut walk = ignore::WalkBuilder::new(root);
    walk.follow_links(false)
        .git_global(false)
        .git_exclude(false)
        .parents(false)
        .filter_entry(|ent| {
            if ent.depth() == 0 {
                return true;
            }
            let name = ent.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                "target"
                    | "node_modules"
                    | "__pycache__"
                    | "dist"
                    | "vendor"
                    | "build"
                    | "gen"
                    | "coverage"
            ) && !secrets::private(&name)
                && fs::symlink_metadata(ent.path()).is_ok_and(|m| m.file_attributes() & 0x400 == 0)
        });
    walk.build()
}

fn symbols(path: &Path, size: u64) -> String {
    if size > 1024 * 1024
        || !matches!(
            path.extension()
                .and_then(|s| s.to_str())
                .unwrap_or_default(),
            "ts" | "gd"
                | "rs"
                | "py"
                | "tsx"
                | "cpp"
                | "md"
                | "go"
                | "h"
                | "js"
                | "cs"
                | "tscn"
                | "gdshader"
        )
    {
        return String::new();
    }
    let Ok(file) = fs::File::open(path) else {
        return String::new();
    };
    let mut tags = String::new();
    for (i, line) in BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .enumerate()
    {
        let text = line.trim_start();
        if [
            "# ",
            "## ",
            "func ",
            "def ",
            "fn ",
            "pub ",
            "class ",
            "const ",
            "function ",
            "export ",
            "import ",
            "use ",
            "extends ",
            "class_name ",
            "[ext_resource",
            "[node ",
            "enum ",
            "struct ",
            "signal ",
        ]
        .iter()
        .any(|start| text.starts_with(start))
            || text.contains("res://")
        {
            tags.push_str(&format!(
                "{} {}\n",
                i + 1,
                secrets::redact(text).chars().take(180).collect::<String>()
            ));
            if tags.len() > 8192 {
                break;
            }
        }
    }
    tags
}
impl Harness {
    pub fn project(&self, id: &str) -> Result<Value> {
        self.write(|tx| tx.get("projects", id))
    }
    pub fn index(&self, project: &str) -> Result<()> {
        let p = self.require(project, crate::policy::Operation::Read, true)?;
        let _held = identity::pin(&p)?;
        let root = PathBuf::from(s(&p, "root"));
        let old: HashMap<String, (i64, i64)> = {
            let db = self.db()?;
            let mut q = db.prepare("SELECT path,modified,size FROM files WHERE project=?")?;
            q.query_map([project], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut found = HashSet::new();
        let mut modified = false;
        let mut batch = Vec::new();
        let flush = |batch: &mut Vec<(String, i64, i64, String)>| {
            self.write(|tx|{
            let mut upsert=tx.0.prepare_cached("INSERT OR REPLACE INTO files(project,path,modified,size,symbols) VALUES(?,?,?,?,?)")?;
            for (rel,stamp,size,symbol) in batch.drain(..) {upsert.execute(params![project,rel,stamp,size,symbol])?;}
            Ok(())
        })
        };
        for entry in tree(&root).flatten().skip(1) {
            if self.0.stopping.load(Ordering::Acquire) {
                return Ok(());
            }
            let Ok(m) = entry.metadata() else {
                continue;
            };
            if !m.is_dir() && !m.is_file() {
                continue;
            }
            let rel = entry
                .path()
                .strip_prefix(&root)?
                .to_string_lossy()
                .replace('\\', "/");
            if validate_relative(&rel).is_err() {
                continue;
            }
            found.insert(rel.clone());
            let stamp = m
                .modified()
                .ok()
                .and_then(|v| v.duration_since(UNIX_EPOCH).ok())
                .map(|v| v.as_nanos() as i64)
                .unwrap_or(0);
            let size = if m.is_dir() { -1 } else { m.len() as i64 };
            if old.get(&rel) == Some(&(stamp, size)) {
                continue;
            }
            modified = true;
            batch.push((
                rel,
                stamp,
                size,
                if m.is_file() {
                    symbols(entry.path(), m.len())
                } else {
                    String::new()
                },
            ));
            if batch.len() == 128 {
                flush(&mut batch)?;
            }
        }
        flush(&mut batch)?;
        let extension = crate::plugins::extension_files(&root);
        let roblox = p["kind"] != "Godot" && !yes(&p, "personal") && crate::roblox::detect(&root);
        self.write(|tx| {
            for key in old.keys().filter(|k| !found.contains(*k)) {
                tx.0.execute(
                    "DELETE FROM files WHERE project=? AND path=?",
                    params![project, key],
                )?;
            }
            let mut p = tx.get("projects", project)?;
            p["extensionMatch"] = json!(extension);
            if roblox && p["kind"] != "Godot" {
                p["kind"] = json!("Roblox");
            } else if !roblox && p["kind"] == "Roblox" {
                p["kind"] = json!(if root.join("Cargo.toml").exists() {"Rust"} else if root.join("package.json").exists() {"Node"} else {"Folder"});
            }
            p["git"] = json!(root.join(".git").exists());
            p["files"] = json!(found.len());
            p["indexing"] = json!(false);
            p["indexError"] = Value::Null;
            if modified
                || !old.keys().all(|k| found.contains(k))
                || old.len() != found.len()
                || !p["indexed"].is_number()
            {
                p["indexed"] = json!(now());
            }
            tx.put("projects", &p)
        })
    }
    // Listing one directory keeps large indexed game folders out of the WebView.
    pub fn children(
        &self,
        project: &str,
        folder: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Value> {
        self.require(project, crate::policy::Operation::Read, true)?;
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            validate_relative(folder)?;
            format!("{folder}/")
        };
        let db = self.db()?;
        let mut stmt=db.prepare_cached("SELECT path,size FROM files WHERE project=?1 AND substr(path,1,length(?2))=?2 AND instr(substr(path,length(?2)+1),'/')=0 ORDER BY (size<0) DESC, path COLLATE NOCASE,path LIMIT ?3 OFFSET ?4")?;
        let rows=stmt.query_map(params![project,prefix,limit.min(500),offset],|r|{
            let path:String=r.get(0)?;let size:i64=r.get(1)?;
            Ok(json!({"id":path,"label":path,"type":if size<0{"folder"}else{"file"},"size":size}))
        })?.collect::<rusqlite::Result<Vec<Value>>>()?;
        Ok(Value::Array(rows))
    }
    pub fn search(&self, project: &str, query: &str, limit: usize) -> Result<Value> {
        self.require(project, crate::policy::Operation::Read, true)?;
        ensure!(query.len() <= 500, "Shorten the search");
        let db = self.db()?;
        let mut stmt=db.prepare_cached("SELECT path,size,symbols FROM files WHERE project=?1 AND (?2='' OR instr(lower(path),lower(?2)) OR instr(lower(symbols),lower(?2)) OR lower(path) LIKE ?3 ESCAPE '\\') ORDER BY (instr(lower(path),lower(?2))>0) DESC,length(path),path LIMIT ?4")?;
        let mut fuzzy = String::from("%");
        for ch in query.to_lowercase().chars() {
            if "%_\\".contains(ch) {
                fuzzy.push('\\');
            }
            fuzzy.push(ch);
            fuzzy.push('%');
        }
        let rows=stmt.query_map(params![project,query,fuzzy,limit.min(10000)],|r|{
            let path:String=r.get(0)?;let size:i64=r.get(1)?;
            let tags:String=r.get(2)?;
            let symbol=if query.is_empty(){None}else{tags.lines().find(|v|v.to_lowercase().contains(&query.to_lowercase()))};
            Ok(json!({"id":path,"label":path,"type":if size<0{"folder"}else{"file"},"size":size,"symbol":symbol}))
        })?.collect::<rusqlite::Result<Vec<Value>>>()?;
        Ok(json!(rows))
    }
    pub fn preview(&self, project: &str, chip: &Value, query: &str) -> Result<Value> {
        self.write(|tx| resolve(tx, project, chip, query))
    }
}

pub fn contents(path: &Path, range: &str, full: bool, query: &str) -> Result<String> {
    let size = fs::metadata(path)?.len();
    if full {
        ensure!(size <= 1_000_000, "Full file exceeds 1 MB. Select a range.");
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(4 * 1024 * 1024)
        .read_to_end(&mut bytes)?;
    if bytes.contains(&0) {
        return Ok(format!("Binary file · {size} bytes. No text extracted."));
    }
    let text = String::from_utf8_lossy(&bytes);
    if full {
        return Ok(secrets::redact(&text));
    }
    let lines = text.lines().collect::<Vec<_>>();
    let (start, end) = if !range.is_empty() {
        let (a, b) = range
            .trim_start_matches('L')
            .split_once('-')
            .unwrap_or((range, range));
        let a = a.trim_start_matches('L').parse::<usize>()?;
        let b = b.trim_start_matches('L').parse::<usize>()?;
        ensure!(
            a > 0 && b >= a && a <= lines.len() && b - a < 5000,
            "Enter a valid line range, such as 12-40."
        );
        (a - 1, b.min(lines.len()))
    } else {
        let terms = query
            .split_whitespace()
            .filter(|t| t.len() > 3)
            .take(15)
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        let mut first = 0;
        let mut best = 0;
        if !terms.is_empty() {
            for (i, line) in lines.iter().enumerate() {
                let lower = line.to_lowercase();
                let score = terms.iter().filter(|q| lower.contains(*q)).count();
                if score > best {
                    first = i.saturating_sub(12);
                    best = score;
                }
            }
        }
        (first, (first + 80).min(lines.len()))
    };
    let mut out = String::new();
    for (index, line) in lines[start..end].iter().enumerate() {
        out.push_str(&format!("{}  {line}\n", start + index + 1));
        if out.len() > 64000 {
            out = out.chars().take(64000).collect();
            out.push_str("\n… excerpt truncated");
            break;
        }
    }
    Ok(secrets::redact(&out))
}

pub fn resolve(tx: &Tx, project: &str, chip: &Value, query: &str) -> Result<Value> {
    let p = tx.get("projects", project)?;
    crate::policy::Policy::load(tx, &p, None)?.require(crate::policy::Operation::Read, true)?;
    let _held = identity::pin(&p)?;
    let key = s(chip, "id");
    let kind = s(chip, "type");
    if kind != "session" && chip["project"].is_string() {
        ensure!(
            chip["project"] == project,
            "Choose a file from this project."
        );
    }
    let mut out = json!({"type":kind,"id":key,"project":project,"label":key});
    let preview = match kind {
        "session" => {
            let chat = tx.get("chats", key)?;
            let other = s(&chat, "project");
            ensure!(
                linked(tx, project, other)?,
                "Link these projects before referencing a conversation."
            );
            let source = tx.get("projects", other)?;
            crate::policy::Policy::load(tx, &source, None)?
                .require(crate::policy::Operation::Read, true)?;
            let _source = identity::pin(&source)?;
            out["project"] = json!(other);
            out["label"] = chat["title"].clone();
            out["revision"] = chat["revision"].clone();
            let access = crate::connector::reader_scope(tx, &source, &json!({"project":other}))?;
            let messages = tx
                .scoped("messages", other, Some(key))?
                .into_iter()
                .filter(|m| !yes(m, "pluginStatus"))
                .filter(|m| {
                    m["connectorSource"].is_null()
                        || (other == project && crate::connector::may_reuse(m, &access))
                })
                .collect::<Vec<_>>();
            let selected = messages
                .iter()
                .enumerate()
                .filter(|(i, m)| yes(m, "pinned") || *i + 8 >= messages.len())
                .map(|(_, m)| m)
                .collect::<Vec<_>>();
            let text = selected
                .iter()
                .map(|m| {
                    if m["connectorSource"].is_string() {
                        out["connectorSource"] = m["connectorSource"].clone();
                    }
                    format!(
                        "{}: {}",
                        s(m, "role"),
                        s(m, "text").chars().take(2000).collect::<String>()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            out["preview"] = json!(text);
            out["snapshot"] = json!(hash(&text));
            sessions::excerpt(tx, project, &mut out, &selected)?;
            return Ok(out);
        }
        "file" | "folder" => {
            let path = within(Path::new(s(&p, "root")), key, true)?;
            if path.is_dir() {
                out["type"] = json!("folder");
                tree(&path)
                    .flatten()
                    .skip(1)
                    .take(200)
                    .filter_map(|entry| {
                        entry
                            .path()
                            .strip_prefix(&path)
                            .ok()
                            .map(|p| p.display().to_string())
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                out["range"] = chip["range"].clone();
                out["full"] = chip["full"].clone();
                let kind = crate::artifacts::mime(&path);
                if kind == "text/plain" {
                    contents(&path, s(chip, "range"), yes(chip, "full"), query)?
                } else {
                    out["mime"] = json!(kind);
                    out["digest"] = json!(crate::artifacts::digest(&path)?);
                    crate::artifacts::extract(&path, kind)?
                }
            }
        }
        "attachment" => {
            let artifact = tx.get("artifacts", key)?;
            ensure!(
                artifact["project"] == project && !yes(&artifact, "expired"),
                "Select an available attachment in this project."
            );
            for k in ["mime", "digest", "label", "size"] {
                out[k] = artifact[k].clone();
            }
            s(&artifact, "preview").to_owned()
        }
        _ => bail!("Unknown attachment type"),
    };
    out["preview"] = json!(preview);
    out["snapshot"] = json!(hash(&preview));
    Ok(out)
}

#[cfg(test)]
mod first_edit {
    use super::*;
    use crate::integration::{baseline, git, isolate};

    fn register(h: &Harness, root: &Path) -> Result<String> {
        let key = h.write(|tx| add(tx, root.to_str().unwrap(), h.profile()))?;
        Ok(key.as_str().unwrap().to_owned())
    }

    fn send(h: &Harness, project: &str, access: &str) -> Result<Value> {
        h.apply(serde_json::from_value(json!({
            "id":id(),"project":project,"chat":id(),"branch":id(),"expected":0,
            "action":{"kind":"send","text":"Create a new icon","options":{"access":access,"mode":"auto"}}
        }))?)
    }

    #[test]
    fn automatic_question_uses_one_reader_without_preparing_edits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("New project");
        fs::create_dir(&root)?;
        let h = Harness::open(&dir.path().join("profile"))?;
        let project = register(&h, &root)?;
        h.set_trust(&project, 1, true)?;
        h.apply(serde_json::from_value(json!({
            "id":id(),"project":project,"chat":id(),"branch":id(),"expected":0,
            "action":{"kind":"send","text":"Inspect the project and identify its development conventions, integration, playtesting workflow and publishing requirements. Explain which integrations are available and which require additional configuration. Keep your investigation brief. Do not modify files, launch the engine, publish anything or delegate to other workers.",
                "options":{"access":"write","mode":"auto"}}
        }))?)?;
        let state = h.snapshot()?;
        assert_eq!(state["tasks"][0]["role"], "assistant");
        assert_eq!(state["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(state["runs"][0]["options"]["access"], "read");
        assert!(!yes(&state["runs"][0], "editing"));
        assert!(!root.join(".git").exists());
        Ok(())
    }

    #[test]
    fn automatic_edit_can_start_in_a_new_folder_and_reuse_its_baseline() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("New project");
        fs::create_dir(&root)?;
        let h = Harness::open(&dir.path().join("profile"))?;
        let p = register(&h, &root)?;
        assert!(send(&h, &p, "write").is_err());
        h.set_trust(&p, 1, true)?;
        send(&h, &p, "read")?;
        assert!(!root.join(".git").exists());
        send(&h, &p, "write")?;
        assert!(yes(&h.project(&p)?, "git"));
        // Use an explicit project identity even on a clean machine with no global Git profile.
        git(&root, &["config", "--local", "user.name", "Test owner"])?;
        git(&root, &["config", "--local", "user.email", "owner@example.invalid"])?;
        let base = baseline(&root)?;
        let mut tree = isolate(
            &root,
            &dir.path().join("workers"),
            "one",
            &base,
            &["icon.png".into()],
        )?;
        assert_eq!(git(&tree.path, &["rev-parse", "HEAD"])?.trim(), base.sha);
        send(&h, &p, "write")?;
        assert_eq!(baseline(&root)?.sha, base.sha);
        fs::write(tree.path.join("icon.png"), b"sample output")?;
        let patch = crate::integration::collect(&mut tree)?;
        let candidate =
            crate::integration::prepare(&root, &dir.path().join("workers"), "verify", &[patch])?;
        crate::integration::integrate(&candidate, "Add output", &candidate.tree)?;
        assert_eq!(fs::read(root.join("icon.png"))?, b"sample output");
        assert_eq!(git(&root, &["log", "-1", "--format=%an <%ae>"])?.trim(),
            "Test owner <owner@example.invalid>");
        assert!(git(&root, &["remote"])?.is_empty());
        Ok(())
    }

    #[test]
    fn trusted_edit_preserves_preexisting_files_and_staging() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let h = Harness::open(&dir.path().join("profile"))?;
        for staged in [false, true] {
            let root = dir.path().join(if staged { "staged" } else { "loose" });
            fs::create_dir(&root)?;
            fs::write(root.join("draft.txt"), "keep me")?;
            if staged {
                git(&root, &["init", "-q", "-b", "feature"])?;
                git(&root, &["add", "draft.txt"])?;
            }
            let p = register(&h, &root)?;
            h.set_trust(&p, 1, true)?;
            send(&h, &p, "write")?;
            assert!(git(&root, &["ls-tree", "HEAD"])?.is_empty());
            assert_eq!(
                git(&root, &["diff", "--cached", "--name-only"])?.trim(),
                if staged { "draft.txt" } else { "" }
            );
            assert_eq!(fs::read_to_string(root.join("draft.txt"))?, "keep me");
            if staged {
                assert_eq!(baseline(&root)?.branch, "refs/heads/feature");
            }
        }
        Ok(())
    }

    #[test]
    fn real_repo_added_after_registration_is_reused_but_parent_is_never_used() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let h = Harness::open(&dir.path().join("profile"))?;
        let root = dir.path().join("outer");
        let child = root.join("child");
        fs::create_dir_all(&child)?;
        let p = register(&h, &root)?;
        h.set_trust(&p, 1, true)?;
        git(&root, &["init", "-q"])?;
        git(
            &root,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=test@localhost",
                "commit",
                "--allow-empty",
                "-m",
                "original",
            ],
        )?;
        let before = baseline(&root)?;
        send(&h, &p, "write")?;
        assert!(yes(&h.project(&p)?, "git"));
        let other = Harness::open(&dir.path().join("other"))?;
        let sub = register(&other, &child)?;
        other.set_trust(&sub, 1, true)?;
        assert!(send(&other, &sub, "write").is_err());
        assert!(!child.join(".git").exists());
        assert_eq!(baseline(&root)?.sha, before.sha);
        Ok(())
    }
}
