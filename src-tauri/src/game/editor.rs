//! Protect an editor's unsaved state and running scene during live-tree edits.
//! Only inspect command lines for Godot processes. Never log or store them.
use crate::process;
use anyhow::Result;
use std::{
    ffi::OsString,
    fmt,
    path::{Component, Path, PathBuf},
};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InUse {
    Editor,
    Playtest,
}
impl std::error::Error for InUse {}
impl fmt::Display for InUse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self{
            Self::Editor=>"Save your scenes and close this project's Godot editor. Integration will wait to protect unsaved changes.",
            Self::Playtest=>"Stop this project's running Godot session before changing its files. Your playtest is untouched."
        })
    }
}
fn absolute(path: &Path, cwd: Option<&Path>) -> Option<PathBuf> {
    let full = if path.is_absolute() {
        path.to_owned()
    } else {
        cwd?.join(path)
    };
    let mut clean = PathBuf::new();
    for part in full.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !clean.pop() {
                    return None;
                }
            }
            _ => clean.push(part),
        }
    }
    Some(clean)
}
fn session(root: &Path, cmd: &[OsString], cwd: Option<&Path>) -> Option<InUse> {
    let mut mode = InUse::Playtest;
    let mut chosen = None;
    let mut file = None;
    let mut args = cmd.iter().skip(1);
    while let Some(arg) = args.next() {
        let arg = arg.to_string_lossy();
        match arg.as_ref() {
            "--" | "++" => break,
            "--editor" | "-e" => mode = InUse::Editor,
            "--path" => chosen = Some(absolute(Path::new(args.next()?), cwd)?),
            _ if arg.starts_with("--path=") => chosen = Some(absolute(Path::new(&arg[7..]), cwd)?),
            _ if arg.ends_with("project.godot")
                || arg.ends_with(".tscn")
                || arg.ends_with(".scn") =>
            {
                let p = Path::new(arg.as_ref());
                if p.is_absolute() {
                    file = absolute(p, cwd);
                }
            }
            _ => {}
        }
    }
    // Compare locally without opening paths supplied by another process.
    let normalize = |p: &Path| PathBuf::from(process::display(p).to_lowercase());
    let root = normalize(root);
    let matches = if let Some(path) = chosen {
        normalize(&path) == root
    } else if let Some(file) = file {
        normalize(&file).starts_with(&root)
    } else {
        normalize(cwd?) == root
    };
    matches.then_some(mode)
}
fn active(root: &Path) -> Option<InUse> {
    let godot = process::find("godot").and_then(|p| {
        p.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
    });
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let pids = system
        .processes()
        .iter()
        .filter_map(|(pid, p)| {
            let name = p.name().to_string_lossy().to_lowercase();
            (name.starts_with("godot") || godot.as_ref() == Some(&name)).then_some(*pid)
        })
        .collect::<Vec<_>>();
    if pids.is_empty() {
        return None;
    }
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::nothing()
            .with_cmd(UpdateKind::Always)
            .with_cwd(UpdateKind::Always),
    );
    pids.iter()
        .filter_map(|pid| system.process(*pid))
        .filter_map(|p| session(root, p.cmd(), p.cwd()))
        .max_by_key(|s| *s == InUse::Editor)
}
pub(crate) fn before_write<'a>(
    root: &Path,
    paths: impl IntoIterator<Item = &'a str>,
) -> Result<()> {
    if !root.join("project.godot").is_file() {
        return Ok(());
    }
    let affects_game = paths.into_iter().any(|f| {
        let file = f.to_ascii_lowercase();
        !(file.ends_with(".md")
            || file.ends_with(".rst")
            || file.starts_with("docs/") && file.ends_with(".txt"))
    });
    if affects_game && let Some(busy) = active(root) {
        return Err(busy.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn godot_project_matching_filters_user_arguments_and_unrelated_trees() {
        let root = Path::new(r"\\?\C:\art lab\space");
        let matches = |cmd: &[&str], cwd: &str| {
            session(
                root,
                &cmd.iter().map(OsString::from).collect::<Vec<_>>(),
                Some(Path::new(cwd)),
            )
        };
        assert_eq!(
            matches(&["godot", "--path", "C:/Art Lab/space/", "-e"], r"D:\other"),
            Some(InUse::Editor)
        );
        assert_eq!(
            matches(
                &["godot", "--path=../space", "--", "-e"],
                r"C:\art lab\other"
            ),
            Some(InUse::Playtest)
        );
        assert_eq!(
            matches(
                &["godot", "--editor", r"C:\art lab\space\project.godot"],
                r"D:\other"
            ),
            Some(InUse::Editor)
        );
        assert_eq!(
            matches(
                &["godot", "--path", "D:/other", "--editor"],
                r"C:\art lab\space"
            ),
            None
        );
        assert_eq!(
            matches(
                &["godot", "--path", "C:/art lab/space2"],
                r"C:\art lab\space"
            ),
            None
        );
        assert_eq!(
            matches(&["godot", "--", "--path", "C:/art lab/space"], r"D:\other"),
            None
        );
        assert_eq!(
            matches(&["godot", r"C:\art lab\space\level\main.tscn"], r"D:\other"),
            Some(InUse::Playtest)
        );
        assert_eq!(
            matches(&["godot"], r"C:\ART LAB\SPACE"),
            Some(InUse::Playtest)
        );
    }
    #[test]
    #[ignore = "Starts a copy of Godot in a disposable Windows desktop"]
    fn local_editor_and_running_game_hold_only_the_matching_project() -> Result<()> {
        use std::{cell::Cell, fs};
        let temp = tempfile::tempdir()?;
        let boundary = process::Isolation::new()?;
        boundary.initialize(&temp, true)?;
        let home = temp.path().join("home");
        let root = temp.path().join("source game");
        let other = temp.path().join("different game");
        let exe = temp.path().join("Godot-window-test.exe");
        fs::copy(process::find("godot").expect("Godot is required"), &exe)?;
        fs::write(temp.path().join("_sc_"), "")?;
        boundary.home(&home)?;
        for path in [&root, &other] {
            fs::create_dir(path)?;
            fs::write(
                path.join("project.godot"),
                "config_version=5\n[application]\nconfig/name=\"Disposable\"\nrun/main_scene=\"res://main.tscn\"\n",
            )?;
            fs::write(
                path.join("main.tscn"),
                "[gd_scene format=3]\n\n[node name=\"Test\" type=\"Node\"]\n",
            )?;
        }
        for mode in [InUse::Editor, InUse::Playtest] {
            let mut args = vec![
                "--headless".to_owned(),
                "--path".into(),
                process::display(&root),
                "--max-fps".into(),
                "30".into(),
                "--quit-after".into(),
                "70".into(),
            ];
            if mode == InUse::Editor {
                args.push("--editor".into());
            }
            let observed = Cell::new(false);
            let pid = super::super::windows::launch(
                (&exe, &boundary),
                &root,
                &home,
                &args,
                None,
                false,
                90,
                &|| {
                    if observed.get() {
                        return Ok(());
                    }
                    if let Err(err) = before_write(&root, ["main.tscn"]) {
                        assert_eq!(err.downcast_ref::<InUse>(), Some(&mode));
                        before_write(&root, ["docs/notes.txt", "README.md"])?;
                        before_write(&other, ["main.tscn"])?;
                        observed.set(true);
                    }
                    Ok(())
                },
            )?;
            assert!(observed.get(), "Did not observe {mode:?} PID {pid}");
            before_write(&root, ["main.tscn"])?;
            eprintln!(
                "{mode:?} PID {pid}: blocked scene write, allowed docs and other project, released after exit"
            );
        }
        Ok(())
    }
}
