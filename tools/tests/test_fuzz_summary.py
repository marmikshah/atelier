import os
import subprocess
import tempfile
import unittest
from pathlib import Path


class FuzzSummaryTests(unittest.TestCase):
    def test_summary_handles_absent_and_private_artifacts(self):
        script = Path(__file__).resolve().parents[1] / "fuzz-summary.sh"
        with tempfile.TemporaryDirectory() as tmp:

            def report():
                return subprocess.check_output(
                    ["bash", script],
                    cwd=tmp,
                    env=dict(
                        os.environ,
                        TARGET="parse_dsl",
                        GITHUB_SHA="ab1234",
                        GITHUB_RUN_ID="42",
                    ),
                    text=True,
                )

            self.assertIn("No input was captured", report())
            folder = Path(tmp) / "fuzz/artifacts/parse_dsl"
            folder.mkdir(parents=True)
            (folder / "private-name").write_bytes(b"secret")
            summary = report()
            for expected in (
                "ab1234",
                "fuzz-artifacts-parse_dsl",
                "gh run download 42",
                "fuzz run parse_dsl",
            ):
                self.assertIn(expected, summary)
            self.assertNotIn("private-name", summary)
            self.assertNotIn("secret", summary)
