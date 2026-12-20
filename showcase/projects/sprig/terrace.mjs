// Use the shrine's palette for the sunset, hillside and garden path.
export function terrace(swatch) {
  const background = document.createElement('canvas')
  background.width = 320
  background.height = 180
  const g = background.getContext('2d')
  const round = Math.round
  let seed = 83472
  const rnd = n => Math.floor(((seed = (1664525 * seed + 1013904223) >>> 0) / 4294967296) * n)
  function box(x, y, w, h, k) {
    g.fillStyle = swatch[k]
    g.fillRect(round(x), round(y), w, h)
  }
  function oval(x, y, w, h, k) {
    for (let i = -h; i <= h; i++) {
      const r = round(w * Math.sqrt(1 - (i * i) / ((h + 0.15) * (h + 0.15))))
      box(x - r, y + i, 2 * r + 1, 1, k)
    }
  }
  function cloud(x, y, w) {
    box(x, y, w, 2, 78)
    box(x + 5, y - 2, w - 12, 2, 78)
    box(x + 11, y - 5, 11, 3, 78)
    box(x + 13, y - 7, 5, 2, 78)
  }
  function shrub(x, y, r, pink = false) {
    const [lo, mid, hi, tip] = pink ? [25, 30, 31, 32] : [13, 16, 17, 18]
    oval(x, y, r, round(r * 0.52), lo)
    oval(x - 1, y - 3, r - 1, round(r * 0.52), mid)
    for (let i = 0; i < 5; i++)
      oval(x - r + 3 + rnd(Math.max(1, 2 * r - 6)), y - rnd(5) - 3, 3 + rnd(3), 2 + rnd(2), hi)
    for (let i = 0; i < r; i++) box(x - r + 2 + rnd(2 * r - 4), y - rnd(6) - 4, 2, 1, i % 3 ? hi : tip)
  }
  function fence(x, y) {
    box(x - 2, y - 12, 5, 15, 39)
    box(x - 1, y - 11, 3, 13, 46)
    box(x - 1, y - 10, 1, 12, 47)
    box(x - 2, y - 13, 5, 2, 48)
    box(x - 1, y - 14, 3, 1, 49)
  }

  // Distant mountains, sun and clouds
  const bands = [0, 9, 18, 26, 33, 43, 52]
  bands.forEach((y, i) => box(0, y, 320, 80, i + 66))
  oval(149, 28, 17, 17, 76)
  oval(149, 28, 15, 15, 77)
  for (const v of [
    [-6, 21, 49], [56, 34, 55], [151, 37, 37], [191, 19, 38], [274, 27, 56],
    [106, 39, 19],
  ])
    cloud(...v)
  for (const [x, y] of [[95, 15], [102, 11], [111, 14], [201, 31], [210, 29]]) {
    box(x - 2, y - 1, 2, 1, 79)
    box(x, y, 1, 1, 79)
    box(x + 1, y - 1, 2, 1, 79)
  }
  for (let k = 0; k < 3; k++)
    for (let x = 0; x < 320; x++) {
      const y = round(
        42 + 8 * k + 6 * Math.sin(x * 0.067 + k * 1.2) + 2 * Math.cos(x * 0.155) + 3 * Math.cos(x * 0.1),
      )
      box(x, y, 1, 136, 80 + k)
    }
  for (let i = 0; i < 120; i++) box(rnd(320), 50 + rnd(85), rnd(14) + 3, 1, 83)

  // Grassy plateau and crumbling edges
  for (let x = 0; x < 320; x += 2) {
    const end = 163 - round(Math.max(0, Math.abs(x - 160) - 102) * 0.45) + round(2 * Math.sin(x * 0.06))
    const top = 60 + round(Math.cos(x * 0.045) * 2 + Math.max(0, Math.abs(x - 160) - 104) * 0.27)
    box(x, top, 2, 180 - top, 4)
    box(x, top, 2, end - top + 12 + rnd(12), 5)
    box(x, top, 2, end - top + 9 + rnd(5), 2)
    box(x, top, 2, end - top + 6 + rnd(4), 13)
    box(x, top, 2, end - top + 3 + rnd(4), 16)
    box(x, top, 2, end - top + rnd(3), 17)
    box(x, top + 1, 2, 1, 18)
  }
  for (let i = 0; i < 1100; i++) {
    const x = 5 + rnd(310),
      y = 71 + rnd(86)
    if ((x < 39 || x > 275) && y > 136) continue
    box(x, y, 1 + rnd(3), 1, [14, 15, 18, 18][rnd(4)])
  }

  // Winding path with clearings for the van, shrine and potion
  const pathY = x => 107 + 27 * Math.sin((x - 64) * 0.017) + 5 * Math.cos(0.032 * x)
  for (let x = 0; x < 320; x += 2) {
    const y = round(pathY(x))
    const w = 13 + round(3 * Math.sin(x * 0.048)) + rnd(3)
    box(x, y - w, 2, 2 * w + 2, 15)
    box(x, y - w + 1, 2, 2 * w, 9)
    box(x, y - w + 3, 2, 2 * w - 4, 71)
    if (x % 4 === 0) box(x, y - w + 4 + rnd(2 * w - 6), 3 + rnd(4), 1, rnd(2) ? 72 : 73)
  }
  for (const [x, y, w, h] of [[56, 99, 46, 24], [249, 107, 48, 25], [177, 136, 23, 14]]) {
    oval(x, y, w + 1, h + 1, 15)
    oval(x, y, w, h, 9)
    oval(x, y, w - 3, h - 2, 71)
    for (let i = 0; i < w; i++)
      box(x - w + 8 + rnd(2 * w - 16), y - h + 6 + rnd(2 * h - 12), 2 + rnd(4), 1, rnd(2) ? 73 : 72)
  }
  for (let i = 0; i < 31; i++) {
    const x = 14 + rnd(292),
      y = round(pathY(x)) + rnd(20) - 10
    const w = 4 + rnd(6)
    box(x, y, w, 3, 9)
    box(x + 1, y - 1, w - 2, 3, 73)
    box(x + 1, y - 1, w - 2, 1, 72)
  }
  for (const [x, y] of [[41, 58], [278, 56], [71, 61], [126, 61], [190, 59], [309, 69], [0, 75]]) {
    shrub(x - 6, y, 10)
    shrub(x + 5, y - 1, 9, true)
    shrub(x + 14, y + 1, 6)
  }
  for (let x = 24; x < 295; x += 18) {
    box(x, 55, 18, 3, 39)
    box(x, 55, 18, 1, 47)
    box(x, 60, 18, 2, 40)
  }
  for (let x = 24; x <= 294; x += 18) fence(x, 64)
  for (let i = 0; i < 65; i++) {
    let x = 4 + rnd(313),
      y = 72 + rnd(78)
    const dy = Math.abs(y - pathY(x))
    if (dy < 20 || ((x < 33 || x > 289) && y > 134)) continue
    box(x, y - 2, 1, 3, 13)
    box(x - 1, y, 3, 1, 16)
    box(x - 1, y - 3, 3, 1, i % 2 ? 32 : 27)
    box(x, y - 4, 1, 3, i % 2 ? 32 : 27)
    box(x, y - 3, 1, 1, 43)
  }
  for (const [x, y, r] of [
    [0, 91, 12], [10, 97, 8], [318, 97, 9], [55, 158, 12], [38, 152, 11],
    [270, 155, 10], [291, 149, 9], [152, 164, 7], [203, 163, 11], [80, 161, 7],
  ]) {
    shrub(x, y, r)
    shrub(x - 7, y + 1, r - 2, true)
  }
  for (const [x, y] of [[5, 140], [19, 144], [309, 140], [315, 132]]) {
    shrub(x, y, 10)
    shrub(x - 4, y - 5, 10, true)
  }
  for (let i = 0; i < 60; i++) {
    const x = rnd(315),
      y = 70 + rnd(74)
    box(x, y, 2, 1, 85)
    box(x + 1, y - 1, 1, 1, 86)
  }
  return background
}
