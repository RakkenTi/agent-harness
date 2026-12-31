//! Temporary per-operation resolution. Never mutate the parent's PATH or let
//! an installation for one project change the next project on a pooled thread.
use crate::{feed::TOOLS, process};
use anyhow::{Context, Result, ensure};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

mod cache;

type Paths = BTreeMap<String, (PathBuf, bool)>;
thread_local! {static CURRENT:RefCell<Paths>=RefCell::default();}
#[must_use]
pub(crate) struct Scope(Paths, std::marker::PhantomData<std::rc::Rc<()>>);
impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.with(|cell| cell.replace(std::mem::take(&mut self.0)));
    }
}
impl Scope {
    pub(super) fn enter(paths: BTreeMap<String, PathBuf>) -> Self {
        Self::pin(paths, BTreeMap::new())
    }
    pub(super) fn pin(
        managed: BTreeMap<String, PathBuf>,
        external: BTreeMap<String, PathBuf>,
    ) -> Self {
        let mut paths: Paths = managed
            .into_iter()
            .map(|(k, p)| (k, (p, true)))
            .chain(external.into_iter().map(|(k, p)| (k, (p, false))))
            .collect();
        let previous = CURRENT.with(|cell| {
            let mut merged = cell.borrow().clone();
            merged.append(&mut paths);
            cell.replace(merged)
        });
        Self(previous, Default::default())
    }
}
pub(crate) fn current(name: &str) -> Option<PathBuf> {
    CURRENT.with(|c| c.borrow().get(name).map(|(path, _)| path.clone()))
}
pub(crate) fn path() -> Option<OsString> {
    CURRENT.with(|cell| {
        let active = cell.borrow();
        if !active.values().any(|(_, managed)| *managed) {
            return None;
        }
        let inherited = env::var_os("PATH").unwrap_or_default();
        let preferred = active
            .values()
            .filter_map(|(p, managed)| {
                if *managed {
                    p.parent().map(process::display)
                } else {
                    None
                }
            })
            .map(PathBuf::from);
        env::join_paths(preferred.chain(env::split_paths(&inherited))).ok()
    })
}
#[derive(Clone)]
struct Probe {
    version: String,
    image: Option<bool>,
}

pub(crate) fn cli_flags(exe: &Path) -> Result<bool> {
    inspect("codex", exe, false)?
        .image
        .context("The CLI did not report compatible execution flags.")
}

pub(crate) fn probe(name: &str, exe: &Path, refresh: bool) -> Result<String> {
    Ok(inspect(name, exe, refresh)?.version)
}

fn inspect(name: &str, exe: &Path, refresh: bool) -> Result<Probe> {
    static CACHE: cache::Cache = cache::Cache::new();
    ensure!(
        TOOLS.contains(&name) && exe.is_absolute() && exe.is_file(),
        "Unknown or missing executable."
    );
    let mut cmd = process::hidden(exe);
    // CreateProcessW can fail when its initial working directory exceeds
    // MAX_PATH, even for a verbatim executable path. A probe needs no project.
    cmd.current_dir(process::system(""));
    if name == "python" {
        cmd.args(["-I", "-B"]);
    }
    if name == "cargo" {
        cmd.env("RUSTUP_AUTO_INSTALL", "0");
    }
    CACHE.resolve(name, exe, refresh, cmd, |cmd| detect(name, exe, cmd))
}

fn detect(name: &str, exe: &Path, mut cmd: Command) -> Result<Probe> {
    let flag = match name {
        "ffmpeg" | "ffprobe" => "-version",
        "pdftotext" => "-v",
        _ => "--version",
    };
    let result = if name == "pdftotext" {
        let (status, out, err) = process::completed(cmd.arg(flag), &[], 12)?;
        let banner = format!("{out}\n{err}");
        // Xpdf uses 99 for a version-only invocation. Extraction still
        // requires exit code zero and a nonempty text result.
        ensure!(
            status.success()
                || status.code() == Some(99)
                    && banner.trim_start().starts_with("pdftotext version "),
            "The PDF reader did not identify itself."
        );
        banner
    } else {
        process::probe_output(cmd.arg(flag), 12)?
    };
    let line = result
        .lines()
        .find(|line| {
            let lower = line.to_lowercase();
            name == "godot" || name == "node" && lower.starts_with('v') || lower.contains(name)
        })
        .context("Tool did not identify itself.")?;
    let pattern = regex::Regex::new(r"\b(\d+)\.(\d+)(?:\.(\d+))?")?;
    let version_text = if name == "node" {
        line.trim().trim_start_matches(['v', 'V'])
    } else {
        line
    };
    let numbers = pattern
        .captures(version_text)
        .context("No compatible tool version reported.")?;
    let major = numbers[1].parse::<u64>()?;
    let minor = numbers[2].parse::<u64>()?;
    let patch = numbers.get(3).map(|p| p.as_str()).unwrap_or("0");
    let mut image = None;
    let compatible = match name {
        "git" => (major, minor) >= (2, 38),
        "cargo" => major >= 1,
        "node" => major >= 20,
        "godot" => major == 4,
        "python" => major == 3 && minor >= 11,
        "ffmpeg" | "ffprobe" => major >= 5,
        "codex" => {
            let usage = process::output(
                process::hidden(exe)
                    .current_dir(process::system(""))
                    .args(["exec", "--help"]),
                10,
            )?;
            image = Some(usage.contains("--image"));
            ["--sandbox", "--no-subagents", "--json", "--effort"]
                .iter()
                .all(|f| usage.contains(f))
        }
        "pdftotext" => true,
        _ => false,
    };
    ensure!(
        compatible,
        "The installed {name} does not support the required operations."
    );
    let version = format!("{major}.{minor}.{patch}");
    Ok(Probe { version, image })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_paths_do_not_reorder_child_path_and_scopes_restore() {
        let external = PathBuf::from(r"C:\test\external\codex.exe");
        let managed = PathBuf::from(r"C:\test\managed\git.exe");
        let outer = Scope::pin(
            BTreeMap::new(),
            BTreeMap::from([("codex".into(), external.clone())]),
        );
        assert_eq!(current("codex"), Some(external.clone()));
        assert!(path().is_none());
        {
            let _inner = Scope::enter(BTreeMap::from([("git".into(), managed.clone())]));
            assert_eq!(current("codex"), Some(external));
            assert_eq!(
                env::split_paths(&path().unwrap()).next().as_deref(),
                managed.parent()
            );
        }
        assert!(current("git").is_none() && path().is_none());
        drop(outer);
        assert!(current("codex").is_none());
    }
    #[test]
    fn missing_provider_stays_unavailable_even_on_a_configured_host() {
        let info = crate::codex::describe(&serde_json::json!({"codex":{"owner":"missing"}}));
        assert_eq!(info["supported"], false);
        assert_ne!(info["persistent"], true);
        assert!(info["tools"]["codex"].is_null());
    }
    #[test]
    fn local_inventory_identifies_node_major_and_codex_flags() -> Result<()> {
        for name in ["node", "codex", "git", "python", "cargo", "ffprobe"] {
            if let Some(p) = process::installed(name) {
                let detected = probe(name, &p, true)?;
                eprintln!("{name} {detected}");
                assert_eq!(probe(name, &p, false)?, detected);
                if name == "node" {
                    let line = process::output(process::hidden(&p).arg("--version"), 10)?;
                    assert_eq!(line.trim().strip_prefix('v'), Some(detected.as_str()));
                }
                if name == "codex" {
                    let _ = cli_flags(&p)?;
                }
            }
        }
        Ok(())
    }
}
