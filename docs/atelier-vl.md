# `Atelier-VL` & Compact `A-DSL` Guide

Atelier includes a bijective domain-specific language (**`A-DSL`**), a zero-disk in-memory execution and **Verifiable RLVR Reward Engine**, an **inverse-graphics decompiler** (for `.aseprite` files and PNG spritesheets), and a **corrupt-and-repair SFT trajectory generator** for training native program-synthesis pixel-art models (`Atelier-VL`).

## Why Program Synthesis Over Image Diffusion

Raster diffusion models emit flat RGBA bitmaps with inconsistent pixel grids ("mixels"), off-palette anti-aliasing mush, fused backgrounds, and broken frame-to-frame topology. A 4B–8B vision-language model trained to emit `A-DSL` programs produces game-engine-ready assets by construction:

- **Semantic multi-layer separation** (`bg`, `torso`, `flame`, `outline`)
- **100% locked palette compliance** (`0` off-palette or partial-alpha GIF pixels)
- **Deterministic fixed-point motion & particles** (`rotsprite`, `particles`, `verlet`)
- **Surgical localized editability** (*"Fix the region, never wipe the frame"*)

---

## Compact `A-DSL` Grammar

`A-DSL` is strictly bijective with `.recipe` JSONL journals (`parse_journal(dsl_to_recipe(recipe_to_dsl(r))) == parse_journal(r)`). Across all 121 repository showcase recipes (`6.70 MB`), `A-DSL` achieves **2.85× lossless compression** and **4.74× compression** after pixel-preserving dead-op DAG pruning (`--prune`).

```text
new 32 32 torch
pal set #181425 #5a3921 #b86f50 #e85d04 #faa307 #ffba08 #ffffff
layer rename index=0 name=bracket
layer add name=flame
draw L0 F0 rect @box 14,18..17,28 color=1 +fill
fx L0 F0 form form=cylinder-v light_dir=top-left ramp=[0,1,2]
fx L0 F0 outline color=0
frame add copy_from=0 copy_layers=[0] count=9
draw L1 F0..9 particles colors=[6,5,4,3] count=6 kind=flame life=7 radius=2 seed=7 size=3 x=15 y=15
tag 0..9 burn
```

### Shorthand Reference

| Construct | `A-DSL` Form | Equivalent `.recipe` JSON |
| --- | --- | --- |
| Document header | `@id <uuid>` *(optional when authoring)* | Stamps `"doc_id"` on every call |
| Layer & frame locators | `L0 F0` or `L1 F0..9` | `"layer": 0, "frame": 0, "frame_to": 9` |
| Booleans | `+fill`, `+erase`, `-aa` | `"fill": true`, `"erase": true`, `"aa": false` |
| Bounding box / line | `@box x0,y0..x1,y1` | `"x0": ..., "y0": ..., "x1": ..., "y1": ...` |
| Ellipse | `@oval cx,cy,rx,ry` | `"cx": ..., "cy": ..., "rx": ..., "ry": ...` |
| Point list | `@pts x0,y0;x1,y1;...` | `"points": [[x0, y0], [x1, y1], ...]` |
| Region rectangle | `@rect x0,y0,x1,y1` | `"rect": [x0, y0, x1, y1]` |
| Declarative grid + RLE | `grid L0 F0 @11,28 K:0 \| K~10~/..K~6~..` | `doc_paint_grid` with `~count~` run-length encoding (`>= 5`) |

---

## `atelier dsl` CLI Commands

```bash
# 1. Transpile a .recipe (or stored document short-ID) to A-DSL with dead-op pruning:
atelier dsl encode showcase/projects/physics-fight/duel.recipe --prune --no-id --out duel.adsl

# 2. Decode A-DSL back to canonical .recipe JSONL (or replay .adsl directly!):
atelier dsl decode duel.adsl --out duel.recipe
atelier replay duel.adsl --export duel.gif --scale 4

# 3. Score a rollout in <2ms purely in RAM (zero disk writes / fsync):
atelier dsl score sprite.adsl --width 32 --height 32 --frames 10 --require-palette

# 4. Inverse-graphics decompile a PNG or spritesheet into pixel-exact A-DSL:
atelier dsl decompile knight_strip.png --tile-w 32 --tile-h 32 --out knight.adsl

# 5. Synthesize a verified corrupt-and-repair training pair:
atelier dsl corrupt sprite.adsl --flaw pillow_shading --seed 42
```

---

## Dataset Bootstrapping & Verifiable GRPO (`tools/atelier_vl.py`)

`tools/atelier_vl.py` provides a zero-dependency Python 3 stdlib pipeline for `.aseprite` ingestion, 4-turn multimodal SFT generation, and batch RLVR scoring:

```bash
# Convert a multi-layer animated .aseprite file (linked cels, tags, palettes) to A-DSL:
python3 tools/atelier_vl.py aseprite-to-dsl hero.aseprite --out hero.adsl

# Build a 4-turn SFT + surgical corrupt-and-repair JSONL dataset from a corpus:
python3 tools/atelier_vl.py build-sft showcase/runs --limit 50 --out data/atelier_vl_sft.jsonl

# Batch-score candidate GRPO completions:
python3 tools/atelier_vl.py score-batch rollouts.jsonl
```

### 5-Component Verifiable Reward Breakdown (`atelier_studio::rlvr`)

Every rollout is executed in RAM by `MemorySession` and scored deterministically:

1. **`r_exec` (Hard Gate)**: Parses and executes cleanly, `0` off-palette pixels, target dimensions/frame count, and healthy silhouette `fill_ratio`.
2. **`r_craft` (Visual Craft)**: Value contrast (`>= 0.25`), non-soup value grouping, directional form lighting (`pillow_forms == 0`), coherent multi-form light azimuth, and low jaggies/stray orphans.
3. **`r_struct` (Anti-Collapse)**: Multi-layer semantic decomposition, static-vs-moving layer motion isolation, high `opaque_pixels / dsl_tokens` compression, and zero `clear_cel` wipe-thrashing.
4. **`r_anim` (Temporal & Physics)**: Non-zero frame-to-frame motion, smooth loop wrap (`wrap_vs_typical <= 1.45`), and frame-to-frame mass conservation (`volume_cv <= 0.18`).
5. **`r_sem` (Inverse-Graphics Fidelity)**: Optional sub-millisecond `0.55 * silhouette_iou + 0.45 * OKLab_similarity` against a target reference PNG.
