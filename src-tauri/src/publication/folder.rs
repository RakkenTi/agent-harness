//! Publish the exact tracked deliverable from the tested commit. The file is
//! flushed and re-read, then atomically installed without replacing anything.
use super::*;
use crate::artifacts::digest;
use crate::projects::identity::identify;
use std::{io::Write, path::PathBuf};

fn separate(h: &Harness, path: &Path) -> Result<()> {
    ensure!(
        projects::canonical_root(path)? == path,
        "The release destination changed."
    );
    let outside = |p: &Path| !path.starts_with(p) && !p.starts_with(path);
    ensure!(
        outside(h.profile()),
        "Choose a destination outside private storage."
    );
    h.write(|tx| {
        for (kind, field) in [("projects", "root"), ("allocations", "path")] {
            for item in tx.list(kind)? {
                let root = Path::new(s(&item, field));
                ensure!(
                    !root.is_absolute() || outside(root),
                    "Choose a destination outside managed storage and projects."
                );
            }
        }
        Ok(())
    })
}

pub(super) fn prepare(h: &Harness, spec: &mut Proposal) -> Result<(String, Value)> {
    let path = projects::canonical_root(Path::new(&spec.folder))?;
    separate(h, &path)?;
    spec.artifact = spec.artifact.replace('\\', "/");
    projects::validate_relative(&spec.artifact)?;
    ensure!(
        spec.artifact.len() <= 500 && !spec.artifact.split('/').any(|p| p.starts_with('.')),
        "Choose a specific non-hidden deliverable."
    );
    let (_dir, identity) = identify(&path)?;
    spec.folder = path.to_str().context("Choose a Unicode path.")?.to_string();
    Ok((
        format!(
            "{} from the tested commit → {} · versioned filename, no replacement",
            spec.artifact,
            process::display(&path)
        ),
        json!({"folderId":identity}),
    ))
}

fn path_for(spec: &Proposal, commit: &str) -> Result<PathBuf> {
    ensure!(integration::is_sha(commit), "Missing tested commit.");
    let file = Path::new(&spec.artifact)
        .file_name()
        .and_then(|s| s.to_str())
        .context("Missing delivery file")?;
    projects::within(
        Path::new(&spec.folder),
        &format!("{}-{file}", &commit[..16]),
        false,
    )
}

pub(super) fn publish(h: &Harness, verified: &check::Ready) -> Result<Value> {
    let spec = &verified.spec;
    let directory = Path::new(&spec.folder);
    separate(h, directory)?;
    let (_lock, identity) = identify(directory)?;
    ensure!(
        verified.bound["adapter"]["folderId"] == identity,
        "The destination volume or folder was replaced."
    );
    let target = path_for(spec, &verified.sha)?;
    let root = Path::new(s(&verified.project, "root"));
    let bytes = integration::deliverable(root, &verified.sha, &spec.artifact)?;
    let expected = hash(&bytes);
    ensure!(!bytes.is_empty(), "An empty artifact cannot be released.");
    check::unchanged(h, verified)?;
    let prior = &verified.row["transfer"];
    let existed = target.try_exists()?;
    if prior.is_object() {
        ensure!(
            prior["sha"] == verified.sha
                && prior["digest"] == expected
                && prior["folderId"] == identity
                && prior["target"] == process::display(&target),
            "The pending transfer no longer matches this release."
        );
    } else {
        ensure!(
            !existed,
            "A file already uses that name. Nothing was overwritten."
        );
    }
    let record = json!({"sha":verified.sha,"digest":expected,"size":bytes.len(),"target":process::display(&target),"folderId":identity});
    if !existed {
        let mut file = tempfile::Builder::new()
            .prefix(".agent-harness-release-")
            .tempfile_in(directory)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        ensure!(
            digest(file.path())? == expected,
            "Staged artifact failed its integrity check."
        );
        check::unchanged(h, verified)?;
        h.start_transfer(verified, &record)?;
        file.persist_noclobber(&target)
            .context("Unable to install the verified artifact without replacement.")?;
    }
    ensure!(
        target.is_file()
            && target.metadata()?.len() == bytes.len() as u64
            && digest(&target)? == expected,
        "The destination did not confirm the exact tested artifact. No replacement attempted."
    );
    Ok(
        json!({"delivery":record,"connector":if yes(&verified.project,"connector"){"linked inputs checked"}else{"not connected"},"confirmed":true}),
    )
}
