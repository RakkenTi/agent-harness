import { useEffect, useRef, useState, type CSSProperties } from 'react'
import {
  AudioLines,
  Box,
  BookOpen,
  Check,
  ClipboardCheck,
  Code2,
  FileSearch,
  Film,
  Image as Picture,
  ListChecks,
  Network,
  ScanEye,
  Search,
  Users,
  Workflow,
  Wrench,
} from 'lucide-react'
import { remember, type Task, type Run, type RecordRow } from './model'
import { active, clusters, phase, positions, title, tone, type Point, type Unit } from './swarm'

function symbol(t: Task) {
  switch (t.role) {
    case 'advisor':
    case 'researcher':
      return Search
    case 'planner':
      return ListChecks
    case 'critic':
      return ScanEye
    case 'verification':
      return ClipboardCheck
    case 'coordinator':
    case 'lead':
    case 'teamLead':
      return Workflow
  }
  const name = [t.specialty, ...(t.paths ?? [])].join(' ').toLowerCase()
  if (/sound|sfx|audio|\.wav|\.mp3/.test(name)) return AudioLines
  if (/animation|video|motion|\.mp4/.test(name)) return Film
  if (/model|3d|blender|\.blend|\.glb/.test(name)) return Box
  if (/art|icon|illustrat|\.png|\.svg/.test(name)) return Picture
  if (/docs|writer|\.md/.test(name)) return BookOpen
  if (/test|review/.test(name)) return FileSearch
  return t.role === 'implementer' ? Code2 : Wrench
}

const center = { x: 50, y: 43 }
function link(a: Point, b: Point) {
  const mx = (a.x + b.x) / 2
  return (
    'M' + a.x + ' ' + a.y + ' C' + mx + ' ' + a.y + ' ' + mx + ' ' + b.y + ' ' + b.x + ' ' + b.y
  )
}
function at(p: Point): CSSProperties {
  return { left: p.x + '%', top: p.y + '%' }
}
type Edge = { from: Point; to: Point; kind: string; id: string }
function Signal({ path, stamp, play }: { path: string; stamp: string; play: boolean }) {
  const dot = useRef<SVGAnimateMotionElement>(null)
  const previous = useRef(stamp)
  useEffect(() => {
    if (previous.current !== stamp && play) dot.current?.beginElement?.()
    previous.current = stamp
  }, [stamp, play])
  return play ? (
    <circle r="0.82" className="sw-signal">
      <animateMotion ref={dot} dur="0.95s" begin="indefinite" path={path} />
    </circle>
  ) : null
}
export function useVisible() {
  const host = useRef<HTMLDivElement>(null)
  const [visible, set] = useState(!document.hidden)
  const [reduced, reduce] = useState(
    () => window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ?? false,
  )
  useEffect(() => {
    let inView = true
    const motion = window.matchMedia?.('(prefers-reduced-motion: reduce)')
    const update = () => {
      set(inView && !document.hidden)
      reduce(!!motion?.matches)
    }
    motion?.addEventListener('change', update)
    const observer =
      typeof IntersectionObserver === 'undefined'
        ? null
        : new IntersectionObserver(([e]) => {
            inView = e.isIntersecting
            update()
          })
    if (host.current) observer?.observe(host.current)
    document.addEventListener('visibilitychange', update)
    update()
    return () => {
      observer?.disconnect()
      motion?.removeEventListener('change', update)
      document.removeEventListener('visibilitychange', update)
    }
  }, [])
  return { host, visible, reduced, enabled: visible && !reduced }
}
export function SwarmMap({
  tasks,
  run,
  messages,
  signal,
  selected,
  choose,
  paused,
  mini = false,
  replay = false,
  recent,
  cost,
  provider,
}: {
  tasks: Task[]
  run: Run
  messages: RecordRow[]
  signal?: (task: Task) => string
  selected?: string
  choose?: (id: string) => void
  paused: boolean
  mini?: boolean
  replay?: boolean
  recent?: string[]
  cost?: (members: Task[]) => string
  provider?: (members: Task[]) => string
}) {
  const { host, enabled } = useVisible()
  const animate = enabled && !paused
  const units = clusters(tasks)
  const points = positions(units.length)
  const groupOf = (key?: string) =>
    units.findIndex((g) => g.members.some((t) => t.id === key) || g.id === key)
  const pick = groupOf(selected)
  const member = tasks.find((t) => t.id === selected)
  const focus = member ? [member] : (units[pick]?.members ?? [])
  const edges: Edge[] = []
  const related = new Set<number>()
  const keyed = new Set<string>()
  function connect(i: number, j: number, kind: string) {
    if (i < 0 || j < 0 || i === j || keyed.has(i + '-' + j)) return
    const id = i + '-' + j
    keyed.add(id)
    related.add(i)
    related.add(j)
    edges.push({ from: points[i], to: points[j], kind, id })
  }
  if (!mini && pick >= 0) {
    for (const t of focus) {
      for (const id of t.dependencies ?? []) connect(groupOf(id), pick, 'needs')
      for (const other of tasks)
        if (other.dependencies?.includes(t.id)) connect(pick, groupOf(other.id), 'feeds')
    }
  }
  const origin = (g: Unit) => {
    const parent = g.members.length === 1 ? groupOf(g.members[0].requester) : -1
    return parent >= 0 && units[parent] !== g ? points[parent] : center
  }
  const previous = useRef(new Set(tasks.map((t) => t.id)))
  useEffect(() => {
    previous.current = new Set(tasks.map((t) => t.id))
  }, [tasks])
  const statusText = (g: Unit) =>
    g.members.length > 1
      ? g.members.filter((t) => t.status === 'completed').length + '/' + g.members.length + ' done'
      : phase(g.status)
  const mark = (g: Unit, i: number) => {
    const role = g.members[0].role
    const Icon = g.members.length > 1 ? Users : symbol(g.members[0])
    const kind = tone(g.status, role)
    const point = points[i]
    const parent = origin(g)
    const born = animate && !mini && !replay && g.members.every((t) => !previous.current.has(t.id))
    const style = {
      ...at(point),
      '--delay': -(i * 0.83) + 's',
      '--x': parent.x - point.x + 'cqw',
      '--y': parent.y - point.y + 'cqh',
    } as CSSProperties
    const mood =
      'sw-node ' +
      kind +
      (pick === i ? ' chosen' : '') +
      (related.has(i) ? ' linked' : '') +
      (born ? ' arriving' : '') +
      (g.status === 'failed' ? ' urgent' : '') +
      (g.members.some((t) => recent?.includes(t.id)) ? ' recent' : '')
    const amount = !mini && !replay ? cost?.(g.members) : ''
    const detail = g.members.length === 1 && !replay ? signal?.(g.members[0]) : ''
    const route = !mini && !replay ? provider?.(g.members) : ''
    const label =
      g.name +
      ' · ' +
      phase(g.status) +
      (g.members.length > 1 ? ' · ' + statusText(g) : '') +
      (route ? ' · ' + route : '') +
      (amount ? ' · ' + amount : '')
    return mini ? (
      <i key={g.id} className={mood} style={style} />
    ) : (
      <button
        key={g.id}
        aria-label={label}
        aria-description={detail || undefined}
        title={detail ? label + ' · ' + detail : label}
        aria-pressed={pick === i}
        className={mood}
        style={style}
        onClick={() => choose?.(g.id)}
      >
        <span className="sw-core">
          <Icon />
          {kind === 'done' && <Check className="sw-check" />}
        </span>
        <span className="sw-label">
          <b>{g.name}</b>
          <span>
            {g.members.length > 1 && kind === 'issue'
              ? g.members.filter((t) => tone(t.status, t.role) === 'issue').length + ' blocked'
              : detail || statusText(g)}
          </span>
          {amount && <span className="sw-cost">{amount}</span>}
          {route && <span className="pr-node">{route}</span>}
        </span>
      </button>
    )
  }
  return (
    <div
      ref={host}
      className={
        'sw-field' +
        (mini ? ' tiny' : '') +
        (animate ? '' : ' still') +
        (units.length >= 7 ? ' dense' : '')
      }
      aria-hidden={mini || undefined}
    >
      <svg className="sw-lines" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
        {units.map((g, i) => {
          const from = origin(g),
            to = points[i],
            path = link(from, to)
          const latest = g.members.map((t) => t.status).join()
          return (
            <g key={g.id} className={tone(g.status, g.members[0].role)}>
              <path className="sw-stem" d={path} />
              {!mini && (
                <Signal
                  path={active(g.status) ? path : link(to, from)}
                  stamp={latest}
                  play={animate}
                />
              )}
            </g>
          )
        })}
        {edges.map(({ from, to, kind, id }) => (
          <path key={id} className={'sw-dep ' + kind} d={link(from, to)} />
        ))}
        {!mini &&
          units.map((g, i) => {
            const mail = messages.filter((m) => g.members.some((t) => t.id === m.task)).at(-1)
            const sender = tasks.find((t) => t.worker === mail?.from || t.id === mail?.from)
            const source = points[groupOf(sender?.id)] ?? center
            return (
              <Signal
                key={'mail' + g.id}
                path={link(source, points[i])}
                stamp={mail?.id ?? ''}
                play={animate}
              />
            )
          })}
      </svg>
      {mini ? (
        <i className={'sw-node hub ' + tone(run.status)} style={at(center)} />
      ) : (
        <button
          className={'sw-node hub ' + tone(run.status) + (!selected ? ' chosen' : '')}
          style={at(center)}
          aria-pressed={!selected}
          onClick={() => choose?.('')}
          aria-label={'Local scheduler · ' + phase(run.status) + ' · No model'}
          title="Schedules work on this device without a model call"
        >
          <span className="sw-core">
            <Network />
          </span>
          <span className="sw-label">
            <b>Local scheduler</b>
            <span>{!replay && run.status === 'ready_to_test' && run.user === 'required'
              ? 'Awaiting review' : 'No model'}</span>
          </span>
        </button>
      )}
      {units.map(mark)}
    </div>
  )
}
export function MiniSwarm({ tasks, run, open }: { tasks: Task[]; run: Run; open: () => void }) {
  const live = tasks.filter((t) => active(t.status))
  const label = live.map(title).join(', ') || phase(run.status)
  return (
    <button
      className="sw-mini"
      onClick={open}
      aria-label={'Open live swarm · ' + label}
      title={label}
    >
      <SwarmMap
        mini
        paused={remember('activity.still', false)}
        tasks={tasks}
        run={run}
        messages={[]}
      />
      <span>{live.length ? live.length + ' active' : 'Swarm'}</span>
    </button>
  )
}
