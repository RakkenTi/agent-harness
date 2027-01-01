import { useEffect, useId, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { AudioLines, Box, ExternalLink, Music2, ShieldCheck } from 'lucide-react'
import { consumeCreativeAccount, creativeAccountEvent, type CreativeProvider } from './creativeAccountFocus'
import {
  CreativeAccountGeneration,
  type GenerationAction,
  type GenerationResult,
} from './CreativeAccountGeneration'
import './creative-accounts.css'

const providers = {
  suno: { label: 'Suno', kind: 'Music', icon: Music2 },
  elevenlabs: { label: 'ElevenLabs', kind: 'Voice', icon: AudioLines },
  meshy: { label: 'Meshy', kind: '3D', icon: Box },
}
const states = {
  disconnected: 'Signed out',
  connecting: 'Waiting for browser approval',
  connected: 'Connected',
  unverified: 'Access unverified',
  expired: 'Session expired',
  busy: 'Action in progress',
}
type Helper = 'voice' | 'mesh'
type Props = {
  enabled: boolean
  held?: string[]
  helpersReady: boolean
  openHelper(target: Helper): void
}
type Balance = { remaining?: number; limit?: number; unit: string }
type Song = { id: string; title: string; status: string }
type Item = { label: string; status: string; choice?: string }
const regions = { global: 'Global', eu: 'European Union', in: 'India', sg: 'Singapore' }
type Region = keyof typeof regions
type Account = GenerationResult & {
  provider: CreativeProvider
  state: keyof typeof states
  session: number
  message: string
  checkedAt?: number
  expiresAt?: number
  capabilities?: {
    balance: boolean
    library: boolean
    create: boolean
    items?: boolean
    generate?: boolean
    tools: string[]
  }
  region?: Region
  price?: number
  balance?: Balance
  songs?: Song[]
  items?: Item[]
  // Local UI deadline, assigned only after a user-requested balance read.
  balanceUntil?: number
}
type Request =
  | { action: 'status' | 'cancel' | 'disconnect' | 'verify' | 'balance' | 'library' | 'items' }
  | { action: 'connect'; create: boolean; region?: Region }
  | GenerationAction
  | { action: 'preview'; id: string }
  | { action: 'create'; description: string; instrumental: boolean; credits: number }

function printable(value: unknown, fallback = '') {
  if (
    typeof value !== 'string' ||
    /[\u0000-\u001f\u007f-\u009f\u061c\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]|:\/\/|bearer\s|(?:token|secret|password|api[ _-]?key)\s*[:=]|[A-Za-z0-9_+/=-]{40,}/i.test(
      value,
    )
  )
    return fallback
  return value.trim().slice(0, 380) || fallback
}
function amount(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0
}
function helperFor(provider: CreativeProvider) {
  return provider === 'elevenlabs' ? 'voice' : provider === 'meshy' ? 'mesh' : undefined
}

export function CreativeAccounts(props: Props) {
  const [selected, choose] = useState<CreativeProvider>()
  const [locked, lock] = useState(false)
  const section = useRef<HTMLElement>(null)
  const pane = useId()
  useEffect(() => {
    let frame: number | undefined
    const focus = () => {
      const provider = consumeCreativeAccount()
      if (!provider || !Object.hasOwn(providers, provider) || locked) return
      choose(provider)
      frame = requestAnimationFrame(() => {
        const button = section.current?.querySelector<HTMLButtonElement>('[data-provider="' + provider + '"]')
        button?.focus({ preventScroll: true })
        button?.scrollIntoView?.({ block: 'nearest' })
      })
    }
    focus()
    window.addEventListener(creativeAccountEvent, focus)
    return () => {
      window.removeEventListener(creativeAccountEvent, focus)
      if (frame !== undefined) cancelAnimationFrame(frame)
    }
  }, [locked])
  return (
    <section
      className="creative-accounts"
      ref={section}
      aria-label="Creative accounts"
      onFocusCapture={(event) => {
        const target = event.target
        const panel = target.closest('.pref-body, .dialog-content')
        if (!panel || !target.matches(':focus-visible')) return
        const bounds = panel.getBoundingClientRect()
        const item = target.getBoundingClientRect()
        if (item.top < bounds.top || item.bottom > bounds.bottom)
          target.scrollIntoView?.({ block: 'nearest', inline: 'nearest' })
      }}
    >
      <div className="account-heading">
        <strong>Creative accounts</strong>
        <small>Optional · Browser sign-in</small>
      </div>
      <p>Choose a service to sign in or manage access. Sessions last up to one hour and end when you quit.</p>
      <div className="account-picker">
        {(Object.keys(providers) as CreativeProvider[]).map((provider) => {
          const { icon: Icon, label, kind } = providers[provider]
          return (
            <button
              key={provider}
              type="button"
              data-provider={provider}
              aria-label={label}
              aria-expanded={selected === provider}
              aria-controls={pane}
              disabled={locked}
              onClick={() => choose(selected === provider ? undefined : provider)}
            >
              <Icon aria-hidden="true" size={20} />
              <span>
                {label}
                <small>{kind}</small>
              </span>
            </button>
          )
        })}
      </div>
      <div id={pane}>
        {selected && <AccountPane key={selected} {...props} provider={selected} lock={lock} />}
      </div>
    </section>
  )
}

// A provider switch unmounts this panel. Offline status never republishes
// balances or private lists. Each read is requested by the user, for one session.
function AccountPane({
  provider,
  enabled,
  held,
  helpersReady,
  openHelper,
  lock,
}: Props & {
  provider: CreativeProvider
  lock(value: boolean): void
}) {
  const { label } = providers[provider]
  const helper = helperFor(provider)
  const allowed = enabled && !held?.includes(helper ?? provider)
  const [account, update] = useState<Account>()
  const [action, working] = useState<Request['action']>()
  const [problem, report] = useState('')
  const [creative, optIn] = useState(false)
  const [reviewRevision, invalidateReview] = useState(0)
  const [region, setRegion] = useState<Region>('global')
  const operation = useRef<Request['action'] | undefined>(undefined)
  const signIn = useRef<{ token: number; reply: Promise<Account> } | undefined>(undefined)
  const revision = useRef(0)
  const accessRevision = useRef(0)
  const body = useRef<HTMLDivElement>(null)
  const busy = !!action
  const state = account?.state
  const connected = state === 'connected'
  const connecting = action === 'connect' || state === 'connecting'
  const canUse = allowed && connected

  useEffect(() => {
    // Defer until mounted to avoid issuing a second status check on remount.
    let active = true
    void Promise.resolve().then(() => {
      if (active) void send({ action: 'status' })
    })
    return () => {
      active = false
      revision.current++
    }
  }, [])
  useEffect(() => {
    if (!allowed) {
      accessRevision.current++
      optIn(false)
      update(
        (current) =>
          current && {
            ...current,
            balance: undefined,
            balanceUntil: undefined,
            songs: undefined,
            items: undefined,
          },
      )
    }
  }, [allowed])
  useEffect(() => {
    if (!account || !['connected', 'unverified', 'connecting', 'busy'].includes(account.state)) return
    // Offline only. No background provider checks, including on return from a browser.
    const check = () => {
      if (
        document.hidden ||
        !body.current?.isConnected ||
        body.current.closest('[hidden], [inert], details:not([open]), dialog:not([open])')
      )
        return
      if (!operation.current) void send({ action: 'status' })
    }
    const deadline = account.expiresAt
    const timer =
      amount(deadline) && deadline > Date.now()
        ? window.setTimeout(check, Math.min(deadline - Date.now(), 300_000))
        : undefined
    window.addEventListener('focus', check)
    document.addEventListener('visibilitychange', check)
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener('focus', check)
      document.removeEventListener('visibilitychange', check)
    }
  }, [account, allowed])
  useEffect(() => {
    if (!account?.balanceUntil) return
    const timer = window.setTimeout(
      () => {
        update((current) =>
          current && current.balanceUntil === account.balanceUntil
            ? { ...current, balance: undefined, balanceUntil: undefined }
            : current,
        )
      },
      Math.max(0, account.balanceUntil - Date.now()),
    )
    return () => window.clearTimeout(timer)
  }, [account?.balanceUntil])

  async function send(input: Request): Promise<GenerationResult | undefined> {
    const op = input.action
    if (operation.current && !(op === 'cancel' && operation.current === 'connect')) return
    if (!allowed && !['status', 'cancel', 'disconnect'].includes(op)) return
    const bound = !['status', 'connect', 'cancel'].includes(op)
    if (bound && !account) return
    const started = Date.now()
    const access = accessRevision.current
    if (op === 'create' && (!account?.balanceUntil || account.balanceUntil <= started)) return
    if (
      bound &&
      op !== 'disconnect' &&
      op !== 'verify' &&
      amount(account?.expiresAt) &&
      account.expiresAt <= started
    ) {
      report('Check the current account status before continuing.')
      return
    }
    const token = ++revision.current
    operation.current = op
    working(op)
    lock(op !== 'status')
    report('')
    if (op === 'connect' || op === 'disconnect' || op === 'cancel') optIn(false)
    if (op === 'balance' || op === 'items' || op === 'verify') invalidateReview((value) => value + 1)
    if (op === 'create' || op === 'balance' || op === 'generate')
      update((a) => a && { ...a, balance: undefined, balanceUntil: undefined })
    if (op === 'disconnect' || op === 'verify' || op === 'cancel')
      update(
        (a) => a && { ...a, balance: undefined, balanceUntil: undefined, songs: undefined, items: undefined },
      )
    try {
      const pending = signIn.current?.reply
      const response = invoke<Account>('creative_account', {
        request: { provider, ...input, ...(bound ? { session: account!.session } : {}) },
      })
      if (op === 'connect') signIn.current = { token, reply: response }
      let result = await response
      // Native cancellation first signals the browser flow. Its final result
      // belongs to the old request, so check the local slot after it settles.
      if (op === 'cancel' && pending && ['connecting', 'busy'].includes(result?.state)) {
        await pending.catch(() => undefined)
        if (revision.current !== token) return
        result = await invoke<Account>('creative_account', { request: { provider, action: 'status' } })
      }
      if (revision.current !== token) return
      if (
        result?.provider !== provider ||
        !Object.hasOwn(states, result.state) ||
        !Number.isSafeInteger(result.session) ||
        result.session < 0 ||
        (bound && result.session !== account?.session && !['disconnected', 'expired'].includes(result.state))
      ) {
        throw Error()
      }
      const { balance, songs, items, estimate, receipt, ...details } = result
      const verified: Account = { ...details, balanceUntil: undefined }
      if (verified.state === 'connected' && amount(verified.expiresAt) && verified.expiresAt <= Date.now()) {
        verified.state = 'unverified'
        verified.message = 'Check account access before continuing.'
      }
      const previous =
        result.session === account?.session && connected && op !== 'disconnect' && op !== 'verify'
          ? account
          : undefined
      if (verified.state === 'connected' && allowed && access === accessRevision.current && op !== 'cancel') {
        const until = op === 'balance' ? started + 300_000 : previous?.balanceUntil
        if (op !== 'create' && op !== 'generate' && until && until > Date.now()) {
          verified.balance = op === 'balance' ? balance : previous?.balance
          verified.balanceUntil = until
        }
        verified.songs = op === 'library' || op === 'create' ? songs : previous?.songs
        verified.items = op === 'items' ? items : previous?.items
      }
      update(verified)
      if (
        verified.state === 'connected' &&
        allowed &&
        access === accessRevision.current &&
        verified.capabilities?.generate === true
      ) {
        if (op === 'estimate') return { estimate }
        if (op === 'generate') return { receipt }
      }
    } catch {
      if (revision.current !== token) return
      update(undefined)
      report(
        op === 'generate'
          ? 'Generation was not confirmed. Check your account before making another request.'
          : op === 'create'
            ? 'Creation was not confirmed. Check your Suno library and balance before making another request.'
            : 'The app could not confirm the account status. Check status before trying again.',
      )
    } finally {
      if (signIn.current?.token === token) signIn.current = undefined
      if (revision.current === token) {
        operation.current = undefined
        working(undefined)
        lock(false)
      }
    }
  }

  const command = (text: string, input: Request, primary = false) => (
    <button
      type="button"
      className={primary ? 'primary' : undefined}
      disabled={busy && !(input.action === 'cancel' && action === 'connect')}
      onClick={() => void send(input)}
    >
      {text}
    </button>
  )
  const hasSession = connected || state === 'unverified' || state === 'expired'
  const checked = account?.checkedAt
  return (
    <div className="account-body" role="group" aria-label={label + ' account'} ref={body}>
      <div className="account-heading">
        <strong>{label} account</strong>
        <small role="status">
          {action === 'cancel'
            ? 'Cancelling sign-in'
            : connecting
              ? states.connecting
              : busy
                ? 'Checking…'
                : state
                  ? states[state]
                  : problem
                    ? 'Status unknown'
                    : 'Checking…'}
        </small>
      </div>
      {problem && <p role="alert">{problem}</p>}
      {!allowed && <p>Account access is paused. Check that creative tools and this service are enabled.</p>}
      {!busy && allowed && printable(account?.message) && <p>{printable(account?.message)}</p>}
      {allowed && !busy && connected && amount(checked) && checked > 0 && checked < 8.64e15 && (
        <small>Last checked {new Date(checked).toLocaleString()}</small>
      )}
      {allowed && state === 'disconnected' && !connecting && (
        <>
          <p>
            {provider === 'meshy'
              ? 'Meshy may grant broad account access. The choice below limits what Harness can do with that access.'
              : provider === 'elevenlabs'
                ? 'Sign-in requests account read access. Speech generation also requests text-to-speech and flow access.'
                : 'Sign-in requests profile and library access. Music creation also requests permission to spend credits.'}{' '}
            Review permissions in your browser. No project files or chat are shared.
          </p>
          {provider === 'elevenlabs' && (
            <label className="account-region">
              Workspace region
              <select
                aria-label="Workspace region"
                value={region}
                disabled={busy}
                onChange={(event) => setRegion(event.target.value as Region)}
              >
                {Object.entries(regions).map(([id, name]) => (
                  <option key={id} value={id}>
                    {name}
                  </option>
                ))}
              </select>
              <small>
                Choose the region for your ElevenLabs workspace. This applies only to browser sign-in.
              </small>
            </label>
          )}
          <label className="account-check">
            <input
              type="checkbox"
              checked={creative}
              disabled={busy}
              onChange={(event) => optIn(event.target.checked)}
            />
            {provider === 'suno'
              ? 'Also request music creation.'
              : provider === 'elevenlabs'
                ? 'Also request speech generation.'
                : 'Also request 3D model generation.'}{' '}
            Each request needs spending approval.
          </label>
        </>
      )}
      {hasSession && (
        <small>
          {provider === 'elevenlabs' &&
            account?.region &&
            Object.hasOwn(regions, account.region) &&
            'Workspace region · ' + regions[account.region] + '. '}
          Disconnect before signing in again. To revoke the browser grant, use the service’s own account
          settings.
        </small>
      )}
      <div className="account-actions">
        {connecting ? (
          <>
            {command('Cancel sign-in', { action: 'cancel' })}
            {!busy && command('Check status', { action: 'status' })}
          </>
        ) : (
          <>
            {allowed &&
              state === 'disconnected' &&
              command(
                'Sign in with browser',
                {
                  action: 'connect',
                  create: creative,
                  ...(provider === 'elevenlabs' && region !== 'global' ? { region } : {}),
                },
                true,
              )}
            {allowed &&
              (connected || state === 'unverified') &&
              command('Verify access', { action: 'verify' })}
            {hasSession && command('Disconnect', { action: 'disconnect' })}
            {command('Check status', { action: 'status' })}
          </>
        )}
      </div>
      {canUse && account && (
        <Reads
          key={account.session}
          account={account}
          busy={busy}
          send={send}
          reviewRevision={reviewRevision}
        />
      )}
      {helper && (
        <details className="account-api">
          <summary>Use an API key in the separate {label} helper</summary>
          <p>Enter your key only in the local helper. The browser account and helper are independent.</p>
          {!helpersReady && <small>Check the installed tools and desktop runtime to open the helper.</small>}
          <button
            type="button"
            disabled={!allowed || busy || !helpersReady}
            onClick={() => openHelper(helper)}
          >
            Open {label} key helper
            <ExternalLink aria-hidden="true" size={14} />
          </button>
        </details>
      )}
    </div>
  )
}

type Controls = {
  account: Account
  busy: boolean
  send(request: Request): Promise<GenerationResult | undefined>
}
function Reads({ account, busy, send, reviewRevision }: Controls & { reviewRevision: number }) {
  const { provider, capabilities, songs, items, balance } = account
  const music = provider === 'suno'
  const library = music && capabilities?.library === true
  const listing = !music && capabilities?.items === true
  const credits = capabilities?.balance === true
  const itemKind = provider === 'elevenlabs' ? 'voices' : 'recent tasks'
  const create = music && library && credits && capabilities?.create === true
  const generate = !music && capabilities?.generate === true && (provider === 'meshy' || listing)
  const playable = Array.isArray(songs)
    ? songs.slice(0, 200).filter((s) => s && typeof s.id === 'string' && !!s.id)
    : []
  const rows = Array.isArray(items) ? items.slice(0, 200).filter(Boolean) : []
  return (
    <div className="account-reads">
      <div className="account-scope">
        <ShieldCheck size={15} aria-hidden="true" />
        <small>
          Only the actions shown here can use this browser session. Workers and API key helpers have no
          access.
        </small>
      </div>
      {!credits && !library && !listing && !create && !generate && (
        <p>No account actions were verified. Use Verify access to check again.</p>
      )}
      <div className="account-actions">
        {credits && (
          <button type="button" disabled={busy} onClick={() => void send({ action: 'balance' })}>
            Check balance
          </button>
        )}
        {library && (
          <button type="button" disabled={busy} onClick={() => void send({ action: 'library' })}>
            Show songs
          </button>
        )}
        {listing && (
          <button type="button" disabled={busy} onClick={() => void send({ action: 'items' })}>
            Show {itemKind}
          </button>
        )}
      </div>
      {credits && balance && (
        <div className="account-balance" role="status">
          {amount(balance.remaining) ? (
            <>
              <strong>{balance.remaining.toLocaleString()}</strong> {printable(balance.unit, 'units')}{' '}
              remaining
            </>
          ) : (
            'Remaining balance unavailable'
          )}
          {amount(balance.limit) && <small>Limit {balance.limit.toLocaleString()}</small>}
        </div>
      )}
      {library &&
        Array.isArray(songs) &&
        (playable.length ? (
          <div role="list" aria-label="Suno songs" className="account-list">
            {playable.map((song, index) => (
              <div key={index} role="listitem">
                <span>
                  {printable(song.title, 'Untitled song')}
                  <small>{printable(song.status)}</small>
                </span>
                <button
                  type="button"
                  disabled={busy}
                  aria-label={'Open ' + printable(song.title, 'song') + ' in browser'}
                  onClick={() => void send({ action: 'preview', id: song.id })}
                >
                  Open
                  <ExternalLink size={14} aria-hidden="true" />
                </button>
              </div>
            ))}
          </div>
        ) : (
          <p>No songs returned.</p>
        ))}
      {listing &&
        Array.isArray(items) &&
        (rows.length ? (
          <div role="list" aria-label={itemKind} className="account-list">
            {rows.map((item, index) => (
              <div key={index} role="listitem">
                <span>
                  {printable(item.label, 'Untitled')}
                  <small>{printable(item.status)}</small>
                </span>
              </div>
            ))}
          </div>
        ) : (
          <p>No {itemKind} returned.</p>
        ))}
      {create && <NewMusic account={account} send={send} busy={busy} />}
      {generate && (
        <CreativeAccountGeneration
          revision={reviewRevision}
          speech={provider === 'elevenlabs'}
          voices={rows.map((item) => ({
            label: printable(item.label, 'Unnamed voice'),
            choice: item.choice,
          }))}
          validate={(text) => !!printable(text)}
          busy={busy}
          send={send}
          expiresAt={account.expiresAt}
        />
      )}
      {!music && !generate && (
        <small>
          Generation is unavailable in this session. For creative access, disconnect and request generation
          when signing in.
        </small>
      )}
      {music && !create && (
        <small>
          Music creation is unavailable. To request it, disconnect and select music creation before signing in
          again.
        </small>
      )}
    </div>
  )
}

function NewMusic({ account, busy, send }: Controls) {
  const [description, describe] = useState('')
  const [instrumental, setInstrumental] = useState(true)
  const { price, balance } = account
  const estimate = amount(price) && Number.isSafeInteger(price) && price > 0 ? price : undefined
  const remaining =
    balance?.unit === 'song credits' && Number.isSafeInteger(balance.remaining)
      ? balance.remaining
      : undefined
  const ready = estimate !== undefined && amount(remaining) && remaining >= estimate
  const text = description.trim()
  const valid = !!text && text.length <= 500 && printable(text) !== ''
  const reason = !estimate
    ? 'No verified estimate is available. Verify access before creating music.'
    : !amount(remaining)
      ? 'Check your balance before each request.'
      : remaining < estimate
        ? 'The available balance is below the estimate.'
        : ''
  function review() {
    if (busy || !estimate || !ready || !valid) return
    if (
      !account.balanceUntil ||
      account.balanceUntil <= Date.now() ||
      (amount(account.expiresAt) && account.expiresAt <= Date.now())
    )
      return
    describe('')
    void send({ action: 'create', description: text, instrumental, credits: estimate })
  }
  return (
    <div className="account-create">
      <strong>Original music</strong>
      {estimate !== undefined && (
        <p>
          Estimate <b>{estimate} credits</b> for one standard two-song request. Actual charges may vary. This
          estimate does not cap spending.
        </p>
      )}
      <label>
        Describe the music
        <textarea
          placeholder="Quiet piano and soft strings for a forest walk"
          rows={2}
          autoComplete="off"
          spellCheck={false}
          disabled={busy}
          maxLength={500}
          value={description}
          onChange={(event) => describe(event.target.value)}
        />
      </label>
      <label className="account-check">
        <input
          type="checkbox"
          checked={instrumental}
          disabled={busy}
          onChange={(event) => setInstrumental(event.target.checked)}
        />
        Instrumental
      </label>
      <small>
        The app checks the balance again and asks for approval before sending your description to Suno. Leave
        out private information.
      </small>
      {reason && <p role="status">{reason}</p>}
      {text && !valid && <p role="alert">Use a single line of plain text without links or private values.</p>}
      <button type="button" className="primary" disabled={busy || !ready || !valid} onClick={review}>
        Review Suno request
      </button>
    </div>
  )
}
