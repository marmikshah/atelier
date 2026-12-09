"""Tests for tools/atelier_vl.py (.aseprite binary parser, 4-turn SFT builder, and GRPO scorer)."""

from __future__ import annotations

import json
from pathlib import Path
import struct
import tempfile
import unittest
import zlib

from tools import atelier_vl


def _ase_string(text: str) -> bytes:
    raw = text.encode("utf-8")
    return struct.pack("<H", len(raw)) + raw


def _ase_chunk(chunk_type: int, payload: bytes) -> bytes:
    return struct.pack("<IH", 6 + len(payload), chunk_type) + payload


def _build_synthetic_indexed_aseprite() -> bytes:
    """Build a spec-compliant 8x8, 3-frame, 2-layer 8-bit Indexed .aseprite file with:
    - Palette chunk (0x2019)
    - 2 Layer chunks (0x2004: 'bg' + 'gem')
    - Tags chunk (0x2018: 'gleam' 0..2 pingpong)
    - Frame 0: zlib-compressed cels on layer 0 and layer 1
    - Frame 1: linked cel (type 1 -> frame 0) on layer 0 + shifted zlib cel on layer 1
    - Frame 2: linked cel (type 1 -> frame 0) on layer 0 + linked cel (type 1 -> frame 0) on layer 1
    """
    w, h, num_frames = 8, 8, 3
    transparent_idx = 0

    # Palette chunk (indices 0..3): 0=transparent, 1=#181425, 2=#3a86ff, 3=#ffbe0b
    pal_entries = [
        (0, 0, 0, 0),
        (0x18, 0x14, 0x25, 255),
        (0x3A, 0x86, 0xFF, 255),
        (0xFF, 0xBE, 0x0B, 255),
    ]
    pal_payload = bytearray(
        struct.pack("<III8s", len(pal_entries), 0, len(pal_entries) - 1, b"\x00" * 8)
    )
    for r, g, b, a in pal_entries:
        pal_payload.extend(struct.pack("<HBBBB", 0, r, g, b, a))
    c_pal = _ase_chunk(atelier_vl.CHUNK_PALETTE, bytes(pal_payload))

    def layer_chunk(name: str) -> bytes:
        # flags=1 (visible), type=0 (normal), child=0, dw=0, dh=0, blend=0, opacity=255, res=3B
        hdr = struct.pack("<HHHHHHB3s", 1, 0, 0, 0, 0, 0, 255, b"\x00\x00\x00")
        return _ase_chunk(atelier_vl.CHUNK_LAYER, hdr + _ase_string(name))

    c_l0 = layer_chunk("bg")
    c_l1 = layer_chunk("gem")

    # Tags chunk: 1 tag 'gleam' 0..2 direction=2 (pingpong)
    tag_hdr = struct.pack("<H8s", 1, b"\x00" * 8)
    tag_entry = struct.pack("<HHB12s", 0, 2, 2, b"\x00" * 12) + _ase_string("gleam")
    c_tags = _ase_chunk(atelier_vl.CHUNK_TAGS, tag_hdr + tag_entry)

    def compressed_cel(
        layer_idx: int, x: int, y: int, cw: int, ch: int, pixels: bytes
    ) -> bytes:
        hdr = struct.pack("<HhhBH7sHH", layer_idx, x, y, 255, 2, b"\x00" * 7, cw, ch)
        return _ase_chunk(atelier_vl.CHUNK_CEL, hdr + zlib.compress(pixels))

    def linked_cel(layer_idx: int, target_frame: int) -> bytes:
        hdr = struct.pack(
            "<HhhBH7sH", layer_idx, 0, 0, 255, 1, b"\x00" * 7, target_frame
        )
        return _ase_chunk(atelier_vl.CHUNK_CEL, hdr)

    # Layer 0 ('bg'): solid 8x2 floor bar of palette index 1 at y=6
    bg_cel_f0 = compressed_cel(0, 0, 6, 8, 2, bytes([1] * 16))
    # Layer 1 ('gem'): 4x4 gem block of index 2 with index 3 sparkle in centre
    gem_pixels = bytes(
        [
            2,
            2,
            2,
            2,
            2,
            3,
            3,
            2,
            2,
            3,
            2,
            2,
            2,
            2,
            2,
            2,
        ]
    )
    gem_cel_f0 = compressed_cel(1, 2, 1, 4, 4, gem_pixels)
    gem_cel_f1 = compressed_cel(1, 2, 2, 4, 4, gem_pixels)

    def pack_frame(duration_ms: int, chunks: list[bytes]) -> bytes:
        body = b"".join(chunks)
        return (
            struct.pack(
                "<IHHH2sI",
                16 + len(body),
                atelier_vl.ASE_FRAME_MAGIC,
                len(chunks),
                duration_ms,
                b"\x00\x00",
                len(chunks),
            )
            + body
        )

    f0 = pack_frame(90, [c_pal, c_l0, c_l1, c_tags, bg_cel_f0, gem_cel_f0])
    f1 = pack_frame(90, [linked_cel(0, 0), gem_cel_f1])
    f2 = pack_frame(120, [linked_cel(0, 0), linked_cel(1, 0)])
    frames_blob = f0 + f1 + f2

    header = bytearray(128)
    struct.pack_into(
        "<IHHHHHIH",
        header,
        0,
        128 + len(frames_blob),
        atelier_vl.ASE_FILE_MAGIC,
        num_frames,
        w,
        h,
        8,  # 8-bit Indexed
        1,
        90,
    )
    header[28] = transparent_idx
    return bytes(header) + frames_blob


class AtelierVlTests(unittest.TestCase):
    def test_aseprite_binary_parser_handles_indexed_palette_linked_cels_and_tags(
        self,
    ) -> None:
        blob = _build_synthetic_indexed_aseprite()
        parsed = atelier_vl.parse_aseprite_bytes(blob, default_name="crystal")
        self.assertEqual(parsed["width"], 8)
        self.assertEqual(parsed["height"], 8)
        self.assertEqual(parsed["durations_ms"], [90, 90, 120])
        self.assertEqual([l["name"] for l in parsed["layers"]], ["bg", "gem"])
        self.assertEqual(
            parsed["tags"],
            [{"name": "gleam", "from": 0, "to": 2, "direction": "pingpong"}],
        )
        # Linked cel on layer 0 frames 1 and 2 equals frame 0 byte-for-byte
        bg_frames = parsed["layers"][0]["frames_rgba"]
        self.assertEqual(bg_frames[0], bg_frames[1])
        self.assertEqual(bg_frames[0], bg_frames[2])

    def test_aseprite_decompile_4_turn_sft_and_batch_rlvr_scoring(self) -> None:
        binary = atelier_vl.resolve_atelier_binary()
        blob = _build_synthetic_indexed_aseprite()
        with tempfile.TemporaryDirectory(prefix="test-atelier-vl-") as tmp:
            root = Path(tmp)
            ase_file = root / "crystal.aseprite"
            ase_file.write_bytes(blob)

            # 1. `.aseprite` -> structured multi-layer `A-DSL`
            dsl = atelier_vl.aseprite_to_dsl(ase_file, binary)
            self.assertIn("new 8 8 crystal", dsl)
            self.assertIn("layer rename index=0 name=bg", dsl)
            self.assertIn("layer add name=gem", dsl)
            self.assertIn("tag 0..2 gleam direction=pingpong", dsl)
            # Ranged deduplication merged linked floor cels into F0..2!
            self.assertIn("F0..2", dsl)

            # 2. `build-sft` generates multi-turn construction + verified corrupt-and-repair records
            sft_jsonl = root / "sft.jsonl"
            rc = atelier_vl.main(
                [
                    "--binary",
                    binary,
                    "build-sft",
                    str(ase_file),
                    "--out",
                    str(sft_jsonl),
                ]
            )
            self.assertEqual(rc, 0)
            records = [
                json.loads(line)
                for line in sft_jsonl.read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
            kinds = {r["kind"] for r in records}
            self.assertIn("multi_turn_construction", kinds)
            self.assertIn("corrupt_and_repair", kinds)
            for rec in records:
                if rec["kind"] == "corrupt_and_repair":
                    self.assertGreater(rec["reward_after"], rec["reward_before"])

            # 3. `score-batch` evaluates candidate completions cleanly
            bad_dsl = "new 8 8 empty\n"
            summary = atelier_vl.score_batch([dsl, bad_dsl], binary)
            self.assertEqual(summary["count"], 2)
            self.assertEqual(summary["valid_count"], 2)
            self.assertGreater(summary["rollouts"][0]["total_reward"], 0.5)
            self.assertEqual(summary["rollouts"][1]["total_reward"], 0.0)

            # 4. Replay the A-DSL into a store, then verify native `doc_export op=aseprite`
            #    (including automatic Linked-Cel deduplication!) and `meta=godot` (.tres) round-trip!
            adsl_path = root / "crystal.adsl"
            adsl_path.write_text(dsl, encoding="utf-8")
            home_dir = root / "home"
            import subprocess

            rep = subprocess.run(
                [binary, "replay", str(adsl_path), "--home", str(home_dir)],
                check=True,
                capture_output=True,
                text=True,
            )
            self.assertEqual(rep.returncode, 0)
            lib = subprocess.run(
                [binary, "library", "--json", "--home", str(home_dir)],
                check=True,
                capture_output=True,
                text=True,
            )
            doc_id = json.loads(lib.stdout)["documents"][0]["doc_id"][:8]

            exported_ase = root / "roundtrip.aseprite"
            exp_ase = subprocess.run(
                [
                    binary,
                    "call",
                    "doc_export",
                    json.dumps(
                        {
                            "doc_id": doc_id,
                            "op": "aseprite",
                            "out_path": str(exported_ase),
                        }
                    ),
                    "--home",
                    str(home_dir),
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            ase_report = json.loads(exp_ase.stdout)
            self.assertEqual(ase_report["format"], "aseprite")
            self.assertGreaterEqual(ase_report["linked_cels"], 2)

            reparsed = atelier_vl.parse_aseprite_bytes(
                exported_ase.read_bytes(), default_name="rt"
            )
            self.assertEqual([l["name"] for l in reparsed["layers"]], ["bg", "gem"])
            self.assertEqual(
                reparsed["tags"],
                [{"name": "gleam", "from": 0, "to": 2, "direction": "pingpong"}],
            )
            self.assertEqual(
                reparsed["layers"][0]["frames_rgba"][0],
                reparsed["layers"][0]["frames_rgba"][2],
            )

            sheet_png = root / "godot_sheet.png"
            exp_godot = subprocess.run(
                [
                    binary,
                    "call",
                    "doc_export",
                    json.dumps(
                        {
                            "doc_id": doc_id,
                            "op": "sheet",
                            "meta": "godot",
                            "scale": 1,
                            "out_path": str(sheet_png),
                        }
                    ),
                    "--home",
                    str(home_dir),
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            godot_report = json.loads(exp_godot.stdout)
            self.assertEqual(godot_report["meta_format"], "godot")
            tres_text = (root / "godot_sheet.tres").read_text(encoding="utf-8")
            self.assertIn('[gd_resource type="SpriteFrames"', tres_text)
            self.assertIn('&"gleam"', tres_text)


if __name__ == "__main__":
    unittest.main()
