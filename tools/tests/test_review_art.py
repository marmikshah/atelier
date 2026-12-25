import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class Review(unittest.TestCase):
    def test_report_covers_new_removed_changed_and_invalid_sources(self):
        with tempfile.TemporaryDirectory() as directory:
            d = Path(directory)

            def git(*args):
                subprocess.run(
                    [
                        "git",
                        "-c",
                        "user.name=Fixture",
                        "-c",
                        "user.email=test@example.invalid",
                        "-c",
                        "commit.gpgsign=false",
                        *args,
                    ],
                    cwd=d,
                    check=True,
                    capture_output=True,
                )

            git("init", "--quiet")
            bird = (ROOT / "integrations/fixtures/src/finch.adsl").read_text()
            for name in ("bird", "old"):
                (d / (name + ".adsl")).write_text(bird)
            repeated = d / "repeated.adsl"
            repeated.write_text(bird + "tag 1..2 blink direction=reverse\n")
            git("add", ".")
            git("commit", "-m", "first")
            (d / "old.adsl").unlink()
            (d / "bird.adsl").write_text(bird.replace("pingpong", "reverse"))
            repeated.write_text(bird + "tag 1..2 blink direction=forward\n")
            (d / "new art.adsl").write_text(bird)
            (d / "broken.adsl").write_text("bad")
            git("add", "-A")
            git("commit", "-m", "second")
            result = subprocess.run(
                [
                    os.sys.executable,
                    ROOT / "tools/review_art.py",
                    "--binary",
                    os.environ.get("ATELIER_BIN", ROOT / "target/debug/atelier"),
                    "--base",
                    "HEAD^",
                    "--out",
                    "report",
                ],
                cwd=d,
                capture_output=True,
            )
            self.assertEqual(result.returncode, 1, result)
            page = (d / "report/index.html").read_text()
            data = json.loads(page.split("const report=", 1)[1].splitlines()[0])
            rows = {r["name"]: r for r in data["rows"]}
            self.assertEqual(
                rows["bird.adsl"]["tags"], [dict(name="glide", occurrence=0)]
            )
            self.assertEqual(
                rows["repeated.adsl"]["tags"], [dict(name="blink", occurrence=1)]
            )
            self.assertEqual(
                rows["bird.adsl"]["before"]["pages"],
                rows["bird.adsl"]["after"]["pages"],
            )
            self.assertEqual(rows["old.adsl"]["summary"], "Removed")
            self.assertEqual(rows["new art.adsl"]["summary"], "Added")
            self.assertIn("error", rows["broken.adsl"])
