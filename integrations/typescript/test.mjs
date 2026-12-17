import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { parseAtlas, clip, draw, phaserFrames, pixiFrames } from './dist/index.js'

const data = JSON.parse(readFileSync(new URL('../fixtures/birds.json', import.meta.url), 'utf8'))
const atlas = parseAtlas(data)

test('timing and direction across page, wrap and reverse boundaries', () => {
  const c = clip(atlas, 'finch', 'glide')
  assert.equal(c.duration, 420)
  assert.deepEqual(c.order, [0,1,2,1])
  assert.deepEqual([-1,0,99,100,179,180,339,340,419,420,420000].map(c.indexAt), [1,0,0,1,1,2,2,1,1,0,0])
  assert.deepEqual(clip(atlas, 'finch', 'rewind').order, [2,1,0])
  assert.deepEqual(clip(atlas, 'finch', 'hover').order, [1])
  assert.deepEqual(clip(atlas, 'star').order, [0])
  assert.throws(() => clip(atlas, 'toString'))
  assert.throws(() => clip(atlas, 'finch', 'absent'))
  assert.throws(() => c.at(Infinity))
})

test('adapters keep deduplicated frames at their individual offsets', () => {
  const c = clip(atlas, 'finch', 'glide')
  const calls = []
  const ctx = { drawImage: (...args) => calls.push(args) }
  for (const t of [0, 180]) draw(ctx, ['a','b'], c.at(t), 20, 40)
  assert.deepEqual(calls, [['a',2,2,8,6,22,43,8,6],['a',2,2,8,6,22,41,8,6]])
  const textures = ['a','b'].map(id => ({add: (...args) => calls.push([id, ...args])}))
  const phaser = phaserFrames(c.sprite, 'bird', textures)
  assert.deepEqual(phaser[1], {key:'bird/1',page:1,offset:[1,2]})
  assert.deepEqual(calls[4], ['a','bird/2',0,2,2,8,6])
  const pixi = pixiFrames(c.sprite, ['a','b'], Array)
  assert.deepEqual(pixi[2], {source:'a',frame:[2,2,8,6],orig:[0,0,12,10],trim:[2,1,8,6]})
})

test('validate pages, ranges, geometry, game records and delays', () => {
  for (const mutate of [
    a => a.version++, a => a.pages[0].file = '../a.png', a => a.pages[0].file = 'https://other/test.png',
    a => a.sprites.finch.tags[0].to++, a => a.sprites.finch.tags[0].direction = 'unknown',
    (_,f) => f.rect[0] = 90, (_,f) => f.page = -1, (_,f) => f.offset[1] = 9, (_,f) => f.duration_ms = 0,
    (_,f) => f.game = {boxes:{body:[0,0,0,4]}}
  ]) {
    const a = structuredClone(data)
    mutate(a, a.sprites.finch.frames[0])
    assert.throws(() => parseAtlas(a))
  }
  const a = structuredClone(data)
  a.sprites.finch.frames[0].game = { pivot:[2,3],events:['flap'] }
  assert.equal(clip(parseAtlas(a),'finch').at(0).game.events[0], 'flap')
})
