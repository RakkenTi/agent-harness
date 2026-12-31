use crate::{Harness, policy::Operation, process, projects};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

fn editor_path() -> Option<PathBuf> {
    [
        ("LOCALAPPDATA", "Programs/Microsoft VS Code/Code.exe"),
        ("ProgramFiles", "Microsoft VS Code/Code.exe"),
        ("LOCALAPPDATA", "Programs/cursor/Cursor.exe"),
        ("ProgramFiles", "Notepad++/notepad++.exe"),
    ]
    .iter()
    .filter_map(|(key, path)| std::env::var_os(key).map(|root| PathBuf::from(root).join(path)))
    .find(|p| p.is_absolute() && p.is_file())
}
fn editor(root: &Path, path: &str, line: u32) -> Result<Command> {
    ensure!((1..=100_000_000).contains(&line), "Choose a valid line.");
    let file = projects::within(root, path, true)?;
    ensure!(file.is_file(), "Select a project file.");
    let Some(exe) = editor_path() else {
        ensure!(
            line == 1,
            "Install VS Code, Cursor or Notepad++ to jump to a line."
        );
        let mut app = process::hidden(process::system("notepad.exe"));
        app.arg(process::display(&file));
        return Ok(app);
    };
    let mut app = process::hidden(&exe);
    if exe.file_name().is_some_and(|name| name == "notepad++.exe") {
        app.arg(format!("-n{line}")).arg(process::display(&file));
    } else {
        app.env_remove("ELECTRON_RUN_AS_NODE").args([
            "--wait",
            "--goto",
            &format!("{}:{line}:1", process::display(&file)),
        ]);
    }
    Ok(app)
}
fn terminal(root: &Path) -> Command {
    let mut cmd = process::hidden(process::system("WindowsPowerShell\\v1.0\\powershell.exe"));
    cmd.current_dir(process::display(root))
        .args(["-NoLogo", "-NoProfile"])
        .creation_flags(0x00000010);
    cmd
}
impl Harness {
    pub fn external(
        &self,
        project: &str,
        task: &str,
        tool: &str,
        path: &str,
        line: u32,
    ) -> Result<Value> {
        ensure!(
            !crate::broker::elevated()?,
            "Use an ordinary Windows account."
        );
        let (p, root) = self.tool_directory(
            project,
            task,
            if tool == "terminal" {
                Operation::Terminal
            } else {
                Operation::Editor
            },
        )?;
        let mut cmd = match tool {
            "editor" => editor(&root, path, line)?,
            "terminal" => terminal(&root),
            _ => bail!("Choose the external editor or a terminal."),
        };
        ensure!(
            p["permission"] == self.project(project)?["permission"],
            "Permissions changed. Review access."
        );
        let lifetime = self.operating(false)?;
        let child = cmd
            .spawn()
            .context("Unable to open the external tool. Check its installation.")?;
        let pid = child.id();
        std::thread::spawn(move || {
            let mut child = child;
            let _ = child.wait();
            drop(lifetime);
        });
        Ok(json!({"tool":tool,"pid":pid,"path":path,"line":line}))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn paths_are_validated_before_dispatch() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        fs::write(tmp.path().join("safe file.rs"), "abc")?;
        let command = editor(&tmp.path().canonicalize()?, "safe file.rs", 1)?;
        assert!(
            command
                .get_args()
                .any(|arg| arg.to_string_lossy().contains("safe file.rs"))
        );
        for rel in ["../not-here", "x:7", ".env", ".git/config"] {
            assert!(editor(tmp.path(), rel, 1).is_err());
        }
        Ok(())
    }
    #[test]
    #[ignore = "opens a disposable editor window and a self-closing external PowerShell on Windows"]
    fn real_tools_at_line_and_cwd() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let repo = tmp.path().join("Editor test folder");
        fs::create_dir_all(&repo)?;
        let proof = repo.join("proof.ps1");
        fs::write(
            &proof,
            "[IO.File]::WriteAllText((Join-Path (Get-Location) 'result.txt'),(Get-Location).Path)",
        )?;
        let mut sh = terminal(&repo);
        sh.args(["-NonInteractive", "-File", &process::display(&proof)]);
        let mut shell = sh.spawn()?;
        let _job = process::job(&shell)?;
        ensure!(
            shell.wait()?.success(),
            "PowerShell refused the synthetic cwd test."
        );
        assert_eq!(
            PathBuf::from(fs::read_to_string(repo.join("result.txt"))?).canonicalize()?,
            repo.canonicalize()?
        );
        let repo = repo.canonicalize()?;
        let file = "agent-disposable-line-test.txt";
        fs::write(
            repo.join(file),
            (1..=100)
                .map(|i| format!("example {i}\n"))
                .collect::<String>(),
        )?;
        let user = tmp.path().join("Code test settings");
        fs::create_dir_all(user.join("User"))?;
        fs::write(
            user.join("User/settings.json"),
            r#"{"workbench.startupEditor":"none","telemetry.telemetryLevel":"off","update.mode":"none","extensions.autoUpdate":false,"security.workspace.trust.untrustedFiles":"open","window.restoreWindows":"none","editor.accessibilitySupport":"on"}"#,
        )?;
        let mut app = editor(&repo, file, 73)?;
        ensure!(
            Path::new(app.get_program())
                .file_name()
                .is_some_and(|v| v == "Code.exe"),
            "This test requires VS Code."
        );
        app.args([
            "--new-window",
            "--disable-extensions",
            "--skip-welcome",
            "--skip-release-notes",
            "--disable-updates",
            "--user-data-dir",
            &process::display(&user),
            "--extensions-dir",
            &process::display(&tmp.path().join("extensions")),
        ]);
        let mut proc = app.spawn()?;
        let _appjob = process::job(&proc)?;
        let script = include_str!("../../scripts/editor-probe.ps1");
        let mut ps = process::hidden(process::system("WindowsPowerShell\\v1.0\\powershell.exe"));
        ps.args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("AGENT_TEST_EDITOR_PID", proc.id().to_string());
        let result = process::output(&mut ps, 60);
        if result.is_err() {
            let _ = proc.kill();
        }
        let proof = result?;
        println!("External shell cwd confirmed. {proof}");
        ensure!(proof.contains("Ln 73"), "Line indicator not verified.");
        Ok(())
    }
}
