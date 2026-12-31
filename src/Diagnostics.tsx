import { useMemo, useState } from 'react'
import { formatTime, running, type Attempt, type Run, type State, type Task } from './model'
import { useHistoryWindow } from './useHistoryWindow'
import './inspection.css'
import { Controls, retryHold } from './Timeline'
import type { Context } from './App'
import { title, phase } from './swarm'
import { Files } from './SwarmExplorer'
import { sanitized, TechnicalDetails } from './diagnostics/TechnicalDetails'
export { sanitized } from './diagnostics/TechnicalDetails'

const causes = [
  [
    /waiting for (?:a render slot|sustained CPU|GPU headroom)|render capacity/i,
    'Waiting for rendering resources',
    'The scheduler will recheck available resources. Inspect active renders in Activity before changing concurrency.',
  ],
  [
    /persistent.{0,35}(?:unavailable|unsupported)|(?:unsupported|unavailable).{0,30}persistent/i,
    'Native Persistent mode is unavailable',
    'Check runtime support in Settings or select a supported mode under Worker settings in Activity. A retry keeps the selected mode.',
  ],
  [
    /required.*(?:ffmpeg|ffprobe|blender|godot)|(?:blender|godot|ffmpeg|ffprobe).{0,35}(?:required|needed|not installed|not found|missing|unavailable)/i,
    'Required tool unavailable',
    'Inspect tool setup in Settings. Retry the affected step after the required tool becomes available.',
  ],
  [
    /destination adds a project dependency|applicable project runner changed/i,
    'Project test requirements changed',
    'Inspect the destination folder for a new manifest, dependency or test suite. Reconcile its requirements before retrying integration. Preserve unrelated files.',
  ],
  [
    /combined working files failed verification|combined workspace verification failed|combined (?:workspace|working files).*changed generator/i,
    'Combined project check stopped integration',
    'Nothing was installed by this check. Inspect staged and working changes in Git. Retry the coordinator after resolving the cause.',
  ],
  [
    /previous integration|reconcile.*(?:receipt|integration)|integration was started/i,
    'Previous integration needs recovery',
    'Inspect Git changes and reconcile the pending receipt before starting another integration.',
  ],
  [
    /new blank line at EOF/i,
    'Extra blank lines at the end of a file',
    'Retry this worker to check eligible newly generated text locally. Other formatting issues still require correction.',
  ],
  [
    /missing or stale independent acceptance|review no longer current|creator cannot approve|critic missed|acceptance criterion|review contradicts/i,
    'Independent review is incomplete',
    'Inspect the reviewer findings and current checks in Verification. The same result cannot be applied without a valid review.',
  ],
  [
    /(?:rolling 24-hour|daily token) allowance|rolling 24-hour token allowance|preserving the configured usage reserve|reported usage limit/i,
    'Waiting for allowance',
    'Check the daily limits and provider windows. A retry cannot reset usage.',
  ],
  [
    /token budget|token limit/i,
    'Usage limit reached',
    'Check the usage breakdown. Older versions counted cached input toward the default stop. Check any custom cap before retrying.',
  ],
  [
    /access denied|permission|denied|trust|prohibited by your restrictions/i,
    'Access needs attention',
    'Check the folder and required permission. Retry only after resolving the access issue.',
  ],
  [
    /two identical|unsupported api|missing python|tool unavailable/i,
    'Repeated tool failure',
    'Check tool compatibility and inputs before retrying.',
  ],
  [
    /silence|no progress|timed out|no reports|stopped reporting/i,
    'Worker stopped reporting',
    'Check for retained outputs and recent rendering activity before retrying.',
  ],
  [/quota|capacity|rate limit/i, 'Waiting for capacity', 'Wait for the next availability check.'],
  [
    /\bdisk (?:full|space)|\bstorage\b|not enough space|insufficient space|free .{0,20} (?:mb|gb|gib)/i,
    'Storage problem',
    'Check available space and inspect retained work.',
  ],
  [
    /\btests?\b|verification|review/i,
    'Result needs another check',
    'Open Verification for the failed check and reviewer feedback.',
  ],
  [/dependency|prerequisite/i, 'Waiting on another step', 'Resolve the upstream worker first.'],
] as const
export function cause(reason: string) {
  return causes.find(([pattern]) => pattern.test(reason))?.slice(1) as string[] | undefined
}

function belongs(
  run: Run,
  row: { run?: string; project?: string; chat?: string; branch?: unknown },
) {
  return (
    row.run === run.id &&
    (!row.project || row.project === run.project) &&
    (!row.chat || row.chat === run.chat) &&
    (!row.branch || row.branch === run.branch)
  )
}
function currentEvidence(state: State, run: Run) {
  if (run.technical === 'superseded' || run.status === 'reopened') return []
  const rows = (state.evidence ?? [])
    .filter((e) => belongs(run, e) && e.status !== 'stale' && e.revision === run.revision)
    .sort((a, b) => (b.at ?? 0) - (a.at ?? 0))
  const tree = run.testedTree ?? rows.find((e) => e.tree)?.tree
  return tree ? rows.filter((e) => e.tree === tree) : []
}
const tools =
  /\b(blender|godot|ffmpeg|ffprobe|python|cargo|npm|node|git|rustc|codex|powershell|pytest|cmake|dotnet)\b/i
const toolFor = (text: string) => text.match(tools)?.[0].toLowerCase() ?? 'Other'
const levels = ['Needs attention', 'Warnings', 'Resolved', 'All events']
type Entry = {
  id: string
  label: string
  text: string
  task?: string
  attempt?: string
  evidence?: string
  at: number
  level: string
  tool: string
  source?: 'tool' | 'report' | 'check'
  checkKind?: string
}
const troubled = (v: string) => ['blocked', 'failed', 'interrupted'].includes(v)
const ended = (a: Attempt) => a.ended ?? a.updated ?? a.at
function indexAttempts(state: State, run: Run) {
  const result = new Map<string, Attempt[]>()
  for (const a of state.attempts) {
    if (!belongs(run, a)) continue
    const list = result.get(a.task) ?? []
    list.push(a)
    result.set(a.task, list)
  }
  for (const list of result.values()) list.sort((a, b) => a.at - b.at)
  return result
}
function event(
  id: string,
  at: number,
  label: string,
  text: string,
  level: string,
  task?: string,
  attempt?: string,
  evidence?: string,
): Entry {
  const clean = sanitized(text)
  return {
    id,
    at,
    label: sanitized(label).slice(0, 180),
    text: clean,
    task,
    attempt,
    evidence,
    level,
    tool: toolFor(label + ' ' + clean),
  }
}
function records(state: State, run: Run, indexed: Map<string, Attempt[]>) {
  const rows: Entry[] = []
  const finished = new Set(
    state.tasks.filter((t) => belongs(run, t) && t.status === 'completed').map((t) => t.id),
  )
  for (const t of state.tasks.filter((t) => belongs(run, t))) {
    const list = indexed.get(t.id) ?? []
    list.forEach((a, i) => {
      const number = 'Attempt ' + (i + 1)
      for (const [index, sample] of (a.tools?.recent ?? []).entries()) {
        const outcome = sample.failed
          ? 'failed'
          : 'outcomeKnown' in sample && sample.outcomeKnown === false
            ? 'outcome unconfirmed'
            : 'completed'
        const item = event(
          'tool/' + a.id + '/' + sample.at + '/' + (sample.key || index),
          sample.at,
          number + ' · ' + sanitized(sample.tool) + ' · ' + outcome,
          [
            sample.ms != null ? sample.ms + ' ms' : 'Timing unavailable',
            sample.repeated ? 'Repeated operation' : '',
          ].join(' '),
          sample.failed ? 'Warnings' : 'Info',
          t.id,
          a.id,
        )
        item.tool = sanitized(sample.tool)
        item.source = 'tool'
        rows.push(item)
      }
      rows.push(
        event(
          'start/' + a.id,
          a.at,
          number + (i ? ' · Retry' : ' · Started'),
          '',
          'Info',
          t.id,
          a.id,
        ),
      )
      const level =
        troubled(a.status) || a.status === 'deferred'
          ? t.status === 'completed'
            ? 'Resolved'
            : troubled(t.status) && a === list.at(-1)
              ? 'Needs attention'
              : 'Warnings'
          : 'Info'
      rows.push(
        event(
          'end/' + a.id,
          ended(a),
          number + ' · ' + phase(a.status),
          a.reason || a.text || '',
          level,
          t.id,
          a.id,
        ),
      )
    })
  }
  for (const e of state.activity ?? []) {
    if (!belongs(run, e)) continue
    const label = e.label ?? ''
    const latest = e.task && indexed.get(e.task)?.at(-1)
    const historical = latest && (e.attempt ? latest.id !== e.attempt : e.at < latest.at)
    const level =
      e.severity === 'warning' || /\bwarn(ing)?\b/i.test(label)
        ? 'Warnings'
        : e.severity === 'error' || /\bfailed\b/i.test(label)
          ? (e.task && finished.has(e.task)) || (!e.task && run.status === 'completed')
            ? 'Resolved'
            : historical || run.status === 'cancelled'
              ? 'Warnings'
              : 'Needs attention'
          : 'Info'
    const item = event(e.id, e.at, label, e.text, level, e.task, e.attempt)
    item.source = 'report'
    if (e.tool) item.tool = sanitized(e.tool)
    rows.push(item)
  }
  const current = new Set(currentEvidence(state, run))
  for (const e of state.evidence ?? []) {
    if (!belongs(run, e)) continue
    const stale = !current.has(e)
    const item = event(
      'e/' + e.id,
      e.at ?? run.at,
      'Check · ' + String(e.kind) + ' · ' + (stale ? 'Out of date' : String(e.status)),
      String(e.observed ?? ''),
      stale
        ? 'Info'
        : ['failed', 'missing', 'blocked'].includes(String(e.status))
          ? e.optional === true
            ? 'Warnings'
            : 'Needs attention'
          : 'Info',
      typeof e.task === 'string' ? e.task : undefined,
      typeof e.attempt === 'string' ? e.attempt : undefined,
      e.id,
    )
    item.source = 'check'
    item.checkKind = sanitized(String(e.kind ?? ''))
    rows.push(item)
  }
  return rows.sort((a, b) => a.at - b.at)
}
type Issue = {
  task?: Task
  name: string
  action: string
  level: string
  first: number
  last: number
  count: number
  entries: Entry[]
  key: string
  signal?: 'tool' | 'check' | 'report'
  upstream?: Task[]
}
export function incidents(state: State, run: Run, indexed = indexAttempts(state, run)) {
  const result = new Map<string, Issue>()
  const tasks = state.tasks.filter((t) => belongs(run, t))
  const blocked = new Map(tasks.filter((t) => troubled(t.status)).map((t) => [t.id, t]))
  function add(t: Task | undefined, why: string, level: string, at: number, a?: Attempt) {
    const text = sanitized(why)
    const upstream = (t?.dependencies ?? []).flatMap((id) => blocked.get(id) ?? [])
    const waiting =
      upstream.length > 0 &&
      /^(?:waiting (?:on|for) (?:another step|(?:the )?(?:worker|dependency|prerequisite|upstream))|(?:an? )?(?:upstream |required )?(?:dependency|prerequisite)\b)/i.test(
        text,
      )
    const [name, action] = (waiting ? cause('dependency') : cause(text)) ?? [
      'Work stopped',
      'Inspect the latest worker report before deciding whether to retry.',
    ]
    const key = [
      t?.id,
      name,
      toolFor(text),
      text
        .match(
          /\b(?:worker|run) token (?:limit|budget)|\b(?:isolatedEdit|integrate|read|terminal|gameTest)\b(?= (?:is prohibited|access|needs explicit approval))/i,
        )?.[0]
        .toLowerCase() ?? '',
      ['Work stopped', 'Result needs another check'].includes(name) ? text : '',
    ].join('/')
    const previous = result.get(key)
    const entries = previous?.entries ?? []
    if (waiting && level === 'Needs attention') level = 'Warnings'
    entries.push(event(key + entries.length, at, name, text, level, t?.id, a?.id))
    result.set(key, {
      key,
      task: t,
      name,
      action,
      level,
      first: Math.min(previous?.first ?? at, at),
      last: Math.max(previous?.last ?? at, at),
      count: entries.length,
      entries,
      upstream: waiting ? upstream : undefined,
    })
  }
  for (const t of tasks) {
    const list = indexed.get(t.id) ?? []
    const last = list.at(-1)
    for (const a of list) {
      if (!troubled(a.status) && a.status !== 'deferred') continue
      const current = troubled(t.status) && last === a
      add(
        t,
        (current ? t.reason : '') || a.reason || '',
        t.status === 'completed' ? 'Resolved' : current ? 'Needs attention' : 'Warnings',
        ended(a),
        a,
      )
    }
    if (troubled(t.status) && (!last || (!troubled(last.status) && last.status !== 'deferred')))
      add(t, t.reason || '', 'Needs attention', t.at ?? run.at)
    else if (t.status === 'queued' && (t.capacityAt || t.usageWait) && last?.status !== 'deferred')
      add(t, t.reason || 'capacity', 'Warnings', t.at ?? run.at)
  }
  if (troubled(run.status) && ![...result.values()].some((i) => i.level === 'Needs attention'))
    add(undefined, run.reason || '', 'Needs attention', run.updated ?? run.at)
  const waiting = (issue: Issue) =>
    Number(!!issue.task?.dependencies?.some((id) => blocked.has(id)))
  return [...result.values()].sort(
    (a, b) =>
      levels.indexOf(a.level) - levels.indexOf(b.level) ||
      waiting(a) - waiting(b) ||
      b.last - a.last,
  )
}
// The current task and its failed attempt frequently have an identical audit
// record. Preserve that row in the timeline without counting a second failure.
function groupedReports(issues: Issue[], events: Entry[], tasks: Task[]) {
  const groups = new Map<string, Issue>()
  const workers = new Map(tasks.map((t) => [t.id, t]))
  const reported = new Set<string>()
  const checks = new Map<string, Entry[]>()
  for (const event of events) {
    if (event.source !== 'check' || event.level !== 'Needs attention' || !event.task) continue
    const list = checks.get(event.task) ?? []
    list.push(event)
    checks.set(event.task, list)
  }
  const linked = new Set<Entry>()
  const primary = issues.map((issue) => {
    for (const e of issue.entries) {
      reported.add(JSON.stringify([e.task, e.attempt, e.text]))
      reported.add(JSON.stringify([e.task, undefined, e.text]))
    }
    if (!issue.task || issue.level !== 'Needs attention') return issue
    const latest = issue.entries.at(-1)!
    const candidates = (checks.get(issue.task.id) ?? []).filter(
      (e) =>
        (!e.attempt || e.attempt === latest.attempt) &&
        ((e.text && latest.text.includes(e.text)) ||
          (issue.task?.role === 'verification' && issue.name === 'Result needs another check') ||
          (e.checkKind === 'workspace' &&
            issue.name === 'Combined project check stopped integration')),
    )
    // Never choose an arbitrary check from a set of failures. Unmatched
    // checks retain their own cards and can still be opened individually.
    if (candidates.length !== 1) return issue
    linked.add(candidates[0])
    return {
      ...issue,
      entries: [...issue.entries.slice(0, -1), { ...latest, evidence: candidates[0].evidence }],
    }
  })
  for (const signal of events) {
    if (!signal.source || signal.level === 'Info' || linked.has(signal)) continue
    const { source, level, task, at, text } = signal
    if (source === 'report' && text && reported.has(JSON.stringify([task, signal.attempt, text])))
      continue
    const key = JSON.stringify([
      source,
      level,
      task,
      signal.tool,
      signal.checkKind,
      source === 'report' ? [signal.label, text] : null,
    ])
    const existing = groups.get(key)
    if (existing) {
      existing.count++
      existing.entries.push(signal)
      existing.last = at
      continue
    }
    const [name, action] =
      source === 'tool'
        ? [
            'Tool reported a failure',
            'Inspect the tool result in this attempt. A failed tool call alone does not establish why the worker stopped.',
          ]
        : source === 'check'
          ? [
              'Check needs attention',
              'Open the recorded check in Verification to see what is missing or failed.',
            ]
          : [
              'Recorded ' + (level === 'Warnings' ? 'warning' : 'error'),
              'Inspect the original report and the surrounding events.',
            ]
    groups.set(key, {
      key,
      name,
      action,
      task: task ? workers.get(task) : undefined,
      first: at,
      last: at,
      count: 1,
      level,
      entries: [signal],
      signal: source,
    })
  }
  const reports = [...groups.values()].sort((a, b) => b.last - a.last)
  return [...primary, ...reports].sort((a, b) => levels.indexOf(a.level) - levels.indexOf(b.level))
}
function confidence(issue: Issue) {
  if (issue.upstream?.length)
    return 'The dependency is blocked. Its report identifies what needs attention first.'
  if (issue.signal || issue.name === 'Work stopped')
    return 'A cause was not independently established.'
  return 'Likely cause inferred from the recorded message. Check the evidence before retrying.'
}
// Check the operation named by the native policy error against today's
// restrictions. A past denial alone cannot tell us whether retry is blocked.
function deniedOperation(ctx: Context, run: Run, task: Task | undefined, tasks: Task[]) {
  const match = (task?.reason || run.reason || '').match(
    /^(?:Contributor (\d+) must allow \w+\. )?(\w+) is prohibited by your restrictions\.?$/,
  )
  if (!match) return ''
  const op = match[2][0].toLowerCase() + match[2].slice(1)
  const affected = match[1] ? tasks.find((t) => t.number === Number(match[1])) : task
  const scopes = [
    ctx.state.settings?.find((s) => s.id === 'global'),
    ctx.state.projects?.find((p) => p.id === run.project),
    affected,
  ]
  if (!scopes.some((s) => s?.denied?.includes(op))) return ''
  // Keep this text safe for export. Neither the operation nor worker names
  // from arbitrary recorded messages are reflected in the summary.
  return match[1]
    ? 'A contributor still denies the required operation. Review contributor permissions in Settings before retrying.'
    : 'The required operation is still denied. Review project and worker permissions in Settings before retrying.'
}
function impact(task: Task | undefined, run: Run, level: string) {
  if (level === 'Resolved') return 'A later attempt completed this step.'
  if (level === 'Warnings') return 'This report did not stop the current step.'
  switch (task?.role) {
    case 'verification':
      return 'Required checks could not finish. Delivery still needs current evidence and independent review.'
    case 'coordinator':
      return 'Integration stopped. Delivery is unconfirmed until the project has a matching receipt.'
    case 'critic':
      return 'The candidate still needs independent approval before integration.'
    case 'planner':
      return 'The remaining assignments cannot start until the plan is ready.'
    case 'implementer':
      return 'This assignment is unfinished. Dependent steps have to wait.'
    default:
      return run.editing
        ? 'The result is not ready for delivery.'
        : 'This request needs attention before it can continue.'
  }
}
function preservation(t: Task | undefined, run: Run, prepared: Task[]) {
  if (run.commit)
    return 'A project commit is recorded. Inspect its changes before deciding what to redo.'
  if (t?.tree && t.role === 'implementer')
    return 'An isolated working folder is recorded. Open Working files to check what is still there.'
  if (prepared.length)
    return (
      prepared.length +
      ' completed assignment' +
      (prepared.length === 1 ? '' : 's') +
      ' on record. Inspect the prepared files above.'
    )
  return 'No prepared files confirmed. Previous reports remain in the timeline.'
}
function EventWindow({
  items,
  ctx,
  run,
  filter,
  canAsk,
}: {
  items: Entry[]
  ctx: Context
  run: Run
  filter: string
  canAsk: boolean
}) {
  const { ref, rows, top, tail, track, latest } = useHistoryWindow(items, 'events.' + run.id)
  return (
    <>
      <div className="row">
        <small>{filter}</small>
        <button onClick={latest}>Jump to latest</button>
      </div>
      <div
        ref={ref}
        tabIndex={0}
        aria-label="Diagnostic events"
        role="region"
        onScroll={track}
        className="inspection-events"
      >
        <div style={{ height: top }} />
        {rows.map((e) => (
          <article key={e.id} data-message={e.id}>
            <details>
              <summary>
                {formatTime(e.at)} · {e.label}{' '}
                {e.task &&
                  ' · ' +
                    (ctx.state.tasks.find((t) => belongs(run, t) && t.id === e.task)?.specialty ||
                      'Worker')}
              </summary>
              <small>
                {e.level} · {e.tool}
              </small>
              <pre>{e.text}</pre>
              {e.task && e.attempt && (
                <button onClick={() => ctx.follow(run.id, 'activity', {task:e.task, attempt:e.attempt})}>
                  Inspect attempt
                </button>
              )}
              {e.evidence && (
                <button onClick={() => ctx.follow(run.id, 'check', { evidence: e.evidence,
                  ...(e.attempt ? {task:e.task, attempt:e.attempt} : {}) })}>
                  View check
                </button>
              )}
              {canAsk && e.attempt && (
                <button
                  onClick={() =>
                    ctx.askSide?.(run.id, e.task, undefined, {
                      attempt: e.attempt,
                    })
                  }
                >
                  Ask about attempt
                </button>
              )}
            </details>
          </article>
        ))}
        <div style={{ height: tail }} />
      </div>
    </>
  )
}
type Focus = { task?: string; attempt?: string; evidence?: string }
export function Diagnostics({
  ctx,
  run,
  initial = {},
}: {
  ctx: Context
  run: Run
  initial?: Focus
}) {
  const { state } = ctx
  const [level, filter] = useState('All events')
  const [task, focus] = useState(initial.task ?? '')
  const [attempt, pick] = useState(initial.attempt ?? '')
  const [evidence, check] = useState(initial.evidence ?? '')
  const [query, search] = useState('')
  const [tool, choose] = useState('')
  const [start, from] = useState('')
  const [end, to] = useState('')
  const [expanded, expand] = useState(Boolean(initial.attempt || initial.evidence))
  const [limit, more] = useState(24)
  const tasks = state.tasks.filter((t) => belongs(run, t))
  const chat = state.chats?.find(
    (c) => c.id === run.chat && c.project === run.project && c.branch === run.branch,
  )
  const currentChat = !!chat && !chat.archived && !chat.side && !run.side
  const canControl =
    currentChat && run.technical !== 'superseded' && !['reopened', 'cancelled'].includes(run.status)
  const canAsk = currentChat && !!ctx.askSide && !chat?.background
  const project = state.projects?.find((p) => p.id === run.project)
  const trustHold =
    run.editing && project?.trusted === false
      ? 'Editing requires project trust. Review the folder and its permissions in Projects and trust before retrying.'
      : ''
  const attempts = state.attempts
    .filter((a) => belongs(run, a) && (!task || task === a.task))
    .sort((a, b) => a.at - b.at)
  const indexed = useMemo(
    () => indexAttempts(state, run),
    [state.attempts, run.id, run.project, run.chat, run.branch],
  )
  const stops = useMemo(() => incidents(state, run, indexed), [state.tasks, run, indexed])
  const ordinal = new Map<string, number>()
  const numbered = attempts.map((a) => {
    const n = (ordinal.get(a.task) ?? 0) + 1
    ordinal.set(a.task, n)
    return n
  })
  const all = useMemo(
    () => records(state, run, indexed),
    [state.tasks, state.activity, state.evidence, run, indexed],
  )
  const items = useMemo(() => groupedReports(stops, all, tasks), [stops, all, state.tasks])
  const currentChecks = currentEvidence(state, run)
  const match = (e: Entry, extra = '') =>
    (!task || e.task === task) &&
    (!attempt || e.attempt === attempt) &&
    (!evidence || e.evidence === evidence) &&
    (!tool || e.tool === tool) &&
    (!start || e.at >= Date.parse(start)) &&
    (!end || e.at < Date.parse(end) + 60000) &&
    [e.label, e.text, extra].join(' ').toLowerCase().includes(query.trim().toLowerCase())
  const events = all.filter((e) => match(e))
  const shown = events.filter((e) => level === 'All events' || level === e.level)
  const matching = items.flatMap((i) => {
    const entries = i.entries.filter((e) =>
      match(
        e,
        sanitized([i.name, i.task?.specialty, i.task?.role, i.task?.paths?.join(' ')].join(' ')),
      ),
    )
    return entries.length
      ? [
          {
            ...i,
            entries,
            current:
              entries.at(-1) === i.entries.at(-1) &&
              (!!i.signal ||
                !i.entries.at(-1)?.attempt ||
                indexed.get(i.task?.id ?? '')?.at(-1)?.id === i.entries.at(-1)?.attempt),
            level: entries.at(-1)?.level ?? i.level,
          },
        ]
      : []
  })
  const visible = matching.filter((i) =>
    level === 'All events' ? i.level !== 'Resolved' : level === i.level,
  )
  const active = items.filter((i) => i.level === 'Needs attention')
  const first = active[0]
  const policyHold = (i: Issue) => trustHold || deniedOperation(ctx, run, i.task, tasks)
  const remedy = (i: Issue) => {
    if (i.signal || i.upstream?.length) return i.action
    if (i.level !== 'Needs attention' && !i.task?.capacityAt && !i.task?.usageWait)
      return 'Review this earlier report alongside the latest attempt before taking action.'
    if (!canControl)
      return 'This record is historical. Inspect the recorded evidence in the original conversation.'
    const hold = policyHold(i) || retryHold(ctx, run, i.task?.id)
    if (hold) return hold
    const settings = state.settings?.find((s) => s.id === 'global')
    if (
      i.name === 'Usage limit reached' &&
      !run.background &&
      !settings?.workerTokens &&
      !settings?.runTokens
    )
      return 'Auto now warns for chat runs. Inspect retained work and usage before a targeted retry.'
    return i.action
  }
  const prepared = tasks.filter((t) => t.role === 'implementer' && t.status === 'completed')
  const savedPaths = prepared.flatMap((t) => t.patch?.touched ?? [])
  const working = tasks.filter((t) => ['working', 'verifying'].includes(t.status))
  const headline = active.length
    ? active.length === 1
      ? 'One issue needs attention'
      : active.length + ' issues need attention'
    : running(run.status)
      ? 'Work is in progress'
      : phase(run.status)
  const summary = [
    active.length ? headline : 'No current blockers reported',
    ...items
      .slice(0, 24)
      .map((i) =>
        [
          i.level,
          i.task
            ? Number.isSafeInteger(i.task.number)
              ? 'Worker ' + Number(i.task.number)
              : 'Worker'
            : 'Run',
          i.name,
          i.count + ' occurrence(s)',
          i.level === 'Resolved' ? 'Resolved' : remedy(i),
        ].join(' · '),
      ),
    ...(items.length > 24 ? [items.length - 24 + ' additional issues excluded'] : []),
  ].join('\n')
  const last = all.at(-1)?.at ?? run.updated ?? run.at
  return (
    <div className="stack diagnosis">
      <section>
        <h3>{headline}</h3>
        <p>
          {first
            ? sanitized(
                first.task?.paths?.join(', ') || (first.task ? title(first.task) : 'This run'),
              ) +
              ' · ' +
              first.name +
              '. ' +
              remedy(first)
            : (working.map(title).join(', ') || phase(run.status)) +
              ' · Last record ' +
              formatTime(last) +
              '. ' +
              (run.status === 'ready_to_test'
                ? 'Review the result in Verification.'
                : run.status === 'paused'
                  ? 'Resume when ready.'
                  : run.status === 'cancelled'
                    ? 'Work was cancelled. Inspect saved outputs before restarting.'
                    : 'No current blockers reported.')}
        </p>
        {first && prepared.length > 0 && !run.commit && (
          <details className="saved-work">
            <summary>{prepared.length} prepared assignments · Delivery unconfirmed</summary>
            <p>
              {savedPaths.length
                ? sanitized(savedPaths.join(', '))
                : 'Inspect each worker for the latest files.'}
            </p>
            {prepared.map((t) => (
              <button key={t.id} onClick={() => ctx.follow(run.id, 'activity', { task: t.id })}>
                Inspect {title(t)}
              </button>
            ))}
          </details>
        )}
        <div className="actions">
          <button onClick={() => ctx.follow(run.id, 'usage')}>View usage</button>
          {canAsk && (
            <button
              onClick={() =>
                ctx.askSide?.(run.id, task || undefined, undefined, {
                  attempt: attempt || undefined,
                  evidence: evidence || undefined,
                })
              }
            >
              Ask in side chat
            </button>
          )}
        </div>
        <details>
          <summary>Preview safe summary</summary>
          <pre>{summary}</pre>
          <button
            onClick={async () => {
              try {
                await navigator.clipboard.writeText(summary)
                ctx.report('Summary copied without paths or logs')
              } catch {
                ctx.report('Clipboard unavailable. Select the summary text to copy it manually.')
              }
            }}
          >
            Copy safe summary
          </button>
        </details>
      </section>
      <div className="actions diag-levels" role="group" aria-label="Diagnostic severity">
        {levels.map((x) => (
          <button
            key={x}
            aria-pressed={level === x}
            onClick={() => {
              filter(x)
              expand(true)
            }}
          >
            {x} ·{' '}
            {x === 'All events' ? events.length : matching.filter((i) => i.level === x).length}
          </button>
        ))}
      </div>
      <details
        className="diag-filters"
        open={Boolean(initial.attempt || initial.evidence) || undefined}
      >
        <summary>Filter workers, attempts and events</summary>
        <div className="inspection-filters">
          <select
            aria-label="Filter worker"
            value={task}
            onChange={(e) => {
              focus(e.target.value)
              pick('')
              check('')
            }}
          >
            <option value="">All workers</option>
            {tasks.map((t) => (
              <option key={t.id} value={t.id}>
                {title(t)}
              </option>
            ))}
          </select>
          <select
            aria-label="Filter attempt"
            value={attempt}
            onChange={(e) => {
              pick(e.target.value)
              check('')
              expand(true)
            }}
          >
            <option value="">All attempts</option>
            {attempts.map((a, index) => (
              <option key={a.id} value={a.id}>
                {tasks.find((t) => t.id === a.task)?.specialty || a.role} · #{numbered[index]} ·{' '}
                {formatTime(a.at)} · {a.status}
              </option>
            ))}
          </select>
          <select
            aria-label="Filter tool"
            value={tool}
            onChange={(e) => {
              choose(e.target.value)
              expand(true)
            }}
          >
            <option value="">All tools</option>
            {[...new Set(all.map((e) => e.tool))].map((x) => (
              <option key={x}>{x}</option>
            ))}
          </select>
          <input
            type="search"
            placeholder="Search"
            aria-label="Find an issue or event"
            value={query}
            onChange={(e) => {
              search(e.target.value)
              expand(true)
            }}
          />
          <label>
            From
            <input
              type="datetime-local"
              value={start}
              onChange={(e) => {
                from(e.target.value)
                expand(true)
              }}
            />
          </label>
          <label>
            Through
            <input
              type="datetime-local"
              value={end}
              onChange={(e) => {
                to(e.target.value)
                expand(true)
              }}
            />
          </label>
        </div>
      </details>
      {(task || tool || query || start || end || attempt || evidence || level !== 'All events') && (
        <button
          onClick={() => {
            focus('')
            choose('')
            search('')
            from('')
            to('')
            pick('')
            check('')
            filter('All events')
          }}
        >
          {evidence ? 'Selected check · ' : ''}Clear filters
        </button>
      )}
      {visible.slice(0, limit).map((i) => {
        const t = i.task
        const downstream = tasks.filter(
          (other) => t && other.dependencies?.includes(t.id) && other.status === 'queued',
        )
        const same = i.signal
          ? []
          : items.filter(
              (x) =>
                x !== i &&
                x.name === i.name &&
                x.task !== t &&
                x.level === i.level &&
                x.entries[0].tool === i.entries[0].tool,
            )
        const current = i.current
        const latest = i.entries.at(-1)!
        const linked =
          (latest.evidence && currentChecks.find((e) => e.id === latest.evidence)) || undefined
        const list = t ? (indexed.get(t.id) ?? []) : []
        const selected = list.find((a) => a.id === latest.attempt)
        return (
          <section key={i.key} className="issue" data-level={i.level}>
            <small>
              {current ? i.level : 'Previous attempt'} · {t ? title(t) + ' · ' + t.role : 'Run'} ·{' '}
              {i.entries.length}×
            </small>
            <h3>{i.name}</h3>
            <dl className="diag-answer">
              <dt>Impact</dt>
              <dd>
                {i.upstream?.length
                  ? 'This step depends on blocked work.'
                  : i.signal === 'check'
                    ? 'The check did not pass for the current revision.'
                    : i.signal === 'report'
                      ? 'A report was recorded. Check the current worker state before taking action.'
                      : impact(t, run, i.level)}{' '}
                {t?.paths?.length ? sanitized(t.paths.join(', ')) : ''}
              </dd>
              <dt>Observed</dt>
              <dd>
                {i.signal && <strong>{i.signal === 'tool' ? latest.tool : latest.label} · </strong>}
                {latest.text
                  ? latest.text.slice(0, 300) + (latest.text.length > 300 ? '…' : '')
                  : 'No specific cause was recorded.'}
              </dd>
              <dt>Confidence</dt>
              <dd>{confidence(i)}</dd>
              <dt>Saved work</dt>
              <dd>{preservation(t, run, prepared)}</dd>
              {i.level !== 'Resolved' && (
                <>
                  <dt>{i.signal ? 'What to inspect' : 'Next step'}</dt>
                  <dd>{remedy(i)}</dd>
                </>
              )}
            </dl>
            <small>
              First {formatTime(i.entries[0].at)} · Last {formatTime(latest.at)}
            </small>
            {!!i.upstream?.length &&
              i.upstream.map((worker) => (
                <button
                  key={worker.id}
                  onClick={() => ctx.follow(run.id, 'diagnostics', { task: worker.id })}
                >
                  Inspect dependency · {title(worker)}
                </button>
              ))}
            {current && !i.signal && downstream.length > 0 && (
              <p>Waiting on this worker · {downstream.map(title).join(', ')}</p>
            )}
            {!i.signal && same.length > 0 && (
              <small>
                Similar reports · {same.map((x) => (x.task ? title(x.task) : 'Run')).join(', ')}
              </small>
            )}
            <details>
              <summary>Recorded reports · {i.entries.length}</summary>
              {i.entries.slice(-30).map((e) => (
                <div key={e.id}>
                  <small>
                    {formatTime(e.at)}
                    {e.attempt &&
                      list.some((a) => a.id === e.attempt) &&
                      ' · Attempt ' + (list.findIndex((a) => a.id === e.attempt) + 1)}
                  </small>
                  <pre>{e.text}</pre>
                  {e.attempt && (
                    <button
                      onClick={() => {
                        focus(e.task ?? '')
                        pick(e.attempt!)
                        expand(true)
                      }}
                    >
                      Inspect attempt
                    </button>
                  )}
                </div>
              ))}
              {i.entries.length > 30 && <p>Earlier attempts are in the event timeline.</p>}
            </details>
            <TechnicalDetails run={run} task={t} attempt={selected} check={linked} />
            {current && i.level !== 'Resolved' && (
              <>
                {!i.signal && t?.tree && t.role === 'implementer' && (
                  <Files ctx={ctx} key={t.id + t.revision + t.status} task={t} />
                )}
                {!i.signal &&
                  i.level === 'Needs attention' &&
                  canControl &&
                  (policyHold(i) ? (
                    <button disabled>{t?.status === 'interrupted' ? 'Resume' : 'Retry'}</button>
                  ) : (
                    <Controls run={run} ctx={ctx} task={t?.id} status={t?.status} />
                  ))}
                <div className="actions">
                  {trustHold && !i.signal && run.project === ctx.project.id && (
                    <button onClick={() => ctx.panel('projects')}>Projects and trust</button>
                  )}
                  {!i.signal && t?.role === 'coordinator' && run.project === ctx.project.id && (
                    <button onClick={() => ctx.panel('git')}>Inspect Git changes</button>
                  )}
                  {(i.name === 'Waiting for allowance' || t?.usageWait) &&
                    run.project === ctx.project.id && (
                      <button onClick={() => ctx.panel('background')}>
                        Daily limits and provider windows
                      </button>
                    )}
                  {t && canAsk && (
                    <button
                      onClick={() =>
                        ctx.askSide?.(run.id, t.id, undefined, {
                          attempt: latest.attempt,
                          evidence: latest.evidence,
                        })
                      }
                    >
                      Ask about worker
                    </button>
                  )}
                  {((!i.signal && run.editing) || linked) && (
                    <button
                      onClick={() =>
                        ctx.follow(run.id, 'check', {
                          task: t?.id ?? latest.task,
                          evidence: linked?.id,
                          ...(typeof linked?.attempt === 'string' ? { attempt: linked.attempt } : {}),
                        })
                      }
                    >
                      {linked ? 'View failed check' : 'Verification'}
                    </button>
                  )}
                  {[
                    'Access needs attention',
                    'Usage limit reached',
                    'Repeated tool failure',
                    'Required tool unavailable',
                    'Native Persistent mode is unavailable',
                  ].includes(i.name) &&
                    run.project === ctx.project.id && (
                      <button onClick={() => ctx.panel('settings')}>
                        {i.name === 'Required tool unavailable'
                          ? 'Check tool setup'
                          : 'Open settings'}
                      </button>
                    )}
                </div>
              </>
            )}
          </section>
        )
      })}
      {visible.length > limit && (
        <button onClick={() => more(limit + 24)}>
          Show more issues · {visible.length - limit} remaining
        </button>
      )}
      {level === 'All events' && matching.some((i) => i.level === 'Resolved') && (
        <button className="diag-resolved" onClick={() => filter('Resolved')}>
          View resolved issues separately
        </button>
      )}
      {level !== 'All events' && !matching.some((i) => i.level === level) && !shown.length && (
        <p>No matching issues or events.</p>
      )}
      <details open={expanded} onToggle={(e) => expand(e.currentTarget.open)}>
        <summary>Event timeline · {shown.length}</summary>
        {expanded &&
          (shown.length ? (
            <EventWindow
              key={JSON.stringify([task, attempt, query, level, tool, start, end, evidence])}
              items={shown}
              ctx={ctx}
              canAsk={canAsk}
              run={run}
              filter={
                end
                  ? 'Historical cutoff · ' + formatTime(Date.parse(end))
                  : running(run.status)
                    ? 'Live updates'
                    : 'Recorded history'
              }
            />
          ) : (
            <p>No events match these filters.</p>
          ))}
      </details>
    </div>
  )
}
