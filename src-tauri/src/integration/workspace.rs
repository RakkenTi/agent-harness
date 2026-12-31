//! Bind the files an ordinary checkout would expose to a test, independently
//! of the candidate's commit. Only digests go into delivery receipts.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Inventory = BTreeMap<String, String>;

fn list(repo: &Path, args: &[&str], index: Option<&Path>) -> Result<String> {
    let mut cmd = command(repo, args)?;
    if let Some(file) = index {
        cmd.env("GIT_INDEX_FILE", display(file));
    }
    let data = process::output(&mut cmd, 90)?;
    ensure!(
        !data.contains('\u{fffd}'),
        "A workspace path cannot be represented safely."
    );
    Ok(data)
}

pub(super) fn inventory(root: &Path, index: Option<&Path>) -> Result<Inventory> {
    let list = list(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
        index,
    )?;
    let mut result = Inventory::new();
    let mut folded = BTreeSet::new();
    for name in list.split('\0').filter(|n| !n.is_empty()) {
        ensure!(
            folded.insert(name.to_lowercase()),
            "Resolve conflicting checkout entries before verifying the combined workspace."
        );
        let source = within(root, name, false)?;
        match fs::symlink_metadata(&source) {
            Ok(meta) => {
                ensure!(
                    meta.is_file(),
                    "Review nested workspaces or links before combining changes."
                );
                result.insert(name.to_owned(), digest(&source)?);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(result)
}

pub(super) fn identity(repo: &Path, index: Option<&Path>, contents: &Inventory) -> Result<String> {
    // Compare staged mode, object and path. Timestamps in .git/index can change
    // without an edit, including during a harmless status refresh.
    let staged = list(repo, &["ls-files", "--stage", "-z"], index)?;
    ensure!(
        staged.split('\0').filter(|s| !s.is_empty()).all(|line| {
            (line.starts_with("100644 ") || line.starts_with("100755 "))
                && line.split('\t').next().is_some_and(|s| s.ends_with(" 0"))
        }),
        "Resolve non-file entries or index conflicts before integration."
    );
    Ok(hash(serde_json::to_vec(&(hash(staged), contents))?))
}

pub(super) fn confirm(repo: &Path, index: Option<&Path>, expected: &str) -> Result<()> {
    let live = inventory(repo, index)?;
    ensure!(
        identity(repo, index, &live)? == expected,
        "The combined workspace changed. Recheck working files and staged dependencies before continuing."
    );
    Ok(())
}

/// A private filesystem copy has no .git pointer, shared index or hard links
/// back to the working directory. Never submit these files to a model.
pub(crate) struct Combined {
    _temp: tempfile::TempDir,
    pub candidate: Candidate,
    pub changed: Vec<String>,
    inputs: Inventory,
}
impl Combined {
    pub(super) fn create(
        c: &Candidate,
        dir: &Path,
        files: Inventory,
        sources: BTreeMap<String, PathBuf>,
    ) -> Result<Option<Self>> {
        let tested = inventory(&c.path, None)?;
        if files == tested {
            return Ok(None);
        }
        let temp = tempfile::Builder::new()
            .prefix("combined-")
            .tempdir_in(dir)?;
        let folder = temp.path().canonicalize()?;
        let destination = folder.join("checkout");
        fs::create_dir(&destination)?;
        for (name, expected) in &files {
            let path = within(&destination, name, false)?;
            let source = if let Some(merged) = sources.get(name) {
                merged.clone()
            } else {
                within(&c.base.repo, name, true)?
            };
            fs::create_dir_all(path.parent().context("Missing checkout folder.")?)?;
            fs::copy(source, &path)?;
            ensure!(
                digest(&path)? == *expected,
                "A file changed while preparing the combined workspace."
            );
            if tested.get(name) != Some(expected) {
                guard::file(&destination, name)?;
            }
        }
        let changed = files
            .keys()
            .chain(tested.keys())
            .filter(|k| files.get(*k) != tested.get(*k))
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut candidate = c.clone();
        candidate.path = destination;
        candidate.folder = folder;
        Ok(Some(Self {
            _temp: temp,
            candidate,
            changed,
            inputs: files,
        }))
    }
    pub(crate) fn unchanged(&self) -> Result<()> {
        for (name, expected) in &self.inputs {
            ensure!(
                digest(&within(&self.candidate.path, name, true)?)? == *expected,
                "Verification changed a combined input. Review the check before retrying."
            );
        }
        Ok(())
    }
}
