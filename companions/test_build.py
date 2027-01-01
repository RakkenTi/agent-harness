"""Offline regression checks for the actual staged kits. No editor, player or provider is started."""
from contextlib import closing, redirect_stdout
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import stat
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parent
sys.path[:0] = [str(ROOT), str(ROOT / "editor-setup")]
import build
import editor_setup as setup


def sha(data):
    return hashlib.sha256(data).hexdigest()


class CompanionTests(unittest.TestCase):
    def setUp(self):
        self.box = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.stage = self.box / "Local packages"
        self.pins = build.build(self.stage)
        self.web = self.stage / ("Workspace-" + self.pins["workspace"][:16])
        self.tools = self.stage / ("Tools-" + self.pins["tools"][:16])
        self.release = setup.Release(self.web, self.pins["workspace"])
        self.enterContext(patch("socket.getaddrinfo", side_effect=AssertionError("No network")))
        self.enterContext(patch("socket.socket.connect", side_effect=AssertionError("No network")))

    def script(self, relative):
        return runpy.run_path(str(self.tools / relative))

    def test_reproducible_selection_and_permissions(self):
        self.assertEqual(json.loads((self.stage / "pins.json").read_bytes()), self.pins)
        self.assertEqual(self.pins, build.build(self.box / "second"))
        with self.assertRaises(ValueError):
            build.build(self.stage)
        desktop = self.script("desktop.pyw")
        for root, name, entry in [(self.web, "workspace", "index.html"), (self.tools, "tools", "desktop.pyw")]:
            pin = self.pins[name]
            self.assertEqual(pin, sha((root / "contents.json").read_bytes()))
            desktop["verify"](root, pin, [entry])
            files = json.loads((root / "contents.json").read_bytes())["files"]
            expected = set(files) | {"contents.json"}
            self.assertEqual({p.relative_to(root).as_posix() for p in root.rglob("*") if p.is_file()}, expected)
            for path in expected:
                item = root / path
                self.assertEqual(item.read_bytes(), (self.box / "second" / root.name / path).read_bytes())
                if os.name == "posix":
                    self.assertEqual(stat.S_IMODE(item.stat().st_mode), 0o644)
                    self.assertEqual(stat.S_IMODE(item.parent.stat().st_mode), 0o755)
        self.assertEqual(set(self.release.manifest()["tools"]), {"studio", "voice", "meshy", "wiki"})
        self.assertEqual(set(self.release.manifest()["editors"]), {"blender", "godot"})
        self.assertEqual(len(self.release.load("godot").files), 10)
        self.assertIn(b"GNU GENERAL PUBLIC LICENSE", self.release.load("blender").files["COPYING"])
        self.assertEqual((ROOT / "LICENSE.txt").read_bytes(), (self.web / "LICENSE.txt").read_bytes())

    def test_modified_assets_refused(self):
        desktop = self.script("desktop.pyw")
        (self.tools / "other.py").write_bytes(b"pass\n")
        with self.assertRaises(ValueError):
            desktop["verify"](self.tools, self.pins["tools"], ["desktop.pyw"])
        for editor in ("blender", "godot"):
            self.release.load(editor).archive.write_bytes(b"changed")
            with self.assertRaises(ValueError):
                self.release.load(editor)

    def test_frozen_and_interpreter_routes(self):
        desktop = self.script("desktop.pyw")
        start = desktop["start_tool"]
        verified = desktop["verify"]
        globals_ = start.__globals__
        with patch("subprocess.Popen") as launch:
            start("editor", self.pins["tools"], self.pins["workspace"], self.web)
            args = launch.call_args.args[0]
            self.assertEqual(args[1:4], ["-I", "-B", "-S"])
            self.assertEqual(args[5:], ["--workspace", str(self.web), "--manifest-sha256", self.pins["workspace"]])
            exe = self.tools / desktop["RUNTIME"]
            exe.write_bytes(b"x" * (1024 * 1024 + 1))
            with self.assertRaises(ValueError):
                desktop["checked"](exe)
            manifest = self.tools / "contents.json"
            data = json.loads(manifest.read_bytes())
            data["files"][exe.name] = sha(exe.read_bytes())
            manifest.write_bytes(json.dumps(data).encode())
            pin = sha(manifest.read_bytes())
            with patch.dict(globals_, FROZEN=True):
                verified(self.tools, pin, ["desktop.pyw"])
                for route in desktop["PLUGINS"]:
                    start(route, pin, self.pins["workspace"], self.web)
                    self.assertEqual(launch.call_args.args[0], [
                        sys.executable, "--route", route, "--kit", pin, "--workspace", self.pins["workspace"]])
                    self.assertEqual(launch.call_args.kwargs["env"]["PYINSTALLER_RESET_ENVIRONMENT"], "1")
                exe.write_bytes(b"changed")
                with self.assertRaises(ValueError):
                    verified(self.tools, pin, ["desktop.pyw"])

    def test_portable_profiles_and_workspace_opening(self):
        desktop = self.script("desktop.pyw")
        opener = desktop["open_workspace"]
        index = self.web / "index.html"
        posix = SimpleNamespace(name="posix", environ={})
        with patch.object(Path, "home", return_value=self.box), patch.object(setup, "os", posix):
            for platform, subpath, program in [
                ("darwin", "Library/Application Support/Blender", "/usr/bin/open"),
                ("linux", ".config/blender", "/usr/bin/xdg-open"),
            ]:
                system = SimpleNamespace(platform=platform)
                with patch.object(setup, "sys", system), patch.dict(opener.__globals__, os=posix, sys=system), \
                        patch("subprocess.Popen") as launch:
                    self.assertEqual(setup.blender_home(), self.box / subpath)
                    opener(index)
                    self.assertEqual(launch.call_args.args[0], [program, index.as_uri()])
            posix.environ["XDG_CONFIG_HOME"] = str(self.box / "settings")
            with patch.object(setup, "sys", SimpleNamespace(platform="linux")):
                self.assertEqual(setup.blender_home(), self.box / "settings/blender")

    def test_editor_install_review_remove_and_restore(self):
        profiles = self.box / "profiles"
        profile = profiles / "5.3"
        (profile / "config").mkdir(parents=True)
        project = self.box / "game/project.godot"
        project.parent.mkdir()
        config = b'config_version=5\n'
        project.write_bytes(config)
        self.enterContext(patch.object(setup, "blender_home", return_value=profiles))
        for name, selection, target in [
            ("blender", profile, profile / "extensions/user_default/agent_scene_bridge"),
            ("godot", project, project.parent / "addons/agent_scene"),
        ]:
            backup = self.box / ("backup-" + name)
            backup.mkdir()
            def request(action, restore=None, permit=True):
                return setup.apply([self.release], selection, action, backup, restore,
                                   lambda preview: permit and str(target) in preview, editor=name)
            self.assertIsNone(request("install", permit=False))
            self.assertFalse(target.exists())
            request("install")
            self.assertIn(self.release.load(name).sha, request("verify"))
            request("remove")
            self.assertFalse(target.exists())
            request("restore", next(backup.iterdir()))
            self.assertIn(self.release.load(name).sha, request("verify"))
            (target / "unreviewed").write_bytes(b"stop")
            with self.assertRaises(ValueError):
                request("remove")
            self.assertTrue(target.is_dir())
        self.assertEqual(project.read_bytes(), config)
        self.assertFalse(list((profile / "config").iterdir()))

    def test_editor_chooser_and_cancel(self):
        import tkinter as tk
        from tkinter import filedialog, messagebox, ttk

        if sys.platform.startswith("linux") and not os.environ.get("DISPLAY"):
            self.skipTest("Tk controls require a display. Run under Xvfb on headless Linux.")
        root = tk.Tk()
        root.withdraw()
        self.addCleanup(root.destroy)
        failures = []
        root.report_callback_exception = lambda *entry: failures.append(entry)
        profiles = self.box / "profiles"
        profiles.mkdir()
        self.enterContext(patch.object(setup, "blender_home", return_value=profiles))
        setup.window(root, [self.release])

        def buttons(widget):
            for child in widget.winfo_children():
                if isinstance(child, ttk.Button):
                    yield child.cget("text"), child
                yield from buttons(child)

        def click(name):
            dict(buttons(root))[name].invoke()
            self.assertEqual(failures, [])

        with patch.object(filedialog, "askdirectory", return_value="") as folder, \
                patch.object(filedialog, "askopenfilename", return_value="") as project, \
                patch.object(messagebox, "askyesno") as confirm, patch.object(setup, "apply") as apply:
            click("Blender")
            click("Install or update…")
            self.assertEqual(folder.call_args.kwargs["initialdir"], str(profiles))
            click("Godot")
            click("Install or update…")
            self.assertEqual(project.call_args.kwargs["filetypes"], [("Godot project", "*.godot")])
            apply.assert_not_called()
            confirm.assert_not_called()
        posix = SimpleNamespace(name="posix")
        for platform, opener in [("linux", "/usr/bin/xdg-open"), ("darwin", "/usr/bin/open")]:
            package = self.release.load("godot")
            with patch.object(setup, "os", posix), patch.object(setup, "sys", SimpleNamespace(platform=platform)), \
                    patch.object(setup.Release, "load", return_value=package) as load, patch("subprocess.Popen") as launch:
                click("Show ZIP folder")
                load.assert_called_once_with("godot")
                self.assertEqual(launch.call_args.args[0], [opener, str(package.archive.parent)])

    def test_playback_process_has_one_local_file_and_stops(self):
        ui = self.script("voice-studio/voice_window.py")
        player = ui["Player"]()
        path = self.box / "take.mp3"
        globals_ = player.play.__globals__
        for platform, engine in [("darwin", "/usr/bin/afplay"), ("linux", "/usr/bin/mpg123"),
                                 ("linux", "/usr/bin/ffplay")]:
            with patch.dict(globals_, os=SimpleNamespace(name="posix"), sys=SimpleNamespace(platform=platform)), \
                    patch.object(Path, "is_file", lambda p: p.as_posix() == engine), patch("subprocess.Popen") as popen:
                popen.return_value.poll.return_value = None
                player.play(path)
                args = popen.call_args.args[0]
                self.assertEqual((args[0], args[-1]), (engine, str(path)))
                self.assertFalse(popen.call_args.kwargs.get("shell"))
                player.stop()
                popen.return_value.terminate.assert_called_once_with()
                popen.return_value.wait.assert_called_once()
        with patch.dict(globals_, os=SimpleNamespace(name="nt")), patch.object(player, "command", return_value=0) as mci:
            player.play(path)
            player.stop()
            self.assertEqual(mci.call_count, 3)

    def test_voice_rejects_stale_cost_review_and_changed_balance(self):
        voice = self.script("voice-studio/voice_window.py")["api"]
        path = self.box / "cue.json"
        voice.write(path, dict(format="voice-cue/1", id="1"*32, voice=None, seconds=1.5, text="Door slides shut"))
        cue = voice.read_cue(path)
        account = dict(tier="starter", status="active", character_count=5, character_limit=1000,
                       max_credit_limit_extension=0, allowed_to_extend_character_limit=False)
        def approve(message):
            return message.split("Type ")[1].removesuffix(": ")
        call = Mock(side_effect=[account, dict(account, character_count=6)])
        with self.assertRaisesRegex(voice.Refused, "changed"):
            voice.generate(call, path, cue, 100, approve, report=lambda _: None)
        self.assertEqual([c.args for c in call.call_args_list], [(voice.SUBSCRIPTION,)] * 2)
        call = Mock(return_value=account)
        with patch.object(voice.time, "monotonic", side_effect=[0, 91]), self.assertRaisesRegex(voice.Refused, "expired"):
            voice.generate(call, path, cue, 100, approve, report=lambda _: None)
        call.assert_called_once_with(voice.SUBSCRIPTION)
        self.assertEqual(list(self.box.glob("take-*")), [])

    def test_mesh_requires_fresh_explicit_approval(self):
        api = self.script("meshy-prototypes/mesh_window.py")["api"]
        path = self.box / "proposal.json"
        args = dict(request_id="b3eb40d0-682c-47bc-8917-bbf82ac5f047", prompt="Blue clay vase",
                    ai_model="meshy-t3", topology="triangle", target_polycount=800)
        path.write_text(json.dumps(dict(format="meshy-proposal/1", tool="text_to_3d_preview",
            authorization=False, permittedSpend=0, estimateSource="Unverified local snapshot", estimatedCredits=10,
            planningLimits=dict(batch=10, job=10, reserve=0), items=[dict(args=args, credits=10)])), encoding="utf-8")
        reviewed = api.proposal(path)
        job, caps = reviewed[0][0], reviewed[1]
        with closing(api.ledger(":memory:")) as db, patch.object(api, "fetch") as fetch, redirect_stdout(io.StringIO()):
            for phrase, reason in [("", "approved"), (api.approval(job), "expired")]:
                with self.assertRaisesRegex(api.Stop, reason):
                    api.submit(db, job, caps, "fixture", 10, 10, lambda _: phrase, source=path,
                               reviewed=reviewed, started=(-100, -100))
            fetch.assert_not_called()
            self.assertEqual(db.execute("SELECT COUNT(*) FROM jobs").fetchone()[0], 0)


if __name__ == "__main__":
    unittest.main()
