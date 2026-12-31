import {
  lanes,
  type Card,
  type Edit,
  type ImportedReview,
  type Lane,
  type TaskFields,
} from './boardModel'
import { invalidFields, taskFields } from './BoardFields'

export const importLimit = 256000
const validId = (id: unknown): id is string => typeof id === 'string' && /^[\w-]{1,100}$/.test(id)
const block = '~~~agent-board'
type Details = TaskFields & { body: string; dependencies: string[]; status: Lane; decision: string }
type Line = {
  title: string
  body: string
  hasDescription?: boolean
  checked: boolean
  id?: string
  version?: number
  details?: Details
  error?: string
}

// Keep the heading editable. Entity escaping protects embedded Markdown images,
// comment delimiters and literal entity strings without losing newlines.
const entity = (ch: string) => '&#' + ch.charCodeAt(0) + ';'
const literal = (_: string, code: string) => String.fromCharCode(Number(code))
const heading = (text: string) => text.replace(/[&<>\[\]\\\r\n]/g, entity)
const decodeHeading = (text: string) => text.replace(/&#(38|60|62|91|93|92|13|10);/g, literal)
const escapeText = (text: string) =>
  heading(text)
    .replace(/[\x60~]/g, entity)
    .replace(/^([ \t]*)([-+*#=_]|\d{1,9}[.)])/, (_, space, marker) =>
      space + marker.slice(0, -1) + entity(marker.slice(-1)),
    )
// Decode block markers before ampersands so literal entity strings survive.
const decodeText = (text: string) =>
  decodeHeading(text.replace(/&#(96|126|45|43|42|35|61|95|46|41);/g, literal))

// Plain checklists may already contain literal entity strings. Mark only the
// escaped rows so legacy descriptions are never silently reinterpreted.
function compact(c: Card) {
  const title = escapeText(c.title)
  const body = c.body.split('\n').map(escapeText).join('\n')
  const suffix = title !== c.title || body !== c.body ? '-text' : ''
  return title + ' <!-- agent-board' + suffix + ':' + c.id + ':' + c.version + ' -->' +
    (body ? '\n  > ' + body.replaceAll('\n', '\n  > ') : '')
}

function formatted(c: Card) {
  const title = heading(c.title)
  const details: Details = {
    body: c.body,
    ...taskFields(c),
    dependencies: c.dependencies,
    status: c.status,
    decision: c.decision,
  }
  return [
    title + ' <!-- agent-board-v2:' + c.id + ':' + c.version + ' -->',
    '  ' + block,
    ...JSON.stringify(details, null, 2)
      .split('\n')
      .map((line) => '  ' + line),
    '  ~~~',
  ].join('\n')
}

export function markdown(cards: Card[], includeFields = false) {
  return (Object.keys(lanes) as Lane[])
    .flatMap((lane) => {
      const group = cards.filter((c) => c.status === lane)
      if (!group.length) return []
      return [
        '## ' + lanes[lane],
        ...group.map(
          (c) =>
            '- [' +
            (c.decision === 'approve' ? 'x' : ' ') +
            '] ' +
            (includeFields ? formatted(c) : compact(c)),
        ),
        '',
      ]
    })
    .join('\n')
}

function detailsOf(text: string): Details | undefined {
  let data: Details
  try {
    data = JSON.parse(text)
  } catch {
    return
  }
  if (
    !data ||
    typeof data !== 'object' ||
    Array.isArray(data) ||
    Object.keys(data).length !== 7 ||
    [
      data.owner,
      data.body,
      data.requirements,
      data.acceptanceCriteria,
      data.status,
      data.decision,
    ].some((v) => typeof v !== 'string') ||
    !Object.hasOwn(lanes, data.status) ||
    !(data.status === 'complete' ? ['approve', 'reject'] : ['', 'reopen', 'incomplete']).includes(
      data.decision,
    ) ||
    !Array.isArray(data.dependencies) ||
    data.dependencies.length > 64 ||
    !data.dependencies.every(validId) ||
    new Set(data.dependencies).size !== data.dependencies.length
  )
    return
  return data
}

export function checklist(text: string) {
  const lines: Line[] = []
  const source = text.split(/\r?\n/)
  let fence = ''
  let continuation: Line | undefined
  let encoded = false
  for (let i = 0; i < source.length; i++) {
    const line = source[i]
    const marker = line.match(/^\s*(`{3,}|~{3,})/)?.[1]
    if (marker) {
      continuation = undefined
      if (!fence) fence = marker
      else if (marker.startsWith(fence) && line.trim() === marker) fence = ''
      continue
    }
    if (fence) continue
    if (continuation && line.startsWith('  > ')) {
      const body = line.slice(4)
      continuation.body += (continuation.hasDescription ? '\n' : '') + (encoded ? decodeText(body) : body)
      continuation.hasDescription = true
      continue
    }
    continuation = undefined
    const m = line.trimEnd().match(/^\s*(?:[-+*]|\d+[.)])\s+\[([ xX])\]\s+(.+)$/s)
    if (!m) continue
    const tag = m[2].match(/<!-- agent-board(-v2|-text)?:([\w-]{1,100}):(\d+) -->$/)
    encoded = tag?.[1] === '-text'
    const title = m[2].slice(0, tag?.index).trim()
    const task: Line = {
      title,
      body: '',
      checked: m[1] !== ' ',
      id: tag?.[2],
      version: tag ? Number(tag[3]) : undefined,
    }
    lines.push(task)
    if (
      !title ||
      (tag && (!Number.isSafeInteger(task.version) || !task.version)) ||
      (!tag && m[2].includes('<!-- agent-board'))
    ) {
      task.error = 'Invalid card title or version reference.'
    }
    if (encoded) task.title = decodeText(title)
    if (tag?.[1] === '-v2') {
      task.title = decodeHeading(title)
      if (source[i + 1]?.trim() === block) {
        const start = i + 2
        i = start
        while (i < source.length && source[i].trim() !== '~~~') i++
        if (i < source.length) task.details = detailsOf(source.slice(start, i).join('\n'))
      }
      if (!task.details) task.error = 'Invalid or incomplete task fields. Check the exported block.'
      else task.body = task.details.body
    } else if (source[i + 1]?.trim() === block) {
      task.error = 'Missing versioned card reference. Restore the exported heading.'
    } else continuation = task
  }
  return lines
}

export const fieldTitles = {
  title: 'Title',
  body: 'Details',
  owner: 'Owner',
  requirements: 'Requirements',
  acceptanceCriteria: 'Acceptance criteria',
  dependencies: 'Prerequisites',
}
export type Field = keyof typeof fieldTitles
export type ImportRow = {
  id?: string
  copy: Edit
  current?: Card
  proposed?: Edit
  merge?: Edit
  changes: Field[]
  reason: string
  invalid?: boolean
}

function invalidTask(task: Line) {
  if (task.error) return task.error
  const fields = taskFields(task.details)
  if (
    !task.title.trim() ||
    Array.from(task.title).length > 220 ||
    new TextEncoder().encode(task.body).length > 16000 ||
    invalidFields(fields)
  )
    return 'Check the title, details and task field length limits.'
  if (
    [task.title, task.body, ...Object.values(fields)].some((value) =>
      /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069\ud800-\udfff]/u.test(value),
    ) ||
    fields.owner.includes('\t')
  )
    return 'Remove hidden control characters.'
}

export function previewImport(text: string, cards: Card[]): ImportRow[] {
  const byId = new Map(cards.map((c) => [c.id, c]))
  const names = new Set(cards.map((c) => c.title.trim().toLowerCase()))
  const tasks = checklist(text)
  const counts = new Map<string, number>()
  for (const task of tasks) if (task.id) counts.set(task.id, (counts.get(task.id) ?? 0) + 1)
  return tasks.map((task): ImportRow => {
    const { title, body, checked, id, version, details } = task
    const current = id ? byId.get(id) : undefined
    const copy: Edit = { op: 'create', source: 'checklist', title, body, checked }
    if (details && version) {
      Object.assign(copy, taskFields(details))
      copy.dependencies = details.dependencies
      copy.imported = { version, status: details.status, decision: details.decision }
    }
    const base = { copy, id, current, changes: [] as Field[] }
    const invalid = invalidTask(task)
    if (invalid || (id && counts.get(id)! > 1))
      return {
        ...base,
        invalid: true,
        reason: invalid || 'Duplicate card reference. Keep only one version.',
      }
    if (!id) {
      const key = title.toLowerCase()
      if (names.has(key)) return { ...base, reason: 'Duplicate title' }
      names.add(key)
      return { ...base, proposed: copy, reason: checked ? 'Add to Review' : 'Add to Backlog' }
    }
    if (!current) return { ...base, reason: 'Unknown reference' }
    const edit: Edit = { op: 'edit', entry: id, version: current.version }
    for (const field of Object.keys(fieldTitles) as Field[]) {
      // A plain checklist heading carries no instruction to erase a local
      // description. Structured blocks can still explicitly clear it.
      if (field === 'body' && !details && !task.hasDescription) continue
      if (
        copy[field] === undefined ||
        JSON.stringify(copy[field]) === JSON.stringify(current[field] ?? '')
      )
        continue
      base.changes.push(field)
      if (field === 'dependencies') edit.dependencies = copy.dependencies
      else edit[field] = copy[field] as string
    }
    if (current.status === 'complete')
      return {
        ...base,
        reason: base.changes.length ? 'Reopen before editing' : 'Keep current card',
      }
    if (current.version !== version)
      return {
        ...base,
        merge: base.changes.length && current.version > version! ? edit : undefined,
        reason: 'Conflict · local version ' + current.version + ', imported ' + version,
      }
    if (!base.changes.length) return { ...base, reason: 'Keep current card' }
    return {
      ...base,
      proposed: edit,
      reason: details ? 'Review field changes' : 'Update local text',
    }
  })
}

export type Choice = { mode: 'keep' | 'proposed' | 'copy' | 'merge'; fields?: Field[] }
export function defaultChoice(row: ImportRow): Choice {
  return { mode: row.proposed?.op === 'create' ? 'proposed' : 'keep' }
}
export function copyLane(review?: ImportedReview, checked = false): Lane {
  if (checked || review?.status === 'complete' || review?.status === 'review') return 'review'
  return review?.status ?? 'backlog'
}

export function prepareImport(rows: ImportRow[], choices: Record<number, Choice>, cards: Card[]) {
  const edits: Edit[] = []
  const copies = new Map<string, string>()
  rows.forEach((row, i) => {
    if (row.invalid) return
    const { mode, fields } = choices[i] ?? defaultChoice(row)
    const item =
      mode === 'copy'
        ? row.copy
        : mode === 'merge'
          ? row.merge
          : mode === 'proposed'
            ? row.proposed
            : undefined
    if (!item) return
    const edit = { ...item }
    if (mode === 'merge' && !fields) return
    if (edit.op === 'edit' && fields) {
      for (const key of row.changes) if (!fields.includes(key)) delete edit[key]
      if (!row.changes.some((key) => fields.includes(key))) return
    }
    if (edit.imported && row.id) copies.set(row.id, '@' + edits.length)
    edits.push(edit)
  })
  if (!edits.length) return { edits }
  const graph = new Map(cards.map((c) => [c.id, c.dependencies]))
  edits.forEach((edit, i) => {
    if (!edit.dependencies) return
    edit.dependencies = edit.dependencies.map((id) =>
      edit.imported || !graph.has(id) ? (copies.get(id) ?? id) : id,
    )
    graph.set(edit.entry ?? '@' + i, edit.dependencies)
  })
  return { edits, error: prerequisiteError(graph) }
}

export function prerequisiteError(graph: Map<string, string[]>) {
  const remaining = new Map<string, number>()
  const next = new Map<string, string[]>()
  const ready: string[] = []
  for (const [key, deps] of graph) {
    remaining.set(key, deps.length)
    if (!deps.length) ready.push(key)
    for (const id of deps) {
      if (!graph.has(id))
        return 'Include the missing prerequisite ' + id + ' or keep the local prerequisites.'
      const list = next.get(id) ?? []
      list.push(key)
      next.set(id, list)
    }
  }
  for (const key of ready)
    for (const child of next.get(key) ?? []) {
      const count = remaining.get(child)! - 1
      remaining.set(child, count)
      if (count === 0) ready.push(child)
    }
  if (ready.length !== graph.size)
    return 'These prerequisites create a cycle. Review the selected changes.'
}
