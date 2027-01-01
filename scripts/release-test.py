"""Exercise package verification with tiny, non-executable fixtures."""
import importlib.util
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import unittest

spec = importlib.util.spec_from_file_location("pack", Path(__file__).with_name("release-package.py"))
pack = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pack)
MacArchiveTests = runpy.run_path(str(Path(__file__).with_name("macos") / "test_verify.py"))["MacArchiveTests"]


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.output = Path(tmp.name)

    def test_versions_must_match(self):
        version = pack.json.loads((pack.ROOT / "package.json").read_bytes())["version"]
        pack.manifests(version)
        for invalid in ("../", "1.0.0-rc2", "65536.0.0", version + "\n", "0.0.0"):
            with self.assertRaises(ValueError):
                pack.manifests(invalid)

    def test_editor_probe_and_studio_inputs_match_the_target(self):
        # Exercise the actual checkout without running Blender, Godot or Studio.
        paths = pack.EDITOR_PROBES + pack.WINDOWS_INPUTS
        sources = {name: (pack.ROOT / name).read_bytes() for name in paths}
        hashes = {name: pack.digest(pack.ROOT / name) for name in paths}
        for target in pack.SUFFIX:
            expected = paths if target == "windows" else pack.EDITOR_PROBES
            image = b"\0".join(sources[name] for name in expected)
            self.assertEqual(pack.embedded_inputs(image, target), {name: hashes[name] for name in expected})
            for name in expected:
                with self.subTest(target=target, missing=name):
                    with self.assertRaisesRegex(ValueError, "Missing or changed embedded input"):
                        pack.embedded_inputs(image.replace(sources[name], b"obsolete"), target)

    def test_studio_controls_are_required_only_in_windows_ui(self):
        creative = b"Creative tools ready | Repair creative tools"
        studio = [b"playtest.export", b"saveBlenderPrep", b"saveCreativeWiki", b"saveCreativeCues",
                  b"rojo.inspect", b"cloud.status"]
        for target in pack.SUFFIX:
            with self.assertRaisesRegex(ValueError, "Missing bundled tools"):
                pack.verify_interface(studio, target)
            if target != "windows":
                pack.verify_interface([creative], target)
        pack.verify_interface([creative, *studio], "windows")
        for missing in studio:
            with self.assertRaisesRegex(ValueError, "Missing Studio UI"):
                pack.verify_interface([creative] + [op for op in studio if op != missing], "windows")

    def test_invalid_probe_source_is_rejected_even_if_embedded(self):
        root = self.output.resolve()
        for path in pack.EDITOR_PROBES:
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_bytes(b"# synthetic\n")
        probe = root / pack.EDITOR_PROBES[0]
        for invalid in (b"", b" ", b"\x00", b"x" * (1024 * 1024 + 1), b"if :"):
            probe.write_bytes(invalid)
            with self.assertRaises((ValueError, SyntaxError)):
                pack.embedded_inputs(invalid + b"# synthetic\n", "linux", root)

    def test_standalone_install_identity_and_license_inputs(self):
        self.assertEqual((pack.ID, pack.APP), ("dev.agentharness.universal", "Agent Harness Desktop"))
        self.assertEqual(pack.PACKAGE, "agent-harness-desktop")
        self.assertEqual(pack.EXE, pack.PACKAGE)
        self.assertIn("Exec=/usr/bin/agent-harness-desktop\n", pack.DESKTOP)
        self.assertIn("Icon=dev.agentharness.universal\n", pack.DESKTOP)
        self.assertEqual(len(pack.notices()), 2)
        for name in pack.NOTICES:
            self.assertRaises(ValueError, pack.notices, self.output)
            (self.output / name).write_text("test license", encoding="utf-8")
        self.assertEqual(len(pack.notices(self.output)), 2)
        for invalid in (b" ", b"bad\x00text", b"x" * (10 * 1024 * 1024)):
            (self.output / "LICENSE").write_bytes(invalid)
            self.assertRaises(ValueError, pack.notices, self.output)

    def test_cross_architecture_swap(self):
        image = self.output / "image"
        for platform, header in {
            "linux": b"\x7fELF\x02\x01" + bytes(12) + b"\x3e\0",
            "windows": b"MZ" + bytes(58) + b"\x40\0\0\0PE\0\0\x64\x86",
            "macos": b"\xcf\xfa\xed\xfe\x0c\0\0\x01",
        }.items():
            image.write_bytes(header)
            pack.verify_image(image, platform)
            equivalent = {"fedora", "linux"} if platform == "linux" else {platform}
            for same in equivalent:
                pack.verify_image(image, same)
            for wrong in set(pack.SUFFIX) - equivalent:
                with self.assertRaises(ValueError):
                    pack.verify_image(image, wrong)

    def test_checksum_contents_name_and_inventory(self):
        app = self.output / "Agent-Harness-1.0.0-x64-setup.exe"
        app.write_bytes(b"fixture")
        checksum = self.output / (app.name + ".sha256")
        with self.assertRaises(ValueError):
            pack.verify_pair(app)
        for hashed in (pack.digest(app), pack.digest(app).upper()):
            checksum.write_text(f"{hashed}  {app.name}\n", "ascii")
            pack.verify_pair(app)
        checksum.write_text(f"{pack.digest(app)}  other.exe\n", "ascii")
        with self.assertRaises(ValueError):
            pack.verify_pair(app)
        checksum.write_text(f"{pack.digest(app)}  {app.name}\n", "ascii")
        app.write_bytes(b"changed")
        with self.assertRaises(ValueError):
            pack.verify_pair(app)
        app.write_bytes(b"fixture")
        (self.output / "unexpected").touch()
        with self.assertRaises(ValueError):
            pack.verify_pair(app)

    def test_changed_bundle_member(self):
        resources = self.output / "Contents/Resources"
        resources.mkdir(parents=True)
        icon = resources / "AppIcon.icns"
        icon.write_bytes(b"icon")
        saved = pack.layout(self.output)
        self.assertEqual(list(saved), ["Contents/Resources/AppIcon.icns"])
        icon.write_bytes(b"changed")
        self.assertNotEqual(pack.layout(self.output), saved)


if __name__ == "__main__":
    unittest.main(verbosity=2)
