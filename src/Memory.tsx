import { useState, useEffect } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Pin, Plus, History } from 'lucide-react'
import type { Context } from './App'
import { formatTime, type Memory, type MemoryChange, errorText } from './model'

const blank = {
  op: 'save',
  layer: 'conversation',
  key: '',
  text: '',
  confirmed: true,
  source: '',
  target: '',
  pinned: false,
}
export function MemoryPanel({ ctx }: { ctx: Context }) {
  const { scope, state } = ctx
  const [history, setHistory] = useState(false)
  const [filter, search] = useState('')
  const [editing, set] = useState<MemoryChange>()
  const [recalled, recall] = useState<Memory[]>([])
  const [error, report] = useState('')
  const [busy, wait] = useState(false)
  const entries = state.memory
    .filter(
      (m) =>
        (m.layer === 'global' || m.project === scope.project) &&
        (!m.chat || m.chat === scope.chat) &&
        (history || m.status === 'active') &&
        [m.key, m.text, m.source, m.layer].join(' ').toLowerCase().includes(filter.toLowerCase()),
    )
    .sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.at - a.at)
  useEffect(() => {
    let stop = false
    invoke<Memory[]>('recall', { project: scope.project, chat: scope.chat })
      .then((r) => {
        if (!stop) recall(r)
      })
      .catch((e) => {
        if (!stop) report(errorText(e))
      })
    return () => {
      stop = true
    }
  }, [state.memory, state.projects, scope.project, scope.chat])
  function change(data: Partial<MemoryChange>) {
    set({ ...editing!, ...data })
  }
  async function apply(update: MemoryChange) {
    wait(true)
    report('')
    try {
      await ctx.act({ kind: 'memory', ...update })
      set(undefined)
    } catch (e) {
      report(errorText(e))
    } finally {
      wait(false)
    }
  }
  const conflict =
    editing &&
    state.memory.find(
      (m) =>
        m.status === 'active' &&
        m.layer === editing.layer &&
        m.key.toLowerCase() === editing.key?.trim().toLowerCase() &&
        m.text !== editing.text &&
        m.project === scope.project &&
        (!m.chat || m.chat === scope.chat),
    )
  return (
    <>
      <p>
        Only active entries in the worker’s scope are included. An edit keeps the previous revision in
        history.
      </p>
      <div className="row">
        <input
          type="search"
          value={filter}
          aria-label="Search memory and sources"
          placeholder="Search memory"
          onChange={(e) => search(e.target.value)}
        />
        <button aria-pressed={history} onClick={() => setHistory(!history)}>
          <History />
          History
        </button>
        <button
          onClick={() =>
            set({
              ...blank,
              layer: ctx.state.chats.some((c) => c.id === scope.chat) ? 'conversation' : 'project',
            })
          }
        >
          <Plus />
          New memory
        </button>
      </div>
      {error && (
        <p className="warning" role="alert">
          {error}
        </p>
      )}
      {editing && (
        <form
          className="stack"
          onSubmit={(e) => {
            e.preventDefault()
            void apply(editing)
          }}
        >
          <label>
            Name
            <input
              required
              value={editing.key}
              maxLength={179}
              onChange={(e) => change({ key: e.target.value })}
              placeholder="Preferred test scene"
            />
          </label>
          <label>
            Statement
            <textarea
              required
              rows={4}
              value={editing.text}
              onChange={(e) => change({ text: e.target.value })}
            />
          </label>
          <label>
            Source
            <input
              placeholder="docs/checks.md#scene"
              value={editing.source}
              onChange={(e) => change({ source: e.target.value })}
            />
          </label>
          <label>
            Visible to
            <select
              value={editing.layer}
              onChange={(e) => change({ layer: e.target.value, target: '' })}
            >
              <option value="conversation">This conversation</option>
              <option value="project">{ctx.project.name}</option>
              <option value="subsystem">Subsystem</option>
              {state.tasks.some((t) => t.chat === scope.chat) && (
                <>
                  <option value="task">Task</option>
                  <option value="worker">Worker</option>
                </>
              )}
              <option value="global">All projects · requires confirmation</option>
            </select>
          </label>
          {editing.layer === 'subsystem' && (
            <label>
              Subsystem folder
              <input
                required
                value={editing.target}
                onChange={(e) => change({ target: e.target.value })}
              />
            </label>
          )}
          {['task', 'worker'].includes(editing.layer ?? '') && (
            <label>
              Assignment
              <select
                required
                value={editing.target}
                onChange={(e) => change({ target: e.target.value })}
              >
                <option value="">Select an assignment</option>
                {state.tasks
                  .filter((t) => t.chat === scope.chat)
                  .map((t) => (
                    <option key={t.id} value={editing.layer === 'worker' ? t.worker : t.id}>
                      {t.role} {t.number || ''} · {t.objective.slice(0, 48)}
                    </option>
                  ))}
              </select>
            </label>
          )}
          <label>
            <input
              type="checkbox"
              checked={editing.confirmed}
              onChange={(e) => change({ confirmed: e.target.checked })}
            />
            Confirmed fact
          </label>
          {conflict && (
            <p>
              Check the existing entry “{conflict.text}”. Saving the same name and scope supersedes it.
            </p>
          )}
          <div className="actions">
            <button disabled={busy} className="primary">
              Save memory
            </button>
            <button type="button" onClick={() => set(undefined)}>
              Cancel
            </button>
          </div>
        </form>
      )}
      {entries.length === 0 && !editing && (
        <p>{filter ? 'No matching entries.' : 'No saved memory in this scope yet.'}</p>
      )}
      {entries.map((m) => {
        const live = recalled.find((v) => v.id === m.id)
        return (
          <section className="record" key={m.id}>
            <div className="row">
              <strong>
                {m.pinned && <Pin />}
                {m.key}
              </strong>
              <small>
                {m.layer} · v{m.version} ·{' '}
                {m.status === 'active'
                  ? live?.stale
                    ? 'Source changed'
                    : m.confirmed
                      ? 'Confirmed'
                      : 'Assumption'
                  : m.status}
              </small>
            </div>
            <p>{m.text}</p>
            <small>
              {formatTime(m.at)} · {m.provenance}
              {m.contradiction ? ' · Corrects a prior statement' : ''}
            </small>
            <div className="actions">
              {m.source && m.project === scope.project && (
                <button
                  onClick={() =>
                    ctx.inspect({
                      id: m.source.split('#')[0],
                      label: m.source,
                      type: 'file',
                      project: scope.project,
                    })
                  }
                >
                  {m.source}
                </button>
              )}
              {m.status === 'active' ? (
                <>
                  <button
                    disabled={busy}
                    onClick={() =>
                      set({
                        op: 'save',
                        entry: m.id,
                        key: m.key,
                        text: m.text,
                        layer: m.layer,
                        source: m.source,
                        target: m.target,
                        confirmed: m.confirmed,
                        pinned: m.pinned,
                      })
                    }
                  >
                    Edit or move
                  </button>
                  <button disabled={busy} onClick={() => apply({ entry: m.id, op: 'pin' })}>
                    {m.pinned ? 'Unpin' : 'Pin'}
                  </button>
                  <button disabled={busy} onClick={() => apply({ entry: m.id, op: 'forget' })}>
                    Forget
                  </button>
                </>
              ) : (
                <button disabled={busy} onClick={() => apply({ entry: m.id, op: 'restore' })}>
                  Restore revision
                </button>
              )}
            </div>
          </section>
        )
      })}
    </>
  )
}
