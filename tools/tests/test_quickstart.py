"""Smoke test the documented workflows against the actual CLI in a fresh store."""

from contextlib import closing
import http.client
import json
import os
from pathlib import Path
import shlex
import subprocess
import tempfile
import unittest
from urllib.parse import urlsplit

from tools.showcase import ROOT


class Quickstart(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.env = {
            **os.environ,
            "ATELIER_HOME": str(self.root / "store"),
            "ATELIER_LOG": "off",
        }
        self.binary = Path(
            os.environ.get("ATELIER_BIN", ROOT / "target/debug/atelier")
        ).resolve()

    def cli(self, *args, ok=True, stdin=None):
        p = subprocess.run(
            [self.binary, *args],
            env=self.env,
            cwd=self.root,
            capture_output=True,
            text=True,
            input=stdin,
            timeout=240,
        )
        self.assertEqual(p.returncode == 0, ok, (args, p.stderr, p.stdout[:500]))
        return p

    def report(self, *args):
        return json.loads(self.cli(*args, "--json").stdout)

    def test_getting_started_commands(self):
        self.env.pop("ATELIER_HOME")
        guide = (ROOT / "docs/getting-started.md").read_text()
        # Exercise the first published command block verbatim, without a shell.
        example = guide.split("```sh\n", 1)[1].split("```", 1)[0]
        for line in example.strip().splitlines():
            command, *args = shlex.split(line)
            self.assertEqual(command, "atelier")
            self.cli(*args)
        self.assertTrue((self.root / ".atelier").is_dir())
        for output in (
            "torch.gif",
            "torch.recipe",
            "first-frame.png",
            "torch.aseprite",
        ):
            self.assertGreater((self.root / output).stat().st_size, 0)

    def test_demos_and_recipes(self):
        demos = ["cat", "torch", "potion", "train"]
        if "voxel" in self.cli("skills").stdout:
            demos.append("sprig")
        else:
            self.cli("demo", "sprig", ok=False)
        for name in demos:
            with self.subTest(name=name):
                args = ["--palette", "blue-fire"] if name == "torch" else []
                doc = self.report("demo", name, *args)
                gif = (self.root / doc["gif"]).read_bytes()
                self.assertTrue(gif.startswith(b"GIF"))
                scale = []
                if name == "sprig":
                    expected = ROOT / "showcase/projects/sprig/rooftop.gif"
                    self.assertEqual(gif, expected.read_bytes())
                    scale = ["--scale", "2"]
                replay = self.report(
                    "replay", doc["recipe"], "--export", "copy-" + doc["gif"], *scale
                )
                self.assertNotEqual(replay["doc_id"], doc["doc_id"])
                self.assertEqual(gif, (self.root / ("copy-" + doc["gif"])).read_bytes())
        self.cli("demo", "cat", ok=False)
        self.cli("preview", "cat", ok=False)
        doctor = self.report("doctor")
        self.assertEqual(doctor["demos"], len(demos))
        self.assertEqual(doctor["documents"], 2 * len(demos))
        self.assertIn(
            "#38263a", (self.root / "torch.recipe").read_text().splitlines()[-1]
        )
        self.assertFalse(self.cli("replay", "cat.recipe").stdout)
        self.assertIn("doc_new", self.cli("replay", "cat.recipe", "--verbose").stdout)

    def test_names_paths_and_exports(self):
        doc = self.report("new", "hero", "--size", "32")
        self.assertEqual(self.report("list")["documents"][0]["name"], "hero")
        self.cli("preview", "hero")
        png = self.root / "preview.png"
        self.assertTrue(png.read_bytes().startswith(b"\x89PNG"))
        png.write_bytes(b"existing art")
        self.cli("preview", ok=False)
        self.assertEqual(png.read_bytes(), b"existing art")
        for ext in ("recipe", "atelierpack", "aseprite", "gif", "apng", "png"):
            self.cli("export", doc["doc_id"][:8], "hero." + ext)
            self.assertGreater((self.root / ("hero." + ext)).stat().st_size, 0)
        self.cli("new", "hero")
        self.cli("export", "hero", "ambiguous.png", ok=False)
        self.cli("preview", "--watch", "--json", ok=False)
        self.cli("new", "empty", "--size", "0", ok=False)

    def test_pass_inspection_and_rollback(self):
        batch = json.loads((ROOT / "docs/examples/spark.json").read_text())
        batch["inspect"] = {
            "frame": 1,
            "compare": 0,
            "palette": True,
            "audit": "spacing",
        }
        result = json.loads(
            self.cli(
                "apply", "--stdin", "--image-out", "sheet.png", stdin=json.dumps(batch)
            ).stdout
        )
        self.assertTrue((self.root / "sheet.png").is_file())
        report = result["inspection"]
        self.assertEqual(report["diff"]["changed"], 6)
        self.assertEqual(report["audit"]["total_drift"], [3, 0])
        self.assertEqual(report["palette"]["distinct_colors_at_least"], 1)
        self.assertEqual(report["grid"]["rows"][2], "..A.....")
        batch["inspect"]["frame"] = 99
        self.cli("apply", "--stdin", stdin=json.dumps(batch), ok=False)
        self.assertEqual(self.report("list")["count"], 1)
        batch.update(
            doc_id=result["doc_id"],
            ops=[{"name": "doc_layer", "arguments": {"op": "add", "name": "discard"}}],
        )
        self.cli("apply", "--stdin", stdin=json.dumps(batch), ok=False)
        self.assertEqual(self.report("list")["documents"][0]["layers"], 1)

    def test_live_preview(self):
        doc = self.report("new", "hero")
        proc = subprocess.Popen(
            [self.binary, "preview", "hero", "--watch"],
            cwd=self.root,
            env=self.env,
            stdout=subprocess.PIPE,
            text=True,
        )
        try:
            url = urlsplit(proc.stdout.readline().strip())
            self.assertEqual(url.hostname, "127.0.0.1")

            def get(path, headers=None, method="GET"):
                with closing(
                    http.client.HTTPConnection(url.hostname, url.port, timeout=10)
                ) as client:
                    client.request(method, path, headers=headers or {})
                    res = client.getresponse()
                    return res.status, res.getheader("ETag"), res.read()

            path = url.path + "state"
            self.assertEqual(get("/state")[0], 404)
            self.assertEqual(get(path, method="POST")[0], 405)
            self.assertEqual(get(path, {"Origin": "https://example.org"})[0], 403)
            self.assertEqual(get(path, {"Host": "example.org"})[0], 403)
            self.assertIn(b"Previous edit", get(url.path)[2])
            status, tag, body = get(path)
            self.assertEqual(status, 200)
            self.assertEqual(json.loads(body)["name"], "hero")
            self.assertEqual(get(path, {"If-None-Match": tag})[0], 304)
            self.cli(
                "call",
                "doc_layer",
                json.dumps({"doc_id": doc["doc_id"], "op": "add", "name": "detail"}),
            )
            status, new_tag, body = get(path, {"If-None-Match": tag})
            self.assertEqual(status, 200)
            self.assertNotEqual(tag, new_tag)
            self.assertEqual(json.loads(body)["layers"][-1]["name"], "detail")
        finally:
            proc.terminate()
            proc.wait(timeout=10)
            proc.stdout.close()
