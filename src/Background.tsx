import { invoke } from '@tauri-apps/api/core'
import { useEffect, useState } from 'react'
import type { Context } from './App'
import {
  errorText,
  formatTime,
  forChat,
  type Goal,
  type GoalPolicy,
  type OperatingPolicy,
  type Project,
  type Run,
} from './model'
import { bytes } from './libraryModel'
import { Operating, Options, Limits, type Load } from './Operating'
import { Startup } from './Startup'

const categories = {
  backlog: 'Backlog',
  bugs: 'Bugs',
  connector: 'Connector requests',
  performance: 'Performance',
  polish: 'Polish',
  visuals: 'Visuals',
  debt: 'Technical debt',
  tests: 'Tests',
  documentation: 'Documentation',
  creative: 'Creative work',
}
const lines = (s: string) =>
  s
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter(Boolean)
function Policy({ ctx, onSave }: { ctx: Context; onSave: Save }) {
  const p = ctx.project
  const policy: GoalPolicy = p.proactivePolicy ?? {
    allowed: [],
    within: [],
    exclude: [],
    boundaries: '',
  }
  const [allowed, allow] = useState(policy.allowed)
  const [enabled, enable] = useState(!!p.proactive)
  const [within, set] = useState(policy.within.join('\n'))
  const [exclude, omit] = useState(policy.exclude.join('\n'))
  const [boundaries, limit] = useState(policy.boundaries)
  const version = p.proactiveVersion ?? 0
  return (
    <details>
      <summary>Project permissions · {p.proactive ? 'Enabled' : 'Disabled'}</summary>
      <div className="stack">
        <p>
          Only the goals you authorize can run. With no eligible goals, the queue stops. Backlog
          items, defects and Connector requests go first.
        </p>
        {(!p.git || !p.trusted) && (
          <p className="warning">
            Enable proactive work in a trusted project with a Git baseline.{' '}
            <button onClick={() => ctx.panel('projects')}>Projects and trust</button>
          </p>
        )}
        <label>
          <input
            type="checkbox"
            checked={enabled}
            disabled={!enabled && (!p.git || !p.trusted)}
            onChange={(e) => enable(e.target.checked)}
          />
          Enable proactive work in {p.name}
        </label>
        <Options options={categories} value={allowed} onChange={allow} />
        <div className="fields">
          <label>
            Allowed paths
            <textarea
              rows={3}
              placeholder="src/game"
              value={within}
              onChange={(e) => set(e.target.value)}
            />
          </label>
          <label>
            Excluded paths
            <textarea
              rows={3}
              placeholder="src/game/writing"
              value={exclude}
              onChange={(e) => omit(e.target.value)}
            />
          </label>
        </div>
        <p>
          One relative path per line. If a folder contains an exclusion, assign a more specific path
          for that goal.
        </p>
        <label>
          Additional instructions
          <textarea
            rows={3}
            maxLength={4000}
            value={boundaries}
            onChange={(e) => limit(e.target.value)}
            placeholder="Keep the published level layout unchanged."
          />
        </label>
        {p.proactive && (
          <p>Changing these settings stops active goals. Review each one to restart it.</p>
        )}
        <div className="actions">
          <button
            onClick={() =>
              onSave({
                op: 'configure',
                version,
                enabled,
                allowed,
                within: lines(within),
                exclude: lines(exclude),
                boundaries,
              })
            }
          >
            Apply project permissions
          </button>
        </div>
      </div>
    </details>
  )
}
type Save = (change: Record<string, unknown>) => Promise<boolean>
export function GoalEditor({
  entry,
  save,
  cancel,
  project,
}: {
  entry?: Goal
  save: Save
  cancel: () => void
  project?: Project
}) {
  const [objective, edit] = useState(entry?.objective ?? '')
  const [paths, choose] = useState(entry?.paths.join('\n') ?? '')
  const [checks, check] = useState(entry?.checks.join('\n') ?? '')
  const [category, assign] = useState(entry?.category ?? 'backlog')
  const [priority, rank] = useState(entry?.priority ?? 'normal')
  const [schedule, setSchedule] = useState(
    !entry?.schedule
      ? 'once'
      : entry.schedule.total === 1 && entry.schedule.windowHours
        ? 'window'
        : 'repeat',
  )
  const [delay, setDelay] = useState(String(entry?.schedule?.afterHours ?? 0))
  const [interval, setInterval] = useState(String(entry?.schedule?.intervalHours || 24))
  const [total, setTotal] = useState(String(entry?.schedule?.total ?? 2))
  const [hours, setHours] = useState(String(entry?.schedule?.windowHours ?? ''))
  const repeat = schedule !== 'once'
  const bounded = schedule === 'window'
  const count = bounded ? 1 : Number(total)
  const assigned = lines(paths)
  const criteria = lines(checks)
  const policy = project?.proactive ? project.proactivePolicy : undefined
  const issue =
    bytes(objective) > 8000
      ? 'Shorten the objective to 8,000 bytes.'
      : assigned.length > 64 || assigned.some((p) => bytes(p) > 512)
        ? 'Choose up to 64 paths of at most 512 bytes each.'
        : criteria.length > 32 || criteria.some((c) => bytes(c) > 500)
          ? 'Use up to 32 acceptance criteria of at most 500 bytes each.'
          : repeat && project && (!project.proactive || !project.trusted || !project.git)
            ? 'Scheduled work needs proactive access, a trusted project and a Git baseline. Review Project permissions above.'
            : policy && !policy.allowed.includes(category)
              ? 'This category is disabled. Choose an allowed category or review Project permissions.'
              : ''
  const singleDelay = !bounded && count === 1 && !hours ? 1 : 0
  const valid = (v: string, min: number, max: number) =>
    /^\d+$/.test(v) && Number(v) >= min && Number(v) <= max
  const invalid =
    repeat &&
    !(
      valid(delay, singleDelay, 720) &&
      ((!hours && !bounded) || valid(hours, 1, 720)) &&
      (bounded || valid(total, 1, 31)) &&
      (count === 1 || valid(interval, 1, 720))
    )
  return (
    <div className="stack">
      <label>
        Objective
        <textarea
          rows={3}
          value={objective}
          maxLength={8000}
          onChange={(e) => edit(e.target.value)}
          placeholder="What should be true when this is finished?"
        />
      </label>
      <div className="fields">
        <label>
          Category
          <select value={category} onChange={(e) => assign(e.target.value)}>
            {Object.entries(categories).map(([k, v]) => (
              <option key={k} value={k}>
                {v}
              </option>
            ))}
          </select>
        </label>
        <label>
          Priority
          <select value={priority} onChange={(e) => rank(e.target.value)}>
            {['low', 'normal', 'high', 'urgent'].map((k) => (
              <option key={k} value={k}>
                {k}
              </option>
            ))}
          </select>
        </label>
        <label>
          Assigned paths
          <textarea
            rows={3}
            value={paths}
            onChange={(e) => choose(e.target.value)}
            placeholder="One relative path per line"
          />
        </label>
        <label>
          Acceptance criteria
          <textarea
            rows={3}
            value={checks}
            onChange={(e) => check(e.target.value)}
            placeholder="One check per line"
          />
        </label>
      </div>
      {policy && (
        <details>
          <summary>Saved project boundaries</summary>
          <p>
            Allowed categories ·{' '}
            {policy.allowed
              .map((id) => categories[id as keyof typeof categories] ?? id)
              .join(', ') || 'None'}
          </p>
          <p>Allowed paths · {policy.within.join(', ') || 'None'}</p>
          {!!policy.exclude.length && <p>Excluded paths · {policy.exclude.join(', ')}</p>}
          {policy.boundaries && <pre>{policy.boundaries}</pre>}
        </details>
      )}
      <label>
        Run schedule
        <select value={schedule} onChange={(e) => setSchedule(e.target.value)}>
          <option value="once">Once when eligible</option>
          <option value="window">One run with a work window</option>
          <option value="repeat">Work window, delay or repeat</option>
        </select>
      </label>
      {repeat && (
        <>
          <div className="fields">
            {!bounded && (
              <label>
                Total runs
                <input
                  type="number"
                  min={1}
                  max={31}
                  value={total}
                  onChange={(e) => setTotal(e.target.value)}
                />
              </label>
            )}
            <label>
              Start after hours
              <input
                type="number"
                min={singleDelay}
                max={720}
                value={delay}
                onChange={(e) => setDelay(e.target.value)}
              />
            </label>
            {count !== 1 && (
              <label>
                Hours after each success
                <input
                  type="number"
                  min={1}
                  max={720}
                  value={interval}
                  onChange={(e) => setInterval(e.target.value)}
                />
              </label>
            )}
            <label>
              Work window in hours
              <input
                type="text"
                inputMode="numeric"
                placeholder={bounded ? 'Required' : 'Optional'}
                value={hours}
                onChange={(e) => setHours(e.target.value)}
              />
            </label>
          </div>
          {invalid ? (
            <p role="alert">
              {bounded
                ? 'Choose a work window of 1–720 whole hours and a delay of 0–720 hours.'
                : 'Use 1–31 runs and whole hours up to 720. For a single run, add a delay or work window of at least one hour. Repeats need at least an hour between runs.'}
            </p>
          ) : (
            <p>
              New authorization for {count} {count === 1 ? 'run' : 'runs'} starting{' '}
              {Number(delay) === 0 ? 'when eligible' : 'after ' + Number(delay) + ' h'}. Each can
              use your allowance. Enable proactive work first. Pauses and limits still apply. Missed
              intervals never accumulate.
              {hours &&
                ' The window closes ' +
                  hours +
                  ' h after each run becomes eligible, even during sleep or a usage hold. Unfinished work pauses at the next checkpoint. A commit in progress can finish.'}
            </p>
          )}
        </>
      )}
      {issue && <p role="alert">{issue}</p>}
      {!repeat && project && !project.proactive && (
        <p>This objective will wait until proactive work is enabled for this project.</p>
      )}
      {!!entry?.started && (
        <p className="warning">
          {entry.started} previously started. Saving creates a new authorization and resets the
          count. Earlier runs will not be subtracted.
        </p>
      )}
      <small>
        Authorization allows model usage and verified project edits under the saved limits and Git
        settings. Publication needs separate approval.
      </small>
      <div className="actions">
        <button
          className="primary"
          disabled={invalid || !!issue || !assigned.length || !objective.trim()}
          onClick={async () => {
            if (
              await save({
                op: 'save',
                entry: entry?.id,
                version: entry?.version ?? 0,
                objective,
                category,
                priority,
                schedule: repeat
                  ? {
                      afterHours: Number(delay),
                      total: count,
                      intervalHours: count === 1 ? 0 : Number(interval),
                      ...(hours ? { windowHours: Number(hours) } : {}),
                    }
                  : null,
                checks: criteria,
                paths: assigned,
              })
            )
              cancel()
          }}
        >
          Review and authorize
        </button>
        <button onClick={cancel}>Cancel</button>
      </div>
    </div>
  )
}
export function GoalWindow({ goal, status, save }: { goal: Goal; status?: string; save: Save }) {
  const hours = goal.schedule?.windowHours
  if (!hours) return null
  const end =
    goal.status === 'pending' && goal.nextAt ? goal.nextAt + hours * 3_600_000 : goal.windowUntil
  return (
    <>
      <p>
        {hours} h work window
        {end && (goal.windowExpired ? ' · Closed ' : ' · Closes ') + new Date(end).toLocaleString()}
      </p>
      {goal.status === 'assigned' && goal.windowExpired && (
        <>
          <p>
            Renew this occurrence to continue from its checkpoint. Completed steps, manual pauses
            and usage limits stay in place.
          </p>
          <button
            disabled={!status || !['paused', 'interrupted', 'blocked'].includes(status)}
            onClick={() =>
              save({
                op: 'renew',
                entry: goal.id,
                version: goal.version,
                schedule: goal.schedule,
                objective: goal.objective,
                category: goal.category,
                paths: goal.paths,
                checks: goal.checks,
              })
            }
          >
            Review and renew for {hours} h
          </button>
        </>
      )}
    </>
  )
}
function StopGoal({ goal, save }: { goal: Goal; save: Save }) {
  const [op, ask] = useState<'pause' | 'retire'>()
  if (op)
    return (
      <div className="stack">
        <p className="warning">
          {op === 'retire' ? 'Retire this objective?' : 'Pause this objective?'} This cancels any
          active run, including paused work, and stops future occurrences. Restarting requires new
          authorization. To keep a checkpoint, use the run controls instead.
        </p>
        <div className="actions">
          <button onClick={() => ask(undefined)}>Keep objective</button>
          <button
            onClick={async () => {
              if (await save({ op, entry: goal.id, version: goal.version })) ask(undefined)
            }}
          >
            {op === 'retire' ? 'Confirm retirement' : 'Confirm pause and cancel active run'}
          </button>
        </div>
      </div>
    )
  return (
    <>
      {['pending', 'assigned'].includes(goal.status) && (
        <button onClick={() => ask('pause')}>Pause goal</button>
      )}
      <button onClick={() => ask('retire')}>Retire</button>
    </>
  )
}

const pastGoal = (g: Goal) => ['retired', 'completed', 'cancelled'].includes(g.status)
function needsReview(goal: Goal, run?: Run) {
  return (
    !pastGoal(goal) &&
    (goal.status === 'paused' ||
      (goal.status === 'assigned' &&
        (goal.windowExpired ||
          !run ||
          ['paused', 'blocked', 'interrupted', 'ready_to_test'].includes(run.status))))
  )
}

export function Goals({ ctx, save }: { ctx: Context; save: Save }) {
  const [edit, select] = useState<Goal | 'new'>()
  const [past, toggle] = useState(false)
  const [filter, show] = useState('all')
  const [search, find] = useState('')
  const goals = ctx.state.goals.filter((g) => g.project === ctx.project.id)
  const runs = new Map(
    ctx.state.runs.filter((r) => r.project === ctx.project.id && !r.side).map((r) => [r.id, r]),
  )
  const attention = goals.filter((g) => needsReview(g, runs.get(g.run ?? '')))
  const scheduled = goals.filter((g) => g.schedule && !pastGoal(g))
  const current = past ? goals : goals.filter((g) => !pastGoal(g))
  const queue = filter === 'attention' ? attention : filter === 'scheduled' ? scheduled : current
  const query = search.trim().toLowerCase()
  const shown = queue
    .filter(
      (g) =>
        !query ||
        [g.objective, g.category, ...g.paths, ...g.checks].join(' ').toLowerCase().includes(query),
    )
    .sort((a, b) => b.at - a.at)
  return (
    <>
      <div className="row">
        <h3 className="grow">Objectives</h3>
        {filter === 'all' && (
          <label>
            <input type="checkbox" checked={past} onChange={(e) => toggle(e.target.checked)} />
            Show past
          </label>
        )}
        {!edit && <button onClick={() => select('new')}>Add objective</button>}
      </div>
      {!ctx.project.proactive && goals.some((g) => g.status === 'pending') && (
        <p className="warning">
          Pending objectives are waiting for proactive work to be enabled in Project permissions.
        </p>
      )}
      {goals.length > 0 && (
        <div className="fields">
          <input
            type="search"
            aria-label="Search objectives and paths"
            placeholder="Search objectives and paths"
            value={search}
            onChange={(e) => find(e.target.value)}
          />
          <select
            aria-label="Objective queue"
            value={filter}
            onChange={(e) => show(e.target.value)}
          >
            <option value="all">
              {past ? 'All objectives' : 'Current objectives'} · {current.length}
            </option>
            <option value="attention">Needs attention · {attention.length}</option>
            <option value="scheduled">Scheduled · {scheduled.length}</option>
          </select>
        </div>
      )}
      {edit && (
        <GoalEditor
          key={edit === 'new' ? edit : edit.id}
          entry={edit === 'new' ? undefined : edit}
          project={ctx.project}
          save={save}
          cancel={() => select(undefined)}
        />
      )}
      {!shown.length && !edit && (
        <p>
          {query || filter !== 'all'
            ? 'No matching objectives.'
            : past
              ? 'No objectives yet.'
              : 'No active objectives. Work stops here.'}
        </p>
      )}
      {shown.map((g) => {
        const run = runs.get(g.run ?? '')
        const linked = g.run ? run : runs.get(g.previous ?? '')
        const chat =
          linked &&
          ctx.state.chats.find(
            (c) =>
              c.id === linked.chat &&
              c.project === g.project &&
              c.branch === linked.branch &&
              !c.archived &&
              !c.side,
          )
        return (
          <details key={g.id}>
            <summary>
              {g.objective.slice(0, 120)} ·{' '}
              {g.status === 'assigned' && g.windowExpired
                ? 'Window closed'
                : run && g.status === 'assigned'
                  ? run.status.replaceAll('_', ' ')
                  : g.status}
              {g.schedule && ' · ' + (g.started ?? 0) + '/' + g.schedule.total + ' started'}
            </summary>
            <p>
              {categories[g.category as keyof typeof categories]} · {g.priority} ·{' '}
              {formatTime(g.at)}
            </p>
            {g.schedule && (
              <p>
                {g.started ?? 0} of {g.schedule.total} started
                {g.schedule.total > 1 && ' · ' + g.schedule.intervalHours + ' h after each success'}
                {g.status === 'pending' &&
                  g.nextAt &&
                  ' · Eligible from ' + new Date(g.nextAt).toLocaleString()}
              </p>
            )}
            <GoalWindow goal={g} status={run?.status} save={save} />
            <pre>{g.objective}</pre>
            <p>{g.paths.join(', ')}</p>
            {g.checks.map((c, i) => (
              <p key={i}>{c}</p>
            ))}
            {(g.reason || run?.reason) && <p>{g.reason || run?.reason}</p>}
            <div className="actions">
              {chat && (
                <button onClick={() => ctx.navigate(forChat(chat))}>
                  {run ? 'Open session' : 'Previous session'}
                </button>
              )}
              {chat && run && g.status === 'assigned' && (
                <>
                  <button onClick={() => ctx.follow(run.id, 'activity')}>Run controls</button>
                  {run.status === 'ready_to_test' && (
                    <button onClick={() => ctx.follow(run.id, 'check')}>Review result</button>
                  )}
                  {run.status === 'blocked' && (
                    <button onClick={() => ctx.follow(run.id, 'diagnostics')}>
                      Inspect blocker
                    </button>
                  )}
                </>
              )}
              {g.status !== 'assigned' && !edit && (
                <button onClick={() => select(g)}>
                  {g.status === 'pending' ? 'Edit' : 'Review and restart'}
                </button>
              )}
              {!pastGoal(g) && (
                <StopGoal
                  key={JSON.stringify([g.version, g.status, g.run, run?.status])}
                  goal={g}
                  save={save}
                />
              )}
            </div>
          </details>
        )
      })}
    </>
  )
}
export type Change = (key: string, value: unknown, local?: boolean) => Promise<boolean>
export default function Background({ ctx }: { ctx: Context }) {
  const global = ctx.state.settings.find((s) => s.id === 'global')!
  const [load, set] = useState<Load>()
  const [busy, wait] = useState(false)
  const [problem, report] = useState('')
  const [message, show] = useState('')
  const [fault, fail] = useState('')
  useEffect(() => {
    let stop = false
    let timer: number
    const read = async () => {
      try {
        const result = await invoke<Load>('operating_status', {
          project: ctx.project.id,
        })
        if (!stop) {
          set(result)
          fail('')
        }
      } catch (e) {
        if (!stop) fail(errorText(e))
      } finally {
        if (!stop) timer = window.setTimeout(read, 3000)
      }
    }
    void read()
    return () => {
      stop = true
      clearTimeout(timer)
    }
  }, [ctx.project.id])
  async function send(doIt: () => Promise<unknown>) {
    wait(true)
    report('')
    show('')
    try {
      await doIt()
      show('Saved')
      return true
    } catch (e) {
      report(errorText(e))
      return false
    } finally {
      wait(false)
    }
  }
  const change: Change = (key, value, local = false) =>
    send(() =>
      ctx.act({
        kind: 'configure',
        key,
        value,
        target: local ? 'project' : 'global',
        version: (local ? ctx.project : global).preferencesRevision ?? 0,
      }),
    )
  const save: Save = (change) => send(() => ctx.act({ kind: 'goal', change }))
  const setting = (
    k: 'resumeAssigned' | 'resumeProactive' | 'notify' | 'keepAwake',
    label: string,
  ) => (
    <label>
      <input type="checkbox" checked={!!global[k]} onChange={(e) => change(k, e.target.checked)} />
      {label}
    </label>
  )
  const environment: OperatingPolicy | undefined = global.environment ?? load?.environment
  return (
    <div className="operating">
      <fieldset disabled={busy}>
        <div className="row">
          <strong className="grow">{ctx.project.name}</strong>
          <button onClick={() => ctx.panel('board')}>Task board</button>
          <button onClick={() => ctx.panel('activity')}>Activity</button>
          <button onClick={() => change('pauseProactive', !global.pauseProactive)}>
            {global.pauseProactive
              ? 'Resume proactive work everywhere'
              : 'Pause proactive work everywhere'}
          </button>
        </div>
        {global.pauseProactive && (
          <p className="warning">Proactive work is paused across all projects.</p>
        )}
        <Policy ctx={ctx} onSave={save} key={ctx.project.proactiveVersion ?? 0} />
        <Goals ctx={ctx} save={save} />
        <h3>Usage and performance</h3>
        {fault && (
          <p role="alert" className="warning">
            {fault}
          </p>
        )}
        {load ? (
          <Limits ctx={ctx} data={load} change={change} />
        ) : (
          !fault && <p>Reading device and provider reports…</p>
        )}
        <h3>Windows and all projects</h3>
        <details>
          <summary>Startup and recovery</summary>
          <div className="stack">
            <Startup />
            {setting('resumeAssigned', 'Resume assigned work on restart')}
            {setting('resumeProactive', 'Resume proactive work on restart')}
            <p>Other interrupted work remains paused for review in Activity.</p>
          </div>
        </details>
        {environment && load && (
          <Operating
            key={JSON.stringify(global.environment)}
            initial={environment}
            data={load}
            change={change}
            notify={setting('notify', 'Grouped notifications')}
            power={setting('keepAwake', 'Keep this PC awake while working on AC power')}
          />
        )}
      </fieldset>
      {problem ? (
        <p className="warning" role="alert">
          {problem}
        </p>
      ) : (
        message && (
          <small className="success" role="status">
            {message}
          </small>
        )
      )}
    </div>
  )
}
