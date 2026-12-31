use crate::{
    artifacts::digest,
    process::{self, display},
    projects::{canonical_root, validate_relative, within},
    store::{hash, id, valid_id},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
pub(crate) mod eof;
mod guard;
pub(crate) mod merge;
pub mod review;
mod transaction;
mod workspace;
pub(crate) use transaction::{Prepared, stage};
pub(crate) fn confirm_workspace(root: &Path, expected: &str) -> Result<()> {
    workspace::confirm(root, None, expected)
}
pub use transaction::{Receipt, integrate, integrate_recorded, recover};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Baseline {
    pub repo: PathBuf,
    pub branch: String,
    pub sha: String,
    pub instructions: String,
    pub dirty: Vec<String>,
    pub worktrees: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkerTree {
    pub path: PathBuf,
    pub folder: PathBuf,
    pub base: Baseline,
    pub paths: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Patch {
    pub file: PathBuf,
    pub digest: String,
    pub touched: Vec<String>,
    pub base: Baseline,
    pub tree: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Candidate {
    pub base: Baseline,
    pub path: PathBuf,
    pub folder: PathBuf,
    pub tree: String,
    pub touched: Vec<String>,
    pub patches: Vec<Patch>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Destination {
    pub remote: String,
    pub branch: String,
    pub fingerprint: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PushReceipt {
    pub commit: String,
    pub confirmed: bool,
    pub observed: String,
}

// Git for Windows ships a launcher that sets up shell tooling. Local plumbing
// reads can use its packaged binary. Keep the launcher for writes, hooks,
// network operations, standalone copies, and non-standard installations.
fn read_binary(git: &Path, args: &[&str]) -> Option<PathBuf> {
    if !matches!(
        args.first().copied()?,
        "status"
            | "rev-parse"
            | "rev-list"
            | "ls-files"
            | "ls-tree"
            | "cat-file"
            | "merge-base"
            | "diff-tree"
            | "diff"
            | "log"
            | "show-ref"
    ) {
        return None;
    }
    let root = PathBuf::from(std::env::var_os("ProgramFiles")?).join("Git");
    if !root.is_absolute() || git != root.join("cmd/git.exe") {
        return None;
    }
    let direct = root.join("mingw64/bin/git.exe");
    let native = direct.canonicalize().ok()?;
    (native.starts_with(root.canonicalize().ok()?) && native.is_file()).then_some(direct)
}
fn command(root: &Path, args: &[&str]) -> Result<Command> {
    let git = process::find("git").context("Git is not installed. Check Settings and retry.")?;
    let mut c = process::hidden(read_binary(&git, args).unwrap_or(git));
    // A branch push permits only that delivery. Local hooks may have
    // their own effects and cannot participate in our retry protocol.
    c.args(["-c", "core.hooksPath=NUL"]);
    c.current_dir(display(root))
        .args([
            "--no-pager",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.longpaths=true",
            "-c",
            "credential.interactive=false",
            "-c",
            "submodule.recurse=false",
            // NUL is an openable, empty graft file. Git's hint about it
            // would otherwise hide the actual diff diagnostic on Windows.
            "-c",
            "advice.graftFileDeprecated=false",
            "--literal-pathspecs",
        ])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0");
    // Keep every view, including worktree creation, index queries, history,
    // recovery and delivery, on the same immutable objects and parent graph.
    c.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "NUL");
    Ok(c)
}
pub fn git(root: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = command(root, args)?;
    process::output(&mut cmd, 120)
        .with_context(|| format!("Git {} failed", args.first().copied().unwrap_or_default()))
}

// A Windows worker may write CRLF even when the index stores the exact bytes.
// Keep Git's other whitespace checks and any explicit repository or user policy.
// Collection, patch application and final validation must agree on this rule.
fn checked_patch_git(root: &Path, args: &[&str]) -> Result<String> {
    let policy = value(
        root,
        &[
            "config",
            "--default",
            "cr-at-eol",
            "--get",
            "core.whitespace",
        ],
    )?;
    if policy != "cr-at-eol" {
        return git(root, args);
    }
    let mut options = vec!["-c", "core.whitespace=cr-at-eol"];
    options.extend_from_slice(args);
    git(root, &options).with_context(|| format!("Git {} failed", args[0]))
}

fn raw(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let file = NamedTempFile::new()?;
    let null = fs::OpenOptions::new().read(true).write(true).open("NUL")?;
    let proc = process::Child::redirected(&command(root, args)?, &null, &file.reopen()?, &null)?;
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(status) = proc.try_wait()? {
            ensure!(status.success(), "Git could not read the selected revision");
            break;
        }
        ensure!(Instant::now() < end, "Git read timed out.");
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(fs::read(file.path())?)
}
pub(crate) fn tracked(root: &Path) -> Result<Vec<String>> {
    let inventory = raw(root, &["ls-files", "-z", "--cached"])?;
    Ok(std::str::from_utf8(&inventory)?
        .split_terminator('\0')
        .map(str::to_owned)
        .collect())
}
fn value(root: &Path, args: &[&str]) -> Result<String> {
    Ok(git(root, args)?.trim_end_matches(['\n', '\r']).to_owned())
}
pub fn is_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}
// Compare the relative paths the app accepts on Windows. Never rewrite the
// actual Git tree names or treat an ancestor as the same file.
pub(crate) fn path_key(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}
pub fn matches_path(allowed: &str, actual: &str) -> bool {
    let a = path_key(allowed);
    let b = path_key(actual);
    b == a || b.starts_with(&format!("{a}/"))
}
pub fn overlap(a: &str, b: &str) -> bool {
    matches_path(a, b) || matches_path(b, a)
}
pub fn changes(root: &Path) -> Result<Vec<String>> {
    let state = git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ],
    )?;
    state
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(|v| {
            let path = v.get(3..).context("Malformed Git status")?;
            ensure!(
                !path.contains('\u{fffd}'),
                "Non UTF-8 path. Resolve the affected change manually."
            );
            Ok(path.to_owned())
        })
        .collect()
}
fn instructions(root: &Path) -> Result<String> {
    let mut names = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?
    .split('\0')
    .filter(|v| {
        v.rsplit('/')
            .next()
            .is_some_and(|f| f.eq_ignore_ascii_case("AGENTS.md"))
    })
    .map(str::to_owned)
    .collect::<Vec<_>>();
    if root.join("AGENTS.md").exists() {
        names.push("AGENTS.md".into());
    }
    names.sort();
    names.dedup();
    let mut files = BTreeMap::new();
    for name in names {
        let path = within(root, &name, false)?;
        files.insert(
            name,
            if path.exists() {
                digest(&path)?
            } else {
                "missing".into()
            },
        );
    }
    Ok(hash(serde_json::to_vec(&files)?))
}
/// Prepare only the selected root. A baseline is an empty tree, never a
/// snapshot of the user's untracked files or previously staged work.
pub(crate) fn ensure_edit_base(root: &Path) -> Result<()> {
    let repo = canonical_root(root)?;
    let marker = repo.join(".git");
    match fs::symlink_metadata(&marker) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            for parent in repo.ancestors().skip(1) {
                ensure!(
                    matches!(fs::symlink_metadata(parent.join(".git")), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
                    "This folder is inside another project. Open the Git root for editing or choose a separate folder."
                );
            }
            ensure!(
                git(&repo, &["rev-parse", "--git-dir"]).is_err()
                    && !(repo.join("HEAD").try_exists()? && repo.join("objects").try_exists()?),
                "Choose a working folder outside an existing repository."
            );
            git(
                &repo,
                &["init", "--quiet", "--initial-branch=main", "--template="],
            )
            .context("Could not set up local Git history in this folder.")?;
        }
        Err(e) => return Err(e.into()),
        Ok(meta) => {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                meta.file_attributes() & 0x400 == 0,
                "Git metadata cannot be a redirected folder."
            );
        }
    }
    let top = PathBuf::from(value(&repo, &["rev-parse", "--show-toplevel"])?).canonicalize()?;
    ensure!(top == repo, "Open the repository root for editing.");
    let branch = value(&repo, &["symbolic-ref", "--quiet", "HEAD"])
        .context("Check out a branch before editing.")?;
    ensure!(
        branch.starts_with("refs/heads/"),
        "Choose a local branch before editing."
    );
    let (status, head, _) = process::completed(
        &mut command(
            &repo,
            &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        )?,
        &[],
        30,
    )?;
    if status.success() {
        ensure!(is_sha(head.trim()), "Invalid project baseline.");
        return Ok(());
    }
    ensure!(
        status.code() == Some(1)
            && marker.is_dir()
            && value(&repo, &["for-each-ref", "--count=1"])?.is_empty(),
        "Check out a branch with a valid commit before editing."
    );
    // The integration journal requires an index. Let Git lock and create
    // it without staging files or clearing an existing index.
    if !marker.join("index").try_exists()? {
        git(&repo, &["update-index", "--force-write-index"])?;
    }
    let tree = value(&repo, &["mktree"])?;
    ensure!(is_sha(&tree), "Could not create the empty Git tree.");
    let commit = value(
        &repo,
        &[
            "-c",
            "user.name=Agent Harness",
            "-c",
            "user.email=harness@localhost",
            "commit-tree",
            &tree,
            "-m",
            "Start local project history",
        ],
    )?;
    ensure!(is_sha(&commit), "Could not create a project baseline.");
    // Only create the absent ref. Never move a branch another process just created.
    git(
        &repo,
        &["update-ref", &branch, &commit, &"0".repeat(commit.len())],
    )?;
    Ok(())
}

pub fn baseline(root: &Path) -> Result<Baseline> {
    let repo = canonical_root(root)?;
    let top = PathBuf::from(value(&repo, &["rev-parse", "--show-toplevel"])?).canonicalize()?;
    ensure!(top == repo, "Open the repository root for editing.");
    let branch = value(&repo, &["symbolic-ref", "--quiet", "HEAD"])
        .context("Check out a branch before integration.")?;
    let sha = value(&repo, &["rev-parse", "--verify", "HEAD"])?;
    ensure!(
        is_sha(&sha) && branch.starts_with("refs/heads/"),
        "A committed baseline and a local branch are required."
    );
    let status = changes(&repo)?;
    let worktrees = git(&repo, &["worktree", "list", "--porcelain"])?;
    let instructions = instructions(&repo)?;
    Ok(Baseline {
        repo,
        branch,
        sha,
        instructions,
        dirty: status,
        worktrees,
    })
}
fn verify_base(repo: &Path, base: &Baseline, allow_new_head: bool) -> Result<()> {
    ensure!(
        repo.canonicalize()? == base.repo
            && value(repo, &["symbolic-ref", "--quiet", "HEAD"])? == base.branch,
        "Branch changed. Review the current branch."
    );
    if !allow_new_head {
        ensure!(
            value(repo, &["rev-parse", "HEAD"])? == base.sha,
            "The branch advanced. Rebuild and reverify the candidate."
        );
    }
    ensure!(
        instructions(repo)? == base.instructions,
        "Governing instructions changed. Start a fresh review."
    );
    Ok(())
}
/// A changed SHA is safe to retry only when the branch moved forward and
/// its project instructions still match the worker's original authority.
pub fn advanced(base: &Baseline) -> Result<Option<String>> {
    let repo = &base.repo;
    let head = value(repo, &["rev-parse", "--verify", "HEAD"])?;
    if head == base.sha {
        return Ok(None);
    }
    verify_base(repo, base, true)?;
    ensure!(
        is_sha(&head) && is_sha(&base.sha),
        "Invalid integration history."
    );
    git(repo,&["merge-base","--is-ancestor",&base.sha,&head]).context("History changed. Preserve the original worktree and review the active branch before continuing.")?;
    Ok(Some(head))
}
fn create(repo: &Path, lab: &Path, key: &str, base: &Baseline) -> Result<(PathBuf, PathBuf)> {
    valid_id(key)?;
    fs::create_dir_all(lab)?;
    let lab = canonical_root(lab)?;
    ensure!(
        !lab.starts_with(&base.repo),
        "Choose worktree storage outside the project."
    );
    let folder = within(&lab, key, false)?;
    fs::create_dir(&folder).context(
        "A worker already owns this directory. Reconcile its checkpoint before retrying.",
    )?;
    let path = folder.join("tree");
    fs::write(
        folder.join("baseline.json"),
        serde_json::to_vec_pretty(base)?,
    )?;
    git(
        repo,
        &["worktree", "add", "--detach", &display(&path), &base.sha],
    )?;
    ensure!(
        value(&path, &["rev-parse", "HEAD"])? == base.sha,
        "Wrong baseline."
    );
    Ok((path, folder))
}
pub fn isolate(
    repo: &Path,
    lab: &Path,
    key: &str,
    base: &Baseline,
    paths: &[String],
) -> Result<WorkerTree> {
    ensure!(!paths.is_empty(), "Editing workers require explicit paths");
    verify_base(repo, base, false)?;
    for name in paths {
        validate_relative(name)?;
        if repo.join("project.godot").exists() && repo.join("AGENTS.md").exists() {
            ensure!(
                !base.dirty.iter().any(|dirty| overlap(name, dirty)),
                "Worker ownership overlaps existing edits in {name}."
            );
        }
    }
    let (path, folder) = create(repo, lab, key, base)?;
    let wt = WorkerTree {
        path,
        folder,
        base: base.clone(),
        paths: paths.to_vec(),
    };
    fs::write(
        wt.folder.join("ownership.json"),
        serde_json::to_vec_pretty(&wt)?,
    )?;
    Ok(wt)
}
/// A resumed worker keeps its original checkout. Only the coordinator may
/// expand its ownership. The database remains authoritative across a crash.
pub fn resume(work: &WorkerTree, repo: &Path, assigned: &[String]) -> Result<()> {
    ensure!(
        work.paths == assigned && work.base.repo == canonical_root(repo)?,
        "The saved worktree does not belong to this assignment."
    );
    ensure!(
        within(&work.folder, "tree", true)? == work.path.canonicalize()?,
        "Invalid worktree location."
    );
    let manifest = within(&work.folder, "ownership.json", true)?;
    ensure!(
        manifest.metadata()?.len() <= 4_194_304,
        "Invalid worktree record."
    );
    let previous: WorkerTree = serde_json::from_slice(&fs::read(&manifest)?)?;
    ensure!(
        previous.folder == work.folder
            && previous.path == work.path
            && previous.base.sha == work.base.sha
            && previous.base.repo == work.base.repo
            && previous.paths.iter().all(|p| assigned.contains(p)),
        "Worktree ownership changed outside the coordinator. Review the retained files."
    );
    ensure!(
        value(&work.path, &["rev-parse", "HEAD"])? == work.base.sha,
        "Check the retained worktree before resuming."
    );
    if previous.paths != assigned {
        // New rights never authorize changes the worker made before asking.
        for path in changes(&work.path)? {
            ensure!(
                previous.paths.iter().any(|p| matches_path(p, &path)),
                "The previous worker already edited unassigned {path}. Review the checkpoint."
            );
        }
        let dirty = changes(repo)?;
        for path in assigned.iter().filter(|p| !previous.paths.contains(*p)) {
            validate_relative(path)?;
            ensure!(
                !dirty.iter().any(|p| overlap(path, p)),
                "Supporting file {path} now has local changes. Review the checkpoint."
            );
        }
        let tmp = tempfile::NamedTempFile::new_in(&work.folder)?;
        serde_json::to_writer_pretty(tmp.as_file(), work)?;
        tmp.as_file().sync_all()?;
        tmp.persist(manifest)?;
    }
    Ok(())
}
pub fn collect(work: &mut WorkerTree) -> Result<Patch> {
    collect_inner(work, false, None)
}
pub(crate) fn collect_generated(work: &WorkerTree, retry: Option<&[String]>) -> Result<Patch> {
    collect_inner(work, true, retry)
}
fn collect_inner(work: &WorkerTree, generated: bool, retry: Option<&[String]>) -> Result<Patch> {
    let root = &work.path;
    ensure!(
        value(root, &["rev-parse", "HEAD"])? == work.base.sha,
        "The worker replaced its baseline. Inspect its tree."
    );
    let touched = changes(root)?;
    ensure!(!touched.is_empty(), "No implementation changes were found.");
    for file in &touched {
        ensure!(
            work.paths.iter().any(|p| matches_path(p, file)),
            "Unowned change {file}. Inspect the retained worktree."
        );
        guard::file(root, file)?;
        let path = within(root, file, false)?;
        ensure!(
            !path.exists() || path.is_file(),
            "Indirect or unsupported change in {file}."
        );
    }
    if let Some(files) = retry {
        eof::added(root, files, &touched)?;
        ensure!(
            git(root, &["diff", "--name-only", "--no-renames", "-z"])?.is_empty()
                && names(root)?.len() == touched.len(),
            "Retained changes differ from the staged files. Review the checkout before retrying."
        );
    } else {
        git(root, &["add", "-A", "--", "."])?;
    }
    let check = || checked_patch_git(root, &["diff", "--cached", "--check"]);
    if let Err(error) = check() {
        let Some(files) = eof::diagnostic(&format!("{error:#}")).filter(|_| generated) else {
            return Err(error);
        };
        if let Some(allowed) = retry {
            ensure!(
                files.iter().all(|n| allowed.contains(n)),
                "The retained Git diagnostic changed."
            );
        }
        eof::repair(root, &files, &touched)?;
        check()?;
        ensure!(
            git(root, &["diff", "--name-only", "--no-renames", "-z"])?.is_empty()
                && changes(root)?
                    .into_iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    == touched.iter().cloned().collect(),
            "Generated inventory changed during collection."
        );
    }
    let actual = names(root)?;
    ensure!(
        actual.iter().all(|f| touched.contains(f)) && !actual.is_empty(),
        "Staged inventory differs from verified ownership."
    );
    let file = work.folder.join(format!("{}.patch", id()));
    git(
        root,
        &[
            "diff",
            "--cached",
            "--no-renames",
            "--binary",
            "--full-index",
            "--no-ext-diff",
            &format!("--output={}", display(&file)),
        ],
    )?;
    let tree = value(root, &["write-tree"])?;
    let patch = Patch {
        digest: digest(&file)?,
        file,
        touched: actual,
        base: work.base.clone(),
        tree,
    };
    fs::write(
        work.folder.join("handoff.json"),
        serde_json::to_vec_pretty(&patch)?,
    )?;
    Ok(patch)
}
fn names(path: &Path) -> Result<Vec<String>> {
    let raw = git(
        path,
        &["diff", "--cached", "--name-only", "--no-renames", "-z"],
    )?;
    Ok(raw
        .split('\0')
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect())
}
pub fn prepare(repo: &Path, lab: &Path, key: &str, patches: &[Patch]) -> Result<Candidate> {
    ensure!(!patches.is_empty(), "No worker patch available");
    let base = baseline(repo)?;
    let (path, folder) = create(repo, lab, key, &base)?;
    for patch in patches {
        verify_base(repo, &patch.base, true)?;
        if base.sha != patch.base.sha {
            git(repo,&["merge-base","--is-ancestor",&patch.base.sha,&base.sha]).context("The working branch no longer contains the approved baseline. Review the retained changes.")?;
        }
        ensure!(
            patch.digest == digest(&patch.file)?,
            "Worker patch changed."
        );
        merge::apply(&base, patch, &path)?;
    }
    let touched = names(&path)?;
    ensure!(
        !touched.is_empty()
            && touched
                .iter()
                .all(|f| patches.iter().any(|p| p.touched.contains(f))),
        "Unexpected or empty candidate."
    );
    checked_patch_git(&path, &["diff", "--cached", "--check"])?;
    let tree = value(&path, &["write-tree"])?;
    let candidate = Candidate {
        base,
        path,
        folder,
        tree,
        touched,
        patches: patches.to_vec(),
    };
    fs::write(
        candidate.folder.join("candidate.json"),
        serde_json::to_vec_pretty(&candidate)?,
    )?;
    Ok(candidate)
}
// The index is useful for collecting a patch. Before integration, establish
// ownership independently from the two immutable Git objects. This also
// catches a moved worktree HEAD and drift between the index and parent.
fn confirm_delta<'a>(
    repo: &Path,
    parent: &str,
    tree: &str,
    paths: impl Iterator<Item = &'a str>,
) -> Result<()> {
    use std::collections::BTreeSet;
    ensure!(
        is_sha(parent) && is_sha(tree),
        "Missing real parent or reviewed tree."
    );
    let expected = paths.collect::<BTreeSet<_>>();
    let bytes = raw(
        repo,
        &[
            "diff-tree",
            "-r",
            "--no-commit-id",
            "--name-only",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=none",
            "-z",
            parent,
            tree,
            "--",
        ],
    )?;
    let actual = std::str::from_utf8(&bytes)?
        .split_terminator('\0')
        .collect::<BTreeSet<_>>();
    ensure!(
        !actual.is_empty() && actual == expected,
        "Actual parent-to-tree changes do not match the reviewed ownership. Rebuild the candidate."
    );
    Ok(())
}

pub fn validate(candidate: &Candidate, accepted: &str) -> Result<()> {
    ensure!(
        candidate.tree == accepted && is_sha(accepted),
        "Review and checks do not cover this tree."
    );
    verify_base(&candidate.base.repo, &candidate.base, false)?;
    ensure!(
        candidate.touched.iter().all(|p| candidate
            .patches
            .iter()
            .any(|patch| patch.touched.contains(p))),
        "The proposed commit includes an unassigned path."
    );
    confirm_delta(
        &candidate.base.repo,
        &candidate.base.sha,
        accepted,
        candidate.touched.iter().map(String::as_str),
    )?;
    ensure!(
        value(&candidate.path, &["write-tree"])? == accepted
            && names(&candidate.path)? == candidate.touched,
        "Candidate changed after acceptance."
    );
    let extra = git(&candidate.path, &["diff", "--name-only", "--no-ext-diff"])?;
    ensure!(
        extra.is_empty(),
        "Unstaged edits invalidate candidate evidence."
    );
    let unknown = git(
        &candidate.path,
        &["ls-files", "--others", "--exclude-standard"],
    )?;
    ensure!(
        unknown.is_empty(),
        "Unexpected new files in the verified tree."
    );
    checked_patch_git(&candidate.path, &["diff", "--cached", "--check"])?;
    Ok(())
}
pub fn destination(repo: &Path) -> Result<Destination> {
    let branch = value(repo, &["symbolic-ref", "--short", "HEAD"])?;
    let remote = value(
        repo,
        &["config", "--get", &format!("branch.{branch}.remote")],
    )
    .context("No upstream remote is configured.")?;
    let target = value(
        repo,
        &["config", "--get", &format!("branch.{branch}.merge")],
    )?;
    ensure!(
        remote != "."
            && !remote.starts_with('-')
            && remote
                .bytes()
                .all(|v| v.is_ascii_alphanumeric() || b"_.-".contains(&v))
            && target.starts_with("refs/heads/"),
        "Only configured branch remotes are supported."
    );
    git(repo, &["check-ref-format", &target])?;
    let url = value(repo, &["remote", "get-url", "--push", "--all", &remote])?;
    ensure!(
        url.lines().count() == 1 && !url.starts_with("ext::") && !url.contains("://-"),
        "Review the configured push target."
    );
    ensure!(
        value(repo, &["remote", "get-url", &remote])? == url,
        "Fetch and push destinations differ. Verify the intended remote."
    );
    Ok(Destination {
        remote,
        branch: target,
        fingerprint: hash(url),
    })
}
pub fn remote_tip(repo: &Path, d: &Destination) -> Result<String> {
    ensure!(&destination(repo)? == d, "Upstream changed.");
    let reply = git(repo, &["ls-remote", "--refs", &d.remote, &d.branch])?;
    Ok(reply
        .lines()
        .find_map(|row| {
            row.split_once('\t')
                .filter(|(_, b)| *b == d.branch)
                .map(|(sha, _)| sha.into())
        })
        .unwrap_or_default())
}
pub fn push(repo: &Path, d: &Destination, commit: &str) -> Result<PushReceipt> {
    push_checked(repo, d, commit, |_| Ok(()))
}
pub(crate) fn push_checked(
    repo: &Path,
    d: &Destination,
    commit: &str,
    authorize: impl FnOnce(&str) -> Result<()>,
) -> Result<PushReceipt> {
    ensure!(is_sha(commit), "Invalid proposed commit.");
    let tip = remote_tip(repo, d)?;
    ensure!(
        tip.is_empty() || is_sha(&tip),
        "Remote reported an invalid branch identity."
    );
    if tip != commit {
        if !tip.is_empty() && git(repo, &["merge-base", "--is-ancestor", commit, &tip]).is_ok() {
            return Ok(PushReceipt {
                commit: commit.into(),
                confirmed: true,
                observed: tip,
            });
        }
        ensure!(
            value(repo, &["rev-parse", "HEAD"])? == commit,
            "The accepted branch tip changed."
        );
        if !tip.is_empty() {
            git(repo, &["merge-base", "--is-ancestor", &tip, commit])
                .context("Upstream diverged. Reconcile and verify before pushing.")?;
        }
        let outgoing = guard::outgoing(repo, &tip, commit)?;
        ensure!(
            value(repo, &["rev-parse", "HEAD"])? == commit,
            "The branch changed during preflight."
        );
        authorize(&outgoing)?;
        ensure!(&destination(repo)? == d, "Remote configuration changed.");
        ensure!(
            value(repo, &["rev-parse", "HEAD"])? == commit,
            "Accepted tip changed during authorization."
        );
        // The explicit expectation is a compare-and-swap, including absence.
        // Only the exact ancestor proven above may advance to the exact inspected
        // descendant. A stale expectation must never retry with an unchecked push.
        let expected = format!("--force-with-lease={}:{}", d.branch, tip);
        let sent = git(
            repo,
            &[
                "-c",
                "push.followTags=false",
                "-c",
                "push.pushOption=",
                "push",
                "--no-verify",
                "--recurse-submodules=no",
                "--porcelain",
                &expected,
                &d.remote,
                &format!("{commit}:{}", d.branch),
            ],
        );
        let observed = remote_tip(repo, d)
            .context("Remote outcome unknown. Check the remote receipt before retrying.")?;
        if observed != commit {
            sent?;
            bail!("Remote does not report the intended revision. Hold for reconciliation.");
        }
    }
    Ok(PushReceipt {
        commit: commit.into(),
        confirmed: true,
        observed: commit.into(),
    })
}

pub(crate) fn deliverable(repo: &Path, sha: &str, path: &str) -> Result<Vec<u8>> {
    ensure!(is_sha(sha), "Invalid artifact revision.");
    validate_relative(path)?;
    let size = value(repo, &["cat-file", "-s", &format!("{sha}:{path}")])?.parse::<usize>()?;
    ensure!(
        (1..=256 * 1024 * 1024).contains(&size),
        "Choose a nonempty tracked artifact up to 256 MiB."
    );
    let (_, data) = transaction::blob(repo, sha, path)?
        .context("Missing tracked artifact in the approved commit.")?;
    ensure!(data.len() == size, "The artifact size changed.");
    crate::secrets::inspect(data.as_slice())?;
    if let Ok(text) = std::str::from_utf8(&data) {
        ensure!(
            crate::secrets::redact(text) == text,
            "Private values detected in this deliverable."
        );
    }
    Ok(data)
}
