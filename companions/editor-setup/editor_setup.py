"""Offline editor setup. The trusted parent supplies the release manifest pin."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import tomllib
import uuid
import zipfile
from dataclasses import dataclass

FONT = "Segoe UI" if os.name == "nt" else "Helvetica" if sys.platform == "darwin" else "Sans"


BUNDLES = {
    "blender": ("blender-live/agent_scene_bridge.zip", "",
                "blender_manifest.toml __init__.py bridge.py timing.py background.py preview.py COPYING"),
    "godot": ("godot-live/agent_scene.zip", "addons/agent_scene/",
              "plugin.cfg plugin.gd scene_report.gd playtest.gd playtest_metrics.gd playtest_options.gd "
              "playtest_output.gd playtest_panel.gd playtest_review.gd playtest_video.gd"),
}
LIMIT = 512 * 1024
HERE = Path(__file__).absolute().parent


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def unique(pairs):
    result = dict(pairs)
    check(len(result) == len(pairs), "Duplicate manifest field.")
    return result


def local(path):
    check(path.is_absolute() and ".." not in path.parts and not path.drive.startswith("\\")
          and all(not p.endswith((" ", ".")) and ":" not in p for p in path.parts[1:]),
          "Choose an absolute, ordinary local path.")
    if os.name == "nt":
        import ctypes
        check(ctypes.windll.kernel32.GetDriveTypeW(path.anchor) == 3, "Choose a fixed local drive.")


def identity(path, directory=True):
    local(path)
    for part in (*reversed(path.parents), path):
        info = part.lstat()
        folder = part != path or directory
        check(not getattr(info, "st_file_attributes", 0) & 0x400 and
              (stat.S_ISDIR(info.st_mode) if folder else
               stat.S_ISREG(info.st_mode) and info.st_nlink == 1),
              "Links, redirects and unexpected file types are unsupported.")
    return (info.st_dev, info.st_ino)


def exists(path):
    try:
        path.lstat()
        return True
    except FileNotFoundError:
        return False


def read(path, limit=LIMIT):
    key = identity(path, False)
    with path.open("rb") as source:
        data = source.read(limit + 1)
    check(0 < len(data) <= limit and identity(path, False) == key,
          f"Empty, oversized or changed file: {path.name}")
    return data


@dataclass(frozen=True)
class Package:
    archive: Path | None
    sha: str
    files: dict
    version: str
    guide: str


@dataclass(frozen=True)
class Release:
    folder: Path
    pin: str

    def manifest(self):
        raw = read(self.folder / "contents.json", 65536)
        check(digest(raw) == self.pin, "Workspace identity changed. Restore the matching release.")
        doc = json.loads(raw, object_pairs_hook=unique)
        check(isinstance(doc, dict) and doc.get("format") == "creative-kit/1"
              and type(doc.get("editors")) is list
              and set(doc["editors"]) <= BUNDLES.keys()
              and len(set(doc["editors"])) == len(doc["editors"])
              and isinstance(doc.get("editorFiles"), dict) and isinstance(doc.get("files"), dict),
              "Unsupported workspace manifest.")
        return doc

    def load(self, editor):
        doc = self.manifest()
        check(editor in doc["editors"], "This release does not contain the selected editor.")
        archive, prefix, names = BUNDLES[editor]
        guide = archive.split("/")[0] + "/README.md"
        path = self.folder / archive
        raw = read(path, 1024 * 1024)
        instructions = read(self.folder / guide)
        check(digest(raw) == doc["files"].get(archive)
              and digest(instructions) == doc["files"].get(guide), "Package or guide changed.")
        expected = doc["editorFiles"].get(archive)
        check(isinstance(expected, dict) and set(expected) == {prefix + n for n in names.split()},
              "Unexpected editor file list. Use a matching launcher.")
        files = {}
        with zipfile.ZipFile(io.BytesIO(raw)) as bundle:
            check(len(bundle.infolist()) == len(expected), "Unexpected archive size.")
            for item in bundle.infolist():
                name = item.filename
                check(name in expected and name == item.orig_filename and name not in files
                      and 0 < item.file_size <= LIMIT and item.compress_type == zipfile.ZIP_STORED
                      and item.flag_bits == 0 and stat.S_ISREG(item.external_attr >> 16),
                      "Unexpected or duplicate archive entry.")
                data = bundle.read(item)
                check(digest(data) == expected[name], f"File digest mismatch: {name}")
                files[name] = data
        files = {name.removeprefix(prefix): data for name, data in files.items()}
        if editor == "blender":
            meta = tomllib.loads(files["blender_manifest.toml"].decode())
            check(meta.get("id") == "agent_scene_bridge", "Wrong Blender extension.")
            version = meta.get("version")
        else:
            config = files["plugin.cfg"].decode()
            match = re.search(r'(?m)^version="([0-9.]+)"\s*$', config)
            check(match and 'name="Agent Scene"' in config and 'script="plugin.gd"' in config,
                  "Wrong Godot plug-in.")
            version = match.group(1)
        check(isinstance(version, str) and re.fullmatch(r"\d+\.\d+\.\d+", version),
              "Unexpected package version.")
        return Package(path, digest(raw), files, version, instructions.decode())


def outside(path, roots):
    check(all(not path.is_relative_to(root) and not root.is_relative_to(path) for root in roots),
          "Choose a separate folder outside the project and release directories.")


def cache_snapshot(folder, allowed):
    """Preserve generated caches in backups only. Never trust or install bytecode."""
    key = identity(folder)
    files = {}
    for item in folder.iterdir():
        match = re.fullmatch(r"([a-z_]+)\.cpython-[0-9]{2,3}(?:\.opt-[12])?\.pyc", item.name)
        check(len(files) < 32 and match and match.group(1) + ".py" in allowed,
              "Unrecognized Blender cache. Inspect the installed files manually.")
        files[item.name] = digest(read(item, 1024 * 1024))
    return key, files


def inspected(folder, packages):
    key = identity(folder)
    allowed = set(packages[0].files)
    uids = {n + ".uid" for n in allowed if n.endswith(".gd")}
    stored = {}
    extra = {}
    for file in folder.iterdir():
        if file.name == "__pycache__" and "blender_manifest.toml" in allowed:
            extra[file.name] = cache_snapshot(file, allowed)
            continue
        check(file.name in allowed | uids, "Unrecognized add-on files. Keep this folder and review it manually.")
        data = read(file, 128 if file.name in uids else LIMIT)
        if file.name in uids:
            check(re.fullmatch(rb"uid://[a-z0-9]+\r?\n?", data), "Unrecognized Godot UID file.")
        stored[file.name] = data
    files = {name: data for name, data in stored.items() if name in allowed}
    extra.update({name: data for name, data in stored.items() if name in uids})
    for package in packages:
        if files == package.files:
            return key, package, extra
    raise ValueError("Unknown or edited add-on. No replacement allowed. Review the existing files manually.")


def project_state(project, packages):
    check(project.name == "project.godot", "Select project.godot in a trusted project.")
    root = project.parent
    key = (identity(root), identity(project, False))
    config = read(project, 2 * 1024 * 1024)
    check(re.search(rb"(?m)^config_version\s*=\s*5\s*$", config), "Choose a Godot 4 project.")
    check(b"addons/agent_scene/plugin.cfg" not in config.lower().replace(b"\\", b"/"),
          "Disable Agent Scene in Project Settings → Plugins, save and close the editor first.")
    addons = root / "addons"
    target = addons / "agent_scene"
    parent = identity(addons) if exists(addons) else None
    current = inspected(target, packages) if exists(target) else None
    return key, digest(config), parent, current


def blender_home():
    if os.name == "nt":
        return Path(os.environ.get("APPDATA") or Path.home() / "AppData/Roaming") / "Blender Foundation/Blender"
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/Blender"
    base = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    return (base if base.is_absolute() else Path.home() / ".config") / "blender"


def blender_state(profile, packages):
    key = identity(profile)
    check(profile.parent == blender_home()
          and re.fullmatch(r"[1-9]\d?\.(?:0|[1-9]\d?)", profile.name),
          "Choose a version folder under " + str(blender_home()) + ", such as 5.3.")
    check(exists(profile / "config"), "Choose a Blender version with an existing config directory.")
    config = identity(profile / "config")
    extensions = profile / "extensions"
    parent = identity(extensions) if exists(extensions) else None
    repository = extensions / "user_default"
    repo = identity(repository) if parent and exists(repository) else None
    target = repository / "agent_scene_bridge"
    current = inspected(target, packages) if repo and exists(target) else None
    return (key, config), parent, repo, current


def compatible(profile, package):
    meta = tomllib.loads(package.files["blender_manifest.toml"].decode())
    check(meta.get("type") == "add-on" and meta.get("id") == "agent_scene_bridge",
          "Expected the reviewed Scene Bridge add-on.")
    def version(key):
        value = meta.get(key)
        check(isinstance(value, str) and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", value),
              "Missing or invalid Blender compatibility metadata.")
        return tuple(map(int, value.split(".")))
    major, minor = map(int, profile.name.split("."))
    check((major, minor, 0) >= version("blender_version_min") and
          ("blender_version_max" not in meta or (major, minor + 1, 0) <= version("blender_version_max")),
          f"This package does not cover all Blender {profile.name} patch versions. Choose a compatible release.")


def apply(releases, project, action, backup_root, restore, confirm, *, editor="godot"):
    """Preview and commit only the explicitly selected add-on. No editor is started."""
    check(editor in BUNDLES, "Unknown editor.")
    blender = editor == "blender"
    inspect_state = blender_state if blender else project_state
    packages = [release.load(editor) for release in releases]
    protected = [HERE] + [release.folder for release in releases]
    outside(project.parent, protected)
    state = inspect_state(project, packages)
    original = state[3]
    addons = project / "extensions/user_default" if blender else project.parent / "addons"
    target = addons / ("agent_scene_bridge" if blender else "agent_scene")
    product = f"Scene Bridge for Blender {project.name}" if blender else "Agent Scene"
    if action == "verify":
        if not original:
            return f"{product} is absent.\n{target}"
        if blender:
            compatible(project, original[1])
        note = "\nGenerated cache present. Only source files verified." if blender and original[2] else ""
        if original[1].files != packages[0].files:
            note += "\nThis reviewed revision differs from the bundled files."
        return (f"{product} v{original[1].version} verified.\n{target}\n"
                f"Matches package SHA-256 {original[1].sha}{note}")
    incoming = packages[0]
    uids = original[2] if original and not blender else {}
    source = None
    if action == "restore":
        outside(restore, protected + [project.parent])
        source = inspected(restore, packages)
        incoming = source[1]
        if blender:
            prefix = f"agent_scene_bridge-{project.name}-v{incoming.version}-"
            check(restore.name.startswith(prefix) and re.fullmatch("[0-9a-f]{32}", restore.name[len(prefix):]),
                  "Select a matching version backup created by this wizard for the chosen Blender version.")
        else:
            check(re.fullmatch("agent_scene-[0-9a-f]{32}", restore.name),
                  "Select a reviewed Agent Scene backup created by this wizard.")
        uids = {} if blender else source[2]
    elif action == "remove":
        check(original, "There is no recognized installation to remove.")
        incoming = None
    else:
        check(action == "install", "Unknown operation.")
        if original:
            check(tuple(map(int, incoming.version.split("."))) >=
                  tuple(map(int, original[1].version.split("."))),
                  "Use Restore backup for a reviewed rollback.")
    if blender and incoming:
        compatible(project, incoming)
    if original and incoming:
        check(incoming.files != original[1].files or (not blender and uids != original[2]),
              "This version and its identifiers are already installed.")
    backup = None
    if original:
        check(backup_root is not None, "Choose a separate backup location for the existing installation.")
        outside(backup_root, protected + [project.parent])
        check(not restore or not backup_root.is_relative_to(restore),
              "Use the parent backup folder, not the version being restored.")
        backup_key = identity(backup_root)
        check(backup_key[0] == identity(addons)[0], "Choose a backup folder on the same drive.")
        prefix = f"agent_scene_bridge-{project.name}-v{original[1].version}" if blender else "agent_scene"
        backup = backup_root / (prefix + "-" + uuid.uuid4().hex)
    operation = "Update" if action == "install" and original else action.title()
    summary = (f"{operation} {product}\n\n{target}\n"
               f"Current: {original[1].version if original else 'absent'}\n"
               f"After: {incoming.version if incoming else 'absent'}\n")
    if original:
        summary += f"Current package SHA-256 {original[1].sha}\n"
        if incoming and incoming.version == original[1].version and incoming.files != original[1].files:
            summary += "The version number is unchanged. The reviewed files differ.\n"
    if backup:
        summary += f"\nMove the existing add-on to\n{backup}\n"
    if source:
        summary += f"\nUse reviewed files and identifiers from\n{restore}\n"
    if incoming:
        details = "Generated caches excluded" if blender else f"{len(uids)} Godot UID files"
        summary += f"\n{len(incoming.files)} package files · {details}\nIncoming package SHA-256 {incoming.sha}\n"
    if blender:
        summary += ("\nConfirm this is the intended version, Scene Bridge is disabled and Blender is closed. "
                    "Only the local user_default repository is supported. Preferences stay unchanged.")
    else:
        summary += ("\nConfirm the editor is closed and this is the intended project. "
                    "No project setting or activation will be changed.")
    if not confirm(summary):
        return None
    check([r.load(editor) for r in releases] == packages and inspect_state(project, packages) == state,
          "Release or project changed. Review again.")
    if source:
        check(inspected(restore, packages) == source, "Backup changed. Review again.")
    if blender and not state[1]:
        addons.parent.mkdir()
        state = (state[0], identity(addons.parent), None, original)
    if not state[2]:
        addons.mkdir()
    parent = identity(addons)
    stage = None
    moved = False
    try:
        if incoming:
            stage = Path(tempfile.mkdtemp(prefix=".agent-scene-stage-", dir=addons))
            for name, data in (incoming.files | uids).items():
                with (stage / name).open("xb") as output:
                    output.write(data)
            check(inspected(stage, packages)[1:] == (incoming, uids), "Staging verification failed.")
        check(inspect_state(project, packages) == (*state[:2], parent, original),
              "The project changed during preparation.")
        if backup:
            check(identity(backup_root) == backup_key and not exists(backup), "Backup path changed.")
            target.rename(backup)
            moved = True
            check(inspected(backup, packages) == original and not exists(target), "Backup verification failed.")
        if stage:
            check(identity(addons) == parent and not exists(target)
                  and inspected(stage, packages)[1:] == (incoming, uids), "Installation path or staged files changed.")
            stage.rename(target)
            stage = None
            check(inspected(target, packages)[1:] == (incoming, uids), "Installed files changed.")
    except Exception as error:
        if moved:
            try:
                check(identity(addons) == parent and not exists(target)
                      and inspected(backup, packages) == original, "Manual recovery required.")
                backup.rename(target)
            except Exception:
                raise ValueError(f"Stop and inspect the project. Original backup location: {backup}") from error
        if stage:
            raise ValueError(f"{error}\nInspect the unused staging folder: {stage}") from error
        raise
    return f"{operation} verified." + (f"\nBackup: {backup}" if backup else "")

GUIDES = {
    "blender": """1. Save work, stop previews and disable Agent Scene Bridge in Preferences if already enabled. Save preferences, then close all Blender windows.
2. Choose Install or update and select the numbered version folder (for example 5.3) under the default Blender settings folder. Check the exact location, add-on version and digest. Confirm only for the default local repository. Verification is read-only.
3. Reopen Blender and enable Agent Scene Bridge manually in Preferences → Add-ons. In the 3D Viewport press N and open Scene Bridge. If needed, refresh local extensions in Blender.

Updates and removal move the known installation to a new backup outside the Blender versions folder on the same drive. Restore backup accepts an exact reviewed revision from the selected trusted package. Keep the backup folder name. Generated Python caches stay in backups and are never installed from them. This tool cannot tell whether Blender is closed or the add-on disabled. It does not read or edit your preferences.

For a custom or portable repository use Show ZIP folder and Blender Preferences → Get Extensions → Install from Disk instead.""",
    "godot": """1. Use a trusted Godot 4.8 project. Save it, disable Agent Scene under Project Settings → Plugins if present, then close Godot.
2. Choose an operation and select project.godot. Review the destination and confirm. Only addons/agent_scene is managed. Updates and removals move recognized files to a new backup outside the project on the same drive.
3. Reopen Godot. Enable Agent Scene manually in Project Settings → Plugins. Open a saved scene and choose Inspect open scene.

Restore backup accepts exact reviewed revisions from the selected trusted package. Keep the backup folder name. For another version, use a matching trusted release. Never overwrite unknown add-on files.""",
}


def window(root, releases, editor=None):
    import tkinter as tk
    from tkinter import filedialog, messagebox, ttk
    from tkinter.scrolledtext import ScrolledText

    root.title("Agent Harness · Editor setup")
    root.geometry("800x670")
    root.minsize(540, 480)
    root.option_add("*Font", (FONT, 10))
    frame = ttk.Frame(root, padding=16)
    frame.pack(fill="both", expand=True)
    frame.columnconfigure(0, weight=1)
    frame.rowconfigure(6, weight=1)
    ttk.Label(frame, text="Editor setup", font=(FONT, 17, "bold")).grid(sticky="w")
    options = ttk.Frame(frame)
    options.grid(row=1, column=0, sticky="ew", pady=8)
    summary = tk.StringVar(value="Choose an editor to verify its bundled add-on.")
    status = ttk.Label(frame, textvariable=summary, justify="left")
    status.grid(row=2, column=0, sticky="ew")
    status.bind("<Configure>", lambda e: status.configure(wraplength=max(200, e.width - 6)))
    actions = ttk.Frame(frame)
    actions.grid(row=3, column=0, sticky="w", pady=(8, 0))
    review = ttk.Frame(frame)
    review.grid(row=4, column=0, sticky="ew", pady=(8, 0))
    changes = ttk.Frame(frame)
    changes.grid(row=5, column=0, sticky="w", pady=8)
    body = ScrolledText(frame, wrap="word", padx=12, pady=12, height=12, relief="solid",
                        borderwidth=1, font=(FONT, 11), spacing3=6, state="disabled")
    body.grid(row=6, column=0, sticky="nsew")

    def show(text):
        body.configure(state="normal")
        body.delete("1.0", "end")
        body.insert("1.0", text)
        body.yview_moveto(0)
        body.configure(state="disabled")

    def update(name, action):
        blender = name == "blender"
        if blender:
            options = {}
            if blender_home().is_dir():
                options["initialdir"] = str(blender_home())
            selected = filedialog.askdirectory(parent=root, title="Choose the Blender version folder (such as 5.3)",
                                               mustexist=True, **options)
        else:
            selected = filedialog.askopenfilename(parent=root, title="Choose a closed Godot project",
                                                  filetypes=[("Godot project", "*.godot")])
        if not selected:
            return
        project = Path(selected)
        packages = [r.load(name) for r in releases]
        previous = (blender_state if blender else project_state)(project, packages)[3]
        restore = backup = None
        if action == "restore":
            folder = filedialog.askdirectory(parent=root, title="Choose a reviewed add-on backup", mustexist=True)
            if not folder:
                return
            restore = Path(folder)
        if previous and action != "verify":
            folder = filedialog.askdirectory(parent=root, title="Choose a separate backup location on the same drive",
                                              mustexist=True)
            if not folder:
                return
            backup = Path(folder)
        confirm = lambda text: messagebox.askyesno("Review add-on change", text, parent=root, default="no")
        result = apply(releases, project, action, backup, restore, confirm, editor=name)
        if result:
            if action == "verify":
                note = "No changes made."
            elif action == "remove":
                note = "Leave the add-on disabled."
            elif blender:
                note = "Reopen Blender and enable Agent Scene Bridge manually in Preferences."
            else:
                note = "Reopen Godot and enable Agent Scene manually."
            show(result + "\n" + note + "\n\n" + GUIDES[name])
            messagebox.showinfo("Editor setup", result + "\n" + note, parent=root)

    def choose(name):
        for row in [actions, review, changes]:
            for child in row.winfo_children():
                child.destroy()
        summary.set("Checking package…")
        show("")
        package = releases[0].load(name)
        summary.set(f"Verified · {package.archive.name} · v{package.version} · {len(package.files)} files\n"
                    f"SHA-256 {package.sha}")
        show(GUIDES[name])

        def folder():
            verified = releases[0].load(name)
            if os.name == "nt":
                os.startfile(str(verified.archive.parent), "open")
            else:
                opener = "/usr/bin/open" if sys.platform == "darwin" else "/usr/bin/xdg-open"
                subprocess.Popen([opener, str(verified.archive.parent)], stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, close_fds=True)

        def button(row, title, callback):
            ttk.Button(row, text=title, command=callback).pack(side="left", padx=(0, 6))

        button(actions, "Setup steps", lambda: show(GUIDES[name]))
        button(actions, "Full guide", lambda: show(package.guide))
        button(actions, "Show ZIP folder", folder)
        ttk.Label(review, text="Review files").pack(side="left", padx=(0, 8))
        source = ttk.Combobox(review, state="readonly", values=sorted(package.files))
        source.pack(side="left", fill="x", expand=True)
        source.bind("<<ComboboxSelected>>", lambda e: show(package.files[source.get()].decode()))
        button(changes, "Install or update…", lambda: update(name, "install"))
        button(changes, "Verify…", lambda: update(name, "verify"))
        button(changes, "Restore backup…", lambda: update(name, "restore"))
        button(changes, "Remove…", lambda: update(name, "remove"))

    allowed = releases[0].manifest()["editors"]
    check(allowed, "This workspace contains no editor packages.")
    for key in allowed:
        ttk.Button(options, text=key.title(), command=lambda n=key: choose(n)).pack(side="left", padx=(0, 8))
    if editor:
        choose(editor)


def main():
    import tkinter as tk
    from tkinter import messagebox
    root = tk.Tk()
    root.withdraw()
    root.report_callback_exception = lambda kind, error, tb: messagebox.showerror(
        "Editor setup could not continue", str(error), parent=root)
    try:
        cli = argparse.ArgumentParser(description=__doc__)
        cli.add_argument("--workspace", required=True, type=Path)
        cli.add_argument("--manifest-sha256", required=True)
        cli.add_argument("--editor", choices=BUNDLES)
        cli.add_argument("--previous-workspace", type=Path)
        cli.add_argument("--previous-manifest-sha256")
        args = cli.parse_args()
        releases = [Release(args.workspace, args.manifest_sha256)]
        check(bool(args.previous_workspace) == bool(args.previous_manifest_sha256),
              "The previous release needs both a directory and its trusted manifest pin.")
        if args.previous_workspace:
            releases.append(Release(args.previous_workspace, args.previous_manifest_sha256))
        window(root, releases, args.editor)
    except (Exception, SystemExit) as error:
        messagebox.showerror("Editor setup unavailable", str(error) if not isinstance(error, SystemExit)
                             else "Use the desktop launcher to open editor setup.", parent=root)
        root.destroy()
        return 1
    root.deiconify()
    root.mainloop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
