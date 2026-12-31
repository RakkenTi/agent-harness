import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type CSSProperties,
} from 'react'
import { createPortal } from 'react-dom'
import { ArrowLeft, Maximize2, Minimize2, Pin, PinOff, SlidersHorizontal } from 'lucide-react'
import type { Context } from './App'
import { formatTime, keep, remember, type Attempt, type Run, type Task } from './model'
import { elapsed, phase, title, tone } from './swarm'
import { localStep, summarize } from './usage'
import { creditLabel } from './SwarmCosts'
import { tokenReport } from './UsageBreakdown'
import { UsageSummary } from './UsageSummary'
import { inRun, checkTitle } from './verificationState'
import { WorkLog } from './WorkLog'
import { Tool } from './ui'
import { sanitized } from './Diagnostics'
import { ProviderEvidence, laneSummary } from './providerEvidence'

export function Description({ text, label }: { text: string; label: string }) {
  const [expanded, show] = useState(false)
  const id = useId()
  const long = text.length > 240 || text.split('\n').length > 5
  const limit = Math.min(240, text.split('\n').slice(0, 5).join('\n').length)
  return (
    <>
      <p id={id} className="sw-description">
        {long && !expanded ? text.slice(0, limit).trimEnd() + '…' : text}
      </p>
      {long && (
        <button
          className="sw-link"
          aria-controls={id}
          aria-expanded={expanded}
          onClick={() => show(!expanded)}
        >
          {expanded ? 'Collapse ' : 'Expand '}
          {label}
        </button>
      )}
    </>
  )
}

export function InspectorDivider({
  width,
  resize,
}: {
  width: number
  resize: (n: number) => void
}) {
  const drag = useRef<{ x: number; width: number; total: number } | undefined>(undefined)
  function adjust(n: number) {
    const value = Math.round(Math.min(58, Math.max(28, n)))
    resize(value)
  }
  function save(n: number) {
    const value = Math.round(Math.min(58, Math.max(28, n)))
    resize(value)
    keep('activity.width', value)
  }
  return (
    <div
      className="sw-split"
      tabIndex={0}
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize inspector"
      aria-valuenow={width}
      aria-valuemin={28}
      aria-valuemax={58}
      aria-valuetext={width + '% inspector width'}
      title="Drag to resize or use the arrow keys. Double-click to reset."
      onDoubleClick={() => save(39)}
      onKeyDown={(e) => {
        const key = e.key
        if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(key)) return
        e.preventDefault()
        save(key === 'Home' ? 28 : key === 'End' ? 58 : width + (key === 'ArrowLeft' ? 2 : -2))
      }}
      onPointerDown={(e) => {
        const total = e.currentTarget.parentElement?.clientWidth
        if (!total || e.button !== 0) return
        e.currentTarget.setPointerCapture(e.pointerId)
        drag.current = { x: e.clientX, width, total }
      }}
      onPointerMove={(e) => {
        const d = drag.current
        if (d) adjust(d.width + ((d.x - e.clientX) * 100) / d.total)
      }}
      onPointerUp={(e) => {
        const d = drag.current
        if (d) save(d.width + ((d.x - e.clientX) * 100) / d.total)
        drag.current = undefined
      }}
      onLostPointerCapture={() => {
        drag.current = undefined
      }}
      onPointerCancel={() => {
        if (drag.current) resize(drag.current.width)
        drag.current = undefined
      }}
    />
  )
}

function Compare({
  rows,
  workers,
  choose,
  unpin,
  attempts,
}: {
  rows: Task[]
  workers: Task[]
  choose: (id: string) => void
  unpin: () => void
  attempts: Attempt[]
}) {
  return (
    <section className="sw-compare" aria-label="Worker comparison">
      <div className="sw-line">
        <strong>{rows.length > 1 ? 'Worker comparison' : 'Pinned worker'}</strong>
        <button className="sw-link" onClick={unpin}>
          Unpin
        </button>
      </div>
      <div className="sw-pair">
        {rows.map((t, i) => {
          const matching = attempts.filter((a) => a.task === t.id)
          const latest = matching.at(-1)
          const usage = summarize(matching)
          const waiting = workers.filter(
            (w) => t.dependencies?.includes(w.id) && w.status !== 'completed',
          )
          return (
            <div key={t.id}>
              <small>{i === 0 ? 'Pinned' : 'Selected'}</small>
              <button className="sw-link" onClick={() => choose(t.id)}>
                {title(t)}
              </button>
              <span>{phase(t.status)}</span>
              {latest && laneSummary(latest) && <small>{laneSummary(latest)}</small>}
              <span>
                {waiting.length
                  ? 'Waiting on ' + waiting.map(title).join(', ')
                  : t.paths?.join(', ') || t.role}
              </span>
              <small>
                {matching.length} attempts{matching.length > 0 && ' · ' + tokenReport(usage)}
              </small>
              {usage.modelSteps > 0 && <small>{creditLabel(usage)}</small>}
              {usage.last > 0 && <small>Last report · {formatTime(usage.last)}</small>}
              {latest?.workload?.progress && (
                <small>
                  {latest.workload.progress} · {formatTime(latest.workload.observed)}
                </small>
              )}
            </div>
          )
        })}
      </div>
      {rows.length === 1 && <small>Select another worker to compare.</small>}
    </section>
  )
}

function Technical({
  ctx,
  run,
  attempts,
  task,
  initialAttempt,
}: {
  ctx: Context
  run: Run
  attempts: Attempt[]
  task?: Task
  initialAttempt?: string
}) {
  const rows = [...attempts].reverse()
  const latest = rows[0]?.id
  const matched = initialAttempt && rows.find(a => a.id === initialAttempt)
  if (matched) rows.sort((a, b) => Number(b === matched) - Number(a === matched))
  const checks = (ctx.state.evidence ?? []).filter(inRun(run))
  return (
    <>
      <p>
        Plan revision {run.revision}
        {task && ' · Worker revision ' + task.revision}
      </p>
      <code>Run · {run.id}</code>
      {task && <code>Worker · {task.worker}</code>}
      {run.testedTree && <code>Tested tree · {run.testedTree}</code>}
      {run.commit && <code>Commit · {run.commit}</code>}
      {task?.modeReason && <p>{task.modeReason}</p>}
      {!attempts.length && <p>No attempt recorded.</p>}
      {initialAttempt && !matched && <p>Linked attempt unavailable. No attempt was substituted.</p>}
      {rows.map((a, i) => (
        <details key={a.id} open={initialAttempt ? a === matched : i === 0 || undefined}>
          <summary>
            {a === matched && (a.id === latest ? 'Linked attempt · ' : 'Earlier attempt · ')}
            {a.role} · {formatTime(a.at)} · {phase(a.status)}
          </summary>
          <code>Attempt · {a.id}</code>
          {a === matched && a.id !== latest && <small>Historical report. The worker status above is current.</small>}
          {checks.filter(e => e.task === a.task && (e.attempt === a.id || e.lastReuseAttempt === a.id)).map(e => (
            <button key={e.id} onClick={() => ctx.follow(run.id, 'check', {
              evidence:e.id, attempt:a.id, task:a.task,
            })}>
              {e.lastReuseAttempt === a.id ? 'Reused check' : 'Check'} · {checkTitle(String(e.kind))}
            </button>
          ))}
          {ctx.askSide && <button onClick={() => ctx.askSide?.(run.id, a.task, undefined, {attempt:a.id})}>
            Ask about this attempt
          </button>}
          {localStep(a) ? (
            <p>Local step · No model call</p>
          ) : (
            <>
              {a.providerLane ? (
                <>
                  <ProviderEvidence attempt={a} />
                  <small>{a.runtimeSandbox || 'Sandbox unavailable'}</small>
                </>
              ) : (
                <p>
                  {a.runtimeModel || a.model} · {a.runtimeSelector || 'Native mode unconfirmed'} ·{' '}
                  {a.runtimeSandbox || 'Sandbox unavailable'}
                </p>
              )}
              <code>Thread · {a.thread || 'Unavailable'}</code>
              {a.runtimeTurn && <code>Turn · {a.runtimeTurn}</code>}
            </>
          )}
          <p>
            PID {a.pid ?? 'unknown'} · Exit code {a.exitCode ?? 'unknown'}
          </p>
          {a.usage && <pre>{JSON.stringify(a.usage, null, 2)}</pre>}
          {!!a.reason && <p>{sanitized(a.reason)}</p>}
          <button
            onClick={() => ctx.follow(run.id, 'diagnostics', { task: a.task, attempt: a.id })}
          >
            Diagnose attempt
          </button>
        </details>
      ))}
    </>
  )
}

const tabs = ['Overview', 'Timeline', 'Files', 'Usage', 'Technical details'] as const
type Tab = (typeof tabs)[number]
type Props = {
  ctx: Context
  initialAttempt?: string
  attempts: Attempt[]
  run: Run
  workers: Task[]
  task?: Task
  group?: string
  status: string
  replay: boolean
  duration: number
  select: (id: string) => void
  focus: string
  children: ReactNode
  files: ReactNode
  onExpand: (expanded: boolean) => void
}
export function ActivityInspector({
  ctx,
  initialAttempt,
  attempts,
  run,
  workers,
  task,
  group,
  status,
  replay,
  duration,
  select,
  focus,
  children,
  files,
  onExpand,
}: Props) {
  const [tab, setTab] = useState<Tab>('Overview')
  const [pinned, pin] = useState('')
  const [settings, showSettings] = useState(false)
  const [scale, setScale] = useState(() => remember('activity.type', 100))
  const [compact, density] = useState(() => remember('activity.compact', false))
  const [full, expand] = useState(false)
  const [target] = useState(() => document.createElement('div'))
  const modal = useRef<HTMLDialogElement>(null)
  const holder = useRef<HTMLDivElement>(null)
  const toggle = useRef<HTMLButtonElement>(null)
  const body = useRef<HTMLDivElement>(null)
  const id = useId()
  const showTabs = !replay && !group
  const section = showTabs ? tab : 'Overview'
  const pair = workers.find((t) => t.id === pinned)
  const scoped = task ? attempts.filter((a) => a.task === task.id) : attempts
  const offsets = useRef(new Map<string, number>())
  const key = [focus, section, replay].join('/')
  useLayoutEffect(() => {
    const node = body.current!
    node.scrollTop = offsets.current.get(key) ?? 0
  }, [key])
  // Keep media, open disclosures and the reading position when moving into the top layer.
  useLayoutEffect(() => {
    const dialog = modal.current!
    const destination = full ? dialog : holder.current!
    const position = body.current?.scrollTop ?? 0
    destination.appendChild(target)
    if (full) dialog.showModal?.()
    else if (dialog.open) dialog.close()
    if (body.current) body.current.scrollTop = position
    if (full || toggle.current?.dataset.restoring) toggle.current?.focus()
    return () => {
      if (dialog.open) dialog.close()
    }
  }, [full, target])
  useEffect(() => {
    onExpand(full)
  }, [full, onExpand])
  useEffect(() => () => onExpand(false), [onExpand])
  useEffect(() => {
    if (!showTabs) setTab('Overview')
    else if (initialAttempt) setTab('Technical details')
  }, [showTabs, initialAttempt])
  const heading = task ? title(task) : (group ?? (run.mode === 'swarm' ? 'Swarm' : 'Run overview'))
  function maximize() {
    if (toggle.current) toggle.current.dataset.restoring = 'yes'
    expand(!full)
  }
  return (
    <>
      <div className="sw-holder" ref={holder} />
      <dialog
        ref={modal}
        className="sw-full"
        aria-label="Expanded inspector"
        onCancel={(e) => {
          e.preventDefault()
          e.stopPropagation()
          expand(false)
        }}
      />
      {createPortal(
        <div
          aria-label="Selection details"
          aria-keyshortcuts={full ? undefined : 'F6'}
          role="region"
          className={'sw-inspect' + (compact ? ' compact' : '')}
          style={{ '--reading': scale / 100 + 'rem' } as CSSProperties}
        >
          <div className="sw-sticky">
            <div className="sw-line">
              {focus && (
                <Tool label="Back to run" onClick={() => select('')}>
                  <ArrowLeft />
                </Tool>
              )}
              <h3 tabIndex={-1} title={heading} aria-live={replay ? 'off' : 'polite'} aria-atomic="true">
                {heading}
              </h3>
              {task && !replay && (
                <Tool
                  label={pair === task ? 'Unpin worker' : 'Pin worker for comparison'}
                  aria-pressed={pair === task}
                  onClick={() => pin(pair === task ? '' : task.id)}
                >
                  {pair === task ? <PinOff /> : <Pin />}
                </Tool>
              )}
              <Tool
                label="Inspector display"
                aria-expanded={settings}
                onClick={() => showSettings(!settings)}
              >
                <SlidersHorizontal />
              </Tool>
              <button
                ref={toggle}
                className="icon"
                aria-label={full ? 'Exit full screen' : 'Full screen inspector'}
                title={full ? 'Exit full screen' : 'Full screen inspector'}
                onClick={maximize}
              >
                {full ? <Minimize2 /> : <Maximize2 />}
              </button>
            </div>
            <div className="sw-state">
              <i className={'sw-dot ' + tone(status, task?.role)} />
              {phase(status)}
              {!task && !group && <span>{elapsed(duration)} elapsed</span>}
              {!full && (
                <button
                  className="sw-link sw-return"
                  title="Switch between workers and the inspector with F6"
                  onClick={() => {
                    const main = holder.current?.closest('.sw-layout')?.querySelector('.sw-main')
                    const current =
                      main?.querySelector<HTMLButtonElement>('button[aria-pressed="true"]') ??
                      main?.querySelector('button')
                    current?.focus({ preventScroll: true })
                    current?.scrollIntoView?.({ block: 'center', inline: 'nearest' })
                  }}
                >
                  Back to workers
                </button>
              )}
              {pair && !replay && pair.id !== task?.id && (
                <button className="sw-link" onClick={() => select(pair.id)}>
                  Pinned · {title(pair)}
                </button>
              )}
            </div>
            {settings && (
              <div className="sw-line sw-display">
                <label>
                  Inspector text
                  <select
                    value={scale}
                    onChange={(e) => {
                      setScale(+e.target.value)
                      keep('activity.type', +e.target.value)
                    }}
                  >
                    {[90, 100, 110, 125, 150].map((v) => (
                      <option key={v} value={v}>
                        {v}%
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  <input
                    type="checkbox"
                    checked={compact}
                    onChange={() => {
                      density(!compact)
                      keep('activity.compact', !compact)
                    }}
                  />{' '}
                  Compact spacing
                </label>
              </div>
            )}
            {showTabs && (
              <div className="sw-aspects" role="tablist" aria-label="Inspector views">
                {tabs.map((name, i) => (
                  <button
                    key={name}
                    id={id + i}
                    role="tab"
                    aria-selected={tab === name}
                    aria-controls={id + '-view'}
                    tabIndex={tab === name ? 0 : -1}
                    onClick={() => setTab(name)}
                    onKeyDown={(e) => {
                      const next = (
                        {
                          ArrowLeft: (i + tabs.length - 1) % tabs.length,
                          ArrowRight: (i + 1) % tabs.length,
                          Home: 0,
                          End: tabs.length - 1,
                        } as Record<string, number>
                      )[e.key]
                      if (next == null) return
                      e.preventDefault()
                      document.getElementById(id + next)?.focus()
                      setTab(tabs[next])
                    }}
                  >
                    {name}
                  </button>
                ))}
              </div>
            )}
          </div>
          <div
            ref={body}
            id={id + '-view'}
            tabIndex={0}
            role={showTabs ? 'tabpanel' : 'region'}
            aria-labelledby={showTabs ? id + tabs.indexOf(section) : undefined}
            aria-label={showTabs ? undefined : 'Selection'}
            className="sw-reading"
            onScroll={(e) => offsets.current.set(key, e.currentTarget.scrollTop)}
          >
            <div key={key}>
              {!replay && pair && section === 'Overview' && (
                <Compare
                  attempts={attempts}
                  rows={task && task !== pair ? [pair, task] : [pair]}
                  workers={workers}
                  choose={select}
                  unpin={() => pin('')}
                />
              )}
              {section === 'Overview' && children}
              {section === 'Timeline' && <WorkLog ctx={ctx} run={run} task={task?.id} />}
              {section === 'Files' && files}
              {section === 'Usage' &&
                (scoped.length ? (
                  <UsageSummary
                    attempts={scoped}
                    state={ctx.state}
                    follow={ctx.follow}
                    selected={task?.id}
                  />
                ) : (
                  <p>No usage recorded for this selection.</p>
                ))}
              {section === 'Technical details' && (
                <Technical ctx={ctx} run={run} task={task} attempts={scoped} initialAttempt={initialAttempt} />
              )}
            </div>
          </div>
        </div>,
        target,
      )}
    </>
  )
}
