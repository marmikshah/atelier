'use strict'
const vscode = require('vscode')
const { randomBytes } = require('node:crypto')
const { readFileSync } = require('node:fs')
const path = require('node:path')
const { scheduler, render } = require('./render')
const { openLibrary, follow } = require('./live')

function makePanel(title) {
  return vscode.window.createWebviewPanel('atelier.preview', title,
    vscode.ViewColumn.Beside, { enableScripts: true, retainContextWhenHidden: true, localResourceRoots: [] })
}

// Choose files in the host. The webview never supplies a path or command.
async function pickReference(signal) {
  const [uri] = await vscode.window.showOpenDialog({
    title: 'Compare with an Atelier source or atlas', canSelectMany: false,
    filters: { 'Atelier artwork': ['adsl', 'recipe', 'json'] }
  }) || []
  signal.throwIfAborted()
  if (!uri || !vscode.workspace.isTrusted) return { cancelled: true }
  const ext = path.extname(uri.fsPath).toLowerCase()
  if (uri.scheme !== 'file' || !['.adsl', '.recipe', '.json'].includes(ext)) {
    throw new Error('Choose a local A-DSL file, recipe or JSON file.')
  }
  // openTextDocument also returns unsaved changes when the file is already open.
  const doc = await vscode.workspace.openTextDocument(uri)
  const config = vscode.workspace.getConfiguration('atelier', uri)
  const data = await render({
    executable: config.get('executable'), dockerImage: config.get('dockerImage'),
    source: doc.getText(), fileName: uri.fsPath, recipe: ext === '.recipe', json: ext === '.json'
  }, signal)
  return { name: path.basename(uri.fsPath), data }
}

function showPlayer(panel) {
  const controller = new AbortController()
  const { signal } = controller
  let loading = false
  const listener = panel.webview.onDidReceiveMessage(async message => {
    if (message?.action !== 'reference' || loading || !vscode.workspace.isTrusted) return
    loading = true
    try {
      const reference = await pickReference(signal)
      if (!signal.aborted) panel.webview.postMessage({ reference })
    } catch (error) {
      if (!signal.aborted) panel.webview.postMessage({ reference: { error: error.message } })
    } finally {
      loading = false
    }
  })
  panel.onDidDispose(() => { controller.abort(); listener.dispose() })
  panel.webview.html = readFileSync(path.join(__dirname, 'preview.html'), 'utf8')
    .replace('__COMPARISON__', () => readFileSync(path.join(__dirname, 'comparison.js'), 'utf8'))
    .replaceAll('__NONCE__', randomBytes(18).toString('hex'))
}

async function openLive(panels) {
  if (!vscode.workspace.isTrusted) return
  const config = vscode.workspace.getConfiguration('atelier')
  const options = { executable: config.get('executable'), dockerImage: config.get('dockerImage'),
    dockerVolume: config.get('dockerVolume'), home: config.get('home') }
  if (!options.home && !options.dockerImage && !path.isAbsolute(process.env.ATELIER_HOME || '')) {
    const folders = vscode.workspace.workspaceFolders || []
    const folder = folders.length > 1 ? await vscode.window.showWorkspaceFolderPick() : folders[0]
    if (!folder && folders.length > 1) return
    if (folder?.uri.scheme === 'file') options.cwd = folder.uri.fsPath
  }
  let library
  try {
    library = await openLibrary(options)
    const docs = await library.list()
    const selection = await vscode.window.showQuickPick([
      { label: '$(watch) Wait for a new document', description: 'Follow the next document the agent creates' },
      ...docs.filter(d => !d.error).map(d => ({ label: d.name, id: d.doc_id,
        description: d.w + ' × ' + d.h + ' · ' + d.frames + ' frames · ' + d.doc_id.slice(0, 8) }))
    ], { title: 'Follow Live Document', placeHolder: 'Choose artwork or wait for a new document', matchOnDescription: true })
    if (!selection || !vscode.workspace.isTrusted) return
    const panel = makePanel('Atelier Live')
    const key = Symbol()
    panels.set(key, panel)
    const watcher = follow(library, docs, selection.id, data => {
      if (data.live) panel.title = 'Live · ' + data.live.name
      panel.webview.postMessage(data)
    })
    let ready = false
    const listeners = [
      panel.webview.onDidReceiveMessage(message => {
        if (message?.action === 'ready' || message?.action === 'refresh') {
          ready = true
          watcher.show(panel.visible, true)
        }
      }),
      panel.onDidChangeViewState(() => { if (ready) watcher.show(panel.visible) }),
      vscode.workspace.onDidChangeConfiguration(event => {
        if (event.affectsConfiguration('atelier')) panel.dispose()
      })
    ]
    panel.onDidDispose(() => {
      listeners.forEach(listener => listener.dispose())
      panels.delete(key)
      watcher.dispose().catch(error => vscode.window.showErrorMessage(error.message))
    })
    library = undefined // The panel now owns the session.
    showPlayer(panel)
  } catch (error) {
    vscode.window.showErrorMessage('Atelier live preview: ' + error.message)
  } finally {
    await library?.close()
  }
}

function activate(context) {
  const diagnostics = vscode.languages.createDiagnosticCollection('atelier')
  const panels = new Map()
  const open = vscode.commands.registerCommand('atelier.preview', () => {
    const doc = vscode.window.activeTextEditor?.document
    if (!vscode.workspace.isTrusted || !doc) return
    const recipe = doc.fileName.endsWith('.recipe')
    const json = !recipe && (doc.fileName.endsWith('.json') || doc.languageId === 'json')
    if (!json && !recipe && doc.languageId !== 'adsl') return
    const key = doc.uri.toString()
    if (panels.has(key)) return panels.get(key).reveal(vscode.ViewColumn.Beside)
    const panel = makePanel(path.basename(doc.fileName))
    panels.set(key, panel)
    function refresh() {
      if (!vscode.workspace.isTrusted || doc.isClosed) return
      const config = vscode.workspace.getConfiguration('atelier', doc.uri)
      queue.update({
        executable: config.get('executable'), dockerImage: config.get('dockerImage'),
        source: doc.getText(), recipe, json,
        fileName: doc.uri.scheme === 'file' ? doc.uri.fsPath : undefined
      })
    }
    const queue = scheduler(render, data => {
      diagnostics.delete(doc.uri)
      panel.webview.postMessage(data)
    }, error => {
      const index = Math.max(0, Math.min(doc.lineCount - 1, (error.line || 1) - 1))
      const diagnostic = new vscode.Diagnostic(doc.lineAt(index).range, error.message, vscode.DiagnosticSeverity.Error)
      diagnostics.set(doc.uri, [diagnostic])
      panel.webview.postMessage({ error: error.message, line: index + 1 })
    })
    const listeners = [
      vscode.workspace.onDidChangeTextDocument(event => {
        if (event.document === doc) refresh()
      }),
      vscode.workspace.onDidChangeConfiguration(event => {
        if (event.affectsConfiguration('atelier')) refresh()
      }),
      vscode.workspace.onDidCloseTextDocument(closed => { if (doc === closed) panel.dispose() }),
      panel.webview.onDidReceiveMessage(message => {
        if (message?.action === 'line') {
          const range = diagnostics.get(doc.uri)?.[0]?.range
          if (range) vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.One, selection: range })
        } else if (message?.action === 'ready' || message?.action === 'refresh') {
          refresh()
        }
      })
    ]
    panel.onDidDispose(() => {
      queue.dispose()
      panels.delete(key)
      diagnostics.delete(doc.uri)
      listeners.forEach(listener => listener.dispose())
    })
    showPlayer(panel)
  })
  const live = vscode.commands.registerCommand('atelier.follow', () => openLive(panels))
  context.subscriptions.push(open, live, { dispose() {
    for (const panel of panels.values()) panel.dispose()
    diagnostics.dispose()
  } })
}
module.exports = { activate }
