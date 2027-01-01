"""Stage the release kits, then verify the selected native runtime without a project or account."""
import argparse
import ast
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
HOST = ROOT / "scripts/companion-host.py"
MAX_HOST = 48 * 1024 * 1024


def require(ok, why):
    if not ok:
        raise ValueError(why)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def freeze(root, scratch):
    """Package only the selected scripts. They never execute imports from a user's project."""
    folder = scratch / "helper"
    output = "agent-tools.exe" if sys.platform == "win32" else "agent-tools"
    command = [
        sys.executable, "-I", "-B", "-m", "PyInstaller", "--onefile", "--console", "--noupx",
        "--name", "agent-tools", "--log-level", "WARN", "--distpath", str(folder),
        "--specpath", str(scratch), "--workpath", str(scratch / "work"),
    ]
    manifest = json.loads((root / "contents.json").read_bytes())
    imports = set()
    for rel, pin in sorted(manifest["files"].items()):
        script = root / rel
        require(script.suffix in {".py", ".pyw"} and script.resolve() == script
                and script.is_relative_to(root), "Unexpected script in the desktop manifest")
        data = script.read_bytes()
        require(sha(data) == pin, "Desktop script changed during staging")
        command += ["--add-data", str(script) + ":" + str(Path(rel).parent)]
        for node in ast.walk(ast.parse(data, filename=rel)):
            if isinstance(node, ast.Import):
                imports.update(n.name for n in node.names)
            elif isinstance(node, ast.ImportFrom) and node.module:
                imports.add(node.module)
                if node.module == "tkinter":
                    imports.update("tkinter." + n.name for n in node.names if n.name.islower())
    for name in sorted(imports):
        require(name.split(".")[0] in sys.stdlib_module_names, "The helper requires a nonstandard module")
        command += ["--hidden-import", name]
    command.append(str(HOST))
    subprocess.run(command, cwd=scratch, env=dict(os.environ, PYINSTALLER_CONFIG_DIR=str(scratch / "config")),
                   check=True, timeout=600)
    helper = folder / output
    require(set(folder.iterdir()) == {helper} and helper.is_file() and not helper.is_symlink()
            and 0 < helper.stat().st_size <= MAX_HOST, "Invalid tool host")
    if sys.platform == "darwin":
        subprocess.run(["/usr/bin/codesign", "--verify", "--strict", str(helper)], check=True)
    shutil.copyfile(helper, root / output)
    (root / output).chmod(0o755)
    manifest["files"][output] = sha(helper.read_bytes())
    data = json.dumps(manifest, sort_keys=True, separators=(",", ":")).encode("ascii")
    (root / "contents.json").write_bytes(data)
    return sha(data), output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="New output folder for this platform")
    args = parser.parse_args()
    require(sys.flags.isolated and sys.dont_write_bytecode and sys.version_info >= (3, 11),
            "Use an isolated Python 3.11+ build environment with -I -B.")
    require(sys.platform in ("win32", "darwin", "linux"), "Unsupported platform")
    output = args.output.resolve()
    require(not output.exists() and not args.output.is_symlink(), "Choose an unused output directory")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent, prefix="build-tools-") as work:
        scratch = Path(work).resolve()
        stage = scratch / "kits"
        subprocess.run([sys.executable, "-I", "-B", str(ROOT / "companions/build.py"), str(stage)],
                       stdout=subprocess.PIPE, check=True)
        pins = json.loads((stage / "pins.json").read_bytes())
        root = stage / ("Tools-" + pins["tools"][:16])
        frozen = sys.platform in ("win32", "darwin")
        if frozen:
            pins["tools"], host = freeze(root, scratch)
            root = root.rename(stage / ("Tools-" + pins["tools"][:16]))
            command = [str(root / host)]
        else:
            command = ["/usr/bin/python3", "-I", "-B", "-S", str(HOST)]
        command += ["--route", "desktop", "--kit", pins["tools"], "--workspace", pins["workspace"],
                    "--self-check"]
        # The frozen helper must run without Python, third-party site packages or the build PATH.
        keys = ("SYSTEMROOT", "WINDIR", "TEMP", "TMP", "TMPDIR", "USERPROFILE", "HOME",
                "LOCALAPPDATA", "APPDATA", "LANG", "LC_CTYPE")
        env = {k: os.environ[k] for k in keys if k in os.environ}
        env["PATH"] = os.path.join(env["SYSTEMROOT"], "System32") if os.name == "nt" else "/usr/bin:/bin"
        report = subprocess.check_output(command, env=env, cwd=root, timeout=120)
        require(json.loads(report) == dict(kit=pins["tools"], workspace=pins["workspace"],
                                           routes=6, frozen=frozen), "The installed helper failed its check")
        (stage / "pins.json").write_text(json.dumps(pins, sort_keys=True) + "\n", encoding="ascii", newline="\n")
        require(not output.exists(), "Output path changed while building")
        stage.rename(output)
    print(report.decode("ascii").strip())


if __name__ == "__main__":
    main()
