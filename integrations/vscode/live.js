'use strict'
const { execFile, spawn } = require('node:child_process')
const { chmod, mkdir, mkdtemp, rm } = require('node:fs/promises')
const { tmpdir } = require('node:os')
const path = require('node:path')
const { promisify } = require('node:util')
const { loadAtlas } = require('./atlas')
const { validateRunner, dockerArgs } = require('./render')

// One private stdio session per panel. Only this module chooses tools and paths.
// A single in-flight request keeps reads ordered even during rapid agent edits.
function session(command, args, options) {
  const child = spawn(command, args, { ...options, windowsHide: true })
  let seq = 0, pending, stopped, buffer = '', stderr = ''
  const exited = new Promise(resolve => child.once('close', resolve))
  function stop(error) {
    if (stopped) return
    stopped = error
    pending?.reject(error)
    child.stdin.end()
    if (child.exitCode === null) {
      child.kill()
      const timeout = setTimeout(() => child.kill('SIGKILL'), 2000)
      timeout.unref()
      exited.then(() => clearTimeout(timeout))
    }
  }
  child.stderr.setEncoding('utf8').on('data', chunk => { stderr = (stderr + chunk).slice(-700) })
  child.on('error', stop)
  child.stdin.on('error', stop)
  child.once('close', () => stop(new Error(stderr.trim() || 'Atelier stopped. Reopen the live preview.')))
  child.stdout.setEncoding('utf8').on('data', chunk => {
    buffer += chunk
    if (buffer.length > 4 * 1024 * 1024) return stop(new Error('Live response exceeds 4 MiB.'))
    let end
    while ((end = buffer.indexOf('\n')) !== -1) {
      let reply
      try { reply = JSON.parse(buffer.slice(0, end)) } catch {
        return stop(new Error('Invalid response from Atelier. Check the configured executable or image.'))
      }
      buffer = buffer.slice(end + 1)
      if (!pending || reply?.id !== seq) continue
      if (reply.error) pending.reject(new Error(reply.error.message))
      else pending.resolve(reply.result)
    }
  })
  function write(message) {
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n')
  }
  async function request(method, params) {
    if (stopped) throw stopped
    if (pending) throw new Error('A live request is already running.')
    const timer = setTimeout(() => stop(new Error('Live preview timed out. Reopen the preview.')), 30000)
    try {
      return await new Promise((resolve, reject) => {
        pending = { resolve, reject }
        write({ id: ++seq, method, params })
      })
    } finally {
      clearTimeout(timer)
      pending = undefined
    }
  }
  return {
    async start() {
      await request('initialize', { protocolVersion: '2025-06-18', capabilities: {},
        clientInfo: { name: 'atelier-preview', version: require('./package.json').version } })
      write({ method: 'notifications/initialized' })
    },
    async call(name, args) {
      const result = await request('tools/call', { name, arguments: args })
      const text = result.content?.find(item => item.type === 'text')?.text
      if (result.isError) throw new Error(text || 'Atelier could not read this document.')
      return result.structuredContent ?? JSON.parse(text)
    },
    async close() {
      stop(new Error('Live preview closed.'))
      await exited
    }
  }
}

async function openLibrary({ executable, dockerImage = '', dockerVolume = '', home = '', cwd }) {
  validateRunner(executable, dockerImage)
  if (dockerImage) {
    if (!/^[a-zA-Z0-9][\w.-]*$/.test(dockerVolume)) {
      throw new Error('Set atelier.dockerVolume to the existing Docker volume used by your agent.')
    }
    // docker run would silently create an empty library for a misspelled volume.
    try {
      await promisify(execFile)('docker', ['volume', 'inspect', '--format', '{{.Name}}', dockerVolume],
        { timeout: 10000, windowsHide: true })
    } catch {
      throw new Error('Cannot open Docker volume ' + dockerVolume + '. Check Docker and atelier.dockerVolume.')
    }
  } else {
    if (!home && process.env.ATELIER_HOME) {
      home = process.env.ATELIER_HOME
      if (cwd) home = path.resolve(cwd, home)
    }
    if (home && !path.isAbsolute(home)) throw new Error('Set atelier.home to an absolute library path.')
  }
  const dir = await mkdtemp(path.join(tmpdir(), 'atelier-live-'))
  const output = path.join(dir, 'snapshots')
  const signal = new AbortController()
  let client
  async function close() {
    signal.abort()
    await client?.close()
    await rm(dir, { recursive: true, force: true, maxRetries: 3 })
  }
  try {
    await mkdir(output)
    if (dockerImage) {
      // The image user owns /data. Only this child of the private 0700 temp
      // directory is shared with it, never the source workspace.
      if (process.getuid) await chmod(output, 0o777)
      client = session('docker', dockerArgs(output, dockerImage, dockerVolume), { cwd: dir })
    } else {
      const env = { ...process.env, ATELIER_LOG: 'off' }
      // This private session always speaks MCP over stdin and stdout.
      // Windows environment names are case-insensitive, unlike this copy.
      for (const key of Object.keys(env)) {
        if (key.toUpperCase() === 'ATELIER_HTTP') delete env[key]
      }
      if (home) env.ATELIER_HOME = home
      client = session(executable, [], { cwd: cwd || dir, env })
    }
    await client.start()
    async function list(prefix) {
      const documents = []
      let cursor
      do {
        const page = await client.call('list_docs', { prefix, cursor, limit: 100 })
        documents.push(...page.documents)
        cursor = page.next_cursor
      } while (cursor)
      return documents
    }
    async function snapshot(doc) {
      if (doc.error) throw new Error(doc.error)
      if (doc.frames > 256 || doc.w * doc.h * doc.frames > 4194304 || doc.w * doc.frames > 8192) {
        throw new Error('Live preview supports up to 256 frames, 4 megapixels and a sheet width of 8192 px.')
      }
      const out_path = dockerImage ? '/preview/live.png' : path.join(output, 'live.png')
      const sheet = await client.call('doc_export', { doc_id: doc.doc_id, op: 'sheet', out_path, scale: 1 })
      const { frame_w: w, frame_h: h, frames, tags } = sheet
      const sprite = { source_size: [w, h], tags, frames: frames.map(frame => ({
        ...frame, page: 0, offset: [0, 0], duration_ms: frame.duration_ms || 1
      })) }
      const pages = [{ file: 'live.png', width: w * frames.length, height: h }]
      const result = await loadAtlas({ version: 1, pages, sprites: { live: sprite } }, output, signal.signal)
      return { sprite, pages: result.pages, live: { name: doc.name, id: doc.doc_id, revision: sheet.revision } }
    }
    return { list, snapshot, close }
  } catch (error) {
    await close()
    throw error
  }
}

// Poll metadata only. Exports are consistent under Atelier's store lock, even
// if the agent commits a newer revision between list_docs and doc_export.
function follow(library, documents, id, post, delay = 700) {
  const existing = new Set(documents.map(doc => doc.doc_id))
  let timer, revision, error, running = false, active = false, refresh = false, closed = false
  async function tick() {
    if (!active || running || closed) return
    running = true
    const force = refresh
    refresh = false
    try {
      const docs = await library.list(id)
      if (closed || !active) return
      const doc = docs.find(item => id ? item.doc_id === id : !existing.has(item.doc_id))
      if (!doc) {
        if (id) throw new Error('Live document unavailable. Waiting for it to return.')
        if (force || error) post({ waiting: true })
        error = undefined
        return
      }
      id = doc.doc_id
      if (doc.revision === revision && !force && !error) return
      const result = await library.snapshot(doc)
      if (closed || !active) return
      revision = result.live.revision
      error = undefined
      post(result)
    } catch (e) {
      if (active && !closed && error !== e.message) post({ error: e.message })
      error = e.message
    } finally {
      running = false
      if (active && !closed) timer = setTimeout(tick, refresh ? 0 : delay)
    }
  }
  return {
    show(visible, force = false) {
      clearTimeout(timer)
      active = visible
      refresh ||= force
      if (visible) tick()
    },
    dispose() {
      closed = true
      clearTimeout(timer)
      return library.close()
    }
  }
}

module.exports = { openLibrary, follow }
