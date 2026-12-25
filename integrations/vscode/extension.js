'use strict'
const vscode = require('vscode')
const { randomBytes } = require('node:crypto')
const { readFileSync } = require('node:fs')
const path = require('node:path')
const { scheduler, render } = require('./render')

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
    const panel = vscode.window.createWebviewPanel('atelier.preview', path.basename(doc.fileName),
      vscode.ViewColumn.Beside, { enableScripts: true, retainContextWhenHidden: true, localResourceRoots: [] })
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
    panel.webview.html = readFileSync(path.join(__dirname, 'preview.html'), 'utf8')
      .replaceAll('__NONCE__', randomBytes(18).toString('hex'))
  })
  context.subscriptions.push(open, { dispose() {
    for (const panel of panels.values()) panel.dispose()
    diagnostics.dispose()
  } })
}
module.exports = { activate }
