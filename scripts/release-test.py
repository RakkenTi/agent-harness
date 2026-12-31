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
