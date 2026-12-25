'use strict'
const { constants } = require('node:fs')
const { lstat, open } = require('node:fs/promises')
const path = require('node:path')

function check(valid, detail) {
  if (!valid) throw new Error('Invalid Atelier atlas. ' + detail)
}

function integer(value, min, max) {
  return Number.isInteger(value) && value >= min && value <= max
}

function vector(value, length, min = 0, max = 8192) {
  return Array.isArray(value) && value.length === length && value.every(n => integer(n, min, max))
}

// Check the whole index before resolving any files. The limits match the
// packer's documents and pages, with a smaller pixel budget for the webview.
function validate(index) {
  check(index?.version === 1 && Array.isArray(index.pages) && integer(index.pages.length, 1, 16384)
    && index.sprites && typeof index.sprites === 'object' && !Array.isArray(index.sprites),
    'Expected a version 1 index with pages and sprites.')
  const files = new Set()
  let pixels = 0
  for (const page of index.pages) {
    check(typeof page?.file === 'string' && /^[\p{L}\p{N}_-][\p{L}\p{N}_.-]*\.png$/u.test(page.file)
      && !files.has(page.file), 'Each page must name a distinct sibling PNG file.')
    files.add(page.file)
    check(integer(page.width, 1, 8192) && integer(page.height, 1, 8192), 'Invalid page size.')
    pixels += page.width * page.height
  }
  check(pixels <= 16 * 1024 * 1024, 'Preview exceeds 16 megapixels.')

  let total = 0
  for (const [name, sprite] of Object.entries(index.sprites)) {
    check(name && vector(sprite?.source_size, 2, 1, 4096) && Array.isArray(sprite.frames)
      && integer(sprite.frames.length, 1, 4096) && Array.isArray(sprite.tags)
      && sprite.tags.length <= 4096, 'Invalid sprite ' + name)
    total += sprite.frames.length
    check(total <= 16384, 'Too many frames.')
    for (const frame of sprite.frames) {
      check(integer(frame?.page, 0, index.pages.length - 1) && vector(frame.rect, 4)
        && vector(frame.offset, 2) && integer(frame.duration_ms, 1, 0xffffffff),
        'Invalid frame or duration in ' + name)
      const page = index.pages[frame.page]
      const [x, y, w, h] = frame.rect
      check(w && h && x + w <= page.width && y + h <= page.height
        && frame.offset[0] + w <= sprite.source_size[0] && frame.offset[1] + h <= sprite.source_size[1],
        'Frame outside page or canvas in ' + name)
      const events = frame.game?.events
      check(events === undefined || (Array.isArray(events) && events.length <= 32
        && events.every(e => typeof e === 'string' && e.trim() && Buffer.byteLength(e) <= 96)),
        'Invalid frame events in ' + name)
    }
    for (const tag of sprite.tags) {
      check(typeof tag?.name === 'string' && Buffer.byteLength(tag.name) <= 1024
        && integer(tag.from, 0, sprite.frames.length - 1)
        && integer(tag.to, tag.from, sprite.frames.length - 1)
        && ['forward', 'reverse', 'pingpong'].includes(tag.direction), 'Invalid animation tag in ' + name)
    }
  }
  check(total > 0, 'No sprites to preview.')
}

// Signature, length and type of the first PNG chunk. Check the actual
// dimensions before asking the webview to decode potentially large images.
const pngHeader = Buffer.from('89504e470d0a1a0a0000000d49484452', 'hex')

async function loadAtlas(index, dir, signal) {
  validate(index)
  const pages = []
  let remaining = 24 * 1024 * 1024
  for (const { file, width, height } of index.pages) {
    signal.throwIfAborted()
    const name = path.join(dir, file)
    const info = await lstat(name)
    check(info.isFile(), file + ' must be a regular file. Symbolic links are unsupported.')
    remaining -= info.size
    check(remaining >= 0, 'Preview exceeds 24 MiB.')
    // Bound the read even if a rebuild changes the file after lstat.
    const handle = await open(name, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    try {
      const data = Buffer.alloc(info.size)
      const { bytesRead } = await handle.read(data)
      check(bytesRead === data.length && bytesRead >= 33 && data.subarray(0, 16).equals(pngHeader)
        && data.readUInt32BE(16) === width && data.readUInt32BE(20) === height,
        file + ' must be a PNG matching the indexed dimensions.')
      signal.throwIfAborted()
      pages.push(data.toString('base64'))
    } finally {
      await handle.close()
    }
  }
  return { sprites: index.sprites, pages }
}

module.exports = { loadAtlas }
