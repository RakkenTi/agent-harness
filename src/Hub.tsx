import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Laptop, Monitor, RefreshCw, ShieldCheck } from 'lucide-react'
import type { Context } from './App'
import { HubDraft, type DraftStore, type Proposal, type Saved } from './HubDraft'
import {
  AttachClaim,
  blockHubLink,
  checkHubAccount,
  remainingLease,
  syncHubLink,
  useHubLink,
  type HubScope,
  type HubLease,
  type Start,
} from './HubLink'
import { HubTransfer, type Transfer } from './HubTransfer'
import { DecisionAlerts, localHold, rankDevices, SlotAdvice, type Placement } from './HubPlacement'
import { HubPreview } from './HubPreview'
import './hub.css'

const tunnelOrigin = 'http://127.0.0.1:18765'
type Supervised = HubLease & { stopping: boolean }
type Local = {
  placementProtocol?: number
  supervised?: Supervised[]
  paired: boolean
  id: string
  origin: string
  name: string
  kind: string
  capabilities: string[]
  expires: number
}
export type Device = {
  role?: string
  writeProtocol?: number
  id: string
  name: string
  kind: string
  online: boolean
  capacity?: number
  reserved?: number
  available?: number
  status: string
  capabilities: string[]
}
type Job = {
  localRecovery?: boolean
  access?: string
  transferOpen?: number
  project?: string
  resources?: string[]
  needsRecovery?: number
  id: string
  owner: string
  target: string
  title: string
  detail: string
  required: string[]
  status: string
  progress: number
  reported?: number
  blockedReason?: string
  summary: string
  meter: number
  tokens: number
  fence: number
  remainingMs?: number
}
type Offer = {
  recipientLabel?: string
  id: string
  kind: string
  work: string
  text: string
  outcome: string
  reply?: string
  status: string
  created: number
}
export type Snapshot = {
  previewProtocol?: number
  placement?: Placement
  writeProtocol?: number
  transferProtocol?: number
  bundleProtocol?: number
  transfers?: Transfer[]
  handoff?: DraftStore
  schema?: number
  supervised?: Supervised[]
  devices: Device[]
  work: Job[]
  requests: Offer[]
  events: { id: number; message: string; created: number }[]
  self: Device
}
type Cmd = Record<string, unknown>
type Act = (command: Cmd, message: string) => Promise<boolean>
const labels = (s: string) => [
  ...new Set(
    s
      .split(',')
      .map((x) => x.trim())
      .filter(Boolean),
  ),
]
const when = (n: number) => new Date(n).toLocaleString()
const call = <T,>(request: Cmd) => invoke<T>('hub', { request })
const problem = (e: unknown) => (e instanceof Error ? e.message : String(e))

function Pair({ save }: { save: Act }) {
  const [tunnel, useTunnel] = useState(false)
  const [origin, host] = useState('')
  const [kind, choose] = useState('desktop')
  const [name, label] = useState('')
  const [code, enter] = useState('')
  const [caps, set] = useState('')
  return (
    <form
      autoComplete="off"
      className="hub-card"
      onSubmit={(e) => {
        e.preventDefault()
        const request = {
          op: 'pair',
          origin: tunnel ? tunnelOrigin : origin.trim(),
          tunnel,
          name: name.trim(),
          kind,
          code: code.trim(),
          capabilities: labels(caps),
        }
        enter('')
        void save(request, 'Device paired. Sync when ready.')
      }}
    >
      <h3>Pair this computer</h3>
      <p>
        Use a single-use worker code from the private Hub. Only the device name, type and
        capabilities are shared when pairing.
      </p>
      <label>
        Connection
        <select
          value={tunnel ? 'tunnel' : 'https'}
          onChange={(e) => useTunnel(e.target.value === 'tunnel')}
        >
          <option value="https">Private HTTPS</option>
          <option value="tunnel">Existing SSH tunnel on this computer</option>
        </select>
      </label>
      {tunnel ? (
        <>
          <code>{tunnelOrigin}</code>
          <small>
            Verify that your trusted SSH client owns this forward. The app never opens a tunnel.
          </small>
        </>
      ) : (
        <label>
          Hub origin
          <input
            required
            type="url"
            placeholder="HTTPS origin without a path"
            value={origin}
            onChange={(e) => host(e.target.value)}
          />
        </label>
      )}
      <div className="hub-grid">
        <label>
          Computer type
          <select value={kind} onChange={(e) => choose(e.target.value)}>
            <option value="desktop">Desktop</option>
            <option value="laptop">Laptop</option>
          </select>
        </label>
        <label>
          Device name
          <input required maxLength={70} value={name} onChange={(e) => label(e.target.value)} />
        </label>
      </div>
      <label>
        Capabilities
        <input
          value={caps}
          placeholder="Comma-separated labels"
          onChange={(e) => set(e.target.value)}
        />
      </label>
      <label>
        Worker pairing code
        <input
          type="password"
          required
          autoComplete="off"
          value={code}
          onChange={(e) => enter(e.target.value)}
        />
      </label>
      <button className="primary">Pair computer</button>
    </form>
  )
}

function reservation(job: Job) {
  return job.project ? { reservation: { project: job.project, resources: job.resources } } : {}
}
function Reservation({ job }: { job: Job }) {
  if (!job.project) return null
  return (
    <div className="hub-reservation">
      <small>
        {job.access === 'write' && <strong>Exclusive project edit · </strong>}Reserved scope · <bdi>{job.project}</bdi> ·{' '}
        {job.resources?.length ? job.resources.join(', ') : 'Whole project'}
      </small>
      {job.needsRecovery === 1 && (
        <p className="warning">
          Recovery required. Check the previous device and its saved work before releasing this
          reservation on the Hub.
        </p>
      )}
    </div>
  )
}
function overlap(left: string[], right: string[]) {
  return !left.length || !right.length || left.some((a) =>
    right.some((b) => a === b || a.startsWith(b + '/') || b.startsWith(a + '/')),
  )
}
function Propose({ data, act, keep }: { data: Snapshot; act: Act; keep: (proposal: Cmd) => void }) {
  const scoped = data.schema === 3
  const [edit, setEdit] = useState(false)
  const editor = data.writeProtocol === 1 && data.self.writeProtocol === 1
  const devices = data.devices
  const [alias, setAlias] = useState('')
  const [names, setNames] = useState('')
  const project = alias.trim().toLowerCase()
  const resources = labels(names.toLowerCase()).sort()
  const segment = /^[a-z0-9][a-z0-9_-]{0,47}$/
  const invalid =
    scoped &&
    ((project !== '' && !segment.test(project)) ||
      (!project && names.trim() !== '') ||
      resources.length > 32 ||
      resources.some(
        (v) =>
          v.length > 128 || v.split('/').length > 8 || !v.split('/').every((s) => segment.test(s)),
      ) ||
      (names.trim() !== '' && !resources.length))
  const [title, name] = useState('')
  const [detail, describe] = useState('')
  const [target, pick] = useState('')
  const [required, needs] = useState('')
  const [pending, remember] = useState<{ draft: string; id: string }>()
  const capabilities = labels(edit ? required + ',edit' : required)
  const selected = devices.find((d) => d.id === target)
  const missing = (d: Device) => capabilities.filter((v) => !d.capabilities.includes(v))
  const incompatible = !!target && (!selected || missing(selected).length > 0)
  const invalidLabels = capabilities.length > 32 || capabilities.some((v) => Array.from(v).length > 48)
  const ranked = rankDevices(data, capabilities, edit)
  const ready = ranked.filter((d) => !target || target === d.id)
  const suggested = ranked[0]
  const held = scoped && project && data.work.find((w) =>
    w.project === project && (w.needsRecovery === 1 || ['queued', 'working', 'paused'].includes(w.status))
      && overlap(resources, w.resources ?? []),
  )
  const invalidEdit = edit && (!editor || !project || !!names.trim() || !selected ||
    selected.id === data.self.id || selected.writeProtocol !== 1 || selected.role !== 'worker')
  const proposal = {
    op: 'request',
    ...(edit ? { access: 'write' } : {}),
    ...(scoped && project ? { reservation: { project, resources } } : {}),
    title: title.trim(),
    detail: detail.trim(),
    target,
    required: capabilities,
  }
  const draft = JSON.stringify(proposal)
  const repeat = pending?.draft === draft
  const scopeLost = !scoped && (!!project || !!names.trim())
  const blocked = invalidEdit || invalid || incompatible || invalidLabels || !title.trim() || scopeLost
  return (
    <details>
      <summary>Propose new work</summary>
      <form
        onSubmit={(e) => {
          e.preventDefault()
          if (blocked) return
          const requestId = repeat && pending ? pending.id : crypto.randomUUID()
          const payload = { ...proposal, requestId }
          void act(
            data.handoff
              ? { op: 'handoff', proof: data.handoff.proof, action: { kind: 'send', proposal: payload } }
              : payload,
            'Proposal recorded. Local consent and a separate claim are required to start work.',
          ).then((ok) => {
            if (ok) {
              name('')
              describe('')
              pick('')
              needs('')
              setEdit(false)
              setAlias('')
              setNames('')
              remember(undefined)
            } else remember({ draft, id: requestId })
          })
        }}
      >
        {(editor || edit) && (
          <label>
            <input type="checkbox" checked={edit} onChange={(e) => setEdit(e.target.checked)} />
            Request a supervised edit
          </label>
        )}
        {invalidEdit && <small>Choose another editing computer and a whole project alias.
          Leave resource aliases empty. The receiving computer chooses local files and approves execution.</small>}
        <label>
          Offer to
          <select value={target} onChange={(e) => pick(e.target.value)}>
            <option value="">Any eligible computer</option>
            {target && !selected && <option value={target}>Previous computer unavailable</option>}
            {devices.map((d) => (
              <option key={d.id} value={d.id}>
                {d.name} · {d.kind} {d.id.slice(0, 6)} · {d.online ? d.status : 'offline'}
              </option>
            ))}
          </select>
        </label>
        <label>
          Work title
          <input required maxLength={160} value={title} onChange={(e) => name(e.target.value)} />
        </label>
        <label>
          Brief
          <textarea maxLength={4000} value={detail} onChange={(e) => describe(e.target.value)} />
        </label>
        <label>
          Required capabilities
          <input
            placeholder="Comma-separated labels"
            value={required}
            onChange={(e) => needs(e.target.value)}
          />
        </label>
        {invalidLabels && <p role="alert">Use up to 32 capabilities of 48 characters each.</p>}
        {incompatible ? (
          <p role="alert">
            {selected ? 'Missing capabilities · ' + missing(selected).join(', ') : 'Choose another computer.'}
          </p>
        ) : (
          <small>
            {ready.length
              ? 'Ready at last sync · ' + ready.map((d) => d.name + ' ' + d.id.slice(0, 6)).join(', ')
              : 'No matching slot confirmed at last sync. The proposal can wait for a computer.'}
          </small>
        )}
        {suggested && suggested.id !== target && !invalidLabels && !held && (
          <div className="hub-event">
            <small>
              Suggested by matching labels, reserved slots and availability at the last check.
              Check the recipient before sending. An open offer shares the brief with all eligible workers.
            </small>
            <button type="button" onClick={() => pick(suggested.id)}>
              Choose {suggested.name} · {suggested.id.slice(0,6)} · {suggested.available} free
            </button>
          </div>
        )}
        {scopeLost && <p role="alert">Reservation support changed. Sync with a compatible Hub to resume this draft.</p>}
        {scoped && (
          <>
            <label>
              {edit ? 'Project alias (required)' : 'Project alias (optional)'}
              <input
                value={alias}
                maxLength={48}
                onChange={(e) => setAlias(e.target.value)}
                placeholder="example-project"
              />
            </label>
            <label>
              Resource aliases
              <input
                value={names}
                maxLength={4160}
                onChange={(e) => setNames(e.target.value)}
                placeholder="art/icon, docs"
              />
            </label>
            <small>
              Use the same aliases on every device. A project without resources reserves the whole
              project. Aliases never grant file access. Keep local paths private.
            </small>
            {invalid && (
              <p role="alert">
                Use a project alias and up to 32 comma-separated resource names. Use letters,
                digits, hyphens and underscores. Separate nested names with /.
              </p>
            )}
            {!invalid && held && (
              <p className="warning">
                {held.needsRecovery === 1
                  ? 'A reservation overlaps. Ask the operator to check the previous worker and saved output before releasing it.'
                  : 'A reservation overlaps. Acceptance must wait for the current worker to release it.'}
              </p>
            )}
          </>
        )}
        <small>
          Share only a short description. Keep secrets and file contents local. This sends a
          proposal for human review.
        </small>
        {pending && (
          <p className="warning" role="status">
            Delivery is unconfirmed. Check with the recipient before retrying.{' '}
            {repeat ? 'Retrying unchanged uses the same request ID.' : 'Sending edits creates a separate proposal.'}
          </p>
        )}
        {data.handoff && (
          <>
            <small>
              Windows protects one proposal in this profile until confirmed, deleted, disconnected
              or expired. Retention is up to seven days, limited by pairing expiry. Sending saves
              a recovery copy first. Unsent edits require an explicit save.
            </small>
            <button type="button" disabled={blocked}
              onClick={() => keep({ ...proposal, requestId: repeat && pending ? pending.id : crypto.randomUUID() })}>
              Save proposal locally
            </button>
          </>
        )}
        <button className="primary" disabled={blocked}>
          {repeat ? 'Retry same proposal' : 'Send proposal'}
        </button>
      </form>
    </details>
  )
}

function Report({
  job,
  act,
  start,
  device,
  scope,
}: {
  job: Job
  act: Act
  start: Start
  device: string
  scope?: HubScope
}) {
  const [, tick] = useState(0)
  const [status, set] = useState(job.status)
  const [summary, write] = useState('')
  const [progress, update] = useState(job.progress)
  const [tokens, meter] = useState(job.meter)
  useEffect(() => {
    const id = window.setInterval(() => tick((n) => n + 1), 1000)
    return () => window.clearInterval(id)
  }, [])
  const seconds = Math.ceil(remainingLease(start, job.remainingMs) / 1000)
  if (!seconds)
    return <p className="warning">Local lease unavailable. Stop work and sync before continuing.</p>
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        if (!remainingLease(start, job.remainingMs)) {
          tick((n) => n + 1)
          return
        }
        void act(
          { op: 'progress', work: job.id, fence: job.fence, status, progress, tokens, summary },
          'Report received by the Hub.',
        ).then((ok) => {
          if (ok) write('')
        })
      }}
    >
      <strong>
        Lease {job.fence} · {seconds}s left locally
      </strong>
      {scope && <AttachClaim {...{ device, scope, job, start }} />}
      <small>
        Until supervision starts, report manually every 30 seconds. Stop if your connection or lease
        is lost. Only Working and Paused renew the lease.
      </small>
      <label>
        Actual status
        <select value={status} onChange={(e) => set(e.target.value)}>
          {(job.access === 'write' ? ['working', 'paused', 'failed', 'stopped'] :
            ['working', 'paused', 'review', 'complete', 'failed', 'stopped']).map((v) => (
            <option key={v} value={v}>
              {v}
            </option>
          ))}
        </select>
      </label>
      <div className="hub-grid">
        <label>
          Progress (%)
          <input
            type="number"
            min={0}
            max={100}
            required
            value={progress}
            onChange={(e) => update(+e.target.value)}
          />
        </label>
        <label>
          Tokens this claim
          <input
            type="number"
            min={job.meter}
            step={1}
            max={Number.MAX_SAFE_INTEGER}
            required
            value={tokens}
            onChange={(e) => meter(+e.target.value)}
          />
        </label>
      </div>
      <label>
        Progress summary
        <textarea maxLength={1200} value={summary} onChange={(e) => write(e.target.value)} />
      </label>
      <button className="primary">
        {['working', 'paused'].includes(status)
          ? 'Report and renew'
          : 'Send final report and release'}
      </button>
    </form>
  )
}

function Inbox({
  data,
  act,
  start,
  scope,
  supervised,
}: {
  data: Snapshot
  act: Act
  start: Start
  scope?: HubScope
  supervised: Supervised[]
}) {
  const [replies, setReplies] = useState<Record<string, string>>({})
  const local = data.self.id
  const unavailable = (job: Job) => job.access === 'write' &&
    (!scope?.editing || data.writeProtocol !== 1 || data.self.writeProtocol !== 1 ||
      !data.self.capabilities.includes('edit') || job.target !== local || !job.project || job.resources?.length !== 0)
  const recovery = data.work.filter((w) => w.needsRecovery === 1)
  const transfersAvailable = data.transferProtocol === 1 && data.self.writeProtocol === 1 && scope?.editing
  const pending = data.requests.filter((r) => r.status === 'pending')
  const active = data.work.filter(
    (w) =>
      w.owner === local &&
      !supervised.some((s) => s.work === w.id) &&
      ['working', 'paused', 'queued'].includes(w.status),
  )
  return (
    <>
      {recovery.map((job) => (
        <article key={job.id} className="hub-card" tabIndex={-1}
          data-hub-attention={'recovery:' + job.id + ':' + job.fence}>
          <strong>{job.localRecovery ? 'Check work on this computer' : 'Reservation on hold'} · <bdi>{job.title}</bdi></strong>
          <Reservation job={job} />
          {job.localRecovery && <small>Stop any remaining local processes for this assignment.
            Inspect saved files and receipts. Tell the operator what was preserved before they release the hold.</small>}
          <small>Work {job.id} · Revision {job.fence}. Only a Hub operator can release this hold.</small>
        </article>
      ))}
      {!transfersAvailable && data.transfers?.some(t => t.target === local && t.status === 'offered') &&
        <p tabIndex={-1} data-hub-attention="files">Files are waiting. Open a trusted Git project
          and check this computer’s editing settings to review them.</p>}
      <div className="hub-line">
        <h3>Local consent · {pending.length}</h3>
      </div>
      <small>
        Read each proposal before deciding. Accepting records consent only. It never starts, pauses
        or stops a run.
      </small>
      {pending.map((r) => {
        const job = data.work.find((w) => w.id === r.work)
        if (!job) return null
        const reply = replies[r.id]?.trim()
        const answer = (decision: 'accept' | 'reject', message: string) =>
          act(
            {
              op: 'respond',
              request: r.id,
              decision,
              ...(decision === 'accept' && r.kind === 'new' ? reservation(job) : {}),
              ...(decision === 'accept' && r.kind === 'new' && job.access === 'write'
                ? { access: 'write', fence: job.fence } : {}),
              ...(reply ? { reply } : {}),
            },
            message,
          )
        return (
          <article key={r.id} className="hub-card" tabIndex={-1} data-hub-attention={'decision:' + r.id}>
            <small>
              {r.kind} {r.outcome} · {when(r.created)}
            </small>
            <strong>{job.title}</strong>
            <Reservation job={job} />
            {r.kind === 'new' && unavailable(job) &&
              <small>Choose a trusted Git project and sync with editing enabled on this computer.</small>}
            {job.detail && <p>{job.detail}</p>}
            {!!job.required.length && <small>Requires {job.required.join(', ')}</small>}
            {r.text && <p>{r.text}</p>}
            {job.fence > 0 && job.reported !== 0 && (
              <small>
                Prior progress · {job.progress}% · {job.tokens.toLocaleString()} reported tokens.
                Check existing outputs before repeating work.
              </small>
            )}
            {job.summary && <p>{job.summary}</p>}
            {r.kind === 'new' && localHold(data.placement, job.required) &&
              <small>Local scheduler at last check · {localHold(data.placement, job.required)}. Work may wait after acceptance.</small>}
            {job.blockedReason && r.kind === 'new' && (
              <p className="warning">{job.blockedReason}</p>
            )}
            {r.kind === 'preview' ? (
              <HubPreview key={JSON.stringify([local,r.id,r.outcome,r.recipientLabel,job.fence,scope?.project,scope?.chat])}
                scope={data.previewProtocol===1 && data.self.capabilities.includes('phone-preview-v1') ? scope : undefined}
                device={local} request={r.id} recipient={r.recipientLabel} mode={r.outcome}
                decline={()=>void answer('reject','Preview declined.')}
                refresh={()=>act({op:'observe'},'Shared the reviewed phone preview.')} />
            ) : <>
            {data.self.capacity != null && (
              <label>
                Reply to operator (optional)
                <textarea
                  maxLength={600}
                  value={replies[r.id] ?? ''}
                  onChange={(e) => setReplies({ ...replies, [r.id]: e.target.value })}
                />
                <small>
                  Shared with the Hub when you accept or decline. Keep private details out.
                </small>
              </label>
            )}
            <div className="hub-line">
              <button onClick={() => answer('reject', 'Declined on this computer.')}>
                Decline
              </button>
              <button
                className="primary"
                disabled={r.kind === 'new' && (unavailable(job) || !!job.blockedReason || job.needsRecovery === 1)}
                onClick={() => answer('accept', 'Consent recorded. No local run was changed.')}
              >
                Accept {r.kind === 'new' ? (job.access === 'write' ? 'edit proposal' : 'proposal') : r.kind}
              </button>
            </div>
            </>}
          </article>
        )
      })}
      {!!active.length && <h3>Assigned here · {active.length}</h3>}
      {active.map((w) => (
        <article className="hub-card" key={w.id + ':' + w.fence}>
          <strong>{w.title}</strong>
          <Reservation job={w} />
          <small>
            {w.status} ·{' '}
            {w.reported === 0
              ? 'No usage reported'
              : w.tokens.toLocaleString() + ' reported tokens'}
          </small>
          {w.status === 'queued' ? (
            <>
              <p>{w.detail}</p>
              {localHold(data.placement, w.required) &&
                <small>Local scheduler at last check · {localHold(data.placement, w.required)}. Refresh before claiming.</small>}
              {w.blockedReason && <p className="warning">{w.blockedReason}</p>}
              <small>
                Claiming reserves the work. Report progress manually or stop before the lease
                expires.
              </small>
              <button
                className="primary"
                disabled={unavailable(w) || !!w.blockedReason || w.needsRecovery === 1}
                onClick={() =>
                  act(
                    {
                      op: 'claim',
                      work: w.id,
                      ...(w.access === 'write' ? { access: 'write' } : {}),
                      ...(w.project ? { ...reservation(w), fence: w.fence } : {}),
                    },
                    'Lease claimed. No model was started.',
                  )
                }
              >
                {w.access === 'write' ? 'Claim exclusive edit' : 'Claim work'}
              </button>
            </>
          ) : w.remainingMs ? (
            <Report job={w} act={act} start={start} scope={scope} device={local} />
          ) : (
            <p className="warning">
              No active local lease. Stop work. A sync cannot restore an earlier grant.
            </p>
          )}
        </article>
      ))}
      {transfersAvailable && scope && (
        <HubTransfer batches={data.bundleProtocol === 1 && data.self.capabilities.includes('asset-batch-v1')}
          key={local + scope.project} project={scope.project} device={local}
          jobs={data.work} devices={data.devices} transfers={data.transfers ?? []}
          refresh={() => act({ op: 'observe' }, 'Updated from the Hub.')} />
      )}
      <details>
        <summary>Computers · {data.devices.length}</summary>
        {data.devices.map((d) => (
          <div key={d.id} className="hub-event">
            <strong>
              {d.name}
              {local === d.id ? ' · This device' : ''}
            </strong>
            <small>
              {d.online ? d.status : 'Offline'} ·{' '}
              {d.capabilities.join(', ') || 'No capabilities listed'}
              {d.capacity != null &&
                d.available != null &&
                d.reserved != null &&
                ' · ' +
                  d.available +
                  ' of ' +
                  d.capacity +
                  ' slots available · ' +
                  d.reserved +
                  ' reserved'}
            </small>
          </div>
        ))}
      </details>
      <details>
        <summary>Work and feedback · {data.work.length}</summary>
        {data.work.map((w) => (
          <div key={w.id} className="hub-event">
            <strong>{w.title}</strong>
            <Reservation job={w} />
            <small>
              {w.status} ·{' '}
              {w.reported === 0
                ? 'No progress reported'
                : w.progress + '% · ' + w.tokens.toLocaleString() + ' reported tokens'}
            </small>
            <p>{w.summary}</p>
            {data.requests
              .filter((r) => r.work === w.id)
              .map((r) => (
                <p key={r.id}>
                  {r.kind} {r.outcome} · {r.status} {r.text}
                  {r.reply && <span> · Reply · {r.reply}</span>}
                </p>
              ))}
          </div>
        ))}
      </details>
      <details>
        <summary>Recent activity</summary>
        {data.events.map((e) => (
          <div className="hub-event" key={e.id}>
            <small>{when(e.created)}</small>
            {e.message}
          </div>
        ))}
      </details>
    </>
  )
}

export function Hub({ ctx, scope }: { ctx?: Context; scope?: HubScope } = {}) {
  const chat = ctx?.state.chats.find((c) => c.id === ctx.scope.chat)
  const target = ctx
    ? ctx.scope.project === ctx.project.id &&
      !ctx.scope.branch.startsWith('side-') &&
      !chat?.archived &&
      !chat?.side &&
      !chat?.background &&
      (!chat || (chat.project === ctx.project.id && chat.branch === ctx.scope.branch))
      ? { ...ctx.scope, editing: ctx.project.trusted && !!ctx.project.git && !ctx.project.personal }
      : undefined
    : scope
  return (
    <HubPanel
      key={JSON.stringify([target?.project, target?.chat, ctx?.project.permission])}
      scope={target}
    />
  )
}

// This control is keyed by work and fence, outside the network fieldset.
// An older sync reply cannot re-enable an acknowledged stop for this attempt.
function LocalStop({ work, fence, stopping }: Supervised) {
  const [pending, wait] = useState(false)
  const [requested, setRequested] = useState(false)
  const [error, fail] = useState('')
  async function cancel() {
    wait(true)
    fail('')
    try {
      await call({ op: 'cancel', work, fence })
      setRequested(true)
    } catch (e) {
      fail(problem(e))
    } finally {
      wait(false)
    }
  }
  if (stopping || requested)
    return <small role="status">Cancellation requested. Sync to check progress.</small>
  return (
    <>
      <button type="button" onClick={cancel} disabled={pending}>
        Cancel local request
      </button>
      {error && (
        <small role="alert" className="warning">
          {error}
        </small>
      )}
    </>
  )
}

function HubPanel({ scope }: { scope?: HubScope }) {
  const [account, save] = useState<Local>()
  const [data, publish] = useState<Snapshot>()
  const [start, setStart] = useState<Start>({ at: 0, clock: 0 })
  const supervised = data?.supervised ?? account?.supervised ?? []
  const binding = useHubLink(scope?.project ?? '', scope?.chat ?? '')
  const [busy, wait] = useState(true)
  const [error, fail] = useState('')
  const [info, report] = useState('')
  const [status, choose] = useState('')
  const [tags, editTags] = useState<string>()
  const [previewOffers,offerPreviews]=useState<boolean>()
  const [reconnect, allowReconnect] = useState(false)
  const [retry, setRetry] = useState(0)
  const placement = account?.placementProtocol === 1
  const selectedStatus = status || data?.self.status || 'idle'
  const manualCaps = tags == null
    ? (data?.self.capabilities ?? account?.capabilities ?? [])
      .filter((v) => !['edit','asset-batch-v1','phone-preview-v1'].includes(v))
    : labels(tags)
  const [slots, setSlots] = useState<number>()
  const [editOffers, offerEdits] = useState<boolean>()
  const [batchOffers, offerBatches] = useState<boolean>()
  const [watching, watch] = useState(false)
  const [refreshing, showRefresh] = useState(false)
  const panel = useRef<HTMLDivElement>(null)
  const requestActive = useRef(false)
  const [expired, expire] = useState(false)
  const advertisesEdits = data?.writeProtocol === 1 && (editOffers ?? data.self.capabilities.includes('edit'))
  const advertisesBatches = advertisesEdits && data?.bundleProtocol === 1 &&
    (batchOffers ?? data.self.capabilities.includes('asset-batch-v1'))
  const advertisesPreview = data?.previewProtocol === 1 && (previewOffers ?? data.self.capabilities.includes('phone-preview-v1'))
  const invalidCaps = !!(placement && data && !expired && (
    manualCaps.some((v) => Array.from(v).length > 48 || ['edit', 'asset-batch-v1','phone-preview-v1'].includes(v)) ||
    manualCaps.length + Number(advertisesEdits) + Number(advertisesBatches) + Number(advertisesPreview) > 32
  ))
  const [receipt, setReceipt] = useState<Pick<Offer, 'work' | 'status'>>()
  useEffect(() => {
    let live = true
    void call<Local>({ op: 'local' })
      .then((a) => {
        if (live) {
          save(a)
          checkHubAccount(a.paired ? a.id : '', a.supervised ?? [])
        }
      })
      .catch((e) => {
        if (live) {
          fail(problem(e))
          blockHubLink('Local pairing unavailable')
        }
      })
      .finally(() => {
        if (live) wait(false)
      })
    return () => {
      live = false
    }
  }, [])
  const sync = async (manual = false) => {
    if (!account?.paired) return
    const started = { at: Date.now(), clock: performance.now() }
    const change = manual && slots != null && data?.self.capacity != null ? { capacity: slots } : {}
    const editor = (manual ? editOffers : undefined) ?? data?.self.capabilities?.includes('edit')
    const batches = editor && data?.bundleProtocol === 1 &&
      ((manual ? batchOffers : undefined) ?? data.self.capabilities.includes('asset-batch-v1'))
    const publishSettings = manual && (!placement || (!!data && !expired))
    const message = {
      status: selectedStatus,
      capabilities: data?.writeProtocol === 1
        ? [...manualCaps, ...(editor ? ['edit'] : []), ...(batches ? ['asset-batch-v1'] : []), ...(advertisesPreview ? ['phone-preview-v1'] : [])]
        : placement ? manualCaps : account.capabilities,
      ...(data?.writeProtocol === 1 ? { writeProtocol: 1 } : {}),
      ...change,
    }
    const result = await call<Snapshot>(placement
      ? { op: 'inspect', device: account.id, ...(publishSettings ? { update: message } : {}) }
      : { op: 'sync', ...message })
    if (result.self.id !== account.id) throw Error('Device changed. Reopen the Hub.')
    syncHubLink(account.id, result.work, result.supervised ?? account.supervised ?? [], started)
    publish(result)
    if (publishSettings) {
      setSlots(undefined)
      offerEdits(undefined)
      offerBatches(undefined)
      editTags(undefined)
      offerPreviews(undefined)
      if (placement) choose('')
    }
    setRetry(0)
    setStart(started)
    expire(false)
  }
  const act: Act = async (command, message) => {
    if (busy || requestActive.current) return false
    requestActive.current = true
    wait(true)
    fail('')
    report('')
    let accepted = false
    try {
      if (['pair', 'forget', 'logout', 'local'].includes(String(command.op))) {
        watch(false)
        const result = await call<Local>(command)
        checkHubAccount(result.paired ? result.id : '', result.supervised ?? [])
        save(result)
        offerEdits(undefined)
        offerBatches(undefined)
        publish(undefined)
        setReceipt(undefined)
        expire(false)
        choose('')
        editTags(undefined)
        offerPreviews(undefined)
        setRetry(0)
        allowReconnect(false)
        setSlots(undefined)
      } else {
        if (command.op !== 'sync' && command.op !== 'observe') {
          const result = await call<Partial<Offer>>(command)
          if ((command.op === 'request' || command.op === 'handoff') && result?.work && result.status)
            setReceipt({ work: result.work, status: result.status })
          accepted = true
        }
        await sync(command.op === 'sync')
      }
      report(message)
      return true
    } catch (e) {
      watch(false)
      expire(true)
      blockHubLink('Hub connection or claim lost')
      fail((accepted ? 'The Hub received your action. Refresh failed. ' : '') + problem(e))
      return accepted
    } finally {
      requestActive.current = false
      wait(false)
    }
  }
  // A refresh reads the authenticated device snapshot. It must never publish
  // unsaved capability choices, rotate draft proofs or replay an action.
  useEffect(() => {
    if (!watching || !account?.paired || !data || busy || (expired && !retry)) return
    let current = true
    const timer = window.setInterval(async () => {
      const selected = document.activeElement
      if (!current || requestActive.current || document.hidden ||
          (selected && panel.current?.contains(selected) &&
           selected.matches('textarea,select,input:not([type=checkbox]),[contenteditable=true]')) ||
          (!retry && panel.current?.querySelector('fieldset[disabled]'))) return
      requestActive.current = true
      showRefresh(true)
      const started = { at: Date.now(), clock: performance.now() }
      try {
        const next = await call<Snapshot>({ op: retry ? 'inspect' : 'refresh', device: account.id })
        if (!current) return
        if (next.self.id !== account.id) throw Error('Device changed. Reopen the Hub.')
        syncHubLink(account.id, next.work, next.supervised ?? [], started)
        publish((old) => retry ? next : ({ ...next, handoff: old?.handoff }))
        setStart(started)
        if (retry) {
          expire(false)
          setRetry(0)
          fail('')
          report('Reconnected. Check the current assignment. No work or settings were replayed.')
        }
      } catch (e) {
        if (!current) return
        expire(true)
        blockHubLink('Hub connection or claim lost')
        const transient = /^Hub (connection failed|deadline exceeded)\./.test(problem(e))
        if (placement && reconnect && transient && retry < 3) {
          setRetry(retry+1)
          fail('Connection lost. Checking again in ' + 30 * 2**retry + ' seconds while visible.')
        } else {
          setRetry(0)
          watch(false)
          fail('Live refresh stopped. ' + problem(e))
        }
      } finally {
        showRefresh(false)
        requestActive.current = false
      }
    }, 15000 * 2**retry)
    return () => {
      current = false
      window.clearInterval(timer)
    }
  }, [watching, account, !!data, busy, expired, retry, reconnect])
  const store = data?.handoff
  const saved = store?.saved
  const localProposal = async (action: Cmd): Promise<Proposal | undefined> => {
    if (!store || expired || busy || requestActive.current) return
    wait(true)
    fail('')
    report('')
    try {
      const result = await call<Proposal | Saved | { deleted: boolean }>({
        op: 'handoff', proof: store.proof, action,
      })
      if ('requestId' in result) return result
      const next = 'deleted' in result ? undefined : result
      publish((previous) => previous?.handoff?.proof === store.proof
        ? { ...previous, handoff: { ...store, saved: next } } : previous)
      report(next ? 'Proposal saved on this computer.' : 'Local proposal deleted.')
    } catch (e) {
      fail(problem(e))
    } finally {
      wait(false)
    }
  }
  return (
    <div ref={panel} className="hub-client">
      <div className="hub-line">
        <ShieldCheck />
        <strong>Harness Hub</strong>
        {busy && <small role="status">Checking…</small>}
        {refreshing && <small role="status">Refreshing live activity…</small>}
      </div>
      {error && (
        <p role="alert" className="warning">
          {error}
        </p>
      )}
      {info && <p role="status">{info}</p>}
      {(binding.link || binding.blocked) && (
        <div className="hub-line">
          <small>
            {binding.blocked
              ? 'Attachment blocked. Review the lease before sending.'
              : 'One assignment is attached to this chat. No request has been sent by attaching it.'}
          </small>
          <button type="button" onClick={binding.clear} disabled={busy}>
            Detach in Hub
          </button>
        </div>
      )}
      {supervised.map((s) => {
        const job = data?.work.find((w) => w.id === s.work && w.fence === s.fence)
        return (
          <section className="hub-card" key={s.work + ':' + s.fence}>
            <strong>
              Local supervision · <bdi>{job?.title || s.work}</bdi>
            </strong>
            <small>
              Lease {s.fence} · The supervisor reports status and available usage only.
              Sharing excerpts or files requires a separate local review.
            </small>
            <LocalStop {...s} />
          </section>
        )
      })}
      <fieldset className="hub-client" disabled={busy || refreshing}>
        {account && !account.paired && <Pair save={act} />}
        {!account && !busy && (
          <button onClick={() => act({ op: 'local' }, 'Checked local pairing.')}>
            Check protected storage
          </button>
        )}
        {account?.paired && (
          <>
            <section className="hub-card">
              <div className="hub-line">
                {account.kind === 'laptop' ? <Laptop /> : <Monitor />}
                <strong>{account.name}</strong>
              </div>
              <code>{account.origin}</code>
              <small>
                Pairing expires {when(account.expires)} ·{' '}
                {(data?.self.capabilities ?? account.capabilities).join(', ') || 'No capabilities listed'}
              </small>
              {placement && data && !expired && (
                <>
                  <label>
                    Shared capability labels
                    <input value={tags ?? manualCaps.join(', ')} maxLength={1600}
                      onChange={(e)=>editTags(e.target.value)} aria-invalid={invalidCaps}
                      placeholder="Comma-separated labels" />
                  </label>
                  <small>List only work this computer can do. These labels are visible on paired devices.
                    Set editing and batch support separately.</small>
                  {invalidCaps && <small role="alert">Use up to 32 labels of 48 characters each.
                    Use the dedicated controls for edit, asset-batch-v1 and phone-preview-v1.</small>}
                  {data.previewProtocol === 1 && <label>
                    <input type="checkbox" checked={advertisesPreview}
                      onChange={e=>offerPreviews(e.target.checked)} />
                    Allow phone preview requests
                    <small>Each excerpt needs a separate local review. No messages are shared by enabling this.</small>
                  </label>}
                  {data.placement && <SlotAdvice placement={data.placement}
                    limit={slots ?? data.self.capacity ?? 1} reserved={data.self.reserved ?? 0} status={selectedStatus}
                    reduce={setSlots} busy={() => choose('busy')} />}
                </>
              )}
              {data?.writeProtocol === 1 && (!placement || !expired) && (
                <label>
                  <input type="checkbox"
                    checked={editOffers ?? data.self.capabilities.includes('edit')}
                    onChange={(e) => offerEdits(e.target.checked)} />
                  Accept edit offers on this computer
                  <small>Use Sync now to advertise editing support. Every edit still needs local approval.
                    {data.self.writeProtocol !== 1 && ' Sync again to enable edit proposals.'}</small>
                </label>
              )}
              {data?.bundleProtocol === 1 && (!placement || !expired) && (editOffers ?? data.self.capabilities.includes('edit')) && (
                <label>
                  <input type="checkbox" checked={batchOffers ?? data.self.capabilities.includes('asset-batch-v1')}
                    onChange={(e) => offerBatches(e.target.checked)} />
                  Allow reviewed file batches
                  <small>Sync both computers. Sending files and applying them each need separate confirmation.</small>
                </label>
              )}
              <div className="hub-line">
                {data?.self.capacity != null && (!placement || !expired) && (
                  <label>
                    Reservation limit
                    <select
                      value={slots ?? data.self.capacity}
                      onChange={(e) => setSlots(Number(e.target.value))}
                    >
                      {[1, 2, 3, 4, 5, 6, 7, 8].map((n) => (
                        <option key={n} value={n}>
                          {n}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                <select
                  value={selectedStatus}
                  hidden={placement && (!data || expired)}
                  disabled={placement && (!data || expired)}
                  aria-label="Report device status"
                  onChange={(e) => choose(e.target.value)}
                >
                  {['idle', 'busy', 'paused', 'offline'].map((v) => (
                    <option key={v} value={v}>
                      {v}
                    </option>
                  ))}
                </select>
                <button
                  className="primary"
                  disabled={invalidCaps}
                  onClick={() => act({ op: 'sync' }, 'Updated from the Hub.')}
                >
                  <RefreshCw />
                  Sync now
                </button>
              </div>
              <small>
                {data?.self.capacity != null && !expired &&
                  'Sync now also updates the limit for concurrent Hub reservations. This does not change local worker limits or start work. '}
                {placement && (!data || expired)
                  ? 'Sync now reads the current device settings without changing them.'
                  : 'Manual sync shares your selected device status and capabilities.'}{' '}
                {start.at > 0 && 'Last connection ' + when(start.at)}
              </small>
              {data && (!expired || !!retry) && (
                <label>
                  <input type="checkbox" checked={watching}
                    onChange={(event) => {
                      watch(event.target.checked)
                      if (!event.target.checked) {
                        setRetry(0)
                        allowReconnect(false)
                        if (retry) fail('Reconnection cancelled. Sync to check again.')
                      }
                    }} />
                  Live refresh while this panel is open
                  <small>Check for changes every 15 seconds while visible. Keeps this device online.
                    Use Sync now to send new settings. Refresh never starts work.</small>
                </label>
              )}
              {placement && watching && !expired && (
                <label>
                  <input type="checkbox" checked={reconnect}
                    onChange={(event) => allowReconnect(event.target.checked)} />
                  Retry interrupted live refresh
                  <small>Up to three read-only checks while visible. No proposal, claim or execution is retried.</small>
                </label>
              )}
            </section>
            {placement && data && !expired && <DecisionAlerts key={account.id} data={data} />}
            {expired && (
              <p role="alert" className="warning">
                Stop any claimed work. A failed request invalidates local grants. Check the
                connection and sync before proceeding.
              </p>
            )}
            {data && !expired && <Inbox {...{ data, act, start, scope, supervised }} />}
            {receipt && (
              <small>
                Last proposal receipt · {receipt.status} · <bdi>{receipt.work}</bdi>. A remote
                assignment may only be visible to its recipient and Hub operators.
              </small>
            )}
            {data && saved && store ? (
              !expired && <HubDraft key={store.proof + saved.id} saved={saved} devices={data.devices}
                scoped={data.schema === 3}
                writes={data.writeProtocol === 1 && data.self.writeProtocol === 1}
                open={() => localProposal({ kind: 'open', id: saved.id })}
                remove={() => void localProposal({ kind: 'delete', id: saved.id })}
                submit={() => void act({ op: 'handoff', proof: store.proof,
                  action: { kind: 'retry', id: saved.id } }, 'Hub confirmed the proposal.')} />
            ) : data && (
              <fieldset className={expired ? undefined : 'hub-client'} hidden={expired} disabled={expired}>
                <Propose key={account.id} data={data} act={act}
                  keep={(proposal) => void localProposal({ kind: 'save', proposal })} />
              </fieldset>
            )}
          </>
        )}
        {(!account || account.paired) && !busy && !supervised.length && (
          <details>
            <summary>Disconnect device</summary>
            <p>
              Stop work first. Signing out revokes the device remotely and clears local credentials.
                Forgetting removes the local pairing. Both options delete any saved proposal on
                this computer. Revoke a forgotten device separately in the Hub.
            </p>
            <div className="hub-line">
              {account && (
                <button onClick={() => act({ op: 'logout' }, 'Device signed out.')}>
                  Sign out and revoke
                </button>
              )}
              <button onClick={() => act({ op: 'forget' }, 'Local pairing removed.')}>
                Forget local pairing
              </button>
            </div>
          </details>
        )}
      </fieldset>
    </div>
  )
}
