//! Discover only fixed project conventions. Never follow redirects, scan the
//! user's home, run a script, resolve front matter or write a project file.
use super::*;
use crate::projects;
use std::{
    fs::{self, File},
    io::Read,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    GetFileInformationByHandle,
};

fn read(root: &Path, relative: &str, kind: &str, title: &str) -> Result<Value> {
    let path = projects::within(root, relative, true)?;
    let mut file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)?;
    projects::identity::object_key(&file)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The handle and metadata buffer are both live until the call returns.
    ensure!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
            && info.nNumberOfLinks == 1
            && file.metadata()?.is_file()
            && file.metadata()?.len() <= MAX_BODY as u64,
        "Skip linked or oversized file."
    );
    let mut body = String::new();
    (&mut file)
        .take(MAX_BODY as u64 + 1)
        .read_to_string(&mut body)?;
    let mut item = entry(kind, title, &body)?;
    item["source"] = json!(relative);
    item["id"] = json!(format!("file-{}", hash(relative)));
    item["scope"] = json!("project");
    seal(&mut item);
    Ok(item)
}

pub(super) fn files(p: &Value) -> Result<(Vec<Value>, bool)> {
    let _root = projects::identity::pin(p)?;
    let root = Path::new(s(p, "root"));
    let mut result = Vec::new();
    let mut skipped = false;
    for base in [".agents", ".agent-harness"] {
        if !root.join(base).try_exists().unwrap_or(true) {
            continue;
        }
        let Ok(_base) = projects::identity::identify(&root.join(base)) else {
            skipped = true;
            continue;
        };
        for (dir, kind) in [("skills", "skill"), ("prompts", "prompt")] {
            let folder = root.join(base).join(dir);
            if !folder.try_exists().unwrap_or(true) {
                continue;
            }
            let Ok(_folder) = projects::identity::identify(&folder) else {
                skipped = true;
                continue;
            };
            let Ok(entries) = fs::read_dir(folder) else {
                skipped = true;
                continue;
            };
            for (i, entry) in entries.enumerate() {
                if i >= 64 || result.len() >= 32 {
                    skipped = true;
                    break;
                }
                let Some(name) = entry.ok().and_then(|e| e.file_name().into_string().ok()) else {
                    skipped = true;
                    continue;
                };
                let rel = format!("{base}/{dir}/{name}");
                if projects::validate_relative(&rel).is_err() || name.starts_with('.') {
                    skipped = true;
                    continue;
                }
                let item = if kind == "skill" {
                    let Ok(_skill) = projects::identity::identify(&root.join(&rel)) else {
                        skipped = true;
                        continue;
                    };
                    read(root, &format!("{rel}/SKILL.md"), kind, &name)
                } else if let Some(title) = name.strip_suffix(".md") {
                    read(root, &rel, kind, title)
                } else {
                    continue;
                };
                match item {
                    Ok(value) => result.push(value),
                    Err(_) => skipped = true,
                }
            }
        }
    }
    result.sort_by_cached_key(|item| s(item, "source").to_owned());
    Ok((result, skipped))
}
