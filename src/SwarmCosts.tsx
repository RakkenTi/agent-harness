import { memo, useMemo, useState } from 'react'
import type { Context } from './App'
import { usagePressure } from './Budget'
import { formatTime, running, type Attempt, type Run, type Task } from './model'
import { elapsed, title } from './swarm'
import { displayCredits, estimate, standard, summarize, uniqueAttempts } from './usage'
import { tokenReport } from './UsageBreakdown'

type Summary = ReturnType<typeof summarize>

export function swarmAccounting(list: Attempt[], run: Run) {
  // Old receipts may omit scope fields. Reject explicit mismatches before deduplication.
  const attempts = uniqueAttempts(
    list.filter(
      (a) =>
        a.run === run.id &&
        (a.project == null || a.project === run.project) &&
        (a.chat == null || a.chat === run.chat) &&
        (a.branch == null || a.branch === run.branch),
    ),
  ).sort((a, b) => a.at - b.at)
  const byTask = new Map<string, Attempt[]>()
  for (const a of attempts) {
    const rows = byTask.get(a.task) ?? []
    rows.push(a)
    byTask.set(a.task, rows)
  }
  const labels = new Map<string, string>()
  function cost(members: Task[]) {
    const key = JSON.stringify(members.map((t) => t.id))
    const label = labels.get(key)
    if (label !== undefined) return label
    const rows = members.flatMap((t) => byTask.get(t.id) ?? [])
    const result = rows.length ? creditLabel(summarize(rows)) : ''
    labels.set(key, result)
    return result
  }
  return { attempts, byTask, cost, summary: summarize(attempts) }
}

export function creditLabel(s: Summary) {
  if (!s.modelSteps) return 'Local only'
  if (s.missing && s.missing < s.modelSteps)
    return 'Partial · ≈ ' + displayCredits(s.measured) + ' credits'
  return estimate(s)
}

export function attemptCost(a: Attempt) {
  const summary = summarize([a])
  return summary.modelSteps ? tokenReport(summary) + ' · ' + creditLabel(summary) : 'Local only'
}

const CostDetails = memo(function CostDetails({
  rows,
  summary,
}: {
  rows: Attempt[]
  summary: Summary
}) {
  // Tool groups count completed calls. Missing start events contribute zero ms.
  // Wall time can overlap across tools, and cannot separate model and render time.
  const tools = rows.flatMap((a) => Object.entries(a.tools?.groups ?? {}))
  const render = rows.reduce((ms, a) => ms + (a.tools?.timing?.reportedMs ?? 0), 0)
  const waits = rows.reduce((ms, a) => ms + (a.tools?.timing?.waitMs ?? 0), 0)
  const time = tools.reduce((n, [, v]) => n + Math.max(0, v[3] || 0), 0)
  const blender = tools.reduce(
    (n, [tool, v]) => n + (tool === 'blender' ? Math.max(0, v[3] || 0) : 0),
    0,
  )
  const duration = (ms: number) => (ms < 1000 ? ms + ' ms' : elapsed(ms))
  return (
    <details className="sw-cost-detail">
      <summary>Cost and timing</summary>
      <div className="sw-note">
        <p>
          Standard Astra credit equivalents only. Actual charges and remaining allowance depend on the
          provider.
        </p>
        {summary.credits != null && (
          <dl aria-label="Estimated credits by token type">
            <dt>Fresh input</dt>
            <dd>≈ {displayCredits((summary.fresh * standard.input) / 1e6)}</dd>
            <dt>Cached input</dt>
            <dd>≈ {displayCredits((summary.cached * standard.cached) / 1e6)}</dd>
            <dt>Output</dt>
            <dd>≈ {displayCredits((summary.output * standard.output) / 1e6)}</dd>
          </dl>
        )}
        {summary.missing > 0 && (
          <p>
            Estimate unavailable for {summary.missing} of {summary.modelSteps} model attempts. Only
            known estimates are included.
          </p>
        )}
        {summary.partial > 0 && <p>Some token reports are partial.</p>}
        {rows.length > 1 && <p>Includes retries and stopped attempts with recorded usage.</p>}
        {time > 0 && (
          <p>
            Recorded tool time · {duration(time)}
            {blender > 0 && ' including ' + duration(blender) + ' for Blender commands'}. Timings can
            overlap or be incomplete.
          </p>
        )}
        <p>
          Active model time · unreported
          <br />
          {render > 0
            ? 'Blender reported frame time · ' + duration(render) + ' including saves, partial coverage'
            : 'Local render time · unreported'}
        </p>
        {waits > 0 && <p>Explicit waits within command time · {duration(waits)} across workers</p>}
        <small>
          Elapsed time includes waits and local tools.
          {blender > 0 && ' A Blender command can include work other than rendering.'}
        </small>
      </div>
    </details>
  )
})

function canPause(status: string) {
  return running(status) && !['pausing', 'stopping'].includes(status)
}

export function SwarmUsage({
  ctx,
  run,
  task,
  rows,
}: {
  ctx: Context
  run: Run
  task?: Task
  rows: Attempt[]
}) {
  const [seen, dismiss] = useState('')
  const [pending, setPending] = useState(false)
  const settings = ctx.state.settings.find((s) => s.id === 'global')
  const summary = useMemo(() => summarize(rows), [rows])
  const workerView = !!task
  const pressure = useMemo(
    () => usagePressure(rows, workerView && settings ? { ...settings, runTokens: 0 } : settings),
    [rows, workerView, settings?.runTokens, settings?.workerTokens],
  )
  if (!rows.length) return null
  if (!summary.modelSteps) return <small>Local only</small>
  const worker = task ?? ctx.state.tasks.find((t) => t.run === run.id && t.id === pressure?.task)
  const alert = pressure && (!pressure.auto || !run.background) ? pressure : undefined
  const key = alert && [run.id, alert.task, alert.auto, Math.floor(alert.ratio)].join('/')
  const show = alert && key && seen !== key
  const pause = canPause(run.status) && (alert?.task ? !!worker && canPause(worker.status) : true)
  const inspect = (target?: string) => ctx.follow(run.id, 'usage', { task: target })
  const { cached, output, total } = summary
  const uncached =
    cached > 0 &&
    summary.credits == null &&
    rows.every(({ usage }) => {
      if (!usage) return true
      const { cached_input_tokens: c, total_tokens: t, output_tokens: o = 0, input_tokens: i } = usage
      return (
        c != null &&
        t != null &&
        Number.isSafeInteger(c) &&
        Number.isSafeInteger(t) &&
        Number.isSafeInteger(o) &&
        o >= 0 &&
        c >= 0 &&
        c <= t - o &&
        (i == null || i === t - o)
      )
    })
  return (
    <>
      <div className="sw-meta">
        <span>
          {tokenReport(summary)} · {task ? 'worker' : 'run'}
        </span>
        {!!cached && <span>{cached.toLocaleString()} cached</span>}
        {uncached && (
          <span title="Total minus cached input, including output">
            {(total - cached).toLocaleString()} uncached
          </span>
        )}
        {summary.credits != null && <span>{summary.fresh.toLocaleString()} fresh input</span>}
        {!!output && <span>{output.toLocaleString()} output</span>}
        <span>{creditLabel(summary)}</span>
        {summary.last > 0 && <small>Last report · {formatTime(summary.last)}</small>}
      </div>
      <CostDetails rows={rows} summary={summary} />
      {show ? (
        <details className="sw-cost-alert" open key={key}>
          <summary className="warning">
            {alert.auto ? 'High usage' : alert.ratio >= 1 ? 'Cap reached' : 'Approaching cap'} ·{' '}
            {worker ? title(worker) : 'Run'}
          </summary>
          <p>
            {alert.text}.{' '}
            {alert.auto
              ? 'Auto warns for high uncached usage or heavy cache traffic. It does not stop chat work.'
              : 'Cached input counts toward this cap. Stops are checked as reports arrive.'}
          </p>
          <div className="sw-actions">
            <button onClick={() => inspect(alert.task || undefined)}>Inspect usage</button>
            {pause && (
              <button
                disabled={pending}
                onClick={() => {
                  setPending(true)
                  void ctx
                    .act(
                      { kind: 'control', run: run.id, task: alert.task || undefined, command: 'pause' },
                      {
                        project: run.project,
                        chat: run.chat,
                        branch: run.branch,
                        expected: ctx.state.chats.find((c) => c.id === run.chat)?.revision ?? 0,
                      },
                    )
                    .catch(() => {})
                    .finally(() => setPending(false))
                }}
              >
                {alert.task ? 'Pause worker' : 'Pause run'}
              </button>
            )}
            <button disabled={pending} onClick={() => dismiss(key)}>
              {pause && alert.auto ? 'Keep working' : 'Dismiss'}
            </button>
          </div>
        </details>
      ) : (
        <button onClick={() => inspect(task?.id)}>Inspect usage</button>
      )}
    </>
  )
}
