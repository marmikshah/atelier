# Building a pixel bitmap font

Run `atelier init` once per project to keep its art in `./.atelier`. Group glyph
passes with `atelier apply pass.json` or MCP `doc_apply`, and inspect tool
schemas on demand with `atelier tools --schema <tool>` or MCP `tool_help`.

Atelier exports a pixel-atlas document directly to a crisp, unhinted static
TrueType `.ttf` (`doc_font` + `doc_export op=font`). Each opaque source pixel
becomes an exact integer vector square (`units_per_pixel` font units wide,
default `64` inside `units_per_em: 1024`), so glyphs render sharp at every
multiple of the pixel grid without smoothing or grey fringes.

## The three rules

**1. Binary alpha only on visible glyph layers.**
Font export traces only visible layers on the atlas `frame` (default `0`) and
requires strictly binary alpha (`0` or `255`). Semi-transparent pixels from
`stroke aa=true` or soft brushes are rejected at export so contours stay exact
pixel staircases. Paint glyphs with `doc_paint_grid` or `aa=false` draw ops in a
single solid ink colour.

**2. Keep guides on a hidden layer.**
Put cell boxes, baseline ticks, and cap-height rulers on a dedicated guide layer
while drawing, then hide it (`doc_layer op=set visible=false`) before
`doc_export op=font`. Hidden layers stay editable in the document without
entering glyph contours.

**3. Metrics are measured in source pixels.**
Every metric in `doc_font op=set` is in atlas pixels, not font units:

| field | meaning |
|---|---|
| `baseline` | pixels down from each glyph `rect`'s top edge to the baseline |
| `ascent` | pixels above the baseline (`ascent > 0` and `ascent >= baseline`) |
| `descent` | pixels below the baseline (`baseline + descent >= h` for every glyph `rect: [x, y, w, h]`) |
| `line_gap` | extra inter-line pixels (default `0`) |
| `rect` | `[x, y, width, height]` in atlas pixels (`null` only for blank space glyphs) |
| `advance` | horizontal pen advance in pixels (typically glyph pixel width + `1` px tracking) |
| `bearing_x` | horizontal offset from pen to `rect`'s left edge (default `0`; negative overhangs left) |

## Required glyphs

Every `doc_font op=set` payload must define two distinct indices into `glyphs`:

- **`missing_glyph`** — exported as TrueType glyph ID `0` (`.notdef`). Must have
  a non-null `rect: [x, y, w, h]` inside the canvas and contain **at least one
  opaque pixel** (a hollow box or `?` block).
- **`space_glyph`** — must have `"rect": null` and include `32` (`U+0020`) in
  `codepoints`, with a positive `advance` matching your word spacing.

Every glyph `name` must be unique (`1..=128` bytes, no control characters), and
each Unicode scalar value in `codepoints` may appear at most once across the
font (multiple codepoints may share one glyph, e.g. `[65, 97]` for an all-caps
font).

## The loop

```
doc_new → guide layer + ink layer → paint glyph cells → look → set doc_font → export .ttf
```

1. **Plan the cell grid.** For a `5×7` cap height with `2` px descenders (`5×9`
   cell, `baseline: 7`, `ascent: 7`, `descent: 2`), a `16`-column × `6`-row
   grid (`96` cells at `6×10` stride) fits comfortably on a `96×60` canvas.
2. **Create the atlas** (`doc_new`) with layer `0` (`guides`) and layer `1`
   (`glyphs` via `doc_layer op=add`).
3. **Paint glyphs with `doc_paint_grid`**, one pass per character group
   (uppercase, lowercase, digits, punctuation, `.notdef`). Keep x-height, stem
   weight, and baseline locked across every cell.
4. **Inspect rhythm and alignment** with `doc_look` (`bg: "dark"` or
   `"checker"`, `grid: true`). Paint a sample word Pangram on a scratch preview
   or check `doc_dump_region` when two kerning pairs look uneven.
5. **Hide the guide layer** (`doc_layer op=set index=0 visible=false`) and
   attach metadata with `doc_font op=set`.
6. **Export** with `doc_export op=font out_path="myfont.ttf"`.

## Before you touch anything risky

`doc_checkpoint action=save`. Shifting cell strides, rescaling the atlas with
`doc_rescale`, or batch-replacing glyph rows are structural edits you should
checkpoint first.

## Failure modes

- **Mixing `[x0, y0, x1, y1]` with `[x, y, width, height]`.** `doc_font` uses
  `[x, y, width, height]`.
- **Descenders clipped by `baseline + descent < height`.** If `g`, `p`, `q`, `y`
  sit in a `9`-px-tall rect with `baseline: 7`, `descent` must be at least `2`.
- **Blank `.notdef` or drawn `space`.** `missing_glyph` needs real opaque
  pixels; `space_glyph` must have `rect: null` and map `32`.
- **Inconsistent stem widths or wandering baselines** — check every row together
  with `doc_look` before exporting.
