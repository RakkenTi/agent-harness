//! Extract to an empty private directory. At activation and on reuse compare
//! every entry with the signed archive, including DLLs beside the executable.
use crate::{feed::Tool, projects, storage};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use zip::ZipArchive;

const EXPANDED: u64 = 5 * 1024 * 1024 * 1024;
fn inspect<R: Read + std::io::Seek>(zip: &mut ZipArchive<R>) -> Result<Vec<(String, bool, u64)>> {
    ensure!(
        !zip.is_empty() && zip.len() <= 30000,
        "Unexpected package entry count."
    );
    let mut count = 0u64;
    let mut names = HashSet::new();
    let mut index = vec![];
    for n in 0..zip.len() {
        let item = zip.by_index(n)?;
        let name = item.name().strip_suffix('/').unwrap_or(item.name());
        ensure!(
            item.enclosed_name().is_some()
                && !item.is_symlink()
                && !item.encrypted()
                && !name.contains('\\')
                && name.len() <= 240
                && name.is_ascii()
                && names.insert(name.to_ascii_lowercase()),
            "Unsafe, duplicate or unsupported package path."
        );
        projects::validate_relative(name)?;
        let mode = item.unix_mode().unwrap_or(0) & 0o170000;
        ensure!(
            mode == 0 || mode == if item.is_dir() { 0o040000 } else { 0o100000 },
            "Only regular files and folders are allowed."
        );
        count = count.saturating_add(item.size());
        ensure!(count <= EXPANDED, "The expanded package is too large.");
        index.push((name.to_owned(), item.is_dir(), item.size()));
    }
    Ok(index)
}

fn content(mut src: impl Read, size: u64, mut output: impl Write) -> Result<String> {
    let mut left = size;
    let mut hasher = Sha256::new();
    let mut buf = vec![0; 128 * 1024];
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        left = left
            .checked_sub(n as u64)
            .context("Archive exceeds the listed size.")?;
        hasher.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    ensure!(left == 0, "Truncated file in archive.");
    Ok(format!("{:x}", hasher.finalize()))
}

pub(super) fn package(tool: &Tool, path: &Path, root: &Path, extract: bool) -> Result<PathBuf> {
    // Keep the exact signed file open without write or delete sharing for the
    // entire verification and extraction, including the second digest read.
    use std::os::windows::fs::OpenOptionsExt;
    let file = fs::OpenOptions::new().read(true).share_mode(1).open(path)?;
    tool.artifact.verify(path)?;
    let mut zip = ZipArchive::new(file)?;
    let index = inspect(&mut zip)?;
    let required = index.iter().map(|e| e.2).sum::<u64>();
    ensure!(
        index
            .iter()
            .any(|(name, dir, len)| name == &tool.executable && !*dir && *len > 0),
        "Tool executable is missing."
    );
    if extract {
        ensure!(
            storage::free(root)? >= required + 128 * 1024 * 1024,
            "Insufficient free space to unpack this tool."
        );
        ensure!(
            fs::read_dir(root)?.next().is_none(),
            "Choose a new empty tool directory."
        );
    }
    let mut files = HashMap::new();
    for (i, (name, dir, size)) in index.into_iter().enumerate() {
        let dest = projects::within(root, &name, !extract)?;
        if dir {
            if extract {
                fs::create_dir_all(&dest)?;
            }
            ensure!(dest.is_dir(), "Package folder changed.");
            continue;
        }
        let mut item = zip.by_index(i)?;
        let expected = if extract {
            fs::create_dir_all(dest.parent().context("Missing tool folder")?)?;
            let mut out = fs::File::create_new(&dest)?;
            let sha = content(&mut item, size, &mut out)?;
            out.sync_all()?;
            sha
        } else {
            content(&mut item, size, std::io::sink())?
        };
        files.insert(name, (size, expected));
    }
    check_tree(root, root, &mut files)?;
    ensure!(
        files.is_empty(),
        "A file in the installed package disappeared."
    );
    projects::within(root, &tool.executable, true)
}
fn check_tree(root: &Path, dir: &Path, files: &mut HashMap<String, (u64, String)>) -> Result<()> {
    for f in fs::read_dir(dir)? {
        let path = f?.path();
        let meta = fs::symlink_metadata(&path)?;
        let name = path
            .strip_prefix(root)?
            .to_str()
            .context("Unexpected filename.")?
            .replace('\\', "/");
        ensure!(
            meta.file_attributes() & 0x400 == 0 && name.len() <= 240,
            "Unexpected redirected path in a tool package."
        );
        if meta.is_dir() {
            ensure!(
                files.keys().any(|k| k.starts_with(&format!("{name}/")))
                    || fs::read_dir(&path)?.next().is_none(),
                "Unexpected tool directory."
            );
            check_tree(root, &path, files)?;
        } else {
            let (size, sha) = files
                .remove(&name)
                .context("Extra file found next to the tool.")?;
            ensure!(
                meta.is_file() && meta.len() == size && crate::artifacts::digest(&path)? == sha,
                "A managed tool file changed."
            );
        }
    }
    Ok(())
}
