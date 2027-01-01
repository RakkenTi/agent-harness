//! Desktop helpers have a fixed command surface. Neither a project nor the
//! webview selects a program, argument vector, environment or working folder.
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub(crate) const MIB: usize = 1024 * 1024;
pub(crate) const HOST_LIMIT: usize = 48 * MIB;
pub(crate) const TOOLS_LIMIT: usize = 56 * MIB;

#[cfg(windows)]
pub(crate) const HOST: &str = "agent-tools.exe";
#[cfg(target_os = "macos")]
const HOST: &str = "agent-tools";

fn pins() -> Result<(&'static str, &'static str)> {
    Ok((
        option_env!("HARNESS_DESKTOP_TOOLS_MANIFEST").context("Missing tools")?,
        option_env!("HARNESS_DESKTOP_WORKSPACE_MANIFEST").context("Missing workspace")?,
    ))
}

fn kit(base: &Path, prefix: &str, pin: &str) -> Result<PathBuf> {
    ensure!(base.is_absolute() && pin.len() == 64 && pin.bytes().all(|b| b.is_ascii_hexdigit()));
    Ok(base.join(format!("{prefix}-{}", &pin[..16])))
}

#[cfg(target_os = "linux")]
fn system_python() -> Result<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    // OS packages supply Python and Tk. Ignore PATH, project environments and user sites.
    let exe = Path::new("/usr/bin/python3").canonicalize()?;
    ensure!(exe.parent() == Some(Path::new("/usr/bin")));
    let meta = exe.metadata()?;
    ensure!(
        meta.is_file() && meta.uid() == 0 && meta.mode() & 0o022 == 0 && meta.mode() & 0o111 != 0
    );
    Ok(exe)
}

pub(crate) fn available(base: &Path) -> bool {
    // The caller verifies the entire installed kit against its embedded manifest.
    #[cfg(target_os = "linux")]
    {
        let _ = base;
        system_python().is_ok()
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        pins()
            .and_then(|(tools, _)| kit(base, "Tools", tools))
            .is_ok_and(|dir| {
                dir.join(HOST).symlink_metadata().is_ok_and(|m| {
                    #[cfg(target_os = "macos")]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        if m.permissions().mode() & 0o100 == 0 {
                            return false;
                        }
                    }
                    m.is_file() && m.len() > 0 && m.len() <= HOST_LIMIT as u64
                })
            })
    }
}

pub(crate) fn command(base: &Path, target: &str) -> Result<Command> {
    let (tools, workspace) = pins()?;
    configured(base, target, tools, workspace)
}

pub(crate) fn configured(
    base: &Path,
    target: &str,
    tools: &str,
    workspace: &str,
) -> Result<Command> {
    ensure!(matches!(
        target,
        "blender" | "godot" | "mesh" | "voice" | "changes" | "desktop"
    ));
    let root = kit(base, "Tools", tools)?;
    let _web = kit(base, "Workspace", workspace)?;
    #[cfg(any(windows, target_os = "macos"))]
    let mut cmd = {
        let mut c = Command::new(root.join(HOST));
        c.args(["--route", target, "--kit", tools, "--workspace", workspace]);
        c
    };
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = Command::new(system_python()?);
        c.args(["-I", "-B", "-S"]);
        match target {
            "blender" | "godot" => {
                c.arg(root.join("editor-setup/editor_setup.py"))
                    .arg("--workspace")
                    .arg(_web)
                    .args(["--manifest-sha256", workspace, "--editor", target]);
            }
            "voice" => {
                c.arg(root.join("voice-studio/voice_window.py"));
            }
            "mesh" => {
                c.arg(root.join("meshy-prototypes/mesh_window.py"));
            }
            "changes" => {
                c.arg(root.join("handoff/handoff_window.py"));
            }
            "desktop" => {
                c.arg(root.join("desktop.pyw"))
                    .args(["--kit", tools, "--workspace", workspace]);
            }
            _ => unreachable!(),
        }
        c
    };
    cmd.current_dir(&root)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let home = crate::process::known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_Profile)?;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .env("USERPROFILE", home);
        for name in [
            "SystemRoot",
            "WINDIR",
            "TEMP",
            "TMP",
            "LOCALAPPDATA",
            "APPDATA",
        ] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
    }
    #[cfg(unix)]
    {
        cmd.env("PATH", "/usr/bin:/bin");
        for name in [
            "HOME",
            "USER",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "TMPDIR",
            "DISPLAY",
            "XAUTHORITY",
            "XDG_RUNTIME_DIR",
            "WAYLAND_DISPLAY",
            "DBUS_SESSION_BUS_ADDRESS",
        ] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        #[cfg(target_os = "macos")]
        if Path::new("/etc/ssl/cert.pem").is_file() {
            cmd.env("SSL_CERT_FILE", "/etc/ssl/cert.pem");
        }
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_targets_and_environment() -> Result<()> {
        let root = tempfile::tempdir()?;
        let pin = "a".repeat(64);
        for invalid in ["", "../../other", "--audio", "mesh -v", "python"] {
            assert!(configured(root.path(), invalid, &pin, &pin).is_err());
        }
        assert!(configured(root.path(), "mesh", "../bad", &pin).is_err());
        for name in ["voice", "mesh", "godot", "blender", "desktop", "changes"] {
            let cmd = configured(root.path(), name, &pin, &pin)?;
            let dir = root.path().join("Tools-aaaaaaaaaaaaaaaa");
            assert_eq!(cmd.get_current_dir(), Some(dir.as_path()));
            assert!(
                !cmd.get_envs()
                    .any(|(k, _)| k.to_string_lossy().contains("KEY") || k == "PYTHONPATH")
            );
            #[cfg(any(windows, target_os = "macos"))]
            {
                assert_eq!(cmd.get_program(), dir.join(HOST).as_os_str());
                assert_eq!(
                    cmd.get_args().collect::<Vec<_>>(),
                    ["--route", name, "--kit", &pin, "--workspace", &pin]
                );
            }
            #[cfg(target_os = "linux")]
            {
                assert_eq!(cmd.get_program(), system_python()?.as_os_str());
                assert_eq!(
                    cmd.get_args().take(3).collect::<Vec<_>>(),
                    ["-I", "-B", "-S"]
                );
            }
        }
        Ok(())
    }
}
