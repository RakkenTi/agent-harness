import { memo, useState } from 'react'
import { createPortal } from 'react-dom'
import Markdown from 'react-markdown'
import gfm from 'remark-gfm'
import {
  Copy,
  Quote,
  MessageSquare,
  Pin,
  Pencil,
  GitBranch,
  RotateCcw,
  ArrowDown,
  Ellipsis,
  LoaderCircle,
  Clock3,
} from 'lucide-react'
import {
  budgetReason,
  formatTime,
  type Message,
  type Run,
  type Task,
  running,
  errorText,
} from './model'
import { title } from './swarm'
import { enabled } from './Plugins'
import { summarize, estimate } from './usage'
import type { Context } from './App'
import { Tool, Mark, Dialog } from './ui'
import { Roadmap } from './Roadmap'
import { MessageContext } from './MessageContext'
import { LinkedStatus } from './Linked'
import { RewindPanel, type Intent } from './History'
import { useHistoryWindow } from './useHistoryWindow'

const Prose = memo(({ text }: { text: string }) => (
  <div className="prose">
    <Markdown
      remarkPlugins={[gfm]}
      skipHtml
      components={{
        a: ({ children, href }) => (
          <span className="link" title={href}>
            {children}
          </span>
        ),
        img: ({ alt }) => <span>{alt}</span>,
        input: ({ checked }) => <span>{checked ? '☑' : '☐'}</span>,
      }}
    >
      {text}
    </Markdown>
  </div>
))
export function LocalReply({message,ctx}:{message:Message;ctx:Context}) {
  if (!message.local) return null
  const lookup = !!message.connectorLookup
  const project = ctx.project
  const route = !project?.trusted ? 'projects' : enabled(project,'connector') ? 'connector' : 'plugins'
  const label = route==='projects' ? 'Projects and trust' : route==='connector' ? 'Review connector' : 'Plugin settings'
  return <div className="row">
    <small>{message.blocked ? 'Blocked · ' : ''}{lookup ? 'Connector lookup' : 'Local reply'} · No model used</small>
    {message.blocked && lookup && project?.id === message.project &&
      <button type="button" onClick={()=>ctx.panel(route)}>{label}</button>}
  </div>
}
export function Controls({
  run,
  ctx,
  task,
  status,
  named = false,
  onReviewRoutes,
}: {
  run: Run
  ctx: Context
  task?: string
  status?: string
  named?: boolean
  onReviewRoutes?: (() => void) | false
}) {
  const phase = status ?? run.status
  const [confirmed, confirm] = useState('')
  const [pending, setPending] = useState(false)
  const workers = ctx.state.tasks?.filter((t) => t.run === run.id) ?? []
  const reviewing = workers.some(t => t.routeReview && t.status === 'paused' && (!task || task === t.id))
  const retry = ['blocked', 'cancelled'].includes(phase)
  const eligible = retry
    ? workers.filter((t) => ['blocked', 'cancelled', 'interrupted'].includes(t.status))
    : []
  const selected = task
    ? workers.find((t) => t.id === task)
    : eligible.length === 1
      ? eligible[0]
      : undefined
  const multiple = !task && eligible.length > 1
  const revision = ctx.state.chats.find((c) => c.id === run.chat)?.revision ?? 0
  const token = JSON.stringify([
    run.id,
    run.revision,
    revision,
    eligible.map((t) => [t.id, t.status, t.revision, t.attempts]),
  ])
  const hold = ['blocked', 'cancelled', 'paused', 'interrupted'].includes(phase)
    ? retryHold(ctx, run, selected?.id ?? task)
    : ''
  const choices =
    phase === 'paused' || phase === 'interrupted'
      ? reviewing ? ['cancel'] : ['resume', 'cancel']
      : ['blocked', 'cancelled'].includes(phase)
        ? ['retry']
        : running(phase) && !['stopping', 'pausing'].includes(phase)
          ? ['pause', 'cancel']
          : []
  return (
    <div className="actions">
      {reviewing && onReviewRoutes !== false && (
        <button onClick={onReviewRoutes || (() => ctx.follow(run.id, 'activity'))}>Review routes</button>
      )}
      {retry && selected && (
        <small className="recovery-hint">
          {title(selected)} · {retryExplanation(selected, workers)}
        </small>
      )}
      {multiple && (
        <section className="recovery-plan">
          <strong>Choose one step to retry</strong>
          <p>
            Retrying all {eligible.length} steps includes cancelled work and can use model
            allowance.
          </p>
          {eligible.map((t) => (
            <details key={t.id}>
              <summary>
                {title(t)} · {t.status}
              </summary>
              <Controls ctx={ctx} run={run} task={t.id} status={t.status} named />
            </details>
          ))}
        </section>
      )}
      {hold && <small className="warning">{hold}</small>}
      {choices.map((command) => (
        <button
          key={command}
          aria-label={
            named && selected && command === 'retry' ? 'Retry ' + title(selected) : undefined
          }
          disabled={pending || (Boolean(hold) && command !== 'cancel')}
          onClick={() => {
            if (multiple && command === 'retry' && confirmed !== token) {
              confirm(token)
              return
            }
            confirm('')
            setPending(true)
            void ctx
              .act(
                { kind: 'control', run: run.id, task: selected?.id ?? task, command },
                {
                  project: run.project,
                  chat: run.chat,
                  branch: run.branch,
                  expected: revision,
                },
              )
              .catch(() => {})
              .finally(() => setPending(false))
          }}
        >
          {command === 'retry' ? <RotateCcw /> : null}
          {multiple && command === 'retry'
            ? confirmed === token
              ? 'Confirm retry of all ' + eligible.length + ' steps'
              : 'Retry all…'
            : command[0].toUpperCase() + command.slice(1)}
        </button>
      ))}
      {multiple && confirmed === token && <button onClick={() => confirm('')}>Keep stopped</button>}
    </div>
  )
}
export function retryExplanation(t: Task, workers: Task[]) {
  const dependents = workers.some((d) => d.dependencyCancelled && d.dependencies?.includes(t.id))
    ? ' Cancelled dependent steps can also restart.'
    : ''
  if (t.role === 'verification')
    return (
      'Rebuild the candidate from prepared changes and repeat required checks locally. Independent review or repairs can use model allowance.' +
      dependents
    )
  if (t.role === 'coordinator')
    return (
      'Recheck the reviewed changes before applying them. A configured Git push may follow. A changed baseline can require new checks and model review.' +
      dependents
    )
  if (t.role === 'critic')
    return (
      'Ask a model for an independent review of the candidate. Acceptance can unlock integration.' +
      dependents
    )
  if (t.retryCollection)
    return (
      'Recheck retained files locally. Later review or repairs can use model allowance.' +
      dependents
    )
  return 'This can start another model attempt. Earlier usage still counts.' + dependents
}
export function retryHold(ctx: Context, run: Run, task?: string) {
  const global = ctx.state.settings?.find((s) => s.id === 'global')
  const project = ctx.state.projects?.find((p) => p.id === run.project)
  const worker = ctx.state.tasks?.find((t) => t.run === run.id && t.id === task)
  const pending =
    ctx.state.tasks?.filter(
      (t) =>
        t.run === run.id &&
        (task
          ? t.id === task
          : ['blocked', 'cancelled', 'interrupted', 'paused'].includes(t.status)),
    ) ?? []
  if (
    pending.some((t) => t.committing) ||
    (pending.some((t) => t.role === 'coordinator') &&
      ctx.state.effects?.some(
        (e) =>
          e.project === run.project &&
          e.kind === 'integration' &&
          ['sending', 'hold'].includes(String(e.status)),
      ))
  )
    return 'An integration receipt is still pending. Inspect Git changes and reconcile that operation before retrying.'
  if ([global, project, worker].some((scope) => scope?.denied?.includes('read')))
    return 'Read access is denied. Check project and worker permissions in Settings.'
  if (
    (worker?.role === 'implementer' || (run.editing && worker?.role !== 'advisor')) &&
    [global, project, worker].some((scope) => scope?.denied?.includes('isolatedEdit'))
  )
    return 'Isolated edits are denied. Review the assignment and permissions first.'
  if (
    pending.some(
      (t) =>
        t.role === 'coordinator' &&
        [global, project, t].some((s) => s?.denied?.includes('integrate')),
    )
  )
    return 'Integration is denied. Check project and worker permissions before retrying.'
  const modelWork = pending.filter(
    (t) =>
      !['coordinator', 'verification'].includes(t.role) &&
      !(
        t.role === 'implementer' &&
        (t.retryCollection ||
          run.reverse ||
          run.writerChange ||
          (t.tree &&
            /^Git diff failed: (?:Git -c failed: )?Tool exited exit code: 2\. [^\r\n]+:\d+: new blank line at EOF\./.test(
              t.reason,
            )))
      ),
  )
  if (pending.length && !modelWork.length) return ''
  if (
    !run.editing &&
    run.mode !== 'swarm' &&
    !/token (budget|limit)/i.test(worker?.reason || run.reason || '')
  )
    return ''
  const attempts = ctx.state.attempts.filter((a) => a.run === run.id)
  for (const [limit, rows] of [
    [global?.runTokens, attempts],
    ...modelWork.map(
      (t) => [global?.workerTokens, attempts.filter((a) => a.task === t.id)] as const,
    ),
  ] as const) {
    if (typeof limit === 'number' && limit > 0 && summarize(rows).total >= limit)
      return 'The configured token cap is still exhausted. Review the cap in Settings before retrying.'
  }
  return ''
}
export function Timeline({
  ctx,
  messages,
  runs,
  jumpSlot,
}: {
  ctx: Context
  messages: Message[]
  runs: Run[]
  jumpSlot: HTMLSpanElement | null
}) {
  const { ref, top, tail, rows, track, jump, latest } = useHistoryWindow(messages, ctx.scope.chat)
  const [more, expand] = useState<Message>()
  const [branch, choose] = useState<{ message: string; intent: Intent }>()
  function open(m: Message, intent: Intent) {
    const target =
      intent === 'retry' && m.role === 'assistant'
        ? messages
            .slice(0, messages.indexOf(m))
            .reverse()
            .find((item) => item.role === 'user' && item.run === m.run)
        : m
    if (!target) {
      ctx.report('Open the original request to retry.')
      return
    }
    expand(undefined)
    choose({ message: target.id, intent })
  }
  const actions = (m: Message) => (
    <div className="msg-actions">
      <Tool
        label="Copy"
        onClick={() =>
          void navigator.clipboard
            .writeText(m.text)
            .then(() => ctx.report('Copied'))
            .catch((e) => ctx.report(errorText(e)))
        }
      >
        <Copy />
      </Tool>
      {m.role === 'user' && (
        <Tool label="Edit in a new branch" onClick={() => open(m, 'edit')}>
          <Pencil />
        </Tool>
      )}
      {!(m.connectorLookup && m.role === 'assistant') && (
        <Tool label="Quote" onClick={() => ctx.insert('> ' + m.text.replaceAll('\n', '\n> ') + '\n')}>
          <Quote />
        </Tool>
      )}
      <Tool label="Branch here" onClick={() => open(m, 'branch')}>
        <GitBranch />
      </Tool>
      <Tool
        label={m.pinned ? 'Unpin' : 'Pin'}
        onClick={() => void ctx.act({ kind: 'pin', message: m.id }).catch(() => {})}
      >
        <Pin fill={m.pinned ? 'currentColor' : 'none'} />
      </Tool>
      {m.run && ctx.askSide && (
        <Tool label="Ask in side chat" onClick={() => ctx.askSide?.(m.run!, undefined, m.id)}>
          <MessageSquare />
        </Tool>
      )}
      <Tool label="Message details" onClick={() => expand(m)}>
        <Ellipsis />
      </Tool>
    </div>
  )
  return (
    <div ref={ref} className="stream" onScroll={track} aria-label="Conversation">
      <div className="column">
        <div style={{ height: top }} aria-hidden="true" />
        {rows.map((m) => {
          const run = m.role === 'user' ? runs.find((r) => r.id === m.run) : undefined
          const attempts = ctx.state.attempts.filter((a) => a.run === run?.id)
          return (
            <article
              key={m.id}
              data-message={m.id}
              className={m.role + (m.pinned ? ' pinned' : '')}
            >
              {m.role === 'user' ? (
                <div className="bubble">
                  {m.targets?.length ? <small style={{display:'block'}}>{m.targets.map(id=>{
                    const worker=ctx.state.tasks.find(t=>t.id===id && t.run===m.run)
                    return worker ? title(worker) : 'Worker '+id.slice(0,6)
                  }).join(' · ')}</small> : null}
                  {m.text}
                </div>
              ) : (
                <div className="answer">
                  <Mark size={21} />
                  {m.local ? <div><LocalReply message={m} ctx={ctx}/><Prose text={m.text} /></div> : <Prose text={m.text} />}
                </div>
              )}
              {m.attachments?.map((c, i) => (
                <button key={i} className="chip" onClick={() => ctx.inspect(c)}>
                  {c.label}
                </button>
              ))}
              {run?.options?.after && <LinkedStatus ctx={ctx} run={run} />}
              {actions(m)}
              {run && <Roadmap ctx={ctx} run={run} />}
              {run && run.status !== 'completed' && (
                <div className={'phase ' + run.status}>
                  <div className="row">
                    <button onClick={() => ctx.follow(run.id, 'activity')}>
                      {run.status !== 'queued' && running(run.status) ? (
                        <LoaderCircle className="spin" />
                      ) : (
                        <Clock3 />
                      )}
                      {run.status.replaceAll('_', ' ')}
                    </button>
                    <Controls run={run} ctx={ctx} />
                  </div>
                  {run.reason && (
                    <p>
                      {budgetReason(
                        run.reason,
                        ctx.state.settings.find((s) => s.id === 'global'),
                        run.background,
                      )}
                    </p>
                  )}
                  {['blocked', 'interrupted'].includes(run.status) && (
                    <div className="actions">
                      <button onClick={() => ctx.follow(run.id, 'diagnostics')}>
                        Why did it stop?
                      </button>
                      <button onClick={() => ctx.follow(run.id, 'usage')}>
                        Usage · {estimate(summarize(attempts))}
                      </button>
                    </div>
                  )}
                  {attempts
                    .filter((a) => a.status === 'working' && a.text)
                    .map((a) => (
                      <Prose text={a.text!} key={a.id} />
                    ))}
                </div>
              )}
            </article>
          )
        })}
        <div style={{ height: tail }} aria-hidden="true" />
      </div>
      {jump &&
        jumpSlot &&
        createPortal(
          <Tool label="Jump to latest" className="jump" onClick={latest}>
            <ArrowDown />
          </Tool>,
          jumpSlot,
        )}
      {branch && (
        <Dialog
          title={
            {
              edit: 'Edit in a new branch',
              branch: 'Branch here',
              retry: 'Retry in a new branch',
              rewind: 'Rewind',
            }[branch.intent]
          }
          onClose={() => choose(undefined)}
        >
          <RewindPanel ctx={ctx} initial={branch.message} intent={branch.intent} />
        </Dialog>
      )}
      {more && (
        <Dialog title="Message details" onClose={() => expand(undefined)}>
          <small>{formatTime(more.at)}</small>
          <pre>{more.text}</pre>
          {ctx.state.runs
            .filter((r) => r.id === more.run)
            .map((r) => (
              <div key={r.id}>
                <p>{r.reason}</p>
                <Controls run={r} ctx={ctx} />
              </div>
            ))}
          <div className="actions">
            {!more.local && (
              <button onClick={() => open(more, 'retry')}>
                <RotateCcw />
                Retry in a new branch
              </button>
            )}
            <button onClick={() => open(more, 'rewind')}>Rewind</button>
          </div>
          <MessageContext
            ctx={ctx}
            run={runs.find((r) => r.id === more.run)}
            close={() => expand(undefined)}
          />
        </Dialog>
      )}
    </div>
  )
}
