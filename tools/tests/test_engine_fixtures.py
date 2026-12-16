"""Keep the optional game integrations on the CLI's current atlas contract."""

import base64
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
FIXTURE = ROOT / "integrations/fixtures"


class EngineFixtures(unittest.TestCase):
    def test_shared_pages_and_unity_snapshot_match_a_fresh_pack(self):
        binary = os.environ.get("ATELIER_BIN", ROOT / "target/debug/atelier")
        with tempfile.TemporaryDirectory() as tmp:
            stem = Path(tmp) / "birds"
            subprocess.run(
                [
                    binary,
                    "pack",
                    FIXTURE / "src",
                    "--out",
                    stem,
                    "--max-size",
                    "18",
                    "--trim",
                    "--deduplicate",
                    "--padding",
                    "1",
                    "--extrude",
                    "1",
                ],
                check=True,
                capture_output=True,
            )
            index = json.loads(stem.with_suffix(".json").read_text())
            self.assertEqual(index, json.loads((FIXTURE / "birds.json").read_text()))
            snapshot = json.loads(
                (
                    ROOT
                    / "integrations/unity/Sample/Assets/Resources/birds.atelieratlas"
                ).read_text()
            )
            self.assertEqual(json.loads(snapshot["Index"]), index)
            self.assertEqual(len(index["pages"]), 2)
            self.assertEqual(len(snapshot["Pages"]), 2)
            for page, encoded in zip(index["pages"], snapshot["Pages"]):
                png = (stem.parent / page["file"]).read_bytes()
                self.assertEqual((FIXTURE / page["file"]).read_bytes(), png)
                self.assertEqual(base64.b64decode(encoded, validate=True), png)
