/** Runtime for the version 1 JSON index emitted by atelier pack and build. */
export type Point = [number, number]
export type Rect = [number, number, number, number]
export interface Game {
  pivot?: Point
  sockets?: Record<string, Point>
  boxes?: Record<string, Rect>
  events?: string[]
}
export interface Frame {
  page: number
  rect: Rect
  offset: Point
  duration_ms: number
  game?: Game
}
export interface Tag {
  name: string
  from: number
  to: number
  direction: 'forward' | 'reverse' | 'pingpong'
}
export interface Sprite {
  source_size: Point
  frames: Frame[]
  tags: Tag[]
}
export interface Atlas {
  version: 1
  pages: { file: string, width: number, height: number }[]
  sprites: Record<string, Sprite>
}

function check(pass: unknown, detail: string): asserts pass {
  if (!pass) throw new Error('Invalid Atelier atlas or clip: ' + detail)
}
function record(v: unknown): v is Record<string, unknown> {
  return typeof v === 'object' && v !== null && !Array.isArray(v)
}
function integer(v: unknown, min = 0, max = 0xffffffff): v is number {
  return typeof v === 'number' && Number.isInteger(v) && v >= min && v <= max
}
function vector(v: unknown, n: number, min = 0): v is number[] {
  return Array.isArray(v) && v.length === n && v.every(x => integer(x, min, 65536))
}
function validGame(g: unknown): boolean {
  if (!record(g) || (g.pivot !== undefined && !vector(g.pivot, 2, -65536))) return false
  const { sockets = {}, boxes = {}, events = [] } = g
  if (!record(sockets) || !record(boxes) || !Array.isArray(events)) return false
  const names = [...Object.keys(sockets), ...Object.keys(boxes), ...events]
  return names.length <= 32 && names.every(x => typeof x === 'string' && x.trim().length > 0)
    && Object.values(sockets).every(p => vector(p, 2, -65536))
    && Object.values(boxes).every(b => vector(b, 4, -65536) && b[2] > 0 && b[3] > 0)
}

/** Validate before resolving any page filenames. */
export function parseAtlas(raw: unknown): Atlas {
  check(record(raw) && raw.version === 1 && Array.isArray(raw.pages)
    && raw.pages.length > 0 && record(raw.sprites), 'expected a version 1 index')
  const files = new Set<string>()
  let pixels = 0
  for (const p of raw.pages) {
    check(record(p) && typeof p.file === 'string' && /^[\p{L}\p{N}_-][\p{L}\p{N}_.-]*\.png$/u.test(p.file)
      && !files.has(p.file) && integer(p.width, 1) && integer(p.height, 1), 'page')
    files.add(p.file)
    pixels += p.width * p.height
  }
  check(pixels <= 64 * 1024 * 1024, 'page pixel budget')
  let total = 0
  for (const [name, s] of Object.entries(raw.sprites)) {
    check(name && record(s) && vector(s.source_size, 2, 1) && Array.isArray(s.frames)
      && s.frames.length > 0 && Array.isArray(s.tags), name + ' sprite')
    total += s.frames.length
    for (const f of s.frames) {
      check(record(f) && integer(f.page, 0, raw.pages.length - 1) && vector(f.rect, 4)
        && vector(f.offset, 2) && integer(f.duration_ms, 1)
        && (f.game === undefined || validGame(f.game)), name + ' frame or duration')
      const [x, y, w, h] = f.rect
      const page = raw.pages[f.page]
      check(w && h && x + w <= page.width && y + h <= page.height
        && f.offset[0] + w <= s.source_size[0] && f.offset[1] + h <= s.source_size[1], name + ' bounds')
    }
    for (const t of s.tags) {
      check(record(t) && typeof t.name === 'string' && integer(t.from)
        && integer(t.to, t.from, s.frames.length - 1)
        && (t.direction === 'forward' || t.direction === 'reverse' || t.direction === 'pingpong'), name + ' tag')
    }
  }
  check(total > 0 && total <= 16384, 'frame count')
  return raw as unknown as Atlas
}

export interface Clip {
  readonly sprite: Sprite
  readonly order: readonly number[]
  readonly duration: number
  indexAt(ms: number): number
  at(ms: number): Frame
}

/** Loop at exact integer millisecond boundaries without repeating ping-pong endpoints. */
export function clip(atlas: Atlas, name: string, tag?: string, occurrence = 0): Clip {
  check(Object.hasOwn(atlas.sprites, name), 'missing sprite ' + name)
  const sprite = atlas.sprites[name]
  const range = tag === undefined
    ? { from: 0, to: sprite.frames.length - 1, direction: 'forward' }
    : sprite.tags.filter(t => t.name === tag)[occurrence]
  check(range, 'missing tag ' + tag)
  const order = Array.from({ length: range.to - range.from + 1 }, (_, i) => i + range.from)
  if (range.direction === 'reverse') order.reverse()
  if (range.direction === 'pingpong') order.push(...order.slice(1, -1).reverse())
  let duration = 0
  const ends = order.map(i => duration += sprite.frames[i].duration_ms)
  function indexAt(ms: number) {
    if (!Number.isFinite(ms)) throw new RangeError('Expected a finite time in milliseconds')
    const t = ms % duration
    const local = t < 0 ? t + duration : t
    let lo = 0, hi = ends.length - 1
    while (lo < hi) {
      const mid = (lo + hi) >>> 1
      if (local < ends[mid]) hi = mid
      else lo = mid + 1
    }
    return order[lo]
  }
  return { sprite, order, duration, indexAt, at: ms => sprite.frames[indexAt(ms)] }
}

/** Resolve numbered PNGs beside the index. */
export async function loadAtlas(url: string | URL, signal?: AbortSignal) {
  const response = await fetch(url, {signal})
  if (!response.ok) throw new Error('Atelier index HTTP ' + response.status)
  const atlas = parseAtlas(await response.json())
  const pages: HTMLImageElement[] = []
  for (const p of atlas.pages) {
    signal?.throwIfAborted()
    const image = new Image()
    image.src = new URL(p.file, response.url).href
    await image.decode()
    check(image.naturalWidth === p.width && image.naturalHeight === p.height, p.file + ' dimensions')
    pages.push(image)
  }
  return { atlas, pages }
}

/** Place the original untrimmed top left at x,y. */
export function draw(ctx: CanvasRenderingContext2D, pages: readonly CanvasImageSource[],
    frame: Frame, x: number, y: number) {
  const [sx, sy, w, h] = frame.rect
  ctx.drawImage(pages[frame.page], sx, sy, w, h, x + frame.offset[0], y + frame.offset[1], w, h)
}

/** Register Phaser subframes on already loaded textures, once per sprite. */
interface PhaserTexture {
  add(name: string, source: number, x: number, y: number, w: number, h: number): unknown
}
export function phaserFrames(sprite: Sprite, prefix: string, textures: readonly PhaserTexture[]) {
  return sprite.frames.map((frame, i) => {
    const key = prefix + '/' + i
    check(textures[frame.page]?.add(key, 0, ...frame.rect), 'missing page or duplicate Phaser frame ' + key)
    return { key, page: frame.page, offset: frame.offset }
  })
}

/** Pass PixiJS Rectangle and the source for each loaded texture. */
export function pixiFrames<S, R>(sprite: Sprite, sources: readonly S[],
    Rectangle: new (x: number, y: number, w: number, h: number) => R) {
  return sprite.frames.map(({ page, rect, offset }) => {
    check(sources[page], 'missing PixiJS page')
    return {
      source: sources[page],
      frame: new Rectangle(...rect),
      orig: new Rectangle(0, 0, ...sprite.source_size),
      trim: new Rectangle(...offset, rect[2], rect[3])
    }
  })
}

export interface Attachment {
  clip: Clip
  socket?: string
  offset?: Point
  /** Override the base clock to play an independent sequence. */
  ms?: number
}

/** Canvas, Phaser and PixiJS all accept the same untrimmed placement. */
export function compose(base: Clip, ms: number, x: number, y: number, parts: readonly Attachment[]) {
  const pose = base.at(ms)
  const placements = [{ frame: pose, x, y }]
  for (const part of parts) {
    const frame = part.clip.at(part.ms ?? ms)
    const [dx, dy] = part.offset ?? [0, 0]
    let px = x + dx, py = y + dy
    if (part.socket !== undefined) {
      const sockets = pose.game?.sockets
      check(sockets && Object.hasOwn(sockets, part.socket), 'missing socket ' + part.socket)
      const [sx, sy] = sockets[part.socket]
      const [ax, ay] = frame.game?.pivot ?? [0, 0]
      px += sx - ax
      py += sy - ay
    }
    placements.push({ frame, x: px, y: py })
  }
  return placements
}

/** Emit each crossed frame entry once, including skipped frames and wraparound.
 * Start with previousMs = -1 to include the first frame at t=0.
 */
export function* eventsBetween(c: Clip, previousMs: number, nowMs: number) {
  if (!Number.isFinite(previousMs) || previousMs < -1 || !Number.isFinite(nowMs)
      || nowMs < previousMs || nowMs > Number.MAX_SAFE_INTEGER) {
    throw new RangeError('Expected increasing playback times')
  }
  let at = Math.max(0, Math.floor(previousMs / c.duration)) * c.duration
  while (at <= nowMs) {
    for (const index of c.order) {
      if (at > nowMs) return
      const frame = c.sprite.frames[index]
      if (at > previousMs) {
        for (const name of frame.game?.events ?? []) yield { at, index, name }
      }
      at += frame.duration_ms
    }
  }
}
