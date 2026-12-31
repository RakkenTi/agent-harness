import type { Context } from './App'
import { formatTime, type Run } from './model'
import { inRun } from './verificationState'

// Attempts are read from the scoped run. No output, prompt or authority is
// copied into a card, exported Markdown or a restored checkpoint.
export function BoardAttempts({ ctx, run }: { ctx: Context; run: Run }) {
  const tasks = new Map((ctx.state.tasks ?? []).filter(inRun(run)).map((t) => [t.id, t]))
  const attempts = (ctx.state.attempts ?? [])
    .filter(
      (a) =>
        inRun(run)(a) &&
        a.project === run.project &&
        a.chat === run.chat &&
        a.branch === run.branch &&
        tasks.has(a.task),
    )
    .sort((a, b) => b.at - a.at)
  if (!attempts.length) return null
  return (
    <details>
      <summary>Recorded attempts · {attempts.length}</summary>
      <div className="board-options">
        {attempts.map((a) => {
          const task = tasks.get(a.task)!
          const target = { task: task.id, attempt: a.id }
          return (
            <section key={a.id} className="board-event">
              <strong>
                {task.specialty || task.role} · {a.status}
              </strong>
              <small>
                {formatTime(a.at)}
                {a.ended ? ' – ' + formatTime(a.ended) : ''}
              </small>
              <div className="board-row">
                <button onClick={() => ctx.follow(run.id, 'activity', target)}>
                  Inspect attempt
                </button>
                <button onClick={() => ctx.follow(run.id, 'diagnostics', target)}>
                  Diagnose attempt
                </button>
              </div>
            </section>
          )
        })}
      </div>
    </details>
  )
}
