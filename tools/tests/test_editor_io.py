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


def limit_output():
    signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
    resource.setrlimit(resource.RLIMIT_FSIZE, (80, 80))


class EditorIOTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.binary = Path(os.environ.get("ATELIER_BIN", ROOT / "target/debug/atelier"))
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

    def test_preview_files_survive_short_writes(self):
        doc = self.call("doc_new", name="preview", width=32, height=32)["doc_id"]
        self.call("doc_frame", doc_id=doc, op="add")
        path = self.root / "preview.png"
        for tool, args, flags in [
            ("doc_look", {"out_path": str(path)}, []),
            ("doc_look", {}, ["--image-out", str(path)]),
            (
                "doc_frame_diff",
                {
                    "frame_a": 0,
                    "frame_b": 1,
                    "render": "overlay",
                    "out_path": str(path),
                },
                [],
            ),
            ("doc_seam_report", {"out_path": str(path)}, []),
        ]:
            with self.subTest(tool=tool, flags=flags):
                cmd = [
                    self.binary,
                    "call",
                    tool,
                    json.dumps(dict(args, doc_id=doc)),
                    *flags,
                ]
                subprocess.run(cmd, env=self.env, capture_output=True, check=True)
                original = path.read_bytes()
                self.assertGreater(len(original), 80)
                result = subprocess.run(
                    cmd, env=self.env, capture_output=True, preexec_fn=limit_output
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(path.read_bytes(), original)
                self.assertEqual(list(self.root.glob(".atelier-export-*")), [])

    def test_preview_keeps_supported_file_formats_and_preserves_an_unsupported_target(
        self,
    ):
        doc = self.call("doc_new", name="formats", width=2, height=2)["doc_id"]
        gif = self.root / "subdir" / "preview.gif"
        png = self.root / "inline.png"
        subprocess.run(
            [
                self.binary,
                "call",
                "doc_look",
                json.dumps({"doc_id": doc, "out_path": str(gif)}),
                "--image-out",
                png,
            ],
            env=self.env,
            capture_output=True,
            check=True,
        )
        self.assertTrue(gif.read_bytes().startswith(b"GIF"))
        self.assertTrue(png.read_bytes().startswith(b"\x89PNG"))
        jpg = self.root / "previous.jpg"
        jpg.write_bytes(b"previous artwork")
        result = subprocess.run(
            [
                self.binary,
                "call",
                "doc_look",
                json.dumps({"doc_id": doc, "out_path": str(jpg)}),
            ],
            env=self.env,
            capture_output=True,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(jpg.read_bytes(), b"previous artwork")

    def test_preview_preserves_links_to_new_and_existing_files(self):
        doc = self.call("doc_new", name="linked", width=4, height=4)["doc_id"]
        target = self.root / "artwork"
        target.mkdir()
        link = self.root / "preview.png"
        link.symlink_to("artwork/linked")
        image = target / "render"
        (target / "linked").symlink_to(image.name)
        for args, flags in [({"out_path": str(link)}, []), ({}, ["--image-out", link])]:
            command = [
                self.binary,
                "call",
                "doc_look",
                json.dumps(dict(args, doc_id=doc)),
                *flags,
            ]
            subprocess.run(command, env=self.env, capture_output=True, check=True)
            original = image.read_bytes()
            self.assertTrue(original.startswith(b"\x89PNG"))
            result = subprocess.run(
                command, env=self.env, capture_output=True, preexec_fn=limit_output
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(image.read_bytes(), original)
            self.assertTrue(link.is_symlink())
            self.assertTrue((target / "linked").is_symlink())

    def test_call_and_apply_distinguish_path_values_from_flags(self):
        example = (ROOT / "docs/examples/spark.json").read_bytes()
        (self.root / "--stdin").write_bytes(example)
        for args, flag in [
            (["apply", "--stdin", "--image-out", "--home"], "--image-out"),
            (["apply", "--stdin", "--image-out", "-h"], "--image-out"),
            (["call", "doc_apply", "--stdin", "--image-out", ""], "--image-out"),
            (["apply", "--file", "--stdin"], "--file"),
        ]:
            with self.subTest(args=args):
                result = subprocess.run(
                    [self.binary, *args],
                    cwd=self.root,
                    env=self.env,
                    input=example,
                    capture_output=True,
                )
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn(flag, result.stderr.decode())
                self.assertFalse((self.root / "store").exists())
                self.assertFalse((self.root / "--home").exists())

        result = subprocess.run(
            [self.binary, "apply", "--file", "./--stdin", "--image-out", "-frames.png"],
            cwd=self.root,
            env=self.env,
            capture_output=True,
            check=True,
        )
        self.assertEqual(json.loads(result.stdout)["applied"], 6)
        self.assertTrue((self.root / "-frames.png").read_bytes().startswith(b"\x89PNG"))

    def test_commands_reject_two_homes_before_touching_either_store(self):
        first, second = self.root / "one", self.root / "two"
        for command in [
            ["call", "doc_new", '{"name":"where","width":2,"height":2}'],
            ["apply", "--stdin"],
            ["replay", "example.recipe"],
            ["library"],
        ]:
            with self.subTest(command=command):
                result = subprocess.run(
                    [self.binary, *command, "--home", first, "--home", second],
                    stdin=subprocess.DEVNULL,
                    env=self.env,
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(result.returncode, 2)
                self.assertIn("--home may only be passed once", result.stderr)
        self.assertFalse(first.exists())
        self.assertFalse(second.exists())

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
