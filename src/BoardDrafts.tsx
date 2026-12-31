import { useLayoutEffect, useState, useSyncExternalStore } from 'react'
import type { Context } from './App'
import type { Card, TaskFields } from './boardModel'
import type { Project, Scope, State } from './model'

type Target = Pick<Card, 'id' | 'version'>
type Text = { title: string; body: string; fields: TaskFields }
type Editor = Text & Pick<Card, 'dependencies' | 'run' | 'sourceVersion'>
type Pending =
  | { kind: 'manual'; text: Text }
  | { kind: 'edit'; card: Target; text: Editor; previous?: number }
  | { kind: 'note'; card: Target; text: string }
  | { kind: 'shared'; cards: Target[]; text: string }
type Owner = { scope: Scope; saved: boolean }
type Entry = { owner: Owner; drafts: Map<string, Pending>; saving?: symbol }
const target = ({ id, version }: Target) => ({ id, version })
const note = (c: Target) => JSON.stringify(['note', c.id, c.version])
const edit = (c: Target) => JSON.stringify(['edit', c.id, c.version])
export const boardScope = (project: Project, scope: Scope) =>
  JSON.stringify([
    project.id,
    project.folderId,
    project.permission,
    project.trusted,
    scope.chat,
    scope.branch,
  ])

// Shared only by panels in this window. Keep user edits, never live source
// contents, authorization choices or approval decisions.
export class BoardDrafts {
  private entries = new Map<string, Entry>()
  private listeners = new Set<() => void>()
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }
  private publish(key: string, entry: Entry) {
    if (entry.saving || entry.drafts.size) this.entries.set(key, entry)
    else this.entries.delete(key)
    this.listeners.forEach((listener) => listener())
  }
  first = (): Scope | undefined => this.entries.values().next().value?.owner.scope
  pending(project: string, chat?: string) {
    for (const {
      owner: { scope },
    } of this.entries.values())
      if (scope.project === project && (!chat || scope.chat === chat)) return true
    return false
  }
  get = (key: string) => this.entries.get(key)
  retain(scopes: Set<string>) {
    for (const key of this.entries.keys())
      if (!scopes.has(key)) {
        this.entries.delete(key)
        this.listeners.forEach((listener) => listener())
      }
  }
  put(key: string, owner: Owner, id: string, value?: Pending, expected?: Pending) {
    const current = this.entries.get(key)
    // A save can finish after the user edited the form again or lost access.
    if (!value && (!current || !expected || current.drafts.get(id) !== expected)) return
    const drafts = new Map(current?.drafts)
    if (value) drafts.set(id, value)
    else drafts.delete(id)
    this.publish(key, { owner: current?.owner ?? owner, drafts, saving: current?.saving })
  }
  begin(key: string, owner: Owner) {
    const current = this.entries.get(key)
    if (current?.saving) return
    const saving = Symbol()
    this.publish(key, {
      owner: current?.owner ?? owner,
      drafts: current?.drafts ?? new Map(),
      saving,
    })
    return () => {
      const latest = this.entries.get(key)
      if (latest?.saving === saving) this.publish(key, { ...latest, saving: undefined })
    }
  }
  reconcile(state: State) {
    for (const [key, { owner }] of this.entries) {
      const { scope } = owner
      const project = state.projects.find((p) => p.id === scope.project)
      const chat = state.chats.find((c) => c.id === scope.chat)
      if (
        !project ||
        boardScope(project, scope) !== key ||
        (chat
          ? chat.project !== project.id || chat.archived || chat.branch !== scope.branch
          : owner.saved)
      ) {
        this.entries.delete(key)
        this.listeners.forEach((listener) => listener())
      } else if (chat) owner.saved = true
    }
  }
}

export function useBoardInbox(state: State) {
  const [store] = useState(() => new BoardDrafts())
  useLayoutEffect(() => store.reconcile(state), [store, state])
  return { store, first: useSyncExternalStore(store.subscribe, store.first) }
}

export type WindowBoardDrafts = { store: BoardDrafts; project: string; chat: string; folder: string }
export const portableScope = (project: string, chat: string, folder: string) =>
  JSON.stringify([project, chat, folder])

export function useBoardChanges(ctx?: Context, windowDrafts?: WindowBoardDrafts) {
  const [local] = useState(() => new BoardDrafts())
  const store = ctx?.boardDrafts ?? windowDrafts?.store ?? local
  const key = ctx ? boardScope(ctx.project, ctx.scope) : windowDrafts
    ? portableScope(windowDrafts.project, windowDrafts.chat, windowDrafts.folder) : ''
  const owner: Owner = {
    scope: ctx?.scope ?? { project: windowDrafts?.project ?? '', chat: windowDrafts?.chat ?? '', branch: '', expected: 0 },
    saved: !!ctx?.state.chats.some((c) => c.id === ctx.scope.chat),
  }
  const entry = useSyncExternalStore(store.subscribe, () => store.get(key))
  const drafts = entry?.drafts
  const discard = (id: string) => store.put(key, owner, id, undefined, drafts?.get(id))
  const put = (id: string, value: Pending) => store.put(key, owner, id, value)
  const manual = drafts?.get('manual')
  return {
    drafts,
    discard,
    busy: !!entry?.saving,
    begin: () => store.begin(key, owner),
    manual: manual?.kind === 'manual' ? manual.text : undefined,
    create: (text: Text) =>
      text.title || text.body || Object.values(text.fields).some(Boolean)
        ? put('manual', { kind: 'manual', text })
        : discard('manual'),
    editor(c: Target) {
      const item = drafts?.get(edit(c))
      return item?.kind === 'edit' ? item : undefined
    },
    change: (c: Target, text: Editor, previous?: number) =>
      put(edit(c), { kind: 'edit', card: target(c), text, previous }),
    cancel: (c: Target) => discard(edit(c)),
    feedback(c: Target) {
      const item = drafts?.get(note(c))
      return item?.kind === 'note' ? item.text : undefined
    },
    write: (c: Card, text: string) =>
      text === c.draft ? discard(note(c)) : put(note(c), { kind: 'note', card: target(c), text }),
    clear: (c: Target) => discard(note(c)),
    shared(batch: string) {
      const item = drafts?.get(batch)
      return item?.kind === 'shared' ? item.text : ''
    },
    share: (batch: string, cards: Card[], text: string) =>
      text ? put(batch, { kind: 'shared', cards: cards.map(target), text }) : discard(batch),
  }
}
export type BoardChanges = ReturnType<typeof useBoardChanges>

export function PendingBoardChanges({
  changes,
  cards,
  names,
  resume,
  create,
}: {
  changes: BoardChanges
  cards: Card[]
  names: Map<string, string>
  resume: (cards: Card[]) => void
  create: () => void
}) {
  if (!changes.drafts?.size) return null
  const rows = new Map(cards.map((card) => [card.id, card]))
  return (
    <details className="board-box">
      <summary>Unsaved board changes · {changes.drafts.size}</summary>
      <small>Kept in this window only. Save or discard before quitting.</small>
      <div className="board-options">
        {[...changes.drafts].map(([id, item]) => {
          const targets =
            item.kind === 'manual' ? [] : item.kind === 'shared' ? item.cards : [item.card]
          const current = targets.flatMap(({ id, version }) => {
            const card = rows.get(id)
            return card && card.version === version ? [card] : []
          })
          const changed = current.length !== targets.length
          const label =
            item.kind === 'manual'
              ? 'new task'
              : (item.kind === 'edit'
                  ? 'edit'
                  : item.kind === 'note'
                    ? 'note'
                    : 'shared feedback') +
                ' · ' +
                targets
                  .slice(0, 3)
                  .map((c) => (names.get(c.id) ?? 'Unavailable card').slice(0, 80) + ' v' + c.version)
                  .join(', ') +
                (targets.length > 3 ? ' and ' + (targets.length - 3) + ' more' : '')
          return (
            <section className="board-event" key={id}>
              <strong>{label}</strong>
              {changed && (
                <>
                  <small>Card changed. Copy any text you want to keep before discarding.</small>
                  <textarea
                    readOnly
                    aria-label={'Earlier ' + label}
                    value={
                      typeof item.text === 'string'
                        ? item.text
                        : [
                            item.text.title,
                            item.text.body,
                            ...Object.values(item.text.fields),
                            ...(item.kind === 'edit'
                              ? item.text.dependencies.map((d) => rows.get(d)?.title ?? d)
                              : []),
                          ]
                            .filter(Boolean)
                            .join('\n')
                    }
                  />
                </>
              )}
              <div className="board-row">
                {!changed && (
                  <button
                    aria-label={'Resume ' + label}
                    onClick={() => (item.kind === 'manual' ? create() : resume(current))}
                  >
                    Resume
                  </button>
                )}
                <button aria-label={'Discard ' + label} onClick={() => changes.discard(id)}>
                  Discard
                </button>
              </div>
            </section>
          )
        })}
      </div>
    </details>
  )
}
