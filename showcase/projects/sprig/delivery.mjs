import { terrace } from './terrace.mjs'

const canvas = document.querySelector('canvas')
const ctx = canvas.getContext('2d')
ctx.imageSmoothingEnabled = false
const task = document.querySelector('#task')
const status = document.querySelector('#status')
const pose = document.querySelector('#pose')
const run = document.querySelector('#run')
const debug = document.querySelector('#debug')
const reduce = matchMedia('(prefers-reduced-motion: reduce)')

async function load() {
  const response = await fetch('generated/game.json')
  if (!response.ok) throw new Error('Missing game atlas')
  const { sprites, pages } = await response.json()
  const textures = await Promise.all(
    pages.map(async ({ file }) => {
      const image = new Image()
      if (!/^game-\d+\.png$/.test(file)) throw new Error('Unexpected atlas page')
      image.src = new URL(file, response.url)
      await image.decode()
      return image
    }),
  )
  const shrine = await (await fetch('sakura.json')).json()
  const colors = shrine.ops.find(op => op.name === 'doc_palette').arguments.colors
  return { sprites, textures, background: terrace(colors) }
}

const { sprites, textures, background } = await load().catch(error => {
  status.textContent = 'Build the Sprig project with atelier build, then serve this folder over HTTP.'
  throw error
})

// Use names so changing the order of clips or packing multiple pages is safe.
const clips = new Map()
for (const { name, from, to } of sprites.sprig.tags) {
  clips.set(name, sprites.sprig.frames.slice(from, to + 1))
}
const van = { frame: sprites.van.frames[0], x: 116, y: 186, scale: 1.3 }
const shrine = { frame: sprites.sakura.frames[0], x: 503, y: 201, scale: 1.4 }
const potion = { frame: sprites.potion.frames[0], x: 353, y: 275, scale: 0.41 }
const hero = { frame: clips.get('idle_se')[0], x: 225, y: 242, scale: 0.8 }
const headings = ['s', 'sw', 'w', 'nw', 'n', 'ne', 'e', 'se']
const goals = [
  { name: 'Collect potion', point: [353, 275], arrow: [353, 204] },
  { name: 'Light shrine', point: [485, 236], arrow: [461, 173] },
  { name: 'Return to van', point: [143, 232], arrow: [122, 48] },
]
const keys = new Set()
let stage = 0,
  route = [],
  particles = [],
  time = 0
let facing = 7,
  stride = 0,
  action = '',
  elapsed = 0

// All game metadata is in the original, untrimmed canvas.
function world(obj, [u, v]) {
  const [px, py] = obj.frame.game.pivot
  return [obj.x + (u - px) * obj.scale, obj.y + (v - py) * obj.scale]
}

function bounds(obj) {
  const box = obj.frame.game.boxes[obj === hero ? 'feet' : 'base']
  return [...world(obj, box), box[2] * obj.scale, box[3] * obj.scale]
}

function draw(obj, lift = 0) {
  const { frame, scale } = obj
  const [sx, sy, w, h] = frame.rect
  const [x, y] = world(obj, frame.offset)
  ctx.drawImage(
    textures[frame.page],
    sx,
    sy,
    w,
    h,
    Math.round(x),
    Math.round(y - lift),
    Math.round(w * scale),
    Math.round(h * scale),
  )
}

// Expand a prop by the character footprint so movement tests use just one point.
function contact(obj) {
  const [x, y, w, h] = bounds(obj)
  const [hx, hy, hw, hh] = bounds(hero)
  return [x - hw + hero.x - hx, y - hh + hero.y - hy, x + w + hero.x - hx, y + h + hero.y - hy]
}
const inside = ([x, y], [l, t, r, b]) => x > l && x < r && y > t && y < b
const walls = [van, shrine].map(contact)
const blocked = p => walls.some(w => inside(p, w))
const position = () => [hero.x, hero.y]
const distance = ([x, y], [u, v]) => Math.hypot(x - u, 2 * (y - v))
function clamp(x, y) {
  const u = Math.max(39, Math.min(601, x))
  const edge = Math.max(0, Math.abs(u - 320) - 210)
  return [u, Math.max(135 + edge * 0.15, Math.min(301 - edge * 0.33, y))]
}

// Find the shortest clear route through the corners of the two obstacles.
function clear([x, y], [u, v]) {
  for (const [l, t, r, b] of walls) {
    if (Math.max(x, u) <= l || Math.min(x, u) >= r || Math.max(y, v) <= t || Math.min(y, v) >= b) continue
    if (x === u || y === v) return false
    const a = (l - x) / (u - x),
      c = (r - x) / (u - x),
      d = (t - y) / (v - y),
      e = (b - y) / (v - y)
    if (Math.max(Math.min(a, c), Math.min(d, e)) < Math.min(Math.max(a, c), Math.max(d, e))) return false
  }
  return true
}
function go(end) {
  if (blocked(end)) return
  const start = position()
  if (clear(start, end)) {
    route = [end]
    return
  }
  const corners = walls.flatMap(([l, t, r, b]) => [
    [l, t],
    [r, t],
    [r, b],
    [l, b],
  ])
  const unseen = new Set([start, end, ...corners])
  const cost = new Map([[start, 0]])
  const via = new Map()
  route = []
  while (unseen.size) {
    const first = [...unseen].filter(p => cost.has(p)).sort((a, b) => cost.get(a) - cost.get(b))[0]
    if (!first) return
    if (first === end) {
      for (let p = end; p !== start; p = via.get(p)) route.unshift(p)
      return
    }
    unseen.delete(first)
    for (const next of unseen) {
      const length = cost.get(first) + distance(first, next)
      if (length < (cost.get(next) ?? Infinity) && clear(first, next)) {
        cost.set(next, length)
        via.set(next, first)
      }
    }
  }
}

function interact() {
  if (stage === 0 ? !inside(position(), contact(potion)) : distance(position(), goals[stage].point) > 25)
    return
  route = []
  stage = (stage + 1) % goals.length
  task.textContent = goals[stage].name
  status.textContent = ['Delivered! Another potion is ready.', 'Potion collected.', 'Shrine lit!'][stage]
}

function move(dt) {
  const step = keys.has('Shift') || run.getAttribute('aria-pressed') === 'true' ? 'run' : 'walk'
  const travel = dt * (step === 'run' ? 148 : 78)
  const dx = Number(keys.has('ArrowRight')) - Number(keys.has('ArrowLeft'))
  const dy = Number(keys.has('ArrowDown')) - Number(keys.has('ArrowUp'))
  const old = position()
  if (dx || dy) {
    route = []
    const d = travel / Math.hypot(dx, dy)
    const [x, y] = clamp(hero.x + dx * d, hero.y + (dy * d) / 2)
    if (!blocked([x, hero.y])) hero.x = x
    if (!blocked([hero.x, y])) hero.y = y
  } else if (route.length) {
    const [x, y] = route[0]
    const d = distance(old, route[0])
    if (d <= travel) {
      hero.x = x
      hero.y = y
      route.shift()
    } else {
      hero.x += ((x - hero.x) * travel) / d
      hero.y += ((y - hero.y) * travel) / d
    }
  }
  const moved = distance(old, position())
  if (!moved) return 'idle'
  facing = (8 + Math.round((Math.atan2(old[0] - hero.x, 2 * (hero.y - old[1])) * 4) / Math.PI)) % 8
  // Preserve the stride phase across turns. A run covers more ground per cycle.
  stride = (stride + moved / ((step === 'run' ? 80 : 44) * hero.scale)) % 1
  interact()
  return step
}

function animate(dt) {
  const mode = action || move(dt)
  const name = mode + '_' + headings[facing]
  const frames = clips.get(name)
  // The character compiler gives all poses in a clip the same duration.
  const duration = frames[0].duration_ms
  let index
  if (action) {
    index = Math.floor(elapsed / duration)
    elapsed += dt * 1000
    if (elapsed >= duration * frames.length) action = ''
  } else if (mode === 'idle') {
    index = reduce.matches ? 0 : Math.floor((time * 1000) / duration) % frames.length
  } else index = Math.floor(stride * frames.length)

  if (hero.frame === frames[index] && pose.textContent) return
  hero.frame = frames[index]
  pose.textContent = name + ' · ' + (index + 1) + '/' + frames.length
  for (const event of hero.frame.game.events ?? []) {
    if (reduce.matches) continue
    const strike = event === 'strike',
      hurt = event === 'hurt'
    const [x, y] = strike
      ? world(hero, hero.frame.game.sockets.handR)
      : hurt
        ? [hero.x, hero.y - 45]
        : position()
    particles.push({
      x,
      y,
      born: time,
      color: strike ? '#ffdc5a' : hurt ? '#ff607a' : '#fff6db',
      big: strike || hurt || event === 'land',
    })
  }
}

function oval(x, y, w, h, color) {
  ctx.fillStyle = color
  ctx.beginPath()
  ctx.ellipse(x, y, w, h, 0, 0, 2 * Math.PI)
  ctx.fill()
}

function inspect(obj) {
  const rect = bounds(obj)
  for (const [color, width] of [
    ['#151829', 5],
    ['#fff', 2],
  ]) {
    ctx.strokeStyle = color
    ctx.lineWidth = width
    ctx.strokeRect(...rect)
    for (const point of Object.values(obj.frame.game.sockets ?? {})) {
      const [x, y] = world(obj, point)
      ctx.strokeRect(x - 3, y - 3, 6, 6)
    }
  }
  ctx.fillStyle = '#ff5522'
  ctx.fillRect(obj.x - 3, obj.y - 3, 6, 6)
}

function paint() {
  const t = reduce.matches ? 0 : time
  ctx.drawImage(background, 0, 0, canvas.width, canvas.height)
  const objects = [hero, van, shrine]
  if (!stage) objects.push(potion)
  for (const item of objects) {
    const [, , w, h] = bounds(item)
    oval(item.x, item.y, w * 0.6, h * 0.55, '#3026414e')
  }
  if (route.length) oval(...route.at(-1), 10, 5, '#fff5bb')
  for (const item of objects.sort((a, b) => a.y - b.y)) {
    if (item === shrine) {
      if (stage === 2) oval(500, 110, 93, 92, '#ffd74566')
      draw(shrine, 17 + 3 * Math.sin(t * 2))
      if (stage === 2)
        for (let i = 0; i < 14; i++) {
          const a = (i * Math.PI) / 7 + t * 0.4
          const x = 500 + 80 * Math.cos(a),
            y = 110 + 86 * Math.sin(a)
          ctx.fillStyle = '#fffac0'
          ctx.fillRect(x - 1, y - 5, 2, 10)
          ctx.fillRect(x - 4, y - 1, 8, 2)
        }
    } else if (item === potion) draw(potion, 5 + 3 * Math.sin(t * 4))
    else draw(item)
    if (item === hero && stage === 1) {
      const hand = hero.frame.game.sockets[facing < 4 ? 'handR' : 'handL']
      const [x, y] = world(hero, hand)
      draw({ ...potion, x, y: y + 4, scale: 0.18 })
    }
  }
  particles = particles.filter(p => time - p.born < 0.28)
  for (const p of particles) {
    const age = (time - p.born) / 0.28
    ctx.fillStyle = p.color
    ctx.globalAlpha = 1 - age
    const n = p.big ? 4 : 1
    for (let i = -n; i <= n; i++)
      ctx.fillRect(p.x + i * age * 10, p.y - (n + 1 - Math.abs(i)) * age * 6, 4, 3)
  }
  ctx.globalAlpha = 1
  if (!route.length) {
    const [x, y] = goals[stage].arrow
    const top = Math.round(y + Math.sin(5 * t) * 3)
    for (let i = 0; i < 7; i++) {
      ctx.fillStyle = '#25192f'
      ctx.fillRect(x - 12 + i * 2, top + 2 * i, 26 - i * 4, 6)
      ctx.fillStyle = '#ffe27a'
      if (i > 0 && i < 6) ctx.fillRect(x - 12 + i * 2, top + 2 * i, 26 - i * 4, 3)
    }
  }
  if (debug.checked) objects.forEach(inspect)
}

task.onclick = () => go(goals[stage].point)
run.onclick = () => run.setAttribute('aria-pressed', run.getAttribute('aria-pressed') !== 'true')
for (const button of document.querySelectorAll('[data-clip]')) {
  button.onclick = () => {
    action = button.dataset.clip
    elapsed = 0
  }
}
canvas.onclick = event => {
  const { left, top, width, height } = canvas.getBoundingClientRect()
  const x = ((event.clientX - left) * canvas.width) / width,
    y = ((event.clientY - top) * canvas.height) / height
  if (!stage && Math.abs(x - potion.x) < 34 && y > 200 && y < 297) return go(goals[0].point)
  if (Math.abs(x - shrine.x) < 86 && y < 243) return go(goals[1].point)
  if (Math.abs(x - van.x) < 91 && y < 240) return go(goals[2].point)
  go(clamp(x, y))
}
document.onkeydown = event => {
  if (event.altKey || event.ctrlKey || event.metaKey) return
  if (event.key.startsWith('Arrow')) event.preventDefault()
  else if (event.key !== 'Shift') return
  keys.add(event.key)
}
document.onkeyup = event => keys.delete(event.key)
window.onblur = () => keys.clear()

document.querySelector('fieldset').disabled = false
status.textContent = 'Bring the potion to the shrine.'
let previous = performance.now()
function loop(now) {
  const dt = Math.max(0, Math.min(0.035, (now - previous) / 1000))
  previous = now
  time += dt
  animate(dt)
  paint()
  requestAnimationFrame(loop)
}
requestAnimationFrame(loop)
