//! The native picker and native approval are the only way to trust a Rojo executable.
//! A project never supplies a command line, working directory, executable or bind host.
use super::*;
use files::Folder;
use mapping::Snapshot;
use std::{
    fs::{self, File},
    io::Read,
    net::{Ipv4Addr, TcpListener},
    process::Command,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(super) struct Tool {
    path: PathBuf,
    digest: String,
}

fn local(path: &Path) -> bool {
    let text = process::display(path);
    path.is_absolute()
        && text.as_bytes().get(1) == Some(&b':')
        && text.as_bytes()[0].is_ascii_alphabetic()
}

impl Tool {
    pub(super) fn choose(project: &Path) -> Result<Self> {
        let mut picker = rfd::FileDialog::new()
            .set_title("Choose a trusted standalone Rojo executable")
            .add_filter("Rojo", &["exe"]);
        if let Ok(profile) = process::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Profile)
        {
            let directory = profile.join(".rokit/tool-storage/rojo-rbx/rojo");
            if directory.is_dir() {
                picker = picker.set_directory(directory);
            }
        }
        let path = picker.pick_file().context("Rojo selection cancelled.")?;
        Self::inspect(&path, project)
    }
    pub(super) fn inspect(path: &Path, project: &Path) -> Result<Self> {
        ensure!(
            local(path)
                && path
                    .file_name()
                    .is_some_and(|v| v.eq_ignore_ascii_case("rojo.exe"))
                && files::plain(&fs::symlink_metadata(path)?),
            "Choose a standalone local rojo.exe."
        );
        let path = path.canonicalize()?;
        let lower = process::display(&path)
            .replace('/', "\\")
            .to_ascii_lowercase();
        ensure!(
            local(&path)
                && !crate::projects::overlaps(&path, project)
                && ![
                    "\\.rokit\\bin\\",
                    "\\.aftman\\bin\\",
                    "\\.foreman\\bin\\",
                    "\\windowsapps\\"
                ]
                .iter()
                .any(|v| lower.contains(v)),
            "Choose the installed Rojo binary outside the project, not a package-manager launcher."
        );
        let file = files::readonly(&path, 96 * 1024 * 1024)?;
        let digest = Self::identity(&file)?;
        Ok(Self { path, digest })
    }
    fn identity(mut file: &File) -> Result<String> {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        ensure!(
            bytes.starts_with(b"MZ") && bytes.len() >= 1024 * 1024,
            "Choose the actual installed standalone Rojo executable."
        );
        Ok(hash(bytes))
    }
    pub(super) fn pin(&self) -> Result<(Folder, File)> {
        let dir = Folder::root(
            self.path
                .parent()
                .context("The selected Rojo executable moved.")?,
        )?;
        let file = files::readonly(&self.path, 96 * 1024 * 1024)?;
        ensure!(
            Self::identity(&file)? == self.digest,
            "Rojo changed. Inspect and approve the installed executable again."
        );
        Ok((dir, file))
    }
    pub(super) fn describe(&self) -> String {
        format!("{}\nSHA-256 {}", process::display(&self.path), self.digest)
    }
    pub(super) fn public(&self) -> Value {
        json!({"path":process::display(&self.path),"digest":self.digest})
    }
}

pub(super) fn command(program: &Path, cwd: &Path) -> Result<Command> {
    let system = process::system("cmd.exe");
    let directory = system.parent().context("System folder unavailable.")?;
    let windows = directory.parent().context("Windows folder unavailable.")?;
    let mut cmd = Command::new(process::display(program));
    cmd.env_clear()
        .current_dir(process::display(cwd))
        .env("SYSTEMROOT", windows)
        .env("WINDIR", windows)
        .env("PATH", directory)
        .env("TEMP", process::display(cwd))
        .env("TMP", process::display(cwd))
        .env("HOME", process::display(cwd))
        .env("USERPROFILE", process::display(cwd));
    Ok(cmd)
}

struct Copy {
    _tmp: tempfile::TempDir,
    path: PathBuf,
    source: PathBuf,
}

impl Copy {
    fn prepare(scope: &Path, plan: &Snapshot) -> Result<Self> {
        let tmp = tempfile::Builder::new().prefix("rojo-").tempdir_in(scope)?;
        let path = tmp.path().canonicalize()?;
        let source = path.join("project");
        fs::create_dir(&source)?;
        plan.materialize(&source)?;
        Ok(Self {
            _tmp: tmp,
            path,
            source,
        })
    }
    fn launch(&self, tool: &Tool, plan: &Snapshot, verb: &str) -> Result<Command> {
        let mut cmd = command(&tool.path, &self.path)?;
        cmd.arg(verb)
            .arg(process::display(&self.source.join(&plan.manifest)));
        Ok(cmd)
    }
}

pub(super) fn build(
    scope: &Path,
    tool: &Tool,
    plan: &Snapshot,
    permitted: impl Fn() -> Result<()>,
) -> Result<Value> {
    let copy = Copy::prepare(scope, plan)?;
    let ext = if plan.place { "rbxlx" } else { "rbxmx" };
    let file = format!("output.{ext}");
    let mut cmd = copy.launch(tool, plan, "build")?;
    cmd.args(["--output", &file]);
    let _pin = tool.pin()?;
    let (status, _, _) = process::completed_while(&mut cmd, b"", 90, &permitted)?;
    ensure!(
        status.success(),
        "Rojo did not build this project. Check the selected mapping and installed CLI version."
    );
    let mut result = Vec::new();
    files::readonly(&copy.path.join(&file), 128 * 1024 * 1024)?.read_to_end(&mut result)?;
    ensure!(
        !result.is_empty() && result.windows(7).take(1024).any(|w| w == b"<roblox"),
        "Rojo did not produce a valid XML place or model."
    );
    permitted()?;
    let name = format!("builds/{}.{ext}", id());
    files::write_new(scope, &name, &result)?;
    Ok(
        json!({"file":process::display(&scope.join(&name)),"bytes":result.len(),
        "digest":hash(&result),"revision":plan.revision}),
    )
}

pub(super) struct Server {
    child: process::Managed,
    copy: Copy,
    pub(super) plan: Snapshot,
}

impl Server {
    pub(super) fn start(
        scope: &Path,
        tool: &Tool,
        plan: Snapshot,
        permitted: impl Fn() -> Result<()>,
    ) -> Result<Self> {
        let copy = Copy::prepare(scope, &plan)?;
        let mut cmd = copy.launch(tool, &plan, "serve")?;
        cmd.args(["--address", "127.0.0.1", "--port", &plan.port.to_string()]);
        let _pin = tool.pin()?;
        drop(TcpListener::bind((Ipv4Addr::LOCALHOST,plan.port))
            .context("That loopback port is in use. Choose another project port or stop its existing server.")?);
        permitted()?;
        let mut child = process::Managed::launch(&mut cmd)?;
        child.feed(Vec::new());
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut ready = false;
        let mut listening = false;
        while Instant::now() < deadline {
            permitted()?;
            ensure!(
                child.child.try_wait()?.is_none(),
                "Rojo exited before opening the selected project."
            );
            if let Ok((_, line)) = child.lines.recv_timeout(Duration::from_millis(100)) {
                listening |= line.contains("Rojo server listening");
                if listening && line.contains(&plan.port.to_string()) {
                    ready = true;
                    break;
                }
            }
        }
        ensure!(
            ready && child.child.try_wait()?.is_none(),
            "Rojo did not confirm a loopback listener. The managed job has been stopped."
        );
        Ok(Self { child, copy, plan })
    }
    pub(super) fn alive(&self) -> bool {
        while self.child.lines.try_recv().is_ok() {}
        matches!(self.child.child.try_wait(), Ok(None))
    }
    pub(super) fn sync(&mut self, plan: Snapshot) -> Result<()> {
        ensure!(self.alive(), "The Rojo session ended.");
        self.plan.replace_scripts(&self.copy.source, &plan)?;
        self.plan = plan;
        Ok(())
    }
    pub(super) fn status(&self) -> Value {
        json!({"manifest":self.plan.manifest,"port":self.plan.port,"revision":self.plan.revision})
    }
}
