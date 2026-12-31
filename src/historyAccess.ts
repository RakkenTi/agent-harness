import type { State } from './model'
import { covered, sourceAccess } from './sideAccess'

// Search indexes, counts, pinned requests and expanded rows must all see
// the same accessible sessions. A worker grant may change independently
// of the project permission revision.
export function readableRuns(state: State) {
  if (state.settings.some((s) => s.id === 'global' && s.denied?.includes('read'))) return []
  const projects = new Map(state.projects.map((p) => [p.id, p]))
  const chats = new Map(state.chats.map((c) => [c.id, c]))
  const allowed = new Map(state.runs.map((r) => [r.id, r]))
  for (const r of state.runs) {
    const project = projects.get(r.project)
    const chat = chats.get(r.chat)
    if (
      !project ||
      project.denied?.includes('read') ||
      (r.permission != null && project.permission !== r.permission) ||
      !chat ||
      chat.project !== r.project ||
      (chat.branch != null && chat.branch !== r.branch)
    )
      allowed.delete(r.id)
  }
  const workers = new Map<string, string>()
  for (const t of state.tasks) {
    const r = allowed.get(t.run)
    if (
      !r ||
      r.project !== t.project ||
      r.chat !== t.chat ||
      (t.branch != null && t.branch !== r.branch)
    )
      continue
    if (t.denied?.includes('read')) allowed.delete(r.id)
    else if (
      covered(r, t) &&
      !('request' in t && t.request && typeof t.request === 'object' && !covered(r, t.request))
    )
      workers.set(t.id, r.id)
  }
  const sides = state.chats.filter((c) => c.side)
  if (!sides.length) return [...allowed.values()]
  const messages = new Map(state.messages.map((m) => [m.id, m]))
  const evidence = new Map((state.evidence ?? []).map((e) => [e.id, e]))
  const attempts = new Map(state.attempts.map((a) => [a.id, a]))
  const restricted = new Set<string>()
  for (const m of state.messages) {
    const c = chats.get(m.chat)
    if (!c?.side) continue
    if (m.sideSnapshot?.workers?.some((id) => workers.get(id) !== c.side!.run)) restricted.add(c.id)
  }
  for (const c of sides) {
    const link = c.side!
    const parent = chats.get(link.chat)
    const source = allowed.get(link.run)
    const project = projects.get(c.project)
    if (
      !project ||
      c.archived ||
      !parent ||
      parent.archived ||
      parent.side ||
      parent.project !== c.project ||
      parent.branch !== link.branch ||
      !source ||
      !sourceAccess(state, source) ||
      !covered(source, source) ||
      source.project !== c.project ||
      source.chat !== parent.id ||
      source.branch !== link.branch ||
      source.permission !== project.permission ||
      link.permission !== project.permission ||
      (link.task && workers.get(link.task) !== source.id)
    ) {
      restricted.add(c.id)
      continue
    }
    if (link.attempt) {
      const a = attempts.get(link.attempt)
      if (
        !a ||
        !covered(source, a) ||
        !link.task ||
        a.task !== link.task ||
        a.run !== source.id ||
        a.project !== source.project ||
        a.chat !== source.chat ||
        a.branch !== source.branch
      )
        restricted.add(c.id)
    }
    if (link.message) {
      const m = messages.get(link.message)
      if (
        !m ||
        !covered(source, m) ||
        m.run !== source.id ||
        m.project !== source.project ||
        m.chat !== source.chat ||
        m.branch !== source.branch
      )
        restricted.add(c.id)
    }
    if (link.evidence) {
      const e = evidence.get(link.evidence)
      if (
        !e ||
        !covered(source, e) ||
        (e.branch != null && e.branch !== source.branch) ||
        (link.task ?? null) !== (e.task ?? null) ||
        e.project !== source.project ||
        e.run !== source.id ||
        e.chat !== source.chat ||
        e.status === 'stale' ||
        e.revision !== source.revision ||
        (source.testedTree && e.tree !== source.testedTree)
      )
        restricted.add(c.id)
    }
  }
  return [...allowed.values()].filter((r) => !restricted.has(r.chat))
}
