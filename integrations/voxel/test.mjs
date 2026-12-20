import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { VoxelSprite } from './index.mjs'

const size = {width: 24, height: 24}
const cube = {
  x: 12, y: 16, size: 2, angle_deg: 0,
  colors: ['#ff0000', [0, 255, 0], '#0000ff'],
  boxes: [[-2, -2, 0, 4, 4, 4, 0]]
}
const pixel = ({width, data}, x, y) => Array.from(data.slice((y * width + x) * 4, (y * width + x + 1) * 4))

test('RGBA matches native outlined foreground cels before and after a rig loop', () => {
  const path = new URL('../../showcase/projects/sprig/rooftop.json', import.meta.url)
  const {ops} = JSON.parse(readFileSync(path, 'utf8'))
  const args = name => ops.find(o => o.name === 'doc_' + name).arguments
  const sprite = new VoxelSprite(args('draw'), {
    ...args('new'), palette: args('palette').colors, outline: args('fx').color
  })
  // SHA-256 of the decoded RGBA bytes in L1_F{frame}.png from atelier apply.
  for (const [frame, hash] of [
    [0, 'c04d7da1f3378f2d1abe42c2ce015ea56f3f9ec25d364e5b5aadf7c61127d14a'],
    [11, '16c94aee94d7de7a5beedfec79e4797b124b55663c3607e4c67250dc993fd6fd'],
    [71, '817affdd59c0f15a31b29b77168e3de5e7e829614774d3ef62747bca160ce3f7']
  ]) assert.equal(createHash('sha256').update(sprite.render({frame}).data).digest('hex'), hash)
})

test('palette colors, camera period, clipping, depth and coplanar ties', () => {
  const model = {...cube, period: 4, colors: [0, 1, 2]}
  const sprite = new VoxelSprite(model, {...size, palette: cube.colors})
  const front = sprite.render()
  assert.deepEqual(pixel(front, 8, 6), [0, 0, 255, 255])
  assert.deepEqual(pixel(front, 8, 10), [0, 255, 0, 255])
  assert.deepEqual(pixel(front, 7, 10), [0, 0, 0, 0])
  assert.deepEqual(pixel(sprite.render({frame: 1}), 8, 10), [255, 0, 0, 255])
  assert.deepEqual(sprite.render({frame: 1, angle: 0}), front)
  const box = [-2, 0, 0, 4, 2, 4, 1]
  sprite.update({
    colors: [...cube.colors, [0, 0, 0], '#cc550080', [10, 20, 30, 40]],
    boxes: [box, [-2, -2, 0, 4, 2, 4, 0]]
  })
  assert.deepEqual(pixel(sprite.render(), 12, 12), [204, 85, 0, 128])
  assert.deepEqual(pixel(sprite.render({angle: 180}), 12, 12), [0, 255, 0, 255])
  sprite.update({boxes: [cube.boxes[0], cube.boxes[0].with(6, 1)], x: 0, y: 0})
  assert.deepEqual(pixel(sprite.render(), 0, 0), [204, 85, 0, 128])
})

test('loop seam, held endpoints, negative motion, bone samples and attachments', () => {
  const joints = {hand: [[1, 2, 0, 0], [3, -1, 0, 3]], base: [[0, 0, 0, 0]]}
  const sprite = new VoxelSprite({
    ...cube, size: 1, rig: {period: 4, joints, bones: [['base', 'hand', 1, 0]]},
    boxes: [[0, 0, 0, 2, 2, 2, 0, 'hand']]
  }, size)
  assert.deepEqual(sprite.render().sockets.hand, [13, 14])
  assert.deepEqual(sprite.render({frame: 1, angle: 90}).sockets.hand, [12, 17])
  assert.deepEqual(sprite.render({frame: 2}), sprite.render({frame: 4}))
  assert.deepEqual(sprite.render({frame: 2, angle: -25.51}), sprite.render({frame: 2, angle: 334.49}))
  sprite.update({rig: {joints, period: 4, start: 13}})
  assert.deepEqual(sprite.render({frame: 12}).sockets.hand, [13, 14])
  assert.deepEqual(sprite.render({frame: 18}).sockets.hand, [14, 16])
  sprite.update({rig: {joints}})
  assert.deepEqual(sprite.render().sockets.hand, [14, 16])
  assert.deepEqual(sprite.render({frame: 20}).sockets.hand, [11, 13])
  assert.notDeepEqual(sprite.render().data, sprite.render({frame: 20}).data)
})

test('direction cache is bounded, refreshes on use and invalidates on edits', () => {
  const sprite = new VoxelSprite(cube, {...size, cacheSize: 2})
  const a = sprite.render({angle: 10})
  const b = sprite.render({angle: 25})
  assert.equal(a, sprite.render({frame: 3, angle: 370}))
  sprite.render({angle: 90})
  assert.notEqual(b, sprite.render({angle: 25}))
  const colors = [cube.colors[0], [12, 34, 56], cube.colors[2]]
  sprite.update({colors})
  colors[1][0] = 0
  const edited = sprite.render()
  assert.deepEqual(pixel(edited, 8, 10), [12, 34, 56, 255])
  assert.throws(() => sprite.update({boxes: [[0, 0, 0, 1, 1, 1, 0, 'missing']]}))
  assert.equal(edited, sprite.render())
  sprite.update({boxes: [[0, 0, 0, 2, 2, 2, 0]]})
  assert.notEqual(edited, sprite.render())
})

test('rejects invalid inputs and unbounded pose generation', () => {
  for (const patch of [
    {angle_deg: Infinity}, {colors: [1, 2, 3]}, {boxes: []}, {size: 0}, {period: -1},
    {boxes: [[0, 0, 0, -1, 4, 4, 0]]}, {boxes: [[0, 0, 0, 2, 2, 2, 1]]},
    {rig: {joints: {a: [[3, 1, 2, 3], [2, 1, 2, 3]]}}},
    {rig: {period: 2, joints: {a: [[2, 0, 0, 0]]}}},
    {rig: {joints: {a: [[0, -256, 0, 0]], b: [[0, 256, 0, 0]]}, bones: [['a', 'b', 1, 0]]}}
  ]) assert.throws(() => new VoxelSprite({...cube, ...patch}, size), RangeError)
  assert.throws(() => new VoxelSprite(cube, {...size, height: 1e7}))
  assert.throws(() => new VoxelSprite(cube, {width: 4096, height: 4096, cacheSize: 8}))
  assert.throws(() => new VoxelSprite(cube, size).render({frame: -1}))
})

test('changing a rig and equipping a joint changes the same rendered frame', () => {
  const box = [-1, -1, 0, 2, 2, 2, 0, 'hand']
  const rig = x => ({joints: {hand: [[0, x, 0, 0]]}})
  const sprite = new VoxelSprite({...cube, rig: rig(4)}, {...size, cacheSize: 1})
  const base = sprite.render()
  sprite.update({boxes: [...cube.boxes, box]})
  assert.deepEqual(pixel(sprite.render(), 20, 14), [0, 255, 0, 255])
  sprite.update({rig: rig(-4)})
  const moved = sprite.render()
  assert.deepEqual(moved.sockets.hand, [4, 16])
  assert.deepEqual(pixel(moved, 4, 14), [0, 255, 0, 255])
  assert.deepEqual(pixel(moved, 20, 14), [0, 0, 0, 0])
  sprite.update({boxes: cube.boxes})
  assert.deepEqual(sprite.render().data, base.data)
})

test('footprints round fractional edges outwards while sockets round to nearest', () => {
  const sprite = new VoxelSprite({
    ...cube, size: 1, boxes: [[0, 1, 0, 1, 1, 1, 0]],
    rig: {joints: {pin: [[0, 0, 1, 0]]}}, game: {sockets: {pin: 'pin'}}
  }, size)
  const {game} = sprite.render()
  assert.deepEqual(game.boxes.feet, [12, 16, 1, 1])
  assert.deepEqual(game.sockets.pin, [12, 17])
  assert.deepEqual(sprite.render({angle: 45}).game.boxes.feet, [10, 16, 2, 2])
  assert.deepEqual(sprite.render({angle: 225}).game.boxes.feet, [12, 14, 2, 2])
})

test('a generated clip uses document time for rig start, aliases and events', () => {
  const model = {
    ...cube, op: 'voxel', frame: 4, frame_to: 5,
    rig: {start: 4, period: 2, joints: {wrist: [[0, 3, 2, 1]]}},
    game: {sockets: {grip: 'wrist'}, events: {4: ['open']}}
  }
  const pass = {ops: [
    {name: 'doc_new', arguments: size},
    {name: 'doc_frame', arguments: {op: 'duration', frame: 0, duration_ms: 100}},
    {name: 'doc_frame', arguments: {op: 'add', count: 3, duration_ms: 100}},
    {name: 'doc_frame', arguments: {op: 'add', count: 2, duration_ms: 70}},
    {name: 'doc_add_tag', arguments: {name: 'wave_s', from: 4, to: 5}},
    {name: 'doc_draw', arguments: model}
  ]}
  const {sprite, durationMs, frameAt} = VoxelSprite.clip(pass, 'wave_s', {cacheSize: 4})
  assert.equal(durationMs, 140)
  assert.deepEqual([0, 69, 70, 139, 140].map(frameAt), [4, 4, 5, 5, 4])
  const {game} = sprite.render({frame: frameAt(0)})
  assert.deepEqual(game, {
    pivot: [12, 16], sockets: {grip: [18, 16]}, boxes: {feet: [8, 14, 8, 4]}, events: ['open']
  })
  assert.equal(sprite.render({frame: 6}).game.events, undefined)
  sprite.update({game: {collision: [-2, -1, 4, 2]}})
  assert.deepEqual(sprite.render({angle: 45}).game.boxes.feet, [10, 15, 4, 2])
  assert.throws(() => VoxelSprite.clip(pass, 'absent'))
})
