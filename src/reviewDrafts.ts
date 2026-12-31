import { useLayoutEffect, useState, useSyncExternalStore } from 'react'
import type { Run, State } from './model'
import { inspectable } from './verificationState'

export const candidate = (r: Run) =>
  JSON.stringify([r.project, r.chat, r.branch, r.id, r.revision, r.permission, r.testedTree, r.commit])

type Draft = { feedback: string; paths: string[]; busy: boolean; error: string }
const empty: Draft = { feedback: '', paths: [], busy: false, error: '' }

// One store per window. Only the edited result needs to rerender on each keystroke.
export class ReviewDrafts {
  private entries = new Map<string, { run: string; draft: Draft }>()
  private listeners = new Set<() => void>()
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }
  first = () => {
    for (const { run, draft } of this.entries.values())
      if (draft.feedback || draft.paths.length || draft.busy) return run
  }
  get = (key: string) => this.entries.get(key)?.draft ?? empty
  put(key: string, run: string, draft: Draft) {
    if (draft.feedback || draft.paths.length || draft.busy || draft.error)
      this.entries.set(key, { run, draft })
    else this.entries.delete(key)
    this.listeners.forEach(listener => listener())
  }
  reconcile(state: State) {
    if (!this.entries.size) return
    for (const [key, { run }] of this.entries) {
      const row = state.runs.find(r => r.id === run)
      const project = row && state.projects.find(p => p.id === row.project)
      if (!row || !project || candidate(row) !== key || !inspectable(state, project)(row) ||
          !state.chats.some(c => c.id === row.chat && !c.archived))
        this.put(key, run, empty)
    }
  }
}

export function useReviewInbox(state: State) {
  const [store] = useState(() => new ReviewDrafts())
  useLayoutEffect(() => store.reconcile(state), [store, state])
  const first = useSyncExternalStore(store.subscribe, store.first)
  return { store, first }
}

export function useReviewDraft(run: Run, shared?: ReviewDrafts) {
  const [local] = useState(() => shared ?? new ReviewDrafts())
  const key = candidate(run)
  const draft = useSyncExternalStore(local.subscribe, () => local.get(key))
  const update = (patch: Partial<Draft>) => local.put(key, run.id, { ...local.get(key), ...patch })
  const clear = () => local.put(key, run.id, empty)
  function submitting() {
    const sent = { ...draft, busy: true, error: '' }
    local.put(key, run.id, sent)
    return (error?: string) => {
      // Losing access while a request is pending must also discard any late reply.
      if (local.get(key) !== sent) return false
      if (error) update({ busy: false, error })
      else clear()
      return true
    }
  }
  return { ...draft, update, clear, submitting }
}
