import { useState, useMemo, useDeferredValue, useEffect, useRef, useLayoutEffect } from 'react'
import { running, type State, type Run, formatTime, keep, remember } from './model'
import type { Context } from './App'
import { WorkerMode } from './Astra'
import { ProviderEvidence } from './providerEvidence'
import { Controls } from './Timeline'
import { PreferencesPanel } from './Preferences'
import { historyFor } from './activityIndex'
import { readableRuns } from './historyAccess'
import { Roadmap } from './Roadmap'

import { Diagnostics, sanitized } from './Diagnostics'
import { Explorer } from './SwarmExplorer'
import { focusRun, elapsed, phase, title } from './swarm'

type Tab = 'Live' | 'History' | 'Diagnostics'
export default function Activity({ ctx, initial }: { ctx: Context; initial?: string }) {
  const { project } = ctx
  const state = useMemo(() => ({ ...ctx.state, runs: readableRuns(ctx.state) }), [ctx.state])
  const [tab, open] = useState<Tab>('Live')
  const [id, pick] = useState(initial ?? '')
  const [focus, target] = useState<{
    task?: string
    attempt?: string
    evidence?: string
  }>({})
  const [auto, play] = useState(false)
  const [scope, select] = useState('all')
  const [input, type] = useState('')
  const [away, filter] = useState(false)
  const [limit, more] = useState(40)
  const pane = useRef<HTMLDivElement>(null)
  const offsets = useRef(new Map<string, number>())
  const query = useDeferredValue(input)
  const settings = state.settings.find((s) => s.id === 'global')
  const since = settings?.awaySince ?? 0
  const end = settings?.tray ? Infinity : (settings?.returnedAt ?? 0)
  const matches = useMemo(
    () => historyFor(state, query, scope === 'local' ? project.id : '', since, end),
    [state, query, scope, project.id, since, end],
  )
  const recent = matches.filter((x) => x.away)
  const visible = away ? recent : matches
  const count = (s: string) => recent.filter((v) => v.run.status === s).length
  const runs = useMemo(
    () =>
      [...state.runs].sort(
        (a, b) =>
          Number(running(b.status)) - Number(running(a.status)) ||
          (b.updated ?? b.at) - (a.updated ?? a.at),
      ),
    [state.runs],
  )
  const current = id ? runs.find((r) => r.id === id) : focusRun(runs, ctx.scope.chat)
  const archived = !!current && state.chats.some(c => c.id === current.chat && c.archived)
  useLayoutEffect(() => {
    const parent = pane.current?.closest<HTMLElement>('.dialog-content')
    if (!parent) return
    const key = tab === 'History' ? tab : tab + '/' + current?.id
    parent.scrollTop = offsets.current.get(key) ?? 0
    return () => {
      offsets.current.set(key, parent.scrollTop)
    }
  }, [tab, current?.id])
  useEffect(() => {
    pick(initial ?? '')
    const link = initial && initial === ctx.selection?.run ? ctx.selection : undefined
    target(link ?? {})
    open(link?.diagnostics ? 'Diagnostics' : 'Live')
    play(false)
  }, [initial, ctx.selection])
  const describe = (r: Run) =>
    (state.projects.find((p) => p.id === r.project)?.name ?? 'Project') +
    ' · ' +
    phase(r.status) +
    ' · ' +
    r.objective.replace(/\s+/g, ' ').slice(0, 130)
  function view(r: Run, replay = false) {
    target({})
    pick(r.id)
    play(replay)
    open('Live')
  }
  return (
    <div ref={pane} className="activity">
      <div className="sw-tabs" role="group" aria-label="Activity view">
        {(['Live', 'History', 'Diagnostics'] as const).map((name) => (
          <button
            key={name}
            aria-pressed={tab === name}
            onClick={() => {
              open(name)
              play(false)
              if (name === 'Live' && tab === 'Live') {
                pick('')
                target({})
              }
            }}
          >
            {name}
          </button>
        ))}
        <span className="grow" />
        {id && tab === 'Live' && (
          <button
            onClick={() => {
              pick('')
              target({})
              play(false)
            }}
          >
            Follow active run
          </button>
        )}
        {initial && (
          <button
            onClick={() => {
              pick('')
              open('History')
            }}
          >
            Show all activity
          </button>
        )}
      </div>
      {tab === 'Live' && !!since && end > since && recent.length > 0 && (
        <div className="sw-bar">
          <b>While you were away</b> · {recent.length} updated{' '}
          <button
            onClick={() => {
              filter(true)
              open('History')
            }}
          >
            Inspect this period
          </button>
        </div>
      )}
      {tab === 'History' ? (
        <>
          <div className="row activity-filters">
            <input
              type="search"
              className="grow"
              value={input}
              aria-label="Search objectives, files, workers and results"
              placeholder="Search activity"
              onChange={(e) => {
                type(e.target.value)
                more(40)
              }}
            />
            <select
              aria-label="Activity scope"
              value={scope}
              onChange={(e) => select(e.target.value)}
            >
              <option value="all">All projects</option>
              <option value="local">{project.name}</option>
            </select>
            <button onClick={() => ctx.panel('history')}>Open full history</button>
            <button onClick={() => ctx.panel('background')}>Background work</button>
          </div>
          {!!since && end > since && (recent.length > 0 || away) && (
            <section className="summary">
              <h3>While you were away</h3>
              <p>
                {formatTime(since)} – {end === Infinity ? 'Now' : formatTime(end)}
              </p>
              <p>
                {recent.length} updated · {count('completed')} completed · {count('ready_to_test')}{' '}
                ready to test · {count('blocked')} blocked
              </p>
              <button onClick={() => filter(!away)}>
                {away ? 'Show all activity' : 'Inspect this period'}
              </button>
            </section>
          )}

          <div className="sw-history">
            {visible.slice(0, limit).map(({ run: r }) => (
              <div className="sw-entry" key={r.id}>
                <button className="sw-summary" onClick={() => view(r)}>
                  <span>
                    {state.projects.find((p) => p.id === r.project)?.name} ·{' '}
                    {state.chats.find((c) => c.id === r.chat)?.title ?? 'Session'} ·{' '}
                    {formatTime(r.at)}
                  </span>
                  <b>{r.objective}</b>
                  <span>
                    {phase(r.status)} ·{' '}
                    {elapsed((running(r.status) ? Date.now() : (r.updated ?? r.at)) - r.at)} ·{' '}
                    {r.reason}
                  </span>
                </button>
                {!running(r.status) && <button onClick={() => view(r, true)}>Replay</button>}
              </div>
            ))}
            {!visible.length && <p>No matching objectives.</p>}
            {visible.length > limit && <button onClick={() => more(limit + 40)}>Show more</button>}
          </div>
          <Events
            state={state}
            query={query}
            project={scope === 'local' ? project.id : ''}
            since={away ? since : 0}
            end={away ? end : Infinity}
          />
        </>
      ) : (
        <>
          {current ? (
            <>
              <select
                className="sw-choose"
                aria-label="Select run"
                value={current.id}
                onChange={(e) => {
                  pick(e.target.value)
                  target({})
                  play(false)
                }}
              >
                {runs.map((r) => (
                  <option key={r.id} value={r.id}>
                    {describe(r)}
                  </option>
                ))}
              </select>
              {tab === 'Live' ? (
                <Explorer
                  key={current.id}
                  ctx={ctx}
                  run={current}
                  initial={focus.task}
                  initialAttempt={focus.attempt}
                  autoPlay={auto}
                  pin={(worker) => {
                    pick(current.id)
                    if (worker !== undefined) target({ task: worker || undefined })
                  }}
                  diagnostics={(task, attempt) => {
                    target({ task, attempt })
                    pick(current.id)
                    play(false)
                    open('Diagnostics')
                  }}
                />
              ) : archived ? (
                <Roadmap ctx={ctx} run={current} history />
              ) : (
                <div key={current.id}>
                  <Diagnostics
                    ctx={ctx}
                    run={current}
                    initial={focus}
                    key={JSON.stringify(focus)}
                  />
                  <details>
                    <summary>Technical details</summary>
                    <RunDetail ctx={ctx} run={current} focused />
                  </details>
                </div>
              )}
            </>
          ) : (
            <p>{id ? 'This run is unavailable. Select Follow active run or open History.' : 'No runs yet. Send a message to see activity here.'}</p>
          )}
          {tab === 'Diagnostics' && (
            <Events
              state={state}
              query=""
              project={current?.project ?? project.id}
              since={0}
              end={Infinity}
            />
          )}
        </>
      )}
    </div>
  )
}
function Events({
  state,
  query,
  project,
  since,
  end,
}: {
  state: State
  query: string
  project: string
  since: number
  end: number
}) {
  const [limit, more] = useState(50)
  const events = state.activity
    .filter(
      (row) =>
        !row.run &&
        (!project || row.project === project) &&
        row.at >= since &&
        row.at <= end &&
        sanitized(row.label + ' ' + row.text)
          .toLowerCase()
          .includes(query.trim().toLowerCase()),
    )
    .reverse()
  return events.length ? (
    <details>
      <summary>Workspace events · {events.length}</summary>
      {events.slice(0, limit).map((a) => (
        <details key={a.id}>
          <summary>
            {formatTime(a.at)} · {a.label}
          </summary>
          <p>{state.projects.find((p) => p.id === a.project)?.name}</p>
          <pre>{sanitized(a.text)}</pre>
        </details>
      ))}
      {events.length > limit && <button onClick={() => more(limit + 50)}>Older events</button>}
    </details>
  ) : null
}
function RunDetail({ ctx, run, focused = false }: { ctx: Context; run: Run; focused?: boolean }) {
  const { state } = ctx
  const cache = 'details.' + run.id
  const chat = state.chats.find((c) => c.id === run.chat)
  const hasMessage = state.messages.some((m) => m.run === run.id && m.role === 'assistant')
  return (
    <details
      open={focused || remember(cache, false)}
      onToggle={(e) => keep(cache, e.currentTarget.open)}
    >
      <summary>
        <span>{run.objective.slice(0, 100)}</span>
        <small>{run.status.replaceAll('_', ' ')}</small>
      </summary>
      <p>
        {formatTime(run.updated ?? run.at)} ·{' '}
        {run.origin === 'proactive'
          ? 'Proactive'
          : run.origin === 'writer'
            ? 'Writer request'
            : 'Assigned'}{' '}
        · Revision {run.revision}
      </p>
      {run.objective.length > 100 && <pre>{run.objective}</pre>}
      <p>{run.reason}</p>
      {run.routingReason && (
        <p className="muted">
          {run.mode === 'swarm' ? String(run.count) + ' workers' : 'Solo'} · {run.routingReason}
        </p>
      )}
      <div className="actions">
        {chat && <button onClick={() => ctx.follow(run.id, 'continue')}>Continue in chat</button>}
        {chat && <button onClick={() => ctx.follow(run.id, 'ask')}>Ask about this</button>}
        {run.commit && hasMessage && (
          <button onClick={() => ctx.follow(run.id, 'revert')}>Review revert…</button>
        )}
        {run.commit && (
          <button onClick={() => ctx.follow(run.id, 'review')}>Inspect changes</button>
        )}
      </div>
      {run.commit && <code>{run.commit}</code>}
      {state.effects
        .filter((e) => e.run === run.id && e.kind === 'push')
        .map((e) => (
          <p key={e.id}>
            Git push · {String(e.reason ?? e.status)}
            {e.status === 'hold' && typeof e.checkAt === 'number'
              ? ' · Recheck ' + formatTime(e.checkAt)
              : ''}
          </p>
        ))}
      {state.messages
        .filter((m) => m.run === run.id && m.role === 'assistant')
        .map((m) => (
          <details key={m.id}>
            <summary>Result · {formatTime(m.at)}</summary>
            <pre>{m.text}</pre>
          </details>
        ))}
      <Controls ctx={ctx} run={run} />
      {state.tasks.some(
        (t) =>
          t.run === run.id && t.usageWait && ['queued', 'paused', 'interrupted'].includes(t.status),
      ) && (
        <section aria-label="Waiting for usage">
          <strong>Waiting for usage</strong>
          {state.tasks
            .filter(
              (t) =>
                t.run === run.id &&
                t.usageWait &&
                ['queued', 'paused', 'interrupted'].includes(t.status),
            )
            .map((t) => (
              <p key={t.id}>
                {title(t)} · {t.reason} ·{' '}
                {t.status !== 'queued'
                  ? 'Manual resume required'
                  : t.usageWait?.manual
                    ? 'Resume requested'
                    : t.usageWait?.automatic
                      ? 'Auto-resume on'
                      : 'Auto-resume off'}
                {t.usageWait?.lane && ' · ' + t.usageWait.lane}
                {t.usageWait?.lastProbe && ' · Last checked ' + formatTime(t.usageWait.lastProbe)}
                {t.usageWait?.resetAt && t.usageWait.resetAt > Date.now()
                  ? ' · Reported reset ' + formatTime(t.usageWait.resetAt)
                  : ''}
              </p>
            ))}
        </section>
      )}
      {state.tasks
        .filter((t) => t.run === run.id)
        .map((task) => (
          <details key={task.id}>
            <summary>
              {title(task)} · {phase(task.status)} <small>{task.role}</small>
            </summary>
            {task.role === 'advisor' && <p>{String(task.objective ?? '')}</p>}
            {task.paths?.map((path) => (
              <code key={path}>{path}</code>
            ))}
            <Controls run={run} task={task.id} ctx={ctx} status={task.status} />
            <p>
              {task.reason}
              {task.capacityAt && task.capacityAt > Date.now()
                ? ' · Recheck ' + formatTime(task.capacityAt)
                : ''}
            </p>
            <WorkerMode task={task} ctx={ctx} />
            {task.chat === ctx.scope.chat && <PreferencesPanel ctx={ctx} task={task} />}
            {task.chat === ctx.scope.chat &&
              run.branch === ctx.scope.branch &&
              task.status !== 'cancelled' &&
              !(task.role === 'planner' && task.status === 'completed') &&
              ['assistant', 'researcher', 'planner', 'implementer'].includes(task.role) &&
              ['queued', 'working', 'redirecting'].includes(run.status) && (
                <button onClick={() => ctx.direct(task.id)}>Message worker</button>
              )}
            {state.inbox
              .filter((v) => v.task === task.id)
              .map((v) => (
                <p key={v.id}>
                  {v.from === 'user' ? 'Correction' : 'Handoff'} · {String(v.status)} ·{' '}
                  {String(v.text)}
                </p>
              ))}
            {state.attempts
              .filter((a) => a.task === task.id)
              .map((a) => (
                <details key={a.id}>
                  <summary>
                    {formatTime(a.at)} · {a.status}
                  </summary>
                  {a.providerLane ? (
                    <>
                      <ProviderEvidence attempt={a} />
                      <p>
                        PID {a.pid ?? 'unknown'}
                        {a.runtimeSandbox && ' · ' + a.runtimeSandbox}
                      </p>
                      {a.runtimeTurn && <p>Verified turn · {a.runtimeTurn}</p>}
                    </>
                  ) : (
                    <p>
                      {a.model} ·{' '}
                      {a.resolvedMode === 'persistent'
                        ? 'Persistent'
                        : a.effort === 'ultra'
                          ? 'Ultra'
                          : 'Standard' + (a.effort ? ' · ' + a.effort : '')}{' '}
                      · PID {a.pid ?? 'unknown'}
                    </p>
                  )}
                  {!a.providerLane && a.runtimeSelector && (
                    <>
                      <p>
                        Runtime confirmed {a.runtimeModel} · {a.runtimeSelector}
                        {a.runtimeSandbox ? ' · ' + a.runtimeSandbox : ''}
                      </p>
                      {a.runtimeTurn && <p>Verified turn · {a.runtimeTurn}</p>}
                    </>
                  )}
                  <p>
                    Thread {a.thread ?? 'pending'} ·{' '}
                    {a.usage?.total_tokens?.toLocaleString() ?? 'Unknown'} tokens
                  </p>
                  <p>{sanitized(a.reason)}</p>
                  {a.exitCode != null && <p>Exit code {a.exitCode}</p>}
                  {a.usage && <pre>{JSON.stringify(a.usage, null, 2)}</pre>}
                  <pre>{sanitized(a.text)}</pre>
                </details>
              ))}
          </details>
        ))}
    </details>
  )
}
