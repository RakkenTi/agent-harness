import { useState, useMemo, useEffect } from 'react'
import type { Context } from './App'
import { formatTime, running, type Attempt, type Run, type Settings, type UsagePlan } from './model'
import { displayCredits, summarize, estimate, uniqueAttempts } from './usage'
import { title } from './swarm'
import './inspection.css'

const day = 86400000
const tokens = (n: number) => n.toLocaleString()
const globalSettings = (ctx: Context) => ctx.state.settings.find((s) => s.id === 'global')
const cap = (p?: UsagePlan, proactive = false) =>
  (p?.mode !== 'unrestricted' && p?.[proactive ? 'proactive' : 'assigned']?.dailyTokens) || 0

export function recentWork(attempts: Attempt[], now: number) {
  // Match the scheduler's rolling assigned lane. Unattended proactive work has its own lane.
  return uniqueAttempts(attempts).filter((a) => !a.proactive && (a.ended ?? a.at) > now - day)
}
function groups(attempts: Attempt[], key: 'task' | 'run') {
  const groups = new Map<string, Attempt[]>()
  for (const attempt of attempts) {
    const list = groups.get(attempt[key]) ?? []
    list.push(attempt)
    groups.set(attempt[key], list)
  }
  return [...groups]
}
function meter(rows: Attempt[], worker: boolean, settings?: Settings) {
  const limit = settings?.[worker ? 'workerTokens' : 'runTokens']
  const total = summarize(rows).total
  let fresh = 0
  for (const a of rows) {
    const {
      total_tokens: t = 0,
      output_tokens: o = 0,
      input_tokens: i = t - o,
      cached_input_tokens: c = 0,
    } = a.usage ?? {}
    fresh += t - (c >= 0 && c <= Math.min(i, t - o) ? c : 0)
  }
  if (typeof limit === 'number')
    return {
      ratio: limit > 0 ? total / limit : 0,
      text: tokens(total) + ' of ' + tokens(limit) + ' total tokens',
      auto: false,
    }
  const threshold = worker ? 300000 : 900000
  return fresh >= total / 4
    ? { ratio: fresh / threshold, text: tokens(fresh) + ' uncached tokens', auto: true }
    : {
        ratio: total / (4 * threshold),
        text: tokens(total) + ' total tokens including cache',
        auto: true,
      }
}
export function usagePressure(attempts: Attempt[], settings?: Settings) {
  const list = uniqueAttempts(attempts)
  return [
    { task: '', ...meter(list, false, settings) },
    ...groups(list, 'task').map(([task, rows]) => ({ task, ...meter(rows, true, settings) })),
  ]
    .filter((x) => x.ratio >= (x.auto ? 1 : 0.8))
    .sort((a, b) => b.ratio - a.ratio)[0]
}

function bound(value: unknown) {
  return typeof value === 'number' ? (value > 0 ? tokens(value) : 'Off') : 'Auto'
}
export function BudgetNotice({ ctx, run, draft }: { ctx: Context; run?: Run; draft: boolean }) {
  const [seen, hide] = useState('')
  const settings = globalSettings(ctx)
  const { attempts, runs, tasks } = ctx.state
  const proactive = run?.origin === 'proactive'
  const unattended = run?.background || proactive
  const local = cap(ctx.project?.usagePlan, proactive)
  const global = cap(settings?.usagePlan, proactive)
  const now = Date.now()
  const daily = useMemo(() => {
    if (!local && !global) return
    const assigned = proactive
      ? uniqueAttempts(attempts).filter((a) => a.proactive && (a.ended ?? a.at) > now - day)
      : recentWork(attempts, now)
    const balances = [
      { name: 'All projects', limit: global, used: summarize(assigned).total },
      {
        name: ctx.project.name,
        limit: local,
        used: summarize(assigned.filter((a) => a.project === ctx.project.id)).total,
      },
    ]
      .filter((x) => x.limit > 0)
      .map((x) => ({ ...x, remaining: Math.max(0, x.limit - x.used) }))
    return balances.sort((a, b) => a.remaining - b.remaining)[0]
  }, [local, global, proactive, attempts, ctx.project.id, ctx.project.name, Math.floor(now / 60000)])
  const alert = useMemo(() => {
    if (!run || !running(run.status)) return
    const rows = attempts.filter(
      (a) => a.run === run.id && a.project === run.project && a.chat === run.chat,
    )
    const pressure = run.mode === 'swarm' || run.editing || run.side || unattended
      ? usagePressure(rows, settings)
      : undefined
    if (daily && daily.used >= daily.limit * 0.8 && (!pressure || pressure.auto)) {
      return {
        auto: false,
        task: '',
        ratio: daily.used / daily.limit,
        label: daily.name + (proactive ? ' · Proactive work' : ' · Assigned work'),
        text: tokens(daily.remaining) + ' tokens remaining in 24h allowance',
        usage: summarize(rows),
        key: [run.id, daily.name, daily.limit, Math.floor(daily.used / daily.limit)].join('/'),
      }
    }
    if (!pressure) return
    const worker = tasks.find((t) => t.run === run.id && t.id === pressure.task)
    const label = worker ? title(worker) : 'Run'
    return {
      ...pressure,
      label,
      usage: summarize(rows),
      key: [run.id, pressure.task, pressure.auto, Math.floor(pressure.ratio)].join('/'),
    }
  }, [attempts, tasks, run, settings, daily, proactive, unattended])
  if (run && alert && alert.key !== seen)
    return (
      <section className="budget-notice">
        <strong role="status">
          {alert.auto && !unattended ? 'High usage' : alert.ratio >= 1 ? 'Cap reached' : 'Approaching cap'} ·{' '}
          {alert.label} · {alert.text}
        </strong>
        <small>
          {estimate(alert.usage)} for this run.{' '}
          {alert.auto && !unattended
            ? 'Auto only warns. Work continues.'
            : 'Stops are checked as usage arrives.'}
        </small>
        <div className="actions">
          <button onClick={() => ctx.follow(run.id, 'usage', { task: alert.task || undefined })}>
            Inspect usage
          </button>
          {!['pausing', 'stopping'].includes(run.status) && (
            <button
              onClick={() =>
                void ctx
                  .act(
                    { kind: 'control', run: run.id, command: 'pause' },
                    {
                      project: run.project,
                      chat: run.chat,
                      branch: run.branch,
                      expected: ctx.scope.expected,
                    },
                  )
                  .catch(() => {})
              }
            >
              Pause run
            </button>
          )}
          <button onClick={() => hide(alert.key)}>
            {alert.auto && !unattended ? 'Keep working' : 'Dismiss'}
          </button>
        </div>
      </section>
    )
  if (!draft) return null
  const active = runs.filter((r) => r.project === ctx.project.id && running(r.status)).length
  return (
    <button className="budget-link" onClick={() => ctx.panel('usage')}>
      Usage limits · Worker {bound(settings?.workerTokens)} · Run {bound(settings?.runTokens)}
      {settings?.workerTokens == null || settings?.runTokens == null
        ? unattended ? ' · Auto limits apply' : ' · Auto only warns'
        : ''}
      {daily
        ? ' · ' + tokens(daily.remaining) + ' daily tokens left by report'
        : ' · No daily token cap'}
      {active > 0 ? ' · ' + active + ' active or queued' : ''}
    </button>
  )
}

function Allowance({ name, limit, rows }: { name: string; limit: number; rows: Attempt[] }) {
  const stats = summarize(rows)
  return (
    <div className="allowance">
      <strong>
        {name} · {tokens(stats.total)} reported tokens
      </strong>
      {limit > 0 ? (
        <>
          <progress
            aria-label={name + ' daily tokens'}
            max={limit}
            value={Math.min(limit, stats.total)}
          />
          <small className={stats.total >= limit * 0.8 ? 'warning' : ''}>
            {tokens(Math.max(0, limit - stats.total))} remaining of {tokens(limit)} ·{' '}
            {estimate(stats)}
          </small>
        </>
      ) : (
        <small>No daily token cap · {estimate(stats)}</small>
      )}
      {!!stats.missing && (
        <small>
          {stats.missing} attempts lack reliable estimates.{' '}
          {stats.measured > 0 && 'Known portion ≈ ' + displayCredits(stats.measured) + ' credits.'}
        </small>
      )}
    </div>
  )
}
export function BatchUsage({ ctx }: { ctx: Context }) {
  const { project, state } = ctx
  const [now, tick] = useState(Date.now)
  const [limit, more] = useState(10)
  useEffect(() => {
    const timer = setInterval(() => tick(Date.now()), 60000)
    return () => clearInterval(timer)
  }, [])
  const assigned = useMemo(() => recentWork(state.attempts, now), [state.attempts, now])
  const local = assigned.filter((a) => a.project === project.id)
  const runs = state.runs.filter((r) => r.project === project.id && r.origin !== 'proactive')
  const active = runs.filter((r) => running(r.status))
  const byRun = new Map(runs.map((r) => [r.id, r]))
  const sides = new Set(state.chats.filter((c) => c.side).map((c) => c.id))
  const titles = new Map(
    state.chats
      .filter((c) => c.project === project.id && !c.side && !c.archived)
      .map((c) => [c.id, c.title]),
  )
  function describe(r: Run) {
    if (sides.has(r.chat)) return 'Side chat'
    const accessible = !project.denied?.includes('read') && !settings?.denied?.includes('read')
    const chat = accessible ? titles.get(r.chat)?.slice(0, 64) : ''
    return (chat ? chat + ' · ' : '') + 'Turn ' + r.turn
  }
  const list = groups(local, 'run')
    .map(([id, rows]) => ({ id, run: byRun.get(id), summary: summarize(rows) }))
    .sort((a, b) => b.summary.total - a.summary.total)
  const settings = globalSettings(ctx)
  return (
    <section className="stack batch-usage">
      <h3>Assigned work · Last 24 hours</h3>
      <Allowance name={project.name} limit={cap(project.usagePlan)} rows={local} />
      <Allowance name="All projects" limit={cap(settings?.usagePlan)} rows={assigned} />
      <small>
        Includes cache, retries, cancelled work and side chats. Both limits apply. Late reports can
        exceed a cap. Proactive work has a separate allowance.
      </small>
      <small>
        Swarm and edit limits · Worker {bound(settings?.workerTokens)} · Run{' '}
        {bound(settings?.runTokens)}. Auto only warns in chat. Numeric caps count all reported
        tokens including retries. Read-only solo chat uses daily limits. Unattended work also
        enforces Auto limits on single workers.
      </small>
      <div className="actions">
        <button onClick={() => ctx.panel('background')}>Daily limits and provider windows</button>
        <button onClick={() => ctx.panel('settings')}>Worker and run limits</button>
      </div>
      <details open={active.length > 1 || undefined}>
        <summary>
          Project queue · {active.length} active or queued · {list.length} runs with recent attempts
        </summary>
        {active.map((r) => (
          <div className="usage-row" key={r.id}>
            <strong>
              {describe(r)} · {r.status} · {formatTime(r.at)}
            </strong>
            <button onClick={() => ctx.follow(r.id, 'activity')}>
              {sides.has(r.chat) ? 'Open side chat' : 'Inspect or pause in Activity'}
            </button>
          </div>
        ))}
        {list.slice(0, limit).map(({ run: r, id, summary }) => (
          <div key={id} className="usage-row">
            <strong>
              {r ? describe(r) + ' · ' + formatTime(r.at) + ' · ' + r.status : 'Previous run'}
            </strong>
            <small>
              {tokens(summary.total)} tokens · {estimate(summary)}
            </small>
            {r && (
              <button onClick={() => ctx.follow(id, 'usage')}>
                {sides.has(r.chat) ? 'Inspect side chat' : 'Inspect full run'}
              </button>
            )}
          </div>
        ))}
        {list.length > limit && <button onClick={() => more(limit + 20)}>Show more runs</button>}
      </details>
    </section>
  )
}
