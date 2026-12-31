import { useState } from 'react'
import type { Context } from './App'
import { WorkerProviderSelector } from './Providers'
import { errorText, forChat, type Chat, type ProviderSelection, type Run, type Task } from './model'
import type { Card } from './boardModel'
import { Controls } from './Timeline'
import { TeamMessage } from './TeamMessage'

type Props = { ctx: Context; card: Card; run: Run }
const inactive = (task: Task) =>
  ['queued', 'paused', 'blocked', 'interrupted'].includes(task.status) &&
  !task.committing &&
  task.retryCollection == null

export function BoardWorkers({ ctx, card, run }: Props) {
  const [selected, select] = useState('')
  if (
    !run.editing ||
    run.side ||
    run.background ||
    run.reverse ||
    run.writerChange ||
    run.options?.hub ||
    run.options?.textResearch ||
    run.commit ||
    run.user === 'accepted' ||
    !['working', 'queued', 'paused', 'blocked', 'interrupted'].includes(run.status) ||
    run.project !== ctx.project.id ||
    run.permission !== ctx.project.permission ||
    run.revision !== card.sourceVersion
  )
    return null
  const chat = ctx.state.chats.find(
    (c) => c.id === run.chat && c.project === run.project && c.branch === run.branch,
  )
  if (!chat || chat.side || chat.archived) return null
  const workers = (ctx.state.tasks ?? [])
    .filter(
      (t) =>
        t.run === run.id &&
        t.project === run.project &&
        t.chat === chat.id &&
        t.branch === chat.branch &&
        t.role === 'implementer' &&
        t.worker,
    )
    .sort((a, b) => a.number - b.number)
  const task = workers.find((t) => t.id === selected) ?? workers[0]
  if (!task) return null
  const current =
    ctx.scope.project === run.project &&
    ctx.scope.chat === run.chat &&
    ctx.scope.branch === run.branch &&
    ctx.scope.expected === chat.revision
  return (
    <details>
      <summary>Worker assignments · {workers.length}</summary>
      <label>
        Assigned worker
        <select value={task.id} onChange={(e) => select(e.target.value)}>
          {workers.map((t) => (
            <option value={t.id} key={t.id}>
              #{t.number} · {t.specialty || 'Implementer'} · {t.status}
            </option>
          ))}
        </select>
      </label>
      <p>{task.objective}</p>
      {!!task.paths?.length && <small>Owned files · {task.paths.join(', ')}</small>}
      <div className="board-row">
        <button type="button" onClick={() => ctx.follow(run.id, 'activity', { task: task.id })}>
          Inspect worker
        </button>
        <button type="button" onClick={() => ctx.panel('providers')}>
          Manage team presets
        </button>
      </div>
      {current && (
        <>
          {!task.committing && (
            <Controls key={task.id} ctx={ctx} run={run} task={task.id} status={task.status} />
          )}
          {['queued', 'working', 'redirecting'].includes(run.status) &&
            !task.committing &&
            !['completed', 'cancelled'].includes(task.status) && (
              <button type="button" onClick={() => ctx.direct(task.id)}>
                Message worker
              </button>
            )}
          <TeamMessage key={run.id + ':' + run.revision} ctx={ctx} run={run} tasks={workers} />
        </>
      )}
      {inactive(task) ? (
        <Assignment
          key={JSON.stringify([
            card.version,
            run.revision,
            task.id,
            task.revision,
            task.status,
            task.worker,
          ])}
          {...{ ctx, chat, run, task, card, workers }}
        />
      ) : (
        <small>
          Inspect this worker in Activity. Only inactive workers can change assignment settings.
        </small>
      )}
    </details>
  )
}

type Exchange = { task: string; worker: string; status: string; revision: number }
const exchangeKey = (t: Task) => JSON.stringify([t.id, t.worker, t.status, t.revision])

function Assignment({
  ctx,
  card,
  chat,
  run,
  task,
  workers,
}: Props & { chat: Chat; task: Task; workers: Task[] }) {
  const [value, setValue] = useState(task.specialty ?? '')
  const [exchange, choose] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, fail] = useState('')
  const specialty = value.trim()
  const pristine = task.attempts === 0 && task.patch == null && task.tree == null
  const available = (t: Task) =>
    ['queued', 'paused'].includes(t.status) &&
    inactive(t) &&
    t.attempts === 0 &&
    t.tree == null &&
    t.patch == null &&
    !t.usageWait &&
    !!t.paths?.length
  const peers =
    available(task) &&
    !run.recovery &&
    !('scopedPlan' in run && run.scopedPlan) &&
    !('numbered' in run && run.numbered) &&
    !('corrections' in run && Array.isArray(run.corrections) && run.corrections.length)
      ? workers.filter(
          (t) =>
            t.id !== task.id &&
            t.worker !== task.worker &&
            t.team === task.team &&
            available(t) &&
            JSON.stringify(t.denied) === JSON.stringify(task.denied) &&
            JSON.stringify(t.dependencies) === JSON.stringify(task.dependencies) &&
            workers.every(
              (w) => w.dependencies?.includes(t.id) === w.dependencies?.includes(task.id),
            ),
        )
      : []
  const recipient = peers.find((t) => exchangeKey(t) === exchange)
  const changed = pristine && specialty !== (task.specialty ?? '').trim()
  const invalid =
    !specialty ||
    new TextEncoder().encode(specialty).length > 160 ||
    /[\p{Cc}\u2028-\u202e\u2066-\u2069]/u.test(specialty)
  async function save(
    edit: { specialty: string } | { provider: ProviderSelection } | { exchange: Exchange },
  ) {
    setBusy(true)
    fail('')
    try {
      await ctx.act(
        {
          kind: 'boardWorker',
          change: {
            entry: card.id,
            version: card.version,
            permission: ctx.project.permission,
            task: task.id,
            revision: task.revision,
            worker: task.worker,
            status: task.status,
            ...edit,
          },
        },
        forChat(chat),
      )
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      {pristine ? (
        <>
          <label>
            Worker specialty
            <input
              type="text"
              maxLength={160}
              value={value}
              disabled={busy}
              aria-invalid={changed && invalid}
              onChange={(e) => {
                setValue(e.target.value)
                fail('')
              }}
            />
          </label>
          {changed && (
            <div className="board-row">
              <button
                type="button"
                disabled={busy || invalid}
                onClick={() => void save({ specialty }).catch((e) => fail(errorText(e)))}
              >
                Apply specialty
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setValue(task.specialty ?? '')
                  fail('')
                }}
              >
                Discard specialty edit
              </button>
            </div>
          )}
          {changed && invalid && (
            <small role="alert">
              Enter a short specialty, up to 160 bytes, without control characters.
            </small>
          )}
          {error && <small role="alert">{error}</small>}
        </>
      ) : (
        <small>Specialty is fixed after work begins.</small>
      )}
      <small>
        Changes affect this worker’s next attempt. File ownership and required checks stay in place.
      </small>
      {!changed && !!peers.length && (
        <details>
          <summary>Reassign unstarted work</summary>
          <label>
            Exchange assignments with
            <select
              value={recipient ? exchange : ''}
              disabled={busy}
              onChange={(e) => {
                choose(e.target.value)
                fail('')
              }}
            >
              <option value="">Choose a specialist</option>
              {peers.map((t) => (
                <option key={t.id} value={exchangeKey(t)}>
                  #{t.number} · {t.specialty || 'Implementer'} · {t.status}
                </option>
              ))}
            </select>
          </label>
          {recipient && (
            <>
              {[
                [recipient, task],
                [task, recipient],
              ].map(([owner, brief]) => (
                <div className="board-event" key={owner.id}>
                  <strong>
                    #{owner.number} · {owner.specialty || 'Implementer'} will own{' '}
                    {brief.paths.join(', ')}
                  </strong>
                  <p>{brief.objective}</p>
                  {brief.criteria?.map((criterion, i) => (
                    <small key={i}>{criterion}</small>
                  ))}
                </div>
              ))}
              <small>
                Move both briefs, files and acceptance criteria. Permissions, routing and worker
                states stay in place. Queued work can start under the existing schedule.
              </small>
              <button
                type="button"
                disabled={busy}
                onClick={() =>
                  void save({
                    exchange: {
                      task: recipient.id,
                      worker: recipient.worker,
                      status: recipient.status,
                      revision: recipient.revision,
                    },
                  }).catch((e) => fail(errorText(e)))
                }
              >
                Confirm reassignment
              </button>
            </>
          )}
        </details>
      )}
      {!changed && (
        <WorkerProviderSelector
          retainedEdit={!!task.apiCheckpoint}
          nativeWorker={{ task: task.id, revision: task.revision }}
          project={task.project}
          role={task.role}
          worker={task.worker}
          slot={task.number}
          job={task.run}
          capabilities={['tools']}
          {...(task.provider ?? run.options?.provider)}
          disabled={busy}
          onApply={(provider) => save({ provider })}
        />
      )}
    </>
  )
}
