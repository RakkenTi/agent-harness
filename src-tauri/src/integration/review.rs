use super::*;
mod manual;
use crate::{
    Harness, artifacts,
    policy::Operation,
    secrets,
    store::{now, s},
};
use base64::{Engine, engine::general_purpose::STANDARD};
pub(crate) use manual::require_clear;
use serde_json::{Value, json};

#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields, default, rename_all = "camelCase")]
pub struct ReviewRequest {
    pub op: String,
    pub task: String,
    pub path: String,
    pub source: String,
    pub revision: String,
    pub digest: String,
    pub hunk: Option<usize>,
    pub token: String,
}
fn history(repo: &Path) -> Result<Value> {
    let data = git(
        repo,
        &[
            "log",
            "-60",
            "--first-parent",
            "--date=iso-strict",
            "--pretty=format:%H%x00%aI%x00%s",
        ],
    )?;
    let mut commits = vec![];
    for line in data.lines() {
        let parts = line.splitn(3, '\0').collect::<Vec<_>>();
        if parts.len() == 3 && is_sha(parts[0]) {
            commits.push(json!({"sha":parts[0],"date":parts[1],"title":secrets::redact(parts[2])}));
        }
    }
    Ok(json!(commits))
}
fn parse_status(data: &str) -> Result<Value> {
    let (mut head, mut branch) = ("", "");
    let mut files = vec![];
    for row in data.split('\0').filter(|v| !v.is_empty()) {
        if let Some(id) = row.strip_prefix("# branch.oid ") {
            head = id;
            continue;
        }
        if let Some(name) = row.strip_prefix("# branch.head ") {
            branch = name;
            continue;
        }
        if row.starts_with("# ") {
            continue;
        }
        let (xy, path) = if let Some(path) = row.strip_prefix("? ") {
            ("??", path)
        } else {
            // Consume only the metadata fields. The final path may contain spaces.
            let fields = if row.starts_with("1 ") {
                9
            } else if row.starts_with("u ") {
                11
            } else {
                bail!("Unknown Git status record.")
            };
            let mut parts = row.splitn(fields, ' ');
            let xy = parts.nth(1).context("Missing Git status.")?;
            let path = parts.nth(fields - 3).context("Missing Git path.")?;
            (xy, path)
        };
        ensure!(xy.is_ascii() && xy.len() == 2, "Invalid Git status.");
        if validate_relative(path).is_err() || path.contains('\u{fffd}') {
            continue;
        }
        let xy = xy.replace('.', " ");
        files.push(json!({"path":path,"staged":&xy[..1],"working":&xy[1..2]}))
    }
    ensure!(
        (is_sha(head) || head == "(initial)") && !branch.is_empty(),
        "Git did not report the active branch."
    );
    Ok(json!({"files":files,"branch":if branch=="(detached)"{"HEAD"}else{branch},"head":head}))
}
pub fn summary(repo: &Path) -> Result<Value> {
    let data = git(
        repo,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--no-ahead-behind",
            "--untracked-files=all",
            "--no-renames",
        ],
    )?;
    let mut summary = parse_status(&data)?;
    summary["commits"] = if summary["head"] == "(initial)" {
        json!([])
    } else {
        history(repo)?
    };
    Ok(summary)
}
fn on_branch(repo: &Path, revision: &str) -> Result<()> {
    ensure!(
        is_sha(revision),
        "Choose a commit from the repository history."
    );
    git(repo, &["merge-base", "--is-ancestor", revision, "HEAD"])
        .context("Revision is outside this branch.")?;
    Ok(())
}
fn check_commit(repo: &Path, revision: &str) -> Result<String> {
    on_branch(repo, revision)?;
    let line = value(repo, &["rev-list", "--parents", "-1", revision])?;
    let parents = line.split_whitespace().collect::<Vec<_>>();
    if let Some(first) = parents.get(1) {
        return Ok((*first).to_owned());
    }
    Ok(process::input(
        &mut command(repo, &["hash-object", "-t", "tree", "--stdin"])?,
        b"",
        8,
    )?
    .trim()
    .to_owned())
}
fn files(repo: &Path, revision: &str) -> Result<Value> {
    on_branch(repo, revision)?;
    let data = git(
        repo,
        &[
            "diff-tree",
            "--root",
            "-r",
            "-m",
            "--no-commit-id",
            "--name-only",
            "-z",
            "--no-renames",
            revision,
        ],
    )?;
    let files = data
        .split('\0')
        .filter(|v| validate_relative(v).is_ok())
        .collect::<std::collections::BTreeSet<_>>();
    Ok(json!(files))
}
fn patch(repo: &Path, r: &ReviewRequest) -> Result<Vec<u8>> {
    let parent = if r.source == "commit" {
        check_commit(repo, &r.revision)?
    } else {
        String::new()
    };
    diff_bytes(repo, r, &parent)
}
fn diff_bytes(repo: &Path, r: &ReviewRequest, parent: &str) -> Result<Vec<u8>> {
    within(repo, &r.path, false)?;
    let mut args = vec![
        "diff",
        "--no-color",
        "--full-index",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--binary",
        "--unified=3",
    ];
    match r.source.as_str() {
        "commit" => {
            ensure!(
                is_sha(parent) && is_sha(&r.revision),
                "Invalid comparison revisions."
            );
            args.extend([parent, r.revision.as_str()]);
        }
        "staged" => args.push("--cached"),
        "working" => {}
        _ => bail!("Choose working, staged or history changes."),
    }
    args.extend(["--", &r.path]);
    let bytes = raw(repo, &args)?;
    ensure!(
        bytes.len() <= 48 * 1024 * 1024,
        "Change exceeds the inline review limit."
    );
    Ok(bytes)
}
fn parts(bytes: &[u8]) -> (&[u8], Vec<&[u8]>) {
    let mut offset = 0;
    let mut cuts = vec![];
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        if line.starts_with(b"@@ ") {
            cuts.push(offset);
        }
        offset += line.len();
    }
    cuts.push(bytes.len());
    (
        &bytes[..cuts[0]],
        cuts.windows(2).map(|w| &bytes[w[0]..w[1]]).collect(),
    )
}
fn select(bytes: &[u8], index: Option<usize>) -> Result<Vec<u8>> {
    let Some(i) = index else {
        return Ok(bytes.to_vec());
    };
    let (header, hunks) = parts(bytes);
    if hunks.len() == 1 && i == 0 {
        return Ok(bytes.to_vec());
    }
    let h = String::from_utf8_lossy(header);
    ensure!(
        !h.contains("new file mode") && !h.contains("deleted file mode") && !h.contains("old mode"),
        "Review this file as a single operation."
    );
    let mut out = header.to_vec();
    out.extend_from_slice(
        hunks
            .get(i)
            .context("Selected hunk changed. Reload the diff.")?,
    );
    Ok(out)
}
fn preview(data: Option<Vec<u8>>, path: &str) -> Value {
    let Some(bytes) = data else {
        return Value::Null;
    };
    let kind = artifacts::mime(Path::new(path));
    let mut out = json!({"size":bytes.len(),"digest":hash(&bytes),"type":kind});
    if bytes.len() <= 12 * 1024 * 1024
        && matches!(
            kind,
            "image/png"
                | "image/gif"
                | "image/webp"
                | "image/jpeg"
                | "audio/wav"
                | "audio/ogg"
                | "audio/mpeg"
                | "audio/flac"
                | "audio/mp4"
                | "video/mp4"
                | "video/webm"
        )
    {
        out["url"] = json!(format!("data:{kind};base64,{}", STANDARD.encode(bytes)));
    } else if bytes.len() <= 512 * 1024 && !bytes.contains(&0) {
        out["text"] = json!(secrets::redact(&String::from_utf8_lossy(&bytes)));
    }
    out
}
fn inspect(repo: &Path, r: &ReviewRequest) -> Result<Value> {
    let checkout = if matches!(r.source.as_str(), "working" | "staged") {
        manual::checkout(repo, &r.path)?
    } else {
        Value::Null
    };
    let parent = if r.source == "commit" {
        check_commit(repo, &r.revision)?
    } else {
        String::new()
    };
    let bytes = diff_bytes(repo, r, &parent)?;
    let blob = |rev: &str| -> Result<Option<Vec<u8>>> {
        Ok(transaction::blob(repo, rev, &r.path)?.map(|(_, b)| b))
    };
    let (before, after) = match r.source.as_str() {
        "commit" => (blob(&parent)?, blob(&r.revision)?),
        "staged" => (blob("HEAD")?, blob("")?),
        _ => {
            let file = within(repo, &r.path, false)?;
            ensure!(
                !file.exists() || file.metadata()?.len() <= 48 * 1024 * 1024,
                "Open larger files in the external editor."
            );
            (
                blob("")?,
                if file.is_file() {
                    Some(fs::read(&file)?)
                } else {
                    None
                },
            )
        }
    };
    let (header, hunks) = parts(&bytes);
    let text = hunks
        .iter()
        .take(1200)
        .map(|h| {
            secrets::redact(&String::from_utf8_lossy(h))
                .chars()
                .take(160000)
                .collect::<String>()
        })
        .collect::<Vec<_>>();
    if !checkout.is_null() {
        ensure!(
            checkout == manual::checkout(repo, &r.path)?,
            "Checkout changed during inspection. Refresh the diff."
        );
    }
    let identity = hash(serde_json::to_vec(&json!([
        checkout,
        hash(&bytes),
        before.as_ref().map(hash),
        after.as_ref().map(hash),
        r.source,
        r.path,
        r.revision
    ]))?);
    Ok(
        json!({"digest":identity,"checkout":checkout,"patch":hash(&bytes),"path":r.path,"changed":!bytes.is_empty(),"header":secrets::redact(&String::from_utf8_lossy(header)).lines().take(4).collect::<Vec<_>>(),"hunks":text,"hunkCount":hunks.len(),"before":preview(before,&r.path),"after":preview(after,&r.path)}),
    )
}

pub(crate) fn reverse_commit(
    work: &WorkerTree,
    commit: &str,
    path: &str,
    hunk: Option<usize>,
    expected: &str,
) -> Result<()> {
    let repo = &work.base.repo;
    check_commit(repo, commit)?;
    let mut data = vec![];
    if !path.is_empty() {
        let r = ReviewRequest {
            path: path.to_owned(),
            source: "commit".into(),
            revision: commit.into(),
            ..Default::default()
        };
        ensure!(
            inspect(repo, &r)?["digest"] == expected,
            "The reviewed version changed."
        );
        data = select(&patch(repo, &r)?, hunk)?;
    } else {
        ensure!(hunk.is_none(), "Select a file for hunk reversal.");
        let parent = check_commit(repo, commit)?;
        for name in &work.paths {
            validate_relative(name)?;
        }
        let mut args = vec![
            "diff",
            "--binary",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--full-index",
            &parent,
            commit,
            "--",
        ];
        args.extend(work.paths.iter().map(String::as_str));
        data.extend(raw(repo, &args)?);
    }
    ensure!(!data.is_empty(), "No matching changes to reverse.");
    let mut f = NamedTempFile::new_in(&work.folder)?;
    f.write_all(&data)?;
    f.flush()?;
    git(
        &work.path,
        &[
            "apply",
            "--reverse",
            "--3way",
            "--index",
            &display(f.path()),
        ],
    )
    .context(
        "The contribution overlaps subsequent edits. Inspect both versions in the worktree.",
    )?;
    Ok(())
}
impl Harness {
    pub fn review(&self, project: &str, r: ReviewRequest) -> Result<Value> {
        let write = matches!(
            r.op.as_str(),
            "stage" | "unstage" | "restore" | "undoRestore" | "retryRestore"
        );
        let op = if write {
            Operation::Integrate
        } else {
            Operation::Read
        };
        let (p, root) = self.tool_directory(
            project,
            &r.task,
            if write { Operation::IsolatedEdit } else { op },
        )?;
        self.write(|tx| {
            let scope = crate::policy::Policy::load(tx, &p, None)?;
            ensure!(
                scope.trusted,
                "Trust this repository before running Git commands."
            );
            scope.require(op, true)
        })?;
        let _scope = self.tool_scope(project, None, &["git"])?;
        if write {
            ensure!(
                r.task.is_empty(),
                "Worker worktrees remain under their owner's control."
            );
        }
        match r.op.as_str() {
            "summary" => {
                let mut state = summary(&root)?;
                if r.task.is_empty() {
                    let rows = self.write(|tx| tx.scoped("restores", project, None))?;
                    state["restores"] = json!(manual::summary(rows, &root)?);
                }
                Ok(state)
            }
            "files" => files(&root, &r.revision),
            "inspect" => inspect(&root, &r),
            _ if write => self.edit_review(&p, &root, &r),
            _ => bail!("Unknown review operation"),
        }
    }
    fn edit_review(&self, p: &Value, root: &Path, r: &ReviewRequest) -> Result<Value> {
        let project = s(p, "id");
        let token = id();
        let key = format!("integration:{project}");
        self.write(|tx| {
            ensure!(
                tx.get("projects", project)?["permission"] == p["permission"],
                "Permissions changed."
            );
            if r.op != "retryRestore" {
                require_clear(tx, project)?;
            }
            tx.0.execute(
                "INSERT INTO leases VALUES(?,?,?,?)",
                rusqlite::params![key, token, token, now()],
            )
            .context("Wait for the current Git operation.")?;
            Ok(())
        })?;
        let result = (|| -> Result<Value> {
            if r.op == "retryRestore" {
                valid_id(&r.token)?;
                return self.retry_manual(p, r);
            }
            if r.op == "undoRestore" {
                valid_id(&r.token)?;
                let record = self.write(|tx| tx.get("restores", &r.token))?;
                ensure!(
                    record["path"] == r.path,
                    "Choose the matching restore point."
                );
                return self.begin_manual(p, record, true);
            }
            let info = inspect(root, r)?;
            ensure!(
                info["digest"] == r.digest && info["changed"] == true,
                "The selected change moved. Reload and review the new version."
            );
            let bytes = patch(root, r)?;
            ensure!(
                info["patch"] == hash(&bytes),
                "The patch changed. Review it again."
            );
            let selected = select(&bytes, r.hunk)?;
            let patch_file = NamedTempFile::new()?;
            fs::write(patch_file.path(), selected)?;
            let file = display(patch_file.path());
            match (r.op.as_str(), r.source.as_str()) {
                ("stage", "working") | ("unstage", "staged") => {
                    let mut args = vec!["apply", "--cached", "--whitespace=nowarn"];
                    if r.op == "unstage" {
                        args.push("--reverse");
                    }
                    args.push(&file);
                    ensure!(
                        inspect(root, r)?["digest"] == r.digest,
                        "Change moved. Recheck before staging."
                    );
                    git(root, &args)?;
                }
                ("restore", "working") => {
                    let location = format!("recovery/{project}/{token}");
                    let folder = within(self.profile(), &location, false)?;
                    fs::create_dir_all(&folder)?;
                    ensure!(
                        within(self.profile(), &location, true)? == folder,
                        "Check recovery path."
                    );
                    let scratch = tempfile::tempdir()?;
                    let src = within(root, &r.path, true)?;
                    let target = within(scratch.path(), &r.path, false)?;
                    fs::create_dir_all(target.parent().context("Missing folder")?)?;
                    fs::copy(&src, &target)?;
                    ensure!(
                        digest(&target)? == info["after"]["digest"],
                        "File changed while preparing restoration."
                    );
                    let current = fs::read(&target)?;
                    let crlf = current.windows(2).any(|w| w == b"\r\n");
                    let endings = if crlf && !bytes.windows(2).any(|w| w == b"\r\n") {
                        "core.autocrlf=true"
                    } else {
                        "core.autocrlf=false"
                    };
                    git(
                        scratch.path(),
                        &[
                            "-c",
                            endings,
                            "apply",
                            "--reverse",
                            "--whitespace=nowarn",
                            &file,
                        ],
                    )?;
                    let data = fs::read(&target)?;
                    let previous = s(&info["after"], "digest");
                    let manifest =
                        transaction::prepare_review(root, &folder, &r.path, previous, &data)?;
                    let record = json!({"id":token,"project":project,"path":r.path,"manifest":manifest,"checkout":info["checkout"],"before":previous,"after":hash(&data),"at":now()});
                    return self.begin_manual(p, record, false);
                }
                _ => bail!("That action is unavailable for this change."),
            }
            Ok(json!({"id":token,"project":project,"status":"applied","path":r.path,"at":now()}))
        })();
        self.write(|tx| {
            tx.0.execute(
                "DELETE FROM leases WHERE resource=? AND token=?",
                rusqlite::params![key, token],
            )?;
            if let Ok(ref record) = result {
                tx.audit(record, "Git review", &format!("{} · {}", r.op, r.path))?;
            }
            Ok(())
        })?;
        result
    }
}

#[cfg(test)]
mod restore_tests;

#[cfg(test)]
mod status_tests {
    use super::*;
    #[test]
    fn staging_conflicts_and_filenames_come_from_one_snapshot() -> Result<()> {
        let data = "# branch.oid 0123456789abcdef0123456789abcdef01234567\0# branch.head main\0# branch.ab +0 -0\x001 .M N... 100644 100644 100644 aaa bbb data/file one.txt\x001 M. N... 100644 100644 100644 ccc ddd two.gd\0u UU N... 100644 100644 100644 100644 111 222 333 merge file.gd\0? docs/new work.md\0";
        let current = parse_status(data)?;
        assert_eq!(
            current["files"],
            json!([
               {"path":"data/file one.txt","staged":" ","working":"M"},
               {"path":"two.gd","staged":"M","working":" "},
               {"path":"merge file.gd","staged":"U","working":"U"},
               {"path":"docs/new work.md","staged":"?","working":"?"}
            ])
        );
        assert!(parse_status("1 .M test").is_err());
        assert!(parse_status("# branch.oid (initial)\0# branch.head main\0").is_ok());
        Ok(())
    }
}
