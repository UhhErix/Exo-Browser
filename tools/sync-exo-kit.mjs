// Exo Browser ships Exo Launcher's design kit (crates/exo-kit) verbatim, as Exo Cinema does.
// Check it with: node tools/sync-exo-kit.mjs <launcher-checkout>
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

export const APP_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
export const KIT = 'crates/exo-kit'
export const UPSTREAM_KIT = 'apps/launcher/native-ui/crates/exo-kit'

export const LOCAL_ONLY = []

export const EXTRA_LINES = {}

export const EXTRA_LINE_HELP = {}

export const GENERATED = {}

export const GENERATED_ENTRIES = {}

export const LINE_EDITS = {}

export const VERBATIM_DIRS = [
  { local: 'crates/exo-setup', upstream: 'apps/launcher/native-ui/crates/exo-setup' },
  { local: 'crates/exo-handover', upstream: 'apps/launcher/native-ui/crates/exo-handover' },
]

export const VERBATIM_FILES = []

const normalize = (text) => text.replaceAll('\r\n', '\n')

function readText(file) {
  return normalize(fs.readFileSync(file, 'utf8'))
}

function walk(dir) {
  const found = []
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const next = path.join(dir, entry.name)
    if (entry.isDirectory()) found.push(...walk(next))
    else found.push(next)
  }
  return found
}

const posix = (root, file) => path.relative(root, file).replaceAll('\\', '/')

export function resolveUpstream(input) {
  const root = path.resolve(input)
  if (fs.existsSync(path.join(root, UPSTREAM_KIT))) {
    const appRoot = path.join(root, 'apps', 'launcher')
    return { repoRoot: root, appRoot, kitDir: path.join(root, UPSTREAM_KIT) }
  }
  if (fs.existsSync(path.join(root, KIT))) {
    return { repoRoot: path.dirname(path.dirname(root)), appRoot: root, kitDir: path.join(root, KIT) }
  }
  throw new Error(root + ' is not an Exo Launcher checkout: no ' + UPSTREAM_KIT)
}

function stripDeclared(rel, text, problems) {
  const declared = EXTRA_LINES[rel]
  if (!declared) return text
  let out = text
  for (const line of declared) {
    const trimmed = line.trim()
    const lines = out.split('\n')
    const at = lines.findIndex((one) => one.trim() === trimmed)
    if (at < 0) {
      problems.push(rel + ': the declared local line "' + trimmed + '" is missing')
      return out
    }
    lines.splice(at, 1)
    out = lines.join('\n')
  }
  return out
}

function applyLineEdits(rel, text, problems) {
  let out = text
  for (const edit of LINE_EDITS[rel] ?? []) {
    if (!out.includes(edit.upstream)) {
      problems.push(rel + ': the declared line edit target "' + edit.upstream + '" is missing upstream: ' + edit.why)
      continue
    }
    out = out.split(edit.upstream).join(edit.local)
  }
  return out
}

function checkGeneratedEntries(root, problems) {
  for (const [rel, needles] of Object.entries(GENERATED_ENTRIES)) {
    const file = path.join(root, rel)
    if (!fs.existsSync(file)) {
      problems.push(rel + ': declared generated file is missing')
      continue
    }
    const text = readText(file)
    for (const needle of needles) {
      if (!text.includes(needle)) problems.push(rel + ': the declared glyph entry "' + needle + '" is missing; run node tools/gen-icons.mjs')
    }
  }
}

export function compareKit(upstreamInput) {
  const { repoRoot, kitDir: upstreamKit } = resolveUpstream(upstreamInput)
  const localKit = path.join(APP_ROOT, KIT)
  const localOnly = new Set(LOCAL_ONLY)
  const drift = []
  let checked = 0

  const upstreamFiles = new Set(walk(upstreamKit).map((file) => posix(upstreamKit, file)))
  for (const rel of [...upstreamFiles].sort()) {
    const local = KIT + '/' + rel
    if (localOnly.has(local)) {
      drift.push(local + ': declared local-only, but the upstream kit has it too')
      continue
    }
    const localFile = path.join(localKit, rel)
    if (!fs.existsSync(localFile)) {
      drift.push(local + ': missing here; the upstream kit has it')
      continue
    }
    checked++
    const localText = stripDeclared(local, readText(localFile), drift)
    const upstreamText = applyLineEdits(local, readText(path.join(upstreamKit, rel)), drift)
    const generated = GENERATED[local]
    if (generated) {
      const kept = (text) => text.split('\n').filter((line) => !generated.test(line)).join('\n')
      if (kept(localText) !== kept(upstreamText)) drift.push(local + ': differs from the upstream kit outside the declared glyphs')
      continue
    }
    if (localText !== upstreamText) drift.push(local + ': differs from the upstream kit')
  }

  for (const rel of walk(localKit).map((file) => posix(localKit, file)).sort()) {
    const local = KIT + '/' + rel
    if (upstreamFiles.has(rel) || localOnly.has(local)) continue
    drift.push(local + ': not in the upstream kit and not a declared addition')
  }

  for (const file of VERBATIM_FILES) {
    const localFile = path.join(APP_ROOT, file.local)
    const upstreamFile = path.join(repoRoot, file.upstream)
    if (!fs.existsSync(localFile)) {
      drift.push(file.local + ': missing here')
      continue
    }
    if (!fs.existsSync(upstreamFile)) {
      drift.push(file.local + ': the upstream checkout has no ' + file.upstream)
      continue
    }
    checked++
    if (readText(localFile) !== readText(upstreamFile)) drift.push(file.local + ': differs from ' + file.upstream)
  }

  for (const dir of VERBATIM_DIRS) {
    const localDir = path.join(APP_ROOT, dir.local)
    const upstreamDir = path.join(repoRoot, dir.upstream)
    if (!fs.existsSync(upstreamDir)) {
      drift.push(dir.local + ': the upstream checkout has no ' + dir.upstream)
      continue
    }
    if (!fs.existsSync(localDir)) {
      drift.push(dir.local + ': missing here')
      continue
    }
    const files = (root) => new Set(walk(root).map((file) => posix(root, file)).filter((rel) => !rel.startsWith('target/')))
    const upstreamFiles = files(upstreamDir)
    const localFiles = files(localDir)
    for (const rel of [...upstreamFiles].sort()) {
      if (!localFiles.has(rel)) {
        drift.push(dir.local + '/' + rel + ': missing here; ' + dir.upstream + ' has it')
        continue
      }
      checked++
      if (readText(path.join(localDir, rel)) !== readText(path.join(upstreamDir, rel))) drift.push(dir.local + '/' + rel + ': differs from ' + dir.upstream)
    }
    for (const rel of [...localFiles].sort()) {
      if (!upstreamFiles.has(rel)) drift.push(dir.local + '/' + rel + ': not in ' + dir.upstream)
    }
  }

  checkGeneratedEntries(APP_ROOT, drift)

  return { drift, checked, upstreamKit }
}

export function checkDeclarations(root = APP_ROOT) {
  const problems = []
  for (const rel of LOCAL_ONLY) {
    if (!fs.existsSync(path.join(root, rel))) problems.push(rel + ': declared addition is missing')
  }
  for (const rel of Object.keys(EXTRA_LINES)) {
    if (!fs.existsSync(path.join(root, rel))) problems.push(rel + ': declared addition is missing')
    else {
      const text = readText(path.join(root, rel))
      for (const line of EXTRA_LINES[rel]) {
        if (!text.split('\n').some((one) => one.trim() === line.trim())) problems.push(rel + ': the declared line "' + line + '" is missing')
      }
    }
  }
  for (const [rel, edits] of Object.entries(LINE_EDITS)) {
    const file = path.join(root, rel)
    if (!fs.existsSync(file)) {
      problems.push(rel + ': declared edit target is missing')
      continue
    }
    const text = readText(file)
    for (const edit of edits) {
      if (!text.includes(edit.local)) problems.push(rel + ': the declared edit is missing: ' + edit.why)
    }
  }
  checkGeneratedEntries(root, problems)
  for (const file of VERBATIM_FILES) {
    if (!fs.existsSync(path.join(root, file.local))) problems.push(file.local + ': declared file is missing')
  }
  for (const dir of VERBATIM_DIRS) {
    if (!fs.existsSync(path.join(root, dir.local))) problems.push(dir.local + ': declared folder is missing')
  }
  return problems
}

function run() {
  const target = process.argv[2]
  if (!target) {
    const problems = checkDeclarations()
    for (const problem of problems) console.error(problem)
    const count = LOCAL_ONLY.length + Object.values(EXTRA_LINES).flat().length + Object.keys(GENERATED).length + Object.values(LINE_EDITS).flat().length + VERBATIM_FILES.length
    console.log('exo-kit additions declared: ' + LOCAL_ONLY.length + ' local files, ' + Object.keys(EXTRA_LINES).length + ' files with declared extra lines, ' + Object.keys(GENERATED).length + ' generated files, ' + Object.values(LINE_EDITS).flat().length + ' line edits, ' + VERBATIM_FILES.length + ' files taken verbatim (' + count + ' declarations)')
    for (const rel of LOCAL_ONLY) console.log('  ' + rel)
    for (const [rel, lines] of Object.entries(EXTRA_LINES)) for (const line of lines) console.log('  ' + rel + ': ' + line)
    process.exit(problems.length ? 1 : 0)
  }
  const { drift, checked } = compareKit(target)
  for (const entry of drift) console.error(entry)
  console.log('exo-kit compared against ' + target + ': ' + checked + ' files checked, ' + drift.length + ' differences outside the declared additions')
  process.exit(drift.length ? 1 : 0)
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) run()
