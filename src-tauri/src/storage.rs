use crate::{
    Harness,
    artifacts::{digest, mime},
    process, projects,
    store::*,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
pub(crate) mod private;

pub const CLASSES: [&str; 11] = [
    "cache",
    "worktrees",
    "builds",
    "renders",
    "verification",
    "raw",
    "deliverables",
    "history",
    "memory",
    "backups",
    "checkpoints",
];
const MIB: u64 = 1024 * 1024;

/// An optimistic edit of one category's retention policy and reserve in MiB.
/// The destination path is supplied separately by the native folder picker.
#[derive(Default)]
pub struct StoragePolicy {
    pub days: u64,
    pub reserve: u64,
    pub version: i64,
    pub inherit: bool,
}

fn class(name: &str) -> Result<()> {
    ensure!(CLASSES.contains(&name), "Unknown storage category.");
    Ok(())
}
fn bulky(name: &str) -> bool {
    matches!(name, "raw" | "verification" | "deliverables" | "backups")
}
fn route(scope: &str, category: &str) -> String {
    hash(format!("{scope}/{category}"))
}
pub(crate) fn free(path: &Path) -> Result<u64> {
    let mut result = 0u64;
    let name = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            name.as_ptr(),
            &mut result,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(result)
}
fn ordinary(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute()
            && fs::symlink_metadata(path)?.file_attributes() & 0x400 == 0
            && path.canonicalize()? == path,
        "Storage location changed or redirects elsewhere. Reconnect the original folder."
    );
    Ok(())
}
fn copy_verified(src: &Path, dir: &Path, sha: &str) -> Result<PathBuf> {
    ordinary(dir)?;
    let dest = dir.join(sha);
    if !dest.try_exists()? {
        let mut t = NamedTempFile::new_in(dir)?;
        std::io::copy(&mut fs::File::open(src)?, &mut t)?;
        t.flush()?;
        t.as_file().sync_all()?;
        ensure!(
            digest(t.path())? == sha,
            "Transfer verification failed. The source is intact."
        );
        t.persist_noclobber(&dest)?;
    }
    ordinary(&dest)?;
    ensure!(
        digest(&dest)? == sha,
        "The destination has conflicting data. The source is intact."
    );
    Ok(dest)
}

pub(crate) fn object_path(tx: &Tx, profile: &Path, project: &str, key: &str) -> Result<PathBuf> {
    let a = tx.get("artifacts", key)?;
    ensure!(!yes(&a, "expired"), "Select an available attachment.");
    ensure!(
        a["project"] == project,
        "This item belongs to another project."
    );
    if a["object"].is_null() {
        return projects::within(
            &profile.join("objects"),
            &format!("{project}/{}", s(&a, "digest")),
            true,
        );
    }
    let obj = tx.get("objects", s(&a, "object"))?;
    ensure!(
        obj["project"] == project && obj["digest"] == a["digest"] && obj["status"] != "expired",
        "This item expired or changed."
    );
    Ok(PathBuf::from(s(&obj, "path")))
}
pub(crate) fn known_workspace(tx: &Tx, profile: &Path, project: &str, path: &Path) -> Result<bool> {
    if !path.is_dir() || path.canonicalize()? != path {
        return Ok(false);
    }
    Ok(path.starts_with(profile.join("worktrees"))
        || tx
            .scoped("allocations", project, None)?
            .iter()
            .any(|row| row["category"] == "worktrees" && path.starts_with(s(row, "path"))))
}

// The whole managed subtree is reserved as soon as a route is saved.
// A volume's other folders (for example Videos) remain usable projects.
fn managed(profile: &Path, base: &Path) -> PathBuf {
    base.join(format!(
        "Extension Storage {}",
        &hash(profile.to_string_lossy().as_bytes())[..12]
    ))
}

pub(crate) fn independent(tx: &Tx, root: &Path) -> Result<()> {
    for route in tx.list("volumes")?.iter().filter(|r| !yes(r, "inherit")) {
        ensure!(
            !projects::overlaps(root, &managed(tx.1, Path::new(s(route, "base")))),
            "Keep projects and attachments outside configured storage."
        );
    }
    // Old allocations are private even after a category has moved.
    ensure!(
        !tx.list("allocations")?
            .iter()
            .any(|r| projects::overlaps(root, Path::new(s(r, "path")))),
        "Keep projects and attachments outside managed storage."
    );
    Ok(())
}

fn available_for_storage(projects: &[Value], profile: &Path, base: &Path) -> bool {
    let folder = managed(profile, base);
    projects
        .iter()
        .all(|p| !projects::overlaps(&folder, Path::new(s(p, "root"))))
}

impl Harness {
    #[cfg(not(feature = "rehearsal"))]
    pub(crate) fn detect_volumes(&self, candidates: &[PathBuf]) -> Result<()> {
        use sysinfo::{DiskKind, Disks};
        let disks = Disks::new_with_refreshed_list();
        let mut choices = vec![];
        for path in candidates {
            let Ok(root) = projects::canonical_root(path) else {
                continue;
            };
            if process::display(&root).to_lowercase().contains("onedrive") {
                continue;
            }
            let Some(disk) = disks.list().iter().find(|d| {
                !d.is_removable()
                    && Path::new(&process::display(&root)).starts_with(d.mount_point())
            }) else {
                continue;
            };
            let medium = match disk.kind() {
                DiskKind::HDD => "hdd",
                DiskKind::SSD => "ssd",
                _ => continue,
            };
            if disk.available_space() > 4 * 1024 * MIB {
                choices.push(json!({"root":root,"medium":medium}));
            }
        }
        self.write(|tx|{
            let projects = tx.list("projects")?;
            choices.retain(|v|available_for_storage(&projects,self.profile(),Path::new(s(v,"root"))));
            for cat in CLASSES{
                let key=route("automatic",cat);
                if tx.find("volumes",&key)?.is_some(){continue;}
                let target=if bulky(cat){"hdd"}else{"ssd"};
                let selected=choices.iter().find(|v|v["medium"]==target);
                tx.put("volumes",&json!({"id":key,"scope":"automatic","category":cat,"base":selected.map(|v|v["root"].clone()).unwrap_or(json!(self.profile())),"medium":selected.map(|v|v["medium"].clone()),"reserve":512,"days":if cat=="cache"{7}else{30}}))?;
            }
            Ok(())
        })
    }
    fn destination(&self, project: &str, category: &str) -> Result<Value> {
        self.write(|tx| self.destination_in(tx, project, category))
    }
    fn destination_in(&self, tx: &Tx, project: &str, category: &str) -> Result<Value> {
        class(category)?;
        if project != "global" {
            tx.get("projects", project)?;
        }
        let default = json!({"scope":"automatic","category":category,"base":self.profile(),"reserve":512,"days":if category=="cache"{7}else{30}});
        let mut value = tx
            .find("volumes", &route("automatic", category))?
            .unwrap_or(default);
        for scope in ["global", project] {
            if let Some(v) = tx
                .find("volumes", &route(scope, category))?
                .filter(|v| !yes(v, "inherit"))
            {
                value = v;
            }
        }
        Ok(value)
    }
    fn dir(&self, project: &str, d: &Value) -> PathBuf {
        managed(self.profile(), Path::new(s(d, "base")))
            .join(project)
            .join(s(d, "category"))
    }
    pub fn storage_path(&self, project: &str, category: &str, needed: u64) -> Result<PathBuf> {
        let _allocation = self
            .0
            .allocations
            .lock()
            .map_err(|_| anyhow::anyhow!("Storage allocation unavailable"))?;
        // Registration, policy changes and first use share the SQLite transaction.
        // Never create a directory before revalidating a saved route.
        self.write(|tx| self.allocate(tx, project, category, needed))
    }
    fn allocate(&self, tx: &Tx, project: &str, category: &str, needed: u64) -> Result<PathBuf> {
        let route = self.destination_in(tx, project, category)?;
        let base = Path::new(s(&route, "base"));
        ensure!(
            available_for_storage(&tx.list("projects")?, self.profile(), base),
            "Managed storage overlaps a project. Choose a different destination."
        );
        ordinary(base).with_context(|| {
            format!(
                "{category} destination offline. Reconnect {} or relocate it in Settings.",
                process::display(base)
            )
        })?;
        ensure!(
            free(base)? >= needed.saturating_add(n(&route, "reserve") as u64 * MIB),
            "Insufficient free space for {category}. Keep the configured reserve or relocate it."
        );
        let dir = self.dir(project, &route);
        let mut cursor = base.to_path_buf();
        for part in dir.strip_prefix(base)?.components() {
            cursor.push(part);
            match fs::create_dir(&cursor) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
            ordinary(&cursor)?;
        }
        let key = hash(dir.to_string_lossy().as_bytes());
        let marker = dir.join(".owner");
        let previous = tx.find("allocations", &key)?;
        if let Some(row) = previous {
            ordinary(&marker)
                .context("Storage identity missing. Reconnect the original destination.")?;
            ensure!(
                fs::read_to_string(marker)? == s(&row, "owner"),
                "Wrong storage volume. Reconnect original destination."
            );
        } else {
            let owner = id();
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&marker)
                .context("Storage folder already belongs to another allocation.")?;
            f.write_all(owner.as_bytes())?;
            f.sync_all()?;
            tx.put(
                "allocations",
                &json!({"id":key,"owner":owner,"project":project,"path":dir,"category":category}),
            )?;
        }
        Ok(dir)
    }
    pub fn storage_report(&self, scope: &str) -> Result<Value> {
        let objects = self.write(|tx| tx.list("objects"))?;
        let (allocations, archives) =
            self.write(|tx| Ok((tx.list("allocations")?, tx.list("archiveHeads")?)))?;
        let mut rows = vec![];
        for cat in CLASSES {
            let d = self.destination(scope, cat)?;
            let current = self
                .write(|tx| tx.find("volumes", &route(scope, cat)))?
                .unwrap_or_default();
            let base = Path::new(s(&d, "base"));
            let group = objects
                .iter()
                .filter(|o| {
                    o["category"] == cat
                        && o["status"] != "expired"
                        && (scope == "global" || o["project"] == scope)
                })
                .collect::<Vec<_>>();
            let mut bytes = group.iter().map(|o| n(o, "size")).sum::<i64>();
            let mut missing = false;
            for area in allocations
                .iter()
                .filter(|v| v["category"] == cat && (scope == "global" || v["project"] == scope))
            {
                let root = Path::new(s(area, "path"));
                if ordinary(root).is_err()
                    || fs::read_to_string(root.join(".owner")).ok().as_deref()
                        != Some(s(area, "owner"))
                {
                    missing = true;
                    continue;
                }
                if !matches!(cat, "worktrees" | "renders" | "builds" | "cache") {
                    continue;
                }
                let mut walk = ignore::WalkBuilder::new(root);
                walk.follow_links(false)
                    .standard_filters(false)
                    .filter_entry(|e| {
                        fs::symlink_metadata(e.path())
                            .is_ok_and(|m| m.file_attributes() & 0x400 == 0)
                    });
                for entry in walk.build().flatten().filter(|e| e.depth() > 1) {
                    if let Ok(m) = entry.metadata()
                        && m.is_file()
                    {
                        bytes = bytes.saturating_add(m.len() as i64);
                    }
                }
            }
            let latest = archives
                .iter()
                .filter(|v| v["category"] == cat && (scope == "global" || v["project"] == scope))
                .map(|v| n(v, "at"))
                .max();
            let reasons = group
                .iter()
                .filter(|o| o["status"] == "pending")
                .map(|o| s(o, "reason"))
                .collect::<std::collections::BTreeSet<_>>();
            rows.push(json!({"category":cat,"base":process::display(base),"missing":missing,"archived":latest,"scope":d["scope"],"medium":d["medium"],"version":n(&current,"version"),"bytes":bytes,"available":ordinary(base).and_then(|_|free(base)).ok(),"days":d["days"],"reserve":d["reserve"],"pending":reasons,"preferred":if bulky(cat){"HDD"}else{"SSD"}}));
        }
        Ok(json!(rows))
    }
    pub fn storage_configure(
        &self,
        scope: &str,
        category: &str,
        folder: Option<&Path>,
        policy: StoragePolicy,
    ) -> Result<Value> {
        let StoragePolicy {
            days,
            reserve,
            version,
            inherit,
        } = policy;
        class(category)?;
        ensure!(
            days <= 3650 && reserve <= 10_485_760,
            "Choose a valid retention period and reserve."
        );
        let _guard = self
            .0
            .transfers
            .lock()
            .map_err(|_| anyhow::anyhow!("Storage manager stopped"))?;
        let d = self.destination(scope, category)?;
        let base = if let Some(p) = folder {
            let root = projects::canonical_root(p)?;
            ensure!(
                !root.starts_with(self.profile()),
                "Use automatic storage for the private profile."
            );
            root
        } else {
            PathBuf::from(s(&d, "base"))
        };
        self.write(|tx|{
            ensure!(inherit||available_for_storage(&tx.list("projects")?,self.profile(),&base),
               "Keep managed storage outside project folders.");
            let key=route(scope,category);
            let current=tx.find("volumes",&key)?.unwrap_or_default();
            ensure!(version==n(&current,"version"),"Storage settings changed. Refresh and try again.");
            tx.put("volumes",&json!({"id":key,"scope":scope,"category":category,"base":base,"reserve":reserve,"days":days,"version":version+1,"inherit":inherit}))?;
            for mut row in tx.list("objects")?.into_iter().filter(|r|r["status"]!="expired"&&r["category"]==category&&(scope=="global"||r["project"]==scope)){
                row["status"]=json!("pending");row["reason"]=json!("Preparing relocation");tx.put("objects",&row)?;
            }
            tx.audit(&json!({"project":scope}),"Storage policy",&format!("{category} · version {}",version+1))
        })?;
        self.finish_transfers()?;
        self.storage_report(scope)
    }
    fn transfer_one(&self, row: &mut Value) -> Result<()> {
        let source = PathBuf::from(s(row, "path"));
        let sha = s(row, "digest").to_owned();
        ordinary(&source)?;
        ensure!(
            source.file_name().is_some_and(|v| v == sha.as_str()) && digest(&source)? == sha,
            "Original object failed its integrity check."
        );
        let project = s(row, "project");
        let category = s(row, "category");
        let folder = self.dir(project, &self.destination(project, category)?);
        let same = source.parent() == Some(folder.as_path());
        let dir = self.storage_path(
            project,
            category,
            if same { 0 } else { n(row, "size") as u64 },
        )?;
        let dest = copy_verified(&source, &dir, &sha)?;
        row["path"] = json!(dest);
        row["status"] = json!("stored");
        row["reason"] = Value::Null;
        self.write(|tx| tx.put("objects", row))?;
        if !same
            && ordinary(&source).is_ok()
            && digest(&source).is_ok_and(|value| value == sha)
            && let Err(error) = fs::remove_file(&source)
        {
            self.write(|tx| {
                tx.audit(
                    row,
                    "Source retained",
                    &format!("Verified transfer complete. Original managed copy could not be removed. {error}"),
                )
            })?;
        }
        Ok(())
    }
    fn finish_transfers(&self) -> Result<()> {
        let objects = self.write(|tx| tx.list("objects"))?;
        for mut row in objects.into_iter().filter(|r| r["status"] == "pending") {
            if let Err(err) = self.transfer_one(&mut row) {
                row["reason"] = json!(crate::secrets::redact(&format!("{err:#}")));
                if row["status"] == "pending" {
                    self.write(|tx| tx.put("objects", &row))?;
                }
            }
        }
        Ok(())
    }
    pub fn retain_file(
        &self,
        project: &str,
        category: &str,
        label: &str,
        path: &Path,
        pin: bool,
        preview: &str,
    ) -> Result<Value> {
        let _guard = self
            .0
            .transfers
            .lock()
            .map_err(|_| anyhow::anyhow!("Storage manager stopped"))?;
        class(category)?;
        let access = crate::artifacts::FileAccess::open(self, project)?;
        projects::validate_relative(label)?;
        ensure!(
            !label.contains(['\\', '/']) && path.is_file(),
            "Choose a file and short label."
        );
        let sha = digest(path)?;
        let size = path.metadata()?.len();
        let object = hash(format!("{project}/{category}/{sha}"));
        let key = hash(format!("{object}/{label}"));
        if let Some(row) = self
            .write(|tx| tx.find("objects", &object))?
            .filter(|r| r["status"] != "expired")
        {
            let original = Path::new(s(&row, "path"));
            ordinary(original).context("Reconnect the original evidence folder.")?;
            ensure!(
                digest(original)? == sha,
                "Stored evidence failed its integrity check. The input was preserved."
            );
        } else {
            let pending = self.profile().join("pending").join(&object);
            ensure!(
                free(self.profile())? >= size.saturating_add(128 * MIB),
                "Insufficient staging space. Original file retained."
            );
            fs::create_dir_all(&pending)?;
            let src = copy_verified(path, &pending, &sha)?;
            let mut row = json!({"id":object,"project":project,"category":category,"digest":sha,"path":src,"size":size,"at":now(),"status":"pending","reason":"Transfer queued"});
            self.write(|tx| {
                access.check(tx)?;
                tx.put("objects", &row)
            })?;
            if let Err(error) = self.transfer_one(&mut row) {
                row["reason"] = json!(crate::secrets::redact(&format!("{error:#}")));
                self.write(|tx| tx.put("objects", &row))?;
            }
        }
        self.write(|tx|{
            access.check(tx)?;
            let old=tx.find("artifacts",&key)?.unwrap_or_default();
            let a=json!({"id":key,"project":project,"object":object,"type":"attachment","label":label,"category":category,"digest":sha,"mime":mime(Path::new(label)),"size":size,"preview":preview,"pinned":pin||yes(&old,"pinned"),"at":now()});
            tx.put("artifacts",&a)?;Ok(a)
        })
    }
    pub fn pin_file(&self, project: &str, key: &str, pinned: bool) -> Result<()> {
        let _guard = self
            .0
            .transfers
            .lock()
            .map_err(|_| anyhow::anyhow!("Storage manager stopped"))?;
        self.write(|tx| {
            let mut row = tx.get("artifacts", key)?;
            ensure!(
                row["project"] == project && !yes(&row, "expired"),
                "Select a current item in this project."
            );
            row["pinned"] = json!(pinned);
            tx.put("artifacts", &row)
        })
    }
    pub fn release_capture(&self, project: &str, key: &str) -> Result<()> {
        self.write(|tx| {
            let mut capture = tx.get("captures", key)?;
            ensure!(
                capture["project"] == project && capture["status"] == "captured",
                "Choose a completed capture in this project."
            );
            if !s(&capture, "run").is_empty() {
                let r = tx.get("runs", s(&capture, "run"))?;
                ensure!(
                    !crate::intent::active(s(&r, "status")) && r["technical"] != "verified",
                    "Verified and active runs retain their captures."
                );
            }
            for kind in ["evidence", "decisions"] {
                ensure!(
                    !tx.scoped(kind, project, None)?
                        .iter()
                        .any(|v| v["status"] != "stale" && v.to_string().contains(key)),
                    "Current decisions and evidence retain this capture."
                );
            }
            capture["status"] = json!("discarded");
            tx.put("captures", &capture)?;
            tx.audit(
                &capture,
                "Capture released",
                "Retention applies to unreferenced files. Pins and deliverables are protected.",
            )
        })
    }
    pub fn maintain_storage(&self) -> Result<u64> {
        let _guard = self
            .0
            .transfers
            .lock()
            .map_err(|_| anyhow::anyhow!("Storage manager stopped"))?;
        self.finish_transfers()?;
        let objects = self.write(|tx| tx.list("objects"))?;
        let mut freed = self.prune_archives()?;
        for mut o in objects.into_iter().filter(|r| {
            r["status"] == "stored"
                && matches!(
                    s(r, "category"),
                    "cache" | "renders" | "raw" | "verification" | "builds"
                )
        }) {
            let project = s(&o, "project").to_owned();
            let policy = self.destination(&project, s(&o, "category"))?;
            if now() - n(&o, "at") < n(&policy, "days") * 86_400_000 {
                continue;
            }
            let path = PathBuf::from(s(&o, "path"));
            if ordinary(&path).is_err() || !digest(&path).is_ok_and(|sha| sha == o["digest"]) {
                continue;
            }
            // Pinned, referenced and in-flight evidence is retained, even at zero days.
            self.write(|tx| {
                let links = tx
                    .scoped("artifacts", &project, None)?
                    .into_iter()
                    .filter(|a| a["object"] == o["id"])
                    .collect::<Vec<_>>();
                if links.iter().any(|a| yes(a, "pinned")) {
                    return Ok(());
                }
                for collection in ["evidence", "decisions", "messages", "drafts", "captures"] {
                    if tx.scoped(collection, &project, None)?.iter().any(|v| {
                        v["status"] != "stale"
                            && v["status"] != "discarded"
                            && links.iter().any(|a| v.to_string().contains(s(a, "id")))
                    }) {
                        return Ok(());
                    }
                }
                if path.file_name().is_none_or(|f| f != s(&o, "digest")) {
                    bail!("Unexpected object name.");
                }
                fs::remove_file(&path)?;
                freed += n(&o, "size") as u64;
                o["status"] = json!("expired");
                tx.put("objects", &o)?;
                for mut a in links {
                    a["expired"] = json!(true);
                    tx.put("artifacts", &a)?;
                }
                Ok(())
            })?;
        }
        Ok(freed)
    }
}

#[cfg(test)]
mod isolation_tests {
    use super::*;
    fn add(h: &Harness, root: &Path) -> Result<String> {
        h.write(|tx| {
            Ok(projects::add(tx, root.to_str().unwrap(), h.profile())?
                .as_str()
                .unwrap()
                .to_owned())
        })
    }
    #[test]
    fn pending_storage_excludes_projects_in_both_orders_and_on_reopen() -> Result<()> {
        for global in [false, true] {
            let tmp = tempfile::tempdir()?;
            let profile = tmp.path().join("profile");
            let h = Harness::open(&profile)?;
            let dest = tmp.path().join("B");
            let source = tmp.path().join("A");
            fs::create_dir(&source)?;
            fs::create_dir(&dest)?;
            let p = add(&h, &source)?;
            let scope = if global { "global" } else { &p };
            assert!(
                h.storage_configure(scope, "worktrees", Some(&source), StoragePolicy::default())
                    .is_err()
            );
            for cat in CLASSES {
                h.storage_configure(scope, cat, Some(&dest), StoragePolicy::default())?;
            }
            assert!(h.write(|tx| tx.list("allocations"))?.is_empty());
            assert!(
                add(&h, &dest).is_err(),
                "pending destination became a project"
            );
            drop(h);
            let h = Harness::open(&profile)?;
            assert!(add(&h, &dest).is_err());
            let observer = tmp.path().join("observer");
            fs::create_dir(&observer)?;
            let b = add(&h, &observer)?;
            for cat in CLASSES {
                let area = h.storage_path(&p, cat, 1)?;
                fs::write(area.join("private.txt"), "synthetic A")?;
                assert!(add(&h, area.parent().unwrap()).is_err());
                assert!(
                    h.import(&b, &area.join("private.txt")).is_err(),
                    "attached {cat}"
                );
                assert!(h.import(&b, &dest).is_err());
            }
            h.index(&b)?;
            assert!(h.search(&b, "private", 10)?.as_array().unwrap().is_empty());
            // An old profile may already name the parent of an existing checkout.
            h.write(|tx| {
                let mut old = tx.get("projects", &b)?;
                let root = dest.canonicalize()?;
                let (_, identity) = projects::identity::identify(&root)?;
                old["root"] = json!(root);
                old["folderId"] = json!(identity);
                tx.put("projects", &old)
            })?;
            assert!(h.index(&b).is_err());
            assert!(h.storage_path(&p, "worktrees", 0).is_err());
            assert!(h.import(&b, &dest).is_err());
        }
        Ok(())
    }
    #[test]
    fn allocation_and_registration_share_one_storage_decision() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let h = Harness::open(&tmp.path().join("profile"))?;
        let p = s(&h.snapshot()?["projects"][0], "id").to_owned();
        let base = tmp.path().join("destination");
        fs::create_dir(&base)?;
        h.storage_configure("global", "worktrees", Some(&base), StoragePolicy::default())?;
        let sync = std::sync::Barrier::new(2);
        std::thread::scope(|scope| -> Result<()> {
            let allocation = scope.spawn(|| {
                sync.wait();
                h.storage_path(&p, "worktrees", 0)
            });
            sync.wait();
            let b = add(&h, &base);
            let folder = allocation.join().unwrap()?;
            assert!(b.is_err());
            assert!(folder.join(".owner").is_file());
            Ok(())
        })?;
        // A previous installation saved a conflicting policy before its first use.
        let folder = tmp.path().join("older");
        fs::create_dir(&folder)?;
        let b = add(&h, &folder)?;
        h.write(|tx|tx.put("volumes",&json!({"id":route(&p,"builds"),"scope":p,"base":folder.canonicalize()?,"category":"builds"})))?;
        assert!(h.storage_path(&p, "builds", 1).is_err());
        assert_eq!(fs::read_dir(&folder)?.count(), 0);
        assert!(h.index(&b).is_err());
        Ok(())
    }
}
