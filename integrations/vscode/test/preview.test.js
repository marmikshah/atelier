const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs/promises')
const { tmpdir } = require('node:os')
const { setTimeout: wait } = require('node:timers/promises')
const { scheduler, render } = require('../render')

const root = path.resolve(__dirname, '../../..')
const binary = process.env.ATELIER_BIN || path.join(root, 'target/debug/atelier' + (process.platform === 'win32' ? '.exe' : ''))
const dockerImage = process.env.ATELIER_DOCKER_IMAGE
const birds = path.join(root, 'integrations/fixtures/birds.json')

test('packages the Atelier mark with the existing preview extension', async () => {
  const manifest = require('../package.json')
  assert.equal(manifest.publisher + '.' + manifest.name, 'atelier-local.atelier-preview')
  assert.ok(manifest.files.includes(manifest.icon))
  assert.deepEqual(await fs.readFile(path.join(__dirname, '..', manifest.icon)),
    await fs.readFile(path.join(root, 'assets/logo-mark.png')))
})

test('debounces edits, ignores stale responses and cancels on close', async () => {
  const calls = [], results = []
  const queue = scheduler((name, signal) => new Promise(resolve => {
    calls.push({ name, resolve, signal })
  }), value => results.push(value), assert.fail, 0)
  queue.update('discard')
  queue.update('first')
  await wait(15)
  queue.update('second')
  await wait(15)
  assert.deepEqual(calls.map(c => c.name), ['first', 'second'])
  assert.equal(calls[0].signal.aborted, true)
  calls[1].resolve('new')
  calls[0].resolve('stale')
  await wait(1)
  assert.deepEqual(results, ['new'])
  queue.dispose()
  assert.equal(calls[1].signal.aborted, true)
  queue.update('closed')
  await wait(5)
  assert.equal(calls.length, 2)
})

test('renders unsaved buffers, reports syntax errors and recovers', async t => {
  const dir = await fs.mkdtemp(path.join(tmpdir(), 'atelier cli with spaces '))
  t.after(() => fs.rm(dir, { recursive: true, force: true }))
  const executable = path.join(dir, process.platform === 'win32' ? 'art tool.exe' : 'art tool')
  const source = await fs.readFile(path.join(root, 'docs/examples/coin.adsl'), 'utf8')
  const run = (options = {}) => render({ executable, source, frame: 0, ...options }, new AbortController().signal)
  await assert.rejects(run(), /missing/)
  await fs.copyFile(binary, executable)
  const first = await run()
  assert.equal(first.frames, 4)
  assert.notEqual((await run({ frame: 2 })).image, first.image)
  await assert.rejects(run({ source: source + '\nunknown_op\n' }), e => e.line === 11)
  assert.notEqual((await run({ source: source.replace('#ffdd63', '#00ff00') })).image, first.image)
  const recipe = await fs.readFile(path.join(root, 'tools/tests/fixtures/showcase/replays/fixture/tiny.recipe'), 'utf8')
  assert.equal((await run({ recipe: true, source: recipe, frame: 1 })).duration, 140)
  assert.deepEqual(await fs.readdir(dir), [path.basename(executable)])
})

test('renders a complete unsaved timeline with tags, offsets and duration metadata', async () => {
  const source = await fs.readFile(path.join(root, 'integrations/fixtures/src/finch.adsl'), 'utf8')
  const run = source => render({ executable: binary, source }, new AbortController().signal)
  const data = await run(source)
  assert.deepEqual(data.sprite.source_size, [12, 10])
  assert.deepEqual(data.sprite.frames.map(f => f.duration_ms), [100, 80, 160, 40])
  const instant = await run(source.replace('duration_ms=80', 'duration_ms=0'))
  assert.equal(instant.sprite.frames[1].duration_ms, 1)
  assert.equal(data.sprite.tags.find(t => t.name === 'glide').direction, 'pingpong')
  assert.deepEqual(data.sprite.frames[2].offset, [2, 1])
  assert.ok(data.pages[0].startsWith('iVBORw0KGgo'))
  await assert.rejects(run(source + '\nunknown_op\n'), e => e.line === 15)
})

function previewJson(source, options = {}) {
  return render({ json: true, source, ...options }, new AbortController().signal)
}

test('packs unsaved JSON edits and keeps pass diagnostics on errors', async () => {
  const fileName = path.join(root, 'docs/examples/spark.json')
  const source = await fs.readFile(fileName, 'utf8')
  const run = source => previewJson(source, { executable: binary, fileName })
  const { sprite, pages } = await run(source)
  assert.deepEqual(sprite.source_size, [8, 8])
  assert.deepEqual(sprite.frames.map(f => f.offset), [[0, 2], [1, 2], [2, 2], [3, 2]])
  await assert.rejects(run(source.replace('doc_paint_grid', 'doc_missing')), /unknown tool 'doc_missing'/)
  const edited = await run(source.replace('#ffd166', '#00ff00'))
  assert.notDeepEqual(edited.pages, pages)
  assert.equal(await fs.readFile(fileName, 'utf8'), source)
  await assert.rejects(previewJson('{\n  "ops": BAD\n}'), /Invalid JSON/)
  await assert.rejects(previewJson('{"name":"other"}'), /editing pass/)
})

test('previews an untitled dry run in the temporary library', async () => {
  const pass = JSON.parse(await fs.readFile(path.join(root, 'docs/examples/spark.json'), 'utf8'))
  const source = JSON.stringify({ ...pass, dry_run: true })
  const { sprite } = await previewJson(source, { executable: binary })
  assert.deepEqual(sprite.source_size, [8, 8])
  assert.equal(sprite.frames.length, 4)
})

test('accepts only an image reference for Docker and keeps the binary as default', async () => {
  const settings = require('../package.json').contributes.configuration.properties
  assert.equal(settings['atelier.dockerImage'].scope, 'machine')
  assert.equal(settings['atelier.dockerImage'].default, '')
  for (const value of ['--privileged', 'docker run atelier', 'http://localhost:8765/mcp', 123]) {
    await assert.rejects(render({ source: '', dockerImage: value }, new AbortController().signal), /atelier.dockerImage/)
  }
  await assert.rejects(render({ source: '', executable: 'docker run atelier', dockerImage: '' },
    new AbortController().signal), /atelier.executable/)
})

test('Docker and binary previews agree on frames, pixels and source diagnostics', { skip: !dockerImage }, async () => {
  const run = options => render(options, new AbortController().signal)
  const source = await fs.readFile(path.join(root, 'docs/examples/coin.adsl'), 'utf8')
  const pass = await fs.readFile(path.join(root, 'docs/examples/spark.json'), 'utf8')
  const recipe = await fs.readFile(path.join(root, 'tools/tests/fixtures/showcase/replays/fixture/tiny.recipe'), 'utf8')
  for (const input of [{ source }, { source: pass, json: true }, { source: recipe, recipe: true, frame: 1 }]) {
    assert.deepEqual(await run({ ...input, dockerImage }), await run({ ...input, executable: binary }))
  }
  await assert.rejects(run({ source: source + '\nunknown_op\n', dockerImage }), e => e.line === 11)
})

test('previews unsaved atlas metadata and all sibling pages without the CLI', async () => {
  const index = JSON.parse(await fs.readFile(birds, 'utf8'))
  index.sprites.finch.frames[1].duration_ms = 137
  index.sprites.finch.frames[1].game = { events: ['flap'] }
  const source = JSON.stringify(index)
  const data = await previewJson(source, { fileName: birds, dockerImage: 'unused even if invalid' })
  assert.deepEqual(data.sprites, index.sprites)
  assert.deepEqual(data.pages, await Promise.all(index.pages.map(page =>
    fs.readFile(path.join(path.dirname(birds), page.file), 'base64'))))
  await assert.rejects(previewJson(source), /local \.json/)
  const controller = new AbortController()
  controller.abort()
  await assert.rejects(render({ json: true, source, fileName: birds }, controller.signal), { name: 'AbortError' })
})

test('rejects malformed atlas metadata, unsafe filenames and oversized pages', async () => {
  const source = await fs.readFile(birds, 'utf8')
  for (const mutate of [
    a => a.version++, a => a.sprites = {}, a => a.pages[0].file = '../escape.png',
    a => a.pages[0].file = '..\\escape.png', a => a.pages[0].file = 'https://example.com/a.png',
    a => a.pages[0].file = '/absolute.png', a => a.pages[0].file = 'birds.json',
    a => a.pages[0].file = a.pages[1].file, a => a.pages[0].width++,
    a => a.pages[0].width = a.pages[0].height = 4096,
    a => a.sprites.star.source_size = [5000, 1], a => a.sprites.star.frames = [],
    a => a.sprites.finch.tags[0].to++, a => a.sprites.finch.tags[0].from = -1,
    a => a.sprites.finch.tags[0].direction = 'other',
    (_, f) => f.page = 2, (_, f) => f.rect[0] = 20, (_, f) => f.rect[3] = 0,
    (_, f) => f.offset[0] = 9, (_, f) => f.offset[1] = 0.5, (_, f) => f.duration_ms = 0,
    (_, f) => f.game = { events: [{}] }
  ]) {
    const index = JSON.parse(source)
    mutate(index, index.sprites.finch.frames[0])
    await assert.rejects(previewJson(JSON.stringify(index), { fileName: birds }), /Invalid Atelier atlas/, String(mutate))
  }
})

test('rejects disguised, oversized and symlinked PNGs', async t => {
  const dir = await fs.mkdtemp(path.join(tmpdir(), 'atelier atlas '))
  t.after(() => fs.rm(dir, { recursive: true, force: true }))
  const source = await fs.readFile(birds, 'utf8')
  const page = path.join(dir, 'birds-0.png')
  const run = () => previewJson(source, { fileName: path.join(dir, 'birds.json') })
  await fs.writeFile(page, 'not a PNG')
  await assert.rejects(run(), /PNG matching/)
  await fs.truncate(page, 24 * 1024 * 1024 + 1)
  await assert.rejects(run(), /24 MiB/)
  if (process.platform !== 'win32') {
    await fs.unlink(page)
    await fs.symlink(path.join(path.dirname(birds), 'birds-0.png'), page)
    await assert.rejects(run(), /Symbolic links/)
  }
})
