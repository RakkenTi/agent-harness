import { useState } from 'react'
import type { Context } from './App'
import { readableRuns } from './historyAccess'
import { sourceAccess } from './sideAccess'
import { formatTime, type State } from './model'
import { Dialog } from './ui'

const actions = {
  ready: ['Ready for your review', 'Review checks', 'check'],
  decision: ['Interrupted worker', 'Inspect recovery', 'diagnostics'],
  limit: ['Usage hold', 'Check hold', 'activity'],
  routes: ['Worker routes awaiting review', 'Review routes', 'activity'],
  blocked: ['Blocked work', 'Inspect issue', 'diagnostics'],
  milestone: ['Completed work', 'View activity', 'activity'],
} as const

// Resolve the current grant and revision when opening a batch, including after
// a restart. Old notifications cannot select a replacement worker or project.
function targets(state: State, batch: string) {
  const runs = new Map(readableRuns(state).map((r) => [r.id, r]))
  const chats = new Map(state.chats.map((c) => [c.id, c]))
  const tasks = new Map(state.tasks.map((t) => [t.id, t]))
  return (state.notifications ?? [])
    .flatMap((row) => {
      if (row.status !== 'grouped' || !row.batch || (batch && row.batch !== batch)) return []
      const run = row.run && runs.get(row.run)
      if (
        !run ||
        run.revision !== row.revision ||
        row.chat !== run.chat ||
        row.project !== run.project ||
        (row.branch != null && row.branch !== run.branch) ||
        (!run.side && !sourceAccess(state, run)) ||
        chats.get(run.chat)?.archived
      )
        return []
      const task = typeof row.task === 'string' ? tasks.get(row.task) : undefined
      const kind = row.kind
      if (kind === 'limit' || kind === 'decision') {
        if (
          !task ||
          task.run !== run.id ||
          task.project !== run.project ||
          task.chat !== run.chat ||
          (task.branch != null && task.branch !== run.branch) ||
          task.revision !== row.taskRevision ||
          task.attempts !== row.attempts ||
          ['completed', 'cancelled', 'ready_to_test'].includes(run.status)
        )
          return []
        const wait = task.usageWait as (typeof task.usageWait & { since?: number }) | undefined
        if ((wait?.since ?? null) !== row.since) return []
        if (
          kind === 'decision'
            ? task.status !== 'interrupted'
            : !wait ||
              !['subscription', 'credits'].includes(wait.kind) ||
              !['queued', 'paused'].includes(task.status)
        )
          return []
      } else if (kind === 'routes') {
        if (row.task != null || !run.editing || !run.options?.reviewRoutes || run.commit ||
          ['completed', 'cancelled', 'stopping', 'ready_to_test'].includes(run.status) ||
          !state.tasks.some(t => t.run === run.id && t.project === run.project &&
            t.chat === run.chat && t.branch === run.branch && t.routeReview &&
            t.status === 'paused' && t.attempts === 0)) return []
      } else {
        if (kind !== 'ready' && kind !== 'blocked' && kind !== 'milestone') return []
        if (
          row.task != null ||
          run.status !==
            { ready: 'ready_to_test', blocked: 'blocked', milestone: 'completed' }[kind]
        )
          return []
      }
      return [{ row, run, task, action: actions[kind], limit: kind === 'limit' }]
    })
    .sort((a, b) => Number(b.row.groupedAt) - Number(a.row.groupedAt))
}

export function Notifications({ ctx, batch }: { ctx: Context; batch: string }) {
  const [expanded, expand] = useState<string>()
  const only = expanded === batch ? '' : batch
  const [max, more] = useState(20)
  const rows = targets(ctx.state, only)
  return (
    <Dialog title="Work notifications" onClose={() => ctx.panel('')}>
      <div className="stack">
        <div className="row">
          {only && <button onClick={() => expand(batch)}>All current notifications</button>}
          <button onClick={() => ctx.panel('background')}>Notification settings</button>
        </div>
        {!rows.length && (
          <p role="status">
            No current items. Resolved work and unavailable conversations are hidden.
          </p>
        )}
        {rows.slice(0, max).map(({ row, run, task, action: [label, button, intent], limit }) => (
          <section key={row.id} className="stack">
            <strong>
              {label}
              {task ? ' · Worker ' + task.number : ''}
            </strong>
            <small>
              {ctx.state.projects.find((p) => p.id === run.project)?.name} · Turn {run.turn} ·{' '}
              {formatTime(Number(row.groupedAt))}
            </small>
            <div className="row">
              <button
                onClick={() => ctx.follow(run.id, intent, task ? { task: task.id } : undefined)}
              >
                {button}
              </button>
              {limit && <button onClick={() => ctx.follow(run.id, 'usage')}>View usage</button>}
            </div>
          </section>
        ))}
        {rows.length > max && <button onClick={() => more(max + 20)}>More notifications</button>}
      </div>
    </Dialog>
  )
}
