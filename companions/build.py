"""Build the shared, source-only companion trees using Python 3.11 or newer."""
import argparse
import io
import json
import os
from pathlib import Path
import stat
import sys
import zipfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import creative_kit as workspace
import desktop_kit as desktop


def resource_mode(path: Path, directory: bool):
    """Use a descriptor because chmod's follow_symlinks flag varies across platforms."""
    flags = os.O_RDONLY | os.O_NOFOLLOW
    descriptor = os.open(path, flags | (os.O_DIRECTORY if directory else 0))
    try:
        info = os.fstat(descriptor)
        if directory:
            if not stat.S_ISDIR(info.st_mode):
                raise ValueError("Unexpected resource directory.")
        elif not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
            raise ValueError("Unexpected resource file.")
        os.fchmod(descriptor, 0o755 if directory else 0o644)
    finally:
        os.close(descriptor)


def build(destination: Path) -> dict[str, str]:
    """Write only the reviewed files. Publish the identities last."""
    if sys.version_info < (3, 11):
        raise ValueError("Use Python 3.11 or later.")
    if destination.is_symlink():
        raise ValueError("Choose a new local output directory.")
    output = destination.resolve()
    if output == HERE or output in HERE.parents:
        raise ValueError("Choose a separate directory for the generated files.")
    output.mkdir(parents=True, exist_ok=True)
    if any(output.iterdir()):
        raise ValueError("The output directory must be empty.")

    archive, inventory = workspace.prepare(list(workspace.TOOLS), list(workspace.EDITORS))
    tools_pin = desktop.sha(desktop.manifest(desktop.prepare()))
    with zipfile.ZipFile(io.BytesIO(archive)) as bundle:
        manifest = bundle.read("contents.json")
        web_pin = workspace.sha(manifest)
        files = {"contents.json": web_pin, **inventory["files"]}
        if sorted(bundle.namelist()) != sorted(files):
            raise ValueError("Unexpected entries in the workspace.")
        web = output / ("Workspace-" + web_pin[:16])
        web.mkdir()
        for name, digest in files.items():
            target = web / name
            if not target.is_relative_to(web) or ".." in target.parts:
                raise ValueError("Invalid workspace member.")
            target.parent.mkdir(exist_ok=True, parents=True)
            with workspace.checked_path(target).open("xb") as stream:
                stream.write(bundle.read(name))
            if workspace.sha(workspace.read(target, 1024 * 1024)) != digest:
                raise ValueError("Workspace changed during staging.")

    tools = output / ("Tools-" + tools_pin[:16])
    desktop.build(tools, tools_pin)
    scripts = desktop.verify(tools, tools_pin)
    # These are read-only application resources, also installed system-wide on Linux.
    if os.name == "posix":
        for tree, names in ((web, files), (tools, scripts)):
            directories = {tree}
            for name in {*names, "contents.json"}:
                path = tree / name
                for parent in path.parents:
                    if parent == tree:
                        break
                    directories.add(parent)
                resource_mode(path, False)
            for directory in directories:
                resource_mode(directory, True)
    pins = {"workspace": web_pin, "tools": tools_pin}
    with (output / "pins.json").open("x", encoding="ascii", newline="\n") as stream:
        stream.write(json.dumps(pins) + "\n")
    return pins


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("output", type=Path, help="New or empty staging directory")
    try:
        print(json.dumps(build(cli.parse_args().output)))
    except (OSError, ValueError, zipfile.BadZipFile) as failure:
        cli.error(str(failure))
