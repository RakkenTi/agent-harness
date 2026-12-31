//! Narrow repair of Git's blank-at-EOF diagnostic in generated worker files.
//! Diagnostic paths are matched against Git's inventory, never used directly.
use super::*;

const LIMIT: u64 = 4 * 1024 * 1024;

fn generated(name: &str) -> bool {
    let suffix = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        suffix.as_str(),
        "py" | "js"
            | "mjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "rs"
            | "gd"
            | "gdshader"
            | "css"
            | "html"
            | "json"
            | "txt"
            | "md"
    )
}

pub(crate) fn diagnostic(reason: &str) -> Option<Vec<String>> {
    let details = reason
        .strip_prefix("Git diff failed: ")?
        .strip_prefix("Git -c failed: ")
        .or_else(|| reason.strip_prefix("Git diff failed: "))?;
    let lines = details.strip_prefix("Tool exited exit code: 2. ")?;
    let mut files = vec![];
    for line in lines.lines() {
        let (name, at) = line
            .strip_suffix(": new blank line at EOF.")?
            .rsplit_once(':')?;
        if !generated(name)
            || at.parse::<u32>().ok()? == 0
            || validate_relative(name).is_err()
            || files.len() >= 32
        {
            return None;
        }
        files.push(name.to_owned());
    }
    (!files.is_empty()).then_some(files)
}

fn trim(bytes: &[u8]) -> Option<&[u8]> {
    let text = std::str::from_utf8(bytes).ok()?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return None;
    }
    let nl = if text.ends_with("\r\n") { "\r\n" } else { "\n" };
    if !text.ends_with(nl) || text.split(nl).any(|part| part.contains(['\r', '\n'])) {
        return None;
    }
    let body = text.trim_end_matches(nl);
    if body.trim().is_empty() || body.ends_with([' ', '\t']) {
        return None;
    }
    Some(&bytes[..body.len() + nl.len()])
}

pub(super) fn added(root: &Path, files: &[String], touched: &[String]) -> Result<()> {
    let names = git(
        root,
        &[
            "diff",
            "--cached",
            "--name-only",
            "--diff-filter=A",
            "--no-renames",
            "-z",
        ],
    )?;
    for name in files {
        ensure!(
            generated(name) && touched.contains(name) && names.split('\0').any(|n| n == name),
            "Only newly generated, owned text can be normalized."
        );
    }
    Ok(())
}

pub(super) fn repair(root: &Path, files: &[String], touched: &[String]) -> Result<()> {
    added(root, files, touched)?;
    let mut prepared = Vec::new();
    let mut digests = Vec::new();
    for name in files {
        let path = within(root, name, true)?;
        ensure!(
            path.is_file() && path.metadata()?.len() <= LIMIT,
            "Check the generated file before normalization."
        );
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let handle = fs::File::open(&path)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // The file and information buffer are live for the duration of the query.
        ensure!(
            unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } != 0
                && info.nNumberOfLinks == 1,
            "Linked text requires manual review."
        );
        let bytes = fs::read(&path)?;
        let clean = trim(&bytes).context("Expected plain UTF-8 with uniform line endings.")?;
        ensure!(clean.len() < bytes.len(), "No surplus final line endings.");
        let old = hash(&bytes);
        digests.push(old.clone());
        let mut tmp = NamedTempFile::new_in(path.parent().context("Missing parent")?)?;
        tmp.write_all(clean)?;
        tmp.as_file().sync_all()?;
        prepared.push((path, tmp, old));
    }
    // A test or manifest might bind the exact earlier bytes. Never rewrite an
    // expectation to manufacture a passing test. Rebuild evidence on the new tree.
    for name in touched
        .iter()
        .filter(|s| generated(s) || s.ends_with(".sha256"))
    {
        let path = within(root, name, false)?;
        if !path.is_file() {
            continue;
        }
        ensure!(
            path.metadata()?.len() <= LIMIT,
            "Review source digest evidence for large text files before retrying."
        );
        let text = fs::read_to_string(path)?.to_ascii_lowercase();
        ensure!(
            !digests.iter().any(|old| text.contains(old)),
            "A source digest references the original bytes. Review the source and regenerate the affected evidence before retrying."
        );
    }
    for (path, tmp, old) in prepared {
        ensure!(
            digest(&path)? == old,
            "Generated source changed during collection."
        );
        tmp.persist(path)?;
    }
    for name in files {
        guard::file(root, name)?;
        git(root, &["--literal-pathspecs", "add", "--", name])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_newlines_only() {
        for nl in ["\n", "\r\n"] {
            let expected = format!("x{nl}{nl}y{nl}");
            let extra = format!("{expected}{nl}{nl}{nl}");
            assert_eq!(trim(extra.as_bytes()), Some(expected.as_bytes()));
        }
        for bad in ["x \n\n", "x\n\r\n", "x\r\n\n", "x\0\n\n", "\n\n", "x"] {
            assert!(trim(bad.as_bytes()).is_none())
        }
        assert!(trim(&[0xff, 10, 10]).is_none());
    }
    #[test]
    fn generated_only_and_revalidate() -> Result<()> {
        let d = tempfile::tempdir()?;
        let repo = d.path().join("repo");
        fs::create_dir(&repo)?;
        ensure_edit_base(&repo)?;
        git(&repo, &["config", "core.autocrlf", "false"])?;
        let base = baseline(&repo)?;
        let lab = d.path().join("trees");
        let paths = ["scene.py", "notes.txt", "movie.mp4", "model.blend"].map(String::from);
        let work = isolate(&repo, &lab, "artist", &base, &paths)?;
        fs::write(work.path.join("scene.py"), b"print(1)\r\n\r\n\r\n")?;
        fs::write(work.path.join("notes.txt"), b"notes\n\n")?;
        let media = b"\0asset\n\n";
        for n in &paths[2..] {
            fs::write(work.path.join(n), media)?;
        }
        let mut wrong = work.clone();
        wrong.paths.remove(0);
        assert!(collect_generated(&wrong, None).is_err());
        assert_eq!(
            fs::read(work.path.join("scene.py"))?,
            b"print(1)\r\n\r\n\r\n"
        );
        let patch = collect_generated(&work, None)?;
        for n in &paths[2..] {
            assert_eq!(fs::read(work.path.join(n))?, media);
        }
        assert_eq!(fs::read(work.path.join("scene.py"))?, b"print(1)\r\n");
        assert_eq!(fs::read(work.path.join("notes.txt"))?, b"notes\n");
        assert_eq!(value(&work.path, &["write-tree"])?, patch.tree);
        checked_patch_git(&work.path, &["diff", "--cached", "--check"])?;
        let retry = collect_generated(&work, Some(&paths[..2]))?;
        assert_eq!(retry.tree, patch.tree);
        fs::write(work.path.join("scene.py"), "x\n\n")?;
        assert!(collect_generated(&work, Some(&paths[..1])).is_err());
        let link = d.path().join("linked");
        fs::hard_link(work.path.join("scene.py"), &link)?;
        assert!(
            format!("{:#}", collect_generated(&work, None).unwrap_err()).contains("Linked text")
        );
        fs::remove_file(link)?;
        fs::write(work.path.join("notes.txt"), hash("x\n\n"))?;
        assert!(
            format!("{:#}", collect_generated(&work, None).unwrap_err()).contains("source digest")
        );
        assert_eq!(fs::read(work.path.join("scene.py"))?, b"x\n\n");
        fs::write(work.path.join("notes.txt"), "other problem \n")?;
        assert!(collect_generated(&work, None).is_err());
        assert_eq!(fs::read(work.path.join("scene.py"))?, b"x\n\n");
        Ok(())
    }
}
