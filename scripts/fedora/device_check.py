"""Read-only Fedora desktop preflight. No prompts, network or profile access."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import subprocess

IMAGE = "/usr/bin/agent-harness-desktop"
RPM = "/usr/bin/rpm"
PACKAGE = "agent-harness-desktop"
LABEL = r"[0-9]{1,6}:[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}-[0-9]{1,5}\.fc45\.x86_64"


def package_identity():
    """One installed image must have the exact name, architecture and RPM file digest."""
    result = subprocess.run(
        [RPM, "-q", "--qf", "%{EPOCHNUM}:%{VERSION}-%{RELEASE}.%{ARCH}\\n"
         "[%{FILENAMES} %{FILEDIGESTS}\\n]", PACKAGE],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=8,
        env={"HOME": "/nonexistent", "PATH": "/usr/bin:/bin", "LC_ALL": "C"},
    )
    if result.returncode != 0:
        return None
    records = result.stdout.decode("ascii").splitlines()
    if not records or not re.fullmatch(LABEL, records[0]):
        raise ValueError()
    entries = [line.split(" ", 1)[1] for line in records[1:] if line.startswith(IMAGE + " ")]
    if len(entries) != 1 or not re.fullmatch("[0-9a-f]{64}", entries[0]):
        raise ValueError()
    return records[0], entries[0]


def digest_image():
    with open(IMAGE, "rb", opener=lambda p, flags: os.open(p, flags | os.O_NOFOLLOW | os.O_NONBLOCK)) as f:
        before = os.fstat(f.fileno())
        if (not stat.S_ISREG(before.st_mode) or before.st_size > 512 * 1024**2
                or not before.st_mode & stat.S_IXUSR or before.st_mode & 0o022):
            raise ValueError()
        digest = hashlib.file_digest(f, "sha256").hexdigest()
        after = os.lstat(IMAGE)
        if any(getattr(before, k) != getattr(after, k)
               for k in ("st_dev", "st_ino", "st_size", "st_ctime_ns", "st_mtime_ns")):
            raise ValueError()
        return digest


def desktop(env):
    if env.get("XDG_SESSION_TYPE") != "wayland":
        return "unconfirmed"
    folder = Path(env.get("XDG_RUNTIME_DIR", ""))
    name = env.get("WAYLAND_DISPLAY", "")
    if not folder.is_absolute() or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,100}", name):
        return "unconfirmed"
    try:
        return "socket present" if stat.S_ISSOCK((folder / name).lstat().st_mode) else "unconfirmed"
    except OSError:
        return "unconfirmed"


def inspect(expected=None):
    try:
        release = platform.freedesktop_os_release()
    except OSError:
        release = {}
    target = release.get("ID") == "fedora" and release.get("VERSION_ID") == "45" and platform.machine() == "x86_64"
    report = {
        "fedora45_x86_64": target,
        "wayland": desktop(os.environ),
        "wsl": "microsoft" in platform.release().lower(),
        "package": "unconfirmed",
        "image": "unconfirmed",
        "reference": "not supplied" if not expected else "unconfirmed",
        "system_tools_missing": [tool for tool in ("git", "bwrap", "curl", "secret-tool", "dnf5")
                                 if not os.access("/usr/bin/" + tool, os.X_OK)],
        "optional_commands_on_path": {tool: bool(shutil.which(tool)) for tool in ("codex", "blender", "godot")},
        "launch": "not tested",
        "signer": "not tested",
    }
    if target:
        try:
            identity = package_identity()
            if identity:
                label, recorded = identity
                actual = digest_image()
                report["package"] = label
                report["image"] = "matches RPM" if recorded == actual else "differs from RPM"
                if expected:
                    report["reference"] = "matches" if actual == expected else "differs"
        except (OSError, ValueError, subprocess.SubprocessError):
            pass
    return report


def ready(report):
    return (report["fedora45_x86_64"] and not report["wsl"] and report["wayland"] == "socket present"
            and not report["system_tools_missing"] and report["image"] == "matches RPM"
            and report["reference"] in ("matches", "not supplied"))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--image-sha256", help="Independent reference hash of the executable inside the RPM")
    opts = cli.parse_args()
    if opts.image_sha256 is not None and not re.fullmatch("[a-f0-9]{64}", opts.image_sha256):
        cli.error("Expected a lower-case SHA-256 digest.")
    result = inspect(opts.image_sha256)
    print(json.dumps(result, indent=2))
    raise SystemExit(0 if ready(result) else 1)
