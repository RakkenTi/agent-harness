"""Fixed routes for the Windows and macOS creative tools. No arbitrary Python entry point."""
import argparse
import json
from pathlib import Path
import re
import runpy
import ssl
import sys
import tkinter

ROUTES = {
    "desktop": "desktop.pyw",
    "editor": "editor-setup/editor_setup.py",
    "voice": "voice-studio/voice_window.py",
    "mesh": "meshy-prototypes/mesh_window.py",
    "changes": "handoff/handoff_window.py",
}
EDITORS = ("blender", "godot")


def check(condition):
    if not condition:
        raise ValueError("Creative tools could not be verified. Check the installation in Settings.")


def main():
    cli = argparse.ArgumentParser(allow_abbrev=False)
    cli.add_argument("--route", choices=(*ROUTES, *EDITORS), required=True)
    cli.add_argument("--kit", required=True)
    cli.add_argument("--workspace", required=True)
    cli.add_argument("--audio", action="store_true")
    cli.add_argument("--self-check", action="store_true")
    opts = cli.parse_args()
    check(all(re.fullmatch("[a-f0-9]{64}", p) for p in (opts.kit, opts.workspace)))
    check(not opts.audio or (opts.route == "desktop" and not opts.self_check))
    sys.dont_write_bytecode = True
    frozen = getattr(sys, "frozen", False)
    if frozen:
        root = Path(sys.executable).resolve().parent
        scripts = Path(sys._MEIPASS)
    else:
        # CI exercises the Linux source distribution with the installed system interpreter.
        check(opts.self_check and sys.flags.isolated)
        root = scripts = Path.cwd().resolve()
    check(root.name == "Tools-" + opts.kit[:16])
    workspace = root.parent / ("Workspace-" + opts.workspace[:16])
    desktop = runpy.run_path(str(scripts / ROUTES["desktop"]))
    desktop["verify"](root, opts.kit, list(ROUTES.values()))
    desktop["verify"](workspace, opts.workspace, ["index.html", "studio/index.html", "wiki/index.html"])
    if opts.self_check:
        check(tkinter.Tcl().call("info", "patchlevel"))
        check(ssl.create_default_context().verify_mode == ssl.CERT_REQUIRED)
        for key in ("voice", "mesh", "changes"):
            check(callable(runpy.run_path(str(scripts / ROUTES[key]))["main"]))
        editor = runpy.run_path(str(scripts / ROUTES["editor"]))
        release = editor["Release"](workspace, opts.workspace)
        for name in EDITORS:
            check(release.load(name).files)
        print(json.dumps({"kit": opts.kit, "workspace": opts.workspace, "routes": 6, "frozen": bool(frozen)}))
        return

    route = "editor" if opts.route in EDITORS else opts.route
    entry = scripts / ROUTES[route]
    args = [str(entry)]
    if route == "editor":
        args.extend(["--workspace", str(workspace), "--manifest-sha256", opts.workspace])
        if opts.route in EDITORS:
            args.extend(["--editor", opts.route])
    elif route == "desktop":
        args.extend(["--kit", opts.kit, "--workspace", opts.workspace])
        if opts.audio:
            args.append("--audio")
    sys.argv = args
    runpy.run_path(str(entry), run_name="__main__")


if __name__ == "__main__":
    main()
