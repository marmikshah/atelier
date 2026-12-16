#!/usr/bin/env python3
"""Verify recorded showcase artwork or collect isolated agent runs.

Build Atelier first with cargo build --locked -p atelier. Verification is
offline; collecting new artwork requires an authenticated Codex, Claude Code,
or Antigravity (agy) CLI.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
WRAPPER = """#!/usr/bin/env python3
import json
import os
import sys

args = sys.argv[1:]
if not args or args[0] not in ("call", "apply", "tools", "skills", "--version"):
    sys.exit("Use call, apply, tools, or skills for benchmark artwork.")
if args[0] in ("call", "apply"):
    if "--home" in args:
        sys.exit("The benchmark wrapper supplies the isolated home.")
    tool = "doc_apply" if args[0] == "apply" else (args[1] if len(args) > 1 else None)
    arguments = args[1:] if args[0] == "apply" else args[2:]
    with open(os.environ["ATELIER_BENCHMARK_LOG"], "a") as log:
        log.write(json.dumps({"tool": tool, "args": arguments}) + "\\n")
    args += ["--home", os.environ["ATELIER_BENCHMARK_HOME"]]
os.execv(os.environ["ATELIER_BENCHMARK_BINARY"], ["atelier", *args])
"""
# Headless clients that can collect runs, and the built-in tools Claude Code may use.
VENDORS = {"codex": "OpenAI", "claude": "Anthropic", "agy": "Google"}
VERSION_KEYS = {
    "codex": "codex_version",
    "claude": "claude_code_version",
    "agy": "agy_version",
}
CLAUDE_TOOLS = "Bash,Read,Write,Edit,Glob,Grep"
SCHEMA = {
    "type": "object",
    "properties": {
        "doc_id": {"type": "string"},
        "summary": {"type": "string"},
    },
    "required": ["doc_id", "summary"],
    "additionalProperties": False,
}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path, value):
    temporary = path.with_name(f"{path.name}.{os.getpid()}.tmp")
    temporary.write_text(json.dumps(value, indent=2) + "\n")
    temporary.replace(path)


def atelier_call(binary, home, tool, args):
    result = subprocess.run(
        [str(binary), "call", tool, json.dumps(args), "--home", str(home)],
        check=True,
        capture_output=True,
        text=True,
    )
    return json.loads(result.stdout)


def replay_gif(binary, recipe, home, gif, log_path):
    """Rebuild and export the document minted by this replay at showcase scale."""
    with log_path.open("w") as log:
        subprocess.run(
            [
                str(binary),
                "replay",
                str(recipe),
                "--home",
                str(home),
                "--export",
                str(gif),
            ],
            check=True,
            stdout=log,
            stderr=subprocess.STDOUT,
        )


def showcase_matrix(root):
    """Require the declared matrix and its original GIF/recipe pairs."""
    data = json.loads((root / "runs.json").read_text())
    for key in ["models", "tasks"]:
        values = data[key]
        if (
            not isinstance(values, list)
            or not values
            or any(
                not isinstance(value, str)
                or not re.fullmatch(r"[a-z0-9][a-z0-9.-]*", value)
                for value in values
            )
            or len(set(values)) != len(values)
        ):
            raise ValueError(f"{key} must contain unique, non-empty, valid identifiers")
    expected = {(model, task) for model in data["models"] for task in data["tasks"]}
    runs = [(run["model"], run["task"]) for run in data["runs"]]
    if len(runs) != len(expected) or set(runs) != expected:
        raise ValueError(
            "runs.json must contain exactly the declared model/task matrix"
        )
    providers = {}
    for run in data["runs"]:
        stem = f"{run['model']}/{run['task']}"
        vendor = run["vendor"]
        if vendor not in VENDORS.values():
            raise ValueError(f"unknown provider for {stem}: {vendor}")
        if providers.setdefault(run["model"], vendor) != vendor:
            raise ValueError(f"inconsistent provider for {run['model']}")
        if (
            run["replay"] != f"replays/{stem}.recipe"
            or run["gif"] != f"gifs/{stem}.gif"
        ):
            raise ValueError(f"incorrect artifact paths for {stem}")
    for directory, extension in [("replays", "recipe"), ("gifs", "gif")]:
        actual = {
            path.relative_to(root / directory).as_posix()
            for path in (root / directory).rglob(f"*.{extension}")
            if path.is_file()
        }
        required = {f"{model}/{task}.{extension}" for model, task in expected}
        if actual != required:
            raise ValueError(f"{directory} differs from the declared model/task matrix")
    for task in data["tasks"]:
        (root / "tasks" / f"{task}.txt").read_text(encoding="utf-8")
    return data


def report_failure(args, run, actual, mismatch):
    """Keep the first failure only. Never copy arbitrary replay logs to GitHub."""
    out = args.report_dir
    out.mkdir(parents=True, exist_ok=False)
    expected = args.showcase / run["gif"]
    report = dict(
        version=1,
        model=run["model"],
        task=run["task"],
        kind="replay failed",
        first_difference=None,
        omitted=[],
    )
    budget = 32 * 1024 * 1024
    if mismatch:
        report["kind"] = "comparison failed"
        frames = actual.parent / "frames"
        result = subprocess.run(
            [args.binary, "diff", expected, actual, "--out", frames, "--json"],
            capture_output=True,
            text=True,
            timeout=60,
        )
        diff = json.loads(result.stdout)
        report["comparison"] = diff
        if result.returncode in (0, 1) and diff["ok"]:
            report["first_difference"] = diff["first_difference"]
            if diff["equal"]:
                report["kind"] = "encoding only"
            elif diff["changed_pixels"]:
                report["kind"] = (
                    "pixels and timing" if diff["timing_changed"] else "pixels"
                )
            elif (
                diff["dimensions_changed"]
                or diff["before"]["frames"] != diff["after"]["frames"]
            ):
                report["kind"] = "layout"
            else:
                report["kind"] = "timing"
        files = [(expected, "expected.gif"), (actual, "actual.gif")]
        files.extend((path, path.name) for path in sorted(frames.glob("*.png")))
        for source, name in files:
            size = source.stat().st_size
            if size <= budget:
                shutil.copyfile(source, out / name)
                budget -= size
            else:
                report["omitted"].append(name)
    write_json(out / "report.json", report)
    message = f"`{run['model']}/{run['task']}` — {report['kind']}"
    if report["first_difference"] is not None:
        message += f", first difference at frame {report['first_difference']}"
    print(message, file=sys.stderr)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as step:
            print("### Showcase failure\n\n" + message, file=step)


def verify(args):
    data = showcase_matrix(args.showcase)
    with tempfile.TemporaryDirectory(prefix="atelier-showcase-") as temporary:
        root = Path(temporary)
        for index, run in enumerate(data["runs"], 1):
            stem = f"{run['model']}/{run['task']}"
            directory = root / stem
            directory.mkdir(parents=True)
            log = directory / "replay.log"
            actual = directory / "replayed.gif"
            mismatch = False
            try:
                replay_gif(
                    args.binary,
                    args.showcase / run["replay"],
                    directory / "home",
                    actual,
                    log,
                )
                if actual.read_bytes() != (args.showcase / run["gif"]).read_bytes():
                    mismatch = True
                    raise RuntimeError(
                        "replayed GIF differs from the committed artwork"
                    )
            except (
                OSError,
                ValueError,
                subprocess.CalledProcessError,
                RuntimeError,
            ) as error:
                if getattr(args, "report_dir", None):
                    try:
                        report_failure(args, run, actual, mismatch)
                    except Exception as report_error:
                        print(
                            f"Could not write report: {report_error}", file=sys.stderr
                        )
                if log.exists():
                    print(log.read_text(errors="replace"), file=sys.stderr)
                raise RuntimeError(f"{stem}: {error}") from error
            print(f"verify: {index}/{len(data['runs'])} {stem} matches", flush=True)
    print(f"verify: all {len(data['runs'])} replays match their committed GIFs")
    return 0


def session_usage(thread_id):
    """Read cumulative usage for this session, including interrupted turns."""
    sessions = Path(os.environ.get("CODEX_HOME", Path.home() / ".codex")) / "sessions"
    usage = None
    settings = []
    for path in sessions.rglob(f"*{thread_id}*.jsonl"):
        for line in path.read_text().splitlines():
            event = json.loads(line)
            payload = event.get("payload", {})
            if event.get("type") == "turn_context":
                settings.append(
                    {"model": payload.get("model"), "effort": payload.get("effort")}
                )
            if (
                event.get("type") == "event_msg"
                and payload.get("type") == "token_count"
            ):
                info = payload.get("info") or {}
                usage = info.get("total_token_usage") or usage
    return usage, settings


def read_events(path):
    """Read a client's JSONL event stream, skipping lines cut short by a crash."""
    events = []
    for line in path.read_text(errors="replace").replace("\0", "").splitlines():
        try:
            events.append(json.loads(line))
        except json.JSONDecodeError:
            pass
    return events


def session_id(client, events):
    """Return the session an interrupted run should continue, if it started one."""
    for event in events:
        if client == "codex" and event.get("type") == "thread.started":
            return event["thread_id"]
        if client == "claude" and event.get("subtype") == "init":
            return event["session_id"]
        if client == "agy" and event.get("event") == "init":
            return event["conversation_id"]
    return None


def client_command(args, schema, directory, session, prompt=None):
    """Build the headless command for a fresh session, or to resume `session`."""
    if args.client == "agy":
        command = [
            "agy",
            "--model",
            args.model,
            "--effort",
            args.effort,
            "--output-format",
            "stream-json",
            "--json-schema",
            schema.read_text(),
            "--disable-slash-commands",
            "--dangerously-skip-permissions",
        ]
        if session:
            command += ["--resume", session]
        return command + [f"--print={prompt}"]
    if args.client == "claude":
        command = ["claude", "-p", "--model", args.model, "--effort", args.effort]
        command += ["--safe-mode", "--strict-mcp-config"]
        command += ["--tools", CLAUDE_TOOLS, "--allowedTools", CLAUDE_TOOLS]
        command += ["--permission-mode", "dontAsk", "--permission-prompts", "none"]
        command += ["--output-format", "stream-json", "--verbose"]
        command += ["--json-schema", schema.read_text()]
        return command + (["--resume", session] if session else [])
    settings = ["--ignore-user-config", "--model", args.model]
    settings += ["-c", f'model_reasoning_effort="{args.effort}"']
    settings += ["-c", 'approval_policy="never"']
    output = ["--json", "--output-schema", str(schema)]
    output += ["--output-last-message", str(directory / "result.json")]
    if session:
        sandbox = ["-c", 'sandbox_mode="workspace-write"']
        return ["codex", "exec", "resume", *settings, *sandbox, *output, session, "-"]
    sandbox = ["--sandbox", "workspace-write"]
    return ["codex", "exec", *settings, *sandbox, *output, "--cd", str(directory), "-"]


def claude_outcome(args, events):
    """Return a Claude Code session's result, token usage, and observed settings."""
    results = [event for event in events if event.get("type") == "result"]
    if not results or results[-1].get("is_error"):
        detail = results[-1].get("result") if results else "no result"
        raise RuntimeError(f"Claude Code did not finish: {str(detail)[:300]}")
    messages = {
        event["message"]["id"]: event["message"]
        for event in events
        if event.get("type") == "assistant"
        and event["message"].get("model") != "<synthetic>"
    }
    reported = {"input": 0, "cached": 0, "written": 0, "output": 0, "reasoning": 0}
    for result in results:
        used = (result.get("modelUsage") or {}).get(args.model, {})
        reported["cached"] += used.get("cacheReadInputTokens", 0)
        reported["written"] += used.get("cacheCreationInputTokens", 0)
        reported["input"] += used.get("inputTokens", 0)
        reported["output"] += used.get("outputTokens", 0)
        reported["reasoning"] += used.get("thinkingTokens", 0)
    streamed = {"input": 0, "cached": 0, "written": 0}
    for message in messages.values():
        used = message.get("usage") or {}
        streamed["input"] += used.get("input_tokens", 0)
        streamed["cached"] += used.get("cache_read_input_tokens", 0)
        streamed["written"] += used.get("cache_creation_input_tokens", 0)
    # A killed invocation reports no summary, leaving the session total short of
    # its own messages. Use the per-message input then; its output stays unknown.
    complete = sum(streamed.values()) <= 1.01 * (
        reported["input"] + reported["cached"] + reported["written"]
    )
    source = reported if complete else streamed
    input_tokens = source["input"] + source["cached"] + source["written"]
    usage = {
        "input_tokens": input_tokens,
        "cached_input_tokens": source["cached"],
        "cache_write_input_tokens": source["written"],
        "output_tokens": reported["output"],
        "reasoning_output_tokens": reported["reasoning"],
        "total_tokens": input_tokens + reported["output"],
        "complete": complete,
    }
    # Claude Code reports the model of each turn but not its effort, so the
    # effort recorded here is the level requested on the command line.
    settings = [
        {"model": model, "effort": args.effort}
        for model in sorted({message["model"] for message in messages.values()})
    ]
    return results[-1].get("structured_output"), usage, settings


def agy_outcome(args, events):
    """Return an agy session's result, token usage, and observed settings."""
    results = [
        event["result"]
        for event in events
        if event.get("event") == "result" and isinstance(event.get("result"), dict)
    ]
    if not results or results[-1].get("status") != "SUCCESS":
        detail = results[-1] if results else "no result"
        raise RuntimeError(f"agy did not finish: {str(detail)[:300]}")
    last = results[-1]
    structured = last.get("structured_output")
    if structured is None and isinstance(last.get("response"), str):
        try:
            structured = json.loads(last["response"])
        except json.JSONDecodeError:
            pass
    if not isinstance(structured, dict) or not {"doc_id", "summary"} <= set(structured):
        raise RuntimeError(f"agy did not return required JSON: {str(last)[:300]}")
    reported = last.get("usage") or {}
    uncached = reported.get("input_tokens", 0)
    cached = reported.get("cache_read_tokens", 0)
    input_tokens = uncached + cached
    output_tokens = reported.get("output_tokens", 0)
    reasoning = reported.get("thinking_tokens", 0)
    usage = {
        "input_tokens": input_tokens,
        "cached_input_tokens": cached,
        "cache_write_input_tokens": 0,
        "output_tokens": output_tokens,
        "reasoning_output_tokens": reasoning,
        "total_tokens": input_tokens + output_tokens,
        "complete": bool(reported),
    }
    models = sorted(
        {
            event["init"]["model"]
            for event in events
            if event.get("event") == "init"
            and isinstance(event.get("init"), dict)
            and event["init"].get("model")
        }
    )
    settings = [{"model": model, "effort": args.effort} for model in models]
    return structured, usage, settings


def run_task(task, args, manifest, binary, wrapper, schema):
    directory = args.output / task
    complete = directory / "complete.json"
    if args.resume and complete.is_file():
        result = json.loads(complete.read_text())
        if result["provenance"] != manifest:
            raise RuntimeError(f"{task}: completed run has different provenance")
        if (
            digest(directory / f"{task}.gif") != result["gif_sha256"]
            or digest(directory / f"{task}.recipe") != result["replay_sha256"]
        ):
            raise RuntimeError(f"{task}: completed artifacts changed")
        print(f"{task}: retaining completed run", flush=True)
        return result
    continuing = directory.exists()
    if continuing and not args.resume:
        raise RuntimeError(
            f"{task}: partial run exists; use --resume to continue its session"
        )
    directory.mkdir(exist_ok=True)
    home = directory / "home"
    home.mkdir(exist_ok=True)
    brief = ROOT / "showcase" / "tasks" / f"{task}.txt"
    prompt = f"""Create the following animated pixel-art sprite using Atelier.

{brief.read_text().strip()}

Load and follow the atelier-sprite skill by reading
{ROOT / "crates/atelier-mcp/skills/sprite.md"}.
Use {wrapper} for every Atelier invocation. It supplies this task's isolated
store and records each call or apply pass as one tool invocation. Inspect tool
schemas with its tools command as needed.
Create all artwork through Atelier's editing tools. Shell/Python can construct
arguments and loops that call those tools. Use doc_look with --image-out and
your image viewer to inspect the actual images, and follow the skill's drawing
and animation workflow. Save previews and temporary argument files here.

This is an independent benchmark run. Work only on this brief. Do not inspect
other models' art or replay recipes. Do not edit repository source, the frozen
brief, or store files directly, and do not use git or GitHub commands. Do not
read credentials. Finish with exactly one document containing the requested
animation. Return its doc_id and a short summary. The harness exports the final
GIF and verifies its replay; you may export to inspect your own animation.
"""
    events_path = directory / "events.jsonl"
    session = session_id(args.client, read_events(events_path)) if continuing else None
    if not continuing:
        (directory / "prompt.txt").write_text(prompt)
    if session:
        prompt = (
            "Continue your original showcase task in the same isolated store. "
            "The previous CLI turn was interrupted; preserve its artwork and follow "
            "the original brief and tool-only workflow. Complete any remaining checks "
            "and return the final doc_id and summary in the required JSON format."
        )
    environment = dict(os.environ)
    environment.update(
        {
            "ATELIER_BENCHMARK_HOME": str(home),
            "ATELIER_BENCHMARK_BINARY": str(binary),
            "ATELIER_BENCHMARK_LOG": str(directory / "calls.jsonl"),
        }
    )
    command = client_command(args, schema, directory, session, prompt)
    with (directory / "invocations.jsonl").open("a") as invocations:
        invocations.write(json.dumps({"command": command, **manifest}) + "\n")
    print(
        f"{task}: {'resuming' if session else 'starting'} {args.model} / {args.effort}",
        flush=True,
    )
    run_input = (
        {"stdin": subprocess.DEVNULL} if args.client == "agy" else {"input": prompt}
    )
    with events_path.open("a") as events:
        with (directory / "stderr.log").open("a") as errors:
            process = subprocess.run(
                command,
                **run_input,
                text=True,
                env=environment,
                stdout=events,
                stderr=errors,
                cwd=directory,
            )
    if process.returncode:
        raise RuntimeError(
            f"{task}: {args.client} exited {process.returncode}; see {directory}"
        )
    events = read_events(events_path)
    session = session_id(args.client, events)
    if args.client == "claude":
        result, usage, settings = claude_outcome(args, events)
        write_json(directory / "result.json", result)
    elif args.client == "agy":
        result, usage, settings = agy_outcome(args, events)
        write_json(directory / "result.json", result)
    else:
        result = json.loads((directory / "result.json").read_text())
        usage = None
        for event in events:
            if event.get("type") == "turn.completed":
                usage = event.get("usage")
        cumulative_usage, settings = session_usage(session)
        usage = cumulative_usage or usage
    documents = atelier_call(binary, home, "list_docs", {})["documents"]
    if len(documents) != 1 or documents[0]["doc_id"] != result["doc_id"]:
        raise RuntimeError(f"{task}: expected exactly the reported document")
    info = atelier_call(binary, home, "doc_info", {"doc_id": result["doc_id"]})
    source = home / "documents" / result["doc_id"] / "doc.recipe"
    recipe = directory / f"{task}.recipe"
    shutil.copyfile(source, recipe)
    gif = directory / f"{task}.gif"
    atelier_call(
        binary,
        home,
        "doc_export",
        {
            "doc_id": result["doc_id"],
            "op": "anim",
            "format": "gif",
            "scale": 4,
            "out_path": str(gif),
        },
    )
    replay_home = directory / "replayed"
    replay_gif_path = directory / "replayed.gif"
    replay_gif(binary, recipe, replay_home, replay_gif_path, directory / "replay.log")
    if gif.read_bytes() != replay_gif_path.read_bytes():
        raise RuntimeError(f"{task}: replay changes the exported GIF")
    calls = read_events(directory / "calls.jsonl")
    if not settings or any(
        setting != {"model": args.model, "effort": args.effort} for setting in settings
    ):
        raise RuntimeError(
            f"{task}: session did not confirm the requested model and reasoning effort"
        )
    record = {
        "task": task,
        "model": args.label,
        "vendor": VENDORS[args.client],
        "model_id": args.model,
        "reasoning_effort": args.effort,
        "doc_id": result["doc_id"],
        "summary": result["summary"],
        "tool_calls": len(calls),
        "looks": sum(call["tool"] == "doc_look" for call in calls),
        "tokens": usage["input_tokens"] + usage["output_tokens"] if usage else None,
        "usage": usage,
        "thread_id": session,
        "settings": settings,
        "document": info,
        "gif_sha256": digest(gif),
        "replay_sha256": digest(recipe),
        "provenance": manifest,
    }
    write_json(complete, record)
    print(f"{task}: complete, {len(calls)} calls, replay matches", flush=True)
    return record


def collect(args, parser):
    args.label = args.label or (
        args.model
        if args.model.endswith(f"-{args.effort}")
        else f"{args.model}-{args.effort}"
    )
    if not re.fullmatch(r"[a-z0-9][a-z0-9.-]*", args.label):
        parser.error(
            "label must contain only lowercase letters, digits, dots, and hyphens"
        )
    if args.jobs < 1:
        parser.error("jobs must be positive")
    frozen = showcase_matrix(ROOT / "showcase")["tasks"]
    tasks = args.tasks or frozen
    if len(set(tasks)) != len(tasks) or set(tasks) - set(frozen):
        parser.error("tasks must be unique names from showcase/runs.json")
    args.output = (args.output or ROOT / "target/showcase" / args.label).resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    version_key = VERSION_KEYS[args.client]
    manifest = {
        "model_id": args.model,
        "reasoning_effort": args.effort,
        "atelier_commit": subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=ROOT, text=True
        ).strip(),
        "atelier_binary_sha256": digest(args.binary),
        "atelier_version": subprocess.check_output(
            [str(args.binary), "--version"], text=True
        ).strip(),
        version_key: subprocess.check_output(
            [args.client, "--version"], text=True
        ).strip(),
        "skill_sha256": digest(ROOT / "crates/atelier-mcp/skills/sprite.md"),
        "brief_sha256": {
            task: digest(ROOT / "showcase/tasks" / f"{task}.txt") for task in frozen
        },
    }
    manifest_path = args.output / "manifest.json"
    if manifest_path.exists():
        recorded = json.loads(manifest_path.read_text())
        # Clients update themselves between sessions; everything else must match.
        if not args.resume or {**recorded, version_key: None} != {
            **manifest,
            version_key: None,
        }:
            parser.error(
                "output already contains a run; use a fresh path or --resume with identical provenance"
            )
        manifest = recorded
    else:
        write_json(manifest_path, manifest)
    binary = args.output / "atelier-binary"
    if not binary.exists():
        shutil.copy2(args.binary, binary)
    if digest(binary) != manifest["atelier_binary_sha256"]:
        parser.error("the pinned binary differs from the run manifest")
    wrapper = args.output / "atelier"
    if wrapper.exists():
        if wrapper.read_text() != WRAPPER:
            parser.error("the benchmark wrapper differs from this runner")
    else:
        wrapper.write_text(WRAPPER)
        wrapper.chmod(0o755)
    schema = args.output / "result-schema.json"
    if schema.exists():
        if json.loads(schema.read_text()) != SCHEMA:
            parser.error("the output schema differs from this runner")
    else:
        write_json(schema, SCHEMA)
    failures = []
    with ThreadPoolExecutor(max_workers=args.jobs) as executor:
        futures = {
            executor.submit(
                run_task, task, args, manifest, binary, wrapper, schema
            ): task
            for task in tasks
        }
        for future in as_completed(futures):
            try:
                future.result()
            except Exception as error:
                failures.append({"task": futures[future], "error": str(error)})
                print(str(error), file=sys.stderr, flush=True)
    records = [
        json.loads(path.read_text())
        for task in frozen
        if (path := args.output / task / "complete.json").is_file()
    ]
    write_json(args.output / "results.json", records)
    write_json(args.output / "failures.json", failures)
    return bool(failures)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    verification = commands.add_parser(
        "verify", help="Replay the matrix and compare GIF bytes"
    )
    verification.add_argument(
        "--report-dir", type=Path, help="New directory for the first failed replay"
    )
    validation = commands.add_parser(
        "validate", help="Check the recorded matrix, providers and files"
    )
    for command in [validation, verification]:
        command.add_argument(
            "--showcase",
            type=Path,
            default=ROOT / "showcase",
            help="Matrix directory (default: repository showcase)",
        )
    run = commands.add_parser(
        "run", help="Collect new artwork with an authenticated agent CLI"
    )
    run.add_argument(
        "--client",
        choices=sorted(VENDORS),
        default="codex",
        help="Headless agent CLI that draws the artwork (default: codex)",
    )
    run.add_argument("--model", required=True, help="Model id as the client names it")
    run.add_argument(
        "--effort", required=True, choices=["low", "medium", "high", "xhigh", "max"]
    )
    run.add_argument("--label", help="Showcase model label; defaults to MODEL-EFFORT")
    run.add_argument(
        "--jobs", type=int, default=3, help="Concurrent sessions (default: 3)"
    )
    run.add_argument("--tasks", nargs="+", help="Subset of the frozen task names")
    run.add_argument("--output", type=Path, help="Ignored artifact directory")
    run.add_argument(
        "--resume",
        action="store_true",
        help="Retain completed tasks and continue interrupted sessions",
    )
    for command in [verification, run]:
        command.add_argument(
            "--binary",
            type=Path,
            default=Path(os.environ.get("ATELIER_BIN", ROOT / "target/debug/atelier")),
            help="Atelier executable (default: ATELIER_BIN or target/debug/atelier)",
        )
    args = parser.parse_args()
    try:
        if args.command == "validate":
            data = showcase_matrix(args.showcase.resolve())
            print(
                f"Validated {len(data['runs'])} runs from {len(data['models'])} models."
            )
            return 0
        args.binary = args.binary.resolve()
        if not args.binary.is_file() or not os.access(args.binary, os.X_OK):
            parser.error("build Atelier first: cargo build --locked -p atelier")
        if args.command == "verify":
            args.showcase = args.showcase.resolve()
            return verify(args)
        return collect(args, run)
    except (
        OSError,
        KeyError,
        ValueError,
        RuntimeError,
        subprocess.CalledProcessError,
    ) as error:
        parser.exit(1, f"showcase: {error}\n")


if __name__ == "__main__":
    sys.exit(main())
