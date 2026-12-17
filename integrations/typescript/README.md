# Atelier for TypeScript

Use a packed sprite in a browser, Phaser 3 or PixiJS 8. This ES module has no runtime dependencies. Copy `index.ts` into a game or compile the local package. These commands use the site’s locked TypeScript compiler.

~~~sh
npm ci --prefix site
site/node_modules/.bin/tsc -p integrations/typescript
node --test integrations/typescript/test.mjs
~~~

Serve the [fixture](../fixtures/README.md) JSON and both PNGs in the same folder over HTTP. A loader can provide an already decoded JSON object to `parseAtlas`. The browser helper `loadAtlas` fetches the pages relative to the index and checks the decoded dimensions.

~~~ts
import { loadAtlas, clip, draw } from './dist/index.js'

const { atlas, pages } = await loadAtlas('/art/birds.json')
const glide = clip(atlas, 'finch', 'glide')
const ctx = document.querySelector('canvas')!.getContext('2d')!
ctx.imageSmoothingEnabled = false
function tick(ms: number) {
  ctx.clearRect(0, 0, ctx.canvas.width, ctx.canvas.height)
  draw(ctx, pages, glide.at(ms), 10, 20)
  requestAnimationFrame(tick)
}
requestAnimationFrame(tick)
~~~

Use elapsed milliseconds. `glide.duration` is one loop in milliseconds and `glide.indexAt(ms)` is the source frame index. Omit the tag for the full timeline or pass a fourth argument to select a repeated tag by zero-based occurrence. The [fixture](../fixtures/README.md) covers reverse playback, ping-pong, multiple pages, a blank frame and deduplicated pixels. Frame delays must be positive. The original untrimmed top left is the position used by all examples.

## Phaser 3

Load each PNG with its `file` as the texture key. Register subframes once per sprite with a unique prefix. Use `glide` from the example above.

~~~ts
import { phaserFrames } from './dist/index.js'
const keys = atlas.pages.map(p => p.file)
const frames = phaserFrames(glide.sprite, 'finch', keys.map(k => scene.textures.get(k)))
const bird = scene.add.image(0, 0, keys[0]).setOrigin(0)
function update(ms: number) {
  const {page, key, offset} = frames[glide.indexAt(ms)]
  bird.setTexture(keys[page], key).setPosition(10 + offset[0], 20 + offset[1])
}
~~~

## PixiJS 8

Build textures once. The texture’s `orig` and `trim` rectangles restore the correct offset, even when two poses share a region.

~~~ts
import { Texture, Rectangle, Sprite } from 'pixi.js'
import { pixiFrames } from './dist/index.js'
const sources = pages.map(page => Texture.from(page).source)
const textures = pixiFrames(glide.sprite, sources, Rectangle).map(opts => new Texture(opts))
const bird = new Sprite(textures[0])
bird.position.set(10, 20)
app.stage.addChild(bird)
let elapsed = 0
app.ticker.add(ticker => {
  elapsed += ticker.deltaMS
  bird.texture = textures[glide.indexAt(elapsed)]
})
~~~

## Change equipment during playback

Build time [components](../../docs/assets.md#compose-a-character) can also be placed at runtime. Pack the base and accessory into the same atlas. Swap the accessory clip whenever the player changes equipment.

~~~ts
import { compose, eventsBetween } from './dist/index.js'
let previousMs = -1
function render(ms: number) {
  const layers = compose(courier, ms, 20, 30, [{ clip: parcel, socket: 'hand' }])
  for (const {frame, x, y} of layers) draw(ctx, pages, frame, x, y)
  for (const entry of eventsBetween(courier, previousMs, ms)) playSound(entry.name)
  previousMs = ms
}
~~~

`compose` samples each track at the current time. Pass `ms` on an individual part for an independent clock. `eventsBetween` includes entries crossed since the previous tick, even through a ping-pong turn or loop. Reset the previous time when changing clips. For a seek, set it to the new time to skip intervening events.
