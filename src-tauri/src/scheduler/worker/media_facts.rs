//! Local observations only. These receipts cannot authorize work, attest to
//! asset quality, replace a decoder check or confer another worker's access.
use super::*;
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek};

pub(super) fn host_scope(j: &Job) -> String {
    hash(
        json!([
            "media-host-v1",
            j.project["id"],
            j.project["folderId"],
            j.project["permission"],
            j.project["plugins"],
            j.run["id"],
            j.run["chat"],
            j.run["branch"],
            j.run["pluginPin"],
            j.run["revision"],
            j.run["sessionReads"],
            j.project["connectorRevision"],
            j.project["connectorGrant"],
            j.task["denied"],
            j.attempt["providerLane"]
        ])
        .to_string(),
    )
}

// A Retry rotates the worker ID. Bind facts to the immutable assignment and
// retained tree instead. Never transfer them to another task or checkout.
fn assignment(
    j: &Job,
    work: &WorkerTree,
    setup: &Value,
    dependencies: &Value,
    folder: &str,
) -> String {
    hash(
        json!([
            "media-files-v1",
            setup["scope"],
            setup["scene"],
            setup["movie"],
            setup["blender"],
            setup["encoder"]["identity"],
            j.task["id"],
            j.task["revision"],
            j.task["objective"],
            j.task["criteria"],
            j.task["paths"],
            j.task["outputs"],
            work.base.sha,
            work.base.instructions,
            folder,
            dependencies
        ])
        .to_string(),
    )
}

pub(super) struct Index {
    receipt: Value,
    source: String,
    files: Value,
}

impl Index {
    pub(super) fn prepare(
        h: &Harness,
        j: &Job,
        work: &WorkerTree,
        mut receipt: Value,
    ) -> Result<Self> {
        let (_pin, folder) = projects::identity::identify(&projects::canonical_root(&work.path)?)?;
        h.write(|tx| {
            let actor=j.check(tx)?;
            let mut dependencies=Vec::new();
            for key in actor["dependencies"].as_array().into_iter().flatten() {
                let Some(key)=key.as_str() else {continue};
                let dep=tx.get("tasks",key)?;
                ensure!(dep["run"]==j.run["id"] && dep["project"]==j.project["id"] && dep["status"]=="completed",
                    "Recheck changed media inputs before continuing.");
                dependencies.push(json!([key,dep["revision"],dep["patch"]["tree"],dep["patch"]["digest"]]));
            }
            let key=assignment(j,work,&receipt,&json!(dependencies),&folder);
            receipt["assignment"]=json!(key);
            let mut index=Self{receipt,source:String::new(),files:Value::Null};
            if n(&actor,"attempts")>1 {
                let previous:Option<Value>=tx.0.query_row(
                    "SELECT body FROM records WHERE collection='attempts' AND project=?1 AND chat=?2
                     AND json_extract(body,'$.run')=?3 AND json_extract(body,'$.task')=?4
                     AND json_extract(body,'$.mediaSetup.assignment')=?5
                     AND json_type(body,'$.mediaRetained')='object'
                     AND json_extract(body,'$.status') IN ('failed','blocked','interrupted','paused')
                     ORDER BY rowid DESC LIMIT 1",
                    params![s(&j.project,"id"),s(&j.task,"chat"),s(&j.run,"id"),s(&j.task,"id"),key],
                    |r| r.get(0)).optional()?;
                if let Some(record)=previous {
                    index.source=s(&record,"id").to_owned();
                    index.files=record["mediaRetained"].clone();
                }
            }
            let mut row=tx.get("attempts",s(&j.attempt,"id"))?;
            row["mediaSetup"]=index.receipt.clone();
            tx.put("attempts",&row)?;
            Ok(index)
        })
    }

    // Only after a failed native turn has exited. Keep this best-effort and
    // bounded. Never delay cancellation or turn a failed job into a success.
    pub(super) fn remember(&self, h: &Harness, j: &Job, work: &WorkerTree) -> Result<()> {
        let mut files = json!({});
        let mut remaining = 32 * 1024 * 1024;
        for path in work
            .paths
            .iter()
            .filter(|p| crate::partials::asset(p) && !secrets::confidential_file(p))
            .take(12)
        {
            h.write(|tx| j.check(tx))?;
            let Ok(file) = projects::within(&work.path, path, true) else {
                continue;
            };
            if let Some(value) = self.observe(&file, remaining)? {
                remaining -= value["bytes"].as_u64().unwrap();
                files[hash(path)] = value;
            }
        }
        if files == json!({}) {
            return Ok(());
        }
        h.write(|tx| {
            j.check(tx)?;
            let mut row = tx.get("attempts", s(&j.attempt, "id"))?;
            if row["mediaSetup"]["assignment"] == self.receipt["assignment"] {
                row["mediaRetained"] = files;
                tx.put("attempts", &row)?;
            }
            Ok(())
        })
    }

    fn observe(&self, file: &Path, limit: u64) -> Result<Option<Value>> {
        let Some((mut reader, stamp)) = codex::inventory::identify(file) else {
            return Ok(None);
        };
        let bytes = reader.metadata()?.len();
        if bytes > limit {
            return Ok(None);
        }
        let mut header = [0u8; 24];
        let count = bytes.min(header.len() as u64) as usize;
        reader.read_exact(&mut header[..count])?;
        reader.rewind()?;
        let mut sha = Sha256::new();
        ensure!(
            std::io::copy(&mut reader, &mut sha)? == bytes,
            "Retained output changed."
        );
        let mut report = json!({"stamp":hash(serde_json::to_vec(&stamp)?),"bytes":bytes,
            "sha256":format!("{:x}",sha.finalize())});
        // Header-level observations deliberately avoid decoding untrusted
        // content in the supervisor. No arbitrary metadata or strings copied.
        if count == 24 && &header[..16] == b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" {
            let width = u32::from_be_bytes(header[16..20].try_into()?);
            let height = u32::from_be_bytes(header[20..24].try_into()?);
            if width > 0 && height > 0 {
                report["pngHeader"] = json!([width, height]);
            }
        }
        Ok(Some(report))
    }

    pub(super) fn lookup(&self, path: &str, file: &Path) -> Option<Value> {
        let fact = &self.files[hash(path)];
        if !fact.is_object() || self.source.is_empty() || secrets::confidential_file(path) {
            return None;
        }
        let (_held, stamp) = codex::inventory::identify(file)?;
        if fact["stamp"] != hash(serde_json::to_vec(&stamp).ok()?) {
            return None;
        }
        let mut result = json!({"path":path,"bytes":fact["bytes"],"sha256":fact["sha256"],
            "empty":false,"observedAfterAttempt":self.source});
        if !fact["pngHeader"].is_null() {
            result["pngHeader"] = fact["pngHeader"].clone();
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn setup_scope_and_retained_file_reuse_require_the_same_checkout_grant_inputs_and_tools()
    -> Result<()> {
        let temp = tempfile::tempdir()?;
        let h = Harness::open(&temp.path().join("profile"))?;
        let root = temp.path().join("project");
        fs::create_dir(&root)?;
        let pid = h.write(|tx| projects::add(tx, root.to_str().unwrap(), h.profile()))?;
        h.set_trust(pid.as_str().unwrap(), 1, true)?;
        let active=h.write(|tx| {
            let p=tx.get("projects",pid.as_str().unwrap())?;
            let mut run=json!({"project":pid,"permission":p["permission"],"id":"run","chat":"chat","branch":"b","mode":"swarm","status":"queued","revision":1,"editing":true});
            // Match real dispatch. An unbound legacy run gains a new read
            // scope on Retry, which correctly invalidates previous facts.
            crate::projects::sessions::bind(tx,&mut run)?;
            tx.put("runs",&run)?;
            tx.put("tasks",&json!({"id":"poster","run":"run","project":pid,"chat":"chat","branch":"b","worker":"original","at":now(),"role":"implementer","objective":"Blender still","revision":1,"paths":["poster.png"],"dependencies":[],"status":"queued","number":1}))?;
            queue::claim(tx,0)?.context("missing worker")
        })?;
        let checkout = temp.path().join("tree");
        fs::create_dir(&checkout)?;
        let file = projects::within(&checkout, "poster.png", false)?;
        let bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x34\0\0\0\x56PRIVATE";
        fs::write(&file, bytes)?;
        let work = WorkerTree {
            path: checkout.clone(),
            folder: temp.path().into(),
            paths: vec!["poster.png".into()],
            base: Baseline {
                repo: root,
                branch: "b".into(),
                sha: "a".repeat(40),
                instructions: "test".into(),
                dirty: vec![],
                worktrees: String::new(),
            },
        };
        let setup = json!({"scope":host_scope(&active),"blender":{"identity":"test"}});
        let index = Index::prepare(&h, &active, &work, setup.clone())?;
        assert!(index.lookup("poster.png", &file).is_none());
        index.remember(&h, &active, &work)?;
        h.finish(&active, Err(anyhow::anyhow!("stopped for fixture")))?;
        assert!(index.remember(&h, &active, &work).is_err());
        let retry = h.write(|tx| {
            let mut r = tx.get("runs", "run")?;
            plan::control(tx, &active.project, &mut r, Some("poster"), "retry")?;
            queue::claim(tx, 0)?.context("missing retry")
        })?;
        assert_ne!(active.task["worker"], retry.task["worker"]);
        assert_eq!(host_scope(&active), host_scope(&retry));
        let mut other = retry.clone();
        other.project["permission"] = json!(88);
        assert_ne!(host_scope(&active), host_scope(&other));
        let key =
            |dep: &str, folder: &str| assignment(&retry, &work, &setup, &json!([dep]), folder);
        assert_ne!(key("a", "checkout"), key("b", "checkout"));
        assert_ne!(key("a", "checkout"), key("a", "copy"));
        let changed = json!({"scope":host_scope(&retry),"blender":{"identity":"new"}});
        assert!(
            Index::prepare(&h, &retry, &work, changed)?
                .lookup("poster.png", &file)
                .is_none()
        );
        let reused = Index::prepare(&h, &retry, &work, setup)?;
        assert_eq!(index.receipt["assignment"], reused.receipt["assignment"]);
        assert_eq!(reused.source, s(&active.attempt, "id"));
        let saved = &reused.files[hash("poster.png")];
        assert_eq!(saved["bytes"], bytes.len());
        let stamp = codex::inventory::identify(&file)
            .context("reopen retained fixture")?
            .1;
        assert_eq!(saved["stamp"], hash(serde_json::to_vec(&stamp)?));
        assert!(!reused.files.to_string().contains("PRIVATE"));
        let fact = reused
            .lookup("poster.png", &file)
            .context("missing local fact")?;
        assert_eq!(fact["observedAfterAttempt"], active.attempt["id"]);
        assert_eq!(fact["sha256"], hash(bytes));
        assert_eq!(fact["pngHeader"], json!([52, 86]));
        assert!(reused.lookup("wrong.png", &file).is_none());
        let old = fs::metadata(&file)?.modified()?;
        let replacement = checkout.join("other.png");
        fs::write(&replacement, vec![0; bytes.len()])?;
        fs::File::options()
            .write(true)
            .open(&replacement)?
            .set_modified(old)?;
        fs::rename(replacement, &file)?;
        assert!(reused.lookup("poster.png", &file).is_none());
        Ok(())
    }
}
