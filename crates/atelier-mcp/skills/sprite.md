# Drawing one subject

Run `atelier init` once per project to keep its art in `./.atelier`. Group edits
until the next visual check with `atelier apply pass.json` or MCP `doc_apply`.
Put `doc_id` at the top, or start the `ops` array with a `doc_new` edit. Each
edit has `name` and `arguments`. Add `"repeat":{"count":4,"step":{"frame":1}}`
to paint an edit on four consecutive frames, or drive smooth periodic motion
with `"curves":{"dy":{"kind":"sine_loop","amplitude":2}}` and per-frame keyframe
lists with `"values":{"squash":[0.0,0.2,-0.3,0.0]}`. Set `preview` for a contact
sheet, or use `--image-out sheet.png` on the CLI. Inspect one tool's arguments
with `atelier tools --schema <tool>` or MCP `tool_help`.

A sprite is one subject on a transparent field. You are not painting a picture —
you are building an object that a game will move, tint, and cut apart. Build it
that way.

Nothing here prescribes a style, a palette, or a canvas size. Those come from the
request. What follows is how to work.

## The two rules

**1. Parts live on their own layers.** Never build a subject as one flat cel.
A cel is the atom you can edit, animate and throw away independently — a subject
on one layer is a subject you can only fix by redrawing.

Split by what moves or reads separately, not by colour:

| subject | layers |
|---|---|
| a character | body · head · each limb that swings · held item |
| a creature | body · head · tail · wings |
| a vehicle | chassis · each wheel · exhaust/FX |
| a prop | body · the moving part · the glow/FX |

If a part will animate, it gets a layer. If a part might be recoloured or
swapped, it gets a layer. When in doubt, split — merging later is one
`doc_layer op=merge_down`; separating later is a redraw.

**2. Fix the region, never the frame.** When something is wrong, do not repaint
the cel. Name the failing area, fix exactly that, and look again.

- `doc_look` tells you *something* is wrong; `doc_dump_region` tells you *which
  pixels* — read the actual grid before you touch it.
- Confine the fix by aiming one `doc_draw` operation at specific coordinates on
  the specific layer; use `doc_region` only for a self-contained clear or move.
- One problem per pass. Two fixes at once and you cannot tell which worked.

A redraw throws away everything that was already right. It is almost never the
cheapest fix, and it is how a sprite oscillates instead of converging.

## The loop

```
doc_new → lock a palette → silhouette → look → block → look → detail → look → audit → export
```

1. **`doc_new`**, capture its returned `doc_id`, and pass that id explicitly on
   every later document call. Then add a layer per part (`doc_layer op=add`).
2. **Lock a palette** (`doc_palette op=set`, or `op=generate` then set). Every
   later op stays inside it — and every colour field across `doc_draw`, `doc_fx`,
   `doc_dither_ramp`, and `doc_paint_grid` accepts integer palette indices
   (`0..N-1`) directly so off-palette drift becomes impossible. Which colours is
   the request's business, not this skill's.
3. **Silhouette first, on the body layer.** Block the shape in one flat colour.
   Run `doc_silhouette` — if the subject does not read as itself in pure black,
   the shape is wrong. Fix it now, before a single detail. A detailed sprite with
   a broken silhouette is wasted work.
4. **Block the big masses** per layer with one `doc_draw` operation per call.
   For symmetric subjects on even or odd canvases (e.g. `32×32`), paint one half
   and mirror cleanly with `doc_fx op=symmetry center=true`. Shade inside a part
   without spilling outside its silhouette using `"clip_to_opaque": true` (or
   `"clip_layer": 0` to mask onto a parent silhouette), and outline or light an
   entire multi-layer character onto a dedicated FX layer without internal part
   seams via `"source_layers": [1, 2, 3]`.
   Use `doc_paint_grid` when the mass is most naturally expressed as dense pixel
   rows. Send only the rows and columns that hold pixels and place them with
   `x`/`y`; never pad a grid out to the canvas with `.`. Pass `replace: true`
   when the grid should overwrite what is under it, instead of clearing first.
5. **Inspect each coherent pass.** In `doc_apply`, set `"preview":true` and
   `"inspect":{"frame":0,"palette":true}` to get a contact sheet, symbol grid
   and palette check together. Crop large grids with `region` (up to 4096
   pixels). For motion, use `"frame":1,"compare":0,"audit":"spacing"` inside
   `inspect`. Use `doc_look` or `doc_dump_region` separately only when you
   need a closer look. Name the problem before making the next edit.
6. **Detail last**, and only where it earns attention — the focal area (usually
   the head/face for a character, the readable face of an object).
7. **Audit**: `doc_critique` for the failure modes you cannot see,
   `doc_palette op=report` for drift and near-duplicates.
8. **`doc_export`** (`op=sheet` with `meta="atelier"|"standard"|"godot"`, `op=anim` for GIF/APNG, or `op=aseprite` for native layered `.aseprite` files with linked cels, palette, and tags).

Iterate 4–7. Stop when the next fix would not change how it reads at 1×.

To change a finished sprite's resolution, use `doc_rescale` with a whole-number
`factor`: it resizes the canvas and every layer and frame together and keeps
proportions exactly. The defaults (`nearest` up, `majority` down) add no
colours; `epx` smooths diagonal steps on the way up.

## Animating

- Copy only static layers forward: `doc_frame op=add count=9 copy_from=0 copy_layers=[0,1]`
  carries static body/background layers across the timeline while leaving moving
  limb and FX layers empty — no `clear_cel` cleanup needed.
- The same pixels on several frames are one call: `doc_paint_grid`, `doc_draw`
  and `doc_fx` take `frame_to`.
- **Use deterministic motion & particle ops instead of hand-computing every frame:**
  - `doc_fx op=rotsprite` (`source_frame: 0`, `pivot_x`, `pivot_y`, `angle_deg`,
    volume-preserving `squash`, `dx`, `dy`) rotates and squashes parts from the
    rest pose with 8× EPX clean edges and zero cumulative blur.
  - `doc_apply` `repeat.curves` (`sine_loop`, `cosine_loop`, `parabola_bounce`,
    `triangle_loop`, `spring_recoil`) and `repeat.values` drive loop-exact arcs,
    phase-lagged limbs, and bounces in one batch op.
  - `doc_draw op=particles` (`frame: 0, frame_to: N-1, kind: "flame"|"burst"|"fountain"|"rise"|"drift", colors: [...]`)
    emits loop-periodic, 1-bit-GIF-safe particles that age through your palette
    ramp and taper brush size with zero seam pop.
  - `doc_draw op=verlet` (`frame: 0, frame_to: N-1`) animates secondary-motion
    tails, capes, scarves, hair, and antennae with travelling-wave follow-through.
- **Repaint the moving part on its own layer.** The body layer should be
  untouched between frames if the body does not move. This is the whole reason
  for the layer split.
- There is no pose interpolation. There should not be — a cross-fade ghosts a
  limb, it does not move it.
- `doc_contact_sheet` shows every frame in one grid — the flip-test.
- `doc_frame_diff` between neighbours: only the parts you meant to move should
  have changed. Anything else is a mistake you cannot see by eye.
- `doc_anim_audit` for spacing and the loop seam. `doc_add_tag` names the range
  so the exported sheet carries it.

## Tool edges worth knowing

These are the ops that surprise people. None are bugs; each does exactly one
thing, and the wrong choice fails quietly.

- **`pencil` dabs, it does not connect.** Each point is a separate mark. To draw
  a connected line or path, use `line` or `polyline` — a `pencil` with two points
  is two dots, not a segment.
- **`stroke` and `curve` default to `aa=false` when a palette is locked** (and
  `aa=true` otherwise) so strokes stay on-palette and 1-bit-GIF-safe by default.
- **Carry motion in size and colour, not alpha.** GIF alpha is 1-bit: a pulse or
  fade driven by opacity looks right in `doc_look` and then dies at export. Drive
  it by changing the drawn pixels instead.
- **`pixel_perfect` is for 1px lines, not fills or wide strokes** — it thins
  staircases and will shred a filled shape or a `size>1`/`width>1` stroke into
  dots. Small curves on a locked palette always keep a few step corners; judge
  them by eye instead of chasing a zero jaggies count.
- **Erase with `erase: true`** on any draw op — the shape's pixels go
  transparent (drawing `[0,0,0,0]` is a no-op under source-over). Punch holes,
  carve smoke, trim edges.
- **Judging white or light pixels?** Pass `bg: "checker"` (or `"dark"`) to
  `doc_look` — most viewers matte transparency on white, which makes white-hot
  FX invisible.
- **For an effect that fades to nothing, ignore `seam_score`.** It is
  changed/opaque, so a fade-out scores ~1.0 by construction; judge the loop by
  eye on the contact sheet instead.

## Before you touch anything risky

`doc_checkpoint action=save`. Quantising, palette snapping and large fills are hard
to undo by hand and trivial to roll back.

## Failure modes

- **Detailing before the silhouette reads.** The most expensive mistake here.
- **One flat layer.** You will pay for it the moment anything needs to move.
- **Redrawing the cel to fix one wrong region.**
- **Drawing blind** — several ops between `doc_look`s, then guessing which
  broke it.
- **Fixing what you did not diagnose.** Read the returned grid or request a crop before editing.
