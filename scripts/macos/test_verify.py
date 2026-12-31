"""Non-executable ZIP fixtures. No platform trust, keychain or signing calls."""
import hashlib
import os
from pathlib import Path
import plistlib
import runpy
import stat
import struct
from tempfile import TemporaryDirectory
import unittest
import zipfile

verify = runpy.run_path(str(Path(__file__).with_name("verify.py")))
EXE, INFO, ICON, RESOURCES = (verify[k] for k in ("BINARY", "INFO", "ICON", "RESOURCES"))
VERSION = "1.0.7"


def image(platform=1, kind=2, cpu=0x0100000C, size=40, signature_length=4):
    header = struct.pack("<8I", 0xFEEDFACF, cpu, 0, kind, 2, size, 0, 0)
    build = struct.pack("<6I", 0x32, 24, platform, 0, 0, 0)
    signature = struct.pack("<4I", 0x1D, 16, 72, signature_length)
    return header + build + signature + b"stub"


class MacArchiveTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.package = Path(temp.name) / f"Agent-Harness-{VERSION}-arm64.app.zip"
        self.files = {EXE: image(), INFO: plistlib.dumps(verify["metadata"](VERSION)),
                      ICON: b"icns\0\0\0\x0cicon", RESOURCES: b"fixture",
                      **{name: b"license fixture" for name in verify["NOTICES"]}}

    def make(self, override=None, modes=None):
        with zipfile.ZipFile(self.package, "w") as archive:
            for name, data in (self.files | (override or {})).items():
                item = zipfile.ZipInfo(name)
                item.create_system = 3
                mode = stat.S_IFREG | (0o755 if name == EXE else 0o644)
                item.external_attr = (modes or {}).get(name, mode) << 16
                archive.writestr(item, data, compress_type=zipfile.ZIP_DEFLATED)

    def check(self, path=None, sha=None, size=None):
        data = self.package.read_bytes()
        verify["inspect_archive"](path or self.package, VERSION,
                                  sha or hashlib.sha256(data).hexdigest(), size or len(data))

    def test_inert_structure_is_not_trust(self):
        self.make()
        self.check()
        self.assertEqual(list(self.package.parent.iterdir()), [self.package])
        self.assertRaises(ValueError, self.check, sha="0"*64)
        self.assertRaises(ValueError, self.check, size=123)
        self.assertRaises(ValueError, self.check, self.package.with_name("renamed.zip"))

    @unittest.skipUnless(os.name == "posix", "The release writer takes Unix modes from the filesystem")
    def test_unix_writer_and_validation_agree(self):
        writer = runpy.run_path(str(Path(__file__).resolve().parents[1] / "release-package.py"))
        for name, data in self.files.items():
            member = self.package.parent / name
            member.parent.mkdir(exist_ok=True, parents=True)
            member.write_bytes(data)
            member.chmod(0o755 if name == EXE else 0o644)
        app = self.package.parent / "Agent Harness Desktop.app"
        writer["mac_archive"](app, self.package, VERSION)
        self.check()

    def test_license_members_are_required_and_bounded(self):
        for name in verify["NOTICES"]:
            for invalid in (b"", b" ", b"bad\x00text"):
                self.make({name: invalid})
                self.assertRaises(ValueError, self.check)
            saved = self.files.pop(name)
            self.make()
            self.assertRaises(ValueError, self.check)
            self.files[name] = saved
        self.make({name: b"x" * (5 * 1024 * 1024 + 1) for name in verify["NOTICES"]})
        self.assertRaises(ValueError, self.check)

    def test_metadata_replacement(self):
        for field, value in (("CFBundleIdentifier", "dev.other"), ("CFBundleVersion", "1.0.0"),
                             ("CFBundleShortVersionString", "1.0.0"), ("CFBundleExecutable", "other"),
                             ("DYLD_INSERT_LIBRARIES", "unexpected")):
            with self.subTest(field=field):
                self.make({INFO: plistlib.dumps(verify["metadata"](VERSION) | {field: value})})
                self.assertRaises(ValueError, self.check)

    def test_wrong_platform_file_kind_and_broken_commands(self):
        for binary in (image(platform=2), image(kind=6), image(cpu=0x01000007), image(size=16),
                       image(signature_length=0), image()[:-1], image()[:8]):
            self.make({EXE:binary})
            self.assertRaises(ValueError, self.check)

    def test_links_permissions_and_unexpected_files(self):
        for name, mode in ((EXE, stat.S_IFREG | 0o644), (INFO, stat.S_IFLNK | 0o644),
                           (ICON, stat.S_IFREG | 0o666), (EXE, stat.S_IFREG | 0o4755)):
            self.make(modes={name: mode})
            self.assertRaises(ValueError, self.check)
        self.make({"extra": b"unexpected"})
        self.assertRaises(ValueError, self.check)
        self.files.pop(RESOURCES)
        self.make({"../CodeResources": b"unexpected"})
        self.assertRaises(ValueError, self.check)

    def test_unbounded_or_ambiguous_zip(self):
        self.make({INFO: b"x" * 65537})
        self.assertRaises(ValueError, self.check)
        self.make()
        original = self.package.read_bytes()
        for change in (original + b"trailing", b"prefix" + original,
                       original[:22] + b"\xff"*4 + original[26:]):
            self.package.write_bytes(change)
            self.assertRaises(ValueError, self.check)


if __name__ == "__main__":
    unittest.main()
