import type { State } from './model'
export function historyFor(
  state: State,
  search: string,
  project: string,
  since: number,
  end: number,
) {
  const term = search.trim().toLowerCase()
  const hits = new Set<string>(),
    changed = new Set<string>()
  const inPeriod = (at?: number) => !!since && at != null && since <= at && at <= end
  const record = (id?: string, at?: number, fields?: unknown[]) => {
    if (!id) return
    if (inPeriod(at)) changed.add(id)
    if (
      term &&
      !hits.has(id) &&
      fields?.some((f) =>
        String(f ?? '')
          .toLowerCase()
          .includes(term),
      )
    )
      hits.add(id)
  }
  for (const a of state.activity) record(a.run, a.at, [a.text, a.label])
  for (const m of state.messages) record(m.run, m.at, [m.text])
  for (const a of state.attempts)
    record(a.run, a.updated ?? a.at, [a.text, a.reason, a.pid, a.thread, a.model, a.role])
  if (term)
    for (const t of state.tasks)
      record(t.run, undefined, [
        t.worker,
        t.role,
        t.specialty,
        t.objective,
        t.paths?.join(' '),
        t.criteria?.join(' '),
        t.reason,
      ])
  const sessions = new Map(state.chats.map((c) => [c.id, c.title]))
  const projects = new Map(state.projects.map((p) => [p.id, p.name]))
  return state.runs
    .filter((r) => !project || r.project === project)
    .filter((r) => {
      if (!term || hits.has(r.id)) return true
      return [
        r.objective,
        r.status,
        r.reason,
        r.chat,
        r.commit,
        sessions.get(r.chat),
        projects.get(r.project),
      ].some((v) => v?.toLowerCase().includes(term))
    })
    .map((run) => ({ run, away: changed.has(run.id) || inPeriod(run.at) || inPeriod(run.updated) }))
    .sort((a, b) => (b.run.updated ?? b.run.at) - (a.run.updated ?? a.run.at))
}
