import { useEffect, useId, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { AstraMode, Options, ProviderSelection } from './model'
import { GoogleStatus, checkGoogle } from './GoogleStatus'
import { ProviderOverview, chatReading, googleReading, clearApiReadings, publishReading, type Allowance, type Panel } from './ProviderOverview'
import { ProviderLocalModel } from './ProviderLocalModel'
import { ProviderUsage } from './ProviderUsage'
import { ProviderBudget } from './ProviderBudget'
import { ProviderDirectConsent } from './ProviderDirectConsent'
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronRight,
  Clock3,
  Pause,
  Plus,
  RefreshCw,
  ShieldCheck,
  Trash2,
  X,
} from 'lucide-react'
import './providers.css'

type Rule = { project?: string; role?: string; order: string[] }
type CodeGrant = { project: string; permission: number; lane: string; model: string; maxFiles: 3 }
type Policy = {
  teams?: Team[]
  defaultTeam?: string
  enabled: boolean
  order: string[]
  overrides: Rule[]
  allowPrivate: string[]
  allowOverage: string[]
  directModels?: Record<string, string>
  codeGrants?: CodeGrant[]
  jobMicros: number
  dayMicros: number
  monthMicros: number
  preferPrimary: boolean
  resumeAllowance?: boolean
  resumeCredits?: boolean
  creditsAfterLimit?: boolean
}
type Lane = {
  id: string
  provider: string
  model: string
  effort: string
  billing: 'subscription' | 'credits' | 'balance' | 'local'
  available: boolean
  reason: string
  resetAt?: number
  supportsDirect?: boolean
  localReservationMicros?: number
  directSetup?: { status: 'saved' | 'missing' | 'invalid'; model?: string; private?: boolean }
}
type RecordEntry = {
  worker?: string
  team?: string
  revision?: number
  at: number
  lane: string
  status: string
  project: string
  role: string
  job: string
  request: string
  reason?: string
  resetAt?: number | null
  reservedMicros: number
  costMicros: number | null
  inputTokens: number | null
  outputTokens: number | null
  cachedInputTokens?: number | null
  reasoningOutputTokens?: number | null
}
type Snapshot = {
  revision: number
  codePermission?: number
  policy: Policy
  lanes: Lane[]
  preset: string[]
  recent: RecordEntry[]
}
type View = 'Routing' | 'Teams' | 'Permissions' | 'History'
type Limit = 'jobMicros' | 'dayMicros' | 'monthMicros'
const limits: [Limit, string][] = [
  ['jobMicros', 'Per task'],
  ['dayMicros', 'Daily'],
  ['monthMicros', 'Monthly'],
]
const bills = {
  subscription: 'Subscription',
  credits: 'API credits',
  balance: 'API balance',
  local: 'On device',
}
const when = (at: number) => new Date(at).toLocaleString()
const configuredModel = (lane: Lane) => {
  if (lane.directSetup?.status !== 'saved' || !Object.hasOwn(services, lane.id)) return lane.model
  return publicModel(lane.id as ApiLane, lane.directSetup.model ?? '') || lane.model
}
const describe = (lane: Lane) =>
  [lane.provider, configuredModel(lane), lane.effort, bills[lane.billing]].filter(Boolean).join(' · ')
function SetupStatus({ lane }: { lane: Lane }) {
  const setup = lane.directSetup
  if (!setup) return null
  return (
    <small>
      {setup.status === 'invalid'
        ? 'Invalid setup. Review Direct API accounts.'
        : setup.status === 'saved'
          ? 'Saved API model · ' + (setup.private ? 'Private text also needs policy approval' : 'Private text off')
          : 'No API account setup recorded'}
    </small>
  )
}
const ruleName = (rule: Rule, project?: string) =>
  [
    rule.project && (rule.project === project ? 'Current project' : 'Project ' + rule.project),
    rule.role && 'Role ' + rule.role,
  ]
    .filter(Boolean)
    .join(' · ')
export const readProviderSettings = (project?: string) =>
  invoke<Snapshot>('providers', { request: { op: 'get', ...(project ? { project } : {}) } })
const read = readProviderSettings
const problem = (e: unknown) => (e instanceof Error ? e.message : String(e))

// Parse decimal digits directly so small caps never round up through floating point.
function micros(value: string): number | null {
  if (!/^(?:[0-9]{1,10}(?:\.[0-9]{0,6})?|\.[0-9]{1,6})$/.test(value)) return null
  const [whole, fraction = ''] = value.split('.')
  const amount = Number(whole + fraction.padEnd(6, '0'))
  return Number.isSafeInteger(amount) ? amount : null
}
export function usd(value: number) {
  const digits = String(value).padStart(7, '0')
  const cents = digits.slice(-6).replace(/0+$/, '').padEnd(2, '0')
  return digits.slice(0, -6) + '.' + cents
}
const fields = (p: Policy) => ({
  jobMicros: usd(p.jobMicros),
  dayMicros: usd(p.dayMicros),
  monthMicros: usd(p.monthMicros),
})
function move(list: string[], i: number, delta: number) {
  const changed = [...list]
  changed.splice(i + delta, 0, ...changed.splice(i, 1))
  return changed
}

function NewRule({
  project,
  policy,
  create,
  cancel,
  roles,
}: {
  project?: string
  policy: Policy
  create: (r: Rule) => void
  cancel: () => void
  roles: string[]
}) {
  const choices = useId()
  const [id, target] = useState(project ?? '')
  const [name, choose] = useState('')
  const pid = id.trim(),
    role = name.trim()
  const invalid = [pid, role].some((v) => v && !/^[A-Za-z0-9_-]{1,100}$/.test(v))
  const exists = policy.overrides.some((r) => (r.project || '') === pid && (r.role || '') === role)
  const projectOrder = pid ? policy.overrides.find((r) => r.project === pid && !r.role) : undefined
  const roleOrder = role ? policy.overrides.find((r) => !r.project && r.role === role) : undefined
  return (
    <section className="pr-box">
      <strong>New override</strong>
      <div className="pr-grid">
        <label>
          Project ID
          <input
            value={id}
            placeholder="All projects"
            maxLength={100}
            onChange={(e) => target(e.target.value)}
          />
        </label>
        <label>
          Role ID
          <input
            value={name}
            placeholder="All roles"
            list={choices}
            maxLength={100}
            onChange={(e) => choose(e.target.value)}
          />
        </label>
        <datalist id={choices}>
          {roles.map((v) => (
            <option key={v} value={v} />
          ))}
        </datalist>
      </div>
      <div className="pr-row">
        {project && (
          <button type="button" onClick={() => target(pid === project ? '' : project)}>
            {pid === project ? 'Use all projects' : 'Use current project'}
          </button>
        )}
        <small>
          {invalid
            ? 'Use letters, numbers, underscores or hyphens.'
            : !pid && !role
              ? 'Choose a project, a role or both.'
              : exists
                ? 'An override for this scope already exists.'
                : 'Starts with a copy of the inherited order.'}
        </small>
      </div>
      <div className="pr-row">
        <button type="button" onClick={cancel}>
          Cancel
        </button>
        <button
          type="button"
          className="primary"
          disabled={(!pid && !role) || invalid || exists}
          onClick={() =>
            create({
              ...(pid ? { project: pid } : {}),
              ...(role ? { role } : {}),
              order: [...(projectOrder?.order ?? roleOrder?.order ?? policy.order)],
            })
          }
        >
          Create override
        </button>
      </div>
    </section>
  )
}

function Chain({
  lanes,
  preset,
  order,
  change,
  policy,
}: {
  lanes: Lane[]
  preset: string[]
  order: string[]
  change: (order: string[]) => void
  policy: Policy
}) {
  const [adding, set] = useState('')
  const options = lanes.filter((l) => !order.includes(l.id))
  const byId = (id: string) => lanes.find((l) => l.id === id)
  const candidate = options.find((l) => l.id === adding)
  const ready = preset.length > 0 && preset.every(byId) && new Set(preset).size === preset.length
  return (
    <>
      <div className="pr-row">
        <strong>Fallback order</strong>
        <button
          type="button"
          className="pr-last"
          disabled={!ready}
          onClick={() => change([...preset])}
        >
          Use coding preset
        </button>
      </div>
      <small>
        {ready
          ? 'Preset · ' +
            [
              ...preset.map(
                (id) => byId(id)!.provider + ' ' + bills[byId(id)!.billing].toLowerCase(),
              ),
              'Pause',
            ].join(' → ')
          : 'Coding preset unavailable for this registry.'}
      </small>
      <ol className="pr-chain">
        {order.map((id, i) => {
          const lane = byId(id)
          const title = lane ? describe(lane) : id
          const privateGrant = policy.allowPrivate.includes(id)
          const overage = policy.allowOverage.includes(id)
          return (
            <li key={id}>
              <span className="pr-rank">{i + 1}</span>
              <div>
                <strong>{lane?.provider ?? 'Unregistered option'}</strong>
                <small>
                  {lane
                    ? [configuredModel(lane), lane.effort, bills[lane.billing]].filter(Boolean).join(' · ')
                    : id}
                </small>
                {lane && <SetupStatus lane={lane} />}
                <small className={lane?.available ? 'pr-ready' : 'pr-warn'}>
                  {lane?.available ? (lane.supportsDirect ? 'Eligible for confirmation' : 'Available') : 'Unavailable'}
                  {lane?.reason ? ' · ' + lane.reason : ''}
                  {!!lane?.resetAt && ' · Reset ' + when(lane.resetAt)}
                </small>
                {(privateGrant || overage) && (
                  <small className="pr-warn">
                    {[privateGrant && 'Private access', overage && 'Overage permitted']
                      .filter(Boolean)
                      .join(' · ')}
                  </small>
                )}
              </div>
              <div className="pr-tools">
                <button
                  type="button"
                  aria-label={'Move up ' + title}
                  title="Move up"
                  disabled={i === 0}
                  onClick={() => change(move(order, i, -1))}
                >
                  <ArrowUp />
                </button>
                <button
                  type="button"
                  aria-label={'Move down ' + title}
                  title="Move down"
                  disabled={i === order.length - 1}
                  onClick={() => change(move(order, i, 1))}
                >
                  <ArrowDown />
                </button>
                <button
                  type="button"
                  aria-label={'Remove ' + title}
                  title="Remove from order"
                  onClick={() => change(order.filter((v) => v !== id))}
                >
                  <X />
                </button>
              </div>
            </li>
          )
        })}
        <li className="pr-pause">
          <Pause />
          <span>
            {order.length
              ? 'Pause when no eligible option remains'
              : 'Empty order · Pause this scope'}
          </span>
        </li>
      </ol>
      {options.length > 0 && (
        <div className="pr-row">
          <select
            className="pr-fill"
            aria-label="Provider option"
            value={candidate?.id ?? ''}
            onChange={(e) => set(e.target.value)}
          >
            <option value="">Choose a provider, model and billing option</option>
            {options.map((l) => (
              <option value={l.id} key={l.id}>
                {describe(l)}
                {l.available ? '' : ' · Unavailable'}
              </option>
            ))}
          </select>
          <button
            type="button"
            disabled={!candidate}
            onClick={() => {
              if (candidate) {
                change([...order, candidate.id])
                set('')
              }
            }}
          >
            <Plus />
            Add option
          </button>
        </div>
      )}
    </>
  )
}

function Permissions({
  lanes,
  policy,
  update,
  project,
  codePermission,
}: {
  lanes: Lane[]
  policy: Policy
  update: (p: Partial<Policy>) => void
  project?: string
  codePermission?: number
}) {
  function revokeCoding(id: string) {
    return policy.codeGrants?.some(g => g.lane === id)
      ? { codeGrants: policy.codeGrants.filter(g => g.lane !== id) }
      : {}
  }
  function toggle(field: 'allowPrivate' | 'allowOverage', id: string) {
    const values = policy[field]
    const removing = values.includes(id)
    const revoked = removing && policy.directModels?.[id]
      ? { directModels: Object.fromEntries(Object.entries(policy.directModels).filter(([key]) => key !== id)), ...revokeCoding(id) }
      : {}
    update({ ...revoked, [field]: removing ? values.filter((v) => v !== id) : [...values, id] })
  }
  function approve(lane: Lane, checked: boolean) {
    const directModels = { ...policy.directModels }
    if (checked && lane.directSetup?.model) directModels[lane.id] = lane.directSetup.model
    else delete directModels[lane.id]
    update({ directModels, ...revokeCoding(lane.id) })
  }
  function coding(lane: Lane, checked: boolean) {
    const codeGrants = (policy.codeGrants ?? []).filter(g => g.lane !== lane.id || g.project !== project)
    if (checked && project && codePermission && lane.directSetup?.model) {
      codeGrants.push({ project, permission: codePermission, lane: lane.id, model: lane.directSetup.model, maxFiles: 3 })
    }
    update({ codeGrants })
  }
  const orphaned = [...new Set([...policy.allowPrivate, ...policy.allowOverage])].filter(
    (id) => !lanes.some((l) => l.id === id),
  )
  return (
    <>
      <div className="pr-row">
        <ShieldCheck />
        <strong>Permissions across all rules</strong>
      </div>
      <small>
        Each grant applies to one provider, model, effort and billing combination. Removing it from
        an order keeps its permissions. Only allow private context for destinations you trust.
      </small>
      {lanes.map((l) => {
        const privateGrant = policy.allowPrivate.includes(l.id)
        const overage = policy.allowOverage.includes(l.id)
        const grant = policy.codeGrants?.find(g => g.lane === l.id && g.project === project)
        const eligible = !!(project && codePermission && privateGrant && overage && l.localReservationMicros &&
          l.directSetup?.private && l.directSetup.model && policy.directModels?.[l.id] === l.directSetup.model)
        const approved = eligible && grant?.maxFiles === 3 && grant.permission === codePermission && grant.model === l.directSetup?.model
        return (
          <section className="pr-box" key={l.id} aria-label={describe(l)}>
            <strong>{describe(l)}</strong>
            <label className="pr-toggle">
              <input
                type="checkbox"
                checked={privateGrant}
                onChange={() => toggle('allowPrivate', l.id)}
              />
              Allow private context
            </label>
            {l.billing === 'local' ? (
              <small>
                On device · No provider charge. Project approval and per-call confirmation required.
              </small>
            ) : (
              <>
                <label className="pr-toggle">
                  <input
                    type="checkbox"
                    checked={overage}
                    onChange={() => toggle('allowOverage', l.id)}
                  />
                  Allow overage within spend limits
                </label>
                <small className={overage ? 'pr-warn' : ''}>
                  {overage
                    ? l.supportsDirect
                      ? 'Paid requests also require private text setup, model approval and confirmation for each request.'
                      : 'Additional charges permitted within the configured limits.'
                    : l.billing === 'credits'
                      ? 'Credits only · Pause or fall back if credits cannot be verified.'
                      : l.billing === 'balance'
                        ? 'Prepaid balance only · Pause or fall back if funds cannot be verified.'
                        : 'Subscription · No overage permitted.'}
                </small>
                {l.supportsDirect && (
                  <>
                    {policy.directModels?.[l.id] && (policy.directModels[l.id] !== l.directSetup?.model || !l.localReservationMicros) && (
                      <button type="button" onClick={() => approve(l, false)}>
                        Revoke saved paid model · {policy.directModels[l.id]}
                      </button>
                    )}
                    <fieldset disabled={!privateGrant || !overage || !l.directSetup?.private || !l.localReservationMicros}>
                      <ProviderDirectConsent
                        lane={l.id}
                        checked={!!policy.directModels?.[l.id] && policy.directModels[l.id] === l.directSetup?.model}
                        onChange={(checked) => approve(l, checked)}
                        ceilingMicros={l.localReservationMicros}
                      />
                    </fieldset>
                    <label className="pr-toggle">
                      <input type="checkbox" disabled={!eligible} checked={approved}
                        onChange={event => coding(l, event.currentTarget.checked)} />
                      Allow coding on up to three files per request in this project
                    </label>
                    <small>
                      {!project || !codePermission ? 'Open a trusted project to approve coding. ' : ''}
                      Requires paid text approval. Confirm before sending the assignment and its
                      UTF-8 files (up to 8 KiB combined). Review the proposed edit before
                      it enters the isolated workspace for verification. Teams cannot transfer this grant.
                    </small>
                    {grant && !approved && (
                      <button type="button" onClick={() => coding(l, false)}>Revoke inactive coding grant</button>
                    )}
                    {!l.localReservationMicros && <small>{l.reason}</small>}
                  </>
                )}
              </>
            )}
          </section>
        )
      })}
      {orphaned.map((id) => (
        <div className="pr-row" key={id}>
          <small>Unregistered option · {id}</small>
          <button
            type="button"
            onClick={() =>
              update({
                allowPrivate: policy.allowPrivate.filter((v) => v !== id),
                allowOverage: policy.allowOverage.filter((v) => v !== id),
                ...revokeCoding(id),
                ...(policy.directModels?.[id] && { directModels: Object.fromEntries(Object.entries(policy.directModels).filter(([key]) => key !== id)) }),
              })
            }
          >
            Revoke saved grants
          </button>
        </div>
      ))}
    </>
  )
}

// A current account preference cannot identify an earlier request.
function routeLabel(lanes: Lane[], id: string) {
  const item = lanes.find((l) => l.id === id)
  return item ? describe({ ...item, directSetup: undefined }) : id || 'No provider'
}

function History({ recent, lanes }: { recent: RecordEntry[]; lanes: Lane[] }) {
  const [lane, select] = useState('')
  const [limit, more] = useState(8)
  const rows = recent.filter((r) => !lane || r.lane === lane)
  const label = (id: string) => routeLabel(lanes, id)
  return (
    <>
      <div className="pr-row">
        <Clock3 />
        <strong>Recent routing history</strong>
        <select
          className="pr-fill"
          aria-label="Filter history"
          value={lane}
          onChange={(e) => {
            select(e.target.value)
            more(8)
          }}
        >
          <option value="">All providers</option>
          {[...new Set(recent.map((r) => r.lane).filter(Boolean))].map((id) => (
            <option key={id} value={id}>
              {label(id)}
            </option>
          ))}
        </select>
      </div>
      {!rows.length ? (
        <p>No routing records here yet.</p>
      ) : (
        <small>
          Reservations show the amount held before a request. A missing cost is unconfirmed.
        </small>
      )}
      <ProviderUsage rows={rows} label={label} usd={usd} />
      {rows.slice(0, limit).map((r, i) => (
        <details key={[r.request, r.at, i].join('-')}>
          <summary>
            {label(r.lane)} · {r.status} ·{' '}
            {r.costMicros == null ? 'Cost unconfirmed' : '$' + usd(r.costMicros)}
            <small>
              {when(r.at)}
              {r.role ? ' · ' + r.role : ''}
            </small>
          </summary>
          <dl>
            {r.reason && (
              <>
                <dt>Reason</dt>
                <dd>{r.reason}</dd>
              </>
            )}
            {!!r.resetAt && (
              <>
                <dt>Reset</dt>
                <dd>{when(r.resetAt)}</dd>
              </>
            )}
            <dt>Reserved</dt>
            <dd>{r.reservedMicros == null ? 'Unknown' : '$' + usd(r.reservedMicros)}</dd>
            <dt>Input tokens</dt>
            <dd>{r.inputTokens?.toLocaleString() ?? 'Unknown'}</dd>
            <dt>Of which cached</dt>
            <dd>{r.cachedInputTokens?.toLocaleString() ?? 'Unknown'}</dd>
            <dt>Output tokens</dt>
            <dd>{r.outputTokens?.toLocaleString() ?? 'Unknown'}</dd>
            <dt>Of which reasoning</dt>
            <dd>{r.reasoningOutputTokens?.toLocaleString() ?? 'Unknown'}</dd>
            <dt>Project</dt>
            <dd>{r.project || 'Unspecified'}</dd>
            {r.team && (
              <>
                <dt>Team</dt>
                <dd>{r.team}</dd>
              </>
            )}
            {r.worker && (
              <>
                <dt>Worker</dt>
                <dd>{r.worker}</dd>
              </>
            )}
            {r.revision != null && (
              <>
                <dt>Policy revision</dt>
                <dd>{r.revision}</dd>
              </>
            )}
            <dt>Task</dt>
            <dd>{r.job || 'Unspecified'}</dd>
            <dt>Request</dt>
            <dd>{r.request || 'Unspecified'}</dd>
          </dl>
        </details>
      ))}
      {rows.length > limit && (
        <button type="button" onClick={() => more(limit + 20)}>
          Show earlier records
        </button>
      )}
    </>
  )
}

const services = {
  'openai-astra': { name: 'OpenAI', models: ['gpt-6.3-astra'] },
  'deepseek-api': { name: 'DeepSeek', models: ['deepseek-flash', 'deepseek-v4-pro'] },
}
type ApiLane = keyof typeof services
type LocalAccount = {
  lane: ApiLane
  configured: boolean
  storage: string
  model: string
  reason: string
  allowPrivate: boolean
  allowBalance: boolean
}
type ApiAction = 'save' | 'forget' | 'check'
type Metadata = { accounts: LocalAccount[] }
type ApiHealth = {
  lane: ApiLane
  model: string
  modelAvailable: boolean
  reason: string
  rateContext: string
  balanceStatus: string
  balanceMicros: number | null
  balances: { currency: string; total: string }[]
}
const billingStatus: Record<string, string> = {
  'not-supported': 'Account balance checks are unsupported for this API.',
  'not-permitted': 'Balance lookup was not enabled for this account.',
  unavailable: 'Balance unavailable.',
  available: 'Provider-reported balance',
  insufficient: 'The provider reports an insufficient balance.',
}

// Only project the nonsecret fields from a successful native receipt. Never
// render exception text, raw API replies or the submitted credential.
function publicMessage(v: unknown) {
  return typeof v === 'string' ? v.replace(/[A-Za-z0-9_-]{16,}/g, '[redacted]').slice(0, 500) : ''
}
function publicModel(lane: ApiLane, value: string) {
  return services[lane].models.includes(value) ? value : ''
}
function metadata(result: Metadata): LocalAccount[] {
  const accounts: LocalAccount[] = []
  for (const lane of Object.keys(services) as ApiLane[]) {
    const a = result.accounts.find((item) => item.lane === lane)
    if (a)
      accounts.push({
        lane,
        configured: a.configured === true,
        model: publicModel(lane, a.model),
        storage: ['Windows Credential Manager', 'Secret Service'].includes(a.storage)
          ? a.storage
          : 'Unavailable',
        reason: publicMessage(a.reason),
        allowPrivate: a.allowPrivate === true,
        allowBalance: lane === 'deepseek-api' && a.allowBalance === true,
      })
  }
  if (!accounts.length) throw Error()
  return accounts
}
function healthInfo(a: LocalAccount, r: ApiHealth): ApiHealth {
  if (r.lane !== a.lane || !publicModel(a.lane, r.model) || r.model !== a.model) throw Error()
  return {
    lane: a.lane,
    model: a.model,
    modelAvailable: r.modelAvailable === true,
    reason: publicMessage(r.reason),
    rateContext: publicMessage(r.rateContext),
    balanceStatus: Object.hasOwn(billingStatus, r.balanceStatus) ? r.balanceStatus : 'unavailable',
    balanceMicros:
      a.allowBalance &&
      r.balanceMicros != null &&
      Number.isSafeInteger(r.balanceMicros) &&
      r.balanceMicros >= 0
        ? r.balanceMicros
        : null,
    balances: a.allowBalance
      ? (r.balances ?? [])
          .filter(
            (b) =>
              ['CNY', 'USD'].includes(b.currency) &&
              typeof b.total === 'string' &&
              /^[+-]?\d{1,22}(?:\.\d{1,18})?$/.test(b.total),
          )
          .map(({ currency, total }) => ({ currency, total }))
      : [],
  }
}
function Health({ result }: { result: ApiHealth }) {
  return (
    <div className="pr-result" role="status">
      <strong>
        {result.model} · {result.modelAvailable ? 'Model listed' : 'Model availability unconfirmed'}
      </strong>
      <small>{billingStatus[result.balanceStatus]}</small>
      {result.balances.map((b, i) => (
        <span key={i}>
          {b.currency} {b.total}
        </span>
      ))}
      {result.balanceMicros != null && !result.balances.some((b) => b.currency === 'USD') && (
        <span>USD {usd(result.balanceMicros)}</span>
      )}
      {result.rateContext && <small>{result.rateContext}</small>}
      {result.reason && <small className="pr-warn">{result.reason}</small>}
    </div>
  )
}

async function accountReading(project: string | undefined, account: LocalAccount) {
  const { lane, model } = account
  try {
    const result = healthInfo(
      account,
      await invoke<ApiHealth>('direct_api', {
        request: { op: 'check', lane, consent: true },
      }),
    )
    const amounts = result.balances.map((b) => b.currency + ' ' + b.total)
    if (result.balanceMicros != null && !result.balances.some((b) => b.currency === 'USD'))
      amounts.push('USD ' + usd(result.balanceMicros))
    publishReading(project, lane, {
      at: Date.now(),
      model,
      verified: result.modelAvailable,
      connection: result.modelAvailable ? 'Connected' : 'Model unverified',
      balance:
        amounts.join(' · ') ||
        (lane === 'deepseek-api' && !account.allowBalance ? 'Balance checks off' : undefined),
      note: [result.modelAvailable ? '' : result.reason, result.balanceStatus === 'not-permitted' ? 'Choose Manage → Replace key and enable balance lookup to see credits.' : billingStatus[result.balanceStatus]].filter(Boolean).join(' · '),
    })
    return result
  } catch {
    publishReading(project, lane, { at: Date.now(), model, connection: 'Check incomplete' })
    throw Error()
  }
}

function AccountActions({
  project,
  account,
  replace,
  initial,
}: {
  initial?: ApiAction
  project?: string
  account: LocalAccount
  replace: (a: LocalAccount[]) => void
}) {
  const { lane, storage, configured } = account
  const { name, models } = services[lane]
  const [action, choose] = useState<ApiAction | undefined>(storage === 'Unavailable' || (!configured && initial !== 'save') ? undefined : initial)
  const [busy, wait] = useState(false)
  const [notice, show] = useState('')
  const [error, fail] = useState('')
  const [result, report] = useState<ApiHealth>()
  const [model, pick] = useState(account.model || models[0])
  const [allowPrivate, permit] = useState(false)
  const [allowBalance, balance] = useState(false)
  const [consent, confirm] = useState(false)
  const input = useRef<HTMLInputElement>(null)
  useEffect(() => {
    const field = input.current
    return () => {
      if (field) field.value = ''
    }
  }, [action])
  function start(next?: ApiAction) {
    if (input.current) input.current.value = ''
    fail('')
    show('')
    report(undefined)
    confirm(false)
    permit(false)
    balance(false)
    pick(account.model || models[0])
    choose(next)
  }
  async function perform() {
    if (!action || !consent || busy) return
    fail('')
    wait(true)
    confirm(false)
    try {
      if (action === 'check') {
        report(await accountReading(project,account))
      } else {
        let pending: Promise<Metadata>
        if (action === 'save') {
          const field = input.current
          if (!field || !/^[A-Za-z0-9_-]{16,512}$/.test(field.value)) {
            if (field) field.value = ''
            fail('Enter a valid key with 16–512 letters, digits, underscores or hyphens.')
            return
          }
          // The key only moves from this uncontrolled field into the native IPC call.
          // Clear before waiting for confirmation, including synchronous IPC failures.
          try {
            pending = invoke<Metadata>('direct_api', {
              request: {
                op: 'save',
                lane,
                key: field.value,
                model,
                consent: true,
                allowPrivate,
                allowBalance,
              },
            })
          } finally {
            field.value = ''
          }
        } else
          pending = invoke<Metadata>('direct_api', {
            request: { op: 'forget', lane, consent: true },
          })
        const next = metadata(await pending)
        if (next.find((a) => a.lane === lane)?.configured !== (action === 'save')) throw Error()
        clearApiReadings(lane)
        replace(next)
        show(
          action === 'save' ? 'Saved to protected storage.' : 'Saved key removed from this device.',
        )
      }
      choose(undefined)
    } catch {
      fail(
        action === 'check'
          ? 'Check cancelled or unavailable. Verify account access and try again.'
          : 'Change not confirmed. Check native consent and credential storage, then reopen this section to verify.',
      )
    } finally {
      wait(false)
    }
  }
  return (
    <fieldset className="pr-box pr-account" aria-label={name + ' API account'} disabled={busy}>
      <div className="pr-row">
        <strong>{name} API</strong>
        <small className="pr-last">{configured ? 'Configured' : 'Not configured'}</small>
      </div>
      <small>
        {configured && account.model ? account.model + ' · ' : ''}
        {storage === 'Unavailable' ? 'Protected storage unavailable' : storage}
      </small>
      {configured && (
        <small>
          {account.allowPrivate
            ? 'Private access also requires routing permission.'
            : 'Private context off.'}
          {lane === 'deepseek-api' &&
            (account.allowBalance ? ' Balance checks allowed.' : ' Balance checks off.')}
        </small>
      )}
      {!result && account.reason && <small>{account.reason}</small>}
      {result && <Health result={result} />}
      {!action ? (
        <div className="pr-row">
          <button type="button" disabled={storage === 'Unavailable'} onClick={() => start('save')}>
            {configured ? 'Replace key' : 'Add key'}
          </button>
          {configured && (
            <>
              <button
                type="button"
                disabled={storage === 'Unavailable'}
                onClick={() => start('check')}
              >
                Check account
              </button>
              <button type="button" className="pr-last" onClick={() => start('forget')}>
                Forget key
              </button>
            </>
          )}
        </div>
      ) : (
        <>
          {action === 'save' && (
            <>
              <label>
                API model
                <select
                  value={model}
                  onChange={(e) => {
                    pick(e.target.value)
                    confirm(false)
                  }}
                >
                  {models.map((m) => (
                    <option key={m} value={m}>
                      {m}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                {name} API key
                <input
                  ref={input}
                  type="password"
                  autoComplete="off"
                  autoCapitalize="none"
                  spellCheck={false}
                  data-lpignore="true"
                  data-1p-ignore="true"
                  onInput={() => confirm(false)}
                  onKeyDown={(e) => {
                    e.stopPropagation()
                    if (e.key === 'Enter') e.preventDefault()
                  }}
                />
              </label>
              {lane === 'openai-astra' ? (
                <small>OpenAI API billing is separate from ChatGPT and Codex subscriptions.</small>
              ) : (
                <small>
                  DeepSeek rates can change. The reported balance alone cannot enforce a spending
                  limit.
                </small>
              )}
              <label className="pr-toggle">
                <input
                  type="checkbox"
                  checked={allowPrivate}
                  onChange={() => {
                    permit(!allowPrivate)
                    confirm(false)
                  }}
                />
                Allow private text to be sent to {name} for approved tasks
              </label>
              <small>Leave this off for account and balance checks. Sending task descriptions or approved project text also requires permission under Permissions.</small>
              {lane === 'deepseek-api' && (
                <label className="pr-toggle">
                  <input
                    type="checkbox"
                    checked={allowBalance}
                    onChange={() => {
                      balance(!allowBalance)
                      confirm(false)
                    }}
                  />
                  Allow balance lookup during explicit checks
                </label>
              )}
              {configured && (
                <small>Replacing the key also replaces the saved permissions above.</small>
              )}
              {!configured && (
                <button type="button" onClick={() => start('forget')}>
                  Remove a leftover key
                </button>
              )}
            </>
          )}
          <label className="pr-toggle">
            <input type="checkbox" checked={consent} onChange={() => confirm(!consent)} />
            {action === 'save'
              ? 'Store this key in ' + storage + ' for ' + name + '.'
              : action === 'forget'
                ? 'Delete the local key. The provider key remains valid until revoked there.'
                : 'Read the stored key and contact ' +
                  name +
                  ' to check model availability' +
                  (account.allowBalance ? ' and account balance.' : '.')}
          </label>
          <small>Confirm this action in the native prompt. No model task will run.</small>
          <div className="pr-row">
            <button type="button" onClick={() => start()}>
              Cancel
            </button>
            <button type="button" className="primary" disabled={!consent} onClick={perform}>
              {action === 'save'
                ? 'Save key'
                : action === 'check'
                  ? 'Run account check'
                  : 'Remove local key'}
            </button>
          </div>
        </>
      )}
      {busy && <small role="status">Waiting for confirmation…</small>}
      {notice && <small role="status">{notice}</small>}
      {error && (
        <small role="alert" className="pr-warn">
          {error}
        </small>
      )}
    </fieldset>
  )
}

function InlineAccount({panel,project,updated}:{panel:Panel;project?:string;updated:(next:LocalAccount[])=>void}) {
  const [account, setAccount] = useState<LocalAccount>()
  const [error, fail] = useState(false)
  useEffect(()=>{
    let active = true
    void invoke<Metadata>('direct_api',{request:{op:'local'}}).then(value=>{
      if (!active) return
      const found = metadata(value).find(a=>a.lane===panel.id)
      if(!found) throw Error()
      setAccount(found)
    }).catch(()=>{if(active)fail(true)})
    return ()=>{active=false}
  },[panel.id])
  if(error) return <small role="alert">Account settings unavailable. Close and try again.</small>
  if(!account) return <small role="status">Reading account settings…</small>
  return <AccountActions project={project} account={account} initial={panel.action} replace={next=>{
    setAccount(next.find(a=>a.lane===panel.id))
    updated(next)
  }}/>
}

function DirectAccounts({ project, updated }: { project?: string; updated: (accounts: LocalAccount[]) => void }) {
  const [open, toggle] = useState(false)
  const [accounts, set] = useState<LocalAccount[]>()
  const [error, fail] = useState(false)
  const id = useId()
  const generation = useRef(0)
  const currentView = generation.current
  function reveal() {
    const current = ++generation.current
    toggle(!open)
    set(undefined)
    fail(false)
    if (!open)
      void invoke<Metadata>('direct_api', { request: { op: 'local' } })
        .then((result) => {
          if (current === generation.current) set(metadata(result))
        })
        .catch(() => {
          if (current === generation.current) fail(true)
        })
  }
  return (
    <div className="pr-direct">
      <button type="button" onClick={reveal} aria-expanded={open} aria-controls={id}>
        <ChevronRight />
        Direct API accounts
      </button>
      <div id={id} hidden={!open}>
        {open && (
          <>
            <small>
              Optional setup for this device. Account actions take effect separately from Save
              settings. Paid inference stays blocked without explicit local reservation and native confirmation.
            </small>
            {error ? (
              <small role="alert" className="pr-warn">
                Account settings unavailable. Reopen this section to retry.
              </small>
            ) : accounts ? (
              accounts.map((a) => (
                <AccountActions
                  key={a.lane}
                  project={project}
                  account={a}
                  replace={(next) => {
                    updated(next)
                    if (currentView === generation.current) set(next)
                  }}
                />
              ))
            ) : (
              <small role="status">Reading account settings…</small>
            )}
          </>
        )}
      </div>
    </div>
  )
}

type Team = {
  id: string
  name: string
  roles: { role: string; order: string[] }[]
  workers: { worker: string; order: string[] }[]
}
type Target = 'role' | 'worker'
function nameError(teams: Team[]) {
  const names = new Set<string>()
  for (const t of teams) {
    const name = t.name.trim().toLowerCase()
    if (!name || Array.from(name).length > 80) return 'Give each team a name of 1–80 characters.'
    if (names.has(name)) return 'Team names must be unique.'
    names.add(name)
  }
  return ''
}
function suggestedName(teams: Team[], basis = 'New team') {
  const names = new Set(teams.map((t) => t.name.trim().toLowerCase()))
  let result = basis
  for (let i = 2; names.has(result.toLowerCase()); i++) result = basis + ' ' + i
  return result
}

function TeamEditor({
  snapshot,
  policy,
  update,
}: {
  snapshot: Snapshot
  policy: Policy
  update: (p: Partial<Policy>) => void
}) {
  const teams = policy.teams ?? []
  const [selected, select] = useState(policy.defaultTeam)
  const current = teams.find((t) => t.id === selected) ?? teams[0]
  function add(copy?: Team) {
    if (teams.length >= 64) return
    const id = crypto.randomUUID()
    const name = suggestedName(
      teams,
      copy ? Array.from(copy.name.trim()).slice(0, 68).join('') + ' copy' : undefined,
    )
    const entry: Team = {
      id,
      name,
      roles: copy?.roles.map((r) => ({ ...r, order: [...r.order] })) ?? [],
      workers: copy?.workers.map((r) => ({ ...r, order: [...r.order] })) ?? [],
    }
    update({ teams: [...teams, entry] })
    select(id)
  }
  function change(p: Partial<Team>) {
    update({ teams: teams.map((t) => (t.id === current.id ? { ...t, ...p } : t)) })
  }
  return (
    <>
      <div className="pr-row">
        <strong>Team presets</strong>
        <button
          type="button"
          className="pr-last"
          disabled={teams.length >= 64}
          onClick={() => add()}
        >
          <Plus />
          New team
        </button>
      </div>
      <small>
        Use a team for a request or make it the default. These orders never change spending limits
        or privacy permissions.
      </small>
      {current && (
        <>
          <label>
            Choose a team
            <select value={current.id} onChange={(e) => select(e.target.value)}>
              {teams.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name || 'Untitled'}
                  {policy.defaultTeam === t.id ? ' · Default' : ''}
                </option>
              ))}
            </select>
          </label>
          <div className="pr-row">
            <label className="pr-fill">
              Team name
              <input
                value={current.name}
                maxLength={80}
                onChange={(e) => change({ name: e.target.value })}
              />
            </label>
            <button type="button" disabled={teams.length >= 64} onClick={() => add(current)}>
              Duplicate team
            </button>
            <button
              type="button"
              onClick={() => {
                update({
                  teams: teams.filter((t) => t.id !== current.id),
                  ...(policy.defaultTeam === current.id ? { defaultTeam: undefined } : {}),
                })
                select(undefined)
              }}
            >
              <Trash2 />
              Remove team
            </button>
          </div>
          <label className="pr-toggle">
            <input
              type="checkbox"
              checked={current.id === policy.defaultTeam}
              onChange={(e) => update({ defaultTeam: e.target.checked ? current.id : undefined })}
            />
            Use as default team
          </label>
          <TargetOrders
            key={current.id}
            snapshot={snapshot}
            team={current}
            policy={policy}
            change={change}
          />
        </>
      )}
    </>
  )
}

function TargetOrders({
  snapshot,
  team,
  policy,
  change,
}: {
  snapshot: Snapshot
  team: Team
  policy: Policy
  change: (t: Partial<Team>) => void
}) {
  const roles = useId()
  const rows = [
    ...team.roles.map((r) => ({ kind: 'role' as const, id: r.role, order: r.order })),
    ...team.workers.map((w) => ({ kind: 'worker' as const, id: w.worker, order: w.order })),
  ]
  const [selected, pick] = useState('')
  const [editing, form] = useState<'copy' | 'add' | 'rename' | undefined>(
    rows.length ? undefined : 'add',
  )
  const [kind, choose] = useState<Target>('role')
  const [text, input] = useState('')
  const key = (row: (typeof rows)[number]) => row.kind + '/' + row.id
  const current = rows.find((r) => key(r) === selected) ?? rows[0]
  const target = text.trim()
  const duplicate = rows.some((r) => r.kind === kind && r.id === target)
  const valid = /^[A-Za-z0-9_-]{1,100}$/.test(target)
  const full = (kind === 'worker' ? team.workers : team.roles).length >= 128 && editing !== 'rename'
  function replace(next: typeof rows) {
    change({
      roles: next.filter((r) => r.kind === 'role').map((r) => ({ role: r.id, order: r.order })),
      workers: next
        .filter((r) => r.kind === 'worker')
        .map((r) => ({ worker: r.id, order: r.order })),
    })
  }
  function start(mode: typeof editing) {
    input(mode === 'rename' ? current.id : '')
    choose(current?.kind ?? 'role')
    form(mode)
  }
  function add() {
    const row = { kind, id: target, order: [...(editing === 'add' ? policy.order : current.order)] }
    replace(editing === 'rename' ? rows.map((r) => (r === current ? row : r)) : [...rows, row])
    pick(key(row))
    start(undefined)
  }
  return (
    <>
      <small>
        For individual workers, an exact ID wins over a role and number (implementer-2), then a
        worker number (2). The role order comes next, followed by project and role rules.
      </small>
      {editing ? (
        <section className="pr-box">
          <strong>
            {editing === 'copy'
              ? 'Duplicate order'
              : editing === 'rename'
                ? 'Rename target'
                : 'New fallback order'}
          </strong>
          <div className="pr-grid">
            <label>
              Applies to
              <select
                disabled={editing === 'rename'}
                value={kind}
                onChange={(e) => {
                  choose(e.target.value as Target)
                  input('')
                }}
              >
                <option value="role">Role</option>
                <option value="worker">Individual worker</option>
              </select>
            </label>
            <label>
              {kind === 'role' ? 'Role ID' : 'Worker ID'}
              <input
                list={kind === 'role' ? roles : undefined}
                maxLength={100}
                value={text}
                onChange={(e) => input(e.target.value)}
              />
            </label>
            <datalist id={roles}>
              {[
                ...new Set([
                  'planner',
                  'assistant',
                  'implementer',
                  'researcher',
                  'lead',
                  'teamLead',
                  'critic',
                  'advisor',
                  'reviewer',
                  ...snapshot.recent.map((e) => e.role).filter(Boolean),
                ]),
              ].map((r) => (
                <option key={r} value={r} />
              ))}
            </datalist>
          </div>
          <small>
            {full
              ? 'Maximum of 128 orders for this target type.'
              : duplicate
                ? 'This target already has an order.'
                : text && !valid
                  ? 'Use letters, numbers, underscores or hyphens.'
                  : editing === 'add'
                    ? 'Starts with a copy of the default order.'
                    : editing === 'copy'
                      ? 'Copying the order for ' + current.id + '.'
                      : 'Change only the target ID.'}
          </small>
          <div className="pr-row">
            <button type="button" onClick={() => start(undefined)}>
              Cancel
            </button>
            <button
              type="button"
              className="primary"
              disabled={!valid || duplicate || full}
              onClick={add}
            >
              {editing === 'rename'
                ? 'Rename target'
                : editing === 'copy'
                  ? 'Copy order'
                  : 'Create order'}
            </button>
          </div>
        </section>
      ) : (
        <>
          <div className="pr-row">
            {current && (
              <label className="pr-fill">
                Team order
                <select value={key(current)} onChange={(e) => pick(e.target.value)}>
                  {rows.map((r) => (
                    <option key={key(r)} value={key(r)}>
                      {r.kind === 'role' ? 'Role' : 'Worker'} · {r.id}
                    </option>
                  ))}
                </select>
              </label>
            )}
            <button type="button" onClick={() => start('add')}>
              <Plus />
              Add order
            </button>
          </div>
          {current && (
            <>
              <div className="pr-row">
                <button type="button" onClick={() => start('copy')}>
                  Duplicate order
                </button>
                <button type="button" onClick={() => start('rename')}>
                  Rename target
                </button>
                <button
                  type="button"
                  onClick={() => {
                    replace(rows.filter((r) => r !== current))
                    pick('')
                  }}
                >
                  Remove order
                </button>
              </div>
              <Chain
                key={key(current)}
                policy={policy}
                lanes={snapshot.lanes}
                preset={snapshot.preset}
                order={current.order}
                change={(order) => replace(rows.map((r) => (r === current ? { ...r, order } : r)))}
              />
            </>
          )}
        </>
      )}
    </>
  )
}

export type { ProviderSelection } from './model'
export type ProviderSelectorProps = {
  portable?: boolean
  retainedEdit?: boolean
  offlineSource?: {
    id: string
    lane?: string
    brief: string
    focus?: string
    output: string
    held: boolean
    eligible: boolean
  }
  nativeDraft?: Pick<Options, 'astra' | 'effort' | 'strategy' | 'workerModes'> & { text: string }
  nativeWorker?: { task: string; revision: number }
  label?: string
  project: string
  role: string
  slot?: number
  previewCount?: number
  textResearch?: boolean
  worker?: string
  job?: string
  capabilities?: string[]
  privateContext?: boolean
  team?: string
  order?: string[]
  revision?: number
  disabled?: boolean
  onTeam?: (team?: string) => void
  onOrder?: (order?: string[]) => void
  onRevision?: (revision: number) => void
  onApply?: (value: ProviderSelection, checkpoint?: string) => void | Promise<void>
  onSelect?: (value: ProviderSelection) => void
}
export type Preview = {
  revision: number
  nativeSelector?: string
  team?: string
  source: 'worker' | 'team-worker' | 'team-role' | 'rule' | 'default'
  order: string[]
  lane?: string
  reason: string
  enabled?: boolean
  checks: { lane: string; status: 'ready' | 'skipped' | 'paused'; reason: string; model?: string; localReservationMicros?: number }[]
}
type Part = 'worker' | 'team' | 'order' | 'composer'
export const sources = {
  worker: 'Custom order',
  'team-worker': 'Team worker',
  'team-role': 'Team role',
  rule: 'Routing override',
  default: 'Default order',
}

type PreviewTarget = { role: string; slot?: number; worker?: string; capabilities: string[] }
type TeamResult = { label: string; data: Preview }

async function nativePreview(props: ProviderSelectorProps, target: PreviewTarget) {
  if (props.portable) return undefined
  if (props.nativeWorker) return props.nativeWorker
  const draft = props.nativeDraft
  if (!draft) return undefined
  const strategy = draft.strategy ?? 'automatic'
  let mode: AstraMode = 'auto'
  if (target.role === 'assistant' || target.role === 'researcher') {
    mode = draft.workerModes?.[target.slot ?? 1] ?? draft.astra ?? 'auto'
    if (target.role === 'assistant' && mode === 'auto') {
      mode =
        strategy === 'economy' || strategy === 'fast'
          ? 'standard'
          : (await invoke<{ resolvedMode: 'standard' | 'persistent' }>('resolve_mode', {
              text: draft.text,
            })).resolvedMode
    }
  }
  // Mirror the send path. A Persistent default clears any hidden effort.
  return { mode, strategy, effort: draft.astra === 'persistent' ? '' : draft.effort }
}

export function previewName(lane: Lane, data: Preview) {
  const check = data.checks.find((c) => c.lane === lane.id)
  if (check?.status === 'ready' && check.model && lane.supportsDirect && Object.hasOwn(services, lane.id)) {
    const model = publicModel(lane.id as ApiLane, check.model)
    if (model) return [lane.provider, model, lane.effort, 'API overage'].join(' · ')
  }
  return lane.id === 'native' && data.nativeSelector
    ? describe({ ...lane, effort: data.nativeSelector })
    : describe(lane)
}

function researchTargets(props: ProviderSelectorProps): PreviewTarget[] {
  const count = props.previewCount ?? 0
  if (props.role !== 'researcher' || !Number.isInteger(count) || count < 2 || count > 32) return []
  const targets: PreviewTarget[] = Array.from({ length: count }, (_, index) => ({
    role: 'researcher',
    slot: index + 1,
    capabilities: [props.textResearch ? 'text' : 'tools'],
  }))
  if (count > 4) {
    for (let slot = 1; slot <= Math.ceil(count / 4); slot++)
      targets.push({ role: 'teamLead', slot, capabilities: ['tools'] })
  }
  targets.push({ role: 'lead', capabilities: ['tools'] })
  return targets
}

function TeamPreflight({ results, lanes }: { results: TeamResult[]; lanes: Lane[] }) {
  const held = results.filter(({ data }) => !data.lane).length
  return (
    <section className="pr-result">
      <strong role="status">
        Local preflight · {results.length - held} eligible · {held} on hold
      </strong>
      <small>
        Unconfirmed until execution. Each check uses current limits independently. No funds or
        capacity reserved.
      </small>
      <ol className="pr-preflight" aria-label="Worker routes">
        {results.map(({ label, data }) => {
          const last = data.checks.at(-1)
          const id = data.lane ?? last?.lane
          const lane = lanes.find((l) => l.id === id)
          const skipped = data.checks.filter((c) => c.status === 'skipped')
          const first = skipped[0]
          const previous = lanes.find((l) => l.id === first?.lane)
          return (
            <li key={label}>
              <strong>{label}</strong>
              <div>
                <span className={data.lane ? 'pr-ready' : 'pr-warn'}>
                  {data.lane ? (first ? 'Fallback' : 'Eligible') : 'On hold'}
                </span>
                {id && (data.lane ? ' · ' : ' · Last checked · ') + (lane ? previewName(lane, data) : id)}
                {!!last?.localReservationMicros && data.lane && (
                  <small>Confirm private brief at launch · Local reservation ${usd(last.localReservationMicros)}</small>
                )}
                <small>
                  {sources[data.source]}
                  {!data.lane
                    ? ' · ' + (data.reason || last?.reason || 'No eligible provider')
                    : first &&
                      ' · Skipped ' +
                        (previous?.provider ?? first.lane) +
                        ' · ' +
                        first.reason +
                        (skipped.length > 1 ? ' (+' + (skipped.length - 1) + ' more)' : '')}
                </small>
              </div>
            </li>
          )
        })}
      </ol>
    </section>
  )
}

function PreviewOrder({
  snapshot,
  props,
  team,
  order,
  customize,
  bindRevision,
  reload,
}: {
  snapshot: Snapshot
  props: ProviderSelectorProps
  team?: string
  order?: string[]
  customize?: (order: string[]) => void
  bindRevision?: (revision: number) => void
  reload: () => void
}) {
  const [data, set] = useState<Preview>()
  const [results, show] = useState<TeamResult[]>()
  const [busy, wait] = useState<'team' | 'single' | 'copy'>()
  const targets = researchTargets(props)
  const [error, fail] = useState('')
  const alive = useRef(true)
  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
    }
  }, [])
  async function check(target: PreviewTarget) {
    const native = props.nativeDraft || props.nativeWorker ? await nativePreview(props, target) : undefined
    if (!alive.current) throw Error('Preview changed.')
    const response = await invoke<Preview>('providers', {
      request: {
        op: 'preview',
        expected: snapshot.revision,
        project: props.project,
        private: props.privateContext ?? true,
        ...(team ? { team } : {}),
        ...(order ? { order } : {}),
        ...(props.job ? { job: props.job } : {}),
        ...(native ? { native } : {}),
        ...target,
      },
    })
    if (response.revision !== snapshot.revision)
      throw Error('Settings changed. Reload before previewing.')
    return response
  }
  async function preview(mode: 'team' | 'single' | 'copy') {
    if (busy) return
    wait(mode)
    fail('')
    set(undefined)
    show(undefined)
    try {
      if (mode === 'team') {
        const rows: TeamResult[] = []
        for (const target of targets) {
          const response = await check(target)
          if (!alive.current) return
          const label =
            target.role === 'lead'
              ? 'Final lead'
              : (target.role === 'researcher' ? 'Researcher ' : 'Team lead ') + target.slot
          rows.push({ label, data: response })
        }
        show(rows)
        return
      }
      const response = await check({
        role: props.role,
        capabilities: targets[0]?.capabilities ?? props.capabilities ?? [],
        ...(props.worker ? { worker: props.worker } : {}),
        ...(props.slot ? { slot: props.slot } : {}),
      })
      if (!alive.current) return
      if (mode === 'copy') customize?.([...response.order])
      else set(response)
    } catch (e) {
      if (alive.current) fail(problem(e))
    } finally {
      if (alive.current) wait(undefined)
    }
  }
  return (
    <>
      <div className="pr-row">
        <button type="button" disabled={!!busy} onClick={() => preview('single')}>
          {busy === 'single' ? 'Checking…' : 'Preview order'}
        </button>
        {targets.length > 0 && (
          <button type="button" disabled={!!busy} onClick={() => preview('team')}>
            {busy === 'team' ? 'Checking workers…' : 'Preview all workers (' + targets.length + ')'}
          </button>
        )}
        {customize && (
          <button type="button" disabled={!!busy} onClick={() => preview('copy')}>
            {busy === 'copy' ? 'Checking…' : 'Customize order'}
          </button>
        )}
      </div>
      {error && (
        <div className="pr-row">
          <small className="pr-warn" role="alert">
            {error}
          </small>
          <button type="button" onClick={reload}>
            Refresh provider settings
          </button>
        </div>
      )}
      {results && <TeamPreflight results={results} lanes={snapshot.lanes} />}
      {data && (
        <div className="pr-result" role="status">
          <strong>
            {sources[data.source]} · {props.role}
          </strong>
          {data.order.map((id, i) => {
            const lane = snapshot.lanes.find((l) => l.id === id)
            const check = data.checks.find((c) => c.lane === id)
            return (
              <div key={id}>
                <span>
                  {i + 1}. {lane ? previewName(lane, data) : id}
                </span>
                <small className={check?.status === 'ready' ? 'pr-ready' : 'pr-warn'}>
                  {!check
                    ? 'Not evaluated'
                    : check.status === 'ready'
                      ? check.localReservationMicros
                        ? (props.role === 'implementer' ? 'Confirm assigned files' : 'Confirm private brief') + ' at launch · Local reservation $' + usd(check.localReservationMicros)
                        : lane?.billing === 'local' ? 'Eligible · Verify files and approve at launch' : 'Verified'
                      : check.status === 'paused'
                        ? 'Paused'
                        : 'Skipped'}
                  {check && check.status !== 'ready' && ' · ' + check.reason}
                  {!lane?.available && check?.status !== 'ready' && ' · Availability unverified'}
                </small>
                {lane && <SetupStatus lane={lane} />}
                {lane?.directSetup && !lane.available && <small>{lane.reason}</small>}
                <small>
                  {snapshot.policy.allowPrivate.includes(id)
                    ? 'Private work permitted by policy'
                    : 'Private work blocked by policy'}
                  {' · '}
                  {snapshot.policy.allowOverage.includes(id) ? 'Overage permitted' : 'No overage'}
                </small>
              </div>
            )
          })}
          <small>
            {data.lane
              ? 'Eligible · ' +
                (snapshot.lanes.find((l) => l.id === data.lane)?.provider ?? data.lane)
              : data.reason}
          </small>
        </div>
      )}
      {bindRevision && (data || results) && (
        <button type="button" onClick={() => bindRevision(snapshot.revision)}>
          Use previewed revision
        </button>
      )}
    </>
  )
}

function Selection({
  props,
  snapshot,
  part,
  reload,
}: {
  props: ProviderSelectorProps
  snapshot: Snapshot
  part: Part
  reload: () => void
}) {
  const { policy, revision, lanes, preset } = snapshot
  const worker = part === 'worker'
  const [draft, set] = useState({
    team: props.retainedEdit ? undefined : props.team,
    order: props.retainedEdit ? undefined : props.order,
  })
  const [saving, wait] = useState(false)
  const [last, record] = useState<string>()
  const [error, fail] = useState('')
  const { team, order } = worker ? draft : props
  const teams = policy.teams ?? []
  const invalid = !!team && !teams.some((t) => t.id === team)
  const outdated = props.revision != null && props.revision !== revision
  const defaultName = teams.find((t) => t.id === policy.defaultTeam)?.name
  const choice = JSON.stringify([team, order, revision])
  const changed = choice !== JSON.stringify([props.team, props.order, props.revision ?? revision])
  const writable =
    policy.enabled && (worker ? !!props.onApply : !!(props.onSelect || props.onOrder))
  function choose(team?: string) {
    fail('')
    if (worker) set((d) => ({ ...d, team }))
    else if (props.onSelect) props.onSelect({ team, order, revision })
    else {
      props.onTeam?.(team)
      props.onRevision?.(revision)
    }
  }
  function change(order?: string[]) {
    fail('')
    if (worker) set((d) => ({ ...d, order }))
    else if (props.onSelect) props.onSelect({ team, order, revision })
    else {
      props.onOrder?.(order)
      props.onRevision?.(revision)
    }
  }
  async function apply() {
    if (!policy.enabled || !props.onApply || saving || last === choice) return
    wait(true)
    fail('')
    try {
      await props.onApply({ team, order, revision })
      record(choice)
    } catch (e) {
      fail(problem(e))
    } finally {
      wait(false)
    }
  }
  if (worker && props.retainedEdit) {
    const eligible = lanes.filter(l => l.billing === 'subscription' &&
      (l.id === 'chatgpt-astra' || l.id.startsWith('chatgpt-astra-')) && policy.allowPrivate.includes(l.id))
    return (
      <fieldset className="pr-editor pr-selector" disabled={props.disabled || saving}>
        <strong>Continue an interrupted API edit</strong>
        <small>
          Inspect the retained files first. The signed-in worker can read project context and
          continue this assignment in its existing checkout. Previous API charges may still apply.
          Approval records the current files without sending them. Resume or retry separately.
        </small>
        {!policy.enabled || !eligible.length ? (
          <small>Enable routing and grant private context to a signed-in Astra effort in Providers.</small>
        ) : (
          <label>
            Signed-in continuation
            <select value={order?.[0] ?? ''} onChange={e => change(e.target.value ? [e.target.value] : undefined)}>
              <option value="">Choose an effort</option>
              {eligible.map(l => <option key={l.id} value={l.id}>{describe(l)}</option>)}
            </select>
          </label>
        )}
        {order && <PreviewOrder key={choice} {...{ snapshot, props, order, reload }} />}
        {error && <small role="alert">{error}</small>}
        <button type="button" disabled={!writable || !order || last === choice} onClick={apply}>
          {last === choice ? 'Continuation approved' : 'Approve continuation'}
        </button>
      </fieldset>
    )
  }
  const source = worker ? props.offlineSource : undefined
  const local = lanes.find(l => l.id === 'local-gguf')
  const blocked = source?.held
    ? 'Wait for the existing usage hold to clear before continuing.'
    : !source?.eligible
      ? 'A tool ran or the origin of this answer cannot be confirmed. Review it here before choosing a new request.'
      : !local?.available
        ? local?.reason || 'Configure a verified offline model for this project first.'
        : !writable || !policy.allowPrivate.includes(local.id)
          ? 'Enable routing and allow private context for the offline model in Providers.'
          : ''
  return (
    <fieldset className="pr-editor pr-selector" disabled={props.disabled || saving}>
      {source && (
        <details className="pr-box">
          <summary>Continue this answer offline</summary>
          <small>
            Previous route · {lanes.find(l => l.id === source.lane)?.provider ?? source.lane ?? 'Unknown'}
            {' · '}Offline GGUF · No provider charge. Earlier usage stays recorded.
          </small>
          {blocked ? <p>{blocked}</p> : (
            <>
              <p>Review the entire transfer. The 6 KiB limit includes instructions. Files, tool logs,
                earlier messages and other workers’ answers stay out.</p>
              <strong>Brief</strong><p>{source.brief}</p>
              <strong>Focus</strong><p>{source.focus || 'Unspecified'}</p>
              <strong>Last visible answer</strong>
              <p style={{whiteSpace:'pre-wrap', overflowWrap:'anywhere'}}>{source.output}</p>
              <small>Approval replaces this worker’s order with offline only. Resume or retry separately.
                The local runtime also requires confirmation.</small>
              <button type="button" disabled={!!last} onClick={async () => {
                wait(true)
                fail('')
                try {
                  await props.onApply?.({ revision, order: ['local-gguf'] }, source.id)
                  record('checkpoint')
                } catch (e) {
                  fail(problem(e))
                } finally {
                  wait(false)
                }
              }}>
                {last === 'checkpoint' ? 'Offline continuation approved' : 'Approve offline continuation'}
              </button>
            </>
          )}
        </details>
      )}
      {part !== 'order' && (
        <label>
          Team preset
          <select
            value={team ?? ''}
            disabled={
              !policy.enabled || (worker ? !props.onApply : !(props.onTeam || props.onSelect))
            }
            onChange={(e) => choose(e.target.value || undefined)}
          >
            <option value="">Inherit · {defaultName ?? 'No default team'}</option>
            {invalid && (
              <option disabled value={team}>
                Team unavailable
              </option>
            )}
            {teams.map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
          </select>
        </label>
      )}
      {part !== 'team' && order !== undefined && (
        <>
          <div className="pr-row">
            <strong>Custom order</strong>
            {writable && (
              <button type="button" className="pr-last" onClick={() => change(undefined)}>
                Use inherited order
              </button>
            )}
          </div>
          <small>Custom orders take priority over team choices.</small>
          {writable && <Chain {...{ lanes, preset, policy, order, change }} />}
        </>
      )}
      <small>
        Saved policy v{revision} · {policy.enabled ? 'Routing enabled' : 'Routing disabled'}.
        Permissions and spending limits stay local. Preview checks eligibility without starting
        work.
      </small>
      <small>
        {props.portable
          ? policy.enabled
            ? 'The selected order applies. Check the model and effort for each worker before approving.'
            : 'Your current CLI settings apply. Enable fallback in Providers to select a team or order.'
          : policy.enabled
            ? 'The provider order takes priority over Astra. Only the configured native option uses your Astra settings.'
            : 'Astra settings apply. Enable fallback in Providers to select a team or order.'}
        {part === 'composer' &&
          (props.role === 'researcher' && (props.previewCount ?? 0) > 1
            ? ' Preview all workers to include each researcher and lead.'
            : props.role === 'planner'
            ? ' Draft preview covers the planner. Editor assignments and reviewer routes are pending until the plan is ready.'
            : ' Preview covers the ' +
              props.role +
              ' role. Each assignment uses its own role and permissions.')}
      </small>
      {outdated && (
        <small className="pr-warn">
          This selection references another policy revision. Preview the current order before
          applying it.
        </small>
      )}
      {invalid ? (
        <small role="alert" className="pr-warn">
          Replace the missing team to continue.
        </small>
      ) : (
        <PreviewOrder
          key={JSON.stringify([
            choice,
            props.role,
            props.project,
            props.worker,
            props.slot,
            props.previewCount,
            props.textResearch,
            props.revision,
            props.disabled,
            props.privateContext,
            props.job,
            props.capabilities,
            props.nativeWorker,
            props.nativeDraft,
          ])}
          {...{ props, snapshot, team, order, reload }}
          bindRevision={policy.enabled && !worker && outdated ? props.onRevision : undefined}
          customize={part !== 'team' && writable && order === undefined ? change : undefined}
        />
      )}
      {error && (
        <small role="alert" className="pr-warn">
          {error}
        </small>
      )}
      {worker && changed && last !== choice && (
        <small>Edits stay here until you apply them. Closing this panel discards them.</small>
      )}
      {worker && (
        <button
          type="button"
          className="primary"
          disabled={!policy.enabled || !props.onApply || !changed || last === choice || invalid}
          onClick={apply}
        >
          {saving ? 'Applying…' : 'Apply to worker'}
        </button>
      )}
    </fieldset>
  )
}

function SelectorData({ part, props }: { part: Part; props: ProviderSelectorProps }) {
  const [snapshot, set] = useState<Snapshot>()
  const [error, fail] = useState('')
  const [attempt, retry] = useState(0)
  useEffect(() => {
    let alive = true
    read(props.project)
      .then((data) => {
        if (alive) set(data)
      })
      .catch((e) => {
        if (alive) fail(problem(e))
      })
    return () => {
      alive = false
    }
  }, [attempt, props.project])
  if (error)
    return (
      <div className="pr-row">
        <small role="alert">{error}</small>
        <button
          type="button"
          onClick={() => {
            fail('')
            retry(attempt + 1)
          }}
        >
          Retry loading presets
        </button>
      </div>
    )
  if (!snapshot) return <small role="status">Loading provider settings…</small>
  const key =
    part === 'worker'
      ? JSON.stringify([
          props.project,
          props.role,
          props.worker,
          props.job,
          props.nativeWorker?.revision,
          props.retainedEdit,
          props.offlineSource?.id,
          props.team,
          props.order,
          props.revision,
        ])
      : part
  return <Selection key={key} {...{ part, props, snapshot }} reload={() => retry((n) => n + 1)} />
}
function ExpandSelector({
  part,
  props,
}: {
  part: 'composer' | 'worker'
  props: ProviderSelectorProps
}) {
  const [open, toggle] = useState(false)
  const id = useId()
  const label = props.label ?? (part === 'worker' ? 'Worker routing' : 'Team and fallback')
  return (
    <div className="pr-inline">
      <button
        type="button"
        aria-expanded={open}
        disabled={props.disabled}
        aria-controls={id}
        onClick={() => toggle(!open)}
      >
        <ChevronRight />
        {label}
        {props.order ? ' · Custom' : props.team ? ' · Team' : ''}
      </button>
      <div hidden={!open} id={id}>
        {open && <SelectorData key={props.project} {...{ part, props }} />}
      </div>
    </div>
  )
}
export function TeamPresetSelector(props: ProviderSelectorProps) {
  return <SelectorData part="team" props={props} />
}
export function FallbackOrderSelector(props: ProviderSelectorProps) {
  return <SelectorData part="order" props={props} />
}
export function ComposerProviders(props: ProviderSelectorProps) {
  return <ExpandSelector part="composer" props={props} />
}
export function WorkerProviderSelector(props: ProviderSelectorProps) {
  return <ExpandSelector part="worker" props={props} />
}

function Editor({
  snapshot,
  project,
  refresh,
}: {
  snapshot: Snapshot
  project?: string
  refresh: () => void
}) {
  const [saved, commit] = useState(snapshot)
  const [policy, set] = useState(snapshot.policy)
  const [amounts, amount] = useState(() => fields(snapshot.policy))
  const [index, pick] = useState(-1)
  const [creating, create] = useState(false)
  const [view, open] = useState<View>('Routing')
  const [busy, wait] = useState(false)
  const [error, fail] = useState('')
  const [message, report] = useState('')
  const [allowance, record] = useState<Allowance>()
  const [checking, check] = useState(false)
  const [checkError, rejected] = useState(false)
  const { lanes, preset, recent } = saved
  const rule = policy.overrides[index]
  const order = rule?.order ?? policy.order
  const caps = limits.map(([key]) => micros(amounts[key]))
  const invalid = caps.includes(null)
  const teamError = nameError(policy.teams ?? [])
  const zero = caps.includes(0)
  const changed =
    JSON.stringify(policy) !== JSON.stringify(saved.policy) ||
    limits.some(([key], i) => caps[i] !== saved.policy[key])
  function update(changes: Partial<Policy>) {
    set({ ...policy, ...changes })
    report('')
  }
  function change(next: string[]) {
    if (rule)
      update({
        overrides: policy.overrides.map((r, i) => (index === i ? { ...r, order: next } : r)),
      })
    else update({ order: next })
  }
  const mounted = useRef(true)
  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])
  const [progress, step] = useState('')
  function updateAccounts(accounts:LocalAccount[]) {
        commit((old) => ({
        ...old,
        lanes: old.lanes.map((lane) => {
          const a = accounts.find((item) => item.lane === lane.id)
          if (!a) return lane
          return {
            ...lane,
            ...(lane.supportsDirect ? {available:false, localReservationMicros:undefined, reason:'Refresh provider settings to recheck this model.'} : {}),
            directSetup: a.configured
              ? { status: 'saved', model: a.model, private: a.allowPrivate }
              : { status: 'missing' },
          }
        }),
        }))
        if (lanes.some(l => l.supportsDirect))
          void read(project).then((fresh) => commit((old) =>
            old.revision === fresh.revision ? { ...old, lanes: fresh.lanes } : old
          )).catch(() => report('Refresh provider settings to recheck local reservations.'))
        }
  async function refreshOne(id:'google-neon'|'chatgpt-astra') {
    if(id==='chatgpt-astra') return checkAllowance()
    check(true)
    try {
      publishReading(project,id,googleReading(await checkGoogle()))
    } finally { check(false) }
  }
  async function checkAllowance(all = false) {
    if (checking || busy || changed || creating) return
    check(true)
    rejected(false)
    record(undefined)
    try {
      step(all ? 'Checking ChatGPT…' : '')
      try {
        const result = await invoke<Allowance>('provider_check')
        if (!mounted.current) return
        publishReading(project, 'chatgpt-astra', chatReading(result))
        record(result)
      } catch {
        rejected(true)
        publishReading(project, 'chatgpt-astra', { at: Date.now(), connection: 'Check failed' })
      }
      if (all && mounted.current) {
        step('Checking Antigravity…')
        const google = await checkGoogle()
        if (!mounted.current) return
        publishReading(project, 'google-neon', googleReading(google))
        if (google.status !== 'cancelled') {
          step('Checking saved API accounts…')
          try {
            const accounts = metadata(await invoke<Metadata>('direct_api', { request: { op: 'local' } }))
            for (const account of accounts) {
              if (!mounted.current) return
              if (!account.configured || account.storage === 'Unavailable') {
                publishReading(project, account.lane)
                continue
              }
              step('Checking ' + services[account.lane].name + ' API…')
              await accountReading(project, account).catch(() => undefined)
            }
          } catch {
            step('Could not read API settings. Check Direct API accounts below.')
          }
        } else step('Checks stopped after cancellation.')
      }
      if (!mounted.current) return
      const fresh = await read(project)
      commit(fresh)
      set(fresh.policy)
      amount(fields(fresh.policy))
      pick(-1)
      report('')
    } catch {
      rejected(true)
    } finally {
      step((value) => (value.endsWith('…') ? '' : value))
      check(false)
    }
  }
  async function save() {
    if (!changed || invalid || busy || teamError) return
    const [jobMicros, dayMicros, monthMicros] = caps as number[]
    const next = { ...policy, jobMicros, dayMicros, monthMicros }
    if (next.teams) next.teams = next.teams.map((t) => ({ ...t, name: t.name.trim() }))
    if (!next.defaultTeam) delete next.defaultTeam
    wait(true)
    fail('')
    report('')
    try {
      const data = await invoke<Snapshot>('providers', {
        request: {
          op: 'save',
          expected: saved.revision,
          policy: next,
          ...(project ? { project } : {}),
        },
      })
      commit(data)
      set(data.policy)
      amount(fields(data.policy))
      if (!data.policy.overrides[index]) pick(-1)
      report('Provider settings saved.')
    } catch (e) {
      fail(problem(e))
    } finally {
      wait(false)
    }
  }
  return (
    <fieldset disabled={busy || checking} className="pr-editor">
      <ProviderOverview project={project} refreshOne={refreshOne} resetAccount={id=>{if(id==='chatgpt-astra'){record(undefined);rejected(false)}}}
        apiPanel={panel=><InlineAccount key={panel.id+(panel.action??'manage')} project={project} panel={panel} updated={updateAccounts}/>} lanes={lanes} disabled={busy || checking || changed || creating} refreshAll={()=>checkAllowance(true)} />
      {(changed || creating) && <small>Save or discard pending changes to use the account controls.</small>}
      {progress && <small role="status">{progress}</small>}
      <details className="po-advanced">
        <summary>Advanced settings</summary>
        <div className="po-options">
      <div className="pr-row">
        <label className="pr-toggle">
          <input
            type="checkbox"
            checked={policy.enabled}
            onChange={() => update({ enabled: !policy.enabled })}
          />
          <strong>Enable provider fallback</strong>
        </label>
        <button
          type="button"
          className="pr-last"
          onClick={refresh}
          disabled={changed}
          title={
            changed
              ? 'Discard or save changes before refreshing'
              : 'Reload provider settings and history'
          }
        >
          <RefreshCw />
          Refresh
        </button>
      </div>
      <small>If a provider is unavailable, try the next one you allow.</small>
      <details className="po-advanced">
        <summary>Account details and diagnostics</summary>
      <section className="pr-box">
        <button type="button" onClick={()=>void checkAllowance()} disabled={changed || creating || checking}>
          {checking ? 'Checking allowance…' : 'Check ChatGPT allowance'}
        </button>
        <small>
          {changed || creating
            ? 'Finish or discard pending changes before checking.'
            : 'Check ChatGPT access and usage without sending a message.'}
        </small>
        {allowance && (
          <div className="pr-result" role="status">
            <strong>{allowance.status}</strong>
            <small>Checked {when(allowance.checkedAt)}</small>
            {allowance.windows.map((w, i) => (
              <small key={i}>
                Window {i + 1} · {w.used}% used{w.reset ? ' · Resets ' + when(w.reset) : ''}
              </small>
            ))}
          </div>
        )}
        {checkError && (
          <small role="alert" className="pr-warn">
            {allowance
              ? 'Allowance checked. Refresh provider settings to see updated availability.'
              : 'ChatGPT allowance could not be verified. Check the native sign-in and try again.'}
          </small>
        )}
      </section>
      <GoogleStatus project={project} />
      <DirectAccounts project={project} updated={updateAccounts} />
      </details>
      <ProviderLocalModel
        project={project}
        refresh={async () => {
          const fresh = await read(project)
          commit((old) => (old.revision === fresh.revision ? { ...old, lanes: fresh.lanes } : old))
        }}
      />
      <div className="pr-nav" role="group" aria-label="Provider settings views">
        {(['Routing', 'Teams', 'Permissions', 'History'] as View[]).map((v) => (
          <button type="button" key={v} aria-pressed={view === v} onClick={() => open(v)}>
            {v}
          </button>
        ))}
      </div>
      {view === 'Routing' ? (
        <>
          <div className="pr-row">
            <label className="pr-fill">
              Routing scope
              <select
                value={index}
                onChange={(e) => {
                  pick(Number(e.target.value))
                  create(false)
                }}
              >
                <option value={-1}>Default · All projects and roles</option>
                {policy.overrides.map((r, i) => (
                  <option key={i} value={i}>
                    {ruleName(r, project)}
                  </option>
                ))}
              </select>
            </label>
            <button
              type="button"
              disabled={creating || policy.overrides.length >= 256}
              onClick={() => create(true)}
            >
              <Plus />
              Add override
            </button>
          </div>
          {policy.overrides.length >= 256 && (
            <small>Remove an override before adding another.</small>
          )}
          {creating ? (
            <NewRule
              project={project}
              policy={policy}
              roles={[
                ...new Set([
                  'assistant',
                  'planner',
                  'implementer',
                  'researcher',
                  'lead',
                  'teamLead',
                  'critic',
                  'advisor',
                  'reviewer',
                  ...recent.map((r) => r.role).filter(Boolean),
                ]),
              ]}
              cancel={() => create(false)}
              create={(r) => {
                pick(policy.overrides.length)
                update({ overrides: [...policy.overrides, r] })
                create(false)
              }}
            />
          ) : (
            <>
              <small>
                Project and role together take priority, then project, then role, then default.
              </small>
              {rule && (
                <div className="pr-row">
                  <strong>{ruleName(rule, project)}</strong>
                  <button
                    type="button"
                    className="pr-last"
                    onClick={() => {
                      update({ overrides: policy.overrides.filter((_, i) => i !== index) })
                      pick(-1)
                    }}
                  >
                    <Trash2 />
                    Remove override
                  </button>
                </div>
              )}
              <Chain key={index} {...{ lanes, preset, policy, order, change }} />
            </>
          )}
          <section className="pr-box">
            <strong>When usage runs out</strong>
            <small>Automatic wake-up applies to queued Windows workers. Portable sessions require a new confirmation. Locally capped paid requests always need your confirmation.</small>
            <label className="pr-toggle">
              <input
                type="checkbox"
                checked={policy.resumeAllowance ?? true}
                onChange={(e) => update({ resumeAllowance: e.target.checked })}
              />
              Resume after a verified subscription reset
            </label>
            <label className="pr-toggle">
              <input
                type="checkbox"
                checked={policy.resumeCredits ?? false}
                onChange={(e) => update({ resumeCredits: e.target.checked })}
              />
              Resume after a verified credit refill
            </label>
            <label className="pr-toggle">
              <input
                type="checkbox"
                checked={policy.creditsAfterLimit ?? false}
                onChange={(e) => update({ creditsAfterLimit: e.target.checked })}
              />
              Use remaining credits after subscription exhaustion
            </label>
            <small>
              Credit options require a configured route, permission and a provider that enforces
              prepaid limits. Neither option authorizes overage. Unknown balances stay on hold.
            </small>
            {lanes.some(l => l.supportsDirect) && (
              <small>
                OpenAI and DeepSeek direct requests currently require separate paid approval.
                A displayed balance cannot enforce prepaid-only billing or trigger these credit options.
              </small>
            )}
            <label className="pr-toggle">
              <input
                type="checkbox"
                checked={policy.preferPrimary}
                onChange={() => update({ preferPrimary: !policy.preferPrimary })}
              />
              Return to higher priority after a confirmed reset
            </label>
            <small>
              {policy.preferPrimary
                ? 'New requests try higher priority again after a verified reset.'
                : 'A successful fallback remains preferred until settings change.'}
            </small>
          </section>
          <section className="pr-box">
            <strong>Spend limits · USD</strong>
            <div className="pr-grid pr-money">
              {limits.map(([key, label], i) => (
                <label key={key}>
                  {label}
                  <input
                    inputMode="decimal"
                    aria-invalid={caps[i] === null}
                    value={amounts[key]}
                    onChange={(e) => {
                      amount({ ...amounts, [key]: e.target.value })
                      report('')
                    }}
                  />
                </label>
              ))}
            </div>
            <small>Applies across all rules. Calendar days and months use UTC.</small>
            {invalid ? (
              <span role="alert" className="pr-warn">
                Enter a nonnegative USD amount with up to six decimal places, at most
                $9,007,199,254.740991.
              </span>
            ) : zero ? (
              <small className="pr-ready">
                A zero limit blocks paid reservations. Only verified zero-cost requests qualify.
              </small>
            ) : (
              <small className="pr-warn">
                Each reservation must fit all three limits. These local limits cannot cap the provider’s invoice.
              </small>
            )}
            <ProviderBudget
              key={saved.revision}
              revision={saved.revision}
              recent={recent}
              usd={usd}
              route={(id) => routeLabel(lanes, id)}
            />
          </section>
          <button type="button" className="pr-row pr-grants" onClick={() => open('Permissions')}>
            <ShieldCheck />
            Private access · {policy.allowPrivate.length} &nbsp; Overages ·{' '}
            {policy.allowOverage.length}
          </button>
        </>
      ) : view === 'Teams' ? (
        <TeamEditor snapshot={saved} policy={policy} update={update} />
      ) : view === 'Permissions' ? (
        <Permissions {...{ lanes, policy, update, project }} codePermission={saved.codePermission} />
      ) : (
        <History recent={recent} lanes={lanes} />
      )}
      <footer>
        {teamError && (
          <p role="alert" className="pr-warn">
            {teamError} Check Teams before saving.
          </p>
        )}
        {error && (
          <p role="alert" className="pr-warn">
            {error} Your edits are still here. To use the latest settings, discard edits and
            refresh.
          </p>
        )}
        {invalid && view !== 'Routing' && (
          <button type="button" className="pr-warn" onClick={() => open('Routing')}>
            Review invalid spend limits
          </button>
        )}
        {creating && view !== 'Routing' && (
          <button type="button" onClick={() => open('Routing')}>
            Finish or cancel the new override
          </button>
        )}
        {changed && policy.enabled && !invalid && !zero && (
          <small className="pr-warn">
            Proposed paid routing · Up to ${usd(caps[0]!)} per task, ${usd(caps[1]!)} daily, $
            {usd(caps[2]!)} monthly.
          </small>
        )}
        <div className="pr-row">
          <small role="status">
            {busy
              ? 'Saving…'
              : message || (changed ? 'Unsaved changes' : 'Saved · Revision ' + saved.revision)}
          </small>
          <div className="pr-row pr-last">
            {changed && (
              <button
                type="button"
                onClick={() => {
                  pick(-1)
                  create(false)
                  set(saved.policy)
                  amount(fields(saved.policy))
                  fail('')
                  report('')
                }}
              >
                Discard edits
              </button>
            )}
            <button
              type="button"
              className="primary"
              disabled={!changed || invalid || busy || creating || !!teamError}
              onClick={save}
            >
              <Check />
              Save settings
            </button>
          </div>
        </div>
      </footer>
      </div>
      </details>
    </fieldset>
  )
}

type ProviderSettingsProps = { project?: string }
export function Providers({ project }: ProviderSettingsProps) {
  return <ProviderSettings key={project} project={project} />
}

function ProviderSettings({ project }: ProviderSettingsProps) {
  const [snapshot, load] = useState<Snapshot>()
  const [error, fail] = useState('')
  const [revision, reload] = useState(0)
  useEffect(() => {
    let current = true
    read(project)
      .then((data) => {
        if (current) load(data)
      })
      .catch((e) => {
        if (current) fail(problem(e))
      })
    return () => {
      current = false
    }
  }, [revision, project])
  function refresh() {
    load(undefined)
    fail('')
    reload((n) => n + 1)
  }
  if (error)
    return (
      <div className="pr-row">
        <p role="alert">{error}</p>
        <button type="button" onClick={refresh}>
          Retry loading settings
        </button>
      </div>
    )
  if (!snapshot) return <p role="status">Loading provider settings…</p>
  return <Editor {...{ snapshot, project, refresh }} />
}
