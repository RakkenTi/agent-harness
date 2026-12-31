import type { Run, State } from './model'

type Edge = { project: string; from: string; chat: string; permission?: number }
function edge(row: unknown): row is Edge {
  return (
    !!row &&
    typeof row === 'object' &&
    ['project', 'from', 'chat'].every((key) => {
      const value = (row as Record<string, unknown>)[key]
      return typeof value === 'string' && !!value
    })
  )
}

// Mirror sessions::require and sessions::covered while rendering a saved
// snapshot. The native transaction still rechecks permissions at dispatch.
export function sourceAccess(state: State, source: Run) {
  const reads = 'sessionReads' in source ? source.sessionReads : undefined
  if (reads != null && !Array.isArray(reads)) return false
  return (
    !source.side &&
    (reads ?? []).every((r: unknown) => {
      if (!edge(r) || !Number.isSafeInteger(r.permission)) return false
      const project = state.projects?.find((p) => p.id === r.project)
      return (
        project &&
        !project.denied?.includes('read') &&
        project.permission === r.permission &&
        state.chats.some((c) => c.id === r.chat && c.project === r.project && !c.archived) &&
        (r.from === r.project ||
          state.links?.some((l) => l.project === r.from && l.target === r.project))
      )
    })
  )
}

export function covered(source: Run, row: object) {
  if ('connectorSource' in row && row.connectorSource != null) return false
  if (!('sessionOrigins' in row) || row.sessionOrigins == null) return true
  const reads = 'sessionReads' in source ? source.sessionReads : []
  return (
    Array.isArray(row.sessionOrigins) &&
    Array.isArray(reads) &&
    row.sessionOrigins.every(
      (o: unknown) =>
        edge(o) &&
        reads.some(
          (r: unknown) =>
            edge(r) && r.from === o.from && r.project === o.project && r.chat === o.chat,
        ),
    )
  )
}
