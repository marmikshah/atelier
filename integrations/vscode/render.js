'use strict'
const { execFile } = require('node:child_process')
const { promisify } = require('node:util')
const { mkdtemp, readFile, writeFile, rm } = require('node:fs/promises')
const { tmpdir } = require('node:os')
const path = require('node:path')
const { loadAtlas } = require('./atlas')

function validateRunner(executable, dockerImage) {
  if (dockerImage !== '') {
    if (typeof dockerImage !== 'string' || !/^[a-zA-Z0-9][\w./:@-]*$/.test(dockerImage) || dockerImage.includes('://')) {
      throw new Error('Set atelier.dockerImage to a local image name such as ghcr.io/marmikshah/atelier:latest.')
    }
  } else if (typeof executable !== 'string' || (executable !== 'atelier' && !path.isAbsolute(executable))) {
    throw new Error('Set atelier.executable to an absolute path or use atelier on PATH.')
  }
}

function dockerArgs(dir, image, volume) {
  // Docker parses --mount as CSV. Quote the source field even for paths with commas.
  const mount = 'type=bind,"source=' + dir.replaceAll('"', '""') + '",target=/preview'
  const args = ['run', '--rm', '--init', '--pull=never', '--network=none',
    '--mount', mount, '--workdir', '/preview', '--env', volume ? 'ATELIER_HOME=/data' : 'ATELIER_HOME=/tmp/atelier',
    '--env', 'ATELIER_LOG=off']
  // The image's default UID cannot write to a private host temp directory.
  if (volume) args.push('-i', '--mount', 'type=volume,source=' + volume + ',target=/data')
  else if (process.getuid) args.push('--user', process.getuid() + ':' + process.getgid())
  return [...args, image]
}

async function render({ executable, dockerImage = '', source, recipe, frame, json, fileName }, signal) {
  signal.throwIfAborted()
  if (json) {
    if (Buffer.byteLength(source) > 64 * 1024 * 1024) throw new Error('JSON preview exceeds 64 MiB.')
    let data
    try { data = JSON.parse(source) } catch (error) {
      const line = Number(error.message.match(/line (\d+)/)?.[1]) || 1
      throw Object.assign(new Error('Invalid JSON. ' + error.message), { line })
    }
    if (!Array.isArray(data?.ops)) {
      if (data?.pages === undefined && data?.sprites === undefined) {
        throw new Error('Expected an Atelier editing pass with an ops array or a packed atlas index.')
      }
      if (!fileName || !path.isAbsolute(fileName) || path.extname(fileName).toLowerCase() !== '.json') {
        throw new Error('Open a local .json atlas beside its PNG pages to preview it.')
      }
      return loadAtlas(data, path.dirname(fileName), signal)
    }
    // Pack needs the document to survive until export. Only the isolated
    // temporary copy is materialised, even when the buffer is a dry run.
    if (data.dry_run === true) {
      delete data.dry_run
      source = JSON.stringify(data)
    }
  }
  validateRunner(executable, dockerImage)
  const dir = await mkdtemp(path.join(tmpdir(), 'atelier-preview-'))
  try {
    // Both launchers work inside the same temporary folder, at different absolute paths.
    const file = json ? 'buffer.json' : recipe ? 'buffer.recipe' : 'buffer.adsl'
    const png = 'frame.png'
    await writeFile(path.join(dir, file), source)
    signal.throwIfAborted()
    const command = dockerImage ? 'docker' : executable
    const prefix = dockerImage ? dockerArgs(dir, dockerImage) : []
    async function invoke(args) {
      try {
        const result = await promisify(execFile)(command, [...prefix, ...args], {
          cwd: dir, windowsHide: true, signal, timeout: 30000, maxBuffer: 4 * 1024 * 1024,
          env: { ...process.env, ATELIER_HOME: path.join(dir, 'library'), ATELIER_LOG: 'off',
            TMPDIR: dir, TEMP: dir, TMP: dir }
        })
        return result.stdout
      } catch (error) {
        signal.throwIfAborted()
        if (error.killed) throw new Error('Atelier preview timed out.')
        if (dockerImage && (typeof error.code === 'string' || error.code >= 125 || !error.stdout)) {
          if (error.stderr?.includes('No such image')) {
            throw new Error('Image missing. Run docker pull ' + dockerImage + ' or set atelier.dockerImage to a local image.')
          }
          const detail = error.stderr?.trim().slice(0, 500) || 'Check that Docker is running and on PATH.'
          throw new Error('Cannot run Atelier in Docker. ' + detail)
        }
        if (error.code === 'ENOENT') throw new Error('Atelier CLI missing. Set atelier.executable or atelier.dockerImage.')
        if (typeof error.code === 'string') throw new Error('Cannot run atelier.executable. Check the path and permissions.')
        return error.stdout
      }
    }
    // Pack once per buffer revision. Only request a single-frame replay
    // for line diagnostics on a failed pack or for a single-frame caller.
    let packError
    if (json || frame === undefined) {
      const raw = await invoke(['pack', file, '--out', 'art', '--max-size', '4096',
        '--trim', '--deduplicate', '--json'])
      let result
      try { result = JSON.parse(raw) } catch { /* Fall through to diagnostics */ }
      packError = result?.error
      if (result?.ok) {
        const index = JSON.parse(await readFile(path.join(dir, 'art.json'), 'utf8'))
        // The editor allows zero-duration frames. Atlas playback needs a positive delay.
        for (const frame of index.sprites?.buffer?.frames ?? []) {
          if (frame.duration_ms === 0) frame.duration_ms = 1
        }
        const { sprites, pages } = await loadAtlas(index, dir, signal)
        if (!sprites.buffer) throw new Error('Missing preview sprite in packed atlas.')
        return { sprite: sprites.buffer, pages }
      }
      // replay accepts A-DSL and recipes only. Keep the pass diagnostic from pack.
      if (json) {
        throw new Error(packError?.replace(file + ': ', '') || 'JSON preview requires atelier pack --json.')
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
    const image = await readFile(path.join(dir, png), 'base64')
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
module.exports = { render, scheduler, validateRunner, dockerArgs }
