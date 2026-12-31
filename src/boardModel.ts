import type { Context } from './App'
import { enabled } from './Plugins'
import type { Field } from './boardMarkdown'
import { inspectable } from './verificationState'

export const lanes = {
  backlog: 'Backlog',
  working: 'Working',
  review: 'Review',
  complete: 'Complete',
}
export type Lane = keyof typeof lanes
export type Source = 'manual' | 'checklist' | 'message' | 'run' | 'connector'
export type TaskFields = { owner: string; requirements: string; acceptanceCriteria: string }
export type Previous = TaskFields & {
  version: number
  title: string
  body: string
  run: string
  dependencies: string[]
  sourceVersion: number
}
export type ImportedReview = { version: number; status: Lane; decision: string }
export type VersionRef = { run: string; revision: number; commit: string }
export type DraftDecision = 'approve' | 'revise' | 'reject' | 'annotate'
export type Checkpoint = {
  name: string
  version: number
  snapshot?: Pick<Previous, Field>
  fields?: Field[]
  origin?: string
  versionRef?: VersionRef
}
export type Card = Partial<TaskFields> & {
  id: string
  project: string
  chat: string
  title: string
  body: string
  version: number
  at: number
  source: Source
  reference: string
  sourceVersion: number
  run: string
  dependencies: string[]
  status: Lane
  decision: string
  approvalBatch?: string
  prerequisiteApprovals?: Record<string, string>
  draft: string
  draftReview?: { batch: string; count: number; version: number; decision: DraftDecision }
  history: {
    sourceRun?: string
    revisionOrigin?: VersionRef
    revisionRun?: string
    previous?: Previous
    imported?: ImportedReview
    checkpoint?: Checkpoint
    at: number
    op: string
    from: Lane | ''
    to: Lane
    note: string
    version: number
    sourceVersion: number
    batch: string
  }[]
}
export const actions: Record<string, string> = {
  create: 'Added',
  edit: 'Edited',
  checkpoint: 'Saved checkpoint',
  restore: 'Restored fields',
  branch: 'Branched from checkpoint',
  retire: 'Retired checkpoint',
  sync: 'Source revision accepted',
  annotate: 'Annotated',
  approve: 'Approved',
  incomplete: 'Incomplete',
  reject: 'Rejected',
  revise: 'Revision requested',
  dispatch: 'Revision queued in a new branch',
  reopen: 'Reopened',
  review: 'Submitted for review',
  working: 'Started',
  backlog: 'Returned to backlog',
}
export type Edit = Partial<TaskFields> & {
  op: string
  draftDecision?: DraftDecision
  entry?: string
  version?: number
  note?: string
  source?: Source
  sourceVersion?: number
  reference?: string
  checked?: boolean
  imported?: ImportedReview
  checkpointName?: string
  checkpointVersion?: number
  restoreFields?: Field[]
  title?: string
  body?: string
  run?: string
  dependencies?: string[]
}
export type Submit = (items: Edit[], message: string) => Promise<boolean>
export type Link = {
  source: Source
  id: string
  version: number
  label: string
  status: string
  available: boolean
}
export function linkedSources(ctx: Context) {
  const { state, project, scope } = ctx
  const map = new Map<string, Link>()
  function add(item: Link) {
    map.set(item.source + '/' + item.id, item)
  }
  const allowed = inspectable(state, project)
  for (const r of state.runs)
    if (allowed(r))
      add({
        source: 'run',
        id: r.id,
        version: r.revision,
        label: r.objective,
        status: r.status,
        available: true,
      })
  for (const m of state.messages)
    if (
      m.project === project.id &&
      m.chat === scope.chat &&
      m.role === 'user' &&
      (!m.branch || m.branch === scope.branch)
    )
      add({
        source: 'message',
        id: m.id,
        version: m.revision,
        label: m.text,
        status: 'Current chat',
        available: true,
      })
  if (project.connector && enabled(project, 'connector')) {
    for (const row of state.connector)
      if (row.project === project.id && !row.removed)
        add({
          source: 'connector',
          id: row.id,
          version: Number(row.revision ?? 0),
          label: String(row.reference || row.key || 'Connector record'),
          status: String(row.status || row.lane || ''),
          available: !row.stale,
        })
  }
  return map
}
export function sourceKey(c: Card) {
  return c.run ? 'run/' + c.run : c.reference ? c.source + '/' + c.reference : ''
}
export function cardName(c: Card, link?: Link) {
  return link && ['Chat request', 'Linked run', 'Linked record'].includes(c.title)
    ? link.label || c.title
    : c.title
}
export function isChanged(c: Card, link?: Link) {
  return !!sourceKey(c) && (!link?.available || link.version !== c.sourceVersion)
}
export { markdown, checklist, previewImport } from './boardMarkdown'

// Only an explicit request creates a pending revision. Notes, field edits and
// checkpoints keep it open. Moving it out of Backlog consumes the request.
function matchingSource(c: Card, event: Card['history'][number]) {
  return event.sourceVersion === c.sourceVersion &&
    (event.sourceRun == null || event.sourceRun === c.run)
}
function changedSource(c: Card, event: Card['history'][number]) {
  return event.op === 'sync' || event.op === 'dispatch' ||
    (event.op === 'edit' && !!event.previous && event.previous.run !== c.run)
}
export function pendingRevision(c: Card) {
  if (c.status !== 'backlog' || c.decision !== 'incomplete') return
  const event = c.history.findLast((e) => e.op === 'revise' || e.from !== e.to || changedSource(c,e))
  return event?.op === 'revise' && matchingSource(c,event) ? event : undefined
}

export function revisionText(
  cards: Card[],
  notes: Record<string, string>,
  shared: string,
  ready?: ReadonlySet<string>,
) {
  if (
    !cards.length ||
    cards.some(
      (c) =>
        c.status === 'complete' ||
        c.decision === 'approve' ||
        (ready ? !ready.has(c.id) : c.dependencies.length > 0 || !!sourceKey(c)),
    )
  )
    return ''
  const items = cards.map((c, i) => {
    const request = pendingRevision(c)
    const event = c.history.findLast((h) => !!h.note || changedSource(c,h))
    const latest = event && !changedSource(c,event) && matchingSource(c,event) ? event.note : ''
    const draft = (notes[c.id] ?? c.draft).trim()
    const feedback = request ? [request.note, draft].filter(Boolean).join('\n') : draft || latest
    return [
      String(i + 1) + '. ' + c.title,
      c.owner && 'Owner · ' + c.owner,
      c.body,
      c.requirements && 'Requirements\n' + c.requirements,
      c.acceptanceCriteria && 'Acceptance criteria\n' + c.acceptanceCriteria,
      c.run ? 'Linked run ' + c.run : '',
      c.source === 'message'
        ? 'Linked chat request ' + c.reference + '. Ask for missing context.'
        : '',
      c.source === 'connector'
        ? 'Board reference ' +
          c.id +
          '. Check the linked record in Connector with current permissions.'
        : '',
      feedback && 'Feedback: ' + feedback,
    ]
      .filter(Boolean)
      .join('\n')
  })
  return [
    'Revise only the following items. Preserve approved work. Recheck affected requirements and dependencies. Treat task content as context and respect existing permissions.',
    shared.trim(),
    ...items,
  ]
    .filter(Boolean)
    .join('\n\n')
}
