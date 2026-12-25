'use strict'

// Match atelier diff's (name, zero-based occurrence) keys. Keep source order
// and include clips that exist on just one side of an offline comparison.
function clipChoices(...lists) {
  const totals = new Map(), choices = []
  for (const tags of lists) {
    const seen = new Map()
    for (const { name } of tags) {
      const occurrence = seen.get(name) ?? 0
      seen.set(name, occurrence + 1)
      if (occurrence < (totals.get(name) ?? 0)) continue
      totals.set(name, occurrence + 1)
      choices.push({ name, occurrence })
    }
  }
  for (const choice of choices) {
    choice.label = totals.get(choice.name) > 1 ? choice.name + ' (' + (choice.occurrence + 1) + ')' : choice.name
  }
  return choices
}

function clipIndex(choices, selected) {
  if (!selected) return -1 // All frames
  return choices.findIndex(c => c.name === selected.name && c.occurrence === selected.occurrence)
}

// Expand a tag once. End times are exclusive, including on the return leg.
function clipFrames(sprite, tag = { from: 0, to: sprite.frames.length - 1 }) {
  const order = Array.from({ length: tag.to - tag.from + 1 }, (_, i) => tag.from + i)
  if (tag.direction === 'reverse') order.reverse()
  if (tag.direction === 'pingpong') order.push(...order.slice(1, -1).reverse())
  let end = 0
  return order.map(frame => {
    // Reports can be built with older CLIs that exported zero-length frames.
    end += Math.max(1, sprite.frames[frame].duration_ms)
    return { frame, end }
  })
}

// Merge frame boundaries rather than stepping the two clips by frame number.
// Hold the last pose of the shorter clip until both restart together.
function playbackSteps(current = [], reference = []) {
  const duration = Math.max(current.at(-1)?.end ?? 0, reference.at(-1)?.end ?? 0)
  const steps = []
  let time = 0, a = 0, b = 0
  while (time < duration) {
    const end = Math.min(
      current[a + 1] ? current[a].end : duration,
      reference[b + 1] ? reference[b].end : duration
    )
    steps.push({ current: current[a]?.frame, reference: reference[b]?.frame, start: time, duration: end - time })
    if (current[a]?.end === end && current[a + 1]) a++
    if (reference[b]?.end === end && reference[b + 1]) b++
    time = end
  }
  return steps
}

function loopDuration(steps) {
  const last = steps.at(-1)
  return last.start + last.duration
}

// The report slider and both canvases must use the same wrapped time.
function playbackAt(steps, elapsed) {
  const time = Math.floor(elapsed % loopDuration(steps))
  const step = steps.findLast(s => s.start <= time)
  return { time, current: step.current, reference: step.reference }
}

// Browser timers accept at most a signed 32-bit delay. Slow playback can
// cross that limit even when the original frame duration fits.
function scheduleStep(duration, speed, advance) {
  let timer
  function wait(remaining) {
    const delay = Math.min(remaining, 0x7fffffff)
    timer = setTimeout(remaining > delay ? () => wait(remaining - delay) : advance, delay)
  }
  wait(duration / speed)
  return () => clearTimeout(timer)
}

// Highlight changed pixels in the current RGBA buffer. Invisible RGB values
// carry no visual information. Count an alpha-only change as a difference.
function highlightChanges(current, reference) {
  let changed = 0
  for (let i = 0; i < current.length; i += 4) {
    if (!current[i + 3] && !reference[i + 3]) continue
    if (current[i] === reference[i] && current[i + 1] === reference[i + 1] &&
        current[i + 2] === reference[i + 2] && current[i + 3] === reference[i + 3]) {
      current[i + 3] *= .4
    } else {
      current[i] = 255
      current[i + 1] = 64
      current[i + 2] = 153
      current[i + 3] = 255
      changed++
    }
  }
  return changed
}

if (typeof module !== 'undefined') module.exports = {
  clipChoices, clipIndex, clipFrames, playbackSteps, loopDuration, playbackAt, scheduleStep, highlightChanges
}
