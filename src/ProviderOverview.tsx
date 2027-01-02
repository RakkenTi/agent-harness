import { useRef, useEffect, useState, useSyncExternalStore } from 'react'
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
  supportsDirect?: boolean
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

// Only the timestamp survives restart. Never restore routing evidence or account data.
function lastSeen(id: string) {
  try {
    const at = Number(localStorage.getItem('agent.provider.last.' + id))
    if (Number.isSafeInteger(at) && at > 0 && at <= Date.now()) return new Date(at).toLocaleString()
  } catch {
    /* Storage is optional. */
  }
}
function remember(id: string, at?: number) {
  try {
    const key = 'agent.provider.last.' + id
    if (at) localStorage.setItem(key, String(at))
    else localStorage.removeItem(key)
  } catch {
    /* Storage is optional. */
  }
}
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
  if (reading?.verified) remember(id, reading.at)
  else if (!reading || ['Signed out', 'CLI missing'].includes(reading.connection)) remember(id)
  cache.set(project, { ...cache.get(project), [id]: reading })
  listeners.forEach((fn) => fn())
}
export function clearApiReadings(id?: string) {
  if (id) {
    remember(id)
    for (const key of cache.keys()) publishReading(key, id)
    return
  }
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
  const generation = useRef(0)
  const [connecting, setConnecting] = useState<Subscription>()
  const [pending, setPending] = useState<Subscription>()
  const [message, notify] = useState<{ id: Subscription; text: string }>()
  const [testing, test] = useState<ApiId>()
  const [testResult, showTest] = useState<{ id: ApiId; text: string }>()
  const locked = disabled || !!pending || !!testing
  async function sample(id: ApiId, model?: string) {
    if (locked) return
    test(id)
    showTest(undefined)
    try {
      const result = await invoke<{ result: string }>('direct_api', {
        request: { op: 'testMessage', lane: id, consent: true },
      })
      if (result.result === 'reply') {
        publishReading(project, id, {
          at: Date.now(),
          connection: 'Connected',
          verified: true,
          model,
        })
        showTest({ id, text: 'Test passed. The model replied.' })
      } else
        showTest({
          id,
          text:
            result.result === 'noText'
              ? 'The API responded without text. The test may still cost credits.'
              : 'Test failed. Check the key, model access and remaining credits.',
        })
    } catch {
      showTest({ id, text: 'Test cancelled or unavailable.' })
    } finally {
      test(undefined)
    }
  }
  async function subscription(
    id: Subscription,
    action: 'connect' | 'disconnect' | 'install' | 'refresh',
  ) {
    if (locked) return
    const token = ++generation.current
    setConnecting(action === 'connect' ? id : undefined)
    setPending(id)
    notify(undefined)
    try {
      if (action === 'refresh') return await refreshOne(id)
      const { status } = await invoke<{ status: string }>('provider_auth', {
        provider: id,
        action,
      })
      if (token !== generation.current) return
      setConnecting(undefined)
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
      if (token !== generation.current) return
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
      if (token === generation.current) {
        setConnecting(undefined)
        setPending(undefined)
      }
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
          Check sign-ins, API access and enabled balances. No test messages will be sent.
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
        const seen = !r && (!setup || setup.status === 'saved') ? lastSeen(id) : undefined
        const google = id === 'google-neon'
        const sub = id === 'chatgpt-astra' || google
        const missing = connecting !== id && r?.connection === 'CLI missing'
        const stale = r && staleReading(id, r)
        const exhausted = r?.limits?.some((l) => !expired(l) && l.left === 0)
        const saved = setup?.status === 'saved'
        const state =
          connecting === id
            ? 'Connecting…'
            : missing
              ? 'CLI missing'
              : r?.verified
                ? 'Connected'
                : seen
                  ? 'Previously connected'
                  : r?.connection === 'Signed out' || setup?.status === 'missing'
                    ? 'Not connected'
                    : saved && !r
                      ? 'Check needed'
                      : r || setup?.status === 'invalid'
                        ? 'Check needed'
                        : 'Not checked'
        const reason =
          connecting === id
            ? ''
            : missing
              ? 'Install the CLI, then connect.'
              : google
                ? 'Usage only. Google may charge extra for tasks.'
                : exhausted
                  ? 'Limit reached. Refresh after reset.'
                  : setup?.status === 'invalid'
                    ? 'Replace this key in Manage.'
                    : !r?.verified
                      ? seen || saved
                        ? 'Refresh to verify access.'
                        : ''
                      : id === 'chatgpt-astra'
                        ? r.note?.startsWith('Tasks could')
                          ? 'Extra charges are possible. Tasks paused.'
                          : r.note?.startsWith('ChatGPT allowance available')
                            ? 'Allowance checked again before tasks.'
                            : !lane?.available
                              ? 'Refresh to check task access.'
                              : ''
                        : !lane?.available
                          ? 'For paid tasks, review Advanced settings → Permissions.'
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
              <span className="po-status" data-ok={!!r?.verified && connecting !== id}>
                {state}
              </span>
              {seen && <small>Last checked {seen}</small>}
            </div>
            <div className="po-purpose">
              {reason && <small>{reason}</small>}
              {r?.balance === 'Balance checks off' && (
                <small>
                  To show credits, choose Manage → Replace key and enable balance lookup.
                </small>
              )}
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
                    (id === 'openai-astra' && saved
                      ? 'Balance available on OpenAI’s website'
                      : r?.verified
                        ? 'Usage unavailable'
                        : '')}
                </span>
              )}
              {r && (
                <small>
                  As of {new Date(r.at).toLocaleTimeString()}
                  {stale ? ' · Refresh for latest' : ''}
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
                  {saved && lane?.supportsDirect && (
                    <>
                      <button
                        type="button"
                        disabled={locked}
                        onClick={() => void sample(id, setup?.model)}
                      >
                        {testing === id ? 'Testing…' : 'Test message · may cost credits'}
                      </button>
                      {testResult?.id === id && <small role="status">{testResult.text}</small>}
                    </>
                  )}
                </>
              )}
            </div>
            {pending === id && (
              <small className="po-wide" role="status">
                {connecting === id ? (
                  <>
                    Check the confirmation window and finish sign-in in your browser. If already
                    signed in, stop waiting and refresh.
                    <button
                      type="button"
                      onClick={() => {
                        ++generation.current
                        setConnecting(undefined)
                        setPending(undefined)
                        publishReading(project, id)
                        notify({
                          id,
                          text: 'Sign-in may still finish in the browser. Refresh to check your account.',
                        })
                      }}
                    >
                      Stop waiting
                    </button>
                  </>
                ) : (
                  'Checking account or waiting for confirmation…'
                )}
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
