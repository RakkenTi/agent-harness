//! A self-contained Git bundle per reviewed script. Git never enters the user's
//! repository, reads its configuration, stages files, moves HEAD or uses a remote.
use super::*;
use files::Folder;
use serde::{Deserialize, Serialize};
use std::{fs, io::Read, os::windows::fs::OpenOptionsExt};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ},
    UI::Shell::FOLDERID_ProgramFiles,
};

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Receipt {
    commit: String,
    at: i64,
    path: String,
    identity: String,
    before: String,
    after: String,
    bundle: String,
}

const LIMIT: u64 = 2 * 1024 * 1024;

fn oid(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

fn sha(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

fn load(folder: &Path, commit: &str) -> Result<Receipt> {
    ensure!(oid(commit), "Choose a valid local checkpoint.");
    let file = files::readonly(&folder.join(format!("{commit}.json")), 8192)?;
    let data: Receipt = serde_json::from_reader(file)?;
    files::relative(&data.path)?;
    ensure!(
        data.commit == commit
            && mapping::script(&data.path).is_some()
            && sha(&data.identity)
            && sha(&data.before)
            && sha(&data.after)
            && sha(&data.bundle),
        "The checkpoint is invalid."
    );
    Ok(data)
}

pub(super) fn list(profile: &Path, scope: &str) -> Result<Vec<Value>> {
    if !profile.join(scope).join("checkpoints").try_exists()? {
        return Ok(Vec::new());
    }
    let dir = Folder::open(profile, &format!("{scope}/checkpoints"))?;
    let mut receipts = Vec::new();
    for entry in fs::read_dir(&dir.path)?.take(4096) {
        let name = entry?.file_name();
        if let Some(commit) = name.to_str().and_then(|s| s.strip_suffix(".json")) {
            let receipt = load(&dir.path, commit)?;
            receipts.push(json!({"commit":commit,"path":receipt.path,"at":receipt.at}));
        }
    }
    receipts.sort_by_key(|r| std::cmp::Reverse(r["at"].as_i64()));
    Ok(receipts)
}

fn git() -> Result<PathBuf> {
    let root = process::known_folder(&FOLDERID_ProgramFiles)?.canonicalize()?;
    let git = root.join("Git/mingw64/bin/git.exe");
    ensure!(
        git.is_file() && git.canonicalize()? == git,
        "Git for Windows is needed in Program Files to create local checkpoints."
    );
    Ok(git)
}

pub(super) fn available() -> bool {
    git().is_ok()
}

struct Store {
    _dir: tempfile::TempDir,
    root: PathBuf,
    program: PathBuf,
    _program_handle: fs::File,
}

impl Store {
    fn open(folder: &Path) -> Result<Self> {
        let program = git()?;
        // Git for Windows ships hard-linked, protected plumbing executables.
        let handle = fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&program)?;
        ensure!(
            files::plain(&handle.metadata()?) && handle.metadata()?.is_file(),
            "The installed Git program was redirected."
        );
        let temp = tempfile::Builder::new()
            .prefix("checkpoint-")
            .tempdir_in(folder)?;
        let repo = Self {
            root: temp.path().canonicalize()?,
            _dir: temp,
            program,
            _program_handle: handle,
        };
        repo.run(
            &[
                "init",
                "--quiet",
                "--bare",
                "--initial-branch=checkpoint",
                "--object-format=sha1",
                "--template=",
                ".",
            ],
            b"",
        )?;
        Ok(repo)
    }

    fn run(&self, args: &[&str], bytes: &[u8]) -> Result<String> {
        let mut cmd = super::tools::command(&self.program, &self.root)?;
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_AUTHOR_NAME", "Agent Harness")
            .env("GIT_COMMITTER_NAME", "Agent Harness")
            .env("GIT_AUTHOR_EMAIL", "local@invalid.example")
            .env("GIT_COMMITTER_EMAIL", "local@invalid.example")
            .env(
                "GIT_CEILING_DIRECTORIES",
                process::display(self.root.parent().unwrap()),
            )
            .args([
                "--no-pager",
                "--literal-pathspecs",
                "-c",
                "core.hooksPath=NUL",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "gc.auto=0",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args);
        let (status, out, _) = process::completed(&mut cmd, bytes, 15)?;
        ensure!(
            status.success(),
            "Local Git checkpoint failed during {}. Verify Git for Windows and free disk space.",
            args[0]
        );
        Ok(out)
    }
    fn object(&self, args: &[&str], bytes: &[u8]) -> Result<String> {
        let out = self.run(args, bytes)?;
        let value = out.trim();
        ensure!(oid(value), "Unexpected Git object identity.");
        Ok(value.to_owned())
    }
    fn create(&self, scope: &str, edit: &Edit) -> Result<(String, Vec<u8>)> {
        let context = serde_json::to_string(
            &json!({"scope":scope,"path":edit.path,"identity":edit.identity,"review":edit.ticket}),
        )?;
        let mut tree = String::new();
        for (name, content) in [
            ("before", &edit.before),
            ("after", &edit.after),
            ("context.json", &context),
        ] {
            let object = self.object(
                &["hash-object", "-w", "--stdin", "--no-filters"],
                content.as_bytes(),
            )?;
            tree.push_str(&format!("100644 blob {object}\t{name}\n"));
        }
        let tree = self.object(&["mktree"], tree.as_bytes())?;
        let commit = self.object(
            &[
                "commit-tree",
                &tree,
                "-m",
                "Reviewed Roblox script checkpoint",
            ],
            b"",
        )?;
        self.run(&["update-ref", "refs/heads/checkpoint", &commit], b"")?;
        self.run(
            &["bundle", "create", "script.bundle", "refs/heads/checkpoint"],
            b"",
        )?;
        self.run(&["bundle", "verify", "script.bundle"], b"")?;
        let mut data = Vec::new();
        files::readonly(&self.root.join("script.bundle"), LIMIT)?.read_to_end(&mut data)?;
        ensure!(!data.is_empty(), "Git did not save the script checkpoint.");
        Ok((commit, data))
    }
}

pub(super) fn save(profile: &Path, scope: &str, edit: &Edit) -> Result<String> {
    let folder = Folder::root(profile)?.descend(&format!("{scope}/checkpoints"), true)?;
    let git = Store::open(&folder.path)?;
    let (commit, data) = git.create(scope, edit)?;
    let receipt = Receipt {
        commit: commit.clone(),
        at: now(),
        path: edit.path.clone(),
        identity: edit.identity.clone(),
        before: hash(&edit.before),
        after: hash(&edit.after),
        bundle: hash(&data),
    };
    files::write_new(&folder.path, &format!("{commit}.bundle"), &data)?;
    files::write_new(
        &folder.path,
        &format!("{commit}.json"),
        &serde_json::to_vec(&receipt)?,
    )?;
    Ok(commit)
}

pub(super) fn rollback(profile: &Path, scope: &str, root: &Path, commit: &str) -> Result<Edit> {
    let folder = Folder::open(profile, &format!("{scope}/checkpoints"))?;
    let record = load(&folder.path, commit)?;
    let (current, key) = files::version(root, &record.path)?;
    ensure!(
        hash(&current) == record.after && key == record.identity,
        "The script has changed since this checkpoint. No rollback was made."
    );
    let mut bundle = Vec::new();
    files::readonly(&folder.path.join(format!("{commit}.bundle")), LIMIT)?
        .read_to_end(&mut bundle)?;
    ensure!(
        hash(&bundle) == record.bundle,
        "The local Git bundle changed."
    );
    let git = Store::open(&folder.path)?;
    files::write_new(&git.root, "script.bundle", &bundle)?;
    git.run(&["bundle", "verify", "script.bundle"], b"")?;
    git.run(&["bundle", "unbundle", "script.bundle"], b"")?;
    let blob = |name: &str| git.run(&["cat-file", "blob", &format!("{commit}:{name}")], b"");
    let identity: Value = serde_json::from_str(&blob("context.json")?)?;
    let before = blob("before")?;
    ensure!(
        identity["scope"] == scope
            && identity["path"] == record.path
            && identity["identity"] == key
            && hash(&before) == record.before
            && blob("after")? == current,
        "The checkpoint no longer matches this project."
    );
    Edit::new(record.path, key, current, before, Some(commit.to_owned()))
}
