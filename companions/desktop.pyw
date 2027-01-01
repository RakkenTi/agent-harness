"""Local tool selector for the verified desktop runtime or isolated Python."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tkinter as tk
from tkinter import messagebox

FONT = "Segoe UI" if os.name == "nt" else "Helvetica" if sys.platform == "darwin" else "Sans"


FROZEN = bool(getattr(sys, "frozen", False))
HERE = Path(sys.executable).resolve().parent if FROZEN else Path(__file__).absolute().parent
RUNTIME = "agent-tools.exe" if os.name == "nt" else "agent-tools"
PLUGINS = {
    "editor": ("Editor setup", "Review the Blender and Godot add-ons.", "editor-setup/editor_setup.py"),
    "changes": ("Change handoff", "Compare and recover selected text changes.", "handoff/handoff_window.py"),
    "voice": ("Voice and sound", "Review an exported cue or check ElevenLabs.", "voice-studio/voice_window.py"),
    "mesh": ("3D prototypes", "Inspect a Meshy proposal or track an approved job.", "meshy-prototypes/mesh_window.py"),
}
INK, MUTED, PANEL, BASE, ACCENT = "#ecedf2", "#aeb6c4", "#25282f", "#17191e", "#a8cafa"


def need(ok):
    if not ok:
        raise ValueError("The matching local package is missing or changed.")


def checked(path, folder=False):
    info = path.lstat()
    need(not (getattr(info, "st_file_attributes", 0) & 0x400) and not stat.S_ISLNK(info.st_mode))
    if folder:
        need(stat.S_ISDIR(info.st_mode))
        return
    # Only our own pinned binary may exceed the ordinary script size limit.
    cap = (48 if FROZEN and path == HERE / RUNTIME else 1) * 1024 * 1024
    need(stat.S_ISREG(info.st_mode) and 0 < info.st_size <= cap and info.st_nlink == 1)
    with path.open("rb") as stream:
        need(os.path.samestat(info, os.fstat(stream.fileno())))
        data = stream.read(cap + 1)
    need(len(data) == info.st_size)
    return data


def verify(root, expected, required):
    need(re.fullmatch("[0-9a-f]{64}", expected) and root.is_absolute() and not root.drive.startswith("\\"))
    for folder in reversed((root, *root.parents)):
        checked(folder, True)
    raw = checked(root / "contents.json")
    need(hashlib.sha256(raw).hexdigest() == expected)
    manifest = json.loads(raw)
    files = manifest["files"]
    need(1 <= len(files) <= 128 and set(required) <= files.keys())
    for name in files:
        need(all(re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9._ -]*", part) for part in name.split("/")))
    if FROZEN and root == HERE:
        need(manifest.get("format") == "desktop-kit/1" and RUNTIME in files)
    if manifest.get("format") == "desktop-kit/1":
        # Imports must see only the reviewed scripts and the optional frozen runtime.
        children = {root: {"contents.json"}}
        for name in files:
            entry = root / name
            children.setdefault(entry.parent, set()).add(entry.name)
            if entry.parent != root:
                need(entry.parent.parent == root)
                children[root].add(entry.parent.name)
        for directory, names in children.items():
            checked(directory, True)
            need({p.name for p in directory.iterdir()} == names)
    for name, digest in files.items():
        dest = root
        for parent in name.split("/")[:-1]:
            dest /= parent
            checked(dest, True)
        need(hashlib.sha256(checked(root / name)).hexdigest() == digest)


def start_tool(key, kit, workspace, folder):
    if FROZEN:
        command = [sys.executable, "--route", key, "--kit", kit, "--workspace", workspace]
        env = {**os.environ, "PYINSTALLER_RESET_ENVIRONMENT": "1"}
    else:
        command = [sys.executable, "-I", "-B", "-S", str(HERE / PLUGINS[key][2])]
        if key == "editor":
            command += ["--workspace", str(folder), "--manifest-sha256", workspace]
        env = None
    return subprocess.Popen(command, cwd=HERE, close_fds=True, env=env,
                            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))


def open_workspace(index):
    if os.name == "nt":
        os.startfile(str(index), "open")
    else:
        opener = "/usr/bin/open" if sys.platform == "darwin" else "/usr/bin/xdg-open"
        subprocess.Popen([opener, index.as_uri()], stdin=subprocess.DEVNULL,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, close_fds=True)


class Desktop:
    def __init__(self, root, kit, workspace):
        self.root = root
        self.kit = kit
        self.workspace = workspace
        self.folder = HERE.parent / ("Workspace-" + workspace[:16])
        self.windows = {}
        self.status = tk.StringVar(value="Opening a tool uses no model credits.")
        root.title("Agent Harness  ·  Local tools")
        root.configure(bg=BASE)
        root.minsize(498, 465)
        root.resizable(True, True)
        self.label("Agent Harness", 10, ACCENT, (21, 2))
        self.label("Local tools", 20, INK, (0, 8), True)
        self.label("Choose a file in each tool. Nothing is imported from chat.", 10, MUTED, (0, 18))
        self.row("studio", "Creative workspace", "Review media, models, sound, scenes and game data.")
        for key, (label, description, _) in PLUGINS.items():
            self.row(key, label, description)
        note = self.label("", 10, MUTED, (14, 17))
        note.configure(textvariable=self.status, wraplength=480)
        root.bind("<Escape>", lambda _: root.destroy())
        root.after(500, self.watch)

    def label(self, text, size, color, pad, bold=False):
        view = tk.Label(self.root, text=text, fg=color, bg=BASE, anchor="w", justify="left",
                        font=(FONT, size, "bold" if bold else "normal"))
        view.pack(fill="x", padx=24, pady=pad)
        return view

    def row(self, key, title, description):
        card = tk.Frame(self.root, bg=PANEL, padx=12, pady=7)
        card.pack(fill="x", padx=24, pady=3)
        launch = tk.Button(card, text="Open", font=(FONT, 10), padx=13, pady=2,
                           fg="#102139" if key=="studio" else ACCENT,
                           bg=ACCENT if key=="studio" else "#363d49",
                           relief="flat", activebackground="#c3dcff", activeforeground="#122034",
                           highlightcolor=ACCENT, highlightbackground=PANEL, highlightthickness=1,
                           cursor="hand2", command=lambda: self.launch(key))
        launch.pack(side="right", padx=(12, 0))
        launch.bind("<Return>", lambda _: launch.invoke())
        for text, color, font in [(title, INK, (FONT, 11, "bold")), (description, MUTED, (FONT, 10))]:
            tk.Label(card, text=text, font=font, bg=PANEL, fg=color, anchor="w").pack(fill="x")

    def watch(self):
        for key, child in list(self.windows.items()):
            code = child.poll()
            if code is not None:
                del self.windows[key]
                self.status.set(PLUGINS[key][0] + (" closed." if not code else " could not start. Check the installed files."))
        self.root.after(500, self.watch)

    def launch(self, key):
        if key in self.windows:
            self.status.set(PLUGINS[key][0] + " is already open. Return to its window.")
            return
        try:
            verify(HERE, self.kit, ["desktop.pyw"] + [item[2] for item in PLUGINS.values()])
            if key in ("studio", "editor"):
                verify(self.folder, self.workspace, ["index.html"])
            if key == "studio":
                open_workspace(self.folder / "index.html")
                self.status.set("Export feedback in Studio, then use + in your chat to review it.")
                return
            self.windows[key] = start_tool(key, self.kit, self.workspace, self.folder)
            self.status.set(PLUGINS[key][0] + " opened.")
        except (OSError, KeyError, TypeError, ValueError):
            messagebox.showerror("Cannot open tool", "Check that the matching tools and workspace folders are beside the app and unchanged.", parent=self.root)


def main():
    parser = argparse.ArgumentParser(allow_abbrev=False)
    parser.add_argument("--kit", required=True)
    parser.add_argument("--workspace", required=True)
    parser.add_argument("--audio", action="store_true")
    options = parser.parse_args()
    root = tk.Tk()
    try:
        if FROZEN:
            need(Path(sys.executable).resolve().name == RUNTIME and hasattr(sys, "_MEIPASS"))
            sys.dont_write_bytecode = True
        else:
            need(sys.flags.isolated and sys.dont_write_bytecode)
        need(re.fullmatch("[0-9a-f]{64}", options.workspace))
        verify(HERE, options.kit, ["desktop.pyw"])
        if options.audio:
            import runpy
            root.withdraw()
            scripts = Path(sys._MEIPASS) if FROZEN else HERE
            bridge = runpy.run_path(str(scripts / PLUGINS["voice"][2]))
            bridge["from_chat"](root, sys.stdin.buffer, sys.stdout.buffer)
            return
        Desktop(root, options.kit, options.workspace)
    except (OSError, KeyError, TypeError, ValueError):
        root.withdraw()
        messagebox.showerror("Agent Harness", "Open desktop tools through the matching launcher. A file may have changed or moved.", parent=root)
        return
    root.mainloop()


if __name__ == "__main__":
    main()
