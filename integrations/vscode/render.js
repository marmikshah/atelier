'use strict'
const { execFile } = require('node:child_process')
const { promisify } = require('node:util')
const { mkdtemp, readFile, writeFile, rm, stat } = require('node:fs/promises')
const { tmpdir } = require('node:os')
const path = require('node:path')

async function render({ executable, source, recipe, frame }, signal) {
  if (executable !== 'atelier' && !path.isAbsolute(executable)) {
    throw new Error('Set atelier.executable to an absolute path or use atelier on PATH.')
  }
  const dir = await mkdtemp(path.join(tmpdir(), 'atelier-preview-'))
  try {
    const file = path.join(dir, recipe ? 'buffer.recipe' : 'buffer.adsl')
    const png = path.join(dir, 'frame.png')
    await writeFile(file, source)
    signal.throwIfAborted()
    async function invoke(args) {
      try {
        const result = await promisify(execFile)(executable, args, {
          cwd: dir, windowsHide: true, signal, timeout: 30000, maxBuffer: 4 * 1024 * 1024,
          env: { ...process.env, ATELIER_HOME: path.join(dir, 'library'), ATELIER_LOG: 'off',
            TMPDIR: dir, TEMP: dir, TMP: dir }
        })
        return result.stdout
      } catch (error) {
        signal.throwIfAborted()
        if (error.code === 'ENOENT') throw new Error('Atelier CLI missing. Build it and set atelier.executable.')
        if (error.killed) throw new Error('Atelier preview timed out.')
        if (typeof error.code === 'string') throw new Error('Cannot run atelier.executable. Check the path and permissions.')
        return error.stdout
      }
    }
    // Pack once per buffer revision. Only request a single-frame replay
    // for line diagnostics on a failed pack or for a single-frame caller.
    let packError
    if (frame === undefined) {
      const raw = await invoke(['pack', file, '--out', 'art', '--max-size', '4096',
        '--trim', '--deduplicate', '--json'])
      let result
      try { result = JSON.parse(raw) } catch { /* Fall through to diagnostics */ }
      packError = result?.error
      if (result?.ok) {
        const index = JSON.parse(await readFile(path.join(dir, 'art.json'), 'utf8'))
        const sprite = index.sprites.buffer
        const pixels = index.pages.reduce((sum, p) => sum + p.width * p.height, 0)
        if (index.version !== 1 || !sprite?.frames.length || pixels > 16 * 1024 * 1024) {
          throw new Error('Unsupported atlas or preview larger than 16 megapixels.')
        }
        const pages = []
        let remaining = 24 * 1024 * 1024
        for (let i = 0; i < index.pages.length; i++) {
          signal.throwIfAborted()
          const page = path.join(dir, 'art-' + i + '.png')
          remaining -= (await stat(page)).size
          if (remaining < 0) throw new Error('Preview exceeds 24 MiB.')
          pages.push(await readFile(page, 'base64'))
        }
        return { sprite, pages }
      }
    }
    const output = await invoke(['replay', file, '--step', 'last', '--frame', String(frame ?? 0),
      '--image-out', png, '--json'])
    let report
    try { report = JSON.parse(output) } catch { /* Legacy CLI */ }
    if (report?.version !== 1 || typeof report.ok !== 'boolean') {
      throw new Error('Incompatible Atelier CLI. Rebuild with support for replay --step last --json.')
    }
    if (!report.ok) {
      throw Object.assign(new Error(report.error), { line: report.line })
    }
    if (frame === undefined) throw new Error(packError || 'Timeline unavailable. Check the CLI supports atelier pack.')
    const image = await readFile(png, 'base64')
    return { image, frame: report.frame, frames: report.frames, duration: report.duration_ms,
      width: report.width, height: report.height }
  } finally {
    await rm(dir, { recursive: true, force: true, maxRetries: 3 })
  }
}

// A cancelled child can complete after a newer request, even on the same frame.
function scheduler(work, success, failure, delay = 180) {
  let timer, active, disposed = false
  function cancel() {
    clearTimeout(timer)
    active?.abort()
  }
  return {
    update(input) {
      if (disposed) return
      cancel()
      const { signal } = active = new AbortController()
      timer = setTimeout(async () => {
        try {
          const result = await work(input, signal)
          if (!signal.aborted) success(result)
        } catch (error) {
          if (!signal.aborted) failure(error)
        }
      }, delay)
    },
    dispose() { disposed = true; cancel() }
  }
}
module.exports = { render, scheduler }
