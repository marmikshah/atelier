'use strict'

// Expand a tag once. End times are exclusive, including on the return leg.
function clipFrames(sprite, tag = { from: 0, to: sprite.frames.length - 1 }) {
  const order = Array.from({ length: tag.to - tag.from + 1 }, (_, i) => tag.from + i)
  if (tag.direction === 'reverse') order.reverse()
  if (tag.direction === 'pingpong') order.push(...order.slice(1, -1).reverse())
  let end = 0
  return order.map(frame => {
    end += sprite.frames[frame].duration_ms
    return { frame, end }
  })
}

// Merge frame boundaries rather than stepping the two clips by frame number.
// Hold the last pose of the shorter clip until both restart together.
function playbackSteps(current, reference = []) {
  const duration = Math.max(current.at(-1).end, reference.at(-1)?.end ?? 0)
  const steps = []
  let time = 0, a = 0, b = 0
  while (time < duration) {
    const end = Math.min(
      current[a + 1] ? current[a].end : duration,
      reference[b + 1] ? reference[b].end : duration
    )
    steps.push({ current: current[a].frame, reference: reference[b]?.frame, start: time, duration: end - time })
    if (current[a].end === end && current[a + 1]) a++
    if (reference[b]?.end === end && reference[b + 1]) b++
    time = end
  }
  return steps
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

if (typeof module !== 'undefined') module.exports = { clipFrames, playbackSteps, highlightChanges }
