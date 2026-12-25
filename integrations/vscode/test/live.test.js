const test = require('node:test')
const assert = require('node:assert/strict')
const path = require('node:path')
const fs = require('node:fs/promises')
const { execFile } = require('node:child_process')
const { promisify } = require('node:util')
const { tmpdir } = require('node:os')
const { setTimeout: wait } = require('node:timers/promises')
const { openLibrary, follow } = require('../live')

const root = path.resolve(__dirname, '../../..')
const executable = process.env.ATELIER_BIN || path.join(root, 'target/debug/atelier' + (process.platform === 'win32' ? '.exe' : ''))

test('live sessions require an explicit Docker volume or a valid local runner', async () => {
  await assert.rejects(openLibrary({ dockerImage: 'atelier:local' }), /atelier.dockerVolume/)
  await assert.rejects(openLibrary({ dockerImage: 'atelier:local', dockerVolume: 'bad,option' }), /atelier.dockerVolume/)
  await assert.rejects(openLibrary({ executable, home: 'relative' }), /absolute library/)
  await assert.rejects(openLibrary({ executable: path.join(root, 'missing-atelier') }), /ENOENT/)
})

test('a native live session ignores the parent HTTP transport setting', async () => {
  const home = await fs.mkdtemp(path.join(tmpdir(), 'live transport '))
  const key = process.platform === 'win32' ? 'Atelier_Http' : 'ATELIER_HTTP'
  const previous = process.env[key]
  let library
  try {
    process.env[key] = 'invalid-address'
    library = await openLibrary({ executable, home })
    assert.deepEqual(await library.list(), [])
    assert.equal(process.env[key], 'invalid-address')
  } finally {
    if (previous === undefined) delete process.env[key]
    else process.env[key] = previous
    await library?.close()
    await fs.rm(home, { recursive: true, force: true })
  }
})

test('follows a new document across external commits without touching the agent library', async t => {
  const home = await fs.mkdtemp(path.join(tmpdir(), 'agent library '))
  let library, watcher
  t.after(async () => {
    if (watcher) await watcher.dispose()
    else await library?.close()
    await fs.rm(home, { recursive: true, force: true })
  })
  async function call(name, args) {
    const { stdout } = await promisify(execFile)(executable, ['call', name, JSON.stringify(args), '--home', home])
    return JSON.parse(stdout)
  }
  const make = () => call('doc_new', { name: 'Twin', width: 8, height: 8 })
  const original = await make()
  library = await openLibrary({ executable, home })
  const docs = await library.list()
  assert.equal(docs[0].doc_id, original.doc_id)
  const messages = []
  watcher = follow(library, docs, undefined, data => messages.push(data), 30)
  async function next() {
    for (let i = 0; i < 200 && !messages.length; i++) await wait(30)
    assert.ok(messages.length, 'Expected a live update')
    const result = messages.shift()
    assert.equal(result.error, undefined)
    return result
  }
  watcher.show(true, true)
  assert.deepEqual(await next(), { waiting: true })
  const { doc_id } = await make()
  const first = await next()
  assert.equal(first.live.id, doc_id)
  watcher.show(false)
  const paint = await call('doc_paint_grid', { doc_id, layer: 0, frame: 0, x: 1, y: 1,
    legend: { X: '#ffd166' }, rows: ['X'] })
  await wait(100)
  assert.equal(messages.length, 0)
  watcher.show(true)
  const updated = await next()
  assert.equal(updated.live.revision, paint.revision)
  assert.notDeepEqual(updated.pages, first.pages)
  assert.equal((await call('doc_info', { doc_id })).revision, paint.revision)
  await wait(100)
  assert.equal(messages.length, 0)
  watcher.show(true, true)
  assert.deepEqual(await next(), updated)
  assert.deepEqual(await fs.readdir(home), ['documents'])
})

test('coalesces refreshes and discards snapshots that arrive after closing', async () => {
  let finish, closed = false, polls = 0
  const library = {
    async list() { polls++; return [{ doc_id: 'a', revision: 1 }] },
    snapshot() { return new Promise(resolve => { finish = resolve }) },
    async close() { closed = true }
  }
  const sent = []
  const watcher = follow(library, [], 'a', message => sent.push(message), 1)
  watcher.show(true)
  watcher.show(true, true)
  await wait(5)
  assert.equal(polls, 1)
  await watcher.dispose()
  finish({ live: { revision: 1 } })
  await wait(5)
  assert.equal(closed, true)
  assert.deepEqual(sent, [])
  assert.equal(polls, 1)
})
