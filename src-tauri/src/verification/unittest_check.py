"""Report actual unittest outcomes separately from project output."""
import contextlib
import io
import json
import os
import sys
import unittest


class Results(unittest.TextTestResult):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.passed = 0

    def addSuccess(self, test):
        self.passed += 1
        super().addSuccess(test)


def main():
    sys.path.insert(0, os.getcwd())
    diagnostics = io.StringIO()
    with open(os.devnull, "w") as sink, contextlib.redirect_stdout(sink), contextlib.redirect_stderr(sink):
        suite = unittest.defaultTestLoader.discover("tests")
        result = unittest.TextTestRunner(
            stream=diagnostics, resultclass=Results, verbosity=1
        ).run(suite)
    if not result.wasSuccessful():
        sys.stderr.write(diagnostics.getvalue()[-6000:])
        return 1
    print(json.dumps(dict(
        passed=result.passed, skipped=len(result.skipped),
        expectedFailures=len(result.expectedFailures), discovered=result.testsRun
    )))
    return 0


if __name__ == "__main__":
    sys.exit(main())
