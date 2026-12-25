"""Exercise the regression gate against the real editor."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
FINCH = ROOT / "integrations/fixtures/src/finch.adsl"
REFERENCE = ROOT / "tools/visuals/finch.aseprite"


class VisualBench(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.cwd = Path(temp.name)
        self.out = self.cwd / "results"
        self.manifest = self.cwd / "cases.json"

    def bench(self, cases=None, status=0):
        command = [sys.executable, ROOT / "tools/visual_bench.py", "--out", self.out]
        if cases is not None:
            self.manifest.write_text(json.dumps(cases))
            command.extend(["--suite", self.manifest])
        run = subprocess.run(
            command,
            cwd=self.cwd,
            env={**os.environ, "ATELIER_HOME": str(self.cwd / "real-store")},
            capture_output=True,
        )
        self.assertEqual(run.returncode, status, (run.stdout, run.stderr))
        self.assertFalse((self.cwd / "real-store").exists())

    def suite(self, **edits):
        rows = []
        for index, (name, text) in enumerate(edits.items()):
            path = self.cwd / f"case {index}.adsl"
            path.write_text(text)
            rows.append(dict(name=name, reference=str(REFERENCE), candidate=path.name))
        return rows

    def test_default_suite_and_no_overwrites(self):
        self.bench()
        summary = self.out / "report.json"
        data = json.loads(summary.read_bytes())
        self.assertEqual(data["summary"]["match"], 4)
        self.assertEqual(data["summary"]["compared_frames"], 22)
        self.assertEqual(data["summary"]["changed_pixels"], 0)
        self.assertTrue(all(row["comparison"]["equal"] for row in data["cases"]))
        self.bench(status=2)
        self.assertEqual(json.loads(summary.read_bytes()), data)

    def test_pixel_timing_and_clip_changes_are_distinct(self):
        bird = FINCH.read_text()
        cases = self.suite(
            repaint=bird.replace("#317bbb", "#114455"),
            delay=bird.replace("duration_ms=160", "duration_ms=161"),
            direction=bird.replace("pingpong", "reverse"),
            same=bird,
        )
        cases[0]["name"] = "</script><script>broken()</script>"
        self.bench(cases, status=1)
        report = json.loads((self.out / "report.json").read_bytes())
        counts = report["summary"]
        self.assertEqual(
            (counts["match"], counts["changed"], counts["error"]), (1, 3, 0)
        )
        self.assertEqual(counts["timing_changes"], 1)
        changed, delay, direction, _ = report["cases"]
        self.assertGreater(changed["comparison"]["changed_pixels"], 0)
        self.assertTrue((self.out / changed["images_dir"] / "0000-diff.png").is_file())
        self.assertEqual(delay["comparison"]["changed_pixels"], 0)
        self.assertTrue(delay["comparison"]["timing_changed"])
        self.assertEqual(direction["comparison"]["changes"], [])
        self.assertEqual(direction["comparison"]["tag_changes"][0]["name"], "glide")
        page = (self.out / "index.html").read_text()
        self.assertNotIn(cases[0]["name"], page)
        payload = json.loads(page.split("const report=", 1)[1].splitlines()[0])
        self.assertEqual(len(payload["rows"][0]["sample"]["images"]), 3)

    def test_report_preselects_the_changed_occurrence(self):
        cases = self.suite(
            repeated=FINCH.read_text() + "tag 1..2 blink direction=reverse\n"
        )
        self.bench(cases, status=1)
        page = (self.out / "index.html").read_text()
        payload = json.loads(page.split("const report=", 1)[1].splitlines()[0])
        row = payload["rows"][0]
        self.assertEqual(row["tags"], [dict(name="blink", occurrence=1)])
        self.assertIn("clips changed: blink (2)", row["summary"])
        self.assertNotIn("@@COMPARISON@@", page)

    def test_errors_are_reported_without_dropping_later_cases(self):
        cases = self.suite(invalid="bad", original=FINCH.read_text())
        self.bench(cases, status=2)
        report = json.loads((self.out / "report.json").read_bytes())
        self.assertEqual(
            [case["status"] for case in report["cases"]], ["error", "match"]
        )

    def test_empty_or_ambiguous_suites_cannot_pass(self):
        self.bench([], status=2)
        self.bench(self.suite(one=FINCH.read_text()) * 2, status=2)
        self.assertFalse(self.out.exists())
