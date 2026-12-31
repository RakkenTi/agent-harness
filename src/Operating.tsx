import { useState, type ReactNode } from 'react'
import { formatTime, type UsagePlan, type OperatingPolicy, type Lane } from './model'
import type { Change } from './Background'
import type { Context } from './App'

type Cooldown = { until: number; reason: string }
type Windows = { primary?: WindowReport; secondary?: WindowReport }
type WindowReport = { used_percent?: number; resets_at?: number; window_minutes?: number }
type Total = { assigned: number; proactive: number }
export type Load = {
  environment: OperatingPolicy
  slots: number
  profile: string
  pressure?: string
  alertsMuted: boolean
  sample: {
    at: number
    cpu?: number
    gpu?: number
    available?: number
    free?: number
    ac?: boolean
    powerActive: boolean
    powerError: boolean
  }
  usage: {
    throughput: number
    provider?: { at: number; limits: Windows }
    cooldown?: Cooldown
    persistent?: Cooldown
    standard?: Cooldown
    global: Total
    project: Total
  }
}
const profiles = {
  maximum: 'Maximum performance',
  balanced: 'Balanced',
  background: 'Background',
  custom: 'Custom',
}
const blank: Lane = { reserve: 0, dailyTokens: 0, temporaryReserve: 0, until: 0 }
const defaults: UsagePlan = { mode: 'unrestricted', assigned: blank, proactive: blank }
const time = (mins: number) =>
  [Math.floor(mins / 60), mins % 60].map((n) => n.toString().padStart(2, '0')).join(':')
const minutes = (time: string) => {
  const [h, m] = time.split(':').map(Number)
  return h * 60 + m
}
const dateTime = (at: number) =>
  at ? new Date(at - new Date(at).getTimezoneOffset() * 60000).toISOString().slice(0, 16) : ''
const percent = (v?: number) => (v == null ? 'Unknown' : Math.round(v) + '%')
const gib = (v?: number) => (v == null ? 'Unknown' : (v / 1073741824).toFixed(1) + ' GiB')
const profile = (key: string) => profiles[key as keyof typeof profiles] ?? key
export function Options({
  options,
  value,
  onChange,
}: {
  options: Record<string, string>
  value: string[]
  onChange: (next: string[]) => void
}) {
  return (
    <div className="options">
      {Object.entries(options).map(([key, label]) => (
        <label key={key}>
          <input
            type="checkbox"
            checked={value.includes(key)}
            onChange={(e) =>
              onChange(e.target.checked ? [...value, key] : value.filter((s) => s !== key))
            }
          />
          {label}
        </label>
      ))}
    </div>
  )
}
function Allowance({
  initial,
  local,
  change,
  totals,
}: {
  initial?: UsagePlan
  local: boolean
  change: Change
  totals: Total
}) {
  const [plan, edit] = useState(initial ?? { ...defaults, mode: local ? 'inherit' : 'unrestricted' })
  const set = (kind: 'assigned' | 'proactive', values: Partial<Lane>) =>
    edit({ ...plan, [kind]: { ...plan[kind], ...values } })
  const lane = (name: 'assigned' | 'proactive', title: string) => {
    const rule = plan[name]
    return (
      <section>
        <h3>
          {title} · {totals[name].toLocaleString()} measured tokens in 24 hours
        </h3>
        <div className="fields">
          <label>
            24-hour allowance
            <input
              type="number"
              aria-label={title + ' token allowance'}
              min={0}
              max={1e12}
              value={rule.dailyTokens}
              onChange={(e) => set(name, { dailyTokens: Number(e.target.value) })}
            />
          </label>
          <label>
            Reserve (%)
            <input
              type="number"
              aria-label={title + ' reserve'}
              min={0}
              max={100}
              value={rule.reserve}
              onChange={(e) => set(name, { reserve: Number(e.target.value) })}
            />
          </label>
          <label>
            Temporary reserve (%)
            <input
              type="number"
              aria-label={title + ' temporary reserve'}
              min={0}
              max={100}
              value={rule.temporaryReserve}
              onChange={(e) => set(name, { temporaryReserve: Number(e.target.value) })}
            />
          </label>
          <label>
            Temporary reserve ends
            <input
              type="datetime-local"
              aria-label={title + ' reserve expiry'}
              value={dateTime(rule.until)}
              onChange={(e) => set(name, { until: Date.parse(e.target.value) || 0 })}
            />
          </label>
        </div>
      </section>
    )
  }
  return (
    <details>
      <summary>
        {local ? 'This project' : 'All projects'} ·{' '}
        {initial?.mode ?? (local ? 'inherit' : 'unrestricted')}
      </summary>
      <div className="stack">
        <p>
          Reported in 24 hours · {totals.assigned.toLocaleString()} assigned ·{' '}
          {totals.proactive.toLocaleString()} proactive
        </p>
        <label>
          Usage policy{' '}
          <select
            aria-label={local ? 'Project usage policy' : 'Global usage policy'}
            value={plan.mode}
            onChange={(e) => edit({ ...plan, mode: e.target.value })}
          >
            {local && <option value="inherit">Use global settings</option>}
            <option value="unrestricted">Unrestricted</option>
            <option value="adaptive">Adaptive</option>
            <option value="custom">Custom</option>
          </select>
        </label>
        {local && <p>The global reserve and 24-hour allowance still apply. A project can set stricter limits.</p>}
        {plan.mode === 'adaptive' && (
          <p>
            Reserves taper toward the provider’s reported reset. Assigned work keeps up to 5% and
            proactive work up to 30% available, with your reserve as the minimum.
          </p>
        )}
        {['adaptive', 'custom'].includes(plan.mode) && (
          <>
            <p>
              Zero means no token cap. The allowance counts reported tokens, including cached input.
              A reserve holds new model work when reported usage reaches the threshold. Active workers
              and delayed reports can overshoot. Local verification and delivery can continue.
            </p>
            <p>
              A temporary reserve overrides the normal reserve until the chosen local time. Provider
              percentages require a reported reset.
            </p>
            {lane('assigned', 'Assigned')}
            {lane('proactive', 'Proactive')}
          </>
        )}
        <div className="actions">
          <button onClick={() => change('usagePlan', plan.mode === 'inherit' ? null : plan, local)}>
            Save {local ? 'project' : 'global'} usage
          </button>
        </div>
      </div>
    </details>
  )
}
function Report({ label, data }: { label: string; data?: WindowReport }) {
  if (data?.used_percent == null) return null
  const until = data.resets_at ? (data.resets_at < 1e11 ? data.resets_at * 1000 : data.resets_at) : 0
  return (
    <p>
      {label} · {percent(data.used_percent)} used ·{' '}
      {until ? (until > Date.now() ? 'Reset due ' : 'Last reset ') + formatTime(until) : 'Reset unknown'}
    </p>
  )
}
export function Limits({ ctx, data, change }: { ctx: Context; data: Load; change: Change }) {
  const global = ctx.state.settings.find((s) => s.id === 'global')!
  const { usage, sample } = data
  const cooldowns = [usage.cooldown, usage.persistent, usage.standard]
  return (
    <>
      <div className="indicator">
        <strong>
          {profile(data.profile)} · {data.slots} worker {data.slots === 1 ? 'slot' : 'slots'}
        </strong>
        {data.pressure && <p className="warning">{data.pressure}</p>}
        <p>
          CPU {percent(sample.cpu)} · GPU {percent(sample.gpu)} · Free memory {gib(sample.available)} ·
          Free staging space {gib(sample.free)}
        </p>
        <p>{usage.throughput} attempts completed in the last hour</p>
        {cooldowns.map((c, i) =>
          c && c.until > Date.now() ? (
            <p key={i} className="warning">
              {c.reason} · Recheck {formatTime(c.until)}
            </p>
          ) : null,
        )}
      </div>
      <details>
        <summary>
          Provider limits · {usage.provider ? formatTime(usage.provider.at) : 'No report'}
        </summary>
        {usage.provider ? (
          <>
            <Report label="Primary" data={usage.provider.limits.primary} />
            <Report label="Secondary" data={usage.provider.limits.secondary} />
          </>
        ) : (
          <p>The installed runtime has yet to report a usage window.</p>
        )}
        <p>
          The last reported windows may differ from current availability. Cumulative billing totals do
          not indicate remaining context.
        </p>
      </details>
      <Allowance
        initial={global.usagePlan}
        key={'global' + JSON.stringify(global.usagePlan)}
        local={false}
        totals={usage.global}
        change={change}
      />
      <Allowance
        initial={ctx.project.usagePlan}
        key={'project' + JSON.stringify(ctx.project.usagePlan)}
        local
        totals={usage.project}
        change={change}
      />
    </>
  )
}
export function Operating({
  initial,
  data,
  change,
  power,
  notify,
}: {
  initial: OperatingPolicy
  data: Load
  change: Change
  power: ReactNode
  notify: ReactNode
}) {
  const [p, update] = useState(initial)
  const [names, watch] = useState(initial.foreground.join('\n'))
  const set = (patch: Partial<OperatingPolicy>) => update({ ...p, ...patch })
  const pick = (key: 'profile' | 'alternate', label: string) => (
    <label>
      {label}
      <select value={p[key]} onChange={(e) => set({ [key]: e.target.value })}>
        {Object.entries(profiles).map(([k, v]) => (
          <option key={k} value={k}>
            {v}
          </option>
        ))}
      </select>
    </label>
  )
  const number = (
    key: 'cpu' | 'gpu' | 'memoryMib' | 'customWorkers',
    label: string,
    min: number,
    max: number,
  ) => (
    <label>
      {label}
      <input
        type="number"
        value={p[key]}
        min={min}
        max={max}
        onChange={(e) => set({ [key]: Number(e.target.value) })}
      />
    </label>
  )
  const { sample } = data
  const save = () =>
    change('environment', {
      ...p,
      foreground: names
        .split(/\r?\n/)
        .map((n) => n.trim())
        .filter(Boolean),
    })
  return (
    <details>
      <summary>Device, power and notifications</summary>
      <div className="stack">
        <h3>Performance</h3>
        <div className="fields">
          {pick('profile', 'Normal profile')}
          {pick('alternate', 'When a watched app is active')}
        </div>
        <label>
          Watched applications
          <textarea
            rows={2}
            value={names}
            onChange={(e) => watch(e.target.value)}
            placeholder="One filename per line, such as obs64.exe"
          />
        </label>
        <p>
          Only executable names are compared locally while this list is in use. Active windows and titles
          stay out of the history.
        </p>
        {[p.profile, p.alternate].includes('custom') && (
          <div className="fields">
            {number('customWorkers', 'Worker limit', 1, 32)}
            {number('cpu', 'CPU ceiling (%)', 20, 100)}
            {number('gpu', 'GPU ceiling (%)', 20, 100)}
            {number('memoryMib', 'Memory reserve (MiB)', 768, 1048576)}
          </div>
        )}
        <h3>Power · {sample.ac == null ? 'Unknown source' : sample.ac ? 'AC' : 'Battery'}</h3>
        {power}
        <Options
          options={{
            assigned: 'Assigned work',
            proactive: 'Proactive work',
            media: 'Captures',
            release: 'Publishing',
          }}
          value={p.awake}
          onChange={(awake) => set({ awake })}
        />
        <p>
          {sample.powerError
            ? 'Power request failed.'
            : sample.powerActive
              ? 'Sleep prevention active.'
              : 'No active power request.'}{' '}
          The display may turn off. Manual sleep and shutdown remain available.
        </p>
        <h3>Notifications · {data.alertsMuted ? 'Suppressed' : 'Outside quiet periods'}</h3>
        {notify}
        <Options
          options={{
            milestone: 'Milestones',
            ready: 'Ready for review and testing',
            blocked: 'Blocked work',
            decision: 'Interrupted workers needing a decision',
            limit: 'Subscription and credit holds',
            routes: 'Plans awaiting worker route review',
          }}
          value={p.alerts}
          onChange={(alerts) => set({ alerts })}
        />
        <small>
          Desktop previews show counts only. Open Work notifications to inspect the affected work.
        </small>
        <label>
          <input
            type="checkbox"
            checked={p.suppressFullscreen}
            onChange={(e) => set({ suppressFullscreen: e.target.checked })}
          />
          Suppress during fullscreen and presentations
        </label>
        <label>
          <input type="checkbox" checked={p.quiet} onChange={(e) => set({ quiet: e.target.checked })} />
          Use quiet hours
        </label>
        {p.quiet && (
          <div className="fields">
            {(['start', 'end'] as const).map((k) => (
              <label key={k}>
                {k === 'start' ? 'From' : 'Until'}
                <input
                  type="time"
                  value={time(p[k])}
                  onChange={(e) => e.target.value && set({ [k]: minutes(e.target.value) })}
                />
              </label>
            ))}
          </div>
        )}
        <div className="actions">
          <button onClick={save}>Save device preferences</button>
        </div>
      </div>
    </details>
  )
}
