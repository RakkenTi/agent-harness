//! Stage only the selected toolchain into read-only storage. An AppContainer
//! has no need to see the operator's rustup home or Python site packages.
use super::*;
use std::{path::PathBuf, process::Command};

pub(crate) fn copy_selected(
    src: &Path,
    dst: &Path,
    accept: fn(&str, bool) -> bool,
    poll: &dyn Fn() -> Result<()>,
) -> Result<()> {
    poll()?;
    fs::create_dir_all(dst)?;
    for item in fs::read_dir(src)? {
        let item = item?;
        let name = item.file_name();
        let meta = fs::symlink_metadata(item.path())?;
        if !accept(&name.to_string_lossy().to_ascii_lowercase(), meta.is_dir()) {
            continue;
        }
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Select a standalone verification toolchain."
        );
        if meta.is_dir() {
            copy_selected(&item.path(), &dst.join(name), accept, poll)?;
        } else if meta.is_file() {
            fs::copy(item.path(), dst.join(name))?;
        }
    }
    Ok(())
}

fn python(exe: &Path, dir: &Path, poll: &dyn Fn() -> Result<()>) -> Result<PathBuf> {
    let src = exe.parent().context("Missing Python installation.")?;
    copy_selected(
        src,
        dir,
        |name, is_dir| {
            !is_dir
                && (matches!(name, "python.exe" | "python3.exe")
                    || (name.ends_with(".dll")
                        && (name.starts_with("python3") || name.starts_with("vcruntime"))))
        },
        poll,
    )?;
    for name in ["Lib", "DLLs"] {
        let sub = src.join(name);
        if sub.is_dir() {
            copy_selected(
                &sub,
                &dir.join(name),
                |file, folder| {
                    if folder {
                        !matches!(
                            file,
                            "site-packages"
                                | "__pycache__"
                                | "test"
                                | "tests"
                                | "ensurepip"
                                | "idlelib"
                                | "turtledemo"
                        )
                    } else {
                        [".py", ".pyd", ".dll", ".zip"]
                            .iter()
                            .any(|e| file.ends_with(e))
                    }
                },
                poll,
            )?;
        }
    }
    let target = dir.join(exe.file_name().unwrap());
    ensure!(
        target.is_file(),
        "Select a standalone Python 3 installation."
    );
    Ok(target)
}

const TARGET: &str = "x86_64-pc-windows-msvc";
fn rust(exe: &Path, dir: &Path, poll: &dyn Fn() -> Result<()>) -> Result<PathBuf> {
    let proxy = exe.with_file_name("rustup.exe");
    let resolved = if proxy.is_file() && same_file::is_same_file(exe, &proxy)? {
        let mut cmd = process::hidden(proxy);
        cmd.current_dir(process::system(""))
            .env("RUSTUP_AUTO_INSTALL", "0")
            .args(["which", "cargo"]);
        PathBuf::from(process::output(&mut cmd, 12)?.trim())
    } else {
        exe.to_owned()
    };
    ensure!(
        resolved.is_absolute() && resolved.is_file(),
        "A local Rust toolchain is required."
    );
    let src = resolved.parent().context("Missing Rust toolchain.")?;
    let bin = dir.join("bin");
    copy_selected(
        src,
        &bin,
        |n, folder| {
            !folder
                && (matches!(n, "rustdoc.exe" | "rustc.exe" | "cargo.exe") || n.ends_with(".dll"))
        },
        poll,
    )?;
    let sub = Path::new("lib/rustlib").join(TARGET);
    let sysroot = src.parent().context("Missing Rust libraries.")?.join(&sub);
    copy_selected(
        &sysroot.join("lib"),
        &dir.join(sub).join("lib"),
        |n, is_dir| !is_dir && !n.ends_with(".pdb"),
        poll,
    )?;
    ensure!(
        bin.join("rustc.exe").is_file(),
        "Install the local Rust compiler for verification."
    );
    Ok(bin.join("cargo.exe"))
}

pub(super) fn prepare(
    boundary: &Isolation,
    tool: &str,
    exe: &Path,
    dir: &Path,
    home: &Path,
    poll: &dyn Fn() -> Result<()>,
) -> Result<Command> {
    let path = match tool {
        "python" => python(exe, dir, poll)?,
        "cargo" => rust(exe, dir, poll)?,
        "godot" => {
            let target = dir.join("godot.exe");
            fs::copy(exe, &target)?;
            target
        }
        _ => exe.to_owned(),
    };
    let mut cmd = boundary.command(&path, home);
    let bin = path.parent().context("Missing verification tool.")?;
    let mut dirs = vec![bin.to_owned(), process::system("")];
    if tool == "cargo" {
        let linker = find_msvc_tools::find_tool(TARGET, "link.exe")
            .context("Install the x64 MSVC build tools.")?;
        dirs.push(
            linker
                .path()
                .parent()
                .context("No MSVC directory.")?
                .to_owned(),
        );
        for (key, value) in linker.env() {
            if key.eq_ignore_ascii_case("LIB") || key.eq_ignore_ascii_case("INCLUDE") {
                cmd.env(key, value);
            }
        }
        cmd.env("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER", linker.path())
            .env("CARGO_HOME", home.join("cargo"))
            .env("CARGO_NET_OFFLINE", "true")
            .env("RUSTC", bin.join("rustc.exe"))
            .env("RUSTDOC", bin.join("rustdoc.exe"));
    }
    cmd.env("PATH", std::env::join_paths(dirs)?);
    Ok(cmd)
}
