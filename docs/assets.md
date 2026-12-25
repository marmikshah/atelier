# Build, pack and import game assets

[Getting started](getting-started.md) · [Running Atelier](running.md) · [Development](development.md)

Use [Atelier 0.5.0 or later](../README.md#install). The [Godot starter](#build-a-game-atlas-with-one-command) works in an empty folder. Run examples that use `docs/examples/` from the repository root. These commands also work in builds made with `--no-default-features`.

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

### Named palette variants

Try `atelier build --manifest-path docs/examples/variants.toml --json`. The [variant manifest](examples/variants.toml) builds gold and silver from a single [coin animation](examples/coin.adsl). Both keep their animation timing and layered Aseprite output.

```toml
[palettes.silver]
"#ffdd63" = "#bfcee5"
"#fff3b0" = "#f1f9ff"

[[assets]]
name = "silver"
source = "coin.adsl"
palette = "silver"
export = ["gif", "aseprite"]
```

Add these tables to a version 1 manifest. The asset name gives the file stem, here `silver.gif` and `silver.aseprite`. Omit `palette` to render the original. Each named table maps 1 to 256 exact `#rrggbb` values. Substitutions run simultaneously across layers and stored swatches so colours can trade places. Alpha is preserved. Unknown names, duplicate source colours and malformed entries fail before rendering.

Change one silver swatch with `--watch` running. Only assets using that map rebuild. Editing `coin.adsl` invalidates both variants.

### Build a game atlas with one command

In an empty folder, try the [Godot starter](examples/game.toml).

```sh
atelier init --template godot
atelier build --watch
```

The template writes three new files beside the local store. It refuses to overwrite existing sources. Open `generated/coin.tres` and `generated/silver.tres` in Godot or load `generated/items.json` and its numbered PNG pages with an [engine integration](../integrations/fixtures/README.md). Edit the silver swatches in `atelier.toml` to rebuild just the silver sprite and its atlas. The watcher regenerates files on disk. Packed assets may need reimporting in your engine.

Add an `[[atlases]]` table for each atlas. For example, append this table to the two-asset example manifest.

```toml
[[atlases]]
name = "items"
assets = ["coin", "spark"]
max_size = 256
padding = 1
extrude = 1
trim = true
deduplicate = true
```

Members refer to distinct asset names. Each atlas uses the original frame sizes, timing, tags and selected palettes. Asset export scale only changes the individual exports. Atlas settings use the [pack options](#pack-texture-atlases) with underscores, including `power_of_two`. The build packs one animation per asset in name order. This avoids duplicate stems from scanning a folder of GIFs, sheets and Aseprite files.

Build reports list atlases alongside individual assets. Give them unique names and keep page filenames free. A missing page triggers a repack. All exports and atlases publish in one transaction. An invalid input or a sprite that cannot fit on a page leaves the last working files in place.

### Builds in CI

```sh
atelier build --release --json
```

Here `--release` forces a fresh render of every asset. The command only writes local files. A successful JSON report contains `built`, `skipped` and `output`. A build error prints a diagnostic and returns a nonzero exit status.

Normal builds compare the source, settings, renderer version and output hashes. Editing or deleting a generated file causes it to be recreated on the next build. Watch mode monitors the manifest and declared sources. Fix a syntax error and save again to resume. A failed render leaves the last working files available.

Use a dedicated output directory on a filesystem with hard links and ignore it in Git. Atelier keeps a hidden inventory and lock there. It stages the requested files together, refuses to overwrite untracked files and rolls back ordinary publication failures. A successful build retires obsolete outputs only when their hashes still match. Keep the inventory alongside the files or rebuild into an empty directory.

## Pack texture atlases

Pack the two example animations into a texture for your renderer.

```sh
atelier pack docs/examples/coin.adsl docs/examples/spark.json --out target/game/items --max-size 2048 --padding 2 --extrude 1 --trim --deduplicate
```

This writes `items.json` and numbered pages starting with `items-0.png`. Give `--out` a filename stem. Pass multiple input files or a directory. Directory scans include immediate `.recipe`, `.adsl`, PNG, GIF, APNG and Aseprite files. List JSON passes explicitly. Each input needs a unique file stem. A static PNG is one frame. To split a PNG grid, import it and export the resulting recipe first.

| Option | Behavior |
| --- | --- |
| `--max-size N` | Bound both page dimensions, including borders. Defaults to 2048 and accepts 1 through 8192. |
| `--padding N` | Leave N transparent pixels on each side of a frame. |
| `--extrude N` | Repeat the edge pixels N times between the content and the padding. |
| `--trim` | Crop transparent margins and retain the original drawing offset. A fully transparent frame occupies a single transparent pixel. |
| `--deduplicate` | Reuse identical pixel rectangles. Each frame keeps its own offset and duration. |
| `--power-of-two` | Round each page dimension up to a power of two within the size limit. |
| `--json` | Print the index path, sprite and frame counts, and page sizes. |

Padding and extrusion default to zero. The other layout options are opt-in. Placement uses a stable sprite name and frame order. The packer starts another page if a frame fits on an empty page but no longer fits on the current one. A frame too large for an empty page fails the run.

### Draw a packed frame

Atlas frames use a positive `duration_ms` from 1 to 4,294,967,295. Both `pack` and project builds give a zero-duration frame a 1 ms hold in the atlas. The source document keeps its original timing.

The version 1 index maps a name to `source_size`, `frames` and `tags`. Page numbers and frame indices start at zero. Coordinates begin at the top left. Load each page's `file` relative to the JSON index. With the decoded page images in `images`, draw a frame on an HTML canvas like this.

```js
function drawFrame(ctx, atlas, images, name, frame, x, y) {
  const sprite = atlas.sprites[name]
  const { page, rect, offset, duration_ms } = sprite.frames[frame]
  const [sx, sy, width, height] = rect
  ctx.imageSmoothingEnabled = false
  ctx.drawImage(images[page], sx, sy, width, height,
    x + offset[0], y + offset[1], width, height)
  return duration_ms
}
```

The rectangle excludes the border. Adding the offset keeps the sprite anchored during playback. Tag ranges include both endpoints.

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

## Compare two renders

```sh
atelier diff before.gif after.gif --out target/diff --json
atelier diff old/coin.adsl new/coin.adsl
```

Mix PNG, GIF, APNG, Aseprite, recipes, A-DSL and standalone JSON editing passes. Source programs run in temporary libraries. Frames are composited at native size and aligned at the top left. A different canvas or frame count counts as a change even if the extra area is empty. Each differing RGBA pixel counts once. RGB under two fully transparent pixels is ignored. Missing pixels are transparent.

Exit **0** means equivalent renders, **1** means different and **2** means invalid input or a comparison error. The version 1 JSON report includes `before` and `after` dimensions and frame counts, total `changed_pixels`, `first_difference` and a `changes` list. Each entry records the zero-based frame, pixel count, `bounds` as `[x,y,width,height]` or null, both durations in milliseconds and which side is missing, if any. A duration change alone has no bounds.

Use a new directory for `--out`. Only differences create files. Up to eight affected frames get before, after and pink difference masks within the output pixel budget. Check `omitted_images` for the rest. Neither input is updated.

### Check animation playback

Comparing two recipes, A-DSL files, JSON passes or Aseprite files also checks named clips. The report pairs tags by exact name and occurrence, so rearranging distinct tags is harmless. It detects added or removed clips, different ranges, direction changes and the duration of one loop. Ping-pong counts the interior frames twice. A tag-only change returns 1 with zero changed pixels and a null `first_difference`. The JSON report includes `tags_compared`, `tag_changes` and each document’s full `duration_ms`. When clips change, `--out` also writes `tags.json`.

GIF, APNG and PNG do not carry these named clips. Comparing against one of them checks rendered frames and delays by default. Use `--playback` to require matching clips across formats or `--render-only` to ignore clips.

## Review artwork in a pull request

The [Review artwork workflow](../.github/workflows/art-review.yml) attaches an offline HTML preview for changes to recipes, A-DSL, Aseprite files and images under the art directory. Open the **art-review** artifact and select an animation tag to compare both revisions on a shared clock. The shorter clip holds its last pose until both restart together. Pause or drag the slider to inspect a specific instant.

The player selects the first changed tag automatically and numbers repeated names in source order, such as `blink (1)` and `blink (2)`. New and deleted files or clips show the available side.

To compare two local Git commits from your repository root, run the following with an unused destination.

~~~sh
python3 tools/review_art.py --binary target/debug/atelier --base HEAD^ --head HEAD --out target/art-review
~~~

The report shows up to 24 files with a combined 32 MiB data budget. It reports omissions and keeps successful previews when one source fails. A rendering error returns a nonzero status. A visual change alone is a normal review result.

## Author game data

The [courier example](examples/events.adsl) reuses one drawing across two poses. Its hand position and entry event change independently of the pixels.

~~~text
frame game frame=0 game={"pivot":[4,7],"sockets":{"hand":[6,4]},"boxes":{"body":[2,1,4,6]},"events":["step"]}
~~~

Use the same fields in a recipe or editing pass with tool ID `doc_frame` and `op` set to `game`. This replaces the frame’s record. Pass `game={}` to clear it. Duplicating a frame copies its data. Moving a frame keeps it attached. Rescaling a document rescales coordinates and rounds collision edges outwards.

All coordinates are relative to the top left of the untrimmed source. A pivot defines the origin, sockets locate attachments, boxes use `[x,y,width,height]` with positive extents, and events fire in order on entry. Coordinates may extend beyond the sprite up to ±65536. Each frame allows up to 32 entries in total across boxes, sockets and events. Use names of 1–96 bytes without control characters.

`atelier pack` preserves each frame’s optional `game` record through trimming and deduplication. Native and standard PNG sheets also include `game_scale`, the multiplier from source coordinates to sheet pixels. GIF, APNG, Godot resources and Aseprite exports omit these records. Older Atelier builds cannot open documents with game data.

`atelier diff` compares game data by default between recipes, A-DSL and JSON editing passes. Changed frames include `game.before` and `game.after`. Use `--playback` to require matching metadata across formats or `--render-only` to ignore it.

## Check a project before shipping

~~~sh
atelier check --manifest-path docs/examples/game.toml --max-size 1024 --max-colors 32 --strict --json
~~~

`check` replays each source and exercises the exporters and atlas packer in a temporary directory. It leaves the library, build cache and output directory alone. Invalid manifests and broken references fail the check. After loading a valid manifest, the command collects failures across independent assets. It skips atlases with broken members.

- `--max-size` limits each side of actual PNG, GIF and APNG exports, including complete sheets and packed pages.
- `--max-colors` limits distinct visible RGB values across all frames of each asset after palette substitutions. Use `--palette '#112233,#99ccff'` to restrict those colours to a shared list.
- Unused palette definitions and sprites missing from every declared atlas generate warnings. Standalone exports can intentionally omit sprites. `--strict` makes warnings fail the check.

The version 1 report contains `ok`, `strict`, `errors` and `warnings`. Exit code 0 means the project passed and 1 means it failed.

## Compose a character

Run `atelier build --manifest-path docs/examples/courier.toml`. The [example](examples/courier.toml) exports the same character with and without a [parcel](examples/parcel.adsl). Both use the same [animation and events](examples/events.adsl).

~~~toml
[[assets]]
name = "delivery"
source = "events.adsl"
export = ["sheet", "gif"]
parts = [{ source = "parcel.adsl", socket = "hand", tag = "sparkle" }]
~~~

Each part adds a layer above the previous one. Use a single frame for a hat, a full-size overlay for an outfit or a named `tag` for a looping accessory. At the start of each base frame, Atelier samples the part’s clip at the elapsed time, aligns its pivot with the named socket and adds the optional `offset = [x,y]`. Without a socket the untrimmed top left aligns to the base canvas. Missing sockets or tags fail the build. The canvas clips overhang.

The base controls timing, events, collision data and tags. Palette substitutions apply to the whole assembly. All sources use project-relative paths and share a 64 MiB input limit per assembled asset. Saving a part invalidates its dependent exports and atlases under `build --watch`. The [TypeScript runtime](../integrations/typescript/README.md) can also switch parts inside a game.

## Paint a level with connected tiles

Draw a rectangular [text map](examples/valley.txt) with `#` for paths and `.` for empty cells. Use the [trail](examples/trail.adsl) and [grass](examples/grass.adsl) textures to try it.

~~~sh
atelier tiles docs/examples/trail.adsl --background docs/examples/grass.adsl \
  --map docs/examples/valley.txt --out target/valley --json
~~~

Open `valley.tmj` in Tiled or inspect `valley-preview.png`. Keep the referenced `valley.png` and optional `valley-base.png` alongside the map. The [Tiled JSON map](https://doc.mapeditor.org/en/stable/reference/json-map-format/) includes a terrain layer, an edge-based Wang set and a separate ground layer when a background is present. The preview composites the same cells at native resolution.

`valley.png` contains a 4×4 sheet of every cardinal connection. Start at zero and add 1 for a north neighbour, 2 for east, 4 for south and 8 for west. The resulting mask is the zero-based tile index in row-major order. Map ID 0 is empty, IDs 1–16 select the variants and ID 17 selects the background. Diagonal contact alone leaves two paths separate. Omit `--map` to export a palette of all variants.

Both textures must be single frames of the same size. Use a repeating pattern for seamless edges. `--inset` controls the margin on disconnected sides, defaulting to a quarter of the shorter dimension rounded down with a minimum of one pixel. At least one centre pixel must remain. Maps are limited to 4096 cells per side, 262144 cells overall and the renderer’s output budget. Use a separate filename stem for each generated map. Rebuilding replaces the set together and removes a previous background when omitted.
