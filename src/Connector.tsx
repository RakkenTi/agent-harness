import { invoke } from '@tauri-apps/api/core'
import { useEffect, useRef, useState } from 'react'
import { RefreshCw } from 'lucide-react'
import type { Context } from './App'
import { enabled } from './Plugins'
import { type RecordRow, errorText, formatTime, uuid } from './model'
type Card = RecordRow & {
  reference: string
  lane: string
  version: number
  revision: number
  title?: string
  summary?: string
  context?: string
  key: string
  state?: string
  status?: string
  priority?: string
  worker?: string
  reviewer?: string
  stale?: boolean
  kind?: string
  removed?: boolean
}
type Writer = RecordRow & {
  status: string
  revision: number
  key: string
  kind: string
  summary?: string
  paths: string[]
}
const lanes = {
  board: 'Board',
  queue: 'Queue',
  writing: 'Workshop',
  design: 'Design',
  proposals: 'Writer requests',
  outbox: 'Delivery',
}
type Lane = keyof typeof lanes
const rank = (v: Card) => (v.priority === 'High' ? 0 : v.priority === 'Low' ? 2 : 1)
function TaskAccess({ ctx }: {ctx: Context}) {
  const project = ctx.project
  const [busy, setBusy] = useState(false)
  const [error, report] = useState('')
  const locked = useRef(false)
  const granted = !!project.connectorTaskAccess
  const eligible = project.trusted && !project.personal && enabled(project,'connector')
  if (!granted && (!eligible || project.connector)) return null
  async function change() {
    if (locked.current) return
    locked.current = true
    report('')
    setBusy(true)
    try {
      const result = await invoke<{enabled:boolean}>('plugin_setup',{
        project:project.id,permission:project.permission,input:{op:'taskAccess',enabled:!granted},
      })
      if (result?.enabled !== !granted) throw Error()
      window.dispatchEvent(new Event('refresh'))
    } catch {
      report('Permission change was not confirmed. Check project access before trying again.')
    } finally {
      locked.current = false
      setBusy(false)
    }
  }
  return <section aria-label="Task list access">
    <h3>Task list in chat</h3>
    <p>
      {granted && !eligible ? 'Task access is paused. You can still revoke it.' :
        granted ? 'Task list access is on for this project. The desktop checks it only when you ask, without sending a model request.' :
        'Allow a live read of the task list only when you ask in this project. The desktop checks the connector without sending a model request.'}
    </p>
    <p>No background sync, writing or delivery permission is added.</p>
    {project.connector && <p>The full connection is active. Revoke it separately to stop its access.</p>}
    <button type="button" disabled={busy} onClick={()=>void change()}>
      {granted ? 'Revoke task list access' : 'Review read-only task access'}
    </button>
    {error && <p role="alert">{error}</p>}
  </section>
}
export function Connector({ ctx }: { ctx: Context }) {
  const p = ctx.project,
    pid = p.id
  const [interval, delay] = useState(p.connectorInterval ?? 15)
  const [applyWriting, patch] = useState(p.applyWriting ?? true)
  const [sync, allowSync] = useState(p.syncWriting ?? true)
  const [notify, feedback] = useState(p.feedback ?? false)
  const [lane, switchTo] = useState<Lane>('board')
  const [query, search] = useState('')
  const [open, choose] = useState('')
  const [preview, show] = useState<unknown>()
  const [error, fail] = useState('')
  const [busy, set] = useState(false)
  const [summary, note] = useState('')
  const [location, place] = useState('')
  const [run, link] = useState('')
  const [kind, select] = useState('Blocked')
  const [key, setKey] = useState('')
  const [deps, setDeps] = useState('')
  const [syncToken, setToken] = useState('')
  const [message, status] = useState('')
  const generation = useRef(0)
  useEffect(
    () => () => {
      generation.current++
    },
    [],
  )
  const cards = (ctx.state.connector as Card[]).filter((v) => v.project === pid && !v.removed)
  const rows = cards
    .filter(
      (v) =>
        v.lane === lane &&
        [v.reference, v.title, v.summary, v.context, v.status, v.key, v.state]
          .join(' ')
          .toLowerCase()
          .includes(query.toLowerCase()),
    )
    .sort((a, b) => rank(a) - rank(b))
  const current = rows.find((v) => v.id === open)
  const writing = (ctx.state.writing as Writer[]).filter((v) => v.project === pid).reverse()
  const work = ctx.state.runs.filter(
    (r) => r.project === pid && r.technical === 'verified' && r.commit,
  )
  const effects = ctx.state.effects.filter((e) => e.project === pid && e.kind === 'connector').reverse()
  const covered = cards.filter(
    (v) => v.lane === 'writing' && ['Approved', 'Integrated'].includes(v.status ?? ''),
  ).length
  const coverage = cards.filter((v) => v.lane === 'writing').length
  function reset() {
    choose('')
    show(undefined)
    setToken('')
    note('')
    link('')
    place('')
    status('')
    fail('')
  }
  async function act(op: string, data: Record<string, unknown> = {}) {
    const gen = ++generation.current
    set(true)
    fail('')
    status('')
    try {
      const request = { op, ...data }
      const value = await invoke<Record<string, unknown>>('connector', {
        project: pid,
        id: uuid(),
        request,
      })
      if (gen !== generation.current) return
      if (['inspect', 'inspectChange', 'previewSync'].includes(op)) {
        show(value)
        setToken(op === 'previewSync' ? String(value.digest) : '')
      } else {
        if (op === 'refresh') status(String(value.changed) + ' changed references')
        else if (op === 'draft') {
          status('Saved a provisional request locally.')
          note('')
          setDeps('')
        } else if (op === 'configure') status('Connection settings saved.')
        else status(value.status === 'delivered' ? 'Confirmed in Connector.' : 'Saved in this project.')
        show(undefined)
        setToken('')
      }
    } catch (e) {
      if (gen === generation.current) fail(errorText(e))
    } finally {
      if (gen === generation.current) set(false)
    }
  }
  const selectRun = (
    <label>
      Tested commit
      <select
        value={run}
        onChange={(e) => {
          link(e.target.value)
          setToken('')
        }}
      >
        <option value="">Choose accepted work</option>
        {work.map((v) => (
          <option key={v.id} value={v.id}>
            {v.commit?.slice(0, 9)} · {v.objective.slice(0, 70)}
          </option>
        ))}
      </select>
    </label>
  )
  const input = (
    <label>
      Summary
      <textarea rows={3} value={summary} onChange={(e) => note(e.target.value)} />
    </label>
  )
  const target = {
    item: current?.id,
    key: current?.reference,
    version: current?.lane === 'board' ? current.at : (current?.revision ?? current?.version),
    run,
    summary,
    location,
    kind,
  }
  const taskAccess = <TaskAccess key={JSON.stringify([pid,p.permission,p.connectorTaskAccess])} ctx={ctx}/>
  if (p.connector && !enabled(p, 'connector'))
    return (
      <>
        {taskAccess}
        <p>Connector is paused. Restore the linked project and refresh its files or disconnect.</p>
        <button
          disabled={busy}
          onClick={() => act('configure', { version: p.connectorRevision, enabled: false, interval })}
        >
          Disconnect
        </button>
        {error && <p role="alert">{error}</p>}
      </>
    )
  if (!p.trusted)
    return (
      <>
        {taskAccess}
        <p>Open a trusted Extension project to connect the optional Connector bridge.</p>
        <button onClick={() => ctx.panel('projects')}>Projects and trust</button>
      </>
    )
  if (!enabled(p,'connector')) return <>
    {taskAccess}
    <p>Enable the connector on the matching project to review its connection settings.</p>
    <button type="button" onClick={() => ctx.panel('plugins')}>Plugin settings</button>
  </>
  return (
    <>
      {taskAccess}
      <details>
        <summary>Full connection · {p.connector ? p.provider?.connector?.name : 'Off'}</summary>
        <p>
          Connect this project to {p.provider?.connector?.origin} using the reviewed sibling bridge and Windows
          credentials. Drafts and notebooks stay in Connector.
        </p>
        <fieldset className="stack" disabled={busy}>
          <label>
            Check every (minutes)
            <input
              type="number"
              min={1}
              max={1440}
              value={interval}
              onChange={(e) => delay(Number(e.target.value))}
            />
          </label>
          <label>
            <input
              type="checkbox"
              checked={applyWriting}
              onChange={(e) => patch(e.target.checked)}
            />
            Apply ordinary writer-approved revisions
          </label>
          <label>
            <input type="checkbox" checked={sync} onChange={(e) => allowSync(e.target.checked)} />
            Sync mapped writing after verified integration
          </label>
          <label>
            <input type="checkbox" checked={notify} onChange={(e) => feedback(e.target.checked)} />
            Send verified feedback for explicitly linked Board IDs
          </label>
          <p>
            Significant gameplay changes wait for your decision. Writing approval and releases stay
            separate.
          </p>
          <div className="actions">
            <button
              className="primary"
              onClick={() =>
                act('configure', {
                  version: p.connectorRevision ?? 0,
                  enabled: true,
                  interval,
                  applyWriting,
                  sync,
                  notify,
                })
              }
            >
              {p.connector ? 'Save connection' : 'Connect'}
            </button>
            {p.connector && (
              <button
                onClick={() =>
                  act('configure', { version: p.connectorRevision, enabled: false, interval })
                }
              >
                Disconnect
              </button>
            )}
          </div>
        </fieldset>
      </details>
      {(error || p.connectorError) && (
        <p className="warning" role="alert">
          {error || p.connectorError}
        </p>
      )}
      {(message || busy) && <p role="status">{busy ? 'Checking current revisions…' : message}</p>}
      {p.connector && (
        <fieldset className="stack" disabled={busy}>
          <div className="row">
            <small>
              {p.connectorLast ? 'Checked ' + formatTime(p.connectorLast) : 'First check pending'}
            </small>
            <button
              onClick={() => {
                reset()
                void act('refresh')
              }}
            >
              <RefreshCw />
              Refresh
            </button>
          </div>
          <div className="actions">
            {(Object.entries(lanes) as [Lane, string][]).map(([id, label]) => (
              <button
                key={id}
                aria-pressed={lane === id}
                className={lane === id ? 'active' : ''}
                onClick={() => {
                  switchTo(id)
                  reset()
                  search('')
                }}
              >
                {label}
              </button>
            ))}
          </div>
          {lane === 'writing' && (
            <p>
              {covered} of {coverage} Workshop references approved or integrated. Writer-managed
              proposals are tracked separately.
            </p>
          )}
          {lane === 'outbox' ? (
            <>
              {!effects.length && <p>No recorded deliveries.</p>}
              {effects.map((e) => (
                <div key={e.id}>
                  <p>
                    {String(e.channel)} · {String(e.reference)} · {String(e.status)}
                  </p>
                  <p>{String(e.reason ?? '')}</p>
                  {e.status !== 'delivered' && (
                    <button onClick={() => act('reconcile', { item: e.id })}>
                      Check destination receipt
                    </button>
                  )}
                </div>
              ))}
            </>
          ) : lane === 'proposals' ? (
            <>
              <h3>Propose writing</h3>
              <label>
                Workshop or design key
                <input
                  placeholder="section/0"
                  value={key}
                  onChange={(e) => setKey(e.target.value)}
                />
              </label>
              {input}
              <label>
                Dependent assets or files
                <textarea
                  value={deps}
                  placeholder="One path per line"
                  onChange={(e) => setDeps(e.target.value)}
                />
              </label>
              {selectRun}
              <button
                disabled={!key || !summary.trim()}
                onClick={() =>
                  act('draft', {
                    key,
                    summary,
                    paths: deps
                      .split('\n')
                      .map((t) => t.trim())
                      .filter(Boolean),
                    run,
                  })
                }
              >
                Save local proposal
              </button>
              {writing.map((w) => (
                <details key={w.id}>
                  <summary>
                    <span>
                      {w.key} · {w.kind === 'proposal' ? 'Proposal' : 'Revision ' + w.revision}
                    </span>
                    <small>{w.status.replaceAll('_', ' ')}</small>
                  </summary>
                  <p>{w.summary}</p>
                  {w.paths.map((v) => (
                    <code key={v}>{v}</code>
                  ))}
                  {w.kind === 'revision' && (
                    <button
                      onClick={() => {
                        choose(w.id)
                        void act('inspectChange', { item: w.id })
                      }}
                    >
                      Read approved diff
                    </button>
                  )}
                  {w.id === open && preview != null && (
                    <pre>{JSON.stringify(preview, null, 2)}</pre>
                  )}
                  {w.status === 'waiting' && w.id === open && preview != null && (
                    <button
                      onClick={() =>
                        act('applyRevision', { key: w.key, item: w.id, version: w.revision })
                      }
                    >
                      Apply this revision
                    </button>
                  )}
                  {w.status === 'needs_decision' && w.id === open && preview != null && (
                    <button
                      onClick={() =>
                        act('approveImpact', { key: w.key, item: w.id, version: w.revision })
                      }
                    >
                      Allow gameplay change
                    </button>
                  )}
                  {w.status === 'provisional' && (
                    <button
                      onClick={() =>
                        act('sendProposal', { key: w.key, item: w.id, summary: w.summary })
                      }
                    >
                      Send to writer on Board
                    </button>
                  )}
                  {['provisional', 'submitted'].includes(w.status) && (
                    <button onClick={() => act('reject', { item: w.id })}>
                      Record writer rejection
                    </button>
                  )}
                </details>
              ))}
            </>
          ) : (
            <>
              <input
                type="search"
                aria-label="Search Connector"
                placeholder={'Search ' + lanes[lane]}
                value={query}
                onChange={(e) => {
                  reset()
                  search(e.target.value)
                }}
              />
              {!rows.length && <p>No matching {lanes[lane]} items.</p>}
              {rows.map((r) => (
                <div key={r.id}>
                  <button
                    className="row"
                    onClick={() => {
                      reset()
                      if (open !== r.id) {
                        choose(r.id)
                        void act('inspect', { item: r.id })
                      }
                    }}
                  >
                    <span>
                      {r.reference} · {r.title ?? r.summary ?? r.context ?? r.key}
                    </span>
                    <small>{r.priority ?? r.status ?? r.state ?? 'v' + r.version}</small>
                  </button>
                  {r.id === open && preview != null && (
                    <div className="stack">
                      <pre>{JSON.stringify(preview, null, 2)}</pre>
                      {lane === 'board' && (
                        <>
                          <label>
                            Result
                            <select value={kind} onChange={(e) => select(e.target.value)}>
                              {['Blocked', 'No game change', 'Integrated'].map((s) => (
                                <option key={s}>{s}</option>
                              ))}
                            </select>
                          </label>
                          {input}
                          {kind === 'Integrated' && (
                            <>
                              {selectRun}
                              <label>
                                Where players see it
                                <input value={location} onChange={(e) => place(e.target.value)} />
                              </label>
                            </>
                          )}
                          <button
                            disabled={
                              !summary.trim() ||
                              (kind === 'Integrated' && (!run || !location.trim()))
                            }
                            onClick={() => act('feedback', target)}
                          >
                            Send feedback on this card
                          </button>
                        </>
                      )}
                      {lane === 'queue' && (
                        <>
                          {r.state === 'Queued' && r.reviewer && !r.stale && (
                            <button onClick={() => act('claim', target)}>
                              Claim current revision
                            </button>
                          )}
                          {r.state === 'In development' && (
                            <>
                              {input}
                              {selectRun}
                              <div className="actions">
                                {['progress', 'blocked', 'ready'].map((op) => (
                                  <button
                                    key={op}
                                    disabled={!summary.trim() || (op === 'ready' && !run)}
                                    onClick={() => act(op, target)}
                                  >
                                    Report {op}
                                  </button>
                                ))}
                              </div>
                            </>
                          )}
                        </>
                      )}
                      {lane === 'writing' && r.status === 'Approved' && (
                        <>
                          {selectRun}
                          <button disabled={!run} onClick={() => act('previewSync', target)}>
                            Preview this key
                          </button>
                          {syncToken && (
                            <button
                              onClick={() => act('applySync', { ...target, item: syncToken })}
                            >
                              Sync reviewed text
                            </button>
                          )}
                        </>
                      )}
                    </div>
                  )}
                </div>
              ))}
            </>
          )}
        </fieldset>
      )}
    </>
  )
}
