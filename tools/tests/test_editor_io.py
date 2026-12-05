"""Exercise failed output writes and a paused viewer through the installed CLI surface."""

import json
import os
from pathlib import Path
import resource
import signal
import subprocess
import tempfile
import unittest

from tools.showcase import ROOT


class EditorIOTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.binary = ROOT / "target/debug/atelier"
        self.env = {
            **os.environ,
            "ATELIER_HOME": str(self.root / "store"),
            "ATELIER_LOG": "off",
        }

    def call(self, tool, **args):
        return json.loads(
            subprocess.check_output(
                [self.binary, "call", tool, json.dumps(args)], env=self.env
            )
        )

    def test_write_failure_preserves_previous_apng_and_font(self):
        doc = self.call("doc_new", name="atlas", width=2, height=1)["doc_id"]
        self.call(
            "doc_draw", doc_id=doc, layer=0, frame=0, op="fill_cel", color=[10, 20, 30]
        )
        self.call(
            "doc_font",
            doc_id=doc,
            op="set",
            font={
                "family": "Atlas",
                "baseline": 1,
                "ascent": 1,
                "descent": 0,
                "missing_glyph": 0,
                "space_glyph": 1,
                "glyphs": [
                    {
                        "name": "missing",
                        "codepoints": [],
                        "rect": [0, 0, 1, 1],
                        "advance": 1,
                    },
                    {"name": "space", "codepoints": [32], "advance": 1},
                ],
            },
        )

        def limit_output():
            signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
            resource.setrlimit(resource.RLIMIT_FSIZE, (80, 80))

        for name, options in [
            ("atlas.png", {"op": "anim", "format": "apng"}),
            ("atlas.ttf", {"op": "font"}),
        ]:
            with self.subTest(name=name):
                path = self.root / name
                args = {**options, "doc_id": doc, "out_path": str(path)}
                self.call("doc_export", **args)
                original = path.read_bytes()
                self.assertGreater(len(original), 80)
                result = subprocess.run(
                    [self.binary, "call", "doc_export", json.dumps(args)],
                    env=self.env,
                    capture_output=True,
                    preexec_fn=limit_output,
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(path.read_bytes(), original)
                self.assertEqual(list(self.root.glob(".atelier-export-*")), [])

    def test_paused_replay_viewer_allows_library_access(self):
        recipe = ROOT / "showcase/replays/sonnet-5.5-xhigh/beam.recipe"
        with subprocess.Popen(
            [self.binary, "replay", recipe, "--show"],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            env=self.env,
        ) as viewer:
            try:
                self.assertTrue(viewer.stdout.readline())
                subprocess.run(
                    [self.binary, "library"],
                    env=self.env,
                    capture_output=True,
                    check=True,
                    timeout=5,
                )
                self.assertIsNone(viewer.poll())
            finally:
                viewer.stdout.close()
                viewer.wait(timeout=15)
