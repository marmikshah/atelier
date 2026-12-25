# Changelog

All notable changes to Atelier are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.6.0] - 2026-12-25

Watch an agent draw in VS Code, pin a frame sequence and compare the next edit against it. Install `atelier-preview.vsix` from [GitHub Releases](https://github.com/marmikshah/atelier/releases) to get Atelier Sprite Preview 0.4.3. It updates the existing extension in place.

### Added

- [Play packed atlases](integrations/vscode/README.md#play-a-packed-atlas) without a CLI. Use a local binary or Docker to preview unsaved source files and [follow live documents](integrations/vscode/README.md#watch-an-agent-work).
- [Compare two animations](integrations/vscode/README.md#compare-two-animations) on a shared timeline and highlight changed pixels. Offline reports use the same playback rules.
- [Animate from keyframes](docs/running.md#animate-from-keyframes) with looping tracks, gravity and spring follow-through. Build from source with `--features motion` to enable `repeat.motion` and the `atelier-motion` agent guide. Exported recipes replay on standard builds.
- Run [visual regression benchmarks](tools/visuals/README.md) from a checkout with `python3 tools/visual_bench.py --out target/visual-bench`. The offline report shows timing changes, clip changes and pixel differences.

### Changed

- The [native installers](docs/running.md#agent-skills) now preserve existing MCP registrations, including compact mode, custom library paths and HTTP settings. They add missing registrations and refresh skills. To replace a registration deliberately, run `atelier connect` with the client name.
- Live preview reads metadata only for the requested page when listing documents by ID. Following a known document now looks it up directly.

### Fixed

- Rebuild existing atlases with `atelier build` or rerun `atelier pack` to give zero-duration frames a 1 ms playback hold. Source timing stays unchanged. Unity now accepts the full range of positive atlas durations.
- Comparisons distinguish repeated clip names and keep playback and seeking in sync across unequal loops. VS Code honours long frame holds at every speed.
- Scoring, replay and packing agree on layer counts and UTF-8 name limits. An invalid layer edit leaves the existing layers and pixels intact.
- Native VS Code live sessions use stdio even when the parent process has `ATELIER_HTTP` set. Windows agent setup recognises npm launchers.

## [0.5.0] - 2026-12-17

Build game assets from source and review changes before they reach your game. To try the [Godot starter](docs/assets.md#build-a-game-atlas-with-one-command), run `atelier init --template godot` in an empty folder, then `atelier build`. Open `generated/coin.tres` in Godot or inspect the packed atlas in `generated/items.json`.

### Added

- [Project builds](docs/assets.md#build-a-project) with a versioned `atelier.toml`, incremental rendering, watch mode and JSON build reports.
- [Texture atlas packing](docs/assets.md#pack-texture-atlases) with bounded pages, transparent trimming, edge extrusion and duplicate-frame reuse.
- [Native import](docs/assets.md#import-existing-art) for Aseprite files, PNG grids, GIFs and APNGs. Imports produce editable documents and portable recipes in both editor builds.
- [Project checks](docs/assets.md#check-a-project-before-shipping) with `atelier check` for export errors, texture limits and palette budgets. Build named palette variants and atlases from the same manifest.
- [Sprite comparisons](docs/assets.md#compare-two-renders) with `atelier diff` for pixels, frame timing and clip playback. [Review artwork in a pull request](docs/assets.md#review-artwork-in-a-pull-request) with an offline comparison report.
- Step through recipes and A-DSL with [`atelier replay --debug`](docs/running.md#debug-one-operation). Preview an editing pass without saving it using `atelier apply --dry-run` or `dry_run` in MCP `doc_apply`.
- [Frame data](docs/assets.md#author-game-data) for pivots, sockets, collision boxes and events. [Compose characters](docs/assets.md#compose-a-character) from animated parts and [generate connected tiles and Tiled maps](docs/assets.md#paint-a-level-with-connected-tiles) from text grids.
- A [VS Code preview](integrations/vscode/README.md) with timeline scrubbing and onion skinning, plus integrations and examples for [Godot](integrations/godot/README.md), [Unity](integrations/unity/README.md), [Bevy](integrations/bevy/README.md) and [TypeScript](integrations/typescript/README.md).

### Fixed

- A-DSL boolean flags survive a round trip without being misread as canvas dimensions.
- Container builds include the source files embedded by the Godot starter. CI builds the starter inside the image on every non-draft pull request, including stacked changes.

## [0.4.0] - 2026-12-12

### Added

- Run `atelier demo` for an offline wizard cat, torch, potion or train. Each example saves a GIF, recipe and editable document. Try `atelier demo torch --palette blue-fire`.
- [Remix any of the 130 gallery animations](https://marmikshah.github.io/atelier/remix.html). Inspect frames, adjust the palette, hide layers, change the speed and save a GIF or editable recipe in your browser. The gallery includes ten new GPT-6.3 Astra runs at xhigh.
- Use `new`, `list`, `preview`, `export` and `doctor` for common tasks. Follow edits from a local, read-only browser view with `atelier preview NAME --watch`.
- Request a pixel grid, frame diff, palette counts and motion audit alongside the contact sheet in one `doc_apply` pass. A failed inspection rolls the pass back.
- The release pipeline runs the quick start and every gallery recipe with the packaged Linux binary and checks public downloads against the tested files.
- **MCP Prompts, MCP Resources & `atelier-font` skill**: exposed all four bundled skills (`atelier-sprite`, `atelier-scene`, `atelier-review`, and the new `atelier-font` bitmap-font guide) as parameterized MCP Prompts and `atelier://skills/*` Resources, alongside live `atelier://documents/{doc_id}/{info,recipe,preview.png}` inspection with 8-character short-UUID prefix expansion.
- **Multi-client `atelier connect` & CLI ergonomics**: extended `atelier connect`, `atelier skills install`, and `atelier uninstall` to Cursor, Gemini CLI / Antigravity, Claude Desktop, Windsurf, and Zed; added `atelier completions <bash|zsh|fish>`, `atelier tools --json`, `atelier library --json`, `atelier status --json`, `atelier replay --color`, short-UUID resolution across `library pack`/`reset` and `replay`, and `--help` exit `0` across every subcommand.
- **Cross-platform Windows, *BSD & FUSE/NFS portability**: added Win32 `MoveFileExW` and POSIX `hard_link` create-only archive renames, a crash-journaled directory swap fallback with automatic roll-forward recovery when `RENAME_EXCHANGE` / `RENAME_SWAP` is unavailable, architecture-aware `O_NOFOLLOW`, `Studio::create_document` for direct Rust embedders, and workspace-wide Clippy/Rust lints.
- **Deterministic fixed-point motion, particles & craft primitives**: added Q16.16 fixed-point `doc_fx op=rotsprite` (8× EPX clean-edge pivot rotation from `source_frame`, plus area-conserving `squash` & stretch), loop-periodic 1-bit-GIF-safe `doc_draw op=particles` (`flame`, `burst`, `fountain`, `rise`, `drift`), `doc_draw op=verlet` secondary-motion chains, loop-exact `repeat.curves` (`sine_loop`, `cosine_loop`, `parabola_bounce`, `triangle_loop`, `spring_recoil`) and `repeat.values` in `doc_apply`, integer palette indices across all colour fields, universal `clip_to_opaque`/`clip_layer` alpha-locking, selective `copy_layers` on `doc_frame`, even-canvas `center`/`center_y` symmetry, and cross-layer `source_layers` group `outline`/`drop_shadow`/`shade`/`form`.
- **`Atelier-VL` compact `A-DSL`, zero-disk RLVR harness & inverse-graphics pipeline**: added bijective `atelier_studio::dsl` transpiler (`2.85×` lossless compression in the original benchmark, `4.74×` with pixel-preserving dead-op DAG pruning), zero-disk in-memory `MemorySession` + 5-component Verifiable RLVR Reward Engine (`atelier_studio::rlvr`), coarse-to-fine spritesheet/layered inverse-graphics decompiler and 4-flaw corrupt-and-repair generator (`atelier_studio::decompile`), `atelier dsl <encode|decode|score|decompile|corrupt>` CLI + native `.adsl` support in `atelier replay`, and `tools/atelier_vl.py` (with spec-compliant binary `.aseprite` parser, 4-turn SFT JSONL builder, and batch GRPO scorer).
- **Native `.aseprite` & Godot 4 `.tres` exports, Windows release installer & continuous fuzzing**: added `doc_export op=aseprite` (32-bit RGBA `.aseprite` binary export preserving layers, blend modes, locked palettes, frame tags, and automatic Linked-Cel deduplication), `doc_export op=sheet meta=godot` (Godot 4 `SpriteFrames` `.tres` resource sidecars), prebuilt `x86_64-pc-windows-msvc` `.zip` release artifacts with `install.ps1` SHA-256/healthcheck installer, and standalone `cargo-fuzz` targets (`fuzz/`) with scheduled `.github/workflows/fuzz.yml`.

### Changed

- **Replay output** is concise by default. Use `--verbose` for the previous per-step output or `--json` for scripts.
- The CLI still ships with all research commands. Library users of the decompiler and scoring harness should enable the `research` feature on `atelier-studio`.
- **In-memory batching & replay**: consecutive `doc_draw`, `doc_fx`, and `doc_paint_grid` operations share one loaded document in memory across `doc_apply` and `atelier replay`, and transaction commits skip `fsync` on unchanged hard-linked cels and checkpoints.
- **Partial frame decoding in analysis tools**: `doc_frame_diff`, `doc_palette op=report`, and `doc_anim_audit` load only the required metadata or target frames via `AnalysisDocument`.
- **MCP tool annotations**: visual inspection tools (`doc_look`, `doc_frame_diff`, `doc_seam_report`) and journaled canvas edits now advertise `destructiveHint: false`, reserving `destructiveHint: true` for `delete_doc`, `doc_checkpoint`, and `doc_export`.

### Security
- Bounded point-list lengths (`MAX_OPERATION_POINTS = 4096`, `MAX_BEZIER_POINTS = 32`) and allocation-free de Casteljau reduction to prevent high-degree Bezier CPU/memory DoS.
- Hardened HTTP MCP transport: rejected directory/root `out_path` escapes (`"."`), added loopback `Origin` header validation against cross-origin browser requests, switched bearer token comparison to constant-time byte matching, sanitized `x-atelier-caller`, and added `SIGTERM` graceful shutdown for containers and `systemd`.
- Widened coordinate offset arithmetic to 64-bit integers across `drop_shadow`, `paint_grid`, `text`, `composite`, and cel positioning, and eliminated silent cleanup error swallowing in checkpoint pruning and reference removal.

## [0.3.0] - 2026-12-07

### Added

- **Batched editing passes (`atelier apply` / MCP `doc_apply`)**: commit up to 256 expanded edits in one atomic generation with per-iteration `repeat` stepping and an optional inline contact-sheet preview.
- **Compact MCP discovery (`--compact` & `tool_help`)**: advertise 7 core authoring tools (`<= 7 KiB`) and fetch full JSON schemas on demand.
- **Portable document archives & store verification**: `atelier library pack`, `atelier library unpack`, `atelier library verify [--json]`, and `atelier library reset` for damaged documents, plus `expected_revision` optimistic concurrency guards.
- **Replay GIF export scaling**: `atelier replay --export FILE.gif [--scale N]` and standalone project showcases (*The Saffron Line* and *Physics Fight*).
- **Website homepage, static guides & social cards**: dedicated editor homepage with one-click install command, zero-JS static HTML guides compiled from repository Markdown, and `1200×630` OpenGraph / X Card previews.
## [0.2.0] - 2026-11-30

### Added
- Static TrueType (`.ttf`) pixel-font authoring and export (`doc_font` and `doc_export op=font`), validated independently via `ttf-parser` and `ab_glyph`.
- Published Alpine container image (`ghcr.io/marmikshah/atelier`) and MCP Registry manifest (`server.json`).
- Expanded the 10-task model showcase with GPT-6.2 Sol/Astra and Gemini 4 Neon/Carbon runs.

## [0.1.0] - 2026-11-18

### Added
- Initial release of Atelier: offline, headless pixel-art editor with unified CLI (`atelier call`, `atelier replay`, `atelier library`, `atelier connect`, `atelier skills`, `atelier uninstall`) and MCP server (stdio and Streamable HTTP).
- Layered, animated document model (`atelier-core`) with OKLab colour science, procedural FX, canvas critique/animation audits (`atelier-studio`), and byte-for-byte deterministic showcase replays.
