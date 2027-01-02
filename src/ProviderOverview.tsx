import { useEffect, useState, useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { ReactNode } from 'react'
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
    note:
      a.status === 'Cannot rule out use of extra credits'
        ? 'Tasks could spend extra credits. Subscription-only use could not be verified.'
        : a.status,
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
      <span>
        Provider usage
        {items.length > 0 && <span className="po-values">{items}</span>}
      </span>
    </button>
  )
}

type ApiId = 'openai-astra' | 'deepseek-api'
export type Panel = { id: ApiId; action?: 'save' | 'forget' | 'check' }
type Subscription = 'google-neon' | 'chatgpt-astra'
export function ProviderOverview({
  resetAccount,
  refreshOne,
  apiPanel,
  project,
  lanes,
  disabled,
  refreshAll,
}: {
  project?: string
  lanes: Lane[]
  disabled: boolean
  refreshAll: () => Promise<void>
  resetAccount: (id: Subscription) => void
  refreshOne: (id: Subscription) => Promise<void>
  apiPanel: (panel: Panel) => ReactNode
}) {
  const data = useReadings(project)
  const [panel, select] = useState<Panel>()
  const [manage, setManage] = useState<Subscription>()
  const [pending, setPending] = useState<Subscription>()
  const [message, notify] = useState<{ id: Subscription; text: string }>()
  const locked = disabled || !!pending
  async function subscription(
    id: Subscription,
    action: 'connect' | 'disconnect' | 'install' | 'refresh',
  ) {
    if (locked) return
    setPending(id)
    notify(undefined)
    try {
      if (action === 'refresh') return await refreshOne(id)
      const { status } = await invoke<{ status: string }>('provider_auth', {
        provider: id,
        action,
      })
      if (status === 'done' || status === 'failed' || status === 'missing') {
        for (const key of cache.keys()) publishReading(key, id)
        resetAccount(id)
      }
      if (status === 'missing') {
        publishReading(project, id, {
          at: Date.now(),
          connection: 'CLI missing',
        })
        setManage(id)
      } else if (status === 'opened') {
        notify({ id, text: 'Finish installing the CLI, then click Connect.' })
      } else if (status === 'cancelled') {
        notify({ id, text: 'Cancelled. Account unchanged.' })
      } else if (status === 'done') {
        publishReading(project, id, {
          at: Date.now(),
          connection: action === 'connect' ? 'Checking…' : 'Signed out',
        })
        if (action === 'connect') await refreshOne(id)
        else notify({ id, text: 'Signed out of the shared CLI on this device.' })
      } else throw Error()
    } catch {
      if (action !== 'install')
        publishReading(project, id, {
          at: Date.now(),
          connection: 'Unconfirmed',
        })
      notify({
        id,
        text:
          action === 'install'
            ? 'Could not open the installation guide.'
            : 'Could not confirm the account change. Check the CLI and refresh.',
      })
    } finally {
      setPending(undefined)
    }
  }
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
          disabled={locked}
          onClick={() => ask(!confirm)}
          aria-expanded={confirm}
        >
          <RefreshCw />
          Refresh all
        </button>
      </div>
      {confirm && (
        <div className="po-consent">
          Check ChatGPT and Antigravity, then read stored API keys to check configured models and
          any enabled DeepSeek balance. Approve each native prompt. No model tasks run.
          <div className="pr-row">
            <button
              type="button"
              disabled={locked}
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
          setup && (setup.status !== 'saved' || setup.model !== data[id]?.model)
            ? undefined
            : data[id]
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
        const sub = id === 'chatgpt-astra' || id === 'google-neon'
        const missing = state === 'CLI missing'
        const exhausted = !!r?.limits?.some((l) => !expired(l) && l.left === 0)
        const ready = !google && lane?.available && !stale && r?.verified && !exhausted
        const blocked =
          google ||
          exhausted ||
          (setup && setup.status !== 'saved') ||
          (r && !lane?.available) ||
          missing ||
          state === 'Signed out'
        const routing = blocked
          ? 'Blocked'
          : stale
            ? 'Refresh needed'
            : ready
              ? 'Ready to use'
              : 'Unverified'
        const reason = google
          ? 'Usage only. Antigravity cannot rule out extra credit charges for tasks.'
          : missing
            ? 'Install the Codex CLI, then connect again.'
            : state === 'Signed out'
              ? 'Connect to sign in again.'
              : setup?.status === 'missing'
                ? 'Connect with an API key to use this account.'
                : setup?.status === 'invalid'
                  ? 'Replace the key or correct the model in Manage.'
                  : exhausted
                    ? 'Plan limit reached. Refresh after the reset.'
                    : !r
                      ? 'Refresh to check access or connect an account.'
                      : !r.verified
                        ? 'Account or model access unconfirmed. Check the account and refresh.'
                        : !lane?.available
                          ? lane?.reason || 'Task access unavailable. Check routing permissions.'
                          : stale
                            ? 'Refresh to verify current availability.'
                            : ''
        const expanded = sub ? manage === id : panel?.id === id
        return (
          <div
            key={id}
            className="po-row"
            role="group"
            aria-label={id === 'openai-astra' ? 'OpenAI API account overview' : name + ' ' + kind}
          >
            <div>
              <strong>{name}</strong>
              <small>{kind}</small>
              <span className="po-status" data-ok={!!r?.verified && !stale}>
                {state}
              </span>
            </div>
            <div>
              <strong className={blocked ? 'po-blocked' : undefined}>{routing}</strong>
              {missing && google && <small>Install the Antigravity CLI, then connect again.</small>}
              {reason && <small>{reason}</small>}
              {r?.note && r.note !== reason && (!sub || !ready) && <small>{r.note}</small>}
              {stale && blocked && <small>Refresh to recheck the last reported restriction.</small>}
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
            <div className="po-tools">
              {sub ? (
                <>
                  {missing && (
                    <button
                      type="button"
                      disabled={locked}
                      onClick={() => void subscription(id, 'install')}
                    >
                      Install CLI ↗
                    </button>
                  )}
                  <button
                    type="button"
                    disabled={locked}
                    onClick={() => void subscription(id, r?.verified ? 'disconnect' : 'connect')}
                  >
                    {r?.verified ? 'Disconnect' : 'Connect'}
                  </button>
                  <button
                    type="button"
                    aria-label={'Refresh ' + name + ' ' + kind}
                    disabled={locked}
                    onClick={() => void subscription(id, 'refresh')}
                  >
                    Refresh
                  </button>
                  <button
                    type="button"
                    disabled={locked}
                    aria-expanded={expanded}
                    onClick={() => setManage(expanded ? undefined : id)}
                  >
                    Manage
                  </button>
                </>
              ) : (
                <>
                  <button
                    type="button"
                    disabled={locked}
                    onClick={() =>
                      select({
                        id,
                        action: setup?.status === 'saved' ? 'forget' : 'save',
                      })
                    }
                  >
                    {setup?.status === 'saved' ? 'Disconnect' : 'Connect'}
                  </button>
                  <button
                    type="button"
                    aria-label={'Refresh ' + name + ' ' + kind}
                    disabled={locked || setup?.status !== 'saved'}
                    onClick={() => select({ id, action: 'check' })}
                  >
                    Refresh
                  </button>
                  <button
                    type="button"
                    disabled={locked}
                    aria-expanded={expanded}
                    onClick={() => select(expanded ? undefined : { id })}
                  >
                    Manage
                  </button>
                </>
              )}
            </div>
            {pending === id && (
              <small className="po-wide" role="status">
                Waiting for confirmation or browser sign-in…
              </small>
            )}
            {message?.id === id && (
              <small className="po-wide" role="status">
                {message.text}
              </small>
            )}
            {expanded && (
              <div className="po-wide po-consent">
                {sub ? (
                  <>
                    <small>
                      Connect opens browser sign-in through {google ? 'Antigravity' : 'Codex'}.
                      Disconnect signs out of the shared CLI for other apps on this device too. To
                      change accounts, disconnect and reconnect.
                    </small>
                    {!missing && (
                      <button
                        type="button"
                        disabled={locked}
                        onClick={() => void subscription(id, 'install')}
                      >
                        CLI installation guide ↗
                      </button>
                    )}
                    {!r?.verified && !missing && (
                      <button
                        type="button"
                        disabled={locked}
                        onClick={() => void subscription(id, 'disconnect')}
                      >
                        Sign out of CLI
                      </button>
                    )}
                  </>
                ) : (
                  panel && (
                    <>
                      <button type="button" className="pr-last" onClick={() => select(undefined)}>
                        Close
                      </button>
                      {apiPanel(panel)}
                    </>
                  )
                )}
              </div>
            )}
          </div>
        )
      })}
    </section>
  )
}
