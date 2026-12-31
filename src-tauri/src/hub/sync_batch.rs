//! One reviewed transfer, one reservation and a sealed recovery copy for all
//! selected ordinary files. Keep handles exclusive across every write and rollback.
use super::*;
use crate::store::Tx;
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

const MAX: usize = 4 * 1024 * 1024;
const CAP: &str = "asset-batch-v1";
const BAD: &str = "Choose up to 64 distinct existing files, at most 4 MiB total.";
const BACKUP: &str =
    "No intact backup for this receipt, selected project and device. Check the original profile.";

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Command {
    Capture {
        project: String,
        paths: Vec<String>,
    },
    Offer {
        project: String,
        paths: Vec<String>,
        bases: Vec<String>,
        work: String,
        fence: u64,
        target: String,
        proof: Option<String>,
    },
    Receive {
        project: String,
        paths: Vec<String>,
        id: String,
        proof: Option<String>,
    },
    Inspect {
        project: String,
        paths: Vec<String>,
        id: String,
    },
    Restore {
        project: String,
        paths: Vec<String>,
        id: String,
        proof: Option<String>,
    },
}

fn names(paths: &[String]) -> Result<()> {
    let mut seen = HashSet::new();
    ensure!((1..=64).contains(&paths.len()), BAD);
    for path in paths {
        file::validate_name(path)?;
        ensure!(seen.insert(path.to_ascii_lowercase()), BAD);
    }
    Ok(())
}

pub(super) fn manifest(files: &[Value]) -> Result<Value> {
    let mut size = 0;
    let mut paths = Vec::new();
    let mut clean = Vec::new();
    for f in files {
        let n = f["bytes"].as_u64().context(INVALID)?;
        ensure!(
            (1..=MAX as u64).contains(&n)
                && sha(s(f, "baseSha256"))
                && sha(s(f, "sha256"))
                && f["baseSha256"] != f["sha256"],
            INVALID
        );
        size += n;
        ensure!(size <= MAX as u64, BAD);
        paths.push(s(f, "path").to_owned());
        clean.push(pick(f, "path baseSha256 sha256 bytes"));
    }
    names(&paths)?;
    Ok(Value::Array(clean))
}

fn inspect(path: &str, bytes: &[u8], a: &Account) -> Result<()> {
    ensure!(!bytes.is_empty() && bytes.len() <= MAX, BAD);
    crate::secrets::inspect(bytes)?;
    ensure!(
        !bytes
            .windows(a.token.len())
            .any(|v| v == a.token.as_bytes()),
        INVALID
    );
    let extension = path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let signature = match extension.as_str() {
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "glb" => bytes.starts_with(b"glTF\x02\0\0\0"),
        "ogg" => bytes.starts_with(b"OggS"),
        "wav" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE"),
        "webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        _ => {
            let t = std::str::from_utf8(bytes).context(INVALID)?;
            check(t, 256 * 1024)?;
            ensure!(
                bytes.len() <= 256 * 1024
                    && !t.trim().is_empty()
                    && t.chars()
                        .all(|c| (!c.is_control() || matches!(c, '\r' | '\n' | '\t'))
                            && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
                "Use nonempty UTF-8 text up to 256 KiB without hidden controls."
            );
            true
        }
    };
    ensure!(signature, "The asset signature and extension differ.");
    Ok(())
}

struct Local {
    pinned: file::Pinned,
    data: Vec<u8>,
    digest: String,
}
fn select(
    tx: &Tx,
    a: &Account,
    project: &str,
    paths: &[String],
    access: Access,
) -> Result<Vec<Local>> {
    names(paths)?;
    let mut remaining = MAX;
    let mut rows = Vec::new();
    for path in paths {
        let selection = Selection {
            project: project.into(),
            path: path.clone(),
        };
        let mut pinned = file::open(tx, a, &selection, access)?;
        let mut data = Vec::new();
        (&mut pinned.handle)
            .take(remaining as u64 + 1)
            .read_to_end(&mut data)?;
        remaining = remaining.checked_sub(data.len()).context(BAD)?;
        if access != Access::Recovery {
            inspect(path, &data, a)?;
            if access == Access::Share {
                file::sharable(&String::from_utf8_lossy(&data), &pinned.root, tx.1)?;
            }
        }
        rows.push(Local {
            pinned,
            digest: hash(&data),
            data,
        });
    }
    Ok(rows)
}
fn preview(path: &str, data: &[u8]) -> Value {
    if file::binary(path) {
        Value::Null
    } else {
        json!(std::str::from_utf8(data).ok())
    }
}
fn enabled(peer: &Value) -> bool {
    editing(peer)
        && peer["capabilities"]
            .as_array()
            .is_some_and(|v| v.iter().any(|c| c == CAP))
}
fn binding(a: &Account, rows: &[Local], context: &Value) -> Result<String> {
    Ok(hash(serde_json::to_vec(&(
        &a.token,
        context,
        rows.iter()
            .map(|r| (&r.pinned.scope, &r.digest))
            .collect::<Vec<_>>(),
    ))?))
}
fn sender(
    tx: &Tx,
    project: &str,
    paths: &[String],
    rows: &[Local],
    work: &str,
    fence: u64,
    alias: &str,
) -> Result<()> {
    // A remote completed flag alone cannot turn an unrelated local file into a deliverable.
    let owned = tx.scoped("runs", project, None)?.into_iter().any(|r| {
        let hub = &r["options"]["hub"];
        hub["work"] == work
            && hub["fence"] == fence
            && hub["edit"]["alias"] == alias
            && hub["edit"]["project"] == project
            && r["hubStages"].is_object()
            && r["technical"] == "verified"
            && r["commit"].is_string()
            && paths.iter().zip(rows).all(|(p, f)| {
                r["reviewedAssets"][p.as_str()] == f.digest
                    && hub["edit"]["paths"]
                        .as_array()
                        .is_some_and(|v| v.iter().any(|x| x == p))
            })
    });
    ensure!(
        owned,
        "Only unchanged files from the verified local Hub commit can be shared."
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    meta: Value,
    scopes: Vec<String>,
    originals: Vec<String>,
}
fn stable(v: &Value) -> Value {
    let mut out = pick(v, "id work fence source target project");
    out["files"] = v["files"].clone();
    out
}
fn copy_path(root: &Path, id: &str) -> Result<PathBuf> {
    ensure!(key(id), INVALID);
    Ok(root.join(format!("hub-batch-{id}.bin")))
}
fn load(
    root: &Path,
    id: &str,
    a: &Account,
    paths: &[String],
    rows: &[Local],
) -> Result<(Value, Vec<Vec<u8>>)> {
    let f = File::options()
        .read(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(copy_path(root, id)?)
        .context(BACKUP)?;
    let m = f.metadata()?;
    ensure!(
        m.is_file() && m.file_attributes() & 0x400 == 0 && m.len() <= TRANSFER_LIMIT as u64,
        BACKUP
    );
    let mut bytes = Vec::new();
    f.take(TRANSFER_LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    let saved: Saved = serde_json::from_slice(&crate::storage::private::dpapi(&bytes, false)?)?;
    let meta = saved.meta;
    ensure!(
        meta["id"] == id
            && meta["target"] == a.id
            && saved.originals.len() == rows.len()
            && saved.scopes.len() == rows.len()
            && meta["files"]
                .as_array()
                .is_some_and(|v| v.len() == rows.len()),
        BACKUP
    );
    let mut originals = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let before = B64.decode(&saved.originals[i]).context(BACKUP)?;
        let f = &meta["files"][i];
        ensure!(
            saved.scopes[i] == row.pinned.scope
                && f["path"] == paths[i]
                && hash(&before) == f["baseSha256"],
            BACKUP
        );
        inspect(&paths[i], &before, a)?;
        originals.push(before);
    }
    Ok((meta, originals))
}

fn protect(
    root: &Path,
    id: &str,
    a: &Account,
    paths: &[String],
    rows: &[Local],
    meta: &Value,
) -> Result<()> {
    let dest = copy_path(root, id)?;
    if !dest.try_exists()? {
        ensure!(
            rows.iter()
                .enumerate()
                .all(|(i, row)| meta["files"][i]["baseSha256"] == row.digest),
            CONFLICT
        );
        let saved = Saved {
            meta: meta.clone(),
            scopes: rows.iter().map(|v| v.pinned.scope.clone()).collect(),
            originals: rows.iter().map(|v| B64.encode(&v.data)).collect(),
        };
        let sealed = crate::storage::private::dpapi(&serde_json::to_vec(&saved)?, true)?;
        let mut temporary = tempfile::NamedTempFile::new_in(root)?;
        temporary.write_all(&sealed)?;
        temporary.as_file().sync_all()?;
        drop(temporary.persist_noclobber(&dest)?);
    }
    ensure!(load(root, id, a, paths, rows)?.0 == *meta, BACKUP);
    Ok(())
}

fn install(rows: &mut [Local], contents: &[Vec<u8>], guard: impl Fn() -> Result<()>) -> Result<()> {
    ensure!(rows.len() == contents.len(), INVALID);
    let mut attempted = vec![];
    let write = (|| -> Result<()> {
        for (i, row) in rows.iter_mut().enumerate() {
            guard()?;
            if row.data != contents[i] {
                attempted.push(i);
                file::replace(&mut row.pinned.handle, &contents[i])?;
            }
        }
        guard()
    })();
    if let Err(error) = write {
        let mut failures = 0;
        for i in attempted.into_iter().rev() {
            let row = &mut rows[i];
            if file::replace(&mut row.pinned.handle, &row.data).is_err() {
                failures += 1;
            }
        }
        ensure!(
            failures == 0,
            "Rollback incomplete. Keep the reservation and inspect the protected originals."
        );
        bail!("Batch cancelled and local files restored. {error}");
    }
    Ok(())
}

fn incoming(row: &Value, a: &Account, id: &str, paths: &[String]) -> Result<(Value, Vec<Vec<u8>>)> {
    let meta = metadata(row)?;
    ensure!(
        meta["target"] == a.id
            && meta["id"] == id
            && matches!(s(&meta, "status"), "offered" | "reserved")
            && meta["files"]
                .as_array()
                .is_some_and(|v| v.len() == paths.len()),
        INVALID
    );
    let mut data = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let entry = &row["files"][i];
        let raw = B64.decode(s(entry, "data")).context(INVALID)?;
        ensure!(
            entry["path"] == *path && entry["bytes"] == raw.len() && entry["sha256"] == hash(&raw),
            INVALID
        );
        inspect(path, &raw, a)?;
        data.push(raw);
    }
    Ok((stable(&meta), data))
}

pub(super) fn run(
    h: &crate::Harness,
    a: &Account,
    command: Command,
    slot: &Mutex<Option<Review>>,
    state: impl Fn() -> Result<Value>,
    transfer: impl Fn(Value) -> Result<Value>,
) -> Result<Value> {
    let root = h.profile();
    let ready = || -> Result<Value> {
        let v = state()?;
        ensure!(
            v["bundleProtocol"] == 1 && enabled(&v["self"]),
            "Enable reviewed file batches and sync with a compatible private Hub first."
        );
        Ok(v)
    };
    let restore = matches!(command, Command::Restore { .. });
    match command {
        Command::Capture { project, paths } => {
            let rows = h.write(|tx| select(tx, a, &project, &paths, Access::Inspect))?;
            Ok(json!({"bases":rows.iter().map(|r|&r.digest).collect::<Vec<_>>()}))
        }
        Command::Offer {
            project,
            paths,
            bases,
            work,
            fence,
            target,
            proof,
        } => {
            names(&paths)?;
            ensure!(
                paths.len() == bases.len() && bases.iter().all(|b| sha(b)),
                BAD
            );
            let v = ready()?;
            let w = outbound(&v, a, &work, fence, &target)?;
            let alias = s(w, "project");
            ensure!(
                v["devices"]
                    .as_array()
                    .is_some_and(|ds| ds.iter().any(|d| d["id"] == target && enabled(d))),
                "Enable reviewed batches on the receiving computer."
            );
            let rows = h.write(|tx| {
                let rows = select(tx, a, &project, &paths, Access::Share)?;
                sender(tx, &project, &paths, &rows, &work, fence, alias)?;
                Ok(rows)
            })?;
            let mut files = rows
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    json!({"path":paths[i],"baseSha256":bases[i],
                "sha256":row.digest,"bytes":row.data.len()})
                })
                .collect::<Vec<_>>();
            let clean = manifest(&files)?;
            let request = hash(serde_json::to_vec(&(
                &a.id, &work, fence, &target, alias, &clean,
            ))?);
            if let Some(proof) = approval(slot, proof, binding(a, &rows, &json!(request))?)? {
                for (i, row) in rows.iter().enumerate() {
                    files[i]["after"] = preview(&paths[i], &row.data);
                }
                return Ok(json!({"proof":proof,"project":alias,"files":files}));
            }
            for (i, row) in rows.iter().enumerate() {
                files[i]["data"] = json!(B64.encode(&row.data));
            }
            drop(rows);
            let receipt = metadata(&transfer(
                json!({"kind":"send","requestId":request,"work":work,
                "target":target,"fence":fence,"files":files}),
            )?)?;
            ensure!(
                receipt["source"] == a.id
                    && receipt["target"] == target
                    && receipt["work"] == work
                    && receipt["fence"] == fence
                    && receipt["project"] == alias
                    && receipt["files"] == clean,
                INVALID
            );
            Ok(pick(&receipt, "id status"))
        }
        Command::Inspect { project, paths, id } => {
            let rows = h.write(|tx| select(tx, a, &project, &paths, Access::Recovery))?;
            let (meta, originals) = load(root, &id, a, &paths, &rows)?;
            let mut files = meta["files"].clone();
            for (i, row) in rows.iter().enumerate() {
                files[i]["current"] = json!(row.digest);
                files[i]["before"] = preview(&paths[i], &originals[i]);
            }
            Ok(json!({"files":files,"project":meta["project"]}))
        }
        Command::Receive {
            project,
            paths,
            id,
            proof,
        }
        | Command::Restore {
            project,
            paths,
            id,
            proof,
        } => {
            names(&paths)?;
            ensure!(key(&id), INVALID);
            let v = ready()?;
            let rows = h.write(|tx| select(tx, a, &project, &paths, Access::Inspect))?;
            let has_copy = copy_path(root, &id)?.try_exists()?;
            let saved = if has_copy {
                Some(load(root, &id, a, &paths, &rows)?)
            } else {
                None
            };
            let (meta, contents) = if restore {
                saved.clone().context(BACKUP)?
            } else {
                let remote = transfer(json!({"kind":"fetch","id":id,"preview":1}))?;
                incoming(&remote, a, &id, &paths)?
            };
            ensure!(saved.as_ref().is_none_or(|(m, _)| m == &meta), BACKUP);
            let context = json!({"meta":meta,"restore":restore});
            let identity = binding(a, &rows, &context)?;
            let mut display = meta["files"].clone();
            let mut conflict = false;
            let mut already = true;
            for (i, row) in rows.iter().enumerate() {
                let f = &mut display[i];
                let at_base = f["baseSha256"] == row.digest;
                let at_target = f["sha256"] == row.digest && has_copy;
                let invalid = !(at_base || at_target);
                conflict |= invalid;
                already &= if restore { at_base } else { at_target };
                f["conflict"] = json!(invalid);
                f["before"] = preview(&paths[i], &row.data);
                f["after"] = preview(&paths[i], &contents[i]);
                f["current"] = json!(row.digest);
            }
            if let Some(proof) = approval(slot, proof, identity.clone())? {
                return Ok(
                    json!({"proof":proof,"files":display,"project":meta["project"],
                    "source":meta["source"],"conflict":conflict,"already":already}),
                );
            }
            ensure!(!conflict, CONFLICT);
            drop(rows);
            ensure!(
                v["self"]["status"] == "idle"
                    || v["transfers"].as_array().is_some_and(|ts| ts
                        .iter()
                        .any(|t| t["id"] == id && t["status"] == "reserved")),
                "Wait for an idle device."
            );
            let started = Deadline::start();
            let op = if restore { "restore" } else { "fetch" };
            let lease = transfer(json!({"kind":op,"id":id}))?;
            ensure!(stable(&metadata(&lease)?) == meta, STALE);
            if !restore {
                ensure!(incoming(&lease, a, &id, &paths)?.1 == contents, STALE);
            }
            guarded(&lease, started)?;
            h.write(|tx| {
                let mut rows = select(tx, a, &project, &paths, Access::Apply)?;
                ensure!(binding(a, &rows, &context)? == identity, CONFLICT);
                protect(root, &id, a, &paths, &rows, &meta)?;
                install(&mut rows, &contents, || guarded(&lease, started))
            })?;
            let status = if restore { "restored" } else { "applied" };
            let ack = transfer(json!({"kind":"resolve","id":id,"status":status})).context(
                "Local batch verified. Sync and check the receipt before repeating this action.",
            )?;
            ensure!(
                ack["status"] == status && stable(&metadata(&ack)?) == meta,
                INVALID
            );
            Ok(pick(&ack, "id status"))
        }
    }
}

#[cfg(test)]
#[test]
fn batch_guards_rollback_partial_writes_and_refuse_unsafe_content() -> Result<()> {
    use super::tests::{BEFORE, TARGET, account, fixture};
    let a = account(TARGET);
    assert!(names(&["readme.md".into(), "README.md".into()]).is_err());
    assert!(inspect("a.png", b"not an image", &a).is_err());
    assert!(inspect("a.md", a.token.as_bytes(), &a).is_err());
    fixture(BEFORE, |h, path| {
        let next = path.with_file_name("next.txt");
        std::fs::write(&next, "second")?;
        h.write(|tx| {
            let mut rows = select(
                tx,
                &a,
                "local",
                &["doc.md".into(), "next.txt".into()],
                Access::Apply,
            )?;
            let count = std::cell::Cell::new(0);
            let result = install(&mut rows, &[b"edited".to_vec(), b"other".to_vec()], || {
                count.set(count.get() + 1);
                ensure!(count.get() < 3, "Expiry");
                Ok(())
            });
            assert!(result.is_err());
            assert_eq!(count.get(), 3);
            Ok(())
        })?;
        assert_eq!(std::fs::read_to_string(path)?, BEFORE);
        assert_eq!(std::fs::read_to_string(next)?, "second");
        Ok(())
    })
}
