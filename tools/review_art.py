"""Build an offline comparison of changed artwork from two Git trees."""

import argparse
import base64
import json
import os
from pathlib import Path
import subprocess
import tempfile

LIMIT = 24
MAX_BYTES = 32 * 1024 * 1024
FORMATS = {".adsl", ".recipe", ".aseprite", ".ase", ".gif", ".apng", ".png"}


def git(*args):
    return subprocess.check_output(["git", *args])


def revision(ref):
    return (
        git("rev-parse", "--verify", "--end-of-options", ref + "^{commit}")
        .decode()
        .strip()
    )


def changed(before, after):
    names = (
        git("diff", "--no-renames", "--name-only", "-z", before, after, "--")
        .decode()
        .split("\0")
    )
    return [n for n in names if Path(n).suffix.lower() in FORMATS]


def read_asset(ref, name, out):
    spec = f"{ref}:{name}"
    if subprocess.run(["git", "cat-file", "-e", spec], capture_output=True).returncode:
        return None
    if int(git("cat-file", "-s", spec)) > MAX_BYTES:
        raise ValueError("Input exceeds 32 MiB")
    out.write_bytes(git("cat-file", "blob", spec))
    return out


def call(binary, cwd, *args):
    result = subprocess.run(
        [binary, *args, "--json"],
        cwd=cwd,
        capture_output=True,
        timeout=60,
        env={**os.environ, "ATELIER_HOME": str(cwd / "store"), "ATELIER_LOG": "off"},
    )
    if result.returncode and not (args[0] == "diff" and result.returncode == 1):
        raise ValueError(result.stderr.decode(errors="replace")[:500])
    return json.loads(result.stdout)


def pack(binary, path):
    if path is None:
        return None
    d = path.parent
    call(binary, d, "pack", path, "--out", "preview", "--max-size", "4096")
    idx = json.loads((d / "preview.json").read_text())
    pages = [d / f"preview-{i}.png" for i in range(len(idx["pages"]))]
    if (
        sum(p.stat().st_size for p in pages) > MAX_BYTES
        or sum(p["width"] * p["height"] for p in idx["pages"]) > 16 * 1024 * 1024
    ):
        raise ValueError("Preview exceeds the page budget")
    return dict(
        sprite=next(iter(idx["sprites"].values())),
        pages=[base64.b64encode(p.read_bytes()).decode() for p in pages],
    )


def changed_clips(diff):
    return [
        dict(name=change["name"], occurrence=change["occurrence"])
        for change in diff.get("tag_changes", [])
    ]


def compare(binary, before, after, name):
    with tempfile.TemporaryDirectory() as temp:
        d = Path(temp)
        files = []
        for label, ref in [("old", before), ("new", after)]:
            folder = d / label
            folder.mkdir()
            files.append(
                read_asset(ref, name, folder / ("sprite" + Path(name).suffix.lower()))
            )
        a, b = files
        diff = call(binary, d, "diff", a, b) if a and b else None
        summary = "Added" if a is None else "Removed"
        tags = []
        if diff is not None:
            tags = changed_clips(diff)
            summary = f"{diff['changed_pixels']:,} changed pixels · {len(diff['changes'])} affected frames · {len(tags)} changed clips"
        return dict(
            name=name,
            before=pack(binary, a),
            after=pack(binary, b),
            summary=summary,
            tags=tags,
        )


def write_html(destination, payload):
    tools = Path(__file__).resolve().parent
    html = (tools / "review_art.html").read_text()
    comparison = (tools.parent / "integrations/vscode/comparison.js").read_text()
    html = html.replace("@@COMPARISON@@", comparison)
    (destination / "index.html").write_text(
        html.replace("@@REPORT@@", json.dumps(payload).replace("<", r"\u003c")),
        encoding="utf-8",
    )


def review(binary, base, head, destination):
    before, after = revision(base), revision(head)
    files = changed(before, after)
    rows = []
    remaining = MAX_BYTES
    failed = False
    for name in files[:LIMIT]:
        try:
            row = compare(binary, before, after, name)
            size = len(json.dumps(row))
            if size > remaining:
                break
            remaining -= size
        except (ValueError, OSError, subprocess.SubprocessError) as exc:
            row = dict(name=name, error=str(exc)[:500])
            failed = True
        rows.append(row)
    payload = dict(
        before=before[:10], after=after[:10], rows=rows, omitted=len(files) - len(rows)
    )
    destination.mkdir(parents=True, exist_ok=False)
    write_html(destination, payload)
    print(f"Reviewed {len(rows)} changed files, {payload['omitted']} omitted")
    return failed


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--base", required=True)
    p.add_argument("--head", default="HEAD")
    p.add_argument("--binary", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    raise SystemExit(int(review(a.binary.resolve(), a.base, a.head, a.out)))
