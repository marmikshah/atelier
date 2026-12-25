#!/usr/bin/env python3
"""Compare candidate sprites with frozen references and report every case."""

import argparse
import base64
from collections import Counter
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from review_art import LIMIT, MAX_BYTES, call, changed_clips, pack, write_html

TOOLS = Path(__file__).resolve().parent


def cases(suites):
    names = set()
    result = []
    for manifest in suites:
        rows = json.loads(manifest.read_text(encoding="utf-8"))
        if not isinstance(rows, list) or not rows:
            raise ValueError(f"{manifest} must contain a nonempty list")
        for row in rows:
            keys = ("name", "reference", "candidate")
            if (
                not isinstance(row, dict)
                or set(row) != set(keys)
                or not all(isinstance(row[k], str) and row[k].strip() for k in keys)
            ):
                raise ValueError(
                    f"{manifest} needs name, reference and candidate per case"
                )
            name = row["name"]
            if name in names:
                raise ValueError(f"Duplicate case name: {name}")
            names.add(name)
            result.append(
                (
                    name,
                    manifest.parent / row["reference"],
                    manifest.parent / row["candidate"],
                )
            )
    if len(result) > LIMIT:
        raise ValueError(f"Run at most {LIMIT} cases at a time")
    return result


def stage(source, directory):
    # pack writes beside its input in the review helper. Keep both inputs isolated.
    if not source.is_file() or source.stat().st_size > MAX_BYTES:
        raise ValueError(f"Missing or oversized input: {source.name}")
    directory.mkdir()
    copy = directory / ("sprite" + source.suffix.lower())
    shutil.copyfile(source, copy)
    return copy


def preview(binary, name, paths, diff, frames):
    tags = changed_clips(diff)
    reference, candidate = (pack(binary, path) for path in paths)
    before, after = diff["before"], diff["after"]
    if diff["equal"]:
        summary = f"Match · {after['width']} × {after['height']} px · {after['frames']} frames · {after['duration_ms']:,} ms"
    else:
        details = [
            f"{diff['changed_pixels']:,} changed pixels",
            f"{len(diff['changes'])} affected frames",
        ]
        if diff["dimensions_changed"]:
            details.append("canvas resized")
        if before["frames"] != after["frames"]:
            details.append(f"{before['frames']} → {after['frames']} frames")
        if diff["timing_changed"]:
            details.append("timing changed")
        if tags:
            counts = Counter(t["name"] for t in reference["sprite"]["tags"]) | Counter(
                t["name"] for t in candidate["sprite"]["tags"]
            )
            labels = [
                f"{t['name']} ({t['occurrence'] + 1})"
                if counts[t["name"]] > 1
                else t["name"]
                for t in tags
            ]
            details.append("clips changed: " + ", ".join(labels))
        if any("game" in frame for frame in diff["changes"]):
            details.append("game data changed")
        summary = "Changed · " + " · ".join(details)
    row = dict(
        name=name,
        summary=summary,
        tags=tags,
        before=reference,
        after=candidate,
    )
    # Keep the first pixel difference visible even when playback is paused.
    for change in diff["changes"]:
        if change["changed_pixels"] and "images" in change:
            index = change["frame"]
            files = [
                frames / f"{index:04}-{role}.png"
                for role in ("before", "after", "diff")
            ]
            if sum(path.stat().st_size for path in files) <= MAX_BYTES:
                row["sample"] = dict(
                    frame=index,
                    images=[
                        base64.b64encode(path.read_bytes()).decode() for path in files
                    ],
                )
            break
    return row


def run(binary, suite, out):
    out.mkdir(parents=True, exist_ok=False)
    rows = []
    results = []
    remaining = MAX_BYTES
    for i, (name, reference, candidate) in enumerate(suite, 1):
        result = dict(name=name)
        frames = out / f"case-{i:02}"
        try:
            with tempfile.TemporaryDirectory() as root:
                d = Path(root)
                paths = (
                    stage(reference, d / "reference"),
                    stage(candidate, d / "candidate"),
                )
                diff = call(binary, d, "diff", *paths, "--playback", "--out", frames)
                if (
                    diff.get("version") != 1
                    or not diff.get("ok")
                    or type(diff.get("equal")) is not bool
                ):
                    raise ValueError("Expected an Atelier version 1 comparison")
                result.update(
                    status="match" if diff["equal"] else "changed", comparison=diff
                )
                if frames.exists():
                    result["images_dir"] = frames.name
                row = preview(binary, name, paths, diff, frames)
                size = len(json.dumps(row))
                if size > remaining:
                    row = dict(
                        name=name,
                        error=row["summary"]
                        + " · preview omitted by the 32 MiB report budget",
                    )
                else:
                    remaining -= size
        except (OSError, ValueError, subprocess.SubprocessError) as exc:
            result.update(status="error", error=str(exc)[:500])
            row = dict(name=name, error=result["error"])
        results.append(result)
        rows.append(row)
        print(f"{name}: {row.get('summary', row.get('error'))}")

    counts = {
        status: sum(r["status"] == status for r in results)
        for status in ("match", "changed", "error")
    }
    comparisons = [r["comparison"] for r in results if "comparison" in r]
    counts["compared_frames"] = sum(
        max(c["before"]["frames"], c["after"]["frames"]) for c in comparisons
    )
    counts["changed_pixels"] = sum(c["changed_pixels"] for c in comparisons)
    counts["changed_frames"] = sum(len(c["changes"]) for c in comparisons)
    counts["timing_changes"] = sum(
        f["timing_changed"] for c in comparisons for f in c["changes"]
    )
    counts["changed_clips"] = sum(len(c["tag_changes"]) for c in comparisons)
    report = dict(version=1, summary=counts, cases=results)
    (out / "report.json").write_text(
        json.dumps(report, indent=2) + "\n", encoding="utf-8"
    )
    summary = f"{counts['match']} matched · {counts['changed']} changed · {counts['error']} errors · {counts['compared_frames']} frames"
    write_html(
        out, dict(before="Reference", after="Candidate", rows=rows, summary=summary)
    )
    print(summary)
    return 2 if counts["error"] else int(counts["changed"] > 0)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--binary",
        type=Path,
        default=os.environ.get("ATELIER_BIN", TOOLS.parent / "target/debug/atelier"),
    )
    parser.add_argument(
        "--suite",
        type=Path,
        nargs="+",
        default=[TOOLS / "visuals/suite.json"],
        help="JSON suite file(s) with name, reference and candidate per case",
    )
    parser.add_argument("--out", type=Path, required=True, help="New output directory")
    args = parser.parse_args()
    try:
        raise SystemExit(
            run(args.binary.resolve(), cases(args.suite), args.out.absolute())
        )
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
