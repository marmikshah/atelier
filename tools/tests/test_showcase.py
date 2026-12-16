"""Regression proofs for the portable verifier and its artifact contract."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from tools import showcase

BINARY = Path(os.environ.get("ATELIER_BIN", showcase.ROOT / "target/debug/atelier"))


class ShowcaseTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="atelier-tool-tests-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.matrix = self.root / 'art with spaces and "quotes"'
        shutil.copytree(Path(__file__).parent / "fixtures/showcase", self.matrix)

    def test_visual_report(self):
        path = next(self.matrix.glob("replays/*/*.recipe"))
        gif = next(self.matrix.glob("gifs/*/*.gif"))
        recipe, original = path.read_text(), gif.read_bytes()
        self.assertEqual(self.verify("--report-dir", "match").returncode, 0)
        self.assertFalse((self.root / "match").exists())
        # Overpaint one source pixel before the second frame copies it.
        lines = recipe.splitlines()
        pixel = json.loads(lines[1])
        pixel["arguments"].update(x1=0, y1=0, color=[255, 0, 0])
        lines.insert(2, json.dumps(pixel))
        for kind, edit, frame in [
            ("encoding only", recipe, None),
            ("timing", recipe.replace("140", "200"), 1),
            (
                "pixels",
                "\n".join(lines) + "\n",
                0,
            ),
            ("replay failed", "bad recipe", None),
        ]:
            with self.subTest(kind=kind):
                path.write_text(edit)
                gif.write_bytes(
                    original[:-1] + b"\x21\xfe\x02hi\x00;"
                    if kind == "encoding only"
                    else original
                )
                out = self.root / kind
                with patch.dict(
                    os.environ, GITHUB_STEP_SUMMARY=str(self.root / "summary")
                ):
                    result = self.verify("--report-dir", str(out))
                self.assertNotEqual(result.returncode, 0)
                report = json.loads((out / "report.json").read_text())
                self.assertEqual(
                    (report["kind"], report["first_difference"]), (kind, frame)
                )
                self.assertEqual((report["model"], report["task"]), ("fixture", "tiny"))
                self.assertIn(kind, (self.root / "summary").read_text())
                if kind != "replay failed":
                    self.assertEqual(
                        (out / "expected.gif").read_bytes(), gif.read_bytes()
                    )
                    self.assertTrue((out / "actual.gif").exists())
                if frame is not None:
                    self.assertTrue((out / f"{frame:04}-diff.png").exists())

    def test_reporting_failure_keeps_the_original_error(self):
        next(self.matrix.glob("gifs/*/*.gif")).write_bytes(b"changed")
        result = self.verify("--report-dir", str(self.matrix))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Could not write report", result.stderr)
        self.assertIn("replayed GIF differs", result.stderr)

    def verify(self, *options):
        return subprocess.run(
            [
                "python3",
                str(showcase.ROOT / "tools/showcase.py"),
                "verify",
                "--showcase",
                str(self.matrix),
                "--binary",
                str(BINARY),
                *options,
            ],
            cwd=self.root,
            capture_output=True,
            text=True,
        )

    def test_verifies_baseline_artwork_with_quoted_paths_from_another_directory(self):
        result = self.verify()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("all 1 replays match", result.stdout)

    def test_validate_checks_task_briefs_without_an_editor(self):
        command = [
            sys.executable,
            str(showcase.ROOT / "tools/showcase.py"),
            "validate",
            "--showcase",
            str(self.matrix),
        ]
        env = {**os.environ, "ATELIER_BIN": str(self.root / "missing-editor")}
        result = subprocess.run(
            command, cwd=self.root, env=env, capture_output=True, text=True
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        (self.matrix / "tasks/tiny.txt").unlink()
        result = subprocess.run(
            command, cwd=self.root, env=env, capture_output=True, text=True
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("tiny.txt", result.stderr)

    def test_providers_must_be_known_and_consistent_across_tasks(self):
        manifest = self.matrix / "runs.json"
        data = json.loads(manifest.read_text())
        run = data["runs"][0]
        data["tasks"].append("another")
        other = {**run, "task": "another"}
        for key in ["gif", "replay"]:
            other[key] = run[key].replace("/tiny.", "/another.")
            shutil.copyfile(self.matrix / run[key], self.matrix / other[key])
        shutil.copyfile(
            self.matrix / "tasks/tiny.txt", self.matrix / "tasks/another.txt"
        )
        data["runs"].append(other)
        for vendor, error in [
            ("unknown", "unknown provider"),
            ("Google", "inconsistent provider"),
        ]:
            with self.subTest(vendor=vendor):
                other["vendor"] = vendor
                manifest.write_text(json.dumps(data))
                with self.assertRaisesRegex(ValueError, error):
                    showcase.showcase_matrix(self.matrix)

    def test_saffron_line_pass_and_portable_archive_reproduce_the_artwork(self):
        binary = BINARY
        project = showcase.ROOT / "showcase/projects/the-saffron-line"
        home = self.root / "pass-store"
        sheet = self.root / "sheet.png"
        report = json.loads(
            subprocess.check_output(
                [
                    binary,
                    "apply",
                    project / "the-saffron-line.json",
                    "--home",
                    home,
                    "--image-out",
                    sheet,
                ]
            )
        )
        self.assertEqual(
            showcase.digest(sheet), showcase.digest(project / "contact-sheet.png")
        )

        archive_home = self.root / "archive-store"
        restored = json.loads(
            subprocess.check_output(
                [
                    binary,
                    "library",
                    "unpack",
                    project / "the-saffron-line.atelierpack",
                    "--home",
                    archive_home,
                ]
            )
        )
        for store, doc in [
            (home, report["doc_id"]),
            (archive_home, restored["doc_id"]),
        ]:
            with self.subTest(store=store):
                gif = store / "scene.gif"
                showcase.atelier_call(
                    binary,
                    store,
                    "doc_export",
                    {
                        "doc_id": doc,
                        "op": "anim",
                        "format": "gif",
                        "scale": 4,
                        "out_path": str(gif),
                    },
                )
                self.assertEqual(
                    showcase.digest(gif),
                    showcase.digest(project / "the-saffron-line.gif"),
                )

    def test_replay_exports_the_new_document_in_a_populated_store(self):
        binary = BINARY
        home = self.root / "populated store"
        other = showcase.atelier_call(
            binary, home, "doc_new", {"name": "other", "width": 12, "height": 12}
        )
        gif = self.root / "new art.gif"
        showcase.replay_gif(
            binary,
            self.matrix / "replays/fixture/tiny.recipe",
            home,
            gif,
            self.root / "replay.log",
        )
        self.assertEqual(
            gif.read_bytes(), (self.matrix / "gifs/fixture/tiny.gif").read_bytes()
        )
        documents = showcase.atelier_call(binary, home, "list_docs", {})["documents"]
        self.assertEqual(len(documents), 2)
        self.assertIn(other["doc_id"], [doc["doc_id"] for doc in documents])

    def test_replay_export_rejects_invalid_flags_and_preserves_output_on_step_failure(
        self,
    ):
        binary = BINARY
        recipe = self.matrix / "replays/fixture/tiny.recipe"
        home = self.root / "store"
        gif = self.root / "old.gif"
        gif.write_bytes(b"previous animation")
        command = [str(binary), "replay", str(recipe), "--home", str(home)]
        for options in [
            ["--export"],
            ["--export", "sprite.json"],
            ["--show", "--export", str(gif)],
            ["--export", str(gif), "--export", str(gif)],
        ]:
            result = subprocess.run(command + options, capture_output=True, text=True)
            self.assertEqual(result.returncode, 2, result.stderr)
        self.assertFalse(home.exists())
        steps = [json.loads(line) for line in recipe.read_text().splitlines()]
        steps[1]["arguments"]["op"] = "invalid"
        recipe.write_text("".join(json.dumps(step) + "\n" for step in steps))
        result = subprocess.run(
            command + ["--export", str(gif)], capture_output=True, text=True
        )
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(gif.read_bytes(), b"previous animation")
        self.assertEqual(
            showcase.atelier_call(binary, home, "list_docs", {})["count"], 0
        )

    def test_artwork_mismatch_fails_without_replacing_the_recorded_artifact(self):
        gif = self.matrix / "gifs/fixture/tiny.gif"
        changed = gif.read_bytes() + b"changed"
        gif.write_bytes(changed)
        result = self.verify()
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("replayed GIF differs", result.stderr)
        self.assertEqual(gif.read_bytes(), changed)

    def test_path_traversal_and_missing_artifact_pairs_are_rejected(self):
        manifest = self.matrix / "runs.json"
        original = manifest.read_text()
        data = json.loads(original)
        data["models"] = ["../outside"]
        manifest.write_text(json.dumps(data))
        with self.assertRaisesRegex(ValueError, "valid identifiers"):
            showcase.showcase_matrix(self.matrix)
        manifest.write_text(original)
        (self.matrix / "replays/fixture/tiny.recipe").unlink()
        with self.assertRaisesRegex(ValueError, "replays differs"):
            showcase.showcase_matrix(self.matrix)

    def test_wrapper_logs_apply_as_one_call_and_enforces_the_store(self):
        wrapper = self.root / "wrapper.py"
        wrapper.write_text(showcase.WRAPPER)
        store = self.root / "isolated"
        log = self.root / "calls.jsonl"
        batch = self.root / "pass.json"
        batch.write_text(
            json.dumps(
                {
                    "ops": [
                        {
                            "name": "doc_new",
                            "arguments": {"name": "sprite", "width": 4, "height": 4},
                        }
                    ]
                }
            )
        )
        env = {
            **os.environ,
            "ATELIER_BENCHMARK_HOME": str(store),
            "ATELIER_BENCHMARK_LOG": str(log),
            "ATELIER_BENCHMARK_BINARY": str(BINARY),
        }
        command = [sys.executable, str(wrapper), "apply", str(batch)]
        result = subprocess.run(
            command, env=env, cwd=self.root, capture_output=True, text=True, check=True
        )
        identity = json.loads(result.stdout)["doc_id"]
        self.assertTrue((store / "documents" / identity / "doc.recipe").is_file())
        self.assertNotEqual(
            subprocess.run(
                [*command, "--home", str(self.root)], env=env, capture_output=True
            ).returncode,
            0,
        )
        self.assertEqual(
            [json.loads(line)["tool"] for line in log.read_text().splitlines()],
            ["doc_apply"],
        )

    def draw(self, wrapper, environment):
        """Draw the fixture recipe through the benchmark wrapper, as an agent would."""
        identity = None
        # The calls recorded in fixtures/showcase/replays/fixture/tiny.recipe.
        steps = [
            ("doc_new", {"name": "Tiny fixture", "width": 4, "height": 3}),
            (
                "doc_draw",
                {
                    "op": "rect",
                    "layer": 0,
                    "frame": 0,
                    "color": [100, 180, 50],
                    "fill": True,
                    "x0": 0,
                    "x1": 1,
                    "y0": 0,
                    "y1": 1,
                },
            ),
            ("doc_frame", {"op": "add", "copy_from": 0, "duration_ms": 140}),
            ("doc_fx", {"op": "shift", "layer": 0, "frame": 1, "dx": 1, "dy": 1}),
        ]
        for tool, params in steps:
            if tool != "doc_new":
                params["doc_id"] = identity
            result = subprocess.run(
                [
                    sys.executable,
                    str(wrapper),
                    "call",
                    tool,
                    json.dumps(params),
                ],
                env=environment,
                check=True,
                capture_output=True,
                text=True,
            )
            identity = json.loads(result.stdout)["doc_id"]
        return identity

    def test_claude_collector_reads_results_usage_and_models_from_the_stream(self):
        output = self.root / "collected"
        output.mkdir()
        wrapper = output / "atelier"
        wrapper.write_text(showcase.WRAPPER)
        schema = output / "schema.json"
        schema.write_text(json.dumps(showcase.SCHEMA))
        args = SimpleNamespace(
            output=output,
            client="claude",
            model="fixture-model",
            effort="xhigh",
            label="fixture",
            resume=True,
        )
        binary = BINARY
        actual_run = subprocess.run
        sessions = []

        def turn(identifier, model, tokens):
            usage = {"input_tokens": 1, "cache_read_input_tokens": tokens}
            message = {"id": identifier, "model": model, "usage": usage}
            return {"type": "assistant", "message": message}

        def claude_session(killed, model="fixture-model"):
            def run(command, **kwargs):
                if command[0] != "claude":
                    return actual_run(command, **kwargs)
                sessions.append(command)
                events = [
                    {"type": "system", "subtype": "init", "session_id": "fixture"}
                ]
                if killed:
                    # A killed invocation leaves its turns but no result or usage summary.
                    events.append(turn("first", model, 1000))
                    kwargs["stdout"].write(
                        "".join(json.dumps(e) + "\n" for e in events)
                    )
                    return subprocess.CompletedProcess(command, 137)
                identity = self.draw(wrapper, kwargs["env"])
                events.append(turn("second", model, 500))
                reported = {
                    "inputTokens": 1,
                    "cacheReadInputTokens": 500,
                    "outputTokens": 7,
                }
                events.append(
                    {
                        "type": "result",
                        "is_error": False,
                        "structured_output": {"doc_id": identity, "summary": "Tiny"},
                        "modelUsage": {model: reported},
                    }
                )
                kwargs["stdout"].write("".join(json.dumps(e) + "\n" for e in events))
                return subprocess.CompletedProcess(command, 0)

            return patch.object(showcase.subprocess, "run", side_effect=run)

        with claude_session(killed=True):
            with self.assertRaisesRegex(RuntimeError, "claude exited 137"):
                showcase.run_task("alien", args, {}, binary, wrapper, schema)
        with claude_session(killed=False):
            result = showcase.run_task("alien", args, {}, binary, wrapper, schema)
        self.assertNotIn("--resume", sessions[0])
        self.assertEqual(sessions[1][-2:], ["--resume", "fixture"])
        self.assertEqual(result["vendor"], "Anthropic")
        self.assertEqual(result["tool_calls"], 4)
        self.assertEqual(result["settings"], [{"model": args.model, "effort": "xhigh"}])
        # The killed turn's input comes from its message; its output was never reported.
        self.assertEqual(result["usage"]["cached_input_tokens"], 1500)
        self.assertEqual(result["tokens"], 1502 + 7)
        self.assertFalse(result["usage"]["complete"])

        args.output = self.root / "fallback"
        args.output.mkdir()
        with claude_session(killed=False, model="another-model"):
            with self.assertRaisesRegex(
                RuntimeError, "did not confirm the requested model"
            ):
                showcase.run_task("alien", args, {}, binary, wrapper, schema)

    def test_agy_collector_reads_results_usage_and_models_from_the_stream(self):
        output = self.root / "collected-agy"
        output.mkdir()
        wrapper = output / "atelier"
        wrapper.write_text(showcase.WRAPPER)
        schema = output / "schema.json"
        schema.write_text(json.dumps(showcase.SCHEMA))
        args = SimpleNamespace(
            output=output,
            client="agy",
            model="gemini-4-neon-xhigh",
            effort="xhigh",
            label="gemini-4-neon-xhigh",
            resume=True,
        )
        binary = BINARY
        actual_run = subprocess.run
        sessions = []

        def agy_session(killed, model="gemini-4-neon-xhigh"):
            def run(command, **kwargs):
                if command[0] != "agy":
                    return actual_run(command, **kwargs)
                sessions.append(command)
                events = [
                    {
                        "event": "init",
                        "conversation_id": "fixture-conv",
                        "init": {"model": model},
                    }
                ]
                if killed:
                    kwargs["stdout"].write(
                        "".join(json.dumps(e) + "\n" for e in events)
                    )
                    return subprocess.CompletedProcess(command, 137)
                identity = self.draw(wrapper, kwargs["env"])
                events.append(
                    {
                        "event": "result",
                        "result": {
                            "conversation_id": "fixture-conv",
                            "status": "SUCCESS",
                            "structured_output": {
                                "doc_id": identity,
                                "summary": "Tiny",
                            },
                            "usage": {
                                "input_tokens": 100,
                                "cache_read_tokens": 900,
                                "output_tokens": 50,
                                "thinking_tokens": 30,
                                "total_tokens": 150,
                            },
                        },
                    }
                )
                kwargs["stdout"].write("".join(json.dumps(e) + "\n" for e in events))
                return subprocess.CompletedProcess(command, 0)

            return patch.object(showcase.subprocess, "run", side_effect=run)

        with agy_session(killed=True):
            with self.assertRaisesRegex(RuntimeError, "agy exited 137"):
                showcase.run_task("alien", args, {}, binary, wrapper, schema)
        with agy_session(killed=False):
            result = showcase.run_task("alien", args, {}, binary, wrapper, schema)
        self.assertNotIn("--resume", sessions[0])
        resume_index = sessions[1].index("--resume")
        self.assertEqual(sessions[1][resume_index + 1], "fixture-conv")
        self.assertEqual(result["vendor"], "Google")
        self.assertEqual(result["tool_calls"], 4)
        self.assertEqual(result["settings"], [{"model": args.model, "effort": "xhigh"}])
        self.assertEqual(result["usage"]["input_tokens"], 1000)
        self.assertEqual(result["usage"]["cached_input_tokens"], 900)
        self.assertEqual(result["usage"]["output_tokens"], 50)
        self.assertEqual(result["usage"]["reasoning_output_tokens"], 30)
        self.assertEqual(result["tokens"], 1050)
        self.assertTrue(result["usage"]["complete"])

        args.output = self.root / "fallback-agy"
        args.output.mkdir()
        with agy_session(killed=False, model="another-model"):
            with self.assertRaisesRegex(
                RuntimeError, "did not confirm the requested model"
            ):
                showcase.run_task("alien", args, {}, binary, wrapper, schema)

    def test_collector_exports_replays_and_checks_resume_provenance(self):
        output = self.root / "collected"
        output.mkdir()
        wrapper = output / "atelier"
        wrapper.write_text(showcase.WRAPPER)
        schema = output / "schema.json"
        schema.write_text(json.dumps(showcase.SCHEMA))
        args = SimpleNamespace(
            output=output,
            client="codex",
            model="fixture-model",
            effort="high",
            label="fixture",
            resume=False,
        )
        manifest = {"source": "offline workflow test"}
        actual_run = subprocess.run

        def codex_session(command, **kwargs):
            if command[0] != "codex":
                return actual_run(command, **kwargs)
            identity = self.draw(wrapper, kwargs["env"])
            result_path = Path(command[command.index("--output-last-message") + 1])
            result_path.write_text(
                json.dumps({"doc_id": identity, "summary": "Tiny animation"})
            )
            kwargs["stdout"].write(
                json.dumps({"type": "thread.started", "thread_id": "fixture"}) + "\n"
            )
            return subprocess.CompletedProcess(command, 0)

        with (
            patch.object(showcase.subprocess, "run", side_effect=codex_session),
            patch.object(
                showcase,
                "session_usage",
                return_value=(None, [{"model": args.model, "effort": args.effort}]),
            ),
        ):
            result = showcase.run_task(
                "alien",
                args,
                manifest,
                BINARY,
                wrapper,
                schema,
            )
        self.assertEqual(result["tool_calls"], 4)
        self.assertEqual(result["provenance"], manifest)
        args.resume = True
        self.assertEqual(
            showcase.run_task(
                "alien",
                args,
                manifest,
                BINARY,
                wrapper,
                schema,
            ),
            result,
        )
        with self.assertRaisesRegex(RuntimeError, "different provenance"):
            showcase.run_task(
                "alien",
                args,
                {},
                BINARY,
                wrapper,
                schema,
            )


if __name__ == "__main__":
    unittest.main()
