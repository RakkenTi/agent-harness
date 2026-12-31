//! Run project code only in a fresh writable snapshot with no Git metadata,
//! machine credentials, inherited build hooks, or network capabilities.
pub(super) mod tools;
use super::*;
use crate::{artifacts, process::Isolation};
use std::{os::windows::fs::MetadataExt, path::Path};

fn snapshot(src: &Path, dst: &Path, poll: &dyn Fn() -> Result<()>) -> Result<()> {
    fs::create_dir(dst)?;
    for row in fs::read_dir(src)? {
        poll()?;
        let row = row?;
        let name = row.file_name();
        let label = name.to_string_lossy();
        if secrets::private(&label)
            || [".hg", ".svn"]
                .iter()
                .any(|n| label.eq_ignore_ascii_case(n))
        {
            continue;
        }
        let from = row.path();
        let to = dst.join(&name);
        let meta = fs::symlink_metadata(&from)?;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Linked input requires an isolated export."
        );
        if meta.is_dir() {
            snapshot(&from, &to, poll)?;
        } else {
            ensure!(meta.is_file(), "A regular check input is required.");
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&to)?;
            std::io::copy(&mut fs::File::open(&from)?, &mut output)?;
            drop(output);
            ensure!(
                artifacts::digest(&from)? == artifacts::digest(&to)?,
                "Input changed while preparing the check."
            );
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
struct Outcomes {
    passed: u64,
    skipped: u64,
}
fn outcomes(tool: &str, output: &str) -> Result<Outcomes> {
    let mut r = Outcomes::default();
    let text = output.trim();
    match tool {
        "python" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields, rename_all = "camelCase")]
            struct Summary {
                passed: u64,
                skipped: u64,
                expected_failures: u64,
                discovered: u64,
            }
            let rec: Summary =
                serde_json::from_str(text).context("Missing structured unittest outcomes.")?;
            ensure!(rec.discovered >= rec.passed, "Invalid Python test count.");
            r.passed = rec.passed;
            r.skipped = rec.skipped.saturating_add(rec.expected_failures);
        }
        "node" => {
            #[derive(serde::Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Summary {
                passed: u64,
                skipped: u64,
                empty: u64,
                discovered: u64,
            }
            let marker = "AGENT_TEST_SUMMARY ";
            let line = text
                .lines()
                .last()
                .and_then(|v| v.strip_prefix(marker))
                .context("Missing final Node test summary.")?;
            ensure!(
                text.lines().filter(|l| l.starts_with(marker)).count() == 1,
                "Ambiguous Node test report."
            );
            let rec: Summary = serde_json::from_str(line)?;
            r.passed = rec.passed;
            r.skipped = rec
                .skipped
                .checked_add(rec.empty)
                .context("Unexpected Node test count.")?;
            ensure!(
                r.passed.checked_add(r.skipped) == Some(rec.discovered),
                "Inconsistent Node test summary."
            );
        }
        "cargo" => {
            let report = regex::Regex::new(
                r"^test result: ok\. (\d+) passed; 0 failed; (\d+) ignored; \d+ measured; \d+ filtered out; finished in [0-9.]+s$",
            )?;
            let mut running = None;
            for line in text.lines().map(str::trim) {
                if let Some(number) = line
                    .strip_prefix("running ")
                    .and_then(|value| value.split_once(' '))
                    .filter(|(_, test)| matches!(*test, "test" | "tests"))
                {
                    ensure!(running.is_none(), "Ambiguous Rust test report.");
                    running = Some(number.0.parse::<u64>()?);
                } else if let Some(values) = report.captures(line) {
                    let pass = values[1].parse::<u64>()?;
                    let ignored = values[2].parse::<u64>()?;
                    ensure!(
                        running
                            .take()
                            .is_some_and(|total| Some(total) == pass.checked_add(ignored)),
                        "Invalid Rust test counts."
                    );
                    r.passed = r
                        .passed
                        .checked_add(pass)
                        .context("Rust test count overflow.")?;
                    r.skipped = r
                        .skipped
                        .checked_add(ignored)
                        .context("Rust skip count overflow.")?;
                }
            }
            ensure!(running.is_none(), "Rust test summary incomplete.");
        }
        _ => bail!("Unsupported runtime check."),
    }
    ensure!(
        r.passed > 0,
        "No executed tests confirmed. {} skipped or inconclusive. Supply a focused check.",
        r.skipped
    );
    Ok(r)
}

pub(super) fn check(path: &Path, kind: &str, permitted: &dyn Fn() -> Result<()>) -> Result<String> {
    permitted()?;
    let (tool, args): (&str, &[&str]) = if kind == "parser" && path.join("project.godot").exists() {
        ("godot", &["--headless", "--editor", "--import"])
    } else if kind == "runtime-cargo" && path.join("Cargo.toml").is_file() {
        (
            "cargo",
            &[
                "test",
                "--offline",
                "--locked",
                "--workspace",
                "--",
                "--format",
                "terse",
            ],
        )
    } else if kind == "runtime-node" && path.join("package.json").is_file() {
        (
            "node",
            &[
                "--preserve-symlinks",
                "--preserve-symlinks-main",
                "--test",
                "--test-isolation=none",
            ],
        )
    } else if kind == "runtime-python" && path.join("tests").is_dir() {
        (
            "python",
            &["-I", "-B", "-S", "-c", include_str!("unittest_check.py")],
        )
    } else {
        bail!("No isolated {kind} runner applies. Supply the required verification evidence.")
    };
    let exe =
        process::find(tool).with_context(|| format!("Install {tool} and retry verification."))?;
    let work = tempfile::Builder::new().prefix("agent-verify-").tempdir()?;
    let boundary = Isolation::new()?;
    boundary.initialize(&work, true)?;
    let source = work.path().join("source");
    let home = work.path().join("home");
    boundary.home(&home)?;
    let runtime = tempfile::Builder::new().prefix("agent-tools-").tempdir()?;
    boundary.initialize(&runtime, false)?;
    let last = std::cell::Cell::new(std::time::Instant::now());
    let poll = || {
        if last.get().elapsed().as_millis() >= 150 {
            permitted()?;
            last.set(std::time::Instant::now());
        }
        Ok(())
    };
    snapshot(path, &source, &poll)?;
    let mut cmd = tools::prepare(&boundary, tool, &exe, runtime.path(), &home, &poll)?;
    cmd.current_dir(process::display(&source)).args(args);
    if tool == "node" {
        let reporter = runtime.path().join("node-check.mjs");
        fs::write(&reporter, include_str!("node-check.mjs"))?;
        let uri = tauri::Url::from_file_path(&reporter)
            .map_err(|_| anyhow::anyhow!("Invalid test reporter path."))?;
        cmd.arg(format!("--test-reporter={uri}"));
    }
    let (status, out, errors) = process::completed_isolated(&mut cmd, 600, permitted, &boundary)
        .with_context(|| format!("Cannot run {tool} inside the verification sandbox."))?;
    let report = format!("{out}\n{errors}");
    if !status.success() {
        return Err(classify_failure(tool, &format!("{status}\n{report}")));
    }
    if kind == "parser" {
        ensure!(
            !crate::game::engine_failed(&report),
            "Engine reported errors during isolated import."
        );
        return Ok(format!(
            "Isolated {tool} import succeeded. Output digest {}.",
            hash(report)
        ));
    }
    ensure!(
        !report.contains("SCRIPT ERROR")
            && !report.contains("Parse Error")
            && !report.contains("ERROR:"),
        "Runtime reported errors. Inspect the candidate logs."
    );
    let r = outcomes(tool, &out)?;
    Ok(format!(
        "Isolated {tool} runtime. {} passed, {} skipped or inconclusive. Output digest {}.",
        r.passed,
        r.skipped,
        hash(report)
    ))
}

pub(super) fn companion(
    root: &Path,
    name: &str,
    permitted: &dyn Fn() -> Result<()>,
) -> Result<String> {
    permitted()?;
    let original = crate::projects::within(root, name, true)?;
    ensure!(
        original.metadata()?.len() <= 4 * 1024 * 1024,
        "Generator too large for a standalone check."
    );
    let boundary = Isolation::new()?;
    let runtime = tempfile::tempdir()?;
    let scratch = tempfile::tempdir()?;
    boundary.initialize(&runtime, false)?;
    boundary.initialize(&scratch, true)?;
    let home = scratch.path().join("home");
    boundary.home(&home)?;
    let exe =
        process::find("python").context("Python 3 is required for checking the Blender source.")?;
    let mut cmd = tools::prepare(&boundary, "python", &exe, runtime.path(), &home, permitted)?;
    let file = runtime.path().join("source.txt");
    fs::copy(&original, &file)?;
    let digest = artifacts::digest(&original)?;
    ensure!(
        artifacts::digest(&file)? == digest,
        "Generator changed while staging."
    );
    cmd.args(["-I","-B","-S","-c",r#"
import ast, sys
src=open(sys.argv[1],'rb').read()
tree=ast.parse(src)
compile(tree,'source','exec')
if not any(isinstance(n,ast.Import) and any(a.name=='bpy' for a in n.names) or isinstance(n,ast.ImportFrom) and n.module=='bpy' for n in ast.walk(tree)): sys.exit(2)
if not any(isinstance(n,ast.Attribute) and n.attr in ('ops','data','context') for n in ast.walk(tree)): sys.exit(3)
print('compiled')
"#]).arg(process::display(&file));
    let (status, out, _) = process::completed_isolated(&mut cmd, 30, permitted, &boundary)?;
    ensure!(
        status.success() && out.trim() == "compiled" && digest == artifacts::digest(&original)?,
        "The companion must compile and reference Blender. Supply a Python test suite for general code."
    );
    Ok(format!(
        "{name} compiled as Blender source without execution. The scene is checked separately. Source SHA-256 {digest}."
    ))
}

#[cfg(test)]
mod tests;
