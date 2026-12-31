import { lazy, Suspense, useRef, useState } from 'react'
import {
  AlertCircle,
  Check,
  ChevronDown,
  ChevronRight,
  Circle,
  Clock3,
  FileCheck2,
  GitFork,
  LoaderCircle,
  Pause,
  X,
} from 'lucide-react'
import type { Context } from './App'
import { keep, remember, running, type Task, type Attempt, type Run } from './model'
import { active, attention, elapsed, phase, title } from './swarm'
import { estimate, summarize } from './usage'
import { assessment, checkTitle } from './verificationState'
import { WorkLog, useVisible } from './WorkLog'
import { covered, sourceAccess } from './sideAccess'
import './roadmap.css'

const WorkingFiles = lazy(() => import('./SwarmExplorer').then((m) => ({ default: m.Files })))
const Comparison = lazy(() => import('./CommitPreview').then((m) => ({ default: m.CommitPreview })))
type Props = { ctx: Context; run: Run; history?: boolean }
type Mode = 'Compact' | 'Balanced' | 'Detailed'
const views: Mode[] = ['Compact', 'Balanced', 'Detailed']
const modeKey = 'roadmap.density'
const finished = (s: string) => s === 'completed' || s === 'ready_to_test'
function status(s: string) {
  return s === 'ready_to_test' ? 'Ready to test' : phase(s).replace(/^./, (c) => c.toUpperCase())
}
export function stepLevels(tasks: Task[]) {
  const byId = new Map(tasks.map((t) => [t.id, t]))
  const remaining = new Map<string, number>(),
    children = new Map<string, string[]>()
  const depth = new Map<string, number>()
  const queue: string[] = []
  for (const t of tasks) {
    const needs = [...new Set(t.dependencies ?? [])]
    remaining.set(t.id, needs.length)
    if (!needs.length) queue.push(t.id)
    for (const id of needs) {
      const list = children.get(id) ?? []
      list.push(t.id)
      children.set(id, list)
    }
  }
  const levels: Task[][] = []
  const visited = new Set<string>()
  for (let i = 0; i < queue.length; i++) {
    const id = queue[i],
      d = depth.get(id) ?? 0
    visited.add(id)
    ;(levels[d] ??= []).push(byId.get(id)!)
    for (const next of children.get(id) ?? []) {
      const left = remaining.get(next)! - 1
      remaining.set(next, left)
      depth.set(next, Math.max(depth.get(next) ?? 0, d + 1))
      if (left === 0) queue.push(next)
    }
  }
  const unresolved = tasks.filter((t) => !visited.has(t.id))
  return { levels, unresolved, byId }
}

function StateMark({ state }: { state: string }) {
  const Icon = finished(state)
    ? Check
    : attention(state)
      ? AlertCircle
      : active(state)
        ? LoaderCircle
        : state === 'paused'
          ? Pause
          : state === 'cancelled'
            ? X
            : state === 'queued'
              ? Clock3
              : Circle
  return (
    <span
      aria-hidden="true"
      className={
        'rm-mark ' +
        (finished(state) ? 'done' : active(state) ? 'live' : attention(state) ? 'issue' : '')
      }
    >
      <Icon />
    </span>
  )
}

function Step({
  ctx,
  run,
  t,
  mode,
  byId,
  attempts,
  archived,
}: {
  ctx: Context
  run: Run
  t: Task
  mode: Mode
  byId: Map<string, Task>
  attempts: Attempt[]
  archived: boolean
}) {
  const [expanded, expand] = useState<{ key: string; open: boolean }>()
  const key = [t.status, t.revision, mode, t.attempts].join(':')
  const open = expanded?.key === key ? expanded.open : attention(t.status) || mode === 'Detailed'
  const needs = (t.dependencies ?? []).map((id) => byId.get(id))
  const waiting = needs.filter((t) => t?.status !== 'completed')
  const last = attempts[attempts.length - 1]
  const load = last?.workload
  const label = title(t)
  const files = t.patch?.touched ?? []
  const visibleStatus = t.status === 'queued' && waiting.length ? 'Waiting' : status(t.status)
  const measured =
    load?.frame != null && load.frames != null && load.frames > 0
      ? load.frame + ' of ' + load.frames + ' assigned frame files present'
      : load?.progress
  return (
    <li className={'rm-step ' + (attention(t.status) ? 'issue' : '')}>
      <button className="rm-line" aria-expanded={open} onClick={() => expand({ key, open: !open })}>
        <StateMark state={t.status} />
        <span className="rm-title">{label}</span>
        <span className="rm-state">{visibleStatus}</span>
        {open ? <ChevronDown /> : <ChevronRight />}
      </button>
      {!open && mode !== 'Compact' && (
        <div className="rm-hint">
          {waiting.length > 0 && t.status === 'queued'
            ? 'Waiting for ' +
              waiting.map((d) => (d ? title(d) : 'an earlier assignment')).join(', ')
            : active(t.status) && measured
              ? measured
              : files.length
                ? files.length + ' changed ' + (files.length === 1 ? 'file' : 'files')
                : t.objective}
        </div>
      )}
      {open && (
        <div className="rm-body">
          {t.objective && <p>{t.objective}</p>}
          {t.revision != null && t.revision !== run.revision && (
            <small>Assigned in revision {t.revision}</small>
          )}
          {needs.length > 0 && (
            <small>
              Depends on {needs.map((d) => (d ? title(d) : 'unavailable step')).join(', ')}
            </small>
          )}
          {t.reason && <p className={attention(t.status) ? 'rm-error' : ''}>{t.reason}</p>}
          {measured && (
            <small>
              {measured} · {new Date(load!.observed).toLocaleTimeString()}
            </small>
          )}
          {!!files.length && (
            <div className="rm-files">
              {files.map((p) => (
                <span key={p}>
                  <FileCheck2 aria-hidden />
                  {p}
                </span>
              ))}
            </div>
          )}
          {!!t.paths?.length && !files.length && <small>Assigned · {t.paths.join(', ')}</small>}
          {attempts.map((a, i) => (
            <details key={a.id} className="rm-attempt">
              <summary>
                Attempt {i + 1} · {status(a.status)}
                {a.ended != null && a.ended >= a.at ? ' · ' + elapsed(a.ended - a.at) : ''}
              </summary>
              <small>
                {new Date(a.at).toLocaleString()} · {estimate(summarize([a]))}
              </small>
              {a.localCollection && <small>Collected locally without a model call</small>}
              {a.revision != null && <small>Revision {a.revision}</small>}
              {a.reason && a.reason !== t.reason && <p>{a.reason}</p>}
              {a.text && (
                <details>
                  <summary>Worker response</summary>
                  <p>{a.text}</p>
                </details>
              )}
              {a.tools?.recent.map((tool, j) => (
                <small key={j}>
                  {tool.tool} · {tool.failed ? 'Failed' : 'Reported'}
                  {tool.ms != null ? ' · ' + tool.ms + ' ms' : ''}
                  {tool.repeated ? ' · Repeated' : ''}
                </small>
              ))}
              {!archived && (
                <button
                  onClick={() =>
                    ctx.follow(run.id, 'diagnostics', {
                      task: t.id,
                      attempt: a.id,
                    })
                  }
                >
                  Inspect attempt
                </button>
              )}
            </details>
          ))}
          {!archived && t.role === 'implementer' && t.tree && ctx.project.trusted && (
            <Suspense fallback={<small>Opening working files…</small>}>
              <WorkingFiles ctx={ctx} key={t.id + t.revision + t.status} task={t} />
            </Suspense>
          )}
          {!archived && (
            <div className="wh-actions">
              <button
                onClick={() =>
                  ctx.follow(run.id, attention(t.status) ? 'diagnostics' : 'activity', {
                    task: t.id,
                    attempt: last?.id,
                  })
                }
              >
                {attention(t.status) ? 'Inspect failure' : 'Worker details'}
              </button>
              <button onClick={() => ctx.follow(run.id, 'usage', { task: t.id })}>Usage</button>
            </div>
          )}
        </div>
      )}
    </li>
  )
}

function Checks({ ctx, run, archived }: Props & { archived: boolean }) {
  const set = assessment(ctx.state, run)
  const previews = new Set(
    set.active
      .filter((e) => e.accessible)
      .flatMap((e) => (Array.isArray(e.artifacts) ? e.artifacts : [])),
  )
  const media = (ctx.state.artifacts ?? []).filter(
    (a) =>
      a.project === run.project &&
      !a.expired &&
      previews.has(a.id) &&
      /^(image|video|audio)\//.test(String(a.mime)),
  )
  if (!set.records.length && !set.verifier && !set.reviews.length && !run.commit) return null
  return (
    <details className="rm-checks">
      <summary>
        Verification ·{' '}
        {set.decision ??
          (set.required.size
            ? set.required.size -
              set.unresolved.length +
              ' of ' +
              set.required.size +
              ' required checks passed'
            : status(run.technical || 'pending'))}
      </summary>
      {archived &&
        set.records.map((row) => (
          <small key={row.id}>
            Revision {String(row.revision)} · {checkTitle(String(row.kind))} · {set.status(row)}
          </small>
        ))}
      {!archived &&
        set.active.map((row) => (
          <button key={row.id} onClick={() => ctx.follow(run.id, 'check', { evidence: row.id })}>
            <StateMark
              state={set.status(row) === 'Passed' ? 'completed' : set.status(row).toLowerCase()}
            />
            {checkTitle(String(row.kind))} · {set.status(row)}
            {row.optional ? ' · Optional' : ''}
          </button>
        ))}
      {set.pending.map((name) => (
        <small key={name}>{checkTitle(name)} · Waiting for evidence</small>
      ))}
      {!!set.reviews.length && <small>Independent review · {set.review}</small>}
      {run.commit && <small>Recorded commit · {run.commit.slice(0, 12)}</small>}
      {!archived &&
        media.map((a) => (
          <button
            key={a.id}
            onClick={() =>
              ctx.inspect({
                type: 'attachment',
                id: a.id,
                project: run.project,
                label: String(a.label),
                mime: String(a.mime),
                digest: String(a.digest),
              })
            }
          >
            Preview {String(a.label)}
          </button>
        ))}
      {!archived && (
        <button onClick={() => ctx.follow(run.id, 'check')}>Verification and decisions</button>
      )}
    </details>
  )
}

export function Roadmap({ ctx, run, history }: Props) {
  const { state } = ctx
  const tasks = (state.tasks ?? []).filter(
    (t) =>
      t.run === run.id &&
      t.chat === run.chat &&
      t.project === run.project &&
      (t.branch == null || t.branch === run.branch),
  )
  if (!history && !run.editing && run.mode !== 'swarm' && tasks.length < 2) return null
  const source = state.chats?.find(
    (c) => c.id === run.chat && c.project === run.project && c.branch === run.branch && !c.side,
  )
  const archived = !!source?.archived
  const allowed =
    !ctx.project?.denied?.includes('read') &&
    !state.settings?.some((s) => s.id === 'global' && s.denied?.includes('read')) &&
    !tasks.some((t) => t.denied?.includes('read')) &&
    ctx.project?.id === run.project &&
    run.permission != null &&
    ctx.project.permission === run.permission &&
    !!source &&
    (!archived ||
      (history &&
        sourceAccess(state, run) &&
        covered(run, run) &&
        tasks.every(
          (t) =>
            covered(run, t) &&
            (!('request' in t) ||
              !t.request ||
              (typeof t.request === 'object' && covered(run, t.request))),
        )))
  if (!allowed)
    return history ? (
      <small>Open the original project and branch to inspect this request.</small>
    ) : null
  return (
    <Plan
      key={[run.id, run.branch, ctx.project.permission, archived].join(':')}
      ctx={ctx}
      archived={archived}
      run={run}
      history={history}
      tasks={tasks}
    />
  )
}
function Plan({
  ctx,
  run,
  history,
  tasks,
  archived,
}: Props & { tasks: Task[]; archived: boolean }) {
  const root = useRef<HTMLElement>(null)
  const visible = useVisible(root)
  const [view, choose] = useState<Mode>(() => {
    const m = remember<Mode>(modeKey, 'Balanced')
    return views.includes(m) ? m : 'Balanced'
  })
  const done = finished(run.status)
  const [manual, set] = useState<{
    done: boolean
    open: boolean
    revision: number
  }>()
  const open =
    manual?.done === done && manual.revision === run.revision ? manual.open : !!history || !done
  const [log, show] = useState<boolean>()
  const { levels, byId, unresolved } = stepLevels(open ? tasks : [])
  const attempts = new Map<string, Attempt[]>()
  const files = new Set<string>()
  for (const t of tasks) for (const path of t.patch?.touched ?? []) files.add(path)
  if (open)
    for (const a of ctx.state.attempts) {
      if (
        a.run !== run.id ||
        a.project !== run.project ||
        a.chat !== run.chat ||
        a.branch !== run.branch ||
        (archived && !covered(run, a))
      )
        continue
      const list = attempts.get(a.task) ?? []
      list.push(a)
      attempts.set(a.task, list)
    }
  for (const list of attempts.values()) list.sort((a, b) => a.at - b.at)
  const total = tasks.length,
    completed = tasks.filter((t) => t.status === 'completed').length
  const summary = [
    status(run.status),
    total ? completed + ' of ' + total + ' steps complete' : null,
    files.size ? files.size + ' changed ' + (files.size === 1 ? 'file' : 'files') : null,
  ]
    .filter(Boolean)
    .join(' · ')
  const steps = (items: Task[]) =>
    items.map((t) => (
      <Step
        key={t.id}
        ctx={ctx}
        run={run}
        t={t}
        mode={view}
        byId={byId}
        attempts={attempts.get(t.id) ?? []}
        archived={archived}
      />
    ))
  return (
    <section
      ref={root}
      aria-label="Request roadmap"
      className={'roadmap rm-' + view.toLowerCase() + (visible && !archived ? '' : ' rm-hidden')}
    >
      <button
        className="rm-toggle"
        aria-expanded={open}
        onClick={() => set({ done, open: !open, revision: run.revision })}
      >
        <StateMark state={run.status} />
        <strong>{done ? 'Work summary' : 'Roadmap'}</strong>
        <span aria-live={running(run.status) ? 'polite' : 'off'}>{summary}</span>
        {open ? <ChevronDown /> : <ChevronRight />}
      </button>
      {open && (
        <>
          <div className="rm-options">
            <small>{run.revision != null ? 'Revision ' + run.revision : ''}</small>
            <select
              aria-label="Roadmap detail"
              value={view}
              onChange={(e) => {
                show(undefined)
                const v = e.target.value as Mode
                choose(v)
                try {
                  keep(modeKey, v)
                } catch {
                  /* Session only when storage is unavailable. */
                }
              }}
            >
              {views.map((v) => (
                <option key={v}>{v}</option>
              ))}
            </select>
          </div>
          {!total && <small>No recorded steps yet.</small>}
          {levels.map((level, i) => (
            <div className={'rm-level' + (level.length > 1 ? ' parallel' : '')} key={i}>
              {level.length > 1 && (
                <small className="rm-branch">
                  <GitFork aria-hidden />
                  {level.length} branches · {level.filter((t) => active(t.status)).length} active
                </small>
              )}
              <ol>{steps(level)}</ol>
            </div>
          ))}
          {!!unresolved.length && (
            <div className="rm-level">
              <small>Dependency order unavailable</small>
              <ol>{steps(unresolved)}</ol>
            </div>
          )}
          {ctx.state.evidence && ctx.state.reviews && (
            <Checks ctx={ctx} run={run} archived={archived} />
          )}
          {!archived && run.commit && ctx.project.trusted && ctx.project.git && (
            <>
              <Suspense fallback={<small>Loading file comparison…</small>}>
                <Comparison key={run.commit} ctx={ctx} run={run} />
              </Suspense>
            </>
          )}
          {archived ? (
            <small>
              Archived snapshot · Restore the conversation to inspect live files or request changes.
            </small>
          ) : (
            <div className="wh-actions">
              <button
                aria-expanded={log ?? view === 'Detailed'}
                onClick={() => show(!(log ?? view === 'Detailed'))}
              >
                Work log
              </button>
              <button onClick={() => ctx.follow(run.id, 'activity')}>Activity</button>
              <button onClick={() => ctx.follow(run.id, 'usage')}>Usage</button>
              {run.editing && (
                <button onClick={() => ctx.follow(run.id, 'check')}>Review result</button>
              )}
            </div>
          )}
          {!archived && (log ?? view === 'Detailed') && <WorkLog ctx={ctx} run={run} />}
        </>
      )}
    </section>
  )
}
