const test = require('node:test')
const assert = require('node:assert/strict')
const { clipChoices, clipIndex, clipFrames, playbackSteps, playbackAt, scheduleStep, highlightChanges } = require('../comparison')

function clip(durations, tag) {
  return clipFrames({ frames: durations.map(duration_ms => ({ duration_ms })) }, tag)
}

test('pinning and refreshing match repeated clips by occurrence, independent of other tag positions', () => {
  const tags = (...names) => names.map(name => ({ name }))
  const before = tags('blink', 'glide', 'blink')
  const after = tags('blink', 'blink', 'rewind', 'blink')
  const choices = clipChoices(before, after)
  assert.deepEqual(choices.map(c => c.label), ['blink (1)', 'glide', 'blink (2)', 'rewind', 'blink (3)'])
  const selected = choices[clipIndex(choices, { name: 'blink', occurrence: 1 })]
  assert.equal(clipIndex(clipChoices(before), selected), 2)
  assert.equal(clipIndex(clipChoices(after), selected), 1)
  assert.equal(clipIndex(clipChoices(before), choices[4]), -1)
  assert.equal(clipIndex(choices, undefined), -1)
})

test('playing and seeking display identical poses on every loop, including a missing clip', () => {
  const reference = clip([100, 80, 160, 40])
  const current = clip([100, 120, 160, 40])
  const steps = playbackSteps(current, reference)
  assert.deepEqual(playbackAt(steps, 180), { time: 180, current: 1, reference: 2 })
  assert.deepEqual(playbackAt(steps, 419), { time: 419, current: 3, reference: 3 })
  assert.deepEqual(playbackAt(steps, 420), { time: 0, current: 0, reference: 0 })
  const playing = playbackAt(steps, 480.5)
  assert.deepEqual(playing, { time: 60, current: 0, reference: 0 })
  assert.deepEqual(playbackAt(steps, playing.time), playing)
  assert.deepEqual(playbackAt(playbackSteps(undefined, reference), 380),
    { time: 0, current: undefined, reference: 0 })
  assert.deepEqual(playbackAt(playbackSteps(current), 380),
    { time: 380, current: 3, reference: undefined })
  assert.deepEqual(playbackAt(playbackSteps(clip([0])), 1),
    { time: 0, current: 0, reference: undefined })
})

test('scrubbing visits each change on a common clock and holds the shorter final pose', () => {
  const current = clip([100, 10, 200])
  const reference = clip([40, 60, 60])
  assert.deepEqual(playbackSteps(current, reference), [
    { current: 0, reference: 0, start: 0, duration: 40 },
    { current: 0, reference: 1, start: 40, duration: 60 },
    { current: 1, reference: 2, start: 100, duration: 10 },
    { current: 2, reference: 2, start: 110, duration: 200 }
  ])
  assert.deepEqual(playbackSteps(clip([10]), reference), [
    { current: 0, reference: 0, start: 0, duration: 40 },
    { current: 0, reference: 1, start: 40, duration: 60 },
    { current: 0, reference: 2, start: 100, duration: 60 }
  ])
})

test('combines reverse and ping-pong clips from their own bounds without duplicating endpoints', () => {
  const current = clip([5, 60, 30, 60], { from: 1, to: 3, direction: 'pingpong' })
  const reference = clip([100, 80, 60], { from: 0, to: 2, direction: 'reverse' })
  assert.deepEqual(playbackSteps(current).map(s => s.current), [1, 2, 3, 2])
  assert.deepEqual(playbackSteps(current, reference).map(s => [s.current, s.reference, s.duration]),
    [[1, 2, 60], [2, 1, 30], [3, 1, 50], [3, 0, 10], [2, 0, 90]])
  assert.deepEqual(clip([30], { from: 0, to: 0, direction: 'pingpong' }), [{ frame: 0, end: 30 }])
})

test('a frame at the browser timer limit ends exactly on the boundary', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const limit = 0x7fffffff
  let advances = 0
  scheduleStep(limit, 1, () => advances++)
  t.mock.timers.tick(limit - 1)
  assert.equal(advances, 0)
  t.mock.timers.tick(1)
  assert.equal(advances, 1)
})

test('the longest atlas hold advances once, after the full unsigned duration', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const limit = 0x7fffffff
  let advances = 0
  scheduleStep(0xffffffff, 1, () => advances++)
  t.mock.timers.tick(limit)
  assert.equal(advances, 0)
  t.mock.timers.tick(limit)
  assert.equal(advances, 0)
  t.mock.timers.tick(1)
  assert.equal(advances, 1)
})

test('pausing or changing speed cancels the pending part of a slow frame', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  let advances = 0
  const advance = () => advances++
  const limit = 0x7fffffff
  const cancel = scheduleStep((limit + 1) / 4, 0.25, advance)
  t.mock.timers.tick(limit)
  assert.equal(advances, 0)
  cancel()
  scheduleStep(100, 2, advance)
  t.mock.timers.tick(49)
  assert.equal(advances, 0)
  t.mock.timers.tick(1)
  assert.equal(advances, 1)
})

test('difference overlay counts changes in either direction and ignores transparent RGB', () => {
  const current = Uint8ClampedArray.of(7, 6, 5, 0, 10, 20, 30, 255, 8, 9, 1, 120, 0, 0, 0, 0, 2, 2, 2, 1)
  const reference = Uint8ClampedArray.of(0, 0, 0, 0, 10, 20, 30, 255, 8, 9, 1, 119, 6, 7, 8, 65, 3, 2, 2, 1)
  const original = reference.slice()
  assert.equal(highlightChanges(current, reference), 3)
  const pink = [255, 64, 153, 255]
  assert.deepEqual([...current], [7, 6, 5, 0, 10, 20, 30, 102, ...pink, ...pink, ...pink])
  assert.deepEqual(reference, original)
})
