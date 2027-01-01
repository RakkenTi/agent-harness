import { useEffect, useState, useSyncExternalStore } from 'react'
import { Gauge, RefreshCw } from 'lucide-react'
import './provider-overview.css'

type Limit = { label: string; left: number; reset?: number }
export type Reading = {
  at: number
  connection: string
  verified?: boolean
  limits?: Limit[]
  balance?: string
  note?: string
  model?: string
}
type Lane = {
  id: string
  available: boolean
  reason: string
  directSetup?: { status: string; model?: string }
}
type Readings = Record<string, Reading | undefined>
const services = [
  ['chatgpt-astra', 'OpenAI', 'ChatGPT subscription'],
  ['deepseek-api', 'DeepSeek', 'API credits'],
  ['google-neon', 'Antigravity', 'Google subscription'],
  ['openai-astra', 'OpenAI', 'API key'],
] as const

// Account checks live only in this window. Never cache IPC envelopes or keys.
const cache = new Map<string, Readings>()
const listeners = new Set<() => void>()
const empty: Readings = {}
function subscribe(fn: () => void) {
  listeners.add(fn)
  return () => {
    listeners.delete(fn)
  }
}
export function publishReading(project = '', id: string, reading?: Reading) {
  cache.set(project, { ...cache.get(project), [id]: reading })
  listeners.forEach((fn) => fn())
}
export function clearApiReadings() {
  for (const key of cache.keys()) {
    publishReading(key, 'openai-astra')
    publishReading(key, 'deepseek-api')
  }
}
function useReadings(project = '') {
  const data = useSyncExternalStore(subscribe, () => cache.get(project) ?? empty)
  const [, tick] = useState(0)
  useEffect(() => {
    if (data === empty) return
    const timer = setInterval(() => tick((n) => n + 1), 15000)
    return () => clearInterval(timer)
  }, [data])
  return data
}
export type Allowance = {
  signedIn?: boolean
  status: string
  checkedAt: number
  windows: { used: number; reset?: number; minutes?: number }[]
}
export function chatReading(a: Allowance): Reading {
  return {
    at: a.checkedAt,
    connection: a.signedIn ? 'Signed in' : 'Sign-in unconfirmed',
    verified: a.signedIn,
    limits: a.windows
      .filter((w) => Number.isFinite(w.used) && w.used >= 0 && w.used <= 100)
      .map((w, i) => ({
        label:
          w.minutes === 10080
            ? 'Weekly'
            : w.minutes && w.minutes % 60 === 0
              ? w.minutes / 60 + 'h'
              : 'Window ' + (i + 1),
        left: 100 - w.used,
        reset: w.reset,
      })),
  }
}
export type GoogleReport = {
  status: string
  efforts?: unknown
  report?: boolean
  limits?: { label: string; fraction: number; reset?: string }[]
}
export function googleReading(g: GoogleReport): Reading {
  const signed = g.status === 'signedIn'
  const limits =
    signed && Array.isArray(g.limits)
      ? g.limits.flatMap((row) => {
          if (
            !row ||
            !/^(Gemini|Claude \/ GPT|Group \d{1,2}) · (5h|Weekly|Limit)$/.test(row.label) ||
            !Number.isFinite(row.fraction) ||
            row.fraction < 0 ||
            row.fraction > 1
          )
            return []
          const reset = Date.parse(row.reset ?? '')
          return [
            {
              label: row.label,
              left: row.fraction * 100,
              reset: Number.isFinite(reset) ? reset : undefined,
            },
          ]
        })
      : []
  return {
    at: Date.now(),
    verified: signed,
    limits,
    connection: signed
      ? 'Signed in'
      : g.status === 'missing'
        ? 'CLI missing'
        : g.status === 'signedOut'
          ? 'Signed out'
          : g.status === 'cancelled'
            ? 'Cancelled'
            : g.status === 'busy'
              ? 'Busy'
              : 'Unconfirmed',
  }
}
const percent = (n: number) => (n > 0 && n < 0.1 ? '<0.1%' : Math.floor(n * 10 + 1e-8) / 10 + '%')
const expired = (x: Limit) => !!x.reset && x.reset <= Date.now()
function staleReading(id: string, r: Reading) {
  return Date.now() - r.at >= (id === 'chatgpt-astra' ? 60000 : 300000) || r.limits?.some(expired)
}
function resetText(at?: number) {
  if (!at) return 'Reset unknown'
  const minutes = Math.ceil((at - Date.now()) / 60000)
  if (minutes <= 0) return 'Reset passed · refresh'
  const duration =
    minutes >= 1440
      ? Math.floor(minutes / 1440) + 'd ' + Math.floor((minutes % 1440) / 60) + 'h'
      : minutes >= 60
        ? Math.floor(minutes / 60) + 'h ' + (minutes % 60) + 'm'
        : minutes + 'm'
  return (
    'Resets in ' +
    duration +
    ' · ' +
    new Date(at).toLocaleString(undefined, {
      month: 'short',
      day: 'numeric',
      hour: 'numeric',
      minute: '2-digit',
    })
  )
}
export function ProviderShortcut({ project, open }: { project: string; open: () => void }) {
  const data = useReadings(project)
  const items = services.slice(0, 3).flatMap(([id, name]) => {
    const reading = data[id]
    if (!reading) return []
    const limits = reading.limits ?? []
    const value = staleReading(id, reading)
      ? 'Refresh'
      : limits.length
        ? percent(Math.min(...limits.map((l) => l.left)))
        : (reading.balance ?? reading.connection)
    return [
      <span key={id}>
        {name} <b>{value}</b>
      </span>,
    ]
  })
  return (
    <button
      type="button"
      className="po-shortcut"
      onClick={open}
      title="Last checked balances and lowest remaining limits"
    >
      <Gauge />
      <span>Provider usage{items.length > 0 && <span className="po-values">{items}</span>}</span>
    </button>
  )
}

export function ProviderOverview({
  project,
  lanes,
  disabled,
  refreshAll,
}: {
  project?: string
  lanes: Lane[]
  disabled: boolean
  refreshAll: () => Promise<void>
}) {
  const data = useReadings(project)
  const [confirm, ask] = useState(false)
  const last = Math.max(0, ...Object.values(data).map((r) => r?.at ?? 0))
  return (
    <section className="po-overview" aria-label="Provider overview">
      <div className="pr-row">
        <div>
          <strong>Provider overview</strong>
          <small>
            {last
              ? 'Latest check · ' + new Date(last).toLocaleString()
              : 'No account checks this session'}
          </small>
        </div>
        <button
          type="button"
          className="pr-last"
          disabled={disabled}
          onClick={() => ask(!confirm)}
          aria-expanded={confirm}
        >
          <RefreshCw />
          Refresh all
        </button>
      </div>
      {confirm && (
        <div className="po-consent">
          Check ChatGPT and Antigravity, then read stored API keys to check configured models and any
          enabled DeepSeek balance. Approve each native prompt. No model tasks run.
          <div className="pr-row">
            <button
              type="button"
              disabled={disabled}
              onClick={() => {
                ask(false)
                void refreshAll()
              }}
            >
              Run checks
            </button>
            <button type="button" onClick={() => ask(false)}>
              Cancel checks
            </button>
          </div>
        </div>
      )}
      {services.map(([id, name, kind]) => {
        const matches = lanes.filter(
          (l) => l.id === id || (id === 'chatgpt-astra' && l.id.startsWith('chatgpt-astra-')),
        )
        const lane = matches.find((l) => l.available) ?? matches[0]
        const setup = lane?.directSetup
        const r =
          setup && (setup.status !== 'saved' || setup.model !== data[id]?.model) ? undefined : data[id]
        const state =
          r?.connection ??
          (setup?.status === 'saved'
            ? 'Key saved'
            : setup?.status === 'missing'
              ? 'Not configured'
              : setup
                ? 'Invalid setup'
                : 'Not checked')
        const google = id === 'google-neon'
        const stale = r && staleReading(id, r)
        const ready =
          !google && lane?.available && !stale && r?.verified && !r.limits?.some((l) => l.left === 0)
        const reason = google
          ? 'Antigravity cannot confirm subscription-only billing. Routing remains blocked.'
          : setup?.status === 'missing'
            ? 'Add a key under Direct API accounts below.'
            : setup?.status === 'invalid'
              ? 'Review the saved key and selected model in Direct API accounts.'
              : stale
                ? 'Refresh all to verify current availability.'
                : !r
                  ? 'Use Refresh all or check this account below.'
                  : lane?.reason || 'Check this account below to verify access.'
        const blocked =
          google || setup?.status === 'missing' || setup?.status === 'invalid' || (r && !lane?.available)
        const routing = blocked
          ? 'Blocked'
          : stale
            ? 'Refresh needed'
            : ready
              ? 'Ready to use'
              : 'Unverified'
        return (
          <div key={id} className="po-row">
            <div>
              <strong>{name}</strong>
              <small>{kind}</small>
            </div>
            <div>
              <span className="po-status" data-ok={!!r?.verified && !stale}>
                {state}
              </span>
              <details>
                <summary className={blocked ? 'po-blocked' : undefined}>{routing}</summary>
                <small>{reason}</small>
                {r?.note && <small>{r.note}</small>}
              </details>
            </div>
            <div className="po-reading">
              {r?.limits?.length ? (
                r.limits.map((limit, i) => (
                  <div key={i}>
                    <div className="po-label">
                      {limit.label}
                      <b>{expired(limit) ? '—' : percent(limit.left) + ' left'}</b>
                    </div>
                    {!expired(limit) && (
                      <meter
                        aria-label={name + ' ' + limit.label + ' remaining'}
                        min={0}
                        max={100}
                        value={limit.left}
                      />
                    )}
                    <small>{resetText(limit.reset)}</small>
                  </div>
                ))
              ) : (
                <span>
                  {r?.balance ??
                    (id === 'openai-astra'
                      ? 'Balance unsupported'
                      : setup?.status === 'missing'
                        ? '—'
                        : id === 'deepseek-api'
                          ? 'Balance unknown'
                          : 'Quota unknown')}
                </span>
              )}
              {r && (
                <small>
                  As of {new Date(r.at).toLocaleTimeString()}
                  {stale ? ' · Out of date' : ''}
                </small>
              )}
            </div>
          </div>
        )
      })}
    </section>
  )
}
