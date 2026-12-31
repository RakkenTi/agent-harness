import { useDeferredValue, useEffect, useId, useMemo, useState } from 'react'
import {
  CalendarDays,
  ChevronDown,
  CircleCheck,
  CirclePause,
  CircleAlert,
  CircleDashed,
  Ban,
  Eye,
  Pin,
  Search,
  Star,
  X,
} from 'lucide-react'
import type { Context } from './App'
import { readableRuns } from './historyAccess'
import {
  keep,
  remember,
  running,
  type Attempt,
  type Chat,
  type Project,
  type Run,
  type State,
  type Task,
} from './model'
import { estimate, summarize, tokenSplit, uniqueAttempts } from './usage'
import { tokenReport } from './UsageBreakdown'
import { elapsed, phase } from './swarm'
import { UsageSummary } from './UsageSummary'
import { Roadmap } from './Roadmap'
import './workHistory.css'

const outcomes = {
  attention: ['Needs attention', CircleAlert],
  review: ['Needs review', Eye],
  active: ['In progress', CircleDashed],
  paused: ['Paused', CirclePause],
  done: ['Completed', CircleCheck],
  stopped: ['Cancelled', Ban],
} as const
function outcome(run: Run): keyof typeof outcomes {
  if (
    ['blocked', 'interrupted', 'reopened', 'failed'].includes(run.status) ||
    ['failed', 'superseded'].includes(run.technical)
  )
    return 'attention'
  if (run.status === 'cancelled') return 'stopped'
  if (run.status === 'paused') return 'paused'
  if (running(run.status)) return 'active'
  if (run.status === 'ready_to_test' || run.user === 'required') return 'review'
  return run.status === 'completed' ? 'done' : 'attention'
}

type Entry = {
  key: string
  project: Project
  chat: Chat
  run: Run
  reply?: string
  tasks: Task[]
  attempts: Attempt[]
  day: string
  result: keyof typeof outcomes
}
function localDay(time: number) {
  const date = new Date(time)
  return [
    date.getFullYear(),
    String(date.getMonth() + 1).padStart(2, '0'),
    String(date.getDate()).padStart(2, '0'),
  ].join('-')
}
const clock = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' })
const longDay = new Intl.DateTimeFormat(undefined, {
  weekday: 'short',
  year: 'numeric',
  month: 'short',
  day: 'numeric',
})
function dayTitle(at: number) {
  if (!Number.isFinite(new Date(at).getTime())) return 'Date unknown'
  const now = new Date()
  if (localDay(at) === localDay(now.getTime())) return 'Today'
  now.setDate(now.getDate() - 1)
  return localDay(at) === localDay(now.getTime()) ? 'Yesterday' : longDay.format(at)
}

// Index the authorized records once. Searching must not reveal an inaccessible
// worker or a similarly named conversation in a different project.
function indexHistory(state: State) {
  const projects = new Map(state.projects.map((p) => [p.id, p]))
  const chats = new Map(state.chats.map((c) => [c.id, c]))
  const byRun = new Map<string, Entry>()
  if (state.settings.some((s) => s.id === 'global' && s.denied?.includes('read'))) return []
  for (const run of readableRuns(state)) {
    const project = projects.get(run.project)
    const chat = chats.get(run.chat)
    if (
      !project ||
      project.denied?.includes('read') ||
      run.permission !== project.permission ||
      !chat ||
      chat.project !== project.id ||
      chat.branch !== run.branch
    )
      continue
    if (chat.side) {
      const parent = chats.get(chat.side.chat)
      if (
        !parent ||
        parent.project !== project.id ||
        parent.branch !== chat.side.branch ||
        parent.archived ||
        chat.side.permission !== project.permission
      )
        continue
    }
    const key = JSON.stringify([project.id, project.permission, chat.id, run.branch, run.id])
    byRun.set(run.id, {
      key,
      project,
      chat,
      run,
      tasks: [],
      attempts: [],
      day: localDay(run.at),
      result: outcome(run),
    })
  }
  const tasks = new Map<string, Entry>()
  for (const message of state.messages ?? []) {
    const item = message.run && byRun.get(message.run)
    if (
      item &&
      message.role === 'assistant' &&
      message.project === item.project.id &&
      message.chat === item.chat.id &&
      message.branch === item.run.branch &&
      message.revision === item.run.turn
    ) {
      item.reply = message.text
    }
  }
  for (const t of state.tasks as (Task & { branch?: string })[]) {
    const item = byRun.get(t.run)
    if (
      !item ||
      t.project !== item.project.id ||
      t.chat !== item.chat.id ||
      (t.branch != null && t.branch !== item.run.branch)
    )
      continue
    if (t.denied?.includes('read')) {
      byRun.delete(t.run)
      continue
    }
    item.tasks.push(t)
    tasks.set(t.id, item)
  }
  for (const a of state.attempts) {
    const item = tasks.get(a.task)
    if (
      item &&
      a.run === item.run.id &&
      a.project === item.project.id &&
      a.chat === item.chat.id &&
      a.branch === item.run.branch
    )
      item.attempts.push(a)
  }
  return [...byRun.values()].sort((a, b) => b.run.at - a.run.at)
}

function matches({ run, project, chat, tasks, attempts, result, reply }: Entry, query: string) {
  const has = (field?: string) => field?.toLowerCase().includes(query)
  return (
    !query ||
    [
      run.objective,
      reply,
      run.reason,
      run.commit,
      run.status,
      run.technical,
      run.user,
      phase(run.status),
      outcomes[result][0],
      project.name,
      chat.title,
    ].some(has) ||
    tasks.some(
      (t) =>
        [t.role, t.specialty, t.worker, t.objective, t.reason].some(has) ||
        t.paths?.some(has) ||
        t.patch?.touched?.some(has),
    ) ||
    attempts.some((a) => [a.model, a.role, a.reason].some(has))
  )
}

const storageKey = 'history.marks.v1'
type Marks = Record<string, { favorite?: boolean; pinned?: boolean }>
function readMarks() {
  const raw = remember<Marks>(storageKey, {})
  return typeof raw === 'object' && !Array.isArray(raw) ? raw : {}
}
const initial = { search: '', result: '', date: '', saved: '', project: 'current', chatOnly: false }

export function WorkHistory({ ctx }: { ctx: Context }) {
  return <Archive key={JSON.stringify([ctx.scope.project, ctx.project.permission])} ctx={ctx} />
}

function Archive({ ctx }: { ctx: Context }) {
  const { state, scope } = ctx
  const [filters, set] = useState(initial)
  const [marks, mark] = useState(readMarks)
  const [warning, report] = useState(false)
  const [expanded, open] = useState('')
  const [limit, more] = useState(40)
  const query = useDeferredValue(filters.search.trim().toLowerCase())
  const project = filters.project === 'current' ? scope.project : filters.project
  const entries = useMemo(
    () => indexHistory(state),
    [
      state.runs,
      state.tasks,
      state.attempts,
      state.projects,
      state.chats,
      state.settings,
      state.messages,
      state.evidence,
    ],
  )
  const visible = useMemo(() => {
    const list = entries.filter((entry) => {
      const flags = marks[entry.key]
      return (
        (!project || entry.project.id === project) &&
        (!filters.chatOnly || (entry.chat.id === scope.chat && entry.run.branch === scope.branch)) &&
        (!filters.result || entry.result === filters.result) &&
        (!filters.date || entry.day === filters.date) &&
        (filters.saved === 'favorite'
          ? flags?.favorite
          : filters.saved === 'pinned'
            ? flags?.pinned
            : true) &&
        matches(entry, query)
      )
    })
    return list.sort((a, b) => Number(!!marks[b.key]?.pinned) - Number(!!marks[a.key]?.pinned))
  }, [
    entries,
    marks,
    project,
    filters.result,
    filters.date,
    filters.saved,
    filters.chatOnly,
    scope.chat,
    scope.branch,
    query,
  ])
  useEffect(() => {
    const sync = (e: StorageEvent) => {
      if (!e.key || e.key === 'agent.v1.' + storageKey) mark(readMarks())
    }
    window.addEventListener('storage', sync)
    return () => window.removeEventListener('storage', sync)
  }, [])
  function toggle(key: string, field: 'favorite' | 'pinned') {
    const next = readMarks()
    next[key] = { ...next[key], [field]: !next[key]?.[field] }
    if (!next[key].favorite && !next[key].pinned) delete next[key]
    try {
      keep(storageKey, next)
      mark(next)
      report(false)
    } catch {
      report(true)
    }
  }
  function update(change: Partial<typeof initial>) {
    set({ ...filters, ...change })
    more(40)
    open('')
  }
  const restricted = state.settings.some((s) => s.id === 'global' && s.denied?.includes('read'))
  let previous = ''
  return (
    <div className="work-history">
      <div className="wh-controls">
        <label className="wh-search">
          <Search size={16} aria-hidden="true" />
          <input
            type="search"
            placeholder="Search requests, files, workers or results"
            aria-label="Search history"
            value={filters.search}
            onChange={(e) => update({ search: e.target.value })}
          />
        </label>
        <select
          aria-label="History project"
          value={filters.project}
          onChange={(e) => update({ project: e.target.value, chatOnly: false })}
        >
          <option value="current">{ctx.project.name}</option>
          <option value="">All projects</option>
          {!restricted &&
            state.projects
              .filter((p) => p.id !== scope.project && !p.denied?.includes('read'))
              .map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
        </select>
        <select
          aria-label="Outcome"
          value={filters.result}
          onChange={(e) => update({ result: e.target.value })}
        >
          <option value="">All outcomes</option>
          {Object.entries(outcomes).map(([key, [label]]) => (
            <option key={key} value={key}>
              {label}
            </option>
          ))}
        </select>
        <input
          type="date"
          aria-label="Request date"
          title="Request date"
          value={filters.date}
          onChange={(e) => update({ date: e.target.value })}
        />
      </div>
      <div className="wh-filterbar">
        <button
          aria-pressed={filters.chatOnly}
          onClick={() => update({ chatOnly: !filters.chatOnly, project: 'current' })}
        >
          This chat
        </button>
        <button
          aria-pressed={filters.saved === 'favorite'}
          onClick={() => update({ saved: filters.saved === 'favorite' ? '' : 'favorite' })}
        >
          <Star aria-hidden="true" />
          Favorites
        </button>
        <button
          aria-pressed={filters.saved === 'pinned'}
          onClick={() => update({ saved: filters.saved === 'pinned' ? '' : 'pinned' })}
        >
          <Pin aria-hidden="true" />
          Pinned
        </button>
        {Object.keys(initial).some(
          (k) => filters[k as keyof typeof initial] !== initial[k as keyof typeof initial],
        ) && (
          <button onClick={() => update(initial)}>
            <X aria-hidden="true" />
            Reset filters
          </button>
        )}
        <span role="status">
          {visible.length.toLocaleString()} {visible.length === 1 ? 'request' : 'requests'}
        </span>
      </div>
      {warning && <p role="alert">Could not save your history preferences on this device.</p>}
      {!visible.length && (
        <p className="wh-empty">
          {restricted ||
          (project && state.projects.find((p) => p.id === project)?.denied?.includes('read'))
            ? 'History is hidden by your read restrictions.'
            : entries.some((e) => !project || e.project.id === project)
              ? 'No matching requests. Try another date or clear your filters.'
              : 'No requests are available here. Check your project selection or access.'}
        </p>
      )}
      {visible.slice(0, limit).map((entry) => {
        const flags = marks[entry.key]
        const group = flags?.pinned ? 'pinned' : entry.day
        const start = group !== previous
        previous = group
        return (
          <div key={entry.key}>
            {start && (
              <h3 className="wh-day">
                {flags?.pinned ? (
                  <>
                    <Pin size={15} aria-hidden="true" />
                    Pinned requests
                  </>
                ) : (
                  <>
                    <CalendarDays size={15} aria-hidden="true" />
                    {dayTitle(entry.run.at)}
                  </>
                )}
              </h3>
            )}
            <HistoryRow
              ctx={ctx}
              entry={entry}
              expanded={expanded === entry.key}
              expand={() => open(expanded === entry.key ? '' : entry.key)}
              flags={flags}
              toggle={toggle}
            />
          </div>
        )
      })}
      {visible.length > limit && <button onClick={() => more(limit + 40)}>Show more requests</button>}
    </div>
  )
}

function HistoryRow({
  ctx,
  entry,
  expanded,
  expand,
  flags,
  toggle,
}: {
  ctx: Context
  entry: Entry
  expanded: boolean
  expand: () => void
  flags?: Marks[string]
  toggle: (key: string, field: 'favorite' | 'pinned') => void
}) {
  const id = useId()
  const { run, chat, project, result, tasks } = entry
  const [label, Icon] = outcomes[result]
  const attempts = useMemo(() => uniqueAttempts(entry.attempts), [entry.attempts])
  const usage = useMemo(() => summarize(attempts), [attempts])
  const failed = tasks.find((t) => ['blocked', 'interrupted', 'failed'].includes(t.status))
  const summary =
    (result === 'attention' && failed?.reason) ||
    (result === 'done' && !run.editing && entry.reply?.slice(0, 160)) ||
    run.reason ||
    (run.commit
      ? 'Recorded commit ' + run.commit.slice(0, 9)
      : run.technical === 'verified'
        ? 'Technical checks passed'
        : tasks.length
          ? tasks.filter((t) => t.status === 'completed').length +
            ' of ' +
            tasks.length +
            ' steps complete'
          : phase(run.status))
  const duration =
    run.updated && run.updated > run.at && !running(run.status) ? elapsed(run.updated - run.at) : ''
  const count = new Set(tasks.map((t) => t.worker || t.id)).size
  const name = run.objective.trim() || chat.title
  const bookmark = (key: 'favorite' | 'pinned') => {
    const marked = !!flags?.[key]
    const favorite = key === 'favorite'
    const Glyph = favorite ? Star : Pin
    const action = favorite
      ? marked
        ? 'Remove from favorites'
        : 'Add to favorites'
      : marked
        ? 'Unpin request'
        : 'Pin request'
    return (
      <button
        aria-pressed={marked}
        title={action}
        aria-label={action + ' · ' + name.slice(0, 75)}
        onClick={() => toggle(entry.key, key)}
      >
        <Glyph aria-hidden="true" fill={marked ? 'currentColor' : 'none'} />
      </button>
    )
  }
  return (
    <article className="wh-entry" data-result={result}>
      <div className="wh-top">
        <button className="wh-toggle" aria-expanded={expanded} aria-controls={id} onClick={expand}>
          <span className="wh-status">
            <Icon aria-hidden="true" />
            {label}
          </span>
          <span className="wh-info">
            <span className="wh-origin">
              {Number.isFinite(new Date(run.at).getTime()) && (
                <time dateTime={new Date(run.at).toISOString()}>
                  {flags?.pinned && dayTitle(run.at) + ' · '}
                  {clock.format(run.at)}
                  {' · '}
                </time>
              )}
              {project.name}
              {chat.title && chat.title !== name && ' / ' + chat.title}
              {chat.side && ' · Side chat'}
              {run.background && ' · Background'}
              {chat.archived && ' · Archived'}
            </span>
            <strong>{name}</strong>
            <span className="wh-result">{summary}</span>
            <span className="wh-counts">
              {duration && <span>{duration}</span>}
              {!!count && (
                <span>
                  {count} {count === 1 ? 'worker' : 'workers'}
                </span>
              )}
              {!!attempts.length && (
                <span>
                  {attempts.length} {attempts.length === 1 ? 'attempt' : 'attempts'}
                </span>
              )}
              {!!attempts.length && <span>{estimate(usage)}</span>}
            </span>
          </span>
          <ChevronDown className="wh-chevron" aria-hidden="true" />
        </button>
        <div className="wh-marks">
          {bookmark('favorite')}
          {bookmark('pinned')}
        </div>
      </div>
      <div id={id} hidden={!expanded}>
        {expanded && (
          <div className="wh-expanded">
            <div className="wh-row-actions">
              {!chat.archived && (
                <button onClick={() => ctx.follow(run.id, 'continue')}>
                  {chat.side ? 'Open side chat' : 'Open chat'}
                </button>
              )}
              {!chat.side && !chat.archived && (
                <>
                  {result === 'attention' && (
                    <button
                      onClick={() =>
                        ctx.follow(run.id, 'diagnostics', failed ? { task: failed.id } : undefined)
                      }
                    >
                      Inspect blocker
                    </button>
                  )}
                  {(run.editing || run.commit) && (
                    <button onClick={() => ctx.follow(run.id, 'check')}>View verification</button>
                  )}
                  {running(run.status) && (
                    <button onClick={() => ctx.follow(run.id, 'activity')}>Follow activity</button>
                  )}
                </>
              )}
              {chat.archived && <small>Restore the archived chat to continue.</small>}
            </div>
            {entry.reply && (
              <details>
                <summary>Saved reply</summary>
                <p className="wh-reply">{entry.reply}</p>
              </details>
            )}
            <details className="wh-usage">
              <summary>
                Usage ·{' '}
                {attempts.length
                  ? tokenReport(usage) + ' · ' + estimate(usage)
                  : 'No attempts reported'}
              </summary>
              {!!attempts.length && (
                <>
                  <p>{tokenSplit(usage)}</p>
                  {usage.complete < usage.modelSteps && (
                    <p>Some counters are incomplete. Totals cover reported usage only.</p>
                  )}
                  <UsageSummary
                    state={{ ...ctx.state, tasks, runs: [run] }}
                    attempts={attempts}
                    follow={chat.archived || chat.side ? undefined : ctx.follow}
                  />
                  {!chat.archived && !chat.side && (
                    <button onClick={() => ctx.follow(run.id, 'usage')}>Open usage details</button>
                  )}
                </>
              )}
            </details>
            <Roadmap ctx={ctx} run={run} history />
          </div>
        )}
      </div>
    </article>
  )
}
