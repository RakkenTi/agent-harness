//! A manual restore is separate from swarm integration. Record its direction
//! before moving bytes and reconcile the same operation on the next open.
use super::*;
use crate::{policy::Policy, projects, store::Tx};

fn pending(r: &Value) -> bool {
    matches!(s(r, "status"), "restoring" | "undoing")
}

pub(crate) fn require_clear(tx: &Tx, project: &str) -> Result<()> {
    ensure!(
        !tx.scoped("restores", project, None)?.iter().any(pending),
        "Open Review and finish the interrupted restore before changing this checkout."
    );
    Ok(())
}

// Read both names from one Git process. A detached HEAD, an unborn
// branch and two branches at the same commit are distinct checkouts.
fn revision(root: &Path) -> Result<Value> {
    let output = value(
        root,
        &[
            "rev-parse",
            "--revs-only",
            "HEAD",
            "--symbolic-full-name",
            "HEAD",
        ],
    )?;
    let (head, branch) = if output.is_empty() {
        (
            "(initial)".to_owned(),
            value(root, &["symbolic-ref", "--quiet", "HEAD"])?,
        )
    } else {
        let (head, branch) = output
            .split_once('\n')
            .context("Cannot identify the Git checkout.")?;
        ensure!(is_sha(head), "Cannot identify the Git checkout.");
        (head.to_owned(), branch.to_owned())
    };
    ensure!(
        (branch == "HEAD" || branch.starts_with("refs/heads/"))
            && !branch.contains(['\n', '\r', '\u{fffd}']),
        "Check the current Git branch."
    );
    Ok(json!({"head":head,"ref":branch}))
}

fn staged(root: &Path, path: &str) -> Result<String> {
    validate_relative(path)?;
    Ok(hash(raw(root, &["ls-files", "--stage", "-z", "--", path])?))
}

pub(super) fn checkout(root: &Path, path: &str) -> Result<Value> {
    Ok(json!({"revision":revision(root)?,"index":staged(root,path)?}))
}

fn confirm_checkout(root: &Path, record: &Value) -> Result<()> {
    ensure!(
        record["checkout"] == checkout(root, s(record, "path"))?,
        "The branch, HEAD or staged file changed. Return to the reviewed checkout or inspect the recovery copies."
    );
    Ok(())
}

// Git checkout, commit and staging take this same worktree index lock.
// Windows releases only our newly created file, even on process exit.
// No index contents are replaced by a working-file restore.
fn hold_index(root: &Path) -> Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
    let lock = transaction::index_path(root)?.with_extension("lock");
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(lock)
        .context("Git is busy. Wait for the other operation and try again.")
}

pub(super) fn summary(rows: Vec<Value>, root: &Path) -> Result<Vec<Value>> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let current = revision(root)?;
    let mut visible = Vec::new();
    let mut paths = std::collections::HashSet::new();
    for r in rows.into_iter().rev() {
        if r["status"] == "preserved" || pending(&r) || r["status"] == "saved" {
            let path = s(&r, "path");
            let key = path.to_lowercase();
            if paths.contains(&key) {
                continue;
            }
            let same = r["checkout"]["revision"] == current
                && r["checkout"]["index"] == staged(root, path)?;
            if !same && !pending(&r) {
                continue;
            }
            paths.insert(key);
            let mut point = json!({"token":r["id"],"path":path,"status":r["status"]});
            if !same {
                point["status"] = json!("checkout");
                point["revision"] = r["checkout"]["revision"].clone();
            }
            visible.push(point);
        }
    }
    Ok(visible)
}

fn authorize(tx: &Tx, p: &Value, record: &Value) -> Result<()> {
    ensure!(
        record["project"] == p["id"]
            && record["folderId"] == p["folderId"]
            && record["permission"] == p["permission"],
        "The project or its permissions changed. Review the recovery copies before retrying."
    );
    let scope = Policy::load(tx, p, None)?;
    ensure!(scope.trusted, "Restore needs a trusted project.");
    scope.require(Operation::IsolatedEdit, false)?;
    scope.require(Operation::Integrate, true)
}

impl Harness {
    pub(super) fn begin_manual(&self, p: &Value, mut record: Value, undo: bool) -> Result<Value> {
        let project = s(p, "id");
        let path = s(&record, "path").to_owned();
        let root = Path::new(s(p, "root"));
        crate::game::editor::before_write(root, [path.as_str()])?;
        let _index = hold_index(root)?;
        confirm_checkout(root, &record)?;
        self.write(|tx| {
            let live = tx.get("projects", project)?;
            ensure!(
                live["permission"] == p["permission"] && live["folderId"] == p["folderId"],
                "Project changed."
            );
            require_clear(tx, project)?;
            if undo {
                ensure!(
                    record["status"] == "saved"
                        && record["project"] == p["id"]
                        && record["folderId"] == live["folderId"]
                        && tx.get("restores", s(&record, "id"))? == record,
                    "Choose a current restore point."
                );
            } else {
                ensure!(
                    tx.find("restores", s(&record, "id"))?.is_none(),
                    "Restore point already exists."
                );
            }
            record["permission"] = live["permission"].clone();
            record["folderId"] = live["folderId"].clone();
            record["status"] = json!(if undo { "undoing" } else { "restoring" });
            authorize(tx, &live, &record)?;
            ensure!(
                digest(&within(root, &path, true)?)?
                    == s(&record, if undo { "after" } else { "before" }),
                "The file changed. Your edits and recovery copies are retained."
            );
            tx.put("restores", &record)
        })?;
        self.finish_manual(&record, false)
    }

    fn finish_manual(&self, record: &Value, reopening: bool) -> Result<Value> {
        let project = s(record, "project");
        let token = s(record, "id");
        valid_id(project)?;
        valid_id(token)?;
        let folder = within(self.profile(), &format!("recovery/{project}/{token}"), true)?;
        // The write transaction serializes permission changes with the short
        // file switch. An interruption leaves the prior pending row committed.
        self.write(|tx| {
            let p = tx.get("projects", project)?;
            let mut row = tx.get("restores", token)?;
            ensure!(
                row == *record && pending(&row),
                "This restore was already processed."
            );
            let _held = projects::identity::pin(&p)?;
            authorize(tx, &p, &row)?;
            let root = Path::new(s(&p, "root"));
            let _index = reopening.then(|| hold_index(root)).transpose()?;
            confirm_checkout(root, &row)?;
            let status = transaction::apply_review(root, &folder, &row, reopening)?;
            confirm_checkout(root, &row)?;
            #[cfg(test)]
            transaction::interrupt_review("recording")?;
            row["status"] = json!(status);
            row["updated"] = json!(now());
            tx.put("restores", &row)?;
            if reopening {
                tx.audit(
                    &row,
                    "Review recovery",
                    &format!("{} · {status}", s(&row, "path")),
                )?;
            }
            Ok(row)
        })
    }

    pub(super) fn retry_manual(&self, p: &Value, r: &ReviewRequest) -> Result<Value> {
        let record = self.write(|tx| {
            let mut record = tx.get("restores", &r.token)?;
            ensure!(
                pending(&record)
                    && record["project"] == p["id"]
                    && record["path"] == r.path
                    && record["folderId"] == p["folderId"],
                "Choose a pending restore for this project."
            );
            let live = tx.get("projects", s(p, "id"))?;
            ensure!(
                live["permission"] == p["permission"],
                "Permissions changed."
            );
            record["permission"] = live["permission"].clone();
            authorize(tx, &live, &record)?;
            confirm_checkout(Path::new(s(&live, "root")), &record)?;
            tx.put("restores", &record)?;
            Ok(record)
        })?;
        self.finish_manual(&record, true)
    }

    pub(crate) fn recover_manual_reviews(&self) -> Result<()> {
        let rows = self.write(|tx| tx.list("restores"))?;
        for row in rows.into_iter().filter(pending) {
            if self.finish_manual(&row, true).is_err() {
                self.write(|tx| {
                    tx.audit(
                        &row,
                        "Review recovery pending",
                        "Open Review to inspect the file and retry when it is available.",
                    )
                })?;
            }
        }
        Ok(())
    }
}
