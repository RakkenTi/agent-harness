//! Only auto-reconcile text conflicts against other accepted Harness commits.
//! The user's index and working tree are never used as a conflict workspace.
use super::*;
use std::collections::BTreeSet;

#[derive(Debug)]
pub struct Conflict {
    pub patch: Patch,
    pub head: Baseline,
    pub paths: Vec<String>,
    pub commits: Vec<String>,
    pub inspection: PathBuf,
}
impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "The branch has overlapping changes in {}. Both versions are in {}.",
            self.paths.join(", "),
            display(&self.inspection)
        )
    }
}
impl std::error::Error for Conflict {}

fn unmerged(tree: &Path) -> Result<Vec<String>> {
    let output = git(
        tree,
        &[
            "diff",
            "--name-only",
            "--diff-filter=U",
            "-z",
            "--no-ext-diff",
        ],
    )?;
    let mut paths = BTreeSet::new();
    for name in output.split('\0').filter(|v| !v.is_empty()) {
        validate_relative(name)?;
        ensure!(
            !name.contains('\u{fffd}'),
            "Inspect the conflicting non-UTF8 paths manually."
        );
        paths.insert(name.to_owned());
    }
    Ok(paths.into_iter().collect())
}
fn text_conflict(tree: &Path, name: &str) -> Result<()> {
    let file = within(tree, name, true)?;
    ensure!(
        file.is_file() && file.metadata()?.len() <= 1024 * 1024,
        "A binary, large or deleted file needs a user decision."
    );
    let content = fs::read_to_string(file)?;
    ensure!(
        !content.contains('\0')
            && ["<<<<<<< ", "=======", ">>>>>>> "]
                .iter()
                .all(|tag| content.lines().any(|l| l.starts_with(tag))),
        "Review the non-text or structural conflict in {name}."
    );
    Ok(())
}
fn conflicting_history(head: &Baseline, patch: &Patch, tree: &Path) -> Result<Conflict> {
    let paths = unmerged(tree)?;
    ensure!(
        !paths.is_empty() && paths.len() <= 8 && patch.base.sha != head.sha,
        "Inspect the unmerged index."
    );
    let mut commits = BTreeSet::new();
    for name in &paths {
        ensure!(
            patch.touched.contains(name) && !name.to_lowercase().ends_with("agents.md"),
            "Only ordinary assigned files may be reconciled."
        );
        ensure!(
            head.dirty.iter().all(|user| !overlap(user, name)),
            "Conflicting user edits require review."
        );
        text_conflict(tree, name)?;
        let span = format!("{}..{}", patch.base.sha, head.sha);
        let log = git(
            &head.repo,
            &[
                "rev-list",
                "--full-history",
                "--max-count=17",
                &span,
                "--",
                name,
            ],
        )?;
        ensure!(
            !log.trim().is_empty() && log.lines().all(is_sha),
            "Unknown contribution to {name}."
        );
        commits.extend(log.lines().map(str::to_owned));
        ensure!(
            commits.len() <= 16,
            "Many overlapping commits require review."
        );
    }
    Ok(Conflict {
        patch: patch.clone(),
        head: head.clone(),
        paths,
        commits: commits.into_iter().collect(),
        inspection: tree.to_owned(),
    })
}
pub(super) fn apply(head: &Baseline, patch: &Patch, tree: &Path) -> Result<()> {
    let result = checked_patch_git(
        tree,
        &[
            "apply",
            "--3way",
            "--index",
            "--whitespace=error",
            &display(&patch.file),
        ],
    );
    if let Err(error) = result {
        match conflicting_history(head, patch, tree) {
            Ok(conflict) => return Err(conflict.into()),
            Err(reason) => {
                return Err(error.context(format!(
                    "Could not combine changes. {reason} Inspect the isolated worktree at {}.",
                    display(tree)
                )));
            }
        }
    }
    Ok(())
}

pub(crate) fn reconcile(
    conflict: &Conflict,
    lab: &Path,
    key: &str,
    assigned: &[String],
) -> Result<WorkerTree> {
    let head = &conflict.head;
    let patch = &conflict.patch;
    ensure!(
        digest(&patch.file)? == patch.digest
            && patch
                .touched
                .iter()
                .all(|file| assigned.iter().any(|p| matches_path(p, file))),
        "File ownership or original patch changed."
    );
    let work = isolate(&head.repo, lab, key, head, assigned)?;
    let error = apply(head, patch, &work.path)
        .err()
        .context("The conflict changed. Regenerate the candidate.")?;
    let confirmed = error
        .downcast_ref::<Conflict>()
        .context("Conflict did not reproduce cleanly.")?;
    ensure!(
        confirmed.paths == conflict.paths && confirmed.commits == conflict.commits,
        "The overlapping contributions changed."
    );
    // Keep Git's conflict markers for the assigned worker. Restore only the
    // isolated index to HEAD so the next patch contains its complete result.
    let mut args = vec!["restore", "--staged", "--source=HEAD", "--"];
    args.extend(patch.touched.iter().map(String::as_str));
    git(&work.path, &args)?;
    ensure!(
        unmerged(&work.path)?.is_empty(),
        "Could not prepare a clean private index."
    );
    for name in &conflict.paths {
        text_conflict(&work.path, name)?;
    }
    let dirty = changes(&head.repo)?;
    ensure!(
        !dirty
            .iter()
            .any(|f| conflict.paths.iter().any(|p| overlap(p, f))),
        "New user edits need review. The worktree was preserved."
    );
    Ok(work)
}
