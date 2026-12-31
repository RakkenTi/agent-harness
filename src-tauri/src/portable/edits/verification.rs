//! Read only reviewed paths. Format checks never execute package scripts or
//! expand references to other files. A report is a snapshot, not write consent.
use super::*;

impl Change {
    pub(super) fn disk_state(&self, slot: &Slot, status: &str) -> Result<&'static str> {
        ensure!(
            slot.parent()? == self.parent,
            "The parent directory changed."
        );
        let current = slot.read()?;
        if current == self.before && status != "applied" {
            return Ok("original");
        }
        if current == self.after && status != "ready" {
            return Ok("replacement");
        }
        anyhow::bail!("The file contents or access settings changed.")
    }

    // Keep legacy journal and recovery reads independent of new format checks.
    pub(super) fn validate_proposal(&self) -> Result<Option<&'static str>> {
        self.validate()?;
        let body = self.after.text.as_deref().context("Missing replacement.")?;
        let path = self.path.to_ascii_lowercase();
        let file = path.rsplit('/').next().unwrap_or_default();
        if file == "package.json" {
            let manifest: Value = serde_json::from_str(body)?;
            ensure!(
                manifest.is_object(),
                "A package manifest must be a JSON object."
            );
            for field in [
                "scripts",
                "dependencies",
                "devDependencies",
                "peerDependencies",
                "optionalDependencies",
            ] {
                if let Some(v) = manifest.get(field) {
                    ensure!(
                        v.as_object()
                            .is_some_and(|map| map.values().all(Value::is_string)),
                        "Check package.json. The {field} field must map names to strings."
                    );
                }
            }
            return Ok(Some("JSON and package script and dependency maps"));
        }
        if file == "package-lock.json" || file.ends_with(".webmanifest") {
            let manifest: Value = serde_json::from_str(body).context("Invalid JSON manifest.")?;
            ensure!(manifest.is_object(), "A manifest must be a JSON object.");
            return Ok(Some("JSON manifest object"));
        }
        if file.ends_with(".jsonl") || file.ends_with(".ndjson") {
            for (index, line) in body.lines().enumerate() {
                ensure!(
                    serde_json::from_str::<Value>(line).is_ok(),
                    "Invalid JSON record at line {}.",
                    index + 1
                );
            }
            return Ok(Some("One JSON value per line"));
        }
        Ok(file.ends_with(".json").then_some("JSON syntax"))
    }
}

// A lock can intentionally lag the manifest. Surface the discrepancy for the
// owner without making a package manager or a regeneration step mandatory.
fn paired_manifest(batch: &Batch, change: &Change) -> Option<&'static str> {
    let path = Path::new(&change.path);
    if path.file_name()? != "package.json" {
        return None;
    }
    let lock = path.with_file_name("package-lock.json");
    let sibling = batch.changes.iter().find(|c| Path::new(&c.path) == lock)?;
    let parse = |c: &Change| serde_json::from_str::<Value>(c.after.text.as_deref()?).ok();
    let package = parse(change)?;
    let lock = parse(sibling)?;
    let mut compared = false;
    for source in [&lock, &lock["packages"][""]] {
        for key in ["name", "version"] {
            if let (Some(left), Some(right)) = (package[key].as_str(), source[key].as_str()) {
                compared = true;
                if left != right {
                    return Some(
                        "The proposed package and lockfile disagree on the project name or version.",
                    );
                }
            }
        }
    }
    (!compared).then_some("No shared name or version to compare with the proposed lockfile.")
}

impl Desk {
    pub fn verify_review(&self, chat: &str, digest: &str, status: &str) -> Result<Value> {
        let op = if matches!(status, "ready" | "applying") {
            "apply"
        } else {
            "undo"
        };
        let batch = self.reviewed(chat, digest, status, op)?;
        independent(&batch.changes)?;
        let mut reports = Vec::new();
        for change in &batch.changes {
            let disk = Slot::open(&batch.folder, &batch.identity, &change.path)
                .and_then(|slot| change.disk_state(&slot, status));
            let proposal = change.validate_proposal();
            // Never include current unreviewed bytes or a raw filesystem error.
            reports.push(json!({
                "path":change.path,
                "disk":disk.as_ref().ok(),
                "conflict":disk.err().map(failure),
                "format":proposal.as_ref().ok().copied().flatten(),
                "invalid":proposal.err().map(failure),
                "advice":paired_manifest(&batch,change)
            }));
        }
        Ok(json!({"digest":digest,"status":status,"checkedAt":now(),"files":reports}))
    }
}
