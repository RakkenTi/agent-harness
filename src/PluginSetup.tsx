import { invoke } from '@tauri-apps/api/core'
import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { Project } from './model'
import { requestCreativeAccount, type CreativeProvider } from './creativeAccountFocus'
import {
  accountDestination,
  pluginSetupIntent,
  safeSetupLine,
  type SetupAccess,
  type SetupInventory,
  type SetupJob,
} from './pluginSetupIntent'
import './plugin-setup.css'

type Props = {
  project: string
  chat: string
  permission: number
  profile?: Project
  portable?: boolean
  disabled?: boolean
  access?: SetupAccess
  onOpen: (name: string) => void
}

const fields = ['installed', 'enabled', 'configured', 'connected', 'verified'] as const
type Status = Record<(typeof fields)[number], string>
type Receipt = { status: Status; summary: string; settings?: string }
type Plan = {
  plugin: string
  action: string
  ticket: string
  title: string
  steps: string[]
  status: Status
  available: boolean
  needsChange: boolean
  requiresApproval: boolean
  expires: number
  settings?: string
}
type Row = { job: SetupJob; plan?: Plan; result?: Receipt; error?: string }
type Review = {
  scope: string
  signature: string
  mode: SetupAccess
  rows: Row[]
  note?: string
  settings?: string
}
const issueText = {
  sensitive: 'Keep credentials out of chat. Remove private values and use the secure setup screen.',
  long: 'Send a shorter plugin setup request. Keep project instructions in a separate message.',
  conflict: 'These choices may conflict. Name the plugins to change and give one direction for each.',
  inventory: 'Could not check installed extensions. Review the project and plugin settings.',
  ambiguous: 'Several installed extensions match that name. Use the package ID shown in the extension list.',
  unclear: 'Name the plugin and the action you want. For example, “Set up Godot and verify Blender.”',
}
const actions = {
  setup: 'Set up',
  configure: 'Configure',
  repair: 'Repair',
  verify: 'Verify',
  enable: 'Enable',
  disable: 'Disable',
}
const accounts: Record<string, CreativeProvider> = {
  'creative-suno': 'suno',
  'creative-elevenlabs': 'elevenlabs',
  'creative-meshy': 'meshy',
}
const settings: Record<string, string> = {
  plugins: 'Plugin settings',
  roblox: 'Roblox Studio',
  projects: 'Projects and trust',
  'roblox-cloud': 'Open Cloud',
  'roblox-rojo': 'Rojo',
  connector: 'Connector',
  tools: 'Tool setup',
  'creative-suno': 'Review Suno account',
  'creative-elevenlabs': 'Review ElevenLabs account',
  'creative-meshy': 'Review Meshy account',
}

function display(value: unknown) {
  if (typeof value !== 'string' || !value) return 'Unknown'
  return safeSetupLine(value) ? value.slice(0, 1000) : 'Review this step in secure settings.'
}

function destination(job: SetupJob) {
  if (job.plugin === 'open-cloud') return 'roblox-cloud'
  if (job.plugin === 'rojo') return 'roblox-rojo'
  if (job.plugin === 'roblox') return 'roblox'
  if (job.plugin === 'connector') return 'connector'
  return accountDestination(job.plugin) ?? 'plugins'
}

function validStatus(status: Status) {
  return status && fields.every((key) => typeof status[key] === 'string')
}

// Plans and tickets stay inside the current window. No draft, reply, target
// path, command line or account value is sent through the setup IPC.
export function usePluginSetup({
  project,
  chat,
  permission,
  profile,
  portable = false,
  disabled = false,
  access,
  onOpen,
}: Props) {
  const scope = JSON.stringify([
    project,
    chat,
    permission,
    portable,
    disabled,
    access,
    profile?.trusted,
    profile?.kind,
    profile?.folderId,
    profile?.extensionDigest,
  ])
  const session = useMemo(() => ({ epoch: 0, pending: false, tickets: new Set<string>() }), [scope])
  const [busy, setBusy] = useState(false)
  const [saved, save] = useState<Review>()
  const review = saved?.scope === scope ? saved : undefined
  const cardRef = useRef<HTMLElement>(null)
  const send = <T,>(input: Record<string, unknown>) =>
    invoke<T>('plugin_setup', { project, permission, input })

  function cancel(ticket: string) {
    session.tickets.delete(ticket)
    if (ticket) void send({ op: 'cancel', ticket }).catch(() => {})
  }
  function release() {
    session.epoch++
    session.pending = false
    session.tickets.forEach(cancel)
  }
  useLayoutEffect(() => {
    save(undefined)
    setBusy(false)
    return release
  }, [session])

  function close() {
    if (session.pending) return
    release()
    save(undefined)
  }
  function begin() {
    const epoch = ++session.epoch
    session.pending = true
    setBusy(true)
    return () => epoch === session.epoch
  }
  function finish() {
    session.pending = false
    setBusy(false)
  }
  async function execute(row: Row, current: () => boolean): Promise<Row> {
    const plan = row.plan
    if (!plan?.ticket || !session.tickets.has(plan.ticket) || plan.expires <= Date.now()) {
      if (plan?.ticket) cancel(plan.ticket)
      return { job: row.job, error: 'This plan expired. Review a fresh plan.' }
    }
    // Consume before awaiting. An unclear response must never trigger a retry.
    session.tickets.delete(plan.ticket)
    try {
      const result = await send<Receipt>({ op: 'apply', ticket: plan.ticket })
      if (!current()) return row
      if (!validStatus(result?.status) || typeof result.summary !== 'string') throw Error()
      return { job: row.job, plan: { ...plan, ticket: '' }, result }
    } catch {
      return {
        job: row.job,
        error: 'No completion confirmed. Inspect the current status before trying again.',
      }
    }
  }
  async function inspect(job: SetupJob, mode: SetupAccess, current: () => boolean): Promise<Row> {
    const { plugin, action, packageId } = job
    try {
      const plan = await send<Plan>({ op: 'plan', plugin, action, mode, ...(packageId ? { packageId } : {}) })
      if (!current()) {
        if (typeof plan?.ticket === 'string' && plan.ticket) cancel(plan.ticket)
        return { job }
      }
      if (
        plan?.plugin !== plugin ||
        plan.action !== action ||
        !validStatus(plan.status) ||
        !Array.isArray(plan.steps) ||
        typeof plan.title !== 'string' ||
        typeof plan.ticket !== 'string' ||
        typeof plan.available !== 'boolean' ||
        typeof plan.needsChange !== 'boolean' ||
        typeof plan.requiresApproval !== 'boolean' ||
        (plan.ticket && !Number.isSafeInteger(plan.expires))
      ) {
        if (typeof plan?.ticket === 'string' && plan.ticket) cancel(plan.ticket)
        throw Error()
      }
      if (!plan.ticket) return { job, plan }
      if (
        !plan.available ||
        (mode === 'read' && (action !== 'verify' || plan.requiresApproval)) ||
        (action !== 'verify' && !plan.requiresApproval && !plan.needsChange) ||
        (job.broad && action === 'repair' && !plan.needsChange)
      ) {
        cancel(plan.ticket)
        return { job, plan: { ...plan, ticket: '' } }
      }
      session.tickets.add(plan.ticket)
      if (action === 'verify' && !plan.requiresApproval) {
        return execute({ job, plan }, current)
      }
      return { job, plan }
    } catch {
      return { job, error: 'Could not inspect this plugin. Review its settings and try again.' }
    }
  }

  async function prepare(initial: Review, current: () => boolean) {
    // One plan per target. Serial inspection bounds native resources, even on
    // a request to inspect every installed integration.
    const rows = initial.rows.slice()
    for (const [index, row] of rows.entries()) {
      if (!current()) return
      if (row.plan || row.result || row.error) continue
      rows[index] = await inspect(row.job, initial.mode, current)
      if (current()) save({ ...initial, rows: rows.slice() })
    }
  }
  async function open(text: string, requested: SetupAccess) {
    let parsed = pluginSetupIntent(text, profile, portable)
    if (!parsed) return false
    if (disabled || session.pending || !project || !chat) return true
    const mode: SetupAccess = parsed.readOnly || access === 'read' || requested === 'read' ? 'read' : 'write'
    const current = begin()
    try {
      if (parsed.issue === 'inventory') {
        try {
          const data = await send<{ packages: SetupInventory }>({ op: 'inventory' })
          if (!current()) return true
          if (Array.isArray(data?.packages))
            parsed = pluginSetupIntent(text, profile, portable, data.packages) ?? parsed
        } catch {
          /* The local issue below gives the safe recovery action. */
        }
      }
      if (!current()) return true
      const signature = JSON.stringify([parsed, mode])
      if (review?.signature === signature && review.rows.some((r) => r.plan?.ticket)) {
        cardRef.current?.focus()
        return true
      }
      session.tickets.forEach(cancel)
      if (parsed.issue) {
        save({
          scope,
          signature,
          mode,
          rows: [],
          note: issueText[parsed.issue],
          settings: parsed.destination ?? 'plugins',
        })
        return true
      }
      const rows = parsed.jobs.map((job) => ({
        job: mode === 'read' ? { ...job, action: 'verify' as const } : job,
      }))
      const next: Review = {
        scope,
        signature,
        mode,
        rows,
        note:
          mode === 'read' && parsed.jobs.some((job) => job.action !== 'verify')
            ? portable || parsed.jobs.every((job) => accountDestination(job.plugin))
              ? 'Read only. I can check status here. Review any changes separately in Settings.'
              : 'Read only. I can check status here. To make changes, review project access and choose Isolated changes in Work mode.'
            : undefined,
      }
      save(next)
      await prepare(next, current)
      return true
    } finally {
      if (current()) finish()
    }
  }
  async function act(index: number, operation: 'apply' | 'refresh' | 'verify') {
    if (!review || disabled || session.pending) return
    const row = review.rows[index]
    if (!row || (operation === 'apply' && !row.plan?.ticket)) return
    const current = begin()
    try {
      const rows = review.rows.slice()
      if (operation === 'apply') {
        rows[index] = await execute(row, current)
        if (!current()) return
        // Writes can alter package digests and preference revisions. Review
        // pending actions anew. Never replay an approval or a completed check.
        if (row.job.action !== 'verify') {
          for (const [other, pending] of rows.entries()) {
            if (other !== index && pending.plan?.ticket) {
              cancel(pending.plan.ticket)
              rows[other] = { job: pending.job }
            }
          }
        }
      } else {
        if (row.plan?.ticket) cancel(row.plan.ticket)
        rows[index] = { job: operation === 'verify' ? { ...row.job, action: 'verify' } : row.job }
      }
      const next = { ...review, rows }
      save(next)
      await prepare(next, current)
    } finally {
      if (current()) finish()
    }
  }

  function settingsButton(name?: string) {
    if (!name || !Object.hasOwn(settings, name)) return null
    const open = () => {
      if (Object.hasOwn(accounts, name)) {
        requestCreativeAccount(accounts[name])
        onOpen('plugins')
      } else onOpen(name)
    }
    return (
      <button type="button" disabled={busy} onClick={open}>
        {settings[name]}
      </button>
    )
  }
  const card =
    review && !disabled ? (
      <section
        className="setup-chat"
        ref={cardRef}
        tabIndex={-1}
        aria-label="Local plugin setup"
        aria-busy={busy}
      >
        <header>
          <strong>Plugin setup</strong>
          <small>{review.mode === 'read' ? 'Read only' : 'Local review'} · No provider message</small>
          <button type="button" onClick={close} disabled={busy}>
            Dismiss
          </button>
        </header>
        {review.note && <p role="status">{review.note}</p>}
        {settingsButton(review.settings)}
        {review.rows.map((row, i) => {
          const { job, plan, result, error } = row
          const title = actions[job.action] + ' · ' + (plan?.title ? display(plan.title) : job.plugin)
          const status = result?.status ?? plan?.status
          const target =
            result?.settings ??
            plan?.settings ??
            (error || plan?.available === false ? destination(job) : undefined)
          return (
            <article key={[job.plugin, job.packageId, i].join('|')} aria-label={title}>
              <strong>{title}</strong>
              {error && <p role="alert">{error}</p>}
              {!error && !plan && <small>Checking local status…</small>}
              {result && <p role="status">{display(result.summary)}</p>}
              {plan && !result && plan.steps.length > 0 && (
                <ul>
                  {plan.steps.slice(0, 24).map((s, n) => (
                    <li key={n}>{display(s)}</li>
                  ))}
                </ul>
              )}
              {status && (
                <dl>
                  {fields.map((key) => (
                    <div key={key}>
                      <dt>{key}</dt>
                      <dd>{display(status[key])}</dd>
                    </div>
                  ))}
                </dl>
              )}
              <div className="setup-chat-actions">
                {plan?.ticket && (
                  <button
                    type="button"
                    className="primary"
                    disabled={busy}
                    onClick={() => void act(i, 'apply')}
                  >
                    {job.action === 'verify'
                      ? 'Run verification'
                      : portable
                        ? 'Approve ' + actions[job.action].toLowerCase()
                        : 'Continue to approval'}
                  </button>
                )}
                {settingsButton(target)}
                {(plan || error) && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void act(i, result ? 'verify' : 'refresh')}
                  >
                    {result ? 'Verify again' : 'Refresh plan'}
                  </button>
                )}
              </div>
            </article>
          )
        })}
        {busy && <small role="status">Working locally…</small>}
      </section>
    ) : null
  return { intent: (text: string) => !!pluginSetupIntent(text, profile, portable), busy, review: open, card }
}
