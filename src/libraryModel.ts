import type { Context } from './App'
import type { Attempt } from './model'

export type Item = {
  id: string
  kind: 'skill' | 'prompt'
  scope: 'project' | 'chat'
  title: string
  body: string
  variables: string[]
  source?: string
  origin?: { source: string; digest: string }
  shared?: number
  digest: string
  revision?: number
}
export type Catalog = {
  items: Item[]
  canShare: boolean
  canScope: boolean
  skipped: boolean
  receipts?: { id: string; at: number; worker: number; entries: Receipt[] }[]
}
export type Edit = Pick<Item, 'kind' | 'scope' | 'title' | 'body'> &
  Partial<Pick<Item, 'id' | 'digest'>> & {
    origin?: Pick<Item, 'id' | 'digest'>
  }

export function bytes(value: string) {
  return new TextEncoder().encode(value).length
}

// Match the native one-pass template grammar for immediate feedback.
// Saving and rendering always repeat validation in the native library.
export function promptFields(body: string): string[] | string {
  const fields = new Set<string>()
  const chunks = body.split('{{')
  if (chunks.shift()!.includes('}}')) return 'Remove unmatched closing braces.'
  for (const chunk of chunks) {
    const [name, ...rest] = chunk.split('}}')
    if (!rest.length) return 'Close each variable with two braces.'
    if (rest.length > 1) return 'Remove unmatched closing braces.'
    if (!/^[A-Za-z][A-Za-z0-9_]{0,39}$/.test(name) || ['constructor', 'prototype'].includes(name))
      return 'Use a name like {{topic}} with up to 40 characters. Avoid constructor and prototype.'
    fields.add(name)
    if (fields.size > 12) return 'Use at most 12 different variables.'
  }
  return [...fields]
}

export function preview(item: Pick<Item, 'kind' | 'body'>, values: Record<string, string>) {
  return item.kind === 'prompt'
    ? item.body.replace(/\{\{([a-zA-Z][a-zA-Z0-9_]*)\}\}/g, (match, key: string) =>
        Object.hasOwn(values, key) && values[key].trim() ? values[key] : match,
      )
    : item.body
}

type Receipt = { id: string; revision: number; digest: string }
type Recorded = Attempt & { librarySkills?: Receipt[] }

// A permission or a configured skill is not evidence that a worker received it.
// Show only actual prompt inclusions attached to a started CLI thread.
export function inclusions(ctx: Context, item: Item) {
  const { scope, state, project } = ctx
  const rows: { id: string; worker: number; at: number; revision: number }[] = []
  if (item.source || !project.trusted) return rows
  const allowed = (entry: { project: string; chat: string; branch?: string }) =>
    entry.project === scope.project && entry.chat === scope.chat && entry.branch === scope.branch
  const runs = new Set(
    state.runs
      .filter(
        (r) =>
          allowed(r) &&
          r.editing &&
          !r.side &&
          !r.background &&
          r.permission === project.permission,
      )
      .map((r) => r.id),
  )
  const tasks = new Map(
    state.tasks
      .filter(
        (t) =>
          allowed(t) &&
          runs.has(t.run) &&
          t.role === 'implementer' &&
          !t.denied?.some((k) => k === 'read' || k === 'isolatedEdit'),
      )
      .map((t) => [t.id, t]),
  )
  for (const a of state.attempts as Recorded[]) {
    if (
      !allowed(a) ||
      !a.thread ||
      a.role !== 'implementer' ||
      a.localCollection ||
      !Array.isArray(a.librarySkills)
    )
      continue
    const task = tasks.get(a.task)
    const receipt = a.librarySkills.find(
      (v) =>
        v.id === item.id &&
        Number.isInteger(v.revision) &&
        v.revision > 0 &&
        (item.revision == null ||
          v.revision < item.revision ||
          (v.revision === item.revision && v.digest === item.digest)) &&
        /^[a-f0-9]{64}$/.test(v.digest),
    )
    if (task && task.run === a.run && receipt)
      rows.push({
        id: a.id,
        worker: task.number,
        at: a.at,
        revision: receipt.revision,
      })
  }
  return rows.sort((a, b) => b.at - a.at)
}
