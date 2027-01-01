//! Only inspect metadata and bounded Steam records. Discovery never starts an
//! executable, consults a project script or searches recursively.
use super::*;
use crate::codex::inventory;
use std::env;
use windows_sys::Win32::System::Registry::*;

#[derive(serde::Serialize, Clone, Eq, PartialEq)]
pub(super) struct EditorExe {
    pub path: PathBuf,
    pub version: [u32; 4],
    pub stamp: String,
}

impl EditorExe {
    pub fn display(&self, editor: Editor) -> String {
        let [major, minor, patch, _] = self.version;
        format!("{} {major}.{minor}.{patch}", editor.name())
    }

    pub fn hold(&self) -> Result<Vec<File>> {
        let mut locks = local::lock_directory(self.path.parent().context(SELECT)?)?;
        let (file, stamp) = inventory::identify(&self.path).context(SELECT)?;
        ensure!(self.stamp == hash(serde_json::to_vec(&stamp)?), STALE);
        locks.push(file);
        Ok(locks)
    }
}

pub(super) const SELECT: &str = "Select a local Blender 4.2+ or Godot 4.8+ editor executable outside your projects. Launchers and redirected files are unsupported.";

fn supported(editor: Editor, version: [u32; 4]) -> bool {
    match editor {
        Editor::Blender => (version[0], version[1]) >= (4, 2),
        Editor::Godot => version[0] == 4 && version[1] >= 8,
    }
}

fn matches_name(editor: Editor, name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    match editor {
        Editor::Blender => name == "blender.exe",
        Editor::Godot => {
            name == "godot.exe"
                || name == "godot4.exe"
                || name == "godot.windows.opt.tools.64.exe"
                || (name.starts_with("godot_v4.")
                    && (name.ends_with("_win64.exe") || name.ends_with("_mono_win64.exe")))
        }
    }
}

pub(super) fn select(editor: Editor, path: &Path, excluded: &[&Path]) -> Result<EditorExe> {
    let path = local::location(path)?;
    let dir = path.parent().context(SELECT)?;
    ensure!(
        path.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| matches_name(editor, n))
            && !excluded
                .iter()
                .any(|root| crate::projects::overlaps(dir, root)),
        SELECT
    );
    let _locks = local::lock_directory(dir)?;
    let (_file, stamp) = inventory::identify(&path).context(SELECT)?;
    let version = inventory::version(&path).context(SELECT)?;
    ensure!(supported(editor, version), SELECT);
    if editor == Editor::Blender {
        let scripts = dir.join(format!("{}.{}/scripts", version[0], version[1]));
        let _ = local::lock_directory(&scripts).context(SELECT)?;
    }
    Ok(EditorExe {
        path,
        version,
        stamp: hash(serde_json::to_vec(&stamp)?),
    })
}

fn registered(hive: HKEY, key: &str, field: &str, view: u32) -> Option<PathBuf> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut text = [0u16; 2048];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: keys are NUL-terminated and bytes is the exact writable buffer size.
    let result = unsafe {
        RegGetValueW(
            hive,
            wide(key).as_ptr(),
            wide(field).as_ptr(),
            RRF_RT_REG_SZ | view,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if result != 0 {
        return None;
    }
    String::from_utf16(&text[..text.iter().position(|v| *v == 0)?])
        .ok()
        .map(PathBuf::from)
}

fn libraries(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("\"path\"")?.trim();
            let raw = rest
                .strip_prefix('"')?
                .strip_suffix('"')?
                .replace("\\\\", "\\");
            if raw.contains('"') {
                return None;
            }
            local::location(Path::new(&raw)).ok()
        })
        .take(32)
        .collect()
}

fn steam(editor: Editor, excluded: &[&Path]) -> Vec<PathBuf> {
    let (app, subdir) = match editor {
        Editor::Blender => ("365670", "Blender"),
        Editor::Godot => ("404790", "Godot Engine"),
    };
    let mut folders = Vec::new();
    for view in [RRF_SUBKEY_WOW6464KEY, RRF_SUBKEY_WOW6432KEY] {
        if let Some(path) = registered(
            HKEY_LOCAL_MACHINE,
            &format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App {app}"),
            "InstallLocation",
            view,
        ) {
            folders.push(path)
        }
    }
    let mut roots = Vec::new();
    if let Some(root) = registered(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath", 0) {
        roots.push(root)
    }
    if let Some(root) = env::var_os("ProgramFiles(x86)") {
        roots.push(PathBuf::from(root).join("Steam"))
    }
    for root in roots {
        let dir = root.join("steamapps");
        folders.push(dir.join("common").join(subdir));
        if excluded.iter().any(|p| crate::projects::overlaps(&dir, p)) {
            continue;
        }
        if let Ok((_, bytes)) = read(&dir.join("libraryfolders.vdf"), 256 * 1024)
            && let Ok(text) = std::str::from_utf8(&bytes)
        {
            for library in libraries(text) {
                folders.push(library.join("steamapps/common").join(subdir))
            }
        }
    }
    folders
}

pub(super) fn discover(editor: Editor, excluded: &[&Path]) -> Option<EditorExe> {
    let var = match editor {
        Editor::Blender => "BLENDER_PATH",
        Editor::Godot => "GODOT_PATH",
    };
    if let Some(exe) = env::var_os(var).and_then(|p| select(editor, Path::new(&p), excluded).ok()) {
        return Some(exe);
    }
    let mut dirs = steam(editor, excluded);
    let bases = [
        env::var_os("ProgramFiles").map(PathBuf::from),
        env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs")),
    ];
    for base in bases.into_iter().flatten() {
        let name = if editor == Editor::Blender {
            "Blender Foundation"
        } else {
            "Godot"
        };
        let dir = base.join(name);
        dirs.push(dir.clone());
        if editor == Editor::Godot {
            dirs.push(base.join("Godot Engine"));
        }
        if let Ok(dir) = local::location(&dir)
            && !excluded.iter().any(|p| crate::projects::overlaps(&dir, p))
            && let Ok(_pins) = local::lock_directory(&dir)
            && let Ok(rows) = fs::read_dir(&dir)
        {
            dirs.extend(rows.take(48).flatten().map(|r| r.path()));
        }
    }
    let mut options = Vec::new();
    for path in dirs {
        if path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("exe"))
        {
            options.push(path)
        } else {
            match editor {
                Editor::Blender => options.push(path.join("blender.exe")),
                Editor::Godot => {
                    options.push(path.join("godot.windows.opt.tools.64.exe"));
                    options.push(path.join("Godot.exe"));
                    options.push(path.join("Godot4.exe"));
                }
            }
        }
    }
    if let Some(paths) = env::var_os("PATH") {
        let file = if editor == Editor::Blender {
            "blender.exe"
        } else {
            "godot.exe"
        };
        options.extend(env::split_paths(&paths).take(64).map(|p| p.join(file)));
    }
    options.sort();
    options.dedup();
    options
        .into_iter()
        .filter_map(|path| select(editor, &path, excluded).ok())
        .max_by_key(|exe| exe.version)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_names_versions_and_local_steam_libraries_are_bounded() {
        assert!(supported(Editor::Blender, [4, 2, 0, 0]));
        assert!(!supported(Editor::Blender, [4, 1, 2, 0]));
        assert!(supported(Editor::Godot, [4, 8, 0, 0]));
        assert!(!supported(Editor::Godot, [4, 7, 1, 0]));
        assert!(matches_name(Editor::Godot, "Godot_v4.8-stable_win64.exe"));
        assert!(!matches_name(Editor::Blender, "other.exe"));
        let raw = r#"
            "path" "D:\\Games\\SteamLibrary"
            "path" "\\\\remote\\share"
            "path" "relative"
            "path" "C:\\Other\\..\\untrusted"
        "#;
        assert_eq!(
            libraries(raw),
            vec![PathBuf::from(r"D:\Games\SteamLibrary")]
        );
    }
}
