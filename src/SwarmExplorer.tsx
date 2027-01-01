import { TeamMessage } from './TeamMessage'
import { EditRoutes } from './EditRoutes'
import { attemptCost, creditLabel, swarmAccounting, SwarmUsage } from './SwarmCosts'
import { workSummary } from './usage'
import { AssetReview } from './AssetReview'
import { useState, useEffect, useMemo, type CSSProperties } from 'react'
import './inspection.css'
import { invoke } from '@tauri-apps/api/core'
import { ArrowLeft, ArrowRight, Pause, Play, List, Waypoints, RotateCcw, Waves } from 'lucide-react'
import type { Context } from './App'
import {
  budgetReason,
  type Task,
  type Run,
  type Attempt,
  formatTime,
  running,
  errorText,
  remember,
  keep,
} from './model'
import { Controls } from './Timeline'
import { WorkerMode } from './Astra'
import { ProviderEvidence, nodeProvider, laneSummary } from './providerEvidence'
import { PreferencesPanel } from './Preferences'
import { SwarmMap, useVisible } from './SwarmMap'
import { ActivityInspector, Description, InspectorDivider } from './ActivityInspector'
import { Roadmap } from './Roadmap'
import { frame, type Step, active, attention, title, tone, phase, clusters, elapsed, workerSignal } from './swarm'

function Mode({ attempt, task }: { attempt?: Attempt; task: Task }) {
  const mode = attempt?.resolvedMode ?? task.resolvedMode
  if (!mode || ['verification', 'coordinator'].includes(task.role)) return null
  return (
    <span>
      {mode === 'persistent'
        ? 'Persistent Astra'
        : (attempt ? attempt.effort === 'ultra' : task.ultra) ? 'Astra Ultra' : 'Standard Astra' + (attempt?.effort ? ' · ' + attempt.effort : '')}
    </span>
  )
}

interface Inventory {
  files: { path: string; bytes: number; recover: boolean }[]
  stopped: boolean
}

export function Files({ task, ctx }: { task: Task; ctx: Context }) {
  if (task.project!==ctx.project.id || ctx.project.denied?.includes('read') || task.denied?.includes('read')
    || ctx.state.settings?.some(s=>s.id==='global' && s.denied?.includes('read'))) return null
  return <WorkerFiles task={task} ctx={ctx} key={JSON.stringify([task.id,task.revision,task.status,ctx.project.permission])}/>
}

function WorkerFiles({ task, ctx }: { task: Task; ctx: Context }) {
  const [media, show] = useState<{ path: string; url: string }>()
  const [inventory, list] = useState<Inventory>()
  const [pending, set] = useState(false)
  const [note, report] = useState('')
  async function inspect(save: string | null = null, preview?: string) {
    set(true)
    show(undefined)
    report('')
    try {
      const args = { project: task.project, task: task.id, save }
      if (preview) {
        const url = await invoke<string>('worker_files', { ...args, preview })
        if (
          !/^data:(image\/(png|jpeg|webp|gif)|audio\/(wav|ogg|mpeg|flac)|video\/(mp4|webm|x-matroska|quicktime|x-msvideo));base64,/.test(
            url,
          )
        )
          throw Error('Unsupported preview')
        show({ path: preview, url })
      } else if (save) {
        const result = await invoke<string | null>('worker_files', args)
        if (result) report('Saved an unverified copy to ' + result)
      } else list(await invoke<Inventory>('worker_files', args))
    } catch (e) {
      if (!preview) list(undefined)
      report(errorText(e))
    } finally {
      set(false)
    }
  }
  return (
    <details
      className="sw-files"
      onToggle={(e) => {
        if (e.currentTarget.open && !inventory && !pending) void inspect()
      }}
    >
      <summary>Working files</summary>
      <small>Isolated worker copy · unverified</small>
      <code>{task.tree?.replace(/^\\\\\?\\/, '')}</code>
      <button disabled={pending} onClick={() => inspect()}>
        {pending ? 'Working…' : 'Refresh files'}
      </button>
      {inventory && (
        <>
          <p>
            {!inventory.files.length
              ? 'No changed files found in this assignment.'
              : inventory.stopped
                ? 'Unverified media can be copied outside your projects. Check it before opening.'
                : 'Files may still change. Copies are available after the worker stops.'}
          </p>
          <ul>
            {inventory.files.map((f) => (
              <li key={f.path}>
                {f.path} · {f.bytes.toLocaleString()} bytes
                {f.recover && (
                  <div>
                    {f.bytes <= 12 * 1024 * 1024 &&
                      /\.(?:png|jpe?g|gif|webp|wav|mp3|flac|ogg|webm|mp4|mkv|avi|mov)$/i.test(
                        f.path,
                      ) && (
                        <button
                          disabled={pending}
                          onClick={() =>
                            media?.path === f.path ? show(undefined) : void inspect(null, f.path)
                          }
                        >
                          {media?.path === f.path ? 'Close preview' : 'Preview'}
                        </button>
                      )}
                    <button disabled={pending} onClick={() => inspect(f.path)}>
                      Save unverified copy…
                    </button>
                    {media?.path === f.path && task.project===ctx.project.id && (
                      <AssetReview ctx={ctx} source={{name:f.path,url:media.url,origin:'Unverified worker '+task.id}} />
                    )}
                  </div>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
      {note && <p role="status">{note}</p>}
    </details>
  )
}
function LastAction({
  task,
  run,
  attempts,
  ctx,
  diagnostics,
}: {
  task: Task
  run: Run
  attempts: Attempt[]
  ctx: Context
  diagnostics: Props['diagnostics']
}) {
  const { state } = ctx
  const attempt = attempts.at(-1)
  const event = state.activity.filter((a) => a.task === task.id && a.run === task.run).at(-1)
  const mail = state.inbox.filter((a) => a.task === task.id && a.run === task.run)
  const latest = attempt?.text?.trim().split('\n').filter(Boolean).at(-1)
  return (
    <>
      <div className="sw-meta">
        {attempt?.providerLane ? (
          <ProviderEvidence attempt={attempt} />
        ) : (
          <>
            {attempt?.model && <span>{attempt.model}</span>}
            <Mode attempt={attempt} task={task} />
          </>
        )}
        {attempt && Number.isFinite(attempt.at) && (
          <span>
            Attempt elapsed{' '}
            {elapsed(
              (active(attempt.status)
                ? Date.now()
                : (attempt.ended ?? attempt.updated ?? attempt.at)) - attempt.at,
            )}
          </span>
        )}
      </div>
      <SwarmUsage ctx={ctx} run={run} task={task} rows={attempts} />
      {attempt?.workload && (
        <div className="sw-note">
          <small>Last measurement · {formatTime(attempt.workload.observed)}</small>
          {attempt.workload.lastOutputGrowthMs != null && (
            <small>
              Last assigned output growth · {elapsed(attempt.workload.lastOutputGrowthMs)} into the
              process
            </small>
          )}
          <p>
            {attempt.workload.progress || 'No recent progress signal'} ·{' '}
            {attempt.workload.written == null ? 'Write count unavailable' : attempt.workload.written.toLocaleString() + ' bytes written'}
            {attempt.workload.processes != null && ' · ' + attempt.workload.processes + ' processes'}
          </p>
          {attempt.workload.frame != null && attempt.workload.frames != null && (
            <small>{attempt.workload.frame} of {attempt.workload.frames} assigned frame files present · Not yet verified</small>
          )}
          {attempt.workload.progress === 'CPU activity only' && (
            <small>CPU use alone cannot confirm a render is progressing.</small>
          )}
        </div>
      )}
      {ctx.askSide && (
        <button
          onClick={() =>
            ctx.askSide?.(task.run, task.id, undefined, {
              attempt: attempt?.id,
            })
          }
        >
          Ask about this worker
        </button>
      )}
      {task.paths?.length > 0 && (
        <button onClick={() => ctx.follow(task.run, 'check', { task: task.id })}>
          View deliverables
        </button>
      )}
      {attempts.length > 1 && (
        <details>
          <summary>Compare attempts · {attempts.length}</summary>
          {attempts.map((a, i) => (
            <button key={a.id ?? i} onClick={() => diagnostics(task.id, a.id)}>
              #{i + 1} · {phase(a.status ?? 'unknown')} · {formatTime(a.at)} ·{' '}
              {laneSummary(a) && laneSummary(a) + ' · '}
              {attemptCost(a)}
            </button>
          ))}
        </details>
      )}
      {task.role === 'implementer' && task.tree && (
        <Files ctx={ctx} key={task.id + task.status + task.revision} task={task} />
      )}

      {task.reason && (
        <p className={attention(task.status) ? 'sw-problem' : ''}>
          {budgetReason(
            task.reason,
            state.settings.find((s) => s.id === 'global'),
            state.runs.find((r) => r.id === task.run)?.background,
          )}
        </p>
      )}
      {task.capacityAt && task.capacityAt > Date.now() && (
        <p>Recheck {formatTime(task.capacityAt)}</p>
      )}
      {(latest || event) && (
        <div className="sw-note">
          <small>
            {latest ? 'Latest output' : event?.label} ·{' '}
            {formatTime(latest ? (attempt?.updated ?? attempt?.at ?? 0) : event!.at)}
          </small>
          <Description text={latest ?? event?.text ?? ''} label="latest output" />
        </div>
      )}
      {mail.length > 0 && (
        <details>
          <summary>Messages and handoffs · {mail.length}</summary>
          {mail.map((m) => (
            <p key={m.id}>
              {m.from === 'user' ? 'Correction' : 'Handoff'} · {String(m.status)}
              <br />
              {String(m.text ?? '')}
            </p>
          ))}
        </details>
      )}
    </>
  )
}

type Props = {
  ctx: Context
  run: Run
  diagnostics: (task?: string, attempt?: string) => void
  initial?: string
  initialAttempt?: string
  autoPlay?: boolean
  pin: (worker?: string) => void
}
export function Explorer({ ctx, run, diagnostics, autoPlay, pin, initial, initialAttempt }: Props) {
  const { state } = ctx
  const archived = state.chats.some(c => c.id === run.chat && c.archived)
  const all = useMemo(
    () => state.tasks.filter((t) => t.run === run.id && t.project === run.project &&
      (!t.chat || t.chat === run.chat) && (t.branch == null || t.branch === run.branch)),
    [state.tasks, run.id, run.project, run.chat, run.branch],
  )
  const mail = useMemo(() => state.inbox.filter((m) => m.run === run.id &&
    (!m.project || m.project === run.project) && (!m.chat || m.chat === run.chat) &&
    (m.branch == null || m.branch === run.branch)), [state.inbox, run.id, run.project, run.chat, run.branch])
  const [selected, pick] = useState(initial ?? '')
  const [width, resize] = useState(() => remember('activity.width', 39))
  const [expanded, setExpanded] = useState(false)
  const { host, visible, reduced } = useVisible()
  useEffect(() => pick(initial ?? ''), [initial])
  const [list, toggleList] = useState(() => remember('activity.list', false))
  const [paused, pause] = useState(() => remember('activity.still', false))
  const [costs, showCosts] = useState(() => remember('activity.costs', false))
  const accounting = useMemo(
    () => swarmAccounting(state.attempts, run),
    [state.attempts, run.id, run.project, run.chat, run.branch],
  )
  const [steps, load] = useState<Step[]>([])
  const [replay, setReplay] = useState(!!autoPlay)
  const [index, jump] = useState(0)
  const [playing, play] = useState(false)
  const [speed, setSpeed] = useState(() => remember('activity.speed', 1))
  const [error, setError] = useState('')
  const [now, tick] = useState(Date.now)
  const busy = !archived && running(run.status)
  useEffect(() => {
    if (!busy || !visible) return
    tick(Date.now())
    const timer = setInterval(() => {
      if (!document.hidden) tick(Date.now())
    }, 1000)
    return () => clearInterval(timer)
  }, [busy, visible])
  useEffect(() => {
    if (!replay || busy) {
      if (busy) setReplay(false)
      return
    }
    let stale = false
    setError('')
    load([])
    jump(0)
    void invoke<Step[]>('swarm_history', { run: run.id })
      .then((data) => {
        if (stale) return
        if (!data?.length) {
          setError('This run has no recorded transitions.')
          return
        }
        load(data)
        play(data.length > 1 && !window.matchMedia?.('(prefers-reduced-motion: reduce)').matches)
      })
      .catch((e) => {
        if (!stale) setError(errorText(e))
      })
    return () => {
      stale = true
    }
  }, [run.id, run.revision, run.permission, run.branch, replay, busy])
  useEffect(() => {
    if (!playing || !replay || busy || !visible || expanded) return
    if (index >= steps.length - 1) {
      play(false)
      return
    }
    const timer = setTimeout(() => jump((i) => i + 1), 1000 / speed)
    return () => clearTimeout(timer)
  }, [index, steps, playing, replay, busy, speed, visible, expanded])
  useEffect(() => {
    if (reduced) play(false)
  }, [reduced])
  const step = replay && !busy ? steps[index] : undefined
  const view = useMemo(
    () => (step ? frame(steps, index, run, all, mail, state.plans) : { tasks: all, run, messages: mail, legacy: false }),
    [step, steps, index, run, all, mail, state.plans],
  )
  const tasks = view.tasks
  const chosen = tasks.find((t) => t.id === selected)
  const group = clusters(tasks).find((g) => g.id === selected && g.members.length > 1)
  const focus = chosen?.id ?? group?.id ?? ''
  const needs = tasks.filter((t) => chosen?.dependencies?.includes(t.id))
  const unlocks = tasks.filter((t) => t.dependencies?.includes(chosen?.id ?? ''))
  const issues = tasks.filter((t) => attention(t.status))
  const live = tasks.filter((t) => active(t.status))
  const project = state.projects.find((p) => p.id === run.project)
  const local =
    run.chat === ctx.scope.chat &&
    run.project === ctx.scope.project &&
    run.branch === ctx.scope.branch
  const done = tasks.filter((t) => t.status === 'completed').length
  const end = step?.at ?? (busy ? now : (run.updated ?? run.at))
  const subtitle = step && (step.kind === 'tasks' ? tasks.find((t) => t.id === step.id) : undefined)
  const canMessage =
    chosen &&
    local &&
    ['assistant', 'researcher', 'planner', 'implementer'].includes(chosen.role) &&
    !['cancelled', 'completed'].includes(chosen.status) &&
    ['queued', 'working', 'redirecting'].includes(run.status)
  function seek(n: number) {
    play(false)
    jump(n)
  }
  function select(key: string) {
    pin(replay || key.startsWith('group:') ? undefined : key)
    pick(key)
    if (replay) play(false)
    // In a stacked dock a selection can put the entire inspector below the viewport.
    // Only move on an explicit choice, never on a new report or replay frame.
    const panel = host.current
    if (!expanded && panel?.clientWidth && panel.clientWidth <= 785) {
      const holder = panel.querySelector<HTMLElement>('.sw-holder')
      holder?.querySelector<HTMLElement>('.sw-sticky h3')?.focus({ preventScroll: true })
      holder?.scrollIntoView?.({ block: 'start' })
    }
  }
  function row(t: Task) {
    const provider = replay ? '' : nodeProvider([t], accounting.byTask)
    const signal = replay ? '' : workerSignal(t, tasks, accounting.byTask.get(t.id)?.at(-1))
    const cost = costs && !replay ? accounting.cost([t]) : ''
    return (
      <button
        aria-label={[title(t) + ' ' + phase(t.status), provider, cost].filter(Boolean).join(' · ')}
        aria-description={signal || undefined}
        className={'sw-item ' + (focus === t.id ? 'selected' : '')}
        aria-pressed={focus === t.id}
        key={t.id}
        onClick={() => select(t.id)}
      >
        <i className={'sw-dot ' + tone(t.status, t.role)} />
        <span>{title(t)}{provider && <small> · {provider}</small>}</span>
        <small>
          {phase(t.status)}
          {signal && ' · ' + signal}
          {cost && ' · ' + cost}
        </small>
      </button>
    )
  }
  function links(items: Task[], label: string) {
    return (
      items.length > 0 && (
        <div className="sw-links">
          <small>{label}</small>
          {items.map((t) => (
            <button key={t.id} aria-label={label + ' ' + title(t)} onClick={() => select(t.id)}>
              <i className={'sw-dot ' + tone(t.status, t.role)} />
              {title(t)}
            </button>
          ))}
        </div>
      )
    )
  }
  function switchFocus() {
    const main = host.current?.querySelector<HTMLElement>('.sw-main')
    if (!main || expanded) return
    const fromMap = main.contains(document.activeElement)
    const destination = fromMap
      ? host.current?.querySelector<HTMLElement>('.sw-holder .sw-sticky h3')
      : main.querySelector<HTMLButtonElement>('button[aria-pressed="true"]') ?? main.querySelector('button')
    destination?.focus({preventScroll:true})
    destination?.scrollIntoView?.({block:'nearest',inline:'nearest'})
  }
  return (
    <div className="sw-work" ref={host} onKeyDown={(e)=>{
      if(e.key==='F6' && !e.altKey && !e.ctrlKey && !e.metaKey && !expanded) {
        e.preventDefault()
        switchFocus()
      }
    }}>
      <div className="sw-bar">
        <span className="sw-count">
          {done} of {tasks.length} done
          {live.length > 0 ? ' · ' + live.length + ' active' : ''}
        </span>
        {issues.length > 0 && (
          <button className="sw-problem" onClick={() => select(issues[0].id)}>
            {issues.length} {issues.length === 1 ? 'needs' : 'need'} attention
          </button>
        )}
        <span className="grow" />
        {!replay && accounting.summary.reported > 0 && (
          <button
            className="sw-credit-toggle"
            aria-pressed={costs}
            aria-label="Show credit estimates on workers"
            aria-description={creditLabel(accounting.summary) + ' · Standard Astra equivalent'}
            title="Toggle estimates on workers · Standard Astra equivalents only"
            onClick={() => {
              keep('activity.costs', !costs)
              showCosts(!costs)
            }}
          >
            {creditLabel(accounting.summary)}
            {accounting.summary.last > 0 && <small>Updated {formatTime(accounting.summary.last)}</small>}
          </button>
        )}
        {!busy && (
          <button
            className="sw-replay"
            aria-pressed={replay}
            onClick={() => {
              load([])
              play(false)
              pin()
              setReplay(!replay)
              pick('')
            }}
          >
            <RotateCcw />
            {replay ? 'Exit replay' : 'Replay'}
          </button>
        )}
        <button
          className="icon"
          title={list ? 'Show swarm map' : 'Show worker list'}
          aria-label={list ? 'Show swarm map' : 'Show worker list'}
          onClick={() => {
            keep('activity.list', !list)
            toggleList(!list)
          }}
        >
          {list ? <Waypoints /> : <List />}
        </button>
        {!list && (
          <button
            className="icon"
            aria-label={paused ? 'Resume map motion' : 'Pause map motion'}
            title={paused ? 'Resume map motion' : 'Pause map motion'}
            aria-pressed={paused}
            onClick={() => {
              keep('activity.still', !paused)
              pause(!paused)
            }}
          >
            <Waves />
          </button>
        )}
      </div>
      {!replay && local && !archived && <TeamMessage key={run.id} ctx={ctx} run={run} tasks={all} />}
      {replay &&
        (step ? (
          <div className="sw-play">
            <div className="sw-bar">
              <button
                className="icon"
                aria-label="Previous transition"
                disabled={!index}
                onClick={() => seek(index - 1)}
              >
                <ArrowLeft />
              </button>
              <button
                className="icon"
                aria-label={playing ? 'Pause playback' : 'Play transitions'}
                onClick={() => {
                  if (index === steps.length - 1) jump(0)
                  play(!playing)
                }}
              >
                {playing ? <Pause /> : <Play />}
              </button>
              <button
                className="icon"
                aria-label="Next transition"
                disabled={index === steps.length - 1}
                onClick={() => seek(index + 1)}
              >
                <ArrowRight />
              </button>
              <input
                className="grow"
                type="range"
                min={0}
                max={steps.length - 1}
                aria-label="Playback position"
                value={index}
                onChange={(e) => seek(+e.target.value)}
              />
              <span>
                {index + 1} / {steps.length}
              </span>
              <select
                aria-label="Playback speed"
                value={speed}
                onChange={(e) => {
                  setSpeed(Number(e.target.value))
                  keep('activity.speed', Number(e.target.value))
                }}
              >
                {[0.25, 0.5, 1, 2, 4, 8].map((n) => (
                  <option value={n} key={n}>
                    {n}×
                  </option>
                ))}
              </select>
            </div>
            <small>
              {formatTime(step.at)} ·{' '}
              {subtitle
                ? title(subtitle)
                : step.kind === 'inbox'
                  ? 'Handoff'
                  : step.kind === 'tasks'
                    ? 'Worker'
                    : step.kind === 'plans' ? 'Plan' : 'Run'}{' '}
              · {phase(step.status || 'removed')}
              {view.legacy && ' · Current worker labels. No recorded plan.'}
            </small>
          </div>
        ) : (
          <p role="status">{error || 'Opening recorded transitions…'}</p>
        ))}
      {archived && !replay && <Roadmap ctx={ctx} run={run} history />}
      {((!replay && !archived) || step) && (
        <div className="sw-layout" style={{ '--inspector-width': width + '%' } as CSSProperties}>
          <div className="sw-main" role="group" aria-label="Workers" aria-keyshortcuts="F6">
            {list ? (
              <div className="sw-roster">
                <button className="sw-item" onClick={() => select('')}>
                  <i className={'sw-dot ' + tone(view.run.status)} />
                  <span>Local scheduler</span>
                  <small>No model</small>
                </button>
                {tasks.map(row)}
              </div>
            ) : (
              <div className="sw-scroll">
                <SwarmMap
                  tasks={tasks}
                  run={view.run}
                  messages={view.messages}
                  signal={replay ? undefined : t => workerSignal(t, tasks, accounting.byTask.get(t.id)?.at(-1))}
                  recent={
                    step
                      ? undefined
                      : accounting.attempts
                          .filter(
                            (a) =>
                              a.run === run.id &&
                              active(a.status) &&
                              a.text &&
                              now - (a.updated ?? a.at) < 3500,
                          )
                          .map((a) => a.task)
                  }
                  selected={focus}
                  choose={select}
                  paused={paused || expanded}
                  replay={replay}
                  cost={costs && !replay ? accounting.cost : undefined}
                  provider={(members) => nodeProvider(members, accounting.byTask)}
                />
              </div>
            )}
          </div>
          <InspectorDivider width={width} resize={resize} />
          <ActivityInspector
            ctx={ctx}
            initialAttempt={initialAttempt}
            attempts={accounting.attempts}
            run={run}
            workers={tasks}
            task={chosen}
            group={group?.name}
            focus={focus}
            status={chosen?.status ?? group?.status ?? view.run.status}
            select={select}
            replay={!!step}
            duration={end - run.at}
            onExpand={setExpanded}
            files={<InspectorFiles ctx={ctx} run={run} workers={chosen ? [chosen] : tasks} />}
          >
            {group ? (
              <div className="sw-roster">{group.members.map(row)}</div>
            ) : chosen ? (
              <>
                {chosen.specialty && (
                  <small>
                    {chosen.role === 'implementer' ? 'Worker' : chosen.role} {chosen.number || ''}
                  </small>
                )}
                {!step && (
                  <LastAction key={chosen.id} task={chosen} ctx={ctx} diagnostics={diagnostics}
                    run={run} attempts={accounting.byTask.get(chosen.id) ?? []} />
                )}
                {chosen.status === 'queued' && needs.some((t) => t.status !== 'completed') && (
                  <p>
                    Waiting on{' '}
                    {needs
                      .filter((t) => t.status !== 'completed')
                      .map(title)
                      .join(', ')}
                  </p>
                )}
                {links(needs, 'Requires')}
                {links(unlocks, 'Needed by')}
                {step ? (
                  <p>Recorded states only. Select Exit replay for current files and controls.</p>
                ) : (
                  <>
                    <div className="sw-actions">
                      <Controls ctx={ctx} run={run} task={chosen.id} status={chosen.status} onReviewRoutes={() => select('')} />
                      {canMessage && (
                        <button onClick={() => ctx.direct(chosen.id)}>Message worker</button>
                      )}
                      {!local && (
                        <button onClick={() => ctx.follow(run.id, 'continue')}>Open chat</button>
                      )}
                    </div>
                    {!!chosen.objective && (
                      <Description text={chosen.objective} label="assignment" />
                    )}
                    {!!chosen.paths?.length && (
                      <details open={chosen.paths.length < 4}>
                        <summary>Assigned files · {chosen.paths.length}</summary>
                        {chosen.paths.map((p) => (
                          <code key={p}>{p}</code>
                        ))}
                      </details>
                    )}
                    <details>
                      <summary>Worker settings</summary>
                      <WorkerMode ctx={ctx} task={chosen} />
                      {local && <PreferencesPanel ctx={ctx} task={chosen} />}
                    </details>
                  </>
                )}
              </>
            ) : (
              <>
                <small>
                  {project?.name} · {formatTime(run.at)}
                </small>
                {!step && <p>
                  {accounting.attempts.length > 0 && <><strong>{workSummary(accounting.attempts)}</strong><br /></>}
                  The local scheduler tracks progress without calling a model.
                </p>}
                {!step && <Description text={run.objective} label="request" />}
                {step && <p>Recorded states only. Exit replay for current details.</p>}
                {!step && (
                  <>
                    {!replay && !archived && run.editing && !run.commit &&
                      <EditRoutes ctx={ctx} run={run} tasks={all} attempts={accounting.byTask} select={select} />}
                    <SwarmUsage ctx={ctx} run={run} rows={accounting.attempts} />
                    {run.editing && project?.root && (
                      <details className="sw-files">
                        <summary>Selected delivery folder</summary>
                        <p>
                          {run.commit && run.technical === 'verified'
                            ? 'Verified changes applied to this project.'
                            : 'A delivery has not been confirmed for this revision.'}
                        </p>
                        <code>{project.root.replace(/^\\\\\?\\/, '')}</code>
                        <p>
                          Workers use isolated copies. Select a worker to inspect its working files.
                        </p>
                      </details>
                    )}
                    <p>
                      {budgetReason(
                        run.reason,
                        state.settings.find((s) => s.id === 'global'),
                        run.background,
                      )}
                    </p>
                    <Controls ctx={ctx} run={run} onReviewRoutes={false} />
                  </>
                )}
                <div className="sw-roster">
                  {[
                    ...issues,
                    ...live,
                    ...tasks.filter((t) => !issues.includes(t) && !live.includes(t)),
                  ].map(row)}
                </div>
                {!step && (
                  <>
                    <button onClick={() => ctx.follow(run.id, 'continue')}>Continue in chat</button>
                    <button onClick={() => ctx.follow(run.id, 'ask')}>Ask about this</button>
                    {run.commit && (
                      <button onClick={() => ctx.follow(run.id, 'review')}>Inspect changes</button>
                    )}
                  </>
                )}
              </>
            )}
            {!step && (
              <button
                className="sw-log"
                onClick={() =>
                  diagnostics(
                    chosen?.id,
                    chosen && accounting.byTask.get(chosen.id)?.at(-1)?.id,
                  )
                }
              >
                Open diagnostics <ArrowRight />
              </button>
            )}
          </ActivityInspector>
        </div>
      )}
    </div>
  )
}
function InspectorFiles({ ctx, run, workers }: { ctx: Context; run: Run; workers: Task[] }) {
  const project = ctx.state.projects.find((p) => p.id === run.project)
  const editing = workers.filter((t) => t.paths?.length || (t.role === 'implementer' && t.tree))
  return (
    <>
      {run.editing && project?.root && (
        <>
          <strong>Delivery folder</strong>
          <code>{project.root.replace(/^\\\\\?\\/, '')}</code>
          <p>
            {run.commit && run.technical === 'verified'
              ? 'Verified changes were applied to this folder.'
              : 'Delivery is unconfirmed. Worker copies remain isolated.'}
          </p>
        </>
      )}
      {editing.length ? (
        editing.map((t) => (
          <section key={t.id}>
            <strong>{title(t)}</strong>
            <small> · {phase(t.status)}</small>
            {t.paths?.length > 0 && (
              <details open={editing.length === 1 || undefined}>
                <summary>Assigned files · {t.paths.length}</summary>
                {t.paths.map((p) => (
                  <code key={p}>{p}</code>
                ))}
              </details>
            )}
            {!!t.patch?.touched?.length && (
              <details>
                <summary>Collected changes · {t.patch.touched.length}</summary>
                {t.patch.touched.map((p) => (
                  <code key={p}>{p}</code>
                ))}
              </details>
            )}
            {t.role === 'implementer' && t.tree && (
              <Files ctx={ctx} key={t.id + t.status + t.revision} task={t} />
            )}
          </section>
        ))
      ) : (
        <p>No files assigned to this selection.</p>
      )}
      {run.editing && (
        <button
          onClick={() =>
            ctx.follow(run.id, 'check', { task: workers.length === 1 ? workers[0].id : undefined })
          }
        >
          Inspect verification
        </button>
      )}
    </>
  )
}
