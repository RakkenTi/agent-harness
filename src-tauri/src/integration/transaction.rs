use super::*;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Receipt {
    pub commit: String,
    pub tree: String,
    pub previous: String,
    pub branch: String,
    pub journal: PathBuf,
    #[serde(default)]
    pub workspace: String,
    /// Exact reviewed bytes installed in the working tree, including local line endings.
    #[serde(default)]
    pub assets: BTreeMap<String, String>,
    /// New path to removed path, only for a unique byte match in this journal.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub moved_from: BTreeMap<String, String>,
}
#[derive(Debug, Serialize, Deserialize)]
struct Edit {
    path: String,
    backup: String,
    old: Option<String>,
    new: Option<String>,
    saved: String,
    next: String,
}

// Count all occurrences, including modifications. Duplicate content cannot
// distinguish a move from separate copies or assignments.
fn matched_paths(edits: &[Edit]) -> BTreeMap<String, String> {
    fn unique<'a>(
        entries: impl Iterator<Item = (&'a str, &'a Edit)>,
    ) -> BTreeMap<&'a str, Option<&'a Edit>> {
        let mut index = BTreeMap::new();
        for (digest, edit) in entries {
            index
                .entry(digest)
                .and_modify(|v| *v = None)
                .or_insert(Some(edit));
        }
        index
    }
    let old = unique(edits.iter().filter_map(|e| Some((e.old.as_deref()?, e))));
    let new = unique(edits.iter().filter_map(|e| Some((e.new.as_deref()?, e))));
    new.into_iter()
        .filter_map(|(digest, added)| {
            let added = added?;
            let removed = old.get(digest)?.as_ref()?;
            (added.old.is_none() && removed.new.is_none() && added.path != removed.path)
                .then(|| (added.path.clone(), removed.path.clone()))
        })
        .collect()
}
#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    repo: PathBuf,
    lock_id: String,
    base: String,
    branch: String,
    commit: String,
    tree: String,
    index_before: String,
    index_after: String,
    edits: Vec<Edit>,
    #[serde(default)]
    workspace_before: String,
    #[serde(default)]
    workspace_after: String,
}
pub(super) fn blob(root: &Path, rev: &str, name: &str) -> Result<Option<(String, Vec<u8>)>> {
    read_blob(root, rev, name, None)
}

fn read_blob(root: &Path, rev: &str, name: &str, index: Option<&Path>) -> Result<Option<Entry>> {
    let info = if rev.is_empty() {
        let mut cmd = command(root, &["ls-files", "--stage", "--", name])?;
        if let Some(index) = index {
            cmd.env("GIT_INDEX_FILE", display(index));
        }
        process::output(&mut cmd, 120)?
            .trim_end_matches(['\n', '\r'])
            .to_owned()
    } else {
        value(root, &["ls-tree", rev, "--", name])?
    };
    if info.is_empty() {
        return Ok(None);
    }
    ensure!(
        !info.contains('\n'),
        "Resolve staged conflicts before integration"
    );
    let mut fields = info.split_whitespace();
    let mode = fields.next().context("Missing file mode")?;
    ensure!(
        matches!(mode, "100644" | "100755"),
        "Submodules, links and directories require separate review."
    );
    if !rev.is_empty() {
        fields.next();
    }
    let sha = fields.next().context("Missing blob identity")?;
    ensure!(is_sha(sha), "Missing Git blob.");
    Ok(Some((mode.into(), raw(root, &["cat-file", "blob", sha])?)))
}
fn combine(
    repo: &Path,
    old: Option<&[u8]>,
    user: Option<&[u8]>,
    proposed: Option<&[u8]>,
    path: &str,
) -> Result<Option<Vec<u8>>> {
    if old == user {
        return Ok(proposed.map(<[u8]>::to_vec));
    }
    if user == proposed && user.is_some() {
        bail!(
            "The user already changed {path} to the proposed content. Review ownership before committing."
        );
    }
    let (Some(base), Some(current), Some(next)) = (old, user, proposed) else {
        bail!("Overlapping add or deletion in {path}. No user work was replaced.");
    };
    ensure!(
        ![base, current, next].iter().any(|b| b.contains(&0)),
        "Overlapping binary edit in {path}."
    );
    let temp = tempfile::tempdir()?;
    let mut files = Vec::new();
    for (name, bytes) in [("user", current), ("base", base), ("verified", next)] {
        let file = temp.path().join(name);
        fs::write(&file, bytes)?;
        files.push(display(&file));
    }
    git(repo, &["merge-file", "--", &files[0], &files[1], &files[2]]).with_context(|| {
        format!("Inseparable edits to {path}. Resolve the overlapping hunk first.")
    })?;
    let merged = fs::read(temp.path().join("user"))?;
    // A clean three-way merge can consume an identical hunk contributed
    // by both authors. Removing the proposal must recover the *entire*
    // user's version. This check runs independently for index and disk.
    let reverse = temp.path().join("without-proposal");
    fs::write(&reverse, &merged)?;
    let hold = || format!("Shared changes in {path}. Review hunk ownership before committing.");
    git(
        repo,
        &["merge-file", "--", &display(&reverse), &files[2], &files[1]],
    )
    .with_context(hold)?;
    ensure!(fs::read(reverse)? == current, "{}", hold());
    Ok(Some(merged))
}
// A Git index entry is a mode and a blob, or absent. Preserve staged mode
// changes independently of content edits, including in Windows worktrees
// where a script's executable bit is only visible in the index.
type Entry = (String, Vec<u8>);

fn merge_index_entry(
    repo: &Path,
    path: &str,
    base: Option<&Entry>,
    staged: Option<&Entry>,
    proposed: Option<&Entry>,
) -> Result<Option<Entry>> {
    if base == staged {
        return Ok(proposed.cloned());
    }
    let (Some((old_mode, old)), Some((user_mode, user)), Some((new_mode, next))) =
        (base, staged, proposed)
    else {
        bail!("Overlapping add or deletion in {path}. Staged changes were retained.");
    };
    ensure!(
        user_mode == old_mode || new_mode == old_mode,
        "Shared file mode change in {path}. Review staged ownership before committing."
    );
    let mode = if user_mode != old_mode {
        user_mode
    } else {
        new_mode
    };
    let data = if old == next {
        user.clone()
    } else {
        combine(repo, Some(old), Some(user), Some(next), path)?
            .context("Missing merged index entry.")?
    };
    Ok(Some((mode.clone(), data)))
}

fn update_private_index(
    repo: &Path,
    index: &Path,
    path: &str,
    entry: Option<&Entry>,
) -> Result<()> {
    let mut cmd = command(repo, &["update-index"])?;
    cmd.env("GIT_INDEX_FILE", display(index));
    if let Some((mode, data)) = entry {
        let sha = process::input(
            &mut command(repo, &["hash-object", "-w", "--stdin"])?,
            data,
            60,
        )?;
        ensure!(is_sha(sha.trim()), "Cannot write staged object.");
        cmd.args(["--add", "--cacheinfo", mode, sha.trim(), path]);
    } else {
        cmd.args(["--force-remove", "--", path]);
    }
    process::output(&mut cmd, 60)?;
    Ok(())
}
fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}
pub(super) fn index_path(repo: &Path) -> Result<PathBuf> {
    let path = PathBuf::from(value(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    )?);
    ensure!(
        path.file_name().is_some_and(|f| f == "index") && path.is_file(),
        "Cannot identify current Git index."
    );
    Ok(path)
}
fn publish_file(path: &Path, data: &[u8]) -> Result<fs::File> {
    let mut file = NamedTempFile::new_in(path.parent().context("Missing parent")?)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    Ok(file.persist_noclobber(path)?)
}
fn persist(path: &Path, data: &[u8]) -> Result<()> {
    publish_file(path, data).map(drop)
}
#[cfg(test)]
thread_local! {
    static SAVE_AT_DISPOSAL: std::cell::Cell<Option<fs::File>>=const {std::cell::Cell::new(None)};
    static PROBE_AT_DISPOSAL: std::cell::Cell<Option<bool>>=const{std::cell::Cell::new(None)};
    static TRANSIENT_INDEX: std::cell::Cell<Option<Vec<u8>>> = const { std::cell::Cell::new(None) };
    pub(super) static INTERRUPT_REVIEW: std::cell::Cell<Option<&'static str>>=const{std::cell::Cell::new(None)};
}
#[cfg(test)]
pub(super) fn interrupt_review(phase: &'static str) -> Result<()> {
    if INTERRUPT_REVIEW.get() == Some(phase) {
        INTERRUPT_REVIEW.set(None);
        bail!("interrupted review at {phase}");
    }
    Ok(())
}

// Keep intent and actual publication separate. A path and digest cannot
// distinguish a user's identical save from the file we created.
fn file_stamp(path: &Path, expected: Option<&[u8]>) -> Result<String> {
    use std::os::windows::fs::MetadataExt;
    let file = fs::File::open(path)?;
    let mut key = crate::projects::identity::object_key(&file)?;
    ensure!(
        expected.is_none_or(|owned| owned == key),
        "File replaced before recording ownership."
    );
    key.extend(file.metadata()?.last_write_time().to_le_bytes());
    Ok(hash(key))
}

fn confirm_transfer(path: &Path, edit: &Edit, proof: &Path) -> Result<()> {
    let expected = if edit.new.is_some() {
        file_stamp(path, None)?
    } else {
        ensure!(
            !path.try_exists()?,
            "A new save arrived after the deletion."
        );
        "deleted".to_owned()
    };
    ensure!(
        read(proof)?.as_deref() == Some(expected.as_bytes()),
        "Cannot confirm transfer ownership for {}. Preserve the current edit and reconcile it with the original copy before retrying.",
        edit.path
    );
    Ok(())
}

#[cfg(test)]
fn before_disposal(path: &Path) -> Result<()> {
    if let Some(mut file) = SAVE_AT_DISPOSAL.take() {
        file.write_all(b"late editor save")?;
        file.sync_all()?;
    }
    if PROBE_AT_DISPOSAL.get().is_some() {
        use std::os::windows::fs::OpenOptionsExt;
        let open = fs::File::options().write(true).share_mode(7).open(path);
        PROBE_AT_DISPOSAL.set(Some(open.is_err_and(|e| e.raw_os_error() == Some(32))));
    }
    Ok(())
}
// A delete-sharing editor can keep writing to an object after rename. Reject
// existing writers before moving the path and deny new ones through disposal.
fn reserve_original(file: &Path, backup: &Path) -> Result<fs::File> {
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_SHARE_DELETE, FILE_SHARE_READ, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let original = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(file)
        .context("A writer may still be saving this file. Close the writer and retry.")?;
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let source = wide(file);
    let target = wide(backup);
    // Both absolute paths are NUL-terminated. Never replace a sibling that
    // appeared after checking the directory.
    if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(std::io::Error::last_os_error())
            .context("Could not move the original to its recovery path.");
    }
    ensure!(
        crate::projects::identity::object_key(&original)?
            == crate::projects::identity::object_key(&fs::File::open(backup)?)?,
        "Another save arrived during the move. The displaced file is retained in the backup."
    );
    Ok(original)
}

fn discard_original(path: &Path, expected: &str, original: Option<&fs::File>) -> Result<()> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_INFO, FILE_GENERIC_READ, FILE_SHARE_READ, FileDispositionInfo,
        SetFileInformationByHandle,
    };
    // Recovery may be running after a restart with no previous handle. Lock
    // both content and identity before the last comparison, then mark only
    // that object for deletion. Any sharing conflict retains the backup.
    let held = fs::File::options()
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .context("A recovery copy is in use. Keep both files and retry after the editor closes.")?;
    if let Some(original) = original {
        ensure!(
            crate::projects::identity::object_key(original)?
                == crate::projects::identity::object_key(&held)?,
            "The recovery file changed. Keep both copies for review."
        );
    }
    ensure!(
        digest(path)? == expected,
        "Another save was retained in the backup. Review both copies."
    );
    #[cfg(test)]
    before_disposal(path)?;
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // The owned file handle and fixed-size disposition stay valid throughout
    // the call. Delete on last close also works with other read-only handles.
    if unsafe {
        SetFileInformationByHandle(
            held.as_raw_handle(),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error())
            .context("The original file was retained for recovery.");
    }
    Ok(())
}

fn install(
    root: &Path,
    change: &Edit,
    folder: &Path,
    forward: bool,
    proof: Option<&Path>,
) -> Result<()> {
    let file = within(root, &change.path, false)?;
    let (from, to, object) = if forward {
        (&change.old, &change.new, &change.next)
    } else {
        (&change.new, &change.old, &change.saved)
    };
    let parent = file.parent().context("Missing path")?;
    valid_id(&change.backup)?;
    let backup = parent.join(format!(".agent-{}.backup", &change.backup));
    let mut current = read(&file)?.map(hash);
    if forward && proof.is_some() {
        ensure!(
            current == *from && !backup.try_exists()?,
            "A save arrived before transfer. Check {}.",
            change.path
        );
    }
    if backup.try_exists()? {
        let moved = Some(digest(&backup)?);
        if !forward
            && moved == *from
            && let Some(record) = proof
        {
            confirm_transfer(&backup, change, record)?;
        }
        ensure!(
            moved == *from || moved == *to,
            "A concurrent save was retained beside {}. Review the backup.",
            change.path
        );
        if current.is_none() && moved == *to {
            persist(&file, &fs::read(&backup)?)?;
            current = moved.clone();
        }
        if current == *to || current == moved {
            discard_original(
                &backup,
                moved.as_deref().context("Missing backup digest")?,
                None,
            )?;
        } else if current.is_none() && moved == *from {
            // Reattach the original object after a stop in rollback. A new
            // copy of the same bytes would not carry its Windows identity.
            fs::hard_link(&backup, &file)?;
            discard_original(
                &backup,
                moved.as_deref().context("Missing backup digest")?,
                None,
            )?;
            current = moved;
        } else {
            bail!(
                "Another save arrived during recovery of {}. Review both files.",
                change.path
            );
        }
    }
    if &current == to {
        return Ok(());
    }
    ensure!(
        &current == from,
        "{} was edited during transfer. Recovery copies are retained.",
        change.path
    );
    if !forward && let Some(record) = proof {
        confirm_transfer(&file, change, record)?;
    }
    let content = if let Some(expected) = to {
        let data = fs::read(within(folder, object, true)?)?;
        ensure!(
            &hash(&data) == expected,
            "Recovery blob failed its digest check."
        );
        Some(data)
    } else {
        None
    };
    fs::create_dir_all(parent)?;
    ensure!(
        within(root, &change.path, false)? == file,
        "Destination redirected."
    );
    // Move aside without overwrite, then compare again. An editor saving mid-write wins.
    let original = if from.is_some() {
        ensure!(!backup.exists(), "Backup path in use.");
        let handle = reserve_original(&file, &backup)?;
        #[cfg(test)]
        interrupt_review("renamed")?;
        if !forward
            && let Some(record) = proof
            && let Err(e) = confirm_transfer(&backup, change, record)
        {
            // Do not consume a replacement between the check and rename.
            if !file.try_exists()? {
                let _ = fs::hard_link(&backup, &file);
            }
            return Err(e);
        }
        if Some(digest(&backup)?) != *from {
            let _ = persist(&file, &fs::read(&backup)?);
            bail!(
                "Concurrent edit saved in {}. Review both copies.",
                display(&backup)
            );
        }
        Some(handle)
    } else {
        None
    };
    let published = if let Some(bytes) = content {
        match publish_file(&file, &bytes) {
            Ok(handle) => Some(handle),
            Err(e) => {
                if from.is_some() && !file.exists() {
                    let _ = persist(&file, &fs::read(&backup)?);
                }
                return Err(
                    e.context("Concurrent save or transfer failure. Pending backup retained.")
                );
            }
        }
    } else {
        None
    };
    if let Some(record) = proof.filter(|_| forward) {
        let stamp = if let Some(handle) = published {
            // Bind the receipt to the temporary file's actual handle, then
            // observe its final write time after the writer closes.
            let identity = crate::projects::identity::object_key(&handle)?;
            drop(handle);
            file_stamp(&file, Some(&identity))?
        } else {
            ensure!(
                !file.try_exists()? && Some(digest(&backup)?) == *from,
                "Cannot confirm deletion ownership for {}.",
                change.path
            );
            "deleted".to_owned()
        };
        persist(record, stamp.as_bytes())?;
    }
    #[cfg(test)]
    interrupt_review("replaced")?;
    if let Some(expected) = from {
        discard_original(&backup, expected, original.as_ref())?;
    }
    Ok(())
}
fn prepare_transaction(c: &Candidate, description: &str) -> Result<(Journal, PathBuf)> {
    let root = &c.base.repo;
    let dir = c.folder.join(format!("integration-{}", id()));
    fs::create_dir(&dir)?;
    let index = index_path(root)?;
    let private = dir.join("index.new");
    let original = dir.join("index.old");
    fs::copy(&index, &original)?;
    fs::copy(&original, &private)?;
    #[cfg(test)]
    let transient = TRANSIENT_INDEX.take();
    #[cfg(test)]
    if let Some(bytes) = &transient {
        fs::write(&index, bytes)?;
    }
    let mut work_files = workspace::inventory(root, Some(&original))?;
    let workspace_before = workspace::identity(root, Some(&original), &work_files)?;
    let mut edits = Vec::new();
    for (i, name) in c.touched.iter().enumerate() {
        let path = within(root, name, false)?;
        let before = blob(root, &c.base.sha, name)?;
        // The live index can change and change back before the final checks.
        // Every staged input must come from the same captured bytes.
        let staged = read_blob(root, "", name, Some(&original))?;
        let proposed = blob(root, &c.tree, name)?;
        let work = read(&path)?;
        let stage_new = merge_index_entry(
            root,
            name,
            before.as_ref(),
            staged.as_ref(),
            proposed.as_ref(),
        )?;
        let next_content = if proposed.is_some() {
            read(&within(&c.path, name, true)?)?
        } else {
            None
        };
        // Git blobs and Windows checkouts can differ. Merge both sides in
        // their own byte representation, including each original terminator.
        let checked_out = if before.is_some() {
            let attr = raw(root, &["check-attr", "-z", "filter", "--", name])?;
            ensure!(
                matches!(
                    attr.split(|b| *b == 0).nth(2),
                    Some(b"unspecified" | b"unset")
                ),
                "A custom checkout filter needs review before combining {name}."
            );
            Some(raw(
                root,
                &["cat-file", "--filters", &format!("{}:{name}", c.base.sha)],
            )?)
        } else {
            None
        };
        let working_new = combine(
            root,
            checked_out.as_deref(),
            work.as_deref(),
            next_content.as_deref(),
            name,
        )?;
        update_private_index(root, &private, name, stage_new.as_ref())?;
        let saved = format!("{i}.before");
        let new = format!("{i}.after");
        if let Some(ref v) = work {
            persist(&dir.join(&saved), v)?;
        }
        if let Some(ref v) = working_new {
            persist(&dir.join(&new), v)?;
        }
        edits.push(Edit {
            path: name.clone(),
            backup: id(),
            old: work.map(hash),
            new: working_new.map(hash),
            saved,
            next: new,
        });
    }
    #[cfg(test)]
    if transient.is_some() {
        fs::copy(&original, &index)?;
    }
    let commit = value(
        root,
        &["commit-tree", &c.tree, "-p", &c.base.sha, "-m", description],
    )?;
    ensure!(is_sha(&commit), "Commit could not be created");
    projected(&mut work_files, &edits)?;
    let workspace_after = workspace::identity(root, Some(&private), &work_files)?;
    let journal = Journal {
        workspace_before,
        workspace_after,
        lock_id: id(),
        repo: root.clone(),
        base: c.base.sha.clone(),
        branch: c.base.branch.clone(),
        tree: c.tree.clone(),
        commit,
        index_before: digest(&original)?,
        index_after: digest(&private)?,
        edits,
    };
    persist(
        &dir.join("journal.json"),
        &serde_json::to_vec_pretty(&journal)?,
    )?;
    Ok((journal, dir))
}

fn shadow_path(index: &Path, j: &Journal) -> Result<PathBuf> {
    valid_id(&j.lock_id)?;
    Ok(index.with_file_name(format!(".agent-index-{}", j.lock_id)))
}
fn owns_lock(lock: &Path, shadow: &Path, j: &Journal) -> bool {
    same_file::is_same_file(lock, shadow).unwrap_or(false)
        && digest(lock).is_ok_and(|d| d == j.index_after)
}
fn lock_index(j: &Journal, dir: &Path) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let index = index_path(&j.repo)?;
    let lock = index.with_extension("lock");
    let shadow = shadow_path(&index, j)?;
    let bytes = fs::read(dir.join("index.new"))?;
    ensure!(hash(&bytes) == j.index_after, "Proposed index changed.");
    persist(&shadow, &bytes)?;
    // An ordinary lock with identical contents still belongs to someone else. Keep the
    // second hard link for an identity check across process death or power loss.
    if let Err(e) = fs::hard_link(&shadow, &lock) {
        fs::remove_file(&shadow)?;
        return Err(e).context(
            "Git is busy or the volume cannot hard-link its index. Check the operation and retry.",
        );
    }
    Ok((index, lock, shadow))
}
fn transfer(root: &Path, dir: &Path, i: usize, edit: &Edit) -> Result<()> {
    if edit.old == edit.new {
        return Ok(());
    }
    persist(&dir.join(format!("transfer-{i}")), edit.path.as_bytes())?;
    #[cfg(test)]
    interrupt_review("transfer-recorded")?;
    install(
        root,
        edit,
        dir,
        true,
        Some(&dir.join(format!("applied-{i}"))),
    )
}

fn apply_prepared(j: &Journal, dir: &Path, guard: impl Fn() -> Result<()>) -> Result<()> {
    let root = &j.repo;
    // A new editor can appear between review and journal preparation.
    if let Err(busy) =
        crate::game::editor::before_write(root, j.edits.iter().map(|e| e.path.as_str()))
    {
        persist(&dir.join("reverted"), j.base.as_bytes())?;
        return Err(busy);
    }
    let (index, lock, shadow) = lock_index(j, dir)?;
    let result = (|| -> Result<()> {
        ensure!(
            digest(&index)? == j.index_before,
            "Staged changes arrived. Reverify with the new index."
        );
        ensure!(
            value(root, &["symbolic-ref", "HEAD"])? == j.branch
                && value(root, &["rev-parse", "HEAD"])? == j.base,
            "Branch changed."
        );
        workspace::confirm(root, None, &j.workspace_before)?;
        persist(&dir.join("lock-owned"), j.index_after.as_bytes())?;
        for (i, edit) in j.edits.iter().enumerate() {
            ensure!(
                read(&within(root, &edit.path, false)?)?.map(hash) == edit.old,
                "Late edit to {}. Reverify the file.",
                edit.path
            );
            guard()?;
            transfer(root, dir, i, edit)?;
        }
        ensure!(
            value(root, &["symbolic-ref", "HEAD"])? == j.branch
                && digest(&index)? == j.index_before
                && owns_lock(&lock, &shadow, j),
            "Concurrent branch or index change."
        );
        for (i, edit) in j.edits.iter().enumerate() {
            let file = within(root, &edit.path, false)?;
            if edit.old != edit.new {
                confirm_transfer(&file, edit, &dir.join(format!("applied-{i}")))?;
            }
            ensure!(
                read(&file)?.map(hash) == edit.new,
                "User saved during integration."
            );
        }
        workspace::confirm(root, Some(&shadow), &j.workspace_after)?;
        guard()?;
        git(
            root,
            &[
                "update-ref",
                "-m",
                "Agent Harness verified integration",
                &j.branch,
                &j.commit,
                &j.base,
            ],
        )?;
        ensure!(
            owns_lock(&lock, &shadow, j),
            "Git lock ownership changed. Review the journal."
        );
        fs::rename(&lock, &index)?;
        fs::remove_file(&shadow)?;
        persist(&dir.join("complete"), j.commit.as_bytes())?;
        Ok(())
    })();
    if let Err(e) = result {
        if !dir.join("lock-owned").try_exists()? && owns_lock(&lock, &shadow, j) {
            fs::remove_file(&lock)?;
            fs::remove_file(&shadow)?;
            persist(&dir.join("reverted"), j.base.as_bytes())?;
        } else if let Err(rec) = recover(root, dir) {
            bail!("{e:#}. Recovery held: {rec:#}");
        }
        return Err(e);
    }
    Ok(())
}
pub fn integrate(candidate: &Candidate, description: &str, accepted: &str) -> Result<Receipt> {
    integrate_recorded(candidate, description, accepted, |_, _| Ok(()))
}
pub fn integrate_recorded(
    candidate: &Candidate,
    description: &str,
    accepted: &str,
    prepared: impl FnOnce(&Receipt, &str) -> Result<()>,
) -> Result<Receipt> {
    stage(candidate, description, accepted)?.apply(candidate, prepared)
}

pub(crate) struct Prepared {
    journal: Journal,
    dir: PathBuf,
    proof: String,
}

pub(crate) fn stage(candidate: &Candidate, description: &str, accepted: &str) -> Result<Prepared> {
    validate(candidate, accepted)?;
    ensure!(
        !description.is_empty()
            && description.len() <= 300
            && !description.chars().any(char::is_control),
        "Use a short commit title"
    );
    crate::game::editor::before_write(
        &candidate.base.repo,
        candidate.touched.iter().map(String::as_str),
    )?;
    let (journal, dir) = prepare_transaction(candidate, description)?;
    let proof = digest(&dir.join("journal.json"))?;
    Ok(Prepared {
        journal,
        dir,
        proof,
    })
}

fn projected(files: &mut workspace::Inventory, edits: &[Edit]) -> Result<()> {
    for e in edits {
        ensure!(
            files.get(&e.path) == e.old.as_ref(),
            "A working file changed during preparation. Check {} and retry.",
            e.path
        );
        if let Some(next) = &e.new {
            files.insert(e.path.clone(), next.clone());
        } else {
            files.remove(&e.path);
        }
    }
    Ok(())
}

impl Prepared {
    pub(crate) fn workspace(&self) -> &str {
        &self.journal.workspace_after
    }

    pub(crate) fn preview(&self, c: &Candidate) -> Result<Option<workspace::Combined>> {
        let j = &self.journal;
        let mut live = workspace::inventory(&j.repo, None)?;
        ensure!(
            workspace::identity(&j.repo, None, &live)? == j.workspace_before,
            "Combined workspace changed before verification."
        );
        projected(&mut live, &j.edits)?;
        let sources = j
            .edits
            .iter()
            .filter(|e| e.new.is_some())
            .map(|e| (e.path.clone(), self.dir.join(&e.next)))
            .collect();
        workspace::Combined::create(c, &self.dir, live, sources)
    }

    pub(crate) fn apply(
        self,
        c: &Candidate,
        prepared: impl FnOnce(&Receipt, &str) -> Result<()>,
    ) -> Result<Receipt> {
        self.apply_guarded(c, prepared, || Ok(()))
    }

    pub(crate) fn apply_guarded(
        self,
        c: &Candidate,
        prepared: impl FnOnce(&Receipt, &str) -> Result<()>,
        guard: impl Fn() -> Result<()>,
    ) -> Result<Receipt> {
        let Self {
            journal,
            dir,
            proof,
        } = self;
        ensure!(
            c.base.repo == journal.repo
                && c.base.sha == journal.base
                && c.base.branch == journal.branch,
            "Workspace proposal no longer belongs to this branch."
        );
        validate(c, &journal.tree)?;
        ensure!(
            proof == digest(&dir.join("journal.json"))?,
            "Workspace journal changed."
        );
        let receipt = Receipt {
            previous: journal.base.clone(),
            commit: journal.commit.clone(),
            tree: journal.tree.clone(),
            branch: journal.branch.clone(),
            journal: dir.clone(),
            workspace: journal.workspace_after.clone(),
            moved_from: matched_paths(&journal.edits),
            assets: journal
                .edits
                .iter()
                .filter_map(|edit| Some((edit.path.clone(), edit.new.clone()?)))
                .collect(),
        };
        prepared(&receipt, &proof)?;
        apply_prepared(&journal, &dir, guard)?;
        ensure!(
            value(&journal.repo, &["rev-parse", "HEAD^{tree}"])? == journal.tree,
            "Reconcile final tree before any push."
        );
        workspace::confirm(&journal.repo, None, &journal.workspace_after)?;
        Ok(receipt)
    }
}
// A rollback can be interrupted too. Once a file is reconciled, a later
// save belongs to the user even when it matches the previous proposal.
fn restore_transfer(repo: &Path, dir: &Path, i: usize, edit: &Edit) -> Result<()> {
    let Some(marker) = read(&dir.join(format!("transfer-{i}")))? else {
        return Ok(());
    };
    ensure!(
        marker == edit.path.as_bytes(),
        "Transfer record differs from the journal."
    );
    let done = dir.join(format!("restored-{i}"));
    let retained = dir.join(format!("retained-{i}"));
    for path in [&done, &retained] {
        if let Some(record) = read(path)? {
            ensure!(
                record == edit.path.as_bytes(),
                "Restoration record differs from the journal."
            );
            return Ok(());
        }
    }
    let file = within(repo, &edit.path, false)?;
    let current = read(&file)?.map(hash);
    valid_id(&edit.backup)?;
    let backup = file
        .parent()
        .context("Missing parent")?
        .join(format!(".agent-{}.backup", edit.backup));
    let proof = dir.join(format!("applied-{i}"));
    if current != edit.old && !proof.try_exists()? {
        // A journaled intent is not evidence of a move. Only a confirmed
        // rename of the original into its separate backup can be reversed.
        ensure!(
            current.is_none() && backup.try_exists()? && Some(digest(&backup)?) == edit.old,
            "Transfer ownership is uncertain for {}. Keep your edit and reconcile with the original in the recovery folder before retrying.",
            edit.path
        );
    }
    if current != edit.new && current != edit.old && !backup.try_exists()? {
        // A third value with no pending file move is a concurrent save.
        // A read error, a locked file or a partial move must stay unresolved.
        return persist(&retained, edit.path.as_bytes());
    }
    install(repo, edit, dir, false, Some(&proof))?;
    ensure!(
        read(&file)?.map(hash) == edit.old && !backup.try_exists()?,
        "Restored bytes not confirmed."
    );
    persist(&done, edit.path.as_bytes())
}

fn roll_back_files(
    j: &Journal,
    dir: &Path,
    index: &Path,
    lock: &Path,
    shadow: &Path,
) -> Result<()> {
    let checked = dir.join("restoration-verified");
    if let Some(record) = read(&checked)? {
        ensure!(
            record == j.index_before.as_bytes(),
            "Restored index identity changed."
        );
    } else {
        ensure!(
            owns_lock(lock, shadow, j),
            "Index lock disappeared. Inspect recovery files before continuing."
        );
        crate::game::editor::before_write(&j.repo, j.edits.iter().map(|edit| edit.path.as_str()))?;
        let mut errors = vec![];
        for (i, edit) in j.edits.iter().enumerate() {
            if let Err(err) = restore_transfer(&j.repo, dir, i, edit) {
                errors.push(format!("{}: {err:#}", edit.path));
            }
        }
        ensure!(
            errors.is_empty(),
            "Rollback is incomplete. Close the affected files and retry recovery. {}",
            errors.join(" ")
        );
        ensure!(
            digest(index)? == j.index_before && owns_lock(lock, shadow, j),
            "The original index could not be confirmed."
        );
        persist(&checked, j.index_before.as_bytes())?;
    }
    // This phase is idempotent across a stop between releasing our lock
    // and persisting the final marker. Never remove a replacement lock.
    ensure!(
        digest(index)? == j.index_before
            && value(&j.repo, &["symbolic-ref", "HEAD"])? == j.branch
            && value(&j.repo, &["rev-parse", "HEAD"])? == j.base,
        "Branch or staged work changed during rollback."
    );
    if lock.try_exists()? {
        ensure!(
            owns_lock(lock, shadow, j),
            "Another process owns the index lock."
        );
        fs::remove_file(lock)?;
    }
    if shadow.try_exists()? {
        ensure!(digest(shadow)? == j.index_after, "Shadow index changed.");
        fs::remove_file(shadow)?;
    }
    persist(&dir.join("reverted"), j.base.as_bytes())
}

pub fn recover(repo: &Path, dir: &Path) -> Result<String> {
    let j: Journal = serde_json::from_slice(&fs::read(within(dir, "journal.json", true)?)?)?;
    ensure!(
        j.repo == repo.canonicalize()? && value(repo, &["symbolic-ref", "HEAD"])? == j.branch,
        "Return to the original branch before recovery."
    );
    ensure!(
        is_sha(&j.commit) && is_sha(&j.base) && is_sha(&j.tree),
        "Malformed integration receipt."
    );
    ensure!(
        value(repo, &["rev-parse", &format!("{}^{{tree}}", j.commit)])? == j.tree
            && value(repo, &["rev-parse", &format!("{}^", j.commit)])? == j.base,
        "Unexpected commit history."
    );
    confirm_delta(
        repo,
        &j.base,
        &j.tree,
        j.edits.iter().map(|e| e.path.as_str()),
    )?;
    let tip = value(repo, &["rev-parse", "HEAD"])?;
    ensure!(
        tip == j.base || tip == j.commit,
        "Another commit arrived. Reconcile the retained journal manually."
    );
    if let Some(marker) = read(&dir.join("complete"))? {
        ensure!(
            marker == j.commit.as_bytes() && tip == j.commit,
            "Completed integration no longer matches the branch."
        );
        return Ok(tip);
    }
    if let Some(marker) = read(&dir.join("reverted"))? {
        ensure!(
            marker == j.base.as_bytes() && tip == j.base,
            "Rollback record no longer matches the branch."
        );
        ensure!(
            !dir.join("lock-owned").try_exists()?
                || read(&dir.join("restoration-verified"))?.as_deref()
                    == Some(j.index_before.as_bytes()),
            "Unconfirmed earlier rollback. Inspect the preserved recovery journal."
        );
        return Ok(tip);
    }
    let index = index_path(repo)?;
    let lock = index.with_extension("lock");
    let shadow = shadow_path(&index, &j)?;
    let forward = tip == j.commit;
    let actual = digest(&index)?;
    let owned = owns_lock(&lock, &shadow, &j);
    if !dir.join("lock-owned").try_exists()? && !forward {
        if owned {
            fs::remove_file(&lock)?;
        }
        if shadow.exists() && digest(&shadow)? == j.index_after {
            fs::remove_file(&shadow)?;
        }
        persist(&dir.join("reverted"), j.base.as_bytes())?;
        return Ok(tip);
    }
    ensure!(
        actual == j.index_before || (forward && actual == j.index_after),
        "Staged work changed. Preserving the new index."
    );
    ensure!(
        !lock.try_exists()? || owned,
        "Another process owns the index lock."
    );
    if forward {
        // The ref advances only after all transfers. Even a return to the
        // original bytes is a later user edit. Only the index can be pending.
        if actual != j.index_after {
            ensure!(
                owned,
                "Index lock disappeared. Inspect recovery files before continuing."
            );
            fs::rename(&lock, &index)?;
        } else if owned {
            fs::remove_file(&lock)?;
        }
    } else {
        roll_back_files(&j, dir, &index, &lock, &shadow)?;
        return Ok(tip);
    }
    if shadow.try_exists()? && digest(&shadow)? == j.index_after {
        fs::remove_file(shadow)?;
    }
    persist(&dir.join("complete"), tip.as_bytes())?;
    Ok(tip)
}

/// Finish both verified private copies before the database makes this
/// operation eligible for recovery. No project file has moved at this point.
pub(super) fn prepare_review(
    root: &Path,
    folder: &Path,
    path: &str,
    expected: &str,
    bytes: &[u8],
) -> Result<String> {
    let old = fs::read(within(root, path, true)?)?;
    ensure!(hash(&old) == expected, "The file changed during review.");
    persist(&folder.join("before"), &old)?;
    persist(&folder.join("after"), bytes)?;
    let change = Edit {
        path: path.into(),
        backup: id(),
        old: Some(expected.into()),
        new: Some(hash(bytes)),
        saved: "before".into(),
        next: "after".into(),
    };
    let manifest = serde_json::to_vec(&change)?;
    persist(&folder.join("restore.json"), &manifest)?;
    Ok(hash(manifest))
}

/// Normal transfers and recovery share the same verified journal. Recovery
/// may fill a gap proved by the sibling backup, never replace a newer save.
pub(super) fn apply_review(
    root: &Path,
    folder: &Path,
    record: &serde_json::Value,
    reopening: bool,
) -> Result<&'static str> {
    use crate::store::s;
    let manifest = fs::read(within(folder, "restore.json", true)?)?;
    ensure!(
        hash(&manifest) == s(record, "manifest"),
        "Review recovery record changed."
    );
    let edit: Edit = serde_json::from_slice(&manifest)?;
    let path = s(record, "path");
    valid_id(&edit.backup)?;
    let before = s(record, "before");
    let after = s(record, "after");
    ensure!(
        edit.path == path
            && edit.old.as_deref() == Some(before)
            && edit.new.as_deref() == Some(after)
            && edit.saved == "before"
            && edit.next == "after"
            && before != after,
        "Restore identity changed."
    );
    ensure!(
        digest(&within(folder, "before", true)?)? == before
            && digest(&within(folder, "after", true)?)? == after,
        "The recovery copies need inspection."
    );
    crate::game::editor::before_write(root, [path])?;
    let (forward, from, to, done, unchanged) = match s(record, "status") {
        "restoring" => (true, before, after, "saved", "cancelled"),
        "undoing" => (false, after, before, "restored", "saved"),
        _ => bail!("No interrupted restore."),
    };
    let file = within(root, path, false)?;
    if reopening {
        let parent = file.parent().context("Missing recovery folder")?;
        let backup = within(parent, &format!(".agent-{}.backup", edit.backup), false)?;
        let current = read(&file)?.map(hash);
        let moved = read(&backup)?.map(hash);
        if let Some(moved) = moved.as_deref() {
            ensure!(
                moved == from,
                "A different save was retained beside the file. Check both copies."
            );
        }
        match current.as_deref() {
            None if moved.is_some() => {
                // The previous process stopped between the rename and creation.
                // persist_noclobber leaves an intervening save untouched.
                let bytes = fs::read(within(
                    folder,
                    if forward { "after" } else { "before" },
                    true,
                )?)?;
                ensure!(hash(&bytes) == to, "Recovery copy changed.");
                persist(&file, &bytes)?;
            }
            Some(d) if d == to => {}
            Some(d) if d == from => {
                if moved.is_some() {
                    discard_original(&backup, from, None)?;
                }
                return Ok(unchanged);
            }
            _ => return Ok("preserved"),
        }
        if moved.is_some() {
            discard_original(&backup, from, None)?;
        }
    } else {
        ensure!(digest(&file)? == from, "File changed during review.");
        install(root, &edit, folder, forward, None)?;
    }
    if read(&file)?.map(hash).as_deref() != Some(to) {
        return Ok("preserved");
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_and_rollback_never_discard_delete_shared_editor_saves() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        for forward in [true, false] {
            for existing in [true, false] {
                let d = tempfile::tempdir()?;
                let root = d.path().join("repo");
                let dir = d.path().join("journal");
                fs::create_dir(&root)?;
                fs::create_dir(&dir)?;
                let file = root.join("notes.md");
                let edit = Edit {
                    path: "notes.md".into(),
                    backup: id(),
                    old: Some(hash("old")),
                    new: Some(hash("new")),
                    saved: "before".into(),
                    next: "after".into(),
                };
                fs::write(dir.join("before"), "old")?;
                fs::write(dir.join("after"), "new")?;
                fs::write(&file, "old")?;
                if !forward {
                    transfer(&root, &dir, 0, &edit)?;
                }
                if existing {
                    let writer = fs::File::options().write(true).share_mode(7).open(&file)?;
                    SAVE_AT_DISPOSAL.set(Some(writer));
                } else {
                    PROBE_AT_DISPOSAL.set(Some(false));
                }
                let outcome = if forward {
                    transfer(&root, &dir, 0, &edit)
                } else {
                    restore_transfer(&root, &dir, 0, &edit)
                };
                if existing {
                    // A safe refusal leaves the editor writing to its original path.
                    // Otherwise it wrote to the moved file immediately before deletion.
                    if let Some(mut writer) = SAVE_AT_DISPOSAL.take() {
                        writer.write_all(b"late editor save")?;
                        writer.sync_all()?;
                    }
                    assert_eq!(
                        fs::read(&file)?,
                        b"late editor save",
                        "Lost a concurrent save, forward={forward}"
                    );
                    assert!(outcome.is_err());
                } else {
                    outcome?;
                    assert_eq!(
                        PROBE_AT_DISPOSAL.take(),
                        Some(true),
                        "writer opened at final comparison"
                    );
                    assert_eq!(fs::read(&file)?, if forward { b"new" } else { b"old" });
                }
            }
        }
        Ok(())
    }

    #[test]
    fn hub_authority_loss_after_first_transfer_restores_project_and_index() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("reserved");
        let lab = dir.path().join("work");
        fs::create_dir_all(&repo)?;
        let paths = ["a.txt", "b.txt"];
        for path in paths {
            fs::write(repo.join(path), "before\n")?;
        }
        git(&repo, &["init", "-b", "main"])?;
        git(&repo, &["config", "user.name", "Fixture"])?;
        git(&repo, &["config", "user.email", "test@example.invalid"])?;
        git(&repo, &["config", "core.autocrlf", "false"])?;
        git(&repo, &["add", "."])?;
        git(&repo, &["commit", "-m", "Base"])?;
        let base = baseline(&repo)?;
        let mut worker = isolate(&repo, &lab, "worker", &base, &paths.map(String::from))?;
        for path in paths {
            fs::write(worker.path.join(path), "after\n")?;
        }
        let candidate = prepare(&repo, &lab, "test", &[collect(&mut worker)?])?;
        let proposal = stage(&candidate, "Test edit", &candidate.tree)?;
        let index = index_path(&repo)?;
        let saved = fs::read(&index)?;
        let checks = std::cell::Cell::new(0);
        let result = proposal.apply_guarded(&candidate, |_, _| Ok(()), || {
            checks.set(checks.get() + 1);
            ensure!(checks.get() == 1, "Lost ownership");
            Ok(())
        });
        assert!(result.err().unwrap().to_string().contains("Lost ownership"));
        assert_eq!(checks.get(), 2);
        assert_eq!(fs::read(&index)?, saved);
        assert_eq!(value(&repo, &["rev-parse", "HEAD"])?, base.sha);
        for path in paths {
            assert_eq!(fs::read_to_string(repo.join(path))?, "before\n");
        }
        Ok(())
    }

    #[test]
    fn staged_merges_use_one_index_snapshot_across_multiple_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("snapshot repo");
        let lab = dir.path().join("work");
        fs::create_dir_all(&repo)?;
        git(&repo, &["init", "-b", "main"])?;
        git(&repo, &["config", "user.name", "Fixture"])?;
        git(&repo, &["config", "user.email", "test@example.invalid"])?;
        git(&repo, &["config", "core.autocrlf", "false"])?;
        let paths = ["one.txt", "two.txt"];
        let basis = "first\n2\n3\n4\nmiddle\n6\n7\n8\nlast\n";
        for path in paths {
            fs::write(repo.join(path), basis)?;
        }
        git(&repo, &["add", "."])?;
        git(&repo, &["commit", "-m", "Base"])?;
        let base = baseline(&repo)?;
        let mut w = isolate(&repo, &lab, "worker", &base, &paths.map(String::from))?;
        for path in paths {
            fs::write(w.path.join(path), basis.replace("first", "worker"))?;
            fs::write(
                repo.join(path),
                basis.replace("middle", "temporary staging"),
            )?;
        }
        let c = prepare(&repo, &lab, "snapshot", &[collect(&mut w)?])?;
        git(&repo, &["add", "."])?;
        let index = index_path(&repo)?;
        let temporary = fs::read(&index)?;
        for path in paths {
            fs::write(repo.join(path), basis.replace("middle", path))?;
        }
        git(&repo, &["add", "."])?;
        for path in paths {
            fs::write(
                repo.join(path),
                basis.replace("middle", path).replace("last", "working"),
            )?;
        }
        let initial = fs::read(&index)?;
        assert_ne!(initial, temporary);
        // Replace the live index between the two snapshots and the first
        // staged lookup, restoring it after the final lookup, before preview.
        TRANSIENT_INDEX.set(Some(temporary));
        let proposal = stage(&c, "Verified update", &c.tree)?;
        assert!(TRANSIENT_INDEX.take().is_none());
        assert_eq!(fs::read(&index)?, initial);
        let preview = proposal.preview(&c)?;
        drop(preview);
        proposal.apply(&c, |_, _| Ok(()))?;
        for path in paths {
            let committed = basis.replace("first", "worker");
            let staged = committed.replace("middle", path);
            assert_eq!(git(&repo, &["show", &format!("HEAD:{path}")])?, committed);
            assert_eq!(git(&repo, &["show", &format!(":{path}")])?, staged);
            assert_eq!(
                fs::read_to_string(repo.join(path))?,
                staged.replace("last", "working")
            );
        }
        Ok(())
    }

    #[test]
    fn index_ownership_covers_modes_additions_and_deletions() -> Result<()> {
        let repo = tempfile::tempdir()?;
        for (a, b) in [("100644", "100755"), ("100755", "100644")] {
            let original = (a.to_owned(), b"base".to_vec());
            let user = (b.to_owned(), original.1.clone());
            let edit = (a.to_owned(), b"changed".to_vec());
            let both = (b.to_owned(), edit.1.clone());
            let merge = |base, staged, proposal| {
                merge_index_entry(repo.path(), "tool.sh", base, staged, proposal)
            };
            let base = Some(&original);
            assert!(merge(base, Some(&user), None).is_err());
            assert!(merge(base, Some(&user), Some(&both)).is_err());
            assert!(merge(base, None, Some(&user)).is_err());
            assert!(merge(None, Some(&user), Some(&edit)).is_err());
            assert_eq!(merge(base, base, None)?, None);
            assert_eq!(merge(base, Some(&user), Some(&edit))?, Some(both.clone()));
            assert_eq!(merge(base, Some(&edit), Some(&user))?, Some(both));
        }
        Ok(())
    }

    #[test]
    fn interrupted_integration_preserves_the_user_and_reconciles_both_sides_of_ref_change()
    -> Result<()> {
        for step in 0..=6 {
            let d = tempfile::tempdir()?;
            let repo = d.path().join("test repo");
            fs::create_dir(&repo)?;
            let lab = d.path().join("work");
            git(&repo, &["init", "-b", "main"])?;
            git(&repo, &["config", "user.email", "test@example.invalid"])?;
            git(&repo, &["config", "user.name", "Fixture"])?;
            git(&repo, &["config", "core.autocrlf", "false"])?;
            let basis = "initial\n2\r\n3\n4\r\n5\n6\nend";
            let user_bytes = basis.replace("end", "retained");
            let updated = user_bytes.replace("initial", "accepted");
            fs::write(repo.join("one"), basis)?;
            git(&repo, &["config", "core.filemode", "false"])?;
            git(&repo, &["add", "--chmod=-x", "one"])?;
            let executable = step % 2 == 1;
            if executable {
                git(&repo, &["update-index", "--chmod=+x", "one"])?;
            }
            git(&repo, &["commit", "-m", "base"])?;
            let base = baseline(&repo)?;
            let mut w = isolate(&repo, &lab, "worker", &base, &["one".into()])?;
            fs::write(w.path.join("one"), basis.replace("initial", "accepted"))?;
            fs::write(repo.join("one"), &user_bytes)?;
            let c = prepare(&repo, &lab, "candidate", &[collect(&mut w)?])?;
            fs::write(repo.join("staged"), "mine")?;
            git(&repo, &["add", "staged"])?;
            fs::write(repo.join("staged"), "also mine")?;
            let flag = if executable {
                "--chmod=-x"
            } else {
                "--chmod=+x"
            };
            git(&repo, &["update-index", flag, "one"])?;
            let staged_before = value(&repo, &["ls-files", "--stage", "--", "one"])?;
            let (j, dir) = prepare_transaction(&c, "A verified revision")?;
            let (index, lock, shadow) = lock_index(&j, &dir)?;
            let edit = &j.edits[0];
            if step >= 1 {
                persist(&dir.join("lock-owned"), b"owned")?;
                if step == 1 {
                    persist(&dir.join("transfer-0"), b"one")?;
                    fs::rename(
                        repo.join("one"),
                        repo.join(format!(".agent-{}.backup", edit.backup)),
                    )?;
                } else {
                    transfer(&repo, &dir, 0, edit)?;
                }
            }
            if step >= 3 {
                git(&repo, &["update-ref", &j.branch, &j.commit, &j.base])?;
            }
            if step == 6 {
                // The ref already advanced. The user restores the exact old bytes
                // before recovery finishes replacing the index.
                fs::write(repo.join("one"), &user_bytes)?;
            }
            if step == 4 {
                fs::rename(&lock, &index)?;
                fs::write(repo.join("one"), "late user save")?;
            }
            if step == 5 {
                fs::remove_file(&lock)?;
                fs::copy(&shadow, &lock)?;
                assert!(recover(&repo, &dir).is_err());
                assert!(lock.exists());
                continue;
            }
            for _ in 0..2 {
                let recovered = recover(&repo, &dir)?;
                assert_eq!(
                    recovered,
                    if step >= 3 { &j.commit } else { &j.base }.as_str()
                );
                assert_eq!(
                    fs::read_to_string(repo.join("one"))?,
                    if step == 6 {
                        user_bytes.as_str()
                    } else if step == 4 {
                        "late user save"
                    } else if step >= 3 {
                        updated.as_str()
                    } else {
                        user_bytes.as_str()
                    }
                );
                if step == 6 {
                    assert!(value(&repo, &["show", ":one"])?.starts_with("accepted"));
                    assert!(confirm_workspace(&repo, &j.workspace_after).is_err());
                }
                let entry = value(&repo, &["ls-files", "--stage", "--", "one"])?;
                if step < 3 {
                    assert_eq!(entry, staged_before);
                }
                let retained = if executable { "100644" } else { "100755" };
                assert!(entry.starts_with(retained));
                assert!(!value(&repo, &["ls-tree", "HEAD", "--", "one"])?.starts_with(retained));
                assert_eq!(value(&repo, &["show", ":staged"])?, "mine");
                assert_eq!(fs::read_to_string(repo.join("staged"))?, "also mine");
                assert!(!lock.exists() && !shadow.exists());
            }
        }
        Ok(())
    }

    fn record_pending(
        profile: &Path,
        repo: &Path,
        paths: &[&str],
        j: &Journal,
        c: &Candidate,
        folder: &Path,
    ) -> Result<()> {
        use crate::{Harness, Request, plan};
        use serde_json::{Value, json};
        let h = Harness::open(profile)?;
        let req = |p: &Value, action: Value| -> Result<Request> {
            Ok(serde_json::from_value(
                json!({"id":id(),"project":p,"chat":"fixture","branch":"main","expected":0,"action":action}),
            )?)
        };
        let home = h.snapshot()?["projects"][0]["id"].clone();
        let p = h.apply(req(&home, json!({"kind":"addProject","root":repo}))?)?["project"].clone();
        h.set_trust(p.as_str().unwrap(), 1, true)?;
        let run=h.apply(req(&p,json!({"kind":"send","text":"Edit assigned files","options":{"access":"write","paths":paths}}))?)?["run"].clone();
        let receipt = Receipt {
            previous: j.base.clone(),
            commit: j.commit.clone(),
            branch: j.branch.clone(),
            tree: j.tree.clone(),
            journal: folder.to_owned(),
            workspace: j.workspace_after.clone(),
            moved_from: matched_paths(&j.edits),
            assets: Default::default(),
        };
        h.write(|tx|{
            let r=tx.get("runs",run.as_str().unwrap())?;
            let mut actor=Value::Null;
            for mut t in plan::for_run(tx,&r)?{
                let active=t["role"]=="coordinator";
                if active {actor=t["id"].clone();}
                t["committing"]=json!(active);
                t["status"]=json!(if active {"working"}else{"completed"});
                tx.put("tasks",&t)?;
            }
            tx.put("effects",&json!({"id":"pending","project":p,"permission":r["permission"],"chat":"fixture","task":actor,
                "kind":"integration","status":"sending","revision":r["revision"],"workspace":receipt.workspace,"run":run,
                "folder":c.folder,"prepared":receipt,"digest":digest(&folder.join("journal.json"))?,"tree":c.tree}))
        })?;
        Ok(())
    }

    #[test]
    fn confirmed_transfers_recover_across_a_second_interruption() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let repo = temp.path().canonicalize()?;
        let folder = repo.join("journal");
        fs::create_dir(&folder)?;
        for (i, (old, new)) in [
            (None, Some(b"a")),
            (Some(b"b"), None),
            (Some(b"c"), Some(b"d")),
        ]
        .into_iter()
        .enumerate()
        {
            let path = format!("edit-{i}");
            let file = repo.join(&path);
            let edit = Edit {
                path,
                backup: id(),
                old: old.map(hash),
                new: new.map(hash),
                saved: format!("{i}.before"),
                next: format!("{i}.after"),
            };
            if let Some(v) = old {
                persist(&file, v)?;
                persist(&folder.join(&edit.saved), v)?;
            }
            if let Some(v) = new {
                persist(&folder.join(&edit.next), v)?;
            }
            transfer(&repo, &folder, i, &edit)?;
            assert_eq!(read(&file)?.map(hash), edit.new);
            if new.is_some() {
                INTERRUPT_REVIEW.set(Some("renamed"));
                assert!(restore_transfer(&repo, &folder, i, &edit).is_err());
            }
            for _ in 0..2 {
                restore_transfer(&repo, &folder, i, &edit)?;
                assert_eq!(read(&file)?.map(hash), edit.old);
                assert!(folder.join(format!("restored-{i}")).exists());
            }
        }
        Ok(())
    }

    #[test]
    fn journal_links_only_unique_unchanged_moves() {
        let edit = |path: &str, old: Option<&str>, new: Option<&str>| Edit {
            path: path.into(),
            backup: String::new(),
            old: old.map(hash),
            new: new.map(hash),
            saved: String::new(),
            next: String::new(),
        };
        let mut edits = vec![
            edit("old", Some("bytes"), None),
            edit("next", None, Some("bytes")),
            edit("removed", Some("other"), None),
            edit("changed", Some("previous"), Some("other")),
            edit("extra", None, Some("previous")),
        ];
        assert_eq!(
            matched_paths(&edits),
            BTreeMap::from([("next".into(), "old".into())])
        );
        edits.push(edit("copy", None, Some("bytes")));
        assert!(matched_paths(&edits).is_empty());
        edits.pop();
        edits.push(edit("duplicate", Some("bytes"), None));
        assert!(matched_paths(&edits).is_empty());
    }

    #[test]
    fn transfer_intent_is_not_proof_of_a_write_on_reopen() -> Result<()> {
        use crate::Harness;
        let t = tempfile::tempdir()?;
        let repo = t.path().join("repo");
        let lab = t.path().join("work");
        let profile = t.path().join("profile");
        let paths = [
            "add",
            "add-other",
            "delete",
            "delete-other",
            "edit",
            "edit-other",
            "same-save",
        ];
        fs::create_dir(&repo)?;
        git(&repo, &["init", "-b", "main"])?;
        git(&repo, &["config", "user.email", "test@example.invalid"])?;
        git(&repo, &["config", "user.name", "Fixture"])?;
        git(&repo, &["config", "core.autocrlf", "false"])?;
        for name in &paths[2..] {
            fs::write(repo.join(name), b"0")?;
        }
        git(&repo, &["add", "."])?;
        git(&repo, &["commit", "-m", "Base"])?;
        let base = baseline(&repo)?;
        let mut w = isolate(&repo, &lab, "maker", &base, &paths.map(String::from))?;
        for name in paths {
            if name.starts_with("delete") {
                fs::remove_file(w.path.join(name))?;
            } else {
                fs::write(w.path.join(name), b"1")?;
            }
        }
        let c = prepare(&repo, &lab, "candidate", &[collect(&mut w)?])?;
        fs::write(repo.join("separate"), b"mine")?;
        git(&repo, &["add", "separate"])?;
        let (j, folder) = prepare_transaction(&c, "Interrupt before each write")?;
        assert_eq!(j.edits.len(), paths.len());
        record_pending(&profile, &repo, &paths, &j, &c, &folder)?;
        let (index, lock, shadow) = lock_index(&j, &folder)?;
        let original_index = fs::read(&index)?;
        persist(&folder.join("lock-owned"), j.index_after.as_bytes())?;
        let mut expected = BTreeMap::new();
        for (i, edit) in j.edits.iter().enumerate() {
            let file = repo.join(&edit.path);
            if edit.path == "same-save" {
                transfer(&repo, &folder, i, edit)?;
                // An editor replaces the completed transfer with a different
                // file containing the exact same bytes before recovery starts.
                let replacement = repo.join("editor.tmp");
                fs::write(&replacement, b"1")?;
                fs::rename(replacement, &file)?;
            } else {
                INTERRUPT_REVIEW.set(Some("transfer-recorded"));
                let failure = transfer(&repo, &folder, i, edit).unwrap_err();
                assert!(failure.to_string().contains("transfer-recorded"));
                assert_eq!(read(&file)?.map(hash), edit.old);
                if edit.path == "delete" {
                    fs::remove_file(&file)?;
                } else {
                    fs::write(
                        &file,
                        if edit.path.ends_with("-other") {
                            b"2"
                        } else {
                            b"1"
                        },
                    )?;
                }
            }
            expected.insert(edit.path.clone(), read(&file)?);
        }
        for _ in 0..2 {
            let h = Harness::open(&profile)?;
            for (path, bytes) in &expected {
                assert_eq!(&read(&repo.join(path))?, bytes, "{path}");
            }
            let effect = h.write(|tx| tx.get("effects", "pending"))?;
            assert_eq!(effect["status"], "hold", "{effect}");
            assert!(effect["reason"].as_str().unwrap().contains("ownership"));
            assert!(lock.exists() && shadow.exists() && !folder.join("reverted").exists());
            assert_eq!(fs::read(&index)?, original_index);
            assert_eq!(value(&repo, &["rev-parse", "HEAD"])?, base.sha);
            assert!(h.snapshot()?["receipts"].as_array().unwrap().is_empty());
        }
        // After the user preserves the edits and restores the pre-transfer
        // state, the next open can release the lock without touching the index.
        for edit in &j.edits {
            let path = repo.join(&edit.path);
            if edit.old.is_none() {
                fs::remove_file(path)?;
            } else {
                fs::write(path, b"0")?;
            }
        }
        let h = Harness::open(&profile)?;
        assert_eq!(
            h.write(|tx| tx.get("effects", "pending"))?["status"],
            "rolled_back"
        );
        assert!(!lock.exists() && !shadow.exists());
        assert_eq!(fs::read(&index)?, original_index);
        Ok(())
    }

    #[test]
    fn locked_rollback_stays_pending_then_recovers_files_and_index_on_reopen() -> Result<()> {
        use crate::{Harness, store::s};
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir()?;
        let repo = dir.path().join("test repo");
        let lab = dir.path().join("work");
        let profile = dir.path().join("profile");
        fs::create_dir_all(&repo)?;
        git(&repo, &["init", "-b", "main"])?;
        git(&repo, &["config", "user.name", "Fixture"])?;
        git(&repo, &["config", "user.email", "test@example.invalid"])?;
        git(&repo, &["config", "core.autocrlf", "false"])?;
        let paths = ["alpha.md", "beta.md", "late.md"];
        let basis = "initial\n2\r\n3\n4\r\n5\n6\nend\n";
        for name in paths {
            fs::write(repo.join(name), basis)?;
        }
        git(&repo, &["add", "."])?;
        git(&repo, &["commit", "-m", "Base"])?;
        let base = baseline(&repo)?;
        let mut w = isolate(&repo, &lab, "worker", &base, &paths.map(String::from))?;
        for file in paths {
            fs::write(w.path.join(file), basis.replace("initial", "proposed"))?;
            fs::write(repo.join(file), basis.replace("end", "user bytes"))?;
        }
        let c = prepare(&repo, &lab, "candidate", &[collect(&mut w)?])?;
        fs::write(repo.join("staged"), "index only\r\n")?;
        git(&repo, &["add", "staged"])?;
        fs::write(repo.join("staged"), "working only\n")?;
        let (j, folder) = prepare_transaction(&c, "Awaiting branch update")?;
        let (index, lock, shadow) = lock_index(&j, &folder)?;
        let original_index = fs::read(&index)?;
        record_pending(&profile, &repo, &paths, &j, &c, &folder)?;
        persist(&folder.join("lock-owned"), j.index_after.as_bytes())?;
        for (i, edit) in j.edits.iter().enumerate() {
            transfer(&repo, &folder, i, edit)?;
        }
        // Interrupt before update-ref. One user save, one recoverable file and
        // one genuine Windows sharing violation must have different outcomes.
        fs::write(repo.join("late.md"), "saved after transfer\n")?;
        let guard = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(repo.join("alpha.md"))?;
        let state = |h: &Harness| {
            h.write(|tx| {
                let e = tx.get("effects", "pending")?;
                Ok((s(&e, "status").to_owned(), s(&e, "reason").to_owned()))
            })
        };
        let h = Harness::open(&profile)?;
        let (status, reason) = state(&h)?;
        assert_eq!(status, "hold", "{reason}");
        assert!(reason.contains("alpha.md"), "{reason}");
        assert!(!folder.join("reverted").exists() && lock.exists() && shadow.exists());
        assert_eq!(fs::read(&index)?, original_index);
        assert_eq!(
            fs::read_to_string(repo.join("alpha.md"))?,
            basis
                .replace("initial", "proposed")
                .replace("end", "user bytes")
        );
        assert_eq!(
            fs::read_to_string(repo.join("beta.md"))?,
            basis.replace("end", "user bytes")
        );
        assert_eq!(
            fs::read_to_string(repo.join("late.md"))?,
            "saved after transfer\n"
        );
        drop(h);
        drop(guard);
        for _ in 0..2 {
            let h = Harness::open(&profile)?;
            let (status, reason) = state(&h)?;
            assert_eq!(status, "rolled_back", "{reason}");
            assert_eq!(fs::read(&index)?, original_index);
            for name in ["alpha.md", "beta.md"] {
                assert_eq!(
                    fs::read_to_string(repo.join(name))?,
                    basis.replace("end", "user bytes")
                );
            }
            assert_eq!(
                fs::read_to_string(repo.join("late.md"))?,
                "saved after transfer\n"
            );
            assert_eq!(fs::read_to_string(repo.join("staged"))?, "working only\n");
            assert!(folder.join("reverted").is_file() && !lock.exists() && !shadow.exists());
            assert_eq!(value(&repo, &["rev-parse", "HEAD"])?, base.sha);
            assert!(h.snapshot()?["receipts"].as_array().unwrap().is_empty());
        }
        Ok(())
    }
}
