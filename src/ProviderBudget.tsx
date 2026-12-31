import { invoke } from '@tauri-apps/api/core'
import { useState } from 'react'

type Period = {
  capMicros: number
  recordedMicros: number
  heldMicros: number
  remainingMicros: number
  overMicros: number
}
type Hold = {
  job: string
  project: string
  role: string
  lane: string
  worker: string | null
  started: number
  closed: number | null
  reservedMicros: number
  status: string
  revision: number
}
type Report = {
  at: number
  openMicros: number
  unresolvedMicros: number
  day: Period
  month: Period
  task: Period | null
  holds: Hold[]
  older: number | null
}

function holdState(item: Hold) {
  if (item.closed === null) return 'Open reservation'
  if (item.status === 'network') return 'Delivery uncertain · cost unconfirmed'
  if (item.status === 'success') return 'Completed · cost unconfirmed'
  return `Closed (${item.status}) · cost unconfirmed`
}

export function ProviderBudget({
  revision,
  recent,
  usd,
  route,
}: {
  revision: number
  recent: { job: string; project: string }[]
  usd: (value: number) => string
  route: (id: string) => string
}) {
  const [job, select] = useState('')
  const [older, page] = useState(false)
  const [project, remember] = useState('')
  const [view, show] = useState<Report>()
  const [busy, wait] = useState(false)
  const [error, report] = useState('')
  const jobs = new Map(recent.filter((row) => row.job).map((row) => [row.job, row.project]))
  if (job && !jobs.has(job)) jobs.set(job, project)
  async function check(task = job, before?: number) {
    if (busy) return
    wait(true)
    show(undefined)
    report('')
    try {
      const result = await invoke<Report>('providers', {
        request: {
          op: 'budget',
          expected: revision,
          ...(task ? { job: task } : {}),
          ...(before ? { before } : {}),
        },
      })
      page(!!before)
      show(result)
    } catch (e) {
      report(e instanceof Error ? e.message : String(e))
    } finally {
      wait(false)
    }
  }
  function period(label: string, item: Period) {
    return (
      <section className="pr-evidence" aria-label={label}>
        <strong>{label}</strong>
        <span>
          ${usd(item.remainingMicros)} left of ${usd(item.capMicros)}
        </span>
        <small>
          ${usd(item.recordedMicros)} recorded · ${usd(item.heldMicros)} held
        </small>
        {item.overMicros > 0 && (
          <small className="pr-warn">${usd(item.overMicros)} above the saved limit</small>
        )}
      </section>
    )
  }
  return (
    <div className="pr-box">
      <div className="pr-row">
        {jobs.size > 0 && (
          <select
            className="pr-fill"
            aria-label="Include recent task in budget check"
            disabled={busy}
            value={job}
            onChange={(e) => {
              remember(jobs.get(e.target.value) || '')
              select(e.target.value)
              show(undefined)
              report('')
            }}
          >
            <option value="">All workers</option>
            {[...jobs].map(([id, project]) => (
              <option key={id} value={id}>
                Include task {id} · {project}
              </option>
            ))}
          </select>
        )}
        <button type="button" disabled={busy} onClick={() => check()}>
          {busy ? 'Checking ledger…' : view ? 'Refresh shared budget' : 'Check shared budget'}
        </button>
      </div>
      <small>
        Uses saved limits and the full local routing ledger. Provider balances and permission to
        spend are checked separately.
      </small>
      {error && (
        <small role="alert" className="pr-warn">
          {error}
        </small>
      )}
      {view && (
        <div className="pr-evidence" aria-live="polite">
          <small>
            All projects · {new Date(view.at).toUTCString()} · Saved revision {revision}
          </small>
          <div className="pr-grid">
            {period('Today UTC', view.day)}
            {period('This month UTC', view.month)}
          </div>
          {view.task && period('Selected task · all workers', view.task)}
          <small>
            Shared holds include ${usd(view.openMicros)} in open reservations and $
            {usd(view.unresolvedMicros)} awaiting cost confirmation. Holds carry across UTC
            boundaries and restarts.
          </small>
          {!!view.holds?.length && (
            <section className="pr-evidence" aria-label="Held reservations">
              <strong>{job ? 'Holds for selected task' : 'Holds across all tasks'}</strong>
              <small>Amounts are reserved limits. Only a confirmed cost can settle a hold.</small>
              {view.holds.map((item, i) => (
                <div className="pr-box" key={i}>
                  <div className="pr-row">
                    <strong>${usd(item.reservedMicros)} held</strong>
                    <span>{holdState(item)}</span>
                    {!job && (
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => {
                          remember(item.project)
                          select(item.job)
                          void check(item.job)
                        }}
                      >
                        Check task {item.job}
                      </button>
                    )}
                  </div>
                  <small>
                    {item.project} · Task {item.job} · {item.role}
                    {item.worker && ` · Worker ${item.worker}`}
                  </small>
                  <small>Route · {route(item.lane)} · Revision {item.revision}</small>
                  <small>
                    Reserved {new Date(item.started).toUTCString()}
                    {item.closed !== null && ` · Closed ${new Date(item.closed).toUTCString()}`}
                  </small>
                </div>
              ))}
            </section>
          )}
          {older && !view.holds?.length && <small>No older reservations remain.</small>}
          <div className="pr-row">
            {older && (
              <button type="button" disabled={busy} onClick={() => check()}>
                Newest holds
              </button>
            )}
            {!!view.older && (
              <button type="button" disabled={busy} onClick={() => check(job, view.older!)}>
                Older holds
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  )
}
