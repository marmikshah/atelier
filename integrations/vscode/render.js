'use strict'
const { execFile } = require('node:child_process')
const { promisify } = require('node:util')
const { mkdtemp, readFile, writeFile, rm } = require('node:fs/promises')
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
    const args = ['replay', file, '--step', 'last', '--frame', String(frame), '--image-out', png, '--json']
    let output
    try {
      const result = await promisify(execFile)(executable, args, {
        cwd: dir, windowsHide: true, signal, timeout: 30000, maxBuffer: 4 * 1024 * 1024,
        env: { ...process.env, ATELIER_HOME: path.join(dir, 'library'), ATELIER_LOG: 'off',
          TMPDIR: dir, TEMP: dir, TMP: dir }
      })
      output = result.stdout
    } catch (error) {
      signal.throwIfAborted()
      if (error.code === 'ENOENT') throw new Error('Atelier CLI missing. Build it and set atelier.executable.')
      if (error.killed) throw new Error('Atelier preview timed out.')
      if (typeof error.code === 'string') throw new Error('Cannot run atelier.executable. Check the path and permissions.')
      output = error.stdout
    }
    let report
    try { report = JSON.parse(output) } catch { /* Legacy CLI */ }
    if (report?.version !== 1 || typeof report.ok !== 'boolean') {
      throw new Error('Incompatible Atelier CLI. Rebuild with support for replay --step last --json.')
    }
    if (!report.ok) {
      throw Object.assign(new Error(report.error), { line: report.line })
    }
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
