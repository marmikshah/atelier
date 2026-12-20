# Optional voxel sprites for Canvas

Copy [index.mjs](index.mjs) into a browser game to render an Atelier box model at runtime. Import it only in games that need dynamic poses, equipment or camera angles. The ES module has no dependencies. A game using only packed sprites can use the [TypeScript atlas helpers](../typescript/) directly.

## Try a hybrid scene

From the repository root, run `python3 -m http.server 8080 --bind 127.0.0.1` and open [Lantern walk](http://127.0.0.1:8080/integrations/voxel/demo.html). [The example](demo.html) combines a fixed rooftop, an animated finch from the [packed atlas](../fixtures/) and a live [Sprig](../../showcase/projects/sprig/) model. Drag the angle slider to rotate Sprig. Switch the lantern off and on to remove or attach geometry at the wrist. It moves behind the body as the camera turns.

## Draw a model

Use the arguments of a single `doc_draw` voxel operation. Supply the source canvas dimensions and its palette if the model uses indexed colors. This example runs beside `index.mjs`, with a canvas and the parsed `rooftop.json` pass.

~~~js
import { VoxelSprite } from './index.mjs'

function actor(pass) {
  const args = name => pass.ops.find(op => op.name === 'doc_' + name).arguments
  const {width, height} = args('new')
  return new VoxelSprite(args('draw'), {
    width, height, palette: args('palette').colors, outline: 0, cacheSize: 96
  })
}

const sprig = actor(pass)
const ctx = canvas.getContext('2d')
const x = 110, y = 115
function tick(ms) {
  const frame = Math.floor(ms / 70)
  ctx.clearRect(0, 0, canvas.width, canvas.height)
  sprig.draw(ctx, x, y, {frame, angle: 315})
  requestAnimationFrame(tick)
}
requestAnimationFrame(tick)
~~~

- `draw(ctx, x, y, {frame, angle, scale})` places the model origin at game coordinates `(x, y)`. Scale defaults to 1. It draws a transparent sprite with nearest-neighbor sampling. The game chooses the order of separate actors, props and scenery.
- `render({frame, angle})` works in Node too. Both methods return `{width, height, data, sockets}`. The flat `Uint8ClampedArray` contains RGBA pixels. Treat the returned view as read-only. Sockets map joint names to projected pixel pairs on the original canvas. To position a separate accessory, subtract the model origin from a socket, multiply by scale and add the actor's game position.
- `frame` is a nonnegative document frame index. It starts at zero by default. Rig time starts at `rig.start` and loops at `rig.period` when set. Pass `angle` in degrees to control facing independently. Omit it to follow the model's `angle_deg` and optional camera `period`.
- `cacheSize` defaults to zero. A positive value keeps that many recently used pose and camera combinations, up to 4,096 views or 16 megapixels total. Reuse a small set of angles to cache directional play. Eight angles and a 12-frame walk fit in 96 entries.
- `sprite.update({boxes, colors, rig})` replaces just the fields you supply and discards cached views. Keep a copy of your original model to restore removed blocks, change materials or replace a joint track. For a one-off pose, supply one key per joint. To give new equipment the same depth test as the body, append its boxes with a joint name as the eighth field.

The renderer handles box geometry, joint tracks, connecting bones and an optional one-pixel outline. Use opaque material faces for solid objects. The closest surface determines each pixel even when its color is translucent. The module does not replay a whole document, apply drawing wrappers such as erase or opacity, or simulate physics.

## Use a generated character clip

Pass the parsed JSON output of `atelier voxel` to `VoxelSprite.clip`. This selects one tagged direction from the generated pass and uses its palette, canvas, outline and frame timing. Create the clip once and call `frameAt` with elapsed milliseconds to get the looping document frame index.

~~~js
const walk = VoxelSprite.clip(characterPass, 'walk_ne', {cacheSize: 12})
const frame = walk.frameAt(elapsedMs)
const view = walk.sprite.draw(ctx, 140, 90, {frame})
const [left, top, width, height] = view.game.boxes.feet
~~~

The clip also exposes `frames` and `durationMs`. The `game` record uses the same source coordinates as a [packed atlas](../../docs/assets.md#author-game-data). It includes the pivot, feet rectangle and any named sockets or events on the current frame. Fire events once on entering their frame. Supply an `angle` to `draw` or `render` for continuous turning. The renderer projects the attachments and default footprint again at that angle. An explicit collision rectangle stays fixed.

## Test and refresh the offline gallery

~~~sh
node --test integrations/voxel/test.mjs
node integrations/voxel/update-gallery.mjs
node integrations/voxel/update-gallery.mjs --check
~~~

The tests check the rendered foreground against decoded native Sprig frames. Run the update script after changing the renderer. It replaces only the embedded module in the [standalone gallery](../../showcase/voxel-gallery.html). The last command checks the embedded copy without writing.
