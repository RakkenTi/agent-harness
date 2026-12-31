import { useEffect, useRef, useState, type RefObject } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Pause, Play, RefreshCw } from 'lucide-react'
import type { Context } from './App'
import { running, type Run } from './model'
import { phase, title } from './swarm'
import './roadmap.css'

type Sample = {
  seq: number
  at: number
  id: string
  kind: string
  status: string
  label: string
  task?: string
  attempt?: string
  revision?: number
  tool?: string
  ms?: number
  failed?: boolean
  repeated?: boolean
  tokens?: number
  cpuMs?: number
  written?: number
  peakBytes?: number
  vram?: number
  gpu?: number
  frame?: number
  frames?: number
}
type Page = {
  project: string
  chat: string
  branch: string
  run: string
  before: number | null
  events: Sample[]
}
type Props = { ctx: Context; run: Run; task?: string }
export function useVisible(ref: RefObject<HTMLElement | null>) {
  const [visible, show] = useState(!document.hidden)
  useEffect(() => {
    let onscreen = true
    const update = () => show(!document.hidden && onscreen)
    const observer =
      typeof IntersectionObserver === 'undefined'
        ? null
        : new IntersectionObserver(([entry]) => {
            onscreen = entry.isIntersecting
            update()
          })
    if (ref.current) observer?.observe(ref.current)
    document.addEventListener('visibilitychange', update)
    return () => {
      observer?.disconnect()
      document.removeEventListener('visibilitychange', update)
    }
  }, [ref])
  return visible
}

const metrics = [
  ['tokens', 'Reported tokens', 1, ''],
  ['cpuMs', 'CPU time', 1000, ' s'],
  ['peakBytes', 'Peak memory', 1048576, ' MiB'],
  ['written', 'Writes', 1048576, ' MiB'],
  ['gpu', 'GPU', 1, '%'],
  ['vram', 'GPU memory', 1048576, ' MiB'],
] as const

function Signals({ rows }: { rows: Sample[] }) {
  const groups = new Map<string, Sample[]>()
  for (const row of rows) {
    if (!row.attempt || !metrics.some(([field]) => row[field] != null)) continue
    const group = groups.get(row.attempt) ?? []
    group.push(row)
    groups.set(row.attempt, group)
  }
  const attempts = [...groups.keys()].reverse()
  const [choice, choose] = useState('')
  const selected = groups.has(choice) ? choice : attempts[0]
  const samples = groups.get(selected)
  if (!samples) return null
  return (
    <details className="wh-signals">
      <summary>Usage and resources · recorded samples</summary>
      {attempts.length > 1 && (
        <select aria-label="Recorded attempt" value={selected} onChange={(e) => choose(e.target.value)}>
          {attempts.map((id) => (
            <option key={id} value={id}>
              {new Date(groups.get(id)![0].at).toLocaleTimeString()} · {id.slice(0, 8)}
            </option>
          ))}
        </select>
      )}
      <small>One attempt on this page. Gaps have no measurement.</small>
      <div className="wh-plots">
        {metrics.map(([field, name, div, unit]) => {
          const points = samples.filter((s) => s[field] != null && Number.isFinite(s[field]))
          if (!points.length) return null
          const maximum = Math.max(...points.map((s) => s[field]!))
          const high = maximum || 1
          const first = Math.min(...samples.map((s) => s.at))
          const span = Math.max(1, Math.max(...samples.map((s) => s.at)) - first)
          const format = (n: number) =>
            (n / div).toLocaleString(undefined, { maximumFractionDigits: 2 }) + unit
          return (
            <div key={field}>
              <span>{name}</span>
              <b>{format(points[points.length - 1][field]!)}</b>
              <svg
                viewBox="0 0 140 34"
                role="img"
                aria-label={name + ' · ' + points.length + ' samples · maximum ' + format(maximum)}
              >
                {points.map((s) => {
                  const x = 3 + (134 * (s.at - first)) / span,
                    y = 31 - (28 * s[field]!) / high
                  return (
                    <g key={s.seq}>
                      <title>
                        {new Date(s.at).toLocaleTimeString()} · {format(s[field]!)}
                      </title>
                      <path d={'M ' + x + ' 31 V ' + y} />
                      <circle cx={x} cy={y} r="1.7" />
                    </g>
                  )
                })}
              </svg>
            </div>
          )
        })}
      </div>
    </details>
  )
}

export function WorkLog(props: Props) {
  const { ctx, run, task } = props
  const project = ctx.project
  if (
    !project ||
    project.denied?.includes('read') ||
    ctx.state.settings?.some((s) => s.id === 'global' && s.denied?.includes('read')) ||
    ctx.state.tasks.some(
      (t) => t.run === run.id && (!task || t.id === task) && t.denied?.includes('read'),
    ) ||
    project.id !== run.project ||
    run.permission == null ||
    run.permission !== project.permission ||
    !ctx.state.chats.some(
      (c) => c.id === run.chat && c.project === run.project && c.branch === run.branch && !c.archived,
    )
  )
    return <small>Open the original project and branch with current access to read the event log.</small>
  return (
    <LogPage
      key={JSON.stringify([
        run.project,
        run.chat,
        run.branch,
        run.id,
        project.permission,
        project.trusted,
        task,
      ])}
      {...props}
    />
  )
}

function LogPage({ ctx, run, task }: Props) {
  const node = useRef<HTMLDivElement>(null)
  const visible = useVisible(node)
  const [cursors, seek] = useState<(number | null)[]>([null])
  const [retry, refresh] = useState(0)
  const [data, set] = useState<Page>()
  const [error, fail] = useState(false)
  const [position, scrub] = useState<number | null>(null)
  const [playing, play] = useState(false)
  const [reading, hold] = useState(false)
  const scroll = useRef<HTMLOListElement>(null)
  const [speed, change] = useState(1)
  const before = cursors[cursors.length - 1]
  const { project, chat, branch, id } = run
  const latest = useRef(ctx.state.seq)
  latest.current = ctx.state.seq
  const live = running(run.status)
  const paused = position !== null
  useEffect(() => {
    if (!visible || paused || reading) return
    let stopped = false
    let timer: number | undefined
    let last = -1
    const read = async () => {
      if (stopped) return
      try {
        if (latest.current !== last) {
          last = latest.current
          const v = await invoke<Page>('event_history', {
            project,
            chat,
            branch,
            run: id,
            task: task ?? null,
            before,
            limit: 60,
          })
          if (stopped) return
          if (
            v.project !== project ||
            v.chat !== chat ||
            v.branch !== branch ||
            v.run !== id ||
            !Array.isArray(v.events) ||
            v.events.length > 60 ||
            v.events.some((s) => task && s.task !== task)
          )
            throw Error()
          set(v)
          fail(false)
        }
        if (!stopped && live && before === null) timer = window.setTimeout(read, 1800)
      } catch {
        if (!stopped) {
          set(undefined)
          fail(true)
        }
      }
    }
    void read()
    return () => {
      stopped = true
      clearTimeout(timer)
    }
  }, [project, chat, branch, id, task, before, live, visible, retry, paused, reading, run.revision])
  const rows = data?.events.slice().reverse() ?? []
  useEffect(() => {
    const box = scroll.current
    if (box && !reading && before === null && !paused && visible) box.scrollTop = box.scrollHeight
  }, [data, reading, before, paused, visible])
  useEffect(() => {
    if (!visible || !playing || position === null) return
    if (position >= rows.length - 1) {
      play(false)
      return
    }
    const handle = window.setTimeout(() => scrub(position + 1), 1000 / speed)
    return () => window.clearTimeout(handle)
  }, [visible, playing, position, rows.length, speed])
  function move(next: (number | null)[]) {
    play(false)
    scrub(null)
    hold(false)
    seek(next)
    set(undefined)
    fail(false)
  }
  const current = position === null ? rows : rows.slice(0, position + 1)
  const names = new Map(ctx.state.tasks.filter((t) => t.run === id).map((t) => [t.id, title(t)]))
  return (
    <div ref={node} className={'wh-log' + (visible ? '' : ' rm-hidden')}>
      <div className="wh-actions">
        <button disabled={data?.before == null} onClick={() => move([...cursors, data!.before])}>
          Older
        </button>
        <button disabled={cursors.length < 2} onClick={() => move(cursors.slice(0, -1))}>
          Newer
        </button>
        <button
          aria-label="Refresh history"
          onClick={() => {
            move([null])
            refresh((v) => v + 1)
          }}
        >
          <RefreshCw />
          Latest
        </button>
      </div>
      {error ? (
        <p role="alert">History unavailable. Check access, then refresh.</p>
      ) : !data ? (
        <small>Reading recorded events…</small>
      ) : !rows.length ? (
        <small>No matching events on this page.</small>
      ) : (
        <>
          <small>
            {new Date(rows[0].at).toLocaleString()} · {rows.length} events on this page
          </small>
          {rows.length > 1 && (
            <div className="wh-transport">
              <button
                aria-label={playing ? 'Pause replay' : 'Play recorded events'}
                onClick={() => {
                  if (!playing && (position === null || position >= rows.length - 1)) scrub(0)
                  play(!playing)
                }}
              >
                {playing ? <Pause /> : <Play />}
              </button>
              <input
                aria-label="Recorded event"
                type="range"
                min={0}
                max={rows.length - 1}
                value={position ?? rows.length - 1}
                onChange={(e) => {
                  play(false)
                  scrub(Number(e.target.value))
                }}
              />
              <select
                aria-label="Events per second"
                value={speed}
                onChange={(e) => change(Number(e.target.value))}
              >
                {[0.5, 1, 2, 4, 8].map((v) => (
                  <option key={v} value={v}>
                    {v}/s
                  </option>
                ))}
              </select>
            </div>
          )}
          {paused && (
            <small>
              Recorded playback · {current.length} of {rows.length} · Only this log is replaying.
            </small>
          )}
          <Signals rows={current} />
          {reading && !paused && (
            <button onClick={() => move([null])}>Reading earlier events · Jump to latest</button>
          )}
          <ol
            ref={scroll}
            onScroll={(e) => {
              const box = e.currentTarget
              if (
                !paused &&
                before === null &&
                live &&
                box.scrollHeight - box.clientHeight - box.scrollTop > 32
              )
                hold(true)
            }}
            className="wh-records"
            key={paused ? 'replay' : 'records'}
          >
            {current.map((s, index) => (
              <li
                key={s.seq}
                className={s.failed ? 'issue' : ''}
                data-kind={s.kind}
                aria-current={paused && index === position ? 'step' : undefined}
                ref={(el) => {
                  if (el && visible && playing && index === position)
                    el.parentElement!.scrollTop = el.offsetTop
                }}
              >
                <time dateTime={new Date(s.at).toISOString()}>
                  {new Date(s.at).toLocaleTimeString()}
                </time>
                <div>
                  <strong>{s.label || phase(s.kind)}</strong>
                  {s.status && <span> · {phase(s.status)}</span>}
                  {s.kind === 'activity' && s.label === 'Worker update' && s.attempt && (
                    <small>See the saved response in the worker’s attempt.</small>
                  )}
                  <small>
                    {[
                      s.task && names.get(s.task),
                      s.revision != null ? 'Revision ' + s.revision : null,
                      s.kind === 'command' ? null : s.tool,
                      s.ms != null ? s.ms + ' ms' : null,
                      s.failed && s.status !== 'failed' ? 'Failed' : null,
                      s.repeated ? 'Repeated' : null,
                      s.tokens != null ? s.tokens.toLocaleString() + ' tokens' : null,
                      s.frames != null && s.frame != null
                        ? s.frame + ' / ' + s.frames + ' frame files'
                        : null,
                    ]
                      .filter(Boolean)
                      .join(' · ')}
                  </small>
                  {s.attempt && (
                    <button
                      onClick={() => ctx.follow(id, 'diagnostics', { task: s.task, attempt: s.attempt })}
                    >
                      Inspect attempt
                    </button>
                  )}
                </div>
              </li>
            ))}
          </ol>
        </>
      )}
    </div>
  )
}
