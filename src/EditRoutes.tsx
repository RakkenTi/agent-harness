import { useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { Context } from './App'
import { type Attempt, type Run, type Task, errorText } from './model'
import { type Preview, previewName, readProviderSettings, sources, usd } from './Providers'
import { routeLabel } from './providerEvidence'
import { title } from './swarm'

type Props = {
  ctx: Context
  run: Run
  tasks: Task[]
  attempts: Map<string, Attempt[]>
  select: (key: string) => void
}
type Row = { task: string; revision: number; stamp?: string; data?: Preview; hold?: string }
type Snapshot = Awaited<ReturnType<typeof readProviderSettings>>
type Review = { settings: Snapshot; rows: Map<string, Row> }
const waiting = (t: Task) => t.routeReview && t.status === 'paused'
const inactive = (t: Task) =>
  ['implementer', 'critic'].includes(t.role) &&
  ['queued', 'paused', 'blocked', 'cancelled', 'interrupted'].includes(t.status) &&
  !t.retryCollection && !t.apiCheckpoint && !t.committing

function Order({ data, settings }: { data: Preview; settings: Snapshot }) {
  const team = settings.policy.teams?.find(t => t.id === data.team)
  return (
    <>
      {data.enabled && <small>{[team?.name, sources[data.source]].filter(Boolean).join(' · ')}</small>}
      {data.order.length === 0 && <p>Provider work paused by this order.</p>}
      <ol>
        {data.order.map(id => {
          const lane = settings.lanes.find(l => l.id === id)
          const check = data.checks.find(c => c.lane === id)
          return (
            <li key={id}>
              {lane ? previewName(lane, data) : id}
              {check && <small>{check.status} · {check.reason}</small>}
              {check?.localReservationMicros != null &&
                <small>Reservation limit ${usd(check.localReservationMicros)} · billing unconfirmed</small>}
            </li>
          )
        })}
      </ol>
      {!data.enabled && <small>{data.reason}</small>}
    </>
  )
}

export function EditRoutes(props: Props) {
  const { ctx, run, tasks } = props
  if (run.background || run.side || run.options?.hub || run.reverse || run.writerChange || run.commit) return null
  const chat = ctx.state.chats.find(c => c.id === run.chat && c.project === run.project && c.branch === run.branch)
  const project = ctx.state.projects.find(p => p.id === run.project)
  if (!chat || chat.archived || !project?.trusted || run.permission !== project.permission) return null
  if (!tasks.some(inactive)) return run.options?.reviewRoutes && tasks.some(t => t.role === 'planner' && t.status !== 'completed')
    ? <p>Worker assignments and routes pending planning.</p> : null
  // A late response for an old assignment stays on its unmounted review.
  const key = JSON.stringify([run.id, run.revision, run.permission, chat.revision, run.options?.provider,
    tasks.map(t => [t.id, t.revision, t.worker, t.status, t.provider, t.routeReview, t.astra, t.usageWait])])
  return <ReviewPanel key={key} {...props} expected={chat.revision} />
}

function ReviewPanel({ ctx, run, tasks, attempts, select, expected }: Props & { expected: number }) {
  const [review, show] = useState<Review>()
  const [pending, busy] = useState(false)
  const [error, report] = useState('')
  const count = tasks.filter(waiting).length
  const scope = { chat: run.chat, branch: run.branch, project: run.project }
  const reviewed = tasks.flatMap(t => {
    const row = review?.rows.get(t.id)
    return row?.stamp && row.data && waiting(t) && !t.dependencyCancelled
      ? [{ task: t.id, stamp: row.stamp }] : []
  })
  async function preview() {
    busy(true)
    show(undefined)
    report('')
    try {
      const [settings, page] = await Promise.all([
        readProviderSettings(run.project),
        invoke<{ revision: number; rows: Row[] }>('providers', {
          request: { op: 'editPreview', ...scope, run: run.id, revision: run.revision },
        }),
      ])
      const rows = new Map(page.rows.map(r => [r.task, r]))
      if (page.revision !== settings.revision || tasks.filter(inactive).some(t => {
        const row = rows.get(t.id)
        return row?.revision !== t.revision || (row.data && row.data.revision !== page.revision)
      })) throw Error('Plan or settings changed. Preview again.')
      show({ settings, rows })
    } catch (e) {
      report(errorText(e))
    } finally {
      busy(false)
    }
  }
  async function resume(reviews: typeof reviewed) {
    busy(true)
    report('')
    try {
      await ctx.act({ kind: 'resumeRoutes', run: run.id, reviews }, { ...scope, expected })
    } catch (e) {
      report(errorText(e))
    } finally {
      show(undefined)
      busy(false)
    }
  }
  return (
    <details className="sw-routes" open={count > 0}>
      <summary>Worker routes{count > 0 && ' · ' + count + ' awaiting review'}</summary>
      <p>Review each assignment and its fallback order. Changes before the first attempt require a new review. Capacity and spending limits are checked again at launch.</p>
      <div className="sw-actions">
        <button disabled={pending} onClick={preview}>Preview routes</button>
      </div>
      {error && <p role="alert">{error}</p>}
      {review && (
        <>
          <small>Provider settings v{review.settings.revision} · Select a worker to inspect or change its settings.</small>
          {tasks.map(t => {
            const row = review.rows.get(t.id)
            const release = reviewed.find(r => r.task === t.id)
            const last = attempts.get(t.id)?.at(-1)
            return (
              <section key={t.id}>
                <button className="sw-link" onClick={() => select(t.id)}>{title(t)}</button>
                <small>{t.role} · {t.status}</small>
                {waiting(t) && <p>{t.objective}</p>}
                {waiting(t) && t.usageWait && <p>Resuming this route keeps the usage hold until coverage is verified.</p>}
                {!!t.paths?.length && <code>{t.paths.join(', ')}</code>}
                {row?.hold && <p className="warning">{row.hold}</p>}
                {row?.data && <Order data={row.data} settings={review.settings} />}
                {['verification', 'coordinator'].includes(t.role)
                  ? <small>Local step</small>
                  : last ? <small>Last attempt · {routeLabel(last)}</small>
                  : !row && <small>Runtime unconfirmed</small>}
                {release && <div className="sw-actions">
                  <button disabled={pending} onClick={() => resume([release])}>Resume {title(t)}</button>
                </div>}
              </section>
            )
          })}
          {count > reviewed.length && <p>Other holds stay in place. Check worker settings and provider availability before retrying.</p>}
          {reviewed.length > 1 && <div className="sw-actions">
            <button disabled={pending} onClick={() => resume(reviewed)}>Resume {reviewed.length} reviewed workers</button>
          </div>}
        </>
      )}
    </details>
  )
}
