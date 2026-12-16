# Build and import game assets

[Getting started](getting-started.md) · [Running Atelier](running.md) · [Development](development.md)

These commands are available in the development checkout. From the repository root, run `cargo build --locked -p atelier` and use `./target/debug/atelier` in place of `atelier` below. They also work with `--no-default-features`.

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

## Import existing art

```sh
atelier import docs/examples/generated/coin.aseprite --name coin
atelier import docs/examples/generated/coin.gif --name coin-gif
atelier import docs/examples/generated/spark.apng --name spark-animation
atelier library verify
```

Each import creates a new document and prints its ID. Use `--json` for dimensions, frame and layer counts, palette size, warnings and the ID. The source file stays untouched. Use `--home DIR` to select a store.

### Slice a PNG sheet

By default a static PNG becomes one frame. Preview the grid before storing a sheet. Give each preview a new filename.

```sh
atelier import docs/examples/generated/spark.png --auto --preview target/spark-grid.png
atelier import docs/examples/generated/spark.png --tile-w 8 --tile-h 8 --duration-ms 100 --name spark-grid
atelier export spark-grid target/spark-grid.recipe
```

`--auto` looks for regular transparent gutters or a strip of square frames. The preview keeps the original grid layout with gray lines between frames. Add `--json` to read `grid.columns` and `grid.rows`. Check the result because a transparent area inside a sprite can resemble a gutter. For ambiguous layouts, specify both dimensions. Cells must divide the image evenly and are read left to right, then top to bottom.

To remove a flat background, pass `--transparent '#ff00ff'`. This clears **every** exact RGB match, including matching pixels inside the subject. The default preserves the original colours. An image with up to 256 distinct visible colours gets a palette when it has none. Images with more colours keep their pixels without palette reduction.

### What survives conversion

- **Aseprite** imports RGB, grayscale and indexed image layers with supported blends, visibility, opacity, timing, palette and tags. Linked cels become independently editable pixels. Groups are flattened into layer order. Check warnings for unsupported blending, clipped pixels or skipped metadata. Tilemap layers are unsupported.
- **GIF and APNG** import the displayed animation as one layer after compositing partial frames. Frame delays are rounded to milliseconds.
- **Portable recipes** contain the operations and pixel data needed to replay the import without the original file. Keep the original if you need format-specific features.

Inputs are limited to 64 MiB, 4096 frames, 4096 pixels per frame dimension and the editor's aggregate decoded pixel budget. An import that would exceed the 64 MiB or 100,000-operation recipe limit fails before committing a document.
