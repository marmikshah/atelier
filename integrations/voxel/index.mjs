// Pixel projection for Atelier's voxel drawing operation. The model and its
// timeline are independent of placement in the game and of the camera clock.
const FP = 65536
const sin = Array.from({length: 91}, (_, i) => Math.round(Math.sin(i * Math.PI / 180) * FP))
const integer = (v, lo, hi) => Number.isInteger(v) && v >= lo && v <= hi
const coord = n => integer(n, -256, 256)
const extent = n => integer(n, 1, 256)
const check = (ok, message) => { if (!ok) throw new RangeError('voxel: ' + message) }

// Interpolate on the native renderer's millidegree grid, including between
// integer angles. Rounding in the positive quadrant preserves mirror symmetry.
function sine(yaw) {
  const turn = yaw % 360000
  const m = Math.min(turn, 360000 - turn)
  const q = Math.min(m, 180000 - m)
  const i = Math.floor(q / 1000)
  const s = sin[i] + Math.round((sin[Math.min(i + 1, 90)] - sin[i]) * (q % 1000) / 1000)
  return turn > 180000 ? -s : s
}

function color(value, palette) {
  if (integer(value, 0, 255)) value = palette[value]
  if (typeof value === 'string' && /^#[0-9a-f]{6}([0-9a-f]{2})?$/i.test(value)) {
    value = value.slice(1).match(/../g).map(n => parseInt(n, 16))
  }
  check(Array.isArray(value) && integer(value.length, 3, 4) && value.every(n => integer(n, 0, 255)),
    'expected RGB, RGBA, hex or a palette index')
  const [r, g, b, a = 255] = value
  return a ? new Uint32Array(Uint8Array.of(r, g, b, a).buffer)[0] : 0
}

function validate({x, y, size = 1, period, angle_deg = 45, colors, boxes, rig, game}) {
  check([x, y].every(n => integer(n, -2147483648, 2147483647)), 'invalid origin')
  check(integer(size, 1, 64) && Number.isFinite(angle_deg), 'invalid size or angle')
  check(period === undefined || integer(period, 1, 2147483647), 'invalid camera period')
  check(Array.isArray(colors) && integer(colors.length, 3, 256) && colors.length % 3 === 0,
    'expected X, Y and top colors per material')
  const material = n => integer(n, 0, colors.length / 3 - 1)
  const joints = new Set()
  if (rig !== undefined) {
    check(rig?.joints && typeof rig.joints === 'object' && !Array.isArray(rig.joints), 'expected joints')
    const tracks = Object.entries(rig.joints)
    check(integer(tracks.length, 1, 128), 'expected 1 to 128 joints')
    check(rig.start === undefined || integer(rig.start, 0, 4095), 'invalid rig start frame')
    check(rig.period === undefined || integer(rig.period, 1, 4096), 'invalid rig period')
    let keys = 0
    for (const [name, track] of tracks) {
      check(name.trim() && name.length <= 64 && Array.isArray(track) && track.length, 'invalid joint track')
      joints.add(name)
      keys += track.length
      check(keys <= 4096, 'too many joint keys')
      let last = -1
      for (const key of track) {
        check(Array.isArray(key) && key.length === 4 && integer(key[0], last + 1, (rig.period ?? 4096) - 1)
          && key.slice(1).every(coord), 'invalid or unordered joint key')
        last = key[0]
      }
    }
    const bones = rig.bones ?? []
    check(Array.isArray(bones) && bones.length <= 512, 'invalid bones')
    for (const b of bones) {
      check(Array.isArray(b) && b.length === 4 && joints.has(b[0]) && joints.has(b[1])
        && extent(b[2]) && material(b[3]), 'invalid bone')
    }
  }
  check(Array.isArray(boxes) && boxes.length <= 512 && (boxes.length || rig?.bones?.length), 'expected boxes or bones')
  for (const b of boxes) {
    check(Array.isArray(b) && (b.length === 7 || (b.length === 8 && joints.has(b[7])))
      && b.slice(0, 3).every(coord) && b.slice(3, 6).every(extent) && material(b[6]), 'invalid box or joint')
  }
  if (game) {
    for (const joint of Object.values(game.sockets ?? {})) check(joints.has(joint), 'unknown socket joint')
    const box = game.collision
    if (box != null) check(Array.isArray(box) && box.length === 4 && box.every(Number.isInteger) &&
      box[2] > 0 && box[3] > 0, 'invalid collision box')
  }
}

function between(a, b, t, span) {
  return a.map((v, i) => v + Math.round((b[i] - v) * t / span))
}

function sample(track, time, period, size) {
  const position = key => key.slice(1).map(v => v * size)
  const i = track.findIndex(key => key[0] > time)
  if (i < 1 && !period) return position(i === 0 ? track[0] : track.at(-1))
  const a = i < 1 ? track.at(-1) : track[i - 1]
  const b = i < 0 ? track[0] : track[i]
  return between(position(a), position(b),
    time - a[0] + (i === 0 ? period : 0), b[0] - a[0] + (i < 1 ? period : 0))
}

function pose({boxes, rig, size = 1}, time) {
  const joints = new Map()
  const blocks = []
  let cost = 0
  function add(x, y, z, w, d, h, m) {
    cost += (w + d + 2) * (Math.floor((w + d) / 2) + h + 2)
    check(cost <= 64 * 1024 * 1024 && blocks.length < 512, 'pose exceeds box or pixel budget')
    blocks.push([x, y, z, w, d, h, m])
  }
  for (const [name, track] of Object.entries(rig?.joints ?? {})) {
    joints.set(name, sample(track, time, rig.period, size))
  }
  for (const [from, to, width, m] of rig?.bones ?? []) {
    const a = joints.get(from), b = joints.get(to)
    const side = width * size, r = Math.floor(side / 2)
    const span = Math.max(...a.map((v, i) => Math.abs(v - b[i])))
    const steps = Math.ceil(span / Math.max(1, r))
    for (let i = 0; i <= steps; i++) {
      const [x, y, z] = between(a, b, i, steps || 1)
      add(x - r, y - r, z - r, side, side, side, m)
    }
  }
  for (const [x, y, z, w, d, h, m, joint] of boxes) {
    const [dx, dy, dz] = joints.get(joint) ?? [0, 0, 0]
    add(x * size + dx, y * size + dy, z * size + dz, w * size, d * size, h * size, m)
  }
  return {blocks, joints}
}

// Like the character exporter, use only the lowest blocks for the default
// footprint. An explicit collision rectangle stays fixed through turns.
function metadata({x, y, game}, blocks, project, sockets, events) {
  let feet
  if (game.collision) {
    const [dx, dy, w, h] = game.collision
    feet = [x + dx, y + dy, w, h]
  } else {
    const floor = Math.min(...blocks.map(b => b[2]))
    let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity
    for (const [u, v, z, w, d] of blocks) {
      if (z !== floor) continue
      for (const a of [u, u + w]) for (const b of [v, v + d]) {
        const [px, py] = project(a, b)
        left = Math.min(left, Math.floor(px))
        top = Math.min(top, Math.floor(py))
        right = Math.max(right, Math.ceil(px))
        bottom = Math.max(bottom, Math.ceil(py))
      }
    }
    feet = [x + left, y + top, Math.max(1, right - left), Math.max(1, bottom - top)]
  }
  const record = {pivot: [x, y], boxes: {feet}}
  const names = Object.entries(game.sockets ?? {})
  if (names.length) record.sockets = Object.fromEntries(names.map(([name, joint]) => [name, sockets[joint]]))
  if (events?.length) record.events = events.slice()
  return record
}

// Orthographic ray / box intersections at pixel centers. Rows in a column
// share the same horizontal ray. At equal depth the last box wins.
function raster(model, time, yaw, width, height, colors, outline, depths, events) {
  const {blocks, joints} = pose(model, time)
  const pixels = new Uint32Array(width * height)
  const {x: ox, y: oy} = model
  const s = sine(yaw), c = sine(yaw + 90000)
  depths.fill(-Infinity)
  for (const [x, y, z, w, d, h, m] of blocks) {
    const left = Math.floor(ox + (c*x - s*y + Math.min(0, c*w) - Math.max(0, s*d)) / FP) - 1
    const right = Math.ceil(ox + (c*x - s*y + Math.max(0, c*w) - Math.min(0, s*d)) / FP) + 1
    for (let col = Math.max(0, left); col < Math.min(width, right); col++) {
      const u = col - ox + .5
      const X = Math.trunc(c*u), Y = Math.trunc(-s*u)
      let x0 = -Infinity, x1 = Infinity, y0 = -Infinity, y1 = Infinity
      if (s) {
        x0 = Math.trunc(((x + (s < 0 ? w : 0))*FP - X) * FP / s)
        x1 = Math.trunc(((x + (s < 0 ? 0 : w))*FP - X) * FP / s)
      } else if (X < x*FP || X >= (x+w)*FP) continue
      if (c) {
        y0 = Math.trunc(((y + (c < 0 ? d : 0))*FP - Y) * FP / c)
        y1 = Math.trunc(((y + (c < 0 ? 0 : d))*FP - Y) * FP / c)
      } else if (Y < y*FP || Y >= (y+d)*FP) continue
      const far = Math.max(x0, y0), near = Math.min(x1, y1)
      if (far >= near) continue
      const row = (t, altitude) => oy - altitude + Math.floor((Math.trunc(t/2) + FP/2 - 1) / FP)
      const start = Math.max(0, row(far, z+h)), end = Math.min(height, row(near, z))
      for (let r = start; r < end; r++) {
        const top = 2 * ((r - oy + z + h)*FP + FP/2)
        const depth = Math.min(near, top), k = r * width + col
        if (depth >= depths[k]) {
          depths[k] = depth
          pixels[k] = colors[3*m + (top < near ? 2 : y1 <= x1 ? 1 : 0)]
        }
      }
    }
  }
  if (outline) {
    // Keep the original mask separate so new outline pixels never propagate.
    for (let i = 0; i < pixels.length; i++) depths[i] = pixels[i]
    for (let i = 0; i < pixels.length; i++) {
      if (!depths[i] && (depths[i-width] || depths[i+width] ||
        (i % width && depths[i-1]) || (i % width !== width-1 && depths[i+1]))) pixels[i] = outline
    }
  }
  const project = (x, y) => [(c*x - s*y) / FP, (s*x + c*y) / (2*FP)]
  const sockets = Object.create(null)
  for (const [name, [x, y, z]] of joints) {
    const [px, py] = project(x, y)
    sockets[name] = [ox + Math.round(px), oy + Math.round(py) - z]
  }
  const view = {width, height, data: new Uint8ClampedArray(pixels.buffer), sockets}
  if (model.game) view.game = metadata(model, blocks, project, sockets, events)
  return view
}

export class VoxelSprite {
  #model
  #options
  #colors
  #outline
  #depths
  #surface
  #last
  #cache = new Map()

  constructor(model, {width, height, palette = [], outline, cacheSize = 0}) {
    check(integer(width, 1, 4096) && integer(height, 1, 4096), 'invalid canvas dimensions')
    check(integer(cacheSize, 0, 4096) && cacheSize * width * height <= 16 * 1024 * 1024, 'invalid cache size')
    this.#options = {width, height, palette: structuredClone(palette), cacheSize}
    this.#outline = outline === undefined ? 0 : color(outline, palette)
    this.update(model)
    this.#depths = new Float64Array(width * height)
  }

  // Read a single tagged action from the JSON pass produced by atelier voxel.
  // Each action has uniform timing and geometry even if its draw is split.
  static clip({ops}, name, {cacheSize = 0} = {}) {
    const find = (tool, when = () => true) =>
      ops.find(op => op.name === tool && when(op.arguments))?.arguments
    const tag = find('doc_add_tag', a => a.name === name)
    check(tag && integer(tag.from, 0, 4095) && integer(tag.to, tag.from, 4095), 'unknown clip ' + name)
    const model = find('doc_draw', a => a.op === 'voxel' && a.frame === tag.from)
    check(model, 'expected a generated voxel clip')
    const doc = find('doc_new')
    const sprite = new VoxelSprite(model, {
      width: doc.width, height: doc.height, cacheSize,
      palette: find('doc_palette')?.colors, outline: find('doc_fx', a => a.op === 'outline')?.color
    })
    let count = 1, delay
    for (const op of ops) {
      if (op.name !== 'doc_frame') continue
      const a = op.arguments
      if (a.op === 'add') count += a.count
      if (tag.from < count) {
        delay = a.duration_ms
        break
      }
    }
    check(integer(delay, 1, 0xffffffff), 'invalid clip duration')
    const frames = tag.to - tag.from + 1
    function frameAt(ms) {
      check(Number.isFinite(ms) && ms >= 0, 'invalid playback time')
      return tag.from + Math.floor(ms / delay) % frames
    }
    return {sprite, frames, durationMs: frames * delay, frameAt}
  }

  // Replace whole fields atomically. A changed model cannot reuse old views.
  update(patch) {
    const model = {...this.#model, ...structuredClone(patch)}
    validate(model)
    const colors = model.colors.map(c => color(c, this.#options.palette))
    pose(model, 0)
    this.#model = model
    this.#colors = colors
    this.#last = null
    this.#cache.clear()
  }

  render({frame = 0, angle} = {}) {
    const m = this.#model
    const degrees = angle ?? m.angle_deg ?? 45
    check(Number.isSafeInteger(frame) && frame >= 0 && Number.isFinite(degrees), 'invalid frame or angle')
    const turn = degrees % 360
    let yaw = Math.round((turn < 0 ? turn + 360 : turn) * 1000)
    if (angle === undefined && m.period) yaw += Math.floor((frame % m.period) * 360000 / m.period)
    yaw %= 360000
    const local = m.rig ? Math.max(0, frame - (m.rig.start ?? 0)) : 0
    const time = m.rig?.period ? local % m.rig.period : local
    const events = m.game?.events?.[frame]
    const key = time + '/' + yaw + (events ? '/' + frame : '')
    const cache = this.#cache
    const {width, height, cacheSize} = this.#options
    let view = cache.get(key)
    if (view) cache.delete(key)
    else view = raster(m, time, yaw, width, height, this.#colors, this.#outline, this.#depths, events)
    if (cacheSize) {
      if (cache.size === cacheSize) cache.delete(cache.keys().next().value)
      cache.set(key, view)
    }
    return view
  }

  draw(ctx, x, y, {scale = 1, ...view} = {}) {
    check(Number.isFinite(scale) && scale > 0, 'invalid scale')
    const image = this.render(view)
    const {width, height, data} = image
    if (!this.#surface) {
      const canvas = typeof OffscreenCanvas === 'function'
        ? new OffscreenCanvas(width, height)
        : document.createElement('canvas')
      canvas.width = width
      canvas.height = height
      this.#surface = canvas.getContext('2d')
    }
    if (image !== this.#last) {
      this.#surface.putImageData(new ImageData(data, width, height), 0, 0)
      this.#last = image
    }
    const smooth = ctx.imageSmoothingEnabled
    ctx.imageSmoothingEnabled = false
    ctx.drawImage(this.#surface.canvas, Math.round(x - this.#model.x * scale),
      Math.round(y - this.#model.y * scale), Math.round(width * scale), Math.round(height * scale))
    ctx.imageSmoothingEnabled = smooth
    return image
  }
}
