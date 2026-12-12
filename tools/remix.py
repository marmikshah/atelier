#!/usr/bin/env python3
"""Build the gallery's indexed layers with uv run --with "pillow>=12.1" tools/remix.py."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
SHOWCASE = ROOT / "showcase"


def indexed(document, source):
    """Only opaque normal layers and transparent pixels have a lossless index."""
    doc = json.loads(document.read_text())
    colors = set()
    cels = []
    for cel in doc["cels"]:
        with Image.open(document.parent / cel["file"]) as image:
            pixels = image.convert("RGBA")
            box = pixels.getbbox()
            if not box:
                continue
            colors.update(color for color in pixels.get_flattened_data() if color[3])
            cels.append((cel, pixels, box))
    if len(colors) > 6 or any(c[3] != 255 for c in colors):
        raise ValueError(f"Unsupported palette in {source}")
    palette = sorted(
        colors, key=lambda c: (sum(a * b for a, b in zip(c, (299, 587, 114))), c)
    )
    layers = []
    for layer in doc["layers"]:
        if (
            layer["blend"] != "normal"
            or layer["opacity"] != 255
            or not layer["visible"]
        ):
            raise ValueError(f"Unsupported layer in {source}")
        layers.append({"name": layer["name"], "frames": [None] * len(doc["frames"])})
    tiles = []
    for cel, pixels, (left, top, right, bottom) in cels:

        def symbol(pixel):
            return chr(65 + palette.index(pixel)) if pixel[3] else "."

        rows = [
            "".join(symbol(pixels.getpixel((x, y))) for x in range(left, right))
            for y in range(top, bottom)
        ]
        tile = {"x": cel["x"] + left, "y": cel["y"] + top, "rows": rows}
        if tile not in tiles:
            tiles.append(tile)
        layers[cel["layer"]]["frames"][cel["frame"]] = tiles.index(tile)
    return {
        "source": hashlib.sha256(source.read_bytes()).hexdigest(),
        "width": doc["w"],
        "height": doc["h"],
        "colors": ["#%02x%02x%02x" % rgb[:3] for rgb in palette],
        "layers": layers,
        "tiles": tiles,
    }


def generate(binary, temp):
    output = ROOT / "site" / "public" / "remix"
    output.mkdir(exist_ok=True)
    models = {}
    for run in json.loads((SHOWCASE / "runs.json").read_text())["runs"]:
        model, task = run["model"], run["task"]
        home = temp / model / task
        source = SHOWCASE / run["replay"]
        subprocess.run(
            [binary, "replay", source, "--home", home], check=True, capture_output=True
        )
        (document,) = (home / "documents").glob("*/doc.json")
        models.setdefault(model, {})[task] = indexed(document, source)
    for model, tasks in models.items():
        (output / f"{model}.json").write_text(
            json.dumps(tasks, separators=(",", ":")) + "\n"
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--binary", type=Path, default=ROOT / "target" / "release" / "atelier"
    )
    with TemporaryDirectory() as tmp:
        generate(parser.parse_args().binary, Path(tmp))
