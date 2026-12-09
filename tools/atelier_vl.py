#!/usr/bin/env python3
"""Atelier-VL dataset, .aseprite inverse-graphics, 4-turn SFT, and RLVR harness.

Zero-dependency Python 3 stdlib driver around `atelier dsl`:
  1. `aseprite-to-dsl`: Parses binary `.ase` / `.aseprite` files (32-bit RGBA,
     16-bit Grayscale, 8-bit Indexed palettes, normal layers, blend modes,
     linked cels, zlib-compressed cels, frame durations, and animation tags)
     and compiles them into structured multi-layer `A-DSL` via
     `atelier dsl decompile --layered-json`.
  2. `build-sft`: Converts `.recipe`, `.adsl`, or `.aseprite` corpora into
     dead-op-pruned 4-turn visual-in-the-loop SFT trajectories (plus verified
     corrupt-and-repair surgical fix turns) in Qwen-VL / ShareGPT JSONL format.
  3. `score-batch`: Evaluates candidate `A-DSL` rollouts in batch through
     `atelier dsl score` for GRPO / RLVR training and benchmarking.
"""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
from typing import Any
import zlib

REPO_ROOT = Path(__file__).resolve().parent.parent

ASE_FILE_MAGIC = 0xA5E0
ASE_FRAME_MAGIC = 0xF1FA
CHUNK_OLD_PALETTE_04 = 0x0004
CHUNK_OLD_PALETTE_11 = 0x0011
CHUNK_LAYER = 0x2004
CHUNK_CEL = 0x2005
CHUNK_TAGS = 0x2018
CHUNK_PALETTE = 0x2019

ASE_BLEND_MODES: dict[int, str] = {
    0: "normal",
    1: "multiply",
    2: "screen",
    3: "overlay",
    4: "darken",
    5: "lighten",
    6: "color-dodge",
    7: "color-burn",
    8: "hard-light",
    9: "soft-light",
    10: "difference",
    11: "exclusion",
    16: "add",
    17: "subtract",
}

ASE_TAG_DIRECTIONS: dict[int, str] = {
    0: "forward",
    1: "reverse",
    2: "pingpong",
}


def resolve_atelier_binary(explicit: str | None = None) -> str:
    if explicit:
        return explicit
    env_bin = os.environ.get("ATELIER_BIN")
    if env_bin:
        return env_bin
    for candidate in (
        REPO_ROOT / "target" / "release" / "atelier",
        REPO_ROOT / "target" / "debug" / "atelier",
    ):
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return str(candidate)
    which = shutil.which("atelier")
    if which:
        return which
    raise RuntimeError(
        "could not find `atelier` binary — set ATELIER_BIN or build with `cargo build --release`"
    )


def encode_rgba_png(width: int, height: int, rgba: bytes) -> bytes:
    """Minimal stdlib RGBA8 PNG encoder (no Pillow required)."""
    expected = width * height * 4
    if len(rgba) != expected:
        raise ValueError(
            f"RGBA buffer length {len(rgba)} != {expected} ({width}x{height}x4)"
        )

    def png_chunk(tag: bytes, payload: bytes) -> bytes:
        crc = zlib.crc32(tag)
        crc = zlib.crc32(payload, crc) & 0xFFFFFFFF
        return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)

    stride = width * 4
    raw_rows = bytearray()
    for y in range(height):
        raw_rows.append(0)  # Filter type 0 (None)
        row_start = y * stride
        raw_rows.extend(rgba[row_start : row_start + stride])

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    idat = zlib.compress(bytes(raw_rows), level=6)
    return (
        b"\x89PNG\r\n\x1a\n"
        + png_chunk(b"IHDR", ihdr)
        + png_chunk(b"IDAT", idat)
        + png_chunk(b"IEND", b"")
    )


def _read_ase_string(buf: bytes, offset: int) -> tuple[str, int]:
    (length,) = struct.unpack_from("<H", buf, offset)
    start = offset + 2
    end = start + length
    return buf[start:end].decode("utf-8", errors="replace"), end


def parse_aseprite_bytes(data: bytes, default_name: str = "sprite") -> dict[str, Any]:
    """Parse an `.ase` / `.aseprite` binary buffer into layers, RGBA frames, durations, and tags."""
    if len(data) < 128:
        raise ValueError(
            "file is too small to be a valid .aseprite header (<128 bytes)"
        )

    (
        _file_size,
        magic,
        num_frames,
        width,
        height,
        color_depth,
        _flags,
        speed_ms,
    ) = struct.unpack_from("<IHHHHHIH", data, 0)
    if magic != ASE_FILE_MAGIC:
        raise ValueError(
            f"invalid .aseprite file magic 0x{magic:04x} (expected 0xA5E0)"
        )
    if width == 0 or height == 0 or num_frames == 0:
        raise ValueError(
            f"invalid .aseprite dimensions {width}x{height} frames={num_frames}"
        )
    if color_depth not in (8, 16, 32):
        raise ValueError(f"unsupported .aseprite color depth {color_depth}")

    transparent_index = data[28]
    palette: list[tuple[int, int, int, int]] = [(0, 0, 0, 255)] * 256
    raw_layers: list[dict[str, Any]] = []
    # (layer_index, frame_index) -> full-canvas RGBA bytes
    cel_map: dict[tuple[int, int], bytes] = {}
    durations_ms: list[int] = []
    tags: list[dict[str, Any]] = []

    pos = 128
    for frame_idx in range(num_frames):
        if pos + 16 > len(data):
            raise ValueError(f"truncated .aseprite frame {frame_idx} header")
        (
            frame_bytes,
            frame_magic,
            old_chunks,
            frame_duration,
            _res0,
            _res1,
            new_chunks,
        ) = struct.unpack_from("<IHHHBBi", data, pos)
        # Note: `new_chunks` is DWORD unsigned
        (new_chunks_u32,) = struct.unpack_from("<I", data, pos + 12)
        if frame_magic != ASE_FRAME_MAGIC:
            raise ValueError(f"invalid .aseprite frame magic 0x{frame_magic:04x}")
        chunk_count = new_chunks_u32 if new_chunks_u32 != 0 else old_chunks
        dur = (
            frame_duration
            if frame_duration > 0
            else (speed_ms if speed_ms > 0 else 100)
        )
        durations_ms.append(int(dur))

        chunk_pos = pos + 16
        frame_end = min(len(data), pos + max(frame_bytes, 16))
        for _ in range(chunk_count):
            if chunk_pos + 6 > frame_end:
                break
            chunk_size, chunk_type = struct.unpack_from("<IH", data, chunk_pos)
            if chunk_size < 6 or chunk_pos + chunk_size > len(data):
                raise ValueError(
                    f"corrupt .aseprite chunk size {chunk_size} at {chunk_pos}"
                )
            payload = data[chunk_pos + 6 : chunk_pos + chunk_size]

            if chunk_type == CHUNK_LAYER:
                l_flags, l_type, _child, _dw, _dh, blend_id, opacity = (
                    struct.unpack_from("<HHHHHHB", payload, 0)
                )
                l_name, _ = _read_ase_string(payload, 16)
                raw_layers.append(
                    {
                        "raw_index": len(raw_layers),
                        "is_image": l_type == 0,
                        "visible": bool(l_flags & 1),
                        "blend": ASE_BLEND_MODES.get(blend_id, "normal"),
                        "opacity": int(opacity),
                        "name": l_name or f"layer_{len(raw_layers)}",
                    }
                )

            elif chunk_type == CHUNK_PALETTE:
                _pal_size, first_idx, last_idx = struct.unpack_from("<III", payload, 0)
                p_off = 20
                for pidx in range(first_idx, min(last_idx + 1, 256)):
                    if p_off + 6 > len(payload):
                        break
                    e_flags, r, g, b, a = struct.unpack_from("<HBBBB", payload, p_off)
                    p_off += 6
                    if e_flags & 1:
                        _, p_off = _read_ase_string(payload, p_off)
                    palette[pidx] = (r, g, b, a)

            elif chunk_type in (CHUNK_OLD_PALETTE_04, CHUNK_OLD_PALETTE_11):
                (packets,) = struct.unpack_from("<H", payload, 0)
                p_off = 2
                pidx = 0
                scale = 4 if chunk_type == CHUNK_OLD_PALETTE_11 else 1
                for _ in range(packets):
                    if p_off + 2 > len(payload):
                        break
                    skip, count = payload[p_off], payload[p_off + 1]
                    p_off += 2
                    pidx += skip
                    if count == 0:
                        count = 256
                    for _ in range(count):
                        if p_off + 3 > len(payload) or pidx >= 256:
                            break
                        r = min(255, payload[p_off] * scale)
                        g = min(255, payload[p_off + 1] * scale)
                        b = min(255, payload[p_off + 2] * scale)
                        palette[pidx] = (r, g, b, 255)
                        pidx += 1
                        p_off += 3

            elif chunk_type == CHUNK_TAGS:
                (num_tags,) = struct.unpack_from("<H", payload, 0)
                t_off = 10
                for _ in range(num_tags):
                    if t_off + 17 > len(payload):
                        break
                    t_from, t_to, loop_dir = struct.unpack_from("<HHB", payload, t_off)
                    t_name, t_off = _read_ase_string(payload, t_off + 17)
                    tags.append(
                        {
                            "name": t_name or "anim",
                            "from": int(t_from),
                            "to": int(t_to),
                            "direction": ASE_TAG_DIRECTIONS.get(loop_dir, "forward"),
                        }
                    )

            elif chunk_type == CHUNK_CEL:
                layer_idx, cel_x, cel_y, cel_opacity, cel_type = struct.unpack_from(
                    "<HhhBH", payload, 0
                )
                if cel_type == 1:
                    # Linked Cel: references an earlier frame on the same layer
                    (linked_frame,) = struct.unpack_from("<H", payload, 16)
                    if (layer_idx, linked_frame) in cel_map:
                        cel_map[(layer_idx, frame_idx)] = cel_map[
                            (layer_idx, linked_frame)
                        ]
                elif cel_type in (0, 2):
                    cw, ch = struct.unpack_from("<HH", payload, 16)
                    raw_stream = payload[20:]
                    pixel_bytes = (
                        zlib.decompress(raw_stream) if cel_type == 2 else raw_stream
                    )
                    canvas = bytearray(width * height * 4)
                    bpp = color_depth // 8
                    if len(pixel_bytes) < cw * ch * bpp:
                        raise ValueError("truncated .aseprite cel pixel buffer")
                    for py in range(ch):
                        dy = cel_y + py
                        if dy < 0 or dy >= height:
                            continue
                        for px in range(cw):
                            dx = cel_x + px
                            if dx < 0 or dx >= width:
                                continue
                            src_i = (py * cw + px) * bpp
                            if color_depth == 32:
                                r, g, b, a = pixel_bytes[src_i : src_i + 4]
                            elif color_depth == 16:
                                v, a = pixel_bytes[src_i], pixel_bytes[src_i + 1]
                                r = g = b = v
                            else:
                                idx = pixel_bytes[src_i]
                                if idx == transparent_index:
                                    r = g = b = a = 0
                                else:
                                    r, g, b, a = palette[idx]
                            if a > 0 and cel_opacity < 255:
                                a = (a * cel_opacity + 127) // 255
                            if a > 0:
                                dst_i = (dy * width + dx) * 4
                                canvas[dst_i : dst_i + 4] = bytes((r, g, b, a))
                    cel_map[(layer_idx, frame_idx)] = bytes(canvas)

            chunk_pos += chunk_size
        pos = frame_end

    image_layers = [layer for layer in raw_layers if layer["is_image"]]
    if not image_layers:
        image_layers = [
            {
                "raw_index": 0,
                "is_image": True,
                "visible": True,
                "blend": "normal",
                "opacity": 255,
                "name": "Layer 1",
            }
        ]

    blank = bytes(width * height * 4)
    out_layers = []
    for layer in image_layers:
        ridx = layer["raw_index"]
        frames_rgba = [cel_map.get((ridx, f), blank) for f in range(num_frames)]
        out_layers.append(
            {
                "name": layer["name"],
                "opacity": layer["opacity"],
                "blend": layer["blend"],
                "visible": layer["visible"],
                "frames_rgba": frames_rgba,
            }
        )

    return {
        "name": default_name,
        "width": width,
        "height": height,
        "layers": out_layers,
        "durations_ms": durations_ms,
        "tags": tags,
    }


def aseprite_to_dsl(ase_path: Path, atelier_bin: str | None = None) -> str:
    """Decompile a binary `.ase` / `.aseprite` file into multi-layer `A-DSL`."""
    binary = resolve_atelier_binary(atelier_bin)
    parsed = parse_aseprite_bytes(ase_path.read_bytes(), default_name=ase_path.stem)
    with tempfile.TemporaryDirectory(prefix="atelier-ase-") as tmp:
        tmp_dir = Path(tmp)
        manifest_layers = []
        for li, layer in enumerate(parsed["layers"]):
            frame_files = []
            for fi, rgba in enumerate(layer["frames_rgba"]):
                rel = f"L{li}_F{fi}.png"
                (tmp_dir / rel).write_bytes(
                    encode_rgba_png(parsed["width"], parsed["height"], rgba)
                )
                frame_files.append(rel)
            manifest_layers.append(
                {
                    "name": layer["name"],
                    "opacity": layer["opacity"],
                    "blend": layer["blend"],
                    "visible": layer["visible"],
                    "frames": frame_files,
                }
            )
        manifest = {
            "name": parsed["name"],
            "width": parsed["width"],
            "height": parsed["height"],
            "layers": manifest_layers,
            "durations_ms": parsed["durations_ms"],
            "tags": parsed["tags"],
        }
        manifest_path = tmp_dir / "manifest.json"
        manifest_path.write_text(json.dumps(manifest), encoding="utf-8")
        proc = subprocess.run(
            [binary, "dsl", "decompile", "--layered-json", str(manifest_path)],
            check=False,
            capture_output=True,
            text=True,
        )
        if proc.returncode != 0:
            raise RuntimeError(f"atelier dsl decompile failed: {proc.stderr.strip()}")
        return proc.stdout


def split_dsl_into_four_turns(dsl: str) -> list[tuple[str, str]]:
    """Partition a pruned `A-DSL` program into the 4 canonical Atelier-VL visual turns."""
    lines = [
        ln.strip()
        for ln in dsl.splitlines()
        if ln.strip()
        and not ln.strip().startswith("#")
        and not ln.strip().startswith("@id")
    ]
    turn1_struct: list[str] = []
    turn2_volume: list[str] = []
    turn3_motion: list[str] = []

    for ln in lines:
        verb = ln.split(" ", 1)[0]
        is_multi_frame = (".." in ln and " F" in ln) or any(
            f" F{k}" in ln for k in range(1, 10)
        )
        is_kinematic = (
            any(
                kw in ln for kw in ("particles", "verlet", "rotsprite", "shift", "tag ")
            )
            or verb == "tag"
        )
        if verb in ("new", "pal", "layer", "frame"):
            turn1_struct.append(ln)
        elif is_kinematic or is_multi_frame:
            turn3_motion.append(ln)
        elif verb in ("fx", "dither", "grid"):
            turn2_volume.append(ln)
        else:
            turn1_struct.append(ln)

    # Guarantee non-empty progressive turns when building from tiny single-frame sprites
    if not turn2_volume and len(turn1_struct) > 3:
        turn2_volume.append(turn1_struct.pop())

    turns: list[tuple[str, str]] = [
        (
            "Turn 1 — Lock palette, define semantic layers & timeline, and block in primary silhouettes.",
            "\n".join(turn1_struct),
        )
    ]
    if turn2_volume:
        turns.append(
            (
                "Turn 2 — Establish directional form lighting, dithering, and crisp focal details.",
                "\n".join(turn2_volume),
            )
        )
    if turn3_motion:
        turns.append(
            (
                "Turn 3 — Animate looping multi-frame motion, secondary physics/particles, and frame tags.",
                "\n".join(turn3_motion),
            )
        )
    return turns


def build_sft_records_for_program(
    source_path: Path,
    atelier_bin: str,
    include_corrupt_repair: bool = True,
) -> list[dict[str, Any]]:
    """Build dead-op-pruned 4-turn SFT + surgical corrupt-and-repair records for one asset."""
    ext = source_path.suffix.lower()
    if ext in (".ase", ".aseprite"):
        pruned_dsl = aseprite_to_dsl(source_path, atelier_bin)
    else:
        enc = subprocess.run(
            [atelier_bin, "dsl", "encode", "--prune", "--no-id", str(source_path)],
            check=False,
            capture_output=True,
            text=True,
        )
        if enc.returncode != 0:
            raise RuntimeError(f"encode failed for {source_path}: {enc.stderr.strip()}")
        pruned_dsl = enc.stdout

    score_proc = subprocess.run(
        [atelier_bin, "dsl", "score", "--stdin"],
        input=pruned_dsl,
        check=False,
        capture_output=True,
        text=True,
    )
    if score_proc.returncode != 0:
        raise RuntimeError(
            f"score failed for {source_path}: {score_proc.stderr.strip()}"
        )
    reward = json.loads(score_proc.stdout)

    turns = split_dsl_into_four_turns(pruned_dsl)
    metrics = reward["metrics"]
    messages: list[dict[str, str]] = [
        {
            "role": "system",
            "content": (
                "You are Atelier-VL, a native program-synthesis pixel-art model. "
                "Emit compact, palette-locked, multi-layer A-DSL passes and fix "
                "flagged regions surgically without wiping clean layers."
            ),
        },
        {
            "role": "user",
            "content": (
                f"Create a {metrics['width']}x{metrics['height']} layered pixel-art asset "
                f"named '{source_path.stem}' with {metrics['frames']} frame(s)."
            ),
        },
    ]
    for idx, (observation, code) in enumerate(turns):
        messages.append({"role": "assistant", "content": f"```adsl\n{code}\n```"})
        if idx + 1 < len(turns):
            messages.append(
                {
                    "role": "user",
                    "content": f"[Canvas Observation] {observation}",
                }
            )

    records: list[dict[str, Any]] = [
        {
            "id": f"sft:{source_path.stem}",
            "kind": "multi_turn_construction",
            "source": str(source_path.name),
            "reward": reward["total_reward"],
            "dsl_tokens_est": metrics["dsl_token_estimate"],
            "messages": messages,
        }
    ]

    if include_corrupt_repair:
        flaws = ["orphan_specks"]
        if metrics.get("palette_colors", 0) > 0:
            flaws.append("off_palette")
        if metrics.get("frames", 1) >= 3:
            flaws.append("seam_pop")
        for seed_idx, flaw in enumerate(flaws):
            c_proc = subprocess.run(
                [
                    atelier_bin,
                    "dsl",
                    "corrupt",
                    "--stdin",
                    "--flaw",
                    flaw,
                    "--seed",
                    str(seed_idx + 1),
                ],
                input=pruned_dsl,
                check=False,
                capture_output=True,
                text=True,
            )
            if c_proc.returncode != 0:
                continue
            sample = json.loads(c_proc.stdout)
            if (
                sample["repaired_reward"]["total_reward"]
                <= sample["corrupted_reward"]["total_reward"]
            ):
                continue
            records.append(
                {
                    "id": f"repair:{source_path.stem}:{flaw}",
                    "kind": "corrupt_and_repair",
                    "flaw": flaw,
                    "reward_before": sample["corrupted_reward"]["total_reward"],
                    "reward_after": sample["repaired_reward"]["total_reward"],
                    "messages": [
                        messages[0],
                        {
                            "role": "user",
                            "content": (
                                "Inspect the current A-DSL document and analyzer diagnostic, "
                                "then emit ONLY the minimal surgical A-DSL repair patch.\n\n"
                                f"Current program:\n```adsl\n{sample['corrupted_dsl'].strip()}\n```\n\n"
                                f"Analyzer report:\n```json\n{json.dumps(sample['diagnostic'])}\n```"
                            ),
                        },
                        {
                            "role": "assistant",
                            "content": f"```adsl\n{sample['repair_patch_dsl'].strip()}\n```",
                        },
                    ],
                }
            )

    return records


def score_batch(programs: list[str], atelier_bin: str | None = None) -> dict[str, Any]:
    """Score a batch of `A-DSL` or `.recipe` strings via `atelier dsl score`."""
    binary = resolve_atelier_binary(atelier_bin)
    results = []
    for prog in programs:
        proc = subprocess.run(
            [binary, "dsl", "score", "--stdin"],
            input=prog,
            check=False,
            capture_output=True,
            text=True,
        )
        if proc.returncode in (0, 1) and proc.stdout.strip():
            results.append(json.loads(proc.stdout))
        else:
            results.append(
                {"valid": False, "total_reward": 0.0, "error": proc.stderr.strip()}
            )
    totals = [r.get("total_reward", 0.0) for r in results]
    valid_count = sum(1 for r in results if r.get("valid"))
    mean_reward = round(sum(totals) / len(totals), 4) if totals else 0.0
    max_reward = round(max(totals), 4) if totals else 0.0
    return {
        "count": len(results),
        "valid_count": valid_count,
        "mean_reward": mean_reward,
        "max_reward": max_reward,
        "rollouts": results,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="atelier_vl.py",
        description="Atelier-VL .aseprite decompiler, 4-turn SFT builder, and GRPO reward harness.",
    )
    parser.add_argument(
        "--binary",
        help="Path to `atelier` binary (defaults to ATELIER_BIN / target/release/atelier)",
    )
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_ase = sub.add_parser(
        "aseprite-to-dsl",
        help="Decompile a binary .ase / .aseprite file into multi-layer A-DSL",
    )
    p_ase.add_argument("input", type=Path, help="Input .ase or .aseprite file")
    p_ase.add_argument("--out", type=Path, help="Output .adsl path (stdout if omitted)")

    p_sft = sub.add_parser(
        "build-sft", help="Build 4-turn SFT + corrupt-and-repair JSONL dataset"
    )
    p_sft.add_argument(
        "inputs",
        nargs="+",
        type=Path,
        help="Files or directories of .recipe / .adsl / .aseprite",
    )
    p_sft.add_argument("--out", type=Path, required=True, help="Output .jsonl path")
    p_sft.add_argument(
        "--limit", type=int, default=0, help="Max source assets to process (0 = all)"
    )
    p_sft.add_argument(
        "--no-repair",
        action="store_true",
        help="Skip corrupt-and-repair trajectory synthesis",
    )

    p_score = sub.add_parser(
        "score-batch", help="Score a JSONL or list of A-DSL completions for GRPO/RLVR"
    )
    p_score.add_argument(
        "inputs",
        nargs="+",
        type=Path,
        help="Input .adsl / .recipe files or .jsonl with `dsl` field",
    )

    args = parser.parse_args(argv)
    binary = resolve_atelier_binary(args.binary)

    if args.cmd == "aseprite-to-dsl":
        dsl = aseprite_to_dsl(args.input, binary)
        if args.out:
            args.out.parent.mkdir(parents=True, exist_ok=True)
            args.out.write_text(dsl, encoding="utf-8")
        else:
            sys.stdout.write(dsl)
        return 0

    if args.cmd == "build-sft":
        sources: list[Path] = []
        for item in args.inputs:
            if item.is_dir():
                for ext in ("*.recipe", "*.adsl", "*.aseprite", "*.ase"):
                    sources.extend(sorted(item.rglob(ext)))
            elif item.is_file():
                sources.append(item)
        if args.limit > 0:
            sources = sources[: args.limit]
        args.out.parent.mkdir(parents=True, exist_ok=True)
        total_records = 0
        with args.out.open("w", encoding="utf-8") as handle:
            for src in sources:
                for rec in build_sft_records_for_program(
                    src, binary, include_corrupt_repair=not args.no_repair
                ):
                    handle.write(json.dumps(rec) + "\n")
                    total_records += 1
        print(
            json.dumps(
                {
                    "sources_processed": len(sources),
                    "records_written": total_records,
                    "out": str(args.out),
                }
            )
        )
        return 0

    if args.cmd == "score-batch":
        progs: list[str] = []
        for item in args.inputs:
            if item.suffix.lower() == ".jsonl":
                for line in item.read_text(encoding="utf-8").splitlines():
                    if line.strip():
                        obj = json.loads(line)
                        progs.append(obj["dsl"] if isinstance(obj, dict) else str(obj))
            else:
                progs.append(item.read_text(encoding="utf-8"))
        summary = score_batch(progs, binary)
        print(json.dumps(summary, indent=2))
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
