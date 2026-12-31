import { useState } from 'react'
import type { Context } from './App'
import { formatTime, type Run, type RecordRow } from './model'

function Checkpoints({ ctx, run }: { ctx: Context; run: Run }) {
  const [limit, more] = useState(8)
  const matches = (row: RecordRow) =>
    row.project === run.project && row.chat === run.chat && row.run === run.id
  const rows = [
    ...ctx.state.plans.filter(matches).map((record) => ({ record, source: 'Plan' })),
    ...ctx.state.checkpoints.filter(matches).map((record) => ({ record, source: 'Worker' })),
  ].sort((a, b) => (b.record.at ?? 0) - (a.record.at ?? 0))
  return (
    <details>
      <summary>Checkpoints · {rows.length}</summary>
      {!rows.length && <p>No plan or worker checkpoint was saved for this turn.</p>}
      {rows.slice(0, limit).map(({ source, record }) => {
        const task =
          source === 'Worker' && ctx.state.tasks.find((t) => t.run === run.id && t.id === record.task)
        return (
          <section key={record.id}>
            <strong>
              {source} · Revision {String(record.revision ?? 'unknown')}
            </strong>
            {record.at && <small> · {formatTime(record.at)}</small>}
            {task && (
              <p>
                {task.role} {task.number || ''}
              </p>
            )}
            {typeof record.reason === 'string' && <p>{record.reason}</p>}
            {typeof record.objective === 'string' && <pre>{record.objective}</pre>}
            {Array.isArray(record.tasks) && (
              <p>
                {record.tasks.length} planned {record.tasks.length === 1 ? 'task' : 'tasks'}
              </p>
            )}
            {typeof record.digest === 'string' && <code>{record.digest}</code>}
          </section>
        )
      })}
      {rows.length > limit && <button onClick={() => more(limit + 8)}>Older checkpoints</button>}
    </details>
  )
}

export function MessageContext({ ctx, run, close }: { ctx: Context; run?: Run; close: () => void }) {
  const turn =
    run &&
    run.project === ctx.scope.project &&
    run.chat === ctx.scope.chat &&
    run.branch === ctx.scope.branch
      ? run
      : undefined
  const open = (target: 'activity' | 'usage' | 'review' | 'revert') => {
    close()
    if (turn) ctx.follow(turn.id, target)
  }
  return (
    <>
      {turn && <Checkpoints ctx={ctx} run={turn} />}
      <div className="actions">
        {turn && (
          <>
            <button onClick={() => open('activity')}>Workers</button>
            <button onClick={() => open('usage')}>Usage</button>
          </>
        )}
        {turn?.commit ? (
          <>
            <button onClick={() => open('review')}>Changes</button>
            <button onClick={() => open('revert')}>Review revert…</button>
          </>
        ) : (
          <button
            onClick={() => {
              close()
              ctx.panel('review')
            }}
          >
            Project changes
          </button>
        )}
        <button
          onClick={() => {
            close()
            ctx.panel('files')
          }}
        >
          Files
        </button>
      </div>
    </>
  )
}
