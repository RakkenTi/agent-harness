"""Build and verify a desktop companion directory without running its scripts.

Run with python -I -B. Review the files and SHA-256 printed by list, then pass
that digest independently to build and verify. A digest identifies exact bytes.
It does not establish who wrote them. This tool never changes an existing kit.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat


HERE = Path(__file__).absolute().parent
FILES = (
    "desktop.pyw",
    "voice-studio/voice_window.py",
    "voice-studio/elevenlabs.py",
    "meshy-prototypes/mesh_window.py",
    "meshy-prototypes/adapter.py",
    "handoff/handoff_window.py",
    "handoff/handoff.py",
    "editor-setup/editor_setup.py",
)
MANIFEST = "contents.json"
MAX_SCRIPT = 512 * 1024
MAX_TOTAL = 4 * 1024 * 1024


def sha(data):
    return hashlib.sha256(data).hexdigest()


def manifest(files):
    info = {"format": "desktop-kit/1", "files": {name: sha(data) for name, data in files.items()}}
    return json.dumps(info, sort_keys=True, separators=(",", ":")).encode("ascii")


def _local(path):
    path = Path(path)
    if (path.drive.startswith("\\") or (path.drive and not path.root) or ".." in path.parts
            or any(":" in p or p.endswith((" ", ".")) for p in path.parts if p != path.anchor)):
        raise ValueError("Use an ordinary local path without aliases or parent traversal.")
    return path.absolute()


def _plain(info):
    return not stat.S_ISLNK(info.st_mode) and not getattr(info, "st_file_attributes", 0) & 0x400


def _directory(path):
    for folder in (*reversed(path.parents), path):
        info = folder.lstat()
        if not _plain(info) or not stat.S_ISDIR(info.st_mode):
            raise ValueError("Linked or non-directory components are not supported.")


def _read(path, limit):
    _directory(path.parent)
    before = path.lstat()
    if (not _plain(before) or not stat.S_ISREG(before.st_mode)
            or before.st_nlink != 1 or not 0 < before.st_size <= limit):
        raise ValueError(f"Expected a nonempty, unlinked regular file within the size limit: {path.name}")
    with path.open("rb") as stream:
        opened = os.fstat(stream.fileno())
        if not os.path.samestat(before, opened):
            raise ValueError("File changed while opening.")
        data = stream.read(limit + 1)
    after = path.lstat()
    if (not os.path.samestat(before, after) or not _plain(after) or after.st_nlink != 1
            or after.st_size != len(data) or before.st_size != len(data)
            or before.st_mtime_ns != after.st_mtime_ns):
        raise ValueError(f"File changed while reading: {path.name}")
    return data


def _selection():
    if ("desktop.pyw" not in FILES or len(set(n.casefold() for n in FILES)) != len(FILES)
            or any(not re.fullmatch(r"(?:[a-z0-9_-]+/)?[a-z0-9_-]+\.pyw?", n) for n in FILES)):
        raise ValueError("Invalid desktop file allowlist.")
    return sorted(FILES)


def prepare(root=HERE):
    """Read only the reviewed source paths. Sibling browser assets stay separate."""
    root = _local(root)
    files = {}
    total = 0
    for name in _selection():
        data = _read(root / name, MAX_SCRIPT)
        total += len(data)
        if total > MAX_TOTAL:
            raise ValueError("Desktop scripts exceed 4 MiB.")
        try:
            text = data.decode("utf-8-sig")
            if not text.strip():
                raise ValueError("Empty script.")
            for line in text.splitlines()[:2]:
                coding = re.match(r"^\s*#.*?coding[:=]\s*([-\w.]+)", line)
                if coding and coding[1].lower() not in {"utf-8", "utf8", "utf_8"}:
                    raise ValueError("Non-UTF-8 encoding.")
            compile(text, name, "exec", dont_inherit=True)
        except (SyntaxError, ValueError, RecursionError, OverflowError):
            raise ValueError(f"Malformed UTF-8 Python script: {name}") from None
        files[name] = data
    return files


def _inventory(root):
    # Compare each directory before descending. Never walk an unknown subtree.
    expected = {"": {MANIFEST}}
    for name in _selection():
        folder, _, leaf = name.rpartition("/")
        if folder:
            expected[""].add(folder)
        expected.setdefault(folder, set()).add(leaf)
    for folder, names in expected.items():
        parent = root / folder
        _directory(parent)
        remaining = names.copy()
        for entry in parent.iterdir():
            if entry.name not in remaining:
                raise ValueError("Unexpected entry in desktop kit.")
            remaining.remove(entry.name)
        if remaining:
            raise ValueError("Missing entry in desktop kit.")


def verify(path, reviewed):
    """Verify the exact allowlist and return verified bytes for optional backup."""
    root = _local(path)
    _inventory(root)
    recorded = _read(root / MANIFEST, 64 * 1024)
    if sha(recorded) != reviewed:
        raise ValueError("Desktop manifest does not match the reviewed SHA-256.")
    files = prepare(root)
    # Canonical byte equality also rejects duplicate JSON keys and trailing data.
    if manifest(files) != recorded:
        raise ValueError("Desktop contents differ from the reviewed manifest.")
    return files


def _new_folder(path):
    target = _local(path)
    _directory(target.parent)
    if os.path.lexists(target):
        raise FileExistsError("Choose a new folder. Existing folders are never replaced.")
    return target


def _write(target, files, reviewed):
    # Exclusive creation and the manifest written last prevent an interrupted
    # copy from passing verification. Never delete a pre-existing destination.
    target.mkdir(mode=0o700)
    for folder in sorted({(target / name).parent for name in files} - {target}):
        _directory(target)
        folder.mkdir(mode=0o700)
    for name, data in [*files.items(), (MANIFEST, manifest(files))]:
        path = target / name
        _directory(path.parent)
        with path.open("xb") as stream:
            stream.write(data)
    verify(target, reviewed)


def build(path, reviewed, *, previous=None, previous_digest=None, backup=None, root=HERE):
    files = prepare(root)
    if sha(manifest(files)) != reviewed:
        raise ValueError("Source selection changed. Review list again before building.")
    target = _new_folder(path)
    if any(arg is not None for arg in (previous, previous_digest, backup)):
        if None in (previous, previous_digest, backup):
            raise ValueError("Supply the previous folder, its independent SHA-256 and a new backup folder.")
        old = _local(previous)
        saved = _new_folder(backup)
        if old in target.parents or old in saved.parents or saved == target:
            raise ValueError("Choose distinct new folders outside the previous kit.")
        snapshot = verify(old, previous_digest)
        _write(saved, snapshot, previous_digest)
    _write(target, files, reviewed)


def main():
    cli = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    commands = cli.add_subparsers(dest="command", required=True)
    commands.add_parser("list")
    create = commands.add_parser("build", allow_abbrev=False)
    check = commands.add_parser("verify", allow_abbrev=False)
    for action in (create, check):
        action.add_argument("path", type=Path)
        action.add_argument("--reviewed", required=True, help="Independently reviewed manifest SHA-256")
    create.add_argument("--previous", type=Path)
    create.add_argument("--previous-digest")
    create.add_argument("--backup", type=Path)
    args = cli.parse_args()
    try:
        if args.command == "list":
            data = manifest(prepare())
            print(data.decode("ascii"))
            digest = sha(data)
        elif args.command == "build":
            digest = args.reviewed
            build(args.path, digest, previous=args.previous,
                  previous_digest=args.previous_digest, backup=args.backup)
        else:
            digest = args.reviewed
            verify(args.path, digest)
        print("SHA-256", digest)
    except (ValueError, OSError) as exc:
        cli.error(str(exc))


if __name__ == "__main__":
    main()
