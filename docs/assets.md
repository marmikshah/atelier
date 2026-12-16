# Build game assets

[Getting started](getting-started.md) · [Running Atelier](running.md) · [Development](development.md)

The build command is available in the development checkout. From the repository root, run `cargo build --locked -p atelier` and use `./target/debug/atelier` in place of `atelier` below. It also works with `--no-default-features`.

## Build a project

Try the [included manifest](examples/atelier.toml) from the repository root.

```sh
atelier build --manifest-path docs/examples/atelier.toml
atelier build --manifest-path docs/examples/atelier.toml --json
atelier build --manifest-path docs/examples/atelier.toml --watch
```

The first run writes `docs/examples/generated/`. Open `coin.gif` and `spark.apng`, or load `coin.tres` alongside `coin.png` in a Godot 4 project. The second run should report both assets in `skipped`. With the watcher running, change `#ffdd63` in [coin.adsl](examples/coin.adsl) and save. Only the coin should rebuild. Press Ctrl+C to stop watching.

For your own game, put `atelier.toml` at the project root and run `atelier build` there. This example assumes you have a torch recipe under `art/`.

```toml
version = 1

[project]
output = "game/generated"

[[assets]]
name = "torch"
source = "art/torch.recipe"
export = ["godot", "gif"]
scale = 1
```

Add an `[[assets]]` table for each asset. A source can be a complete newline-terminated `.recipe`, a compact `.adsl` program or a JSON editing pass starting with `doc_new`. Builds run in temporary stores and leave your library alone.

| Export | Files for `torch` |
| --- | --- |
| `godot` | `torch.png` and a Godot 4 `SpriteFrames` resource named `torch.tres` |
| `spritesheet` | `torch.png` and `torch.json` with frame rectangles, durations and tags |
| `png` | `torch.png` with the first frame |
| `gif`, `apng` | `torch.gif`, `torch.apng` with the full animation |
| `aseprite` | `torch.aseprite` with layers, cels and tags at native resolution |
| `font` | `torch.ttf` for a document with [font metadata](running.md#agent-skills) |

Scale defaults to 1 and accepts integers through 16. It applies to image exports. Choose one PNG-producing format per asset. To generate two different sheets from one source, give each its own asset name.

Use relative paths within the project, without symlinks or `..`. Keep source files outside the output directory. Use a unique name containing letters, digits, dots, underscores or hyphens. Atelier checks filenames case-insensitively and rejects collisions before rendering.

### Builds in CI

```sh
atelier build --release --json
```

Here `--release` forces a fresh render of every asset. The command only writes local files. A successful JSON report contains `built`, `skipped` and `output`. A build error prints a diagnostic and returns a nonzero exit status.

Normal builds compare the source, settings, renderer version and output hashes. Editing or deleting a generated file causes it to be recreated on the next build. Watch mode monitors the manifest and declared sources. Fix a syntax error and save again to resume. A failed render leaves the last working files available.

Use a dedicated output directory on a filesystem with hard links and ignore it in Git. Atelier keeps a hidden inventory and lock there. It stages the requested files together, refuses to overwrite untracked files and rolls back ordinary publication failures. A successful build retires obsolete outputs only when their hashes still match. Keep the inventory alongside the files or rebuild into an empty directory.
