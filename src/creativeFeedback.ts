// The selector reads local exports as data only. It never resolves references,
// trusts an approval, relinks a file or forwards an entire source document.
export type ReviewNote = { label: string; message: string; digest?: string; data: string }
type Row = Record<string, unknown>
const MiB = 1024 * 1024
export const maxReviewFile = 16 * MiB
const maxNotes = 300
const encode = (s: string) => new TextEncoder().encode(s)
const sizes = new Map([
  ['agent-feedback/1', 2],
  ['voice-studio/1', 4],
  ['meshy-prototypes/1', 0.5],
  ['game-wiki-archive/1', 8],
  ['agent-scene/1', 2],
  ['agent-scene-edit/1', 1],
  ['agent-renders/1', 2],
  ['game-wiki/1', 8],
  ['meshy-proposal/1', 0.5],
])
export class ReviewProblem extends Error {}
function check(
  value: unknown,
  message = 'Invalid review document. Check the format and field limits.',
): asserts value {
  if (!value) throw new ReviewProblem(message)
}
function row(value: unknown): Row {
  check(value && typeof value === 'object' && !Array.isArray(value))
  return value as Row
}
function rows(value: unknown, max: number, min = 0): Row[] {
  check(Array.isArray(value) && value.length >= min && value.length <= max)
  return value.map(row)
}
function integer(value: unknown, max = 1_000_000_000) {
  check(typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 && value <= max)
  return value
}
function hash(value: unknown) {
  check(typeof value === 'string' && /^[a-f0-9]{64}$/.test(value), 'Invalid recorded SHA-256.')
  return value
}
const hidden =
  /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\u200b-\u200f\u2028-\u202e\u2066-\u2069\ufeff]/
const secret =
  /(?:\b(?:authorization|password|api[ _-]?key|access[ _-]?token|secret)\s*[:=]\s*\S|\bbearer\s+\S|-----BEGIN [A-Z ]*PRIVATE KEY-----|\b(?:sk|msy)[-_][\w-]{10,})/i
const unsafePath =
  /(?:^|[\s("'=])(?:[a-z]:[\\/]|\/\S|~\/|\.{2}[\\/])|\\|(?:^|\/)\.\.(?:\/|$)|\b(?:file|https?|data|javascript):|%2[ef]|%5c/i
function plain(value: unknown, max: number, empty = false) {
  check(typeof value === 'string' && value.length <= max && (empty || value.trim().length))
  check(
    !hidden.test(value) && !secret.test(value) && !unsafePath.test(value),
    'Remove hidden characters, possible credentials, links and absolute or parent paths from the feedback.',
  )
  return value
}
function reference(value: unknown, max = 1024, scene = false) {
  // A Godot report can identify its scene with a project-relative resource name.
  check(typeof value === 'string')
  const prefix = scene && value.startsWith('res://') ? 'res://' : ''
  const name = plain(value.slice(prefix.length), max)
  check(!/[\r\n\t]|\/\/|^[~/]|^[a-z]:|^[a-z][a-z0-9+.-]*:\/|(?:^|\/)\.\.(?:\/|$)/i.test(name))
  return prefix + name
}
function parse(raw: string) {
  check(raw.length <= maxReviewFile)
  const doc = row(JSON.parse(raw))
  // JSON.parse otherwise keeps only the last duplicate, including escaped keys.
  const levels: Set<string>[] = []
  for (let i = 0; i < raw.length; i++) {
    const token = raw[i]
    if (token === '{' || token === '[') levels.push(new Set())
    else if (token === '}' || token === ']') levels.pop()
    else if (token === '"') {
      // Skip large escaped documents inside a set without copying their contents.
      const start = i
      while (++i < raw.length && raw[i] !== '"') if (raw[i] === '\\') i++
      const end = i + 1
      while (i + 1 < raw.length && /\s/.test(raw[i + 1])) i++
      if (raw[i + 1] !== ':') continue
      check(end - start <= 1538)
      const key = JSON.parse(raw.slice(start, end)) as string
      const fields = levels.at(-1)
      check(
        fields && fields.size < 1024 && key.length <= 256 && !fields.has(key),
        'Duplicate or oversized JSON field.',
      )
      fields.add(key)
    }
    check(levels.length <= 32, 'Document exceeds the nesting limit.')
  }
  return doc
}
function note(label: string, message: string, data: Row): ReviewNote {
  return {
    label,
    message,
    digest: typeof data.sha256 === 'string' ? data.sha256 :
      typeof data.reportSha256 === 'string' ? data.reportSha256 : undefined,
    data: JSON.stringify(data),
  }
}
export type VoiceChoice = { name: string; voice_id: string }
export function readVoiceSnapshot(raw: string): VoiceChoice[] | number {
  const doc = parse(raw)
  const session = doc.format === 'voice-studio/1'
  check(encode(raw).length <= (session ? 4 : 1) * MiB)
  if (!session && !doc.voices) {
    const used = integer(doc.character_count, Number.MAX_SAFE_INTEGER)
    const total = integer(doc.character_limit, Number.MAX_SAFE_INTEGER)
    check(used <= total)
    return total - used
  }
  const voices = new Map<string, string>()
  for (const v of rows(doc.voices, 500, 1)) {
    const id = reference(session ? v.id : v.voice_id, 96)
    check(/^[a-zA-Z0-9_-]+$/.test(id) && !voices.has(id))
    voices.set(id, reference(v.name, 150))
  }
  // The cast is a local voice selector. Never copy cues, scripts or directions.
  const roles = new Map<string, string[]>()
  const seen = new Set<string>()
  if (session) for (const item of rows(doc.cast, 200)) {
    const id = reference(item.voice, 96)
    const role = reference(item.role, 80)
    check(voices.has(id) && role.trim() === role && role !== '@sfx' && !seen.has(role))
    seen.add(role)
    roles.set(id, [...(roles.get(id) ?? []), role])
  }
  return Array.from(voices, ([voice_id, name]) => ({
    name: roles.has(voice_id) ? roles.get(voice_id)!.join(', ') + ' · ' + name : name,
    voice_id,
  }))
}

export function audioFeedback(sha256: string, decision: string, comment: string, atMs?: number) {
  const text = plain(comment.trim(), 500, true)
  if (atMs !== undefined) integer(atMs)
  return note(
    'Audio take' + (atMs !== undefined ? ' · ' + atMs / 1000 + ' s' : ''),
    decision + (text ? ' · ' + text : ''),
    { kind: 'audio review', sha256: hash(sha256), decision, note: text, atMs },
  )
}

function studio(n: Row) {
  const text = plain(n.text, 8000)
  const data: Row = {}
  for (const key of ['name', 'scene', 'engine', 'target', 'started']) {
    if (n[key] == null) continue
    const field = reference(n[key], 1024, key === 'scene')
    if (key === 'name')
      check(
        !field.includes('/') && !['.', '..'].includes(field),
        'Use a file name without a directory.',
      )
    data[key] = field
  }
  check(data.name || data.scene)
  for (const key of ['sha256', 'sceneSha256', 'reportSha256'])
    if (n[key] != null) data[key] = hash(n[key])
  for (const key of ['x', 'y', 'time', 'seconds', 'frame']) {
    const num = n[key]
    if (num == null) continue
    check(typeof num === 'number' && Number.isFinite(num))
    check(
      key === 'frame'
        ? Number.isSafeInteger(num)
        : num >= 0 && (!['x', 'y'].includes(key) || num <= 1),
    )
    data[key] = num
  }
  check((data.x == null) === (data.y == null))
  if (n.view != null) {
    const { yaw, pitch, zoom, light, edges } = row(n.view)
    check([yaw, pitch, zoom, light].every(Number.isFinite) && typeof edges === 'boolean')
    data.view = { yaw, pitch, zoom, light, edges }
  }
  const label = [
    data.name,
    data.scene,
    data.target,
    data.frame != null ? 'Frame ' + data.frame : null,
    data.time != null ? data.time + ' s' : null,
    typeof data.x === 'number'
      ? Math.round(data.x * 100) + '%, ' + Math.round(Number(data.y) * 100) + '%'
      : null,
    data.view ? '3D view' : null,
  ]
    .filter(Boolean)
    .join(' · ')
  return note(label, text, { ...data, text })
}
function decision(value: unknown) {
  check(value === 'Accept' || value === 'Adjust' || value === 'Reject')
  return value
}
function voice(cue: Row, index: number) {
  const versions = rows(cue.versions, 50, 1)
  const latest = versions[versions.length - 1]
  const last = rows(latest.reviews, 100).at(-1)
  if (!last) return
  const takes = rows(latest.takes, 24, 1)
  const take = integer(last.take, takes.length - 1)
  const recorded = decision(last.decision)
  if (recorded !== 'Accept' && take !== takes.length - 1) return
  const role = cue.role === '@sfx' ? 'Sound effect' : reference(cue.role, 80)
  const sha256 = hash(takes[take].hash)
  const atMs = integer(last.atMs)
  const text = plain(last.note, 1000, recorded === 'Accept')
  return note(
    ['Voice', role, 'Cue ' + (index + 1), 'Take ' + (take + 1), atMs / 1000 + ' s', recorded].join(
      ' · ',
    ),
    text,
    {
      kind: 'audio review',
      role,
      cue: index + 1,
      revision: versions.length,
      take: take + 1,
      sha256,
      atMs,
      recorded,
      text,
    },
  )
}
function prototypeNote(job: Row, index: number) {
  if (job.verdict === 'Pending') return
  const recorded = decision(job.verdict)
  check(row(job.task).status === 'SUCCEEDED')
  const asset = row(job.asset)
  const sha256 = hash(asset.sha256)
  const triangles = integer(asset.triangles, 1_000_000)
  check(triangles > 0)
  const text = plain(job.note, 1000, recorded === 'Accept')
  return note(
    'Meshy · Model ' + (index + 1) + ' · ' + triangles + ' triangles · ' + recorded,
    text,
    { kind: 'prototype review', model: index + 1, sha256, triangles, recorded, text },
  )
}
// Keep labels and prior text inside the archive. An editorial revision must
// belong to the same source page and cannot lift its restrictions.
function wikiLineage(id: unknown, history: Row[]) {
  const versions = new Set<string>()
  const source = history[0].source
  if (typeof source !== 'string' || !source.trim() || source.length > 80) return false
  for (const [i, revision] of history.entries()) {
    const item = row(revision.entry)
    const { version, edit } = revision
    if (revision.source !== source || item.id !== id || typeof version !== 'string' ||
        !/^[a-z0-9][a-z0-9_.-]{0,79}$/i.test(version)) return false
    if (edit === 0 || (history.length === 1 && edit === undefined)) {
      if (versions.has(version)) return false
      versions.add(version)
      continue
    }
    const prior = history[i - 1]
    if (!prior || !Number.isSafeInteger(edit) || typeof prior.edit !== 'number' ||
        edit !== prior.edit + 1 || prior.version !== version) return false
    const original = row(prior.entry)
    if (['private', 'unreleased', 'spoiler'].some((key) =>
      typeof original[key] !== 'boolean' || typeof item[key] !== 'boolean' ||
      (original[key] && !item[key]))) return false
  }
  return true
}

function wiki(page: Row) {
  const history = rows(page.history, 100, 1)
  if (page.held !== false || page.canon !== history.length - 1) return
  if (!wikiLineage(page.id, history)) return
  const current = history[history.length - 1],
    entry = row(current.entry)
  if (page.check !== undefined) {
    const checked = row(page.check)
    const source = history.findLastIndex((revision) => revision.edit === 0)
    if (source === -1 || checked.state !== 'match' || checked.index !== source ||
        checked.version !== history[source].version || current.version !== checked.version) return
  }
  if (entry.private !== false || entry.spoiler !== false || entry.unreleased !== false) return
  const id = reference(entry.id, 64),
    version = reference(current.version, 80)
  check(id === page.id && /^[a-z][a-z0-9-]*$/.test(id) && /^[a-z0-9][a-z0-9_.-]*$/i.test(version))
  const title = reference(entry.title, 140)
  return note('Wiki reference · ' + id + ' · ' + version, title, {
    kind: 'wiki reference',
    id,
    version,
    title,
  })
}

export type SceneItem = { label: string; fields: Row }
export type SceneReport = { summary: string; items: SceneItem[]; digest: string }

// One user-selected report. Keep only descriptive fields for the local picker.
// The attachment step below uses the same allowlist as an exported Studio note.
export async function inspectEditorReport(file: File): Promise<SceneReport> {
  check(file.size > 0 && file.size <= 2 * MiB && /\.json$/i.test(file.name),
    'Choose an editor JSON report up to 2 MiB.')
  const bytes = await file.arrayBuffer()
  check(bytes.byteLength === file.size)
  const doc = parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes))
  const digest = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)),
    (byte) => byte.toString(16).padStart(2, '0')).join('')
  const items: SceneItem[] = []
  if (doc.format === 'agent-renders/1') {
    const jobs = rows(doc.jobs, 16, 1)
    for (const [index, job] of jobs.entries()) {
      const scene = reference(job.scene)
      const started = reference(job.started, 80)
      const status = reference(job.status, 24)
      check(['complete', 'cancelled', 'interrupted', 'running'].includes(status))
      const frames = rows(job.frames, 512)
      check(frames.length <= integer(job.count))
      const label = 'Render ' + (index + 1) + ' · ' + scene + ' · ' + status
      const fields = { scene, started, engine: 'blender', reportSha256: digest }
      items.push({ label, fields })
      for (const { frame, seconds } of frames) {
        check(Number.isSafeInteger(frame) && typeof seconds === 'number' && Number.isFinite(seconds) && seconds >= 0)
        items.push({ label: label + ' · Frame ' + frame + ' · ' + seconds + ' s', fields: { ...fields, frame, seconds } })
      }
    }
    return { summary: 'Blender render history · ' + jobs.length + ' jobs', digest, items }
  }
  check(doc.format === 'agent-scene/1' && (doc.engine === 'blender' || doc.engine === 'godot'),
    'Choose a Blender or Godot scene report, playtest or Blender render history.')
  const scene = reference(doc.scene, 1024, doc.engine === 'godot')
  const nodes = rows(doc.nodes, 4096)
  const fields: Row = { scene, engine: doc.engine, reportSha256: digest }
  check(Number.isSafeInteger(doc.frame))
  fields.frame = doc.frame
  let summary = (doc.engine === 'godot' ? 'Godot' : 'Blender') + ' · ' + nodes.length + ' nodes'
  if (doc.playtest != null) {
    const run = row(doc.playtest)
    const status = reference(run.status, 16)
    check(doc.engine === 'godot' && run.format === 'agent-playtest/1' &&
      ['passed', 'failed', 'incomplete'].includes(status))
    fields.sceneSha256 = hash(run.sceneSha256)
    const errors = integer(run.errorCount)
    const checks = rows(run.checks, 1024)
    const frames = integer(run.frames)
    check(checks.every(c => typeof c.ok === 'boolean'))
    const failed = checks.filter(c => !c.ok).length
    if (status === 'passed') check(!errors && !failed && checks.length && frames > 0 && row(doc.validation).ok === true)
    summary += ' · Reported ' + status + ' · ' + frames + ' frames · ' + failed + ' failed checks · ' + errors + ' errors'
    if (typeof run.p95FrameMs === 'number' && Number.isFinite(run.p95FrameMs) && run.p95FrameMs >= 0)
      summary += ' · p95 ' + run.p95FrameMs + ' ms'
  }
  items.push({ label: 'Scene · ' + scene, fields })
  const seen = new Set<string>()
  for (const node of nodes) {
    const target = reference(doc.engine === 'godot' ? node.path : node.name)
    check(!seen.has(target))
    seen.add(target)
    items.push({ label: target + ' · ' + reference(node.type, 128), fields: { ...fields, target } })
  }
  return { summary, digest, items }
}

export function sceneFeedback(item: SceneItem, text: string) {
  return studio({ ...item.fields, text })
}
function extract(doc: Row, bytes: number) {
  const format = doc.format
  check(
    typeof format === 'string' && bytes <= (sizes.get(format) ?? 0) * MiB,
    'Unsupported export type or size.',
  )
  switch (format) {
    case 'agent-feedback/1':
      return rows(doc.notes, maxNotes, 1).map(studio)
    case 'voice-studio/1':
      return rows(doc.cues, 500).map(voice)
    case 'meshy-prototypes/1':
      return rows(doc.jobs, 64).map(prototypeNote)
    case 'game-wiki-archive/1':
      return rows(doc.pages, 500).map(wiki)
    default:
      return []
  }
}
function finalize(items: (ReviewNote | undefined)[]) {
  const notes = items.filter((n): n is ReviewNote => !!n)
  check(
    notes.length > 0,
    'No current reviews or eligible Wiki references. Reports, raw snapshots and proposals stay out.',
  )
  check(
    notes.length <= maxNotes,
    'Choose smaller exports with at most 300 current notes or references.',
  )
  return notes
}
export function readFeedback(raw: string) {
  return finalize(extract(parse(raw), encode(raw).length))
}
export async function readCreativeFeedback(raw: string) {
  const doc = parse(raw)
  const size = encode(raw).length
  check(size <= maxReviewFile, 'Choose a file up to 16 MiB.')
  const items: (ReviewNote | undefined)[] = []
  let skipped = 0
  if (doc.format === 'creative-set/1') {
    const seen = new Set<string>()
    for (const item of rows(doc.documents, 24, 1)) {
      const expected = hash(item.sha256)
      check(
        typeof item.raw === 'string' && !seen.has(expected),
        'Invalid or duplicate review document.',
      )
      seen.add(expected)
      const bytes = encode(item.raw)
      check(
        globalThis.crypto?.subtle,
        'Review set verification is unavailable. Open an individual feedback export.',
      )
      const digest = await crypto.subtle.digest('SHA-256', bytes)
      const actual = Array.from(new Uint8Array(digest), (n) =>
        n.toString(16).padStart(2, '0'),
      ).join('')
      check(actual === expected, 'A review document changed. Reopen the original review set.')
      const nested = extract(parse(item.raw), bytes.length)
      if (!nested.length) skipped++
      items.push(...nested)
    }
  } else items.push(...extract(doc, size))
  const notes = finalize(items)
  return { notes, skipped: skipped + items.length - notes.length }
}
