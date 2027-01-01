"""Assemble only reviewed offline creative tools. Never discover files by walking a project."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re
import stat
import zipfile

HERE = Path(__file__).absolute().parent
SHELL = ("index.html", "workspace.css", "workspace.js", "review-set.js", "WORKSPACE.md", "LICENSE.txt")
VIEWER = ("studio/mesh.js", "studio/glb.js")
TOOLS = {
    "studio": ("studio", "index.html studio.css media.css scene.js map.js mesh.js glb.js media.js effects.js interactive.js studio.js README.md"),
    "voice": ("voice-studio", "index.html studio.css desk.js app.js elevenlabs.py README.md VOICE_WINDOW.md"),
    "meshy": ("meshy-prototypes", "index.html desk.css desk.js ui.js adapter.py README.md"),
    "wiki": ("wiki", "index.html wiki.css wiki.js app.js README.md skills/game-wiki/SKILL.md"),
}
EDITORS = {
    "blender": ("blender-live", "agent_scene_bridge.zip", "extension/", "",
                "blender_manifest.toml __init__.py bridge.py timing.py background.py preview.py COPYING"),
    "godot": ("godot-live", "agent_scene.zip", "", "addons/agent_scene/",
              "plugin.cfg plugin.gd scene_report.gd playtest.gd playtest_metrics.gd playtest_options.gd "
              "playtest_output.gd playtest_panel.gd playtest_review.gd playtest_video.gd"),
}
MAX_FILE = 512 * 1024
MAX_KIT = 8 * 1024 * 1024


def sha(data):
    return hashlib.sha256(data).hexdigest()


def plain(info):
    return not stat.S_ISLNK(info.st_mode) and not getattr(info, "st_file_attributes", 0) & 0x400


def checked_path(path):
    if path.drive.startswith("\\") or ".." in path.parts:
        raise ValueError("Use an ordinary local path without parent traversal.")
    for folder in reversed(path.absolute().parents):
        info = folder.lstat()
        if not plain(info) or not stat.S_ISDIR(info.st_mode):
            raise ValueError("Linked directories are unsupported.")
    return path


def read(path, limit=MAX_FILE):
    info = checked_path(path).lstat()
    if not plain(info) or not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > limit:
        raise ValueError(f"Choose an unlinked regular file within the size limit: {path.name}")
    with path.open("rb") as src:
        data = src.read(limit + 1)
    if not data or len(data) != info.st_size:
        raise ValueError(f"Empty or changed file: {path.name}")
    return data


def archive(files):
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w", allowZip64=False) as bundle:
        for name, data in sorted(files.items()):
            entry = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            bundle.writestr(entry, data, compress_type=zipfile.ZIP_STORED)
    if output.tell() > MAX_KIT:
        raise ValueError("Kit exceeds 8 MiB.")
    return output.getvalue()


def select(names, choices):
    if len(set(names)) != len(names) or not set(names) <= choices.keys():
        raise ValueError("Use each supported component once.")
    return [key for key in choices if key in names]


def prepare(tools, editors=(), root=HERE):
    tools = select(tools, TOOLS)
    editors = select(editors, EDITORS)
    if not tools:
        raise ValueError("Choose at least one workspace tool.")
    names = set(SHELL)
    if "meshy" in tools:
        names.update(VIEWER)
    for key in tools:
        folder, entries = TOOLS[key]
        names.update(folder + "/" + name for name in entries.split())
    files = {name: read(root / name) for name in sorted(names)}
    original = b'data-tools="studio voice meshy wiki" data-editors=""'
    if files["index.html"].count(original) != 1:
        raise ValueError("Workspace selection marker changed. Review the shell first.")
    marker = f'data-tools="{" ".join(tools)}" data-editors="{" ".join(editors)}"'
    files["index.html"] = files["index.html"].replace(original, marker.encode("ascii"))
    nested = {}
    for key in editors:
        folder, target, source, prefix, entries = EDITORS[key]
        members = {prefix + name: read(root / folder / source / prefix / name) for name in entries.split()}
        filename = folder + "/" + target
        files[filename] = archive(members)
        nested[filename] = {name: sha(data) for name, data in sorted(members.items())}
        guide = folder + "/README.md"
        files[guide] = read(root / guide)
    manifest = {"format": "creative-kit/1", "tools": tools, "editors": editors, "editorFiles": nested,
                "files": {name: sha(data) for name, data in sorted(files.items())}}
    files["contents.json"] = json.dumps(manifest, sort_keys=True, indent=2).encode()
    return archive(files), manifest


def write(path, data, expected):
    if path.suffix.lower() != ".zip" or not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9 _.-]*\.zip", path.name, re.I):
        raise ValueError("Use a new local file ending in .zip.")
    if sha(data) != expected:
        raise ValueError("Selection or sources changed. Inspect the current list before building.")
    with checked_path(path).open("xb") as out:
        out.write(data)
    verify(path, data)


def verify(path, expected):
    # Byte comparison includes metadata, nested add-ons, duplicate entries and trailing data.
    if read(path, MAX_KIT) != expected:
        raise ValueError("Kit differs from the selected source files. Do not install it.")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("command", choices=("list", "build", "verify"))
    cli.add_argument("path", type=Path, nargs="?")
    cli.add_argument("--tools", nargs="+", choices=TOOLS, required=True)
    cli.add_argument("--editors", nargs="+", choices=EDITORS, default=[])
    cli.add_argument("--reviewed", help="SHA-256 shown by list for the exact selection")
    args = cli.parse_args()
    if (args.command == "list") != (args.path is None):
        cli.error("Supply a ZIP path for build or verify only.")
    if args.command == "build" and not args.reviewed:
        cli.error("Use list first and supply the reviewed digest with --reviewed.")
    try:
        data, manifest = prepare(args.tools, args.editors)
        if args.reviewed and args.reviewed != sha(data):
            raise ValueError("Reviewed digest does not match these sources and components.")
        if args.command == "list":
            print(json.dumps(manifest, indent=2))
        elif args.command == "build":
            write(args.path, data, args.reviewed)
        else:
            verify(args.path, data)
        print("SHA-256", sha(data))
    except (OSError, ValueError) as error:
        cli.error(str(error))


if __name__ == "__main__":
    main()
