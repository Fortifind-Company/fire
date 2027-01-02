// Shows the mistakes that `fire check` finds, and runs programs and tests.

const { execFile } = require('child_process')
const fs = require('fs')
const os = require('os')
const path = require('path')
const vscode = require('vscode')

const WEBSITE = 'https://fortifind-company.github.io/fire/docs/'
const WINDOWS = process.platform === 'win32'
const PROGRAM = WINDOWS ? 'fire.exe' : 'fire'

/** What each checked file has: its path, and the mistakes by the file they are in. */
const found = new Map()
/** The number of the newest check of each file. Results of older ones come too late. */
const newest = new Map()
let checks = 0
let mistakes
let missingShown = false

function activate(context) {
  mistakes = vscode.languages.createDiagnosticCollection('fire')
  context.subscriptions.push(
    mistakes,
    vscode.workspace.onDidOpenTextDocument(check),
    vscode.workspace.onDidSaveTextDocument(check),
    vscode.workspace.onDidCloseTextDocument((document) => forget(document.uri.fsPath)),
    vscode.workspace.onDidGrantWorkspaceTrust(checkAll),
    vscode.workspace.onDidChangeConfiguration((change) => change.affectsConfiguration('fire') && checkAll()),
    vscode.commands.registerCommand('fire.run', (file) => start('run', file)),
    vscode.commands.registerCommand('fire.test', (file) => start('test', file))
  )
  checkAll()
}

function checkAll() {
  missingShown = false
  vscode.workspace.textDocuments.forEach(check)
}

/** Where Fire is. Only whole paths count, so that a folder can't bring its own `fire`. */
async function findFire() {
  const own = vscode.workspace.getConfiguration('fire').get('path')
  if (own) return isFile(own) ? own : undefined
  // The docs put it into the last one. An editor that was open before doesn't have that in its PATH yet.
  const docs = path.join(os.homedir(), WINDOWS ? 'fire' : '.local/bin')
  for (const folder of [...(process.env.PATH || '').split(path.delimiter), docs]) {
    const file = path.join(folder, PROGRAM)
    if (path.isAbsolute(folder) && isFile(file)) return file
  }
  return WINDOWS ? fromWindows() : undefined
}

/** A folder can have the name `fire` too. */
function isFile(file) {
  try {
    return fs.statSync(file).isFile()
  } catch {
    return false
  }
}

/** The one that `fire setup` was run with. */
function fromWindows() {
  const reg = path.join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'reg.exe')
  const key = 'HKCU\\Software\\Classes\\Fire.Program\\shell\\run\\command'
  return new Promise((done) =>
    execFile(reg, ['query', key, '/ve'], { windowsHide: true }, (_, out) => {
      const file = /REG_SZ\s+"([^"]+)"/.exec(out || '')?.[1]
      done(file && isFile(file) ? file : undefined)
    })
  )
}

async function missing() {
  if (process.platform === 'darwin') {
    vscode.window.showInformationMessage('Fire runs on Windows and Linux so far. On a Mac, its files only have colors.')
    return
  }
  const choose = `Choose ${PROGRAM}`
  const choice = await vscode.window.showErrorMessage(
    `Fire was not found on this computer. Get it from the website, or choose where ${PROGRAM} is.`,
    'Get Fire',
    choose
  )
  if (choice === 'Get Fire') vscode.env.openExternal(vscode.Uri.parse(WEBSITE))
  if (choice !== choose) return
  const files = await vscode.window.showOpenDialog({ title: `Where is ${PROGRAM}?`, openLabel: 'Use this' })
  if (files) await vscode.workspace.getConfiguration('fire').update('path', files[0].fsPath, vscode.ConfigurationTarget.Global)
}

async function check(document) {
  if (document.languageId !== 'fire' || document.uri.scheme !== 'file' || !vscode.workspace.isTrusted) return
  const file = document.uri.fsPath
  if (!vscode.workspace.getConfiguration('fire').get('check')) return forget(file)
  const turn = ++checks
  newest.set(file, turn)
  const fire = await findFire()
  if (!fire) {
    if (!missingShown) {
      missingShown = true
      missing()
    }
    return
  }
  const options = { cwd: path.dirname(file), windowsHide: true, timeout: 20000, maxBuffer: 1 << 24 }
  execFile(fire, ['check', file], options, (_, _out, errors) => {
    if (newest.get(file) !== turn) return
    const before = found.get(file)
    found.set(file, byFile(read(errors), file))
    show(before, found.get(file))
  })
}

function forget(file) {
  const before = found.get(file)
  found.delete(file)
  newest.delete(file)
  show(before)
}

/** The mistakes in the text that `fire check` writes. Lines and columns start at 0. */
function read(text) {
  const all = []
  for (const part of text.replace(/\r\n/g, '\n').split(/^(?=error: )/m)) {
    if (!part.startsWith('error: ')) continue
    const lines = part.trimEnd().split('\n')
    const at = lines.findIndex((line) => /^ *--> .+:\d+:\d+$/.test(line))
    if (at < 0) {
      all.push({ line: 0, from: 0, to: 0, message: lines.join('\n').slice(7) })
      continue
    }
    const [, file, line, column] = /--> (.+):(\d+):(\d+)$/.exec(lines[at])
    // Fire counts letters, and editors count the units of UTF-16.
    const letters = [...(lines[at + 2] || '').replace(/^\d+ \| /, '')]
    const units = (count) => letters.slice(0, count).join('').length
    const marks = /\^+/.exec(lines[at + 3] || '')?.[0].length || 1
    const help = lines.slice(at + 4).join('\n').replace(/^ *= help: /, '')
    all.push({
      file,
      line: line - 1,
      from: units(column - 1),
      to: units(column - 1 + marks),
      message: lines.slice(0, at).join('\n').slice(7) + (help && `\n${help}`)
    })
  }
  return all
}

function byFile(all, own) {
  const files = new Map()
  for (const m of all) {
    const range = new vscode.Range(m.line, m.from, m.line, m.to)
    const diagnostic = new vscode.Diagnostic(range, m.message, vscode.DiagnosticSeverity.Error)
    diagnostic.source = 'fire'
    const file = path.normalize(m.file || own)
    files.set(file, [...(files.get(file) || []), diagnostic])
  }
  return files
}

/** Two open files can import the same third one, and its mistakes stay until both are without them. */
function show(...changed) {
  for (const file of new Set(changed.flatMap((files) => [...(files?.keys() || [])]))) {
    const all = new Map()
    for (const files of found.values()) {
      for (const d of files.get(file) || []) all.set(`${d.range.start.line}:${d.range.start.character}:${d.message}`, d)
    }
    mistakes.set(vscode.Uri.file(file), [...all.values()])
  }
}

async function start(what, uri) {
  const document = uri ? await vscode.workspace.openTextDocument(uri) : vscode.window.activeTextEditor?.document
  if (document?.languageId !== 'fire' || document.uri.scheme !== 'file') return
  if (!vscode.workspace.isTrusted) {
    vscode.window.showErrorMessage('Trust this folder first. Programs can change files on this computer.')
    return
  }
  if (document.isDirty && !(await document.save())) return
  const fire = await findFire()
  if (!fire) return missing()
  const file = document.uri.fsPath
  // Without a shell in between, every name of a file works.
  const execution = new vscode.ProcessExecution(fire, [what, file], { cwd: path.dirname(file) })
  const task = new vscode.Task({ type: 'fire', what, file }, vscode.TaskScope.Workspace, `${what} ${path.basename(file)}`, 'fire', execution, [])
  task.presentationOptions = { clear: true, focus: what === 'run', panel: vscode.TaskPanelKind.Shared }
  return launch(task)
}

/** In some editors (Kiro 1.6) the first program of a window ends before it began: no process, no exit code. Then once more. */
async function launch(task, again = true) {
  const dead = new Set()
  const ended = new Set()
  let ours
  const look = () => {
    if (!ended.has(ours)) return
    listeners.forEach((listener) => listener.dispose())
    if (again && dead.has(ours)) launch(task, false)
  }
  const listeners = [
    vscode.tasks.onDidStartTaskProcess((event) => event.processId === undefined && dead.add(event.execution)),
    vscode.tasks.onDidEndTask((event) => { ended.add(event.execution); look() })
  ]
  ours = await vscode.tasks.executeTask(task)
  look()
}

module.exports = { activate, findFire, read }
