"""Synthetic package and desktop checks, no host installation."""
from contextlib import ExitStack
import hashlib
from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest
from unittest.mock import patch

api = runpy.run_path(str(Path(__file__).with_name("device_check.py")))
digest = "c" * 64


class Desktop(unittest.TestCase):
    def test_no_release_readiness_from_wsl_or_an_unknown_digest(self):
        with ExitStack() as stack:
            for name, value in (("platform.freedesktop_os_release", {"ID": "fedora", "VERSION_ID": "45"}),
                                ("platform.machine", "x86_64"), ("platform.release", "test"),
                                ("os.access", True), ("shutil.which", "/private/user/bin")):
                stack.enter_context(patch(name, return_value=value))
            state = api["inspect"].__globals__
            stack.enter_context(patch.dict(state, {"package_identity": lambda: ("0:1.0.7-1.fc45.x86_64", digest),
                                                  "desktop": lambda _: "socket present", "digest_image": lambda: digest}))
            result = api["inspect"](digest)
            self.assertTrue(api["ready"](result))
            self.assertNotIn("private", str(result))
            self.assertFalse(api["ready"](api["inspect"]("1" * 64)))
            for field, value in (("wsl", True), ("wayland", "unconfirmed"), ("system_tools_missing", ["git"]),
                                 ("image", "unconfirmed"), ("reference", "differs")):
                self.assertFalse(api["ready"]({**result, field: value}))

    def test_exact_image_required(self):
        label = "1:1.0.0-1.fc45.x86_64"
        row = f"{label}\n{api['IMAGE']} {digest}\n"
        with patch("subprocess.run") as run:
            run.return_value = subprocess.CompletedProcess([], 0, row.encode())
            self.assertEqual(api["package_identity"](), (label, digest))
            for invalid in (row * 2, row.replace("fc45", "fc44"), row.replace(digest, "untrusted text")):
                run.return_value = subprocess.CompletedProcess([], 0, invalid.encode())
                with self.assertRaises(ValueError):
                    api["package_identity"]()

    @unittest.skipUnless(hasattr(__import__("os"), "O_NOFOLLOW"), "POSIX file identity")
    def test_regular_executable_only(self):
        with tempfile.TemporaryDirectory() as temp:
            f = Path(temp) / "test"
            f.write_bytes(b"fixture")
            f.chmod(0o755)
            with patch.dict(api["digest_image"].__globals__, {"IMAGE": str(f)}):
                self.assertEqual(api["digest_image"](), hashlib.sha256(b"fixture").hexdigest())
                f.chmod(0o777)
                with self.assertRaises(ValueError):
                    api["digest_image"]()
                f.unlink()
                f.symlink_to(Path(temp) / "missing")
                with self.assertRaises(OSError):
                    api["digest_image"]()


if __name__ == "__main__":
    unittest.main()
