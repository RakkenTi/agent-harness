import { invoke } from '@tauri-apps/api/core'
import { ChevronRight, Pin, Plus, RotateCw, Wrench } from 'lucide-react'
import { useLayoutEffect, useRef, useState } from 'react'
import { Dialog } from './ui'
import { bytes } from './libraryModel'
import './knowledge.css'

type Item = {
  id: string
  digest: string
  title: string
  body: string
  pinned: boolean
  kind: 'note' | 'guide' | 'tool'
  source?: string
  sourceDigest?: string
  line?: number
  revision: number
  edited: boolean
  freshness: 'current' | 'changed' | 'unavailable' | 'manual'
  latest?: string
  at: number
}
type History =
  | { kind: 'decision'; id: string; title: string; decision: 'approve' | 'reject'; version: number }
  | { kind: 'failure'; id: number; at: number }
type Guide = {
  checkedAt: number
  tools: Record<string, boolean>
  items: Item[]
  skills: string[]
  partial: boolean
  history: History[]
}
type Draft = Pick<Item, 'title' | 'body' | 'pinned'> & Partial<Pick<Item, 'id' | 'digest'>>
type Props = { project: string; chat: string; name: string; close: () => void }
type Op = 'refresh' | 'pin' | 'save' | 'remove' | 'restore'

const keyOf = ({ id, digest }: Item) => ({ id, digest })
const describe = (item: Item) => {
  if (item.kind === 'note') return 'Project note'
  if (item.freshness === 'unavailable') return 'Source unavailable'
  if (item.freshness === 'changed') return 'Source changed'
  if (item.edited) return 'Edited locally'
  return item.kind === 'guide' ? 'Source excerpt' : 'Manifest match'
}
const changed = (item: Item) => item.freshness === 'changed' || item.freshness === 'unavailable'

function Discovery({ guide }: { guide: Guide }) {
  const tools = Object.entries(guide.tools)
  return (
    <>
      {(tools.length > 0 || guide.skills.length > 0) && (
        <details className="kn-discovery">
          <summary>
            <Wrench />
            Tools & skills <small>{tools.length} tool matches</small>
          </summary>
          <div className="kn-stack">
            {tools.length > 0 && (
              <small>
                Project files suggest these tools. The local check looks for executables in trusted
                search directories. It never runs them or verifies versions.
              </small>
            )}
            {tools.map(([name, found]) => (
              <div className="kn-line" key={name}>
                <strong>{name}</strong>
                <span>{found ? 'Executable found' : 'No executable detected'}</span>
              </div>
            ))}
            {guide.skills.length > 0 && (
              <p>
                Skill folders found in {guide.skills.join(' and ')}. Inspect individual skills under
                Skills and prompts in the composer.
              </p>
            )}
          </div>
        </details>
      )}
      {guide.history.length > 0 && (
        <details className="kn-discovery">
          <summary>
            Decisions & stopped requests in this chat{' '}
            <small>{guide.history.length} references</small>
          </summary>
          <div className="kn-stack">
            <small>
              Up to 12 completed board decisions and 8 stopped requests. Check the original card or
              conversation for context.
            </small>
            {guide.history.map((row) => (
              <div key={row.kind + row.id}>
                {row.kind === 'decision' ? (
                  <>
                    <strong>{row.title}</strong>
                    <small>
                      {row.decision === 'approve' ? 'Approved' : 'Rejected'} · Board revision{' '}
                      {row.version} · {row.id}
                    </small>
                  </>
                ) : (
                  <small>
                    Request stopped · {new Date(row.at).toLocaleString()} · Message {row.id}
                  </small>
                )}
              </div>
            ))}
          </div>
        </details>
      )}
    </>
  )
}

export default function PortableKnowledge({ project, chat, name, close }: Props) {
  const [guide, load] = useState<Guide>()
  const [error, fail] = useState('')
  const [busy, wait] = useState(false)
  const [draft, edit] = useState<Draft>()
  const [selected, select] = useState('')
  const [confirm, ask] = useState<'remove' | 'restore' | 'discard' | 'close'>()
  const [query, search] = useState('')
  const [filter, choose] = useState('all')
  const pending = useRef(false)
  const generation = useRef(0)

  async function send(op: Op, args: object = {}) {
    if (pending.current) return
    pending.current = true
    const current = ++generation.current
    wait(true)
    fail('')
    ask(undefined)
    try {
      const next = await invoke<Guide>('portable_knowledge', {
        request: { project, chat, op, ...args },
      })
      if (current !== generation.current) return
      load(next)
      if (op === 'save') {
        const previous = new Set(guide?.items.map((i) => i.id))
        select(
          draft?.id ?? next.items.find((i) => !previous.has(i.id) && i.kind === 'note')?.id ?? '',
        )
        edit(undefined)
        search('')
        choose('all')
      } else if (op === 'remove') select('')
    } catch (e) {
      if (current === generation.current) {
        fail(String(e))
        load(undefined)
      }
    } finally {
      if (current === generation.current) {
        pending.current = false
        wait(false)
      }
    }
  }
  useLayoutEffect(() => {
    void send('refresh')
    return () => {
      generation.current++
      pending.current = false
    }
  }, [])
  const text = query.trim().toLowerCase()
  const rows =
    guide?.items.filter(
      (item) =>
        (filter === 'all' ||
          filter === item.kind ||
          (filter === 'pinned' && item.pinned) ||
          (filter === 'changed' && changed(item))) &&
        [item.title, item.body, item.source, item.latest].join(' ').toLowerCase().includes(text),
    ) ?? []
  const invalid =
    draft &&
    (!draft.title.trim() ||
      bytes(draft.title.trim()) > 100 ||
      !draft.body.trim() ||
      bytes(draft.body) > 4096)
  const conflict =
    draft?.id &&
    guide &&
    !guide.items.some((item) => item.id === draft.id && item.digest === draft.digest)
  function cancel(exit: boolean) {
    if (busy) return
    if (draft) ask(exit ? 'close' : 'discard')
    else if (exit) close()
  }

  return (
    <Dialog wide title={'Project knowledge · ' + name} onClose={() => cancel(true)}>
      <section className="knowledge kn-stack" aria-label="Local project guide" aria-busy={busy}>
        {error && (
          <div role="alert" className="kn-error">
            {error}{' '}
            <button disabled={busy} onClick={() => send('refresh')}>
              Retry refresh
            </button>
          </div>
        )}
        {busy && <small role="status">Checking local knowledge…</small>}
        {draft ? (
          <fieldset className="kn-stack" disabled={busy}>
            <legend>{draft.id ? 'Edit local entry' : 'New project note'}</legend>
            <small>
              Saved for this project on this device. Keep credentials out. Source files stay
              unchanged.
            </small>
            <label>
              Title
              <input
                autoFocus
                value={draft.title}
                onChange={(e) => edit({ ...draft, title: e.target.value })}
              />
            </label>
            <small>{bytes(draft.title.trim())} / 100 bytes</small>
            <label>
              Details
              <textarea
                rows={8}
                value={draft.body}
                onChange={(e) => edit({ ...draft, body: e.target.value })}
              />
            </label>
            <small>{bytes(draft.body)} / 4096 bytes</small>
            <label className="kn-row">
              <input
                type="checkbox"
                checked={draft.pinned}
                onChange={(e) => edit({ ...draft, pinned: e.target.checked })}
              />
              Pin to top
            </label>
            {conflict && (
              <p role="alert" className="kn-warn">
                The entry or source changed. Keep a copy of your draft before cancelling to compare
                it.
              </p>
            )}
            {confirm === 'close' || confirm === 'discard' ? (
              <div className="kn-row">
                <span>Discard this draft?</span>
                <button onClick={() => ask(undefined)}>Keep editing</button>
                <button
                  onClick={() => {
                    edit(undefined)
                    ask(undefined)
                    if (confirm === 'close') close()
                  }}
                >
                  Discard draft
                </button>
              </div>
            ) : (
              <div className="kn-row">
                <button onClick={() => cancel(false)}>Cancel</button>
                <button
                  className="primary"
                  disabled={!!invalid || !!conflict || !guide}
                  onClick={() => send('save', draft)}
                >
                  {draft.id ? 'Save changes' : 'Save note'}
                </button>
              </div>
            )}
          </fieldset>
        ) : (
          guide && (
            <>
              <div className="kn-row kn-check">
                <div className="kn-fill">
                  <strong>Checked {new Date(guide.checkedAt).toLocaleString()}</strong>
                  <small>
                    Selected guides, manifests and notes stay on this device. Nothing is sent to
                    workers.
                  </small>
                </div>
                <button disabled={busy} onClick={() => send('refresh')}>
                  <RotateCw />
                  Refresh sources
                </button>
                <button
                  disabled={busy}
                  onClick={() => {
                    ask(undefined)
                    edit({ title: '', body: '', pinned: false })
                  }}
                >
                  <Plus />
                  Add note
                </button>
              </div>
              {guide.partial && (
                <small className="kn-warn">
                  Partial results. Some sources were unsafe, unreadable, invalid or over 64 KiB.
                </small>
              )}
              <Discovery guide={guide} />
              {guide.items.length === 0 ? (
                <p className="kn-empty">
                  No recognized project guides or manifests yet. Add a note about setup,
                  requirements or a successful fix.
                </p>
              ) : (
                <>
                  <div className="kn-controls">
                    <input
                      aria-label="Search project knowledge"
                      placeholder="Find text or a source"
                      type="search"
                      value={query}
                      onChange={(e) => {
                        search(e.target.value)
                        ask(undefined)
                      }}
                    />
                    <select
                      aria-label="Filter knowledge"
                      value={filter}
                      onChange={(e) => {
                        choose(e.target.value)
                        ask(undefined)
                      }}
                    >
                      <option value="all">All entries</option>
                      <option value="guide">Guides</option>
                      <option value="tool">Tools</option>
                      <option value="note">Notes</option>
                      <option value="pinned">Pinned</option>
                      <option value="changed">Check source</option>
                    </select>
                  </div>
                  {!rows.length && <p>No matching entries.</p>}
                  <div className="kn-list">
                    {rows.map((item) => {
                      const open = selected === item.id
                      return (
                        <article key={item.id} className={open ? 'kn-active' : ''}>
                          <button
                            className="kn-item"
                            aria-expanded={open}
                            disabled={busy}
                            onClick={() => {
                              select(open ? '' : item.id)
                              ask(undefined)
                            }}
                          >
                            <ChevronRight />
                            <span>
                              <strong>
                                {item.pinned && <Pin aria-label="Pinned" />} {item.title}
                              </strong>
                              <small className={changed(item) ? 'kn-warn' : ''}>
                                {describe(item)}
                                {item.source && ' · ' + item.source}
                              </small>
                            </span>
                          </button>
                          {open && (
                            <div className="kn-detail kn-stack">
                              <div className="kn-body">{item.body}</div>
                              {item.latest && (
                                <details>
                                  <summary>Compare current source</summary>
                                  <div className="kn-body">{item.latest}</div>
                                </details>
                              )}
                              <small>
                                Revision {item.revision} · {new Date(item.at).toLocaleString()}
                              </small>
                              {item.source && (
                                <details className="kn-source">
                                  <summary>Source details</summary>
                                  <dl>
                                    <dt>Origin</dt>
                                    <dd>
                                      {item.source} · Line {item.line}
                                    </dd>
                                    <dt>Source digest</dt>
                                    <dd>{item.sourceDigest}</dd>
                                    <dt>Confidence</dt>
                                    <dd>
                                      {changed(item)
                                        ? 'Check the original before relying on this entry.'
                                        : item.edited
                                          ? 'Owner edit'
                                          : item.kind === 'tool'
                                            ? 'Inferred from a manifest'
                                            : 'Direct excerpt'}
                                    </dd>
                                  </dl>
                                </details>
                              )}
                              {confirm === 'remove' || confirm === 'restore' ? (
                                <div className="kn-row">
                                  <span>
                                    {confirm === 'restore'
                                      ? 'Replace your edits with the current source?'
                                      : item.source
                                        ? 'Remove this local entry until its source changes?'
                                        : 'Delete this project note?'}
                                  </span>
                                  <button onClick={() => ask(undefined)}>Cancel</button>
                                  <button onClick={() => send(confirm, keyOf(item))}>
                                    {confirm === 'restore' ? 'Replace edits' : 'Confirm removal'}
                                  </button>
                                </div>
                              ) : (
                                <fieldset disabled={busy} className="kn-row">
                                  <button
                                    onClick={() =>
                                      send('pin', { ...keyOf(item), pinned: !item.pinned })
                                    }
                                  >
                                    {item.pinned ? 'Unpin' : 'Pin'}
                                  </button>
                                  <button
                                    onClick={() =>
                                      edit({
                                        ...keyOf(item),
                                        title: item.title,
                                        body: item.body,
                                        pinned: item.pinned,
                                      })
                                    }
                                  >
                                    Edit
                                  </button>
                                  {item.source &&
                                    item.edited &&
                                    item.freshness !== 'unavailable' && (
                                      <button onClick={() => ask('restore')}>Restore source</button>
                                    )}
                                  <button onClick={() => ask('remove')}>Remove</button>
                                </fieldset>
                              )}
                            </div>
                          )}
                        </article>
                      )
                    })}
                  </div>
                </>
              )}
            </>
          )
        )}
      </section>
    </Dialog>
  )
}
