"""Build and verify native packages with local OS tools. Requires Python 3.11+."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import runpy
import shutil
import stat
import struct
import subprocess
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
APP = "Agent Harness Desktop"
ID = "dev.agentharness.universal"
SOURCE_EXE = "agent-workspace"
EXE = "agent-harness-desktop"
PACKAGE = "agent-harness-desktop"
NOTICES = ("LICENSE", "THIRD-PARTY-NOTICES.txt")
SUFFIX = {"fedora": "fc45.x86_64.rpm", "windows": "x64-setup.exe", "linux": "amd64.deb", "macos": "arm64.app.zip"}
# These are compiled directly into the host, outside the two companion manifests.
EDITOR_PROBES = ("src-tauri/src/plugins/editors/check.py", "src-tauri/src/plugins/editors/check.gd")
WINDOWS_INPUTS = (
    "src/pluginSetupCatalog.json", "src/roblox/team.json", "roblox-art/prepare.py",
    "roblox-studio/AgentHarnessPlaytests.lua", "roblox-studio/editor/scope.luau",
    "roblox-studio/editor/properties.luau", "roblox-studio/editor/explore.luau",
    "roblox-studio/editor/changes.luau", "roblox-studio/editor/animation.luau",
)
DESKTOP = f"""[Desktop Entry]
Type=Application
Name={APP}
Exec=/usr/bin/{EXE}
Icon={ID}
Terminal=false
Categories=Development;
"""


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def run(*args, cwd=None):
    return subprocess.check_output(args, cwd=cwd, text=True).strip()


def digest(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def manifests(version):
    require(re.fullmatch(r"(0|[1-9]\d{0,4})(\.(0|[1-9]\d{0,4})){2}", version, re.ASCII)
            and max(map(int, version.split("."))) <= 65535, "Invalid package version")
    native = ROOT / "src-tauri"
    cargo = tomllib.loads((native / "Cargo.toml").read_text("utf-8"))["package"]
    tauri = json.loads((native / "tauri.conf.json").read_bytes())
    frontend = json.loads((ROOT / "package.json").read_bytes())
    require(cargo["name"] == SOURCE_EXE and tauri["identifier"] == ID and tauri["productName"] == APP,
            "Unexpected package identity")
    require(all(m["version"] == version for m in (cargo, tauri, frontend)), "Version mismatch")


def notices(root=ROOT):
    files = [root / name for name in NOTICES]
    remaining = 10 * 1024 * 1024
    for source in files:
        require(not source.is_symlink() and source.is_file() and 0 < source.stat().st_size <= remaining,
                "Missing, redirected or oversized license text")
        data = source.read_bytes()
        require(b"\0" not in data and len(data) <= remaining and data.decode("utf-8-sig").strip(),
                "Expected nonempty UTF-8 license text")
        remaining -= len(data)
    return files


def copy_notices(dest):
    dest.mkdir(parents=True, exist_ok=True)
    for source in notices():
        output = dest / source.name
        shutil.copyfile(source, output)
        output.chmod(0o644)
        require(digest(source) == digest(output), "License copy changed")


def verify_pair(package):
    sidecar = package.with_name(package.name + ".sha256")
    require(set(package.parent.iterdir()) == {package, sidecar}, "Unexpected or missing release files")
    for path in (package, sidecar):
        require(path.is_file() and not path.is_symlink() and path.stat().st_size, "Invalid output")
    expected = f"{digest(package)}  {package.name}\n"
    require(sidecar.read_text("ascii").lower() == expected.lower()
            and sidecar.read_text("ascii").endswith(f"  {package.name}\n"), "Bad checksum or filename")


def layout(root):
    result = {}
    for file in root.rglob("*"):
        require(not file.is_symlink(), "Redirected package member")
        if not file.is_dir():
            require(file.is_file(), "Non-file package member")
            result[file.relative_to(root).as_posix()] = (stat.S_IMODE(file.stat().st_mode), digest(file))
    return result


def verify_image(path, target):
    with path.open("rb") as binary:
        header = binary.read(64)
        if target == "windows":
            require(header[:2] == b"MZ", "Expected PE executable")
            binary.seek(struct.unpack_from("<I", header, 60)[0])
            require(binary.read(6) == b"PE\0\0\x64\x86", "Expected x64 application")
        elif target in ("linux", "fedora"):
            require(header[:6] == b"\x7fELF\x02\x01" and header[18:20] == b"\x3e\0",
                    "Expected Linux amd64 executable")
        else:
            require(header[:8] == b"\xcf\xfa\xed\xfe\x0c\0\0\x01", "Expected arm64 Mach-O")


def deb(image, package, version, temp):
    root = temp / "payload"
    app = root / "usr/bin" / EXE
    icon = root / f"usr/share/icons/hicolor/256x256/apps/{ID}.png"
    desktop = root / f"usr/share/applications/{ID}.desktop"
    control = root / "DEBIAN/control"
    for file in [app, icon, desktop, control, temp / "debian/control"]:
        file.parent.mkdir(parents=True)
    shutil.copyfile(image, app)
    app.chmod(0o755)
    shutil.copyfile(ROOT / "src-tauri/icons/256x256.png", icon)
    desktop.write_text(DESKTOP, encoding="utf-8")
    run("desktop-file-validate", desktop)
    docs = root / "usr/share/doc" / PACKAGE
    copy_notices(docs)
    shutil.copyfile(docs / "LICENSE", docs / "copyright")
    (docs / "copyright").chmod(0o644)
    (temp / "debian/control").write_text(f"Source: {PACKAGE}\n\nPackage: {PACKAGE}\nArchitecture: any\n")
    deps = run("dpkg-shlibdeps", "-O", app, cwd=temp)
    require(deps.startswith("shlibs:Depends=") and "libwebkit2gtk-4.1-0" in deps, "Incomplete runtime dependencies")
    libraries = deps.removeprefix("shlibs:Depends=")
    # Runtime helpers are invoked by path. dpkg-shlibdeps only sees libraries.
    for name in ("libayatana-appindicator3-1", "git", "bubblewrap", "curl",
                 "libsecret-tools", "hicolor-icon-theme", "python3-tk", "libglib2.0-bin", "xdg-utils"):
        if not any(dep.strip().split()[0] == name for dep in libraries.split(",")):
            libraries += ", " + name
    control.write_text(f"""Package: {PACKAGE}
Version: {version}
Architecture: amd64
Section: devel
Priority: optional
Maintainer: Agent Harness <packaging@example.invalid>
Depends: {libraries}
Recommends: mpg123
Description: Agent Harness desktop workspace
""", encoding="utf-8")
    run("dpkg-deb", "--root-owner-group", "--build", root, package)
    unpacked = temp / "unpacked"
    run("dpkg-deb", "--raw-extract", package, unpacked)
    require(layout(unpacked) == layout(root), "Debian package contents changed")
    for field, value in (("Architecture", "amd64"), ("Package", PACKAGE),
                         ("Version", version), ("Depends", libraries)):
        require(run("dpkg-deb", "--field", package, field) == value, "Incorrect Debian metadata")
    require(digest(unpacked / "usr/bin" / EXE) == digest(image), "Wrong executable in Debian package")
    run("apt-get", "--simulate", "install", package)


def verify_fedora_identity(built, version):
    # This standalone RPM has a new package name and starts at epoch zero.
    require(run("rpm", "-qp", "--qf", "%{NAME} %{VERSION} %{RELEASE} %{ARCH} %{EPOCHNUM}", built)
            == f"{PACKAGE} {version} 1.fc45 x86_64 0", "Unexpected RPM identity or epoch")


def fedora(image, package, version, temp):
    """Build from the same audited payload as the release executable, with no scriptlets."""
    require(run("rpm", "--eval", "%{fedora}") == "45", "Use Fedora 45 to build this RPM")
    sources = temp / "SOURCES"
    sources.mkdir()
    desktop = sources / f"{ID}.desktop"
    desktop.write_text(DESKTOP + f"StartupWMClass={ID}\n", encoding="utf-8")
    run("desktop-file-validate", desktop)
    shutil.copyfile(ROOT / "src-tauri/icons/256x256.png", sources / f"{ID}.png")
    shutil.copyfile(image, sources / EXE)
    copy_notices(sources)
    spec = temp / f"{PACKAGE}.spec"
    spec.write_text(f"""Name: {PACKAGE}
Version: {version}
Release: 1%{{?dist}}
Summary: Local desktop workspace for supervised agents
License: MIT AND GPL-3.0-or-later
ExclusiveArch: x86_64
Source0: {EXE}
Source1: {ID}.desktop
Source2: {ID}.png
Source3: LICENSE
Source4: THIRD-PARTY-NOTICES.txt
Requires: git-core
Requires: /usr/bin/curl
Requires: /usr/bin/secret-tool
Requires: bubblewrap
Requires: hicolor-icon-theme
Requires: python3-tkinter
Requires: /usr/bin/gio
Requires: /usr/bin/xdg-open
Recommends: mpg123
%global debug_package %{{nil}}
%global __strip /usr/bin/true
%global _build_id_links none

%description
Organize local projects and review proposed file changes in a desktop workspace.

%install
install -pDm755 %{{SOURCE0}} %{{buildroot}}%{{_bindir}}/{EXE}
install -pDm644 %{{SOURCE1}} %{{buildroot}}%{{_datadir}}/applications/{ID}.desktop
install -pDm644 %{{SOURCE2}} %{{buildroot}}%{{_datadir}}/icons/hicolor/256x256/apps/{ID}.png

install -pDm644 %{{SOURCE3}} %{{buildroot}}%{{_licensedir}}/{PACKAGE}/LICENSE
install -pDm644 %{{SOURCE4}} %{{buildroot}}%{{_licensedir}}/{PACKAGE}/THIRD-PARTY-NOTICES.txt

%files
%license %{{_licensedir}}/{PACKAGE}/LICENSE
%license %{{_licensedir}}/{PACKAGE}/THIRD-PARTY-NOTICES.txt
%{{_bindir}}/{EXE}
%{{_datadir}}/applications/{ID}.desktop
%{{_datadir}}/icons/hicolor/256x256/apps/{ID}.png
""", encoding="utf-8")
    run("rpmbuild", "-bb", "--define", f"_topdir {temp}", "--define", "_buildhost localhost", spec)
    built, = (temp / "RPMS/x86_64").glob("*.rpm")
    verify_fedora_identity(built, version)
    expected = {f"/usr/bin/{EXE}": image, f"/usr/share/applications/{ID}.desktop": desktop,
                f"/usr/share/icons/hicolor/256x256/apps/{ID}.png": sources / f"{ID}.png"}
    expected.update({f"/usr/share/licenses/{PACKAGE}/{name}": sources / name for name in NOTICES})
    entries = run("rpm", "-qp", "--qf", "[%{FILENAMES} %{FILEDIGESTS} %{FILEMODES:perms}\n]", built)
    require(set(entries.splitlines()) == {
        f"{path} {digest(source)} " + ("-rwxr-xr-x" if source == image else "-rw-r--r--")
        for path, source in expected.items()
    }, "RPM paths, permissions or file digests changed")
    require(not run("rpm", "-qp", "--scripts", built), "Unexpected RPM scriptlet")
    require("libwebkit2gtk-4.1" in run("rpm", "-qp", "--requires", built), "Missing WebKit dependency")
    # The release distributes a manual RPM with its own SHA-256 receipt.
    requires = run("rpm", "-qp", "--requires", built).splitlines()
    require({"python3-tkinter", "/usr/bin/gio", "/usr/bin/xdg-open"} <= set(requires),
            "Missing creative tool runtime dependencies")
    archive = subprocess.check_output(["rpm2cpio", built])
    names = subprocess.check_output(["cpio", "--quiet", "-it"], input=archive).decode().splitlines()
    require(sorted(names) == sorted("." + name for name in expected), "RPM archive inventory changed")
    for path, source in expected.items():
        raw = subprocess.check_output(["cpio", "--quiet", "-i", "--to-stdout", "." + path], input=archive)
        require(raw == source.read_bytes(), "RPM payload mismatch for " + path)
    shutil.copyfile(built, package)


def mac_archive(app, package, version):
    verifier = runpy.run_path(str(Path(__file__).with_name("macos") / "verify.py"))
    with zipfile.ZipFile(package, "x", compression=zipfile.ZIP_DEFLATED) as archive:
        for name in sorted(layout(app)):
            archive.write(app / name, f"{app.name}/{name}")
    verifier["inspect_archive"](package, version, digest(package), package.stat().st_size)


def mac(image, package, version, temp):
    verifier = runpy.run_path(str(Path(__file__).with_name("macos") / "verify.py"))
    app = temp / f"{APP}.app"
    contents = app / "Contents"
    binary = contents / "MacOS" / EXE
    resources = contents / "Resources"
    binary.parent.mkdir(parents=True)
    resources.mkdir()
    copy_notices(resources)
    shutil.copyfile(image, binary)
    binary.chmod(0o755)
    iconset = temp / "AppIcon.iconset"
    iconset.mkdir()
    for size in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            pixels = str(size * scale)
            name = f"icon_{size}x{size}{'@2x' if scale == 2 else ''}.png"
            run("sips", "-z", pixels, pixels, ROOT / "src-tauri/icons/256x256.png", "--out", iconset / name)
    run("iconutil", "-c", "icns", iconset, "-o", resources / "AppIcon.icns")
    metadata = verifier["metadata"](version)
    (contents / "Info.plist").write_bytes(plistlib.dumps(metadata))
    run("codesign", "--force", "--sign", "-", "--timestamp=none", app)
    mac_archive(app, package, version)
    unpacked = temp / "unpacked"
    run("ditto", "-x", "-k", package, unpacked)
    restored = unpacked / app.name
    require(list(unpacked.iterdir()) == [restored] and layout(restored) == layout(app),
            "Application contents or modes changed in transit")
    info = restored / "Contents/Info.plist"
    run("plutil", "-lint", info)
    require(plistlib.loads(info.read_bytes()) == metadata, "Unexpected macOS bundle metadata")
    executable = restored / "Contents/MacOS" / EXE
    require(os.access(executable, os.X_OK) and run("lipo", "-archs", executable) == "arm64",
            "Wrong main executable")
    run("codesign", "--verify", "--strict", restored)


def embedded_inputs(data, target, root=ROOT):
    """Return release log evidence only for exact, readable inputs found in the compiled host."""
    require(target in SUFFIX, "Unknown target")
    paths = EDITOR_PROBES + (WINDOWS_INPUTS if target == "windows" else ())
    hashes = {}
    for name in paths:
        path = root / name
        require(path.is_file() and path.resolve() == path and 0 < path.stat().st_size <= 1024 * 1024,
                f"Missing, redirected or oversized input {name}")
        source = path.read_bytes()
        require(source.decode("utf-8").strip() and b"\0" not in source and source in data,
                f"Missing or changed embedded input {name}")
        if path.suffix == ".py":
            compile(source, name, "exec")  # Syntax only. No editor imports or application launches.
        elif path.suffix == ".json":
            json.loads(source)
        hashes[name] = hashlib.sha256(source).hexdigest()
    return hashes


def verify_interface(js, target):
    require(any(b"Creative tools ready" in content and b"Repair creative tools" in content
                for content in js), "Missing bundled tools or repair UI")
    if target == "windows":
        for operation in ("playtest.export", "saveBlenderPrep", "saveCreativeWiki", "saveCreativeCues",
                          "rojo.inspect", "cloud.status"):
            require(any(operation.encode() in content for content in js), f"Missing Studio UI for {operation}")


def verify_plugins(image, target):
    """Require release images to carry the exact reviewed tool payloads."""
    base = ROOT / ".lab/release-kits"
    pins = json.loads((base / "pins.json").read_bytes())
    require(set(pins) == {"workspace", "tools"}, "Missing release kits")
    data = image.read_bytes()
    embedded = embedded_inputs(data, target)
    for kind in ("Workspace", "Tools"):
        key = pins[kind.lower()]
        require(re.fullmatch(r"[a-f0-9]{64}", key) and key.encode() in data, "Missing manifest pin")
        directory = base / f"{kind}-{key[:16]}"
        manifest = directory / "contents.json"
        require(digest(manifest) == key and manifest.read_bytes() in data, "Embedded manifest differs")
        files = json.loads(manifest.read_bytes())["files"]
        for name, pin in files.items():
            f = directory / name
            require(f.resolve() == f and f.is_relative_to(directory) and digest(f) == pin,
                    "Unverified release input")
            require(f.read_bytes() in data, f"Missing embedded file {name}")
        if kind == "Tools":
            expected = {"windows": {"agent-tools.exe"}, "macos": {"agent-tools"}}.get(target, set())
            require({n for n in files if n.startswith("agent-tools")} == expected, "Wrong helper platform")
    verify_interface([f.read_bytes() for f in (ROOT / "dist/assets").glob("*.js")], target)
    print("Verified embedded inputs", json.dumps({
        "target": target, "imageSha256": hashlib.sha256(data).hexdigest(),
        "manifests": pins, "inputs": embedded,
    }, sort_keys=True))


def package_native(target, version):
    manifests(version)
    notices()
    expected = {"fedora": ("Linux", "x86_64"), "windows": ("Windows", "amd64"), "macos": ("Darwin", "arm64"), "linux": ("Linux", "x86_64")}
    require((platform.system(), platform.machine().lower()) == expected[target], "Wrong build host")
    image = ROOT / "src-tauri/target/release" / (SOURCE_EXE + (".exe" if target == "windows" else ""))
    require(image.is_file() and not image.is_symlink(), "Missing application image")
    verify_image(image, target)
    verify_plugins(image, target)
    output = ROOT / "dist" / target
    require(not output.is_symlink() and not output.parent.is_symlink(), "Unexpected output path")
    output.mkdir(parents=True, exist_ok=True)
    package = output / f"Agent-Harness-{version}-{SUFFIX[target]}"
    if target == "windows":
        # NSIS uses a 32-bit installer stub even when the packaged application is x64.
        with package.open("rb") as setup:
            require(setup.read(2) == b"MZ", "Invalid setup image")
    else:
        require(not any(output.iterdir()), "Use an empty output directory")
        with tempfile.TemporaryDirectory() as scratch:
            {"fedora": fedora, "macos": mac, "linux": deb}[target](image, package, version, Path(scratch))
        package.with_name(package.name + ".sha256").write_text(f"{digest(package)}  {package.name}\n", "ascii")
    verify_pair(package)
    print(f"Verified {package.name}  {digest(package)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("target", choices=SUFFIX)
    parser.add_argument("version")
    opts = parser.parse_args()
    package_native(opts.target, opts.version)
