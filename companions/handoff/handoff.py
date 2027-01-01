"""Offline exchange of explicitly selected, existing UTF-8 project files."""
from __future__ import annotations

import difflib
import hashlib
import json
import os
import re
import stat
from dataclasses import dataclass
from pathlib import Path

FILE_LIMIT = 192 * 1024
TOTAL_LIMIT = 1024 * 1024
WIRE_LIMIT = 3 * TOTAL_LIMIT
LOCK = ".handoff-in-progress"
TYPES = set("txt md rst csv tsv css html htm py gd gdshader tscn tres rs ts tsx js jsx c h cpp hpp cs go java lua vue svelte glsl wgsl".split())
PRIVATE_WORDS = re.compile(
    r"(^|[-_. ])(secret[s]?|password[s]?|credentials?|key[s]?|tokens?|private|profile[s]?|"
    r"session[s]?|auth|env|passwd|cookies?|vault|login|cert[s]?|settings|config)([-_. ]|$)", re.I)
BLOCKED = set("appdata windows programdata startup system32 node_modules vendor dist build target site-packages "
              "virtualenv venv hooks autorun backup backups recovery".split())
SENSITIVE = re.compile(
    r"-----BEGIN [^\n]*PRIVATE KEY|(?:[a-z][a-z0-9+.-]*://)[^\s/]+:[^/\s]+@|"
    r"\b(?:password|passwd|credentials?|client[_-]?secret|secret|access[_-]?key|api[_-]?key|"
    r"auth(?:orization)?|(?:access|refresh|session)[_-]?token|token|cookie)[\"']?\s*[:=]|"
    r"\b(?:Bearer\s+\S+|sk-[\w-]{12,}|gh[pousr]_\w{12,}|github_pat_\w+|AKIA[A-Z0-9]{16})|"
    r"(?:[a-z]:[\\/]Users[\\/]|/(?:home|Users)/)[^/\\\s]+[\\/]", re.I)


class Blocked(ValueError):
    """Safe to show without printing file contents."""


def require(condition, message):
    if not condition:
        raise Blocked(message)


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def encode(data) -> bytes:
    return json.dumps(data, sort_keys=True, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode()


def alias(value):
    return isinstance(value, str) and re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,47}", value)


def reference(project, work="", fence=0, resources=()):
    require(alias(project), "Use a short lowercase project alias.")
    require(isinstance(work, str) and type(fence) is int and (
        (not work and fence == 0) or
        (re.fullmatch("[0-9a-f]{32}", work) and 0 < fence <= 2**53 - 1)),
        "Supply a Hub work ID and positive lease fence together, or leave both blank.")
    require(isinstance(resources, (list, tuple)) and len(resources) <= 32 and
            all(isinstance(r, str) and len(r) <= 128 and len(r.split("/")) <= 8 and
                all(alias(part) for part in r.split("/")) for r in resources),
            "Use short slash-separated reservation aliases.")
    return dict(project=project, work=work, fence=fence, resources=sorted(set(resources)))


def relative(name):
    require(isinstance(name, str) and 0 < len(name) <= 220, "Invalid relative file name.")
    parts = name.split("/")
    require(len(parts) <= 16 and Path(name).suffix.lower()[1:] in TYPES, "Unsupported text file type.")
    for p in parts:
        require(re.fullmatch(r"[a-zA-Z0-9_-][a-zA-Z0-9 _.-]{0,99}", p) and not p.endswith((" ", "."))
                and not re.fullmatch(r"(?:con|prn|aux|nul|com[0-9]|lpt[0-9])", p.split(".")[0].rstrip(), re.I)
                and p.lower() not in BLOCKED and not PRIVATE_WORDS.search(p),
                "Unsafe, hidden or private file name. Select ordinary project text only.")
    return name


def text(data):
    require(0 < len(data) <= FILE_LIMIT, "Only nonempty text up to 192 KiB is supported.")
    try:
        value = data.decode("utf-8")
    except UnicodeDecodeError:
        raise Blocked("Select UTF-8 text only.") from None
    require(not re.search(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\u200b-\u200f\u2028-\u202e\u2066-\u2069\ufeff]|\r(?!\n)", value),
            "Binary data, invisible controls, lone carriage returns and BOMs are blocked.")
    require(value.count("\n") < 4000 and all(len(line) <= 8192 for line in value.split("\n")),
            "Select shorter files for review.")
    require(not SENSITIVE.search(value), "Possible credential or personal path. Exclude this file.")
    return value


def local(path):
    path = Path(path)
    require(path.is_absolute() and ".." not in path.parts and not str(path).startswith(("//", "\\\\")),
            "Choose an absolute local path.")
    if os.name == "nt":
        import ctypes
        require(re.fullmatch("[A-Za-z]:", path.drive) and ":" not in str(path)[2:]
                and ctypes.windll.kernel32.GetDriveTypeW(path.anchor) in (2, 3),
                "Choose a local or removable Windows drive.")
    return path


def ordinary(info):
    require(not stat.S_ISLNK(info.st_mode) and not (getattr(info, "st_file_attributes", 0) & 0x400),
            "Links and reparse points are blocked.")


def directory(path):
    path = local(path)
    for part in reversed(path.parents):
        ordinary(part.lstat())
    info = path.lstat()
    ordinary(info)
    require(stat.S_ISDIR(info.st_mode), "Choose an existing folder.")
    return info.st_dev, info.st_ino


def project_root(path):
    root = local(path)
    require(root.parent != root and root != Path.home() and
            all(not p.startswith(".") and p.lower() not in BLOCKED for p in root.parts[1:]),
            "Choose a dedicated project folder outside system, hidden and profile folders.")
    directory(root)
    return root


def identify(root, path):
    path = local(path)
    require(root in path.parents, "Selection is outside the project.")
    return relative(path.relative_to(root).as_posix())


def read(path, limit=FILE_LIMIT):
    directory(path.parent)
    info = path.lstat()
    ordinary(info)
    require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_size <= limit,
            "Select an ordinary, unshared file within the size limit.")
    with path.open("rb") as f:
        opened = os.fstat(f.fileno())
        require(os.path.samestat(info, opened), "File changed while opening.")
        content = f.read(limit + 1)
        after = os.fstat(f.fileno())
    require(len(content) == info.st_size and after.st_mtime_ns == info.st_mtime_ns and
            os.path.samestat(info, path.lstat()), "File changed while reading.")
    return content, (info.st_dev, info.st_ino, info.st_mtime_ns, info.st_mode)


def entry(name, before, after):
    text(before)
    content = text(after)
    require(before != after, "Selection includes an unchanged file.")
    return dict(path=name, base=digest(before), result=digest(after), text=content)


def bundle(ref, files, reverse=""):
    return dict(format="handoff-v1", reference=ref, files=files, reverses=reverse)


def check(data):
    require(type(data) is dict and set(data) == {"format", "reference", "files", "reverses"}
            and data["format"] == "handoff-v1", "Unsupported package format.")
    ref = data["reference"]
    require(type(ref) is dict and set(ref) == {"project", "work", "fence", "resources"}
            and reference(**ref) == ref, "Invalid project reference.")
    files = data["files"]
    require(type(files) is list and 1 <= len(files) <= 32, "Select one to 32 files.")
    reverse = data["reverses"]
    require(isinstance(reverse, str) and (not reverse or
            (len(files) == 1 and re.fullmatch("[0-9a-f]{64}", reverse))), "Invalid backup link.")
    seen = set()
    total = 0
    for item in files:
        require(type(item) is dict and set(item) == {"path", "base", "result", "text"}
                and all(isinstance(s, str) for s in item.values()), "Invalid file entry.")
        name = relative(item["path"]).lower()
        require(name not in seen, "Duplicate or case-conflicting file names.")
        seen.add(name)
        raw = item["text"].encode()
        total += len(raw)
        text(raw)
        require(total <= TOTAL_LIMIT and re.fullmatch("[0-9a-f]{64}", item["base"])
                and item["result"] == digest(raw) and item["base"] != item["result"],
                "File digest mismatch, repeated content or package too large.")
    return data


def prepare(base, edited, selected, ref):
    base, edited = project_root(base), project_root(edited)
    require(base != edited and base not in edited.parents and edited not in base.parents,
            "Choose independent original and edited project folders.")
    require(1 <= len(selected) <= 32, "Choose one to 32 edited files.")
    changes = []
    for source in selected:
        name = identify(edited, source)
        changes.append(entry(name, read(base / name)[0], read(Path(source))[0]))
    return check(bundle(ref, changes))


def write_new(path, raw):
    directory(path.parent)
    flags = os.O_CREAT | os.O_EXCL | os.O_WRONLY | getattr(os, "O_BINARY", 0)
    with os.fdopen(os.open(path, flags, 0o600), "wb") as stream:
        stream.write(raw)
        stream.flush()
        os.fsync(stream.fileno())


def export(data, output, roots):
    path = local(output)
    require(path.suffix == ".handoff" and all(local(root) not in path.parents for root in roots),
            "Choose a new .handoff file outside the project folders.")
    raw = encode(check(data))
    require(len(raw) <= WIRE_LIMIT, "Package too large.")
    write_new(path, raw)
    require(read(path, WIRE_LIMIT)[0] == raw, "Package verification failed.")
    return digest(raw)


def load(package, expected, project):
    path = local(package)
    require(path.suffix == ".handoff", "Choose a .handoff file.")
    raw = read(path, WIRE_LIMIT)[0]
    require(digest(raw) == expected, "Package differs from the supplied SHA-256. Verify it with the sender.")
    try:
        data = json.loads(raw)
        require(encode(data) == raw, "Unexpected or duplicate package fields.")
    except (ValueError, RecursionError):
        raise Blocked("Invalid or noncanonical package.") from None
    check(data)
    require(project == data["reference"]["project"], "Project alias differs from the sender's alias.")
    return data


def lines(data):
    for line in data.decode().splitlines(keepends=True):
        ending = "CRLF" if line.endswith("\r\n") else "LF" if line.endswith("\n") else "no newline"
        escaped = line.rstrip("\r\n").replace("\\", "\\\\").replace("\t", "\\t")
        yield escaped + "  [" + ending + "]\n"


def diff(name, before, after):
    return "".join(difflib.unified_diff(list(lines(before)), list(lines(after)), "current/" + name, "proposed/" + name))


@dataclass(frozen=True)
class Review:
    root: Path
    path: Path
    package: Path
    expected: str
    project: str
    identity: tuple
    name: str
    difference: str


def review(package, expected, project, root, selected):
    root = project_root(root)
    path = local(selected)
    name = identify(root, path)
    require(root not in local(package).parents, "Keep the package outside this project.")
    data = load(package, expected, project)
    item = next((e for e in data["files"] if e["path"] == name), None)
    require(item, "This exact destination was not selected by the sender.")
    before, identity = read(path)
    text(before)
    require(digest(before) == item["base"], "Conflict. The destination differs from the approved base or is already updated.")
    require(identity[-1] & stat.S_IWUSR, "The destination is read-only.")
    if os.name != "nt":
        require(path.lstat().st_uid == os.geteuid() and not identity[-1] & 0o7000,
                "Select a file you own without special permissions.")
    parent = directory(path.parent)
    return Review(root, path, local(package), expected, project, (parent, identity), name,
                  diff(name, before, item["text"].encode()))


def install(source, destination):
    if os.name == "nt":
        # Windows rename fails when the destination already exists.
        os.rename(source, destination)
    else:
        os.link(source, destination)
        source.unlink()


def apply(reviewed, backup, *, exclusive=False):
    require(exclusive is True, "Confirm exclusive local ownership and stop all other writers first.")
    r = reviewed
    require(review(r.package, r.expected, r.project, r.root, r.path) == r, "Selection changed. Review again.")
    package = load(r.package, r.expected, r.project)
    item = next(e for e in package["files"] if e["path"] == r.name)
    after = item["text"].encode()
    before, identity = read(r.path)
    require(identity == r.identity[1] and digest(before) == item["base"], "Destination changed since review.")
    stage = r.path.parent / LOCK
    stage.mkdir(mode=0o700)  # Exclusive across cooperating instances in this folder.
    new, old = stage / "new", stage / "original"
    try:
        write_new(new, after)
        if os.name != "nt":
            probe = stage / "probe"
            os.link(new, probe)
            probe.unlink()
        reverse = bundle(package["reference"], [entry(r.name, after, before)], r.expected)
        backup_id = export(reverse, backup, [r.root])
        os.chmod(new, stat.S_IMODE(identity[-1]) & 0o777)
        require(read(new)[0] == after and directory(r.path.parent) == r.identity[0], "Staging changed.")
        require(read(r.path) == (before, identity), "Destination changed during review.")
        # Move the reviewed object into our private staging area, then use a
        # no-replace install. Never overwrite an intervening file at the target.
        r.path.rename(old)
        try:
            require(read(old) == (before, identity), "Concurrent edit detected.")
            install(new, r.path)
        except Exception:
            try:
                install(old, r.path)
            except OSError:
                raise Blocked("Concurrent write or unsupported filesystem. Preserve the original in " + str(old)) from None
            raise
        require(read(r.path)[0] == after and read(old) == (before, identity),
                "Concurrent edit. Preserve the original in " + str(old))
        old.unlink()
        return backup_id
    finally:
        new.unlink(missing_ok=True)
        try:
            stage.rmdir()
        except OSError:
            pass  # Never remove another writer's data or a recoverable original.
