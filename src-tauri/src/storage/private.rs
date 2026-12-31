//! Private project archives are separate from user-attachable artifacts.
//! Keep the live SQLite store local. Losing an archive volume never changes
//! which conversation, permission grant or queued effect is authoritative.
use super::*;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

const GROUPS: &[(&str, &[&str])] = &[
    ("history", &["chats", "messages", "drafts"]),
    ("memory", &["memory", "decisions", "versions"]),
    ("checkpoints", &["checkpoints", "plans", "tasks"]),
    (
        "backups",
        &[
            "runs", "evidence", "reviews", "receipts", "effects", "goals", "comments", "writing",
        ],
    ),
];
pub(crate) fn dpapi(bytes: &[u8], protect: bool) -> Result<Vec<u8>> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= 512 * 1024 * 1024,
        "Choose a smaller archive."
    );
    let blob = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // The current Windows account owns the output. No machine-wide access,
    // UI or embedded key. Crypt32 allocates the output with LocalAlloc.
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &blob,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &blob,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error())
            .context("Windows could not open this account's private archive.");
    }
    ensure!(!out.pbData.is_null(), "Empty Windows archive result.");
    let result = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe {
        LocalFree(out.pbData.cast());
    }
    Ok(result)
}
fn document(tx: &Tx, project: &str, category: &str, kinds: &[&str]) -> Result<Option<Vec<u8>>> {
    let mut rows = json!({});
    for &kind in kinds {
        let items = tx.scoped(kind, project, None)?;
        if !items.is_empty() {
            rows[kind] = Value::Array(items);
        }
    }
    if rows.as_object().unwrap().is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_vec(
        &json!({"format":1,"project":project,"category":category,"records":rows}),
    )?))
}
impl Harness {
    fn read_private(&self, row: &Value) -> Result<Value> {
        let obj = self.write(|tx| tx.get("objects", s(row, "object")))?;
        ensure!(
            obj["project"] == row["project"]
                && obj["category"] == row["category"]
                && obj["status"] != "expired"
                && yes(&obj, "private"),
            "Archive identity changed."
        );
        let path = Path::new(s(&obj, "path"));
        ordinary(path)?;
        ensure!(
            path.metadata()?.len() == n(&obj, "size") as u64 && digest(path)? == obj["digest"],
            "Archived file changed. Keep the working profile."
        );
        let data = dpapi(&fs::read(path)?, false)?;
        ensure!(
            hash(&data) == row["contents"],
            "Archive contents differ from their checkpoint."
        );
        let v: Value = serde_json::from_slice(&data)?;
        ensure!(
            v["format"] == 1 && v["project"] == row["project"] && v["category"] == row["category"],
            "This archive belongs to another scope."
        );
        Ok(v)
    }
    fn save_private(&self, project: &str, category: &str, doc: &[u8]) -> Result<()> {
        let content = hash(doc);
        let identity = route(project, category);
        if let Some(current) = self
            .write(|tx| tx.find("archiveHeads", &identity))?
            .filter(|v| v["contents"] == content)
        {
            self.read_private(&current)?;
            return Ok(());
        }
        let bytes = dpapi(doc, true)?;
        ensure!(
            dpapi(&bytes, false)? == doc,
            "Windows archive round trip failed."
        );
        let size = bytes.len() as u64;
        ensure!(
            free(self.profile())? > size.saturating_add(128 * MIB),
            "Free local staging space for the private archive."
        );
        let sha = hash(&bytes);
        let key = hash(format!("{project}/{category}/{sha}"));
        let stage = self.profile().join("pending").join(&key);
        fs::create_dir_all(&stage)?;
        ordinary(&stage)?;
        let mut tmp = NamedTempFile::new_in(&stage)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        let src = stage.join(&sha);
        tmp.persist_noclobber(&src)?;
        ensure!(
            digest(&src)? == sha,
            "Private staging copy failed verification."
        );
        let stamp = now();
        let mut obj = json!({"id":key,"private":true,"project":project,"category":category,"digest":sha,"path":src,"size":size,"status":"pending","at":stamp});
        self.write(|tx| tx.put("objects", &obj))?;
        if let Err(err) = self.transfer_one(&mut obj) {
            obj["reason"] = json!(crate::secrets::redact(&format!("{err:#}")));
            self.write(|tx| tx.put("objects", &obj))?;
        }
        let head = json!({"id":identity,"project":project,"category":category,"contents":content,"object":key,"at":stamp});
        self.read_private(&head)?;
        self.write(|tx| {
            let mut version = head.clone();
            version["id"] = json!(key);
            tx.put("archiveVersions", &version)?;
            tx.put("archiveHeads", &head)
        })
    }
    pub fn archive_now(&self, scope: &str) -> Result<usize> {
        let _guard = self
            .0
            .transfers
            .lock()
            .map_err(|_| anyhow::anyhow!("Storage manager stopped."))?;
        let projects = self.write(|tx| {
            if scope == "global" {
                tx.list("projects")
            } else {
                Ok(vec![tx.get("projects", scope)?])
            }
        })?;
        let mut total = 0;
        let mut errors = Vec::new();
        for p in projects {
            let project = s(&p, "id");
            for &(category, kinds) in GROUPS {
                if self.0.stopping.load(std::sync::atomic::Ordering::Acquire) {
                    return Ok(total);
                }
                let data = self.write(|tx| document(tx, project, category, kinds))?;
                if let Some(bytes) = data {
                    match self.save_private(project, category, &bytes) {
                        Ok(()) => total += 1,
                        Err(e) => errors.push(format!("{} · {category} · {e:#}", s(&p, "name"))),
                    }
                }
            }
        }
        ensure!(errors.is_empty(), "{}", errors.join("\n"));
        Ok(total)
    }
    pub fn verify_archives(&self, scope: &str) -> Result<usize> {
        let _guard = self
            .0
            .transfers
            .lock()
            .map_err(|_| anyhow::anyhow!("Storage manager stopped."))?;
        let rows = self.write(|tx| {
            if scope == "global" {
                tx.list("archiveHeads")
            } else {
                tx.scoped("archiveHeads", scope, None)
            }
        })?;
        for row in &rows {
            self.read_private(row)?;
        }
        Ok(rows.len())
    }
    pub(super) fn prune_archives(&self) -> Result<u64> {
        let versions = self.write(|tx| tx.list("archiveVersions"))?;
        let mut bytes = 0;
        for row in versions {
            let project = s(&row, "project");
            let cat = s(&row, "category");
            let days = n(&self.destination(project, cat)?, "days");
            if now() - n(&row, "at") < days * 86_400_000 {
                continue;
            }
            let Some(head) = self.write(|tx| tx.find("archiveHeads", &route(project, cat)))? else {
                continue;
            };
            if head["object"] == row["object"] {
                continue;
            }
            let fresh = self.write(|tx| tx.get("objects", s(&head, "object")))?;
            if fresh["status"] != "stored" || self.read_private(&head).is_err() {
                continue;
            }
            let mut obj = self.write(|tx| tx.get("objects", s(&row, "object")))?;
            if obj["status"] != "stored" || self.read_private(&row).is_err() {
                continue;
            }
            let path = Path::new(s(&obj, "path"));
            ensure!(
                path.file_name().is_some_and(|v| v == s(&obj, "digest")),
                "Unexpected managed path."
            );
            fs::remove_file(path)?;
            bytes += n(&obj, "size") as u64;
            obj["status"] = json!("expired");
            self.write(|tx| {
                tx.put("objects", &obj)?;
                tx.remove("archiveVersions", s(&row, "id"))
            })?;
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_bound_archives_are_deduplicated_scoped_verified_and_private() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = dir.path().join("personal");
        let other = dir.path().join("separate");
        fs::create_dir(&other)?;
        let h = Harness::open(&profile)?;
        let p = h.snapshot()?["projects"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        h.storage_configure(
            &p,
            "memory",
            Some(&other),
            crate::storage::StoragePolicy {
                reserve: 5,
                ..Default::default()
            },
        )?;
        h.write(|tx| {
            for k in ["messages", "memory", "checkpoints", "receipts"] {
                tx.put(
                    k,
                    &json!({"id":id(),"project":p,"text":"user-only-archived-content"}),
                )?;
            }
            tx.put(
                "memory",
                &json!({"id":id(),"project":"someone-else","text":"other-project"}),
            )
        })?;
        let seq = n(&h.snapshot()?, "seq");
        assert_eq!(h.archive_now(&p)?, 4);
        assert_eq!(h.archive_now(&p)?, 4);
        assert_eq!(h.write(|tx| tx.list("objects"))?.len(), 4);
        let head = h.write(|tx| tx.get("archiveHeads", &route(&p, "memory")))?;
        let file = h.write(|tx| tx.get("objects", s(&head, "object")))?;
        let path = Path::new(s(&file, "path"));
        assert!(path.starts_with(other.canonicalize()?));
        assert!(!String::from_utf8_lossy(&fs::read(path)?).contains("user-only-archived-content"));
        assert!(!h.read_private(&head)?.to_string().contains("other-project"));
        assert!(h.snapshot()?["artifacts"].as_array().unwrap().is_empty());
        assert_eq!(n(&h.snapshot()?, "seq"), seq);
        drop(h);
        let h = Harness::open(&profile)?;
        assert_eq!(h.verify_archives("global")?, 4);
        let before = fs::read(path)?;
        fs::write(path, b"unverified")?;
        assert!(h.verify_archives(&p).is_err());
        fs::write(path, before)?;
        h.write(|tx| {
            tx.put(
                "memory",
                &json!({"id":id(),"project":p,"text":"second version"}),
            )
        })?;
        h.archive_now(&p)?;
        assert!(h.maintain_storage()? > 0);
        assert!(!path.exists());
        assert_eq!(h.verify_archives(&p)?, 4);
        Ok(())
    }
}
