import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ChevronRight, PackagePlus, RotateCw, ShieldCheck } from 'lucide-react'
import { bytes, preview, type Item } from './libraryModel'
import { ToolReport, toolTable, type ToolTable } from './addons/ToolReport'
import { InlinePreview } from './addons/InlinePreview'
import { ReviewApp } from './addons/ReviewApp'
import { ToolInputs, type ToolArguments, type ToolScope } from './addons/ToolInputs'
import {
  ProjectOverview,
  StopOperation,
  type OperationId,
  type Reliability,
} from './addons/Lifecycle'
import type { ReviewPayload } from './addons/reviewBridge'
import { UpdatePanel, type UpdateReview } from './addons/UpdateReview'
import {
  Definition,
  kindName,
  type ContributionDefinition,
  type Proposal,
} from './addons/Contribution'
import './addons.css'

type Props = { project: string; permission?: number; globalSafe?: boolean }
type Recipient = { task: string; chat: string; branch: string; write: boolean }
type Worker = { number: number; role: string; stamp: string }
type DraftTarget = {
  draftStamp: string | number
  insert: (body: string) => void
  worker?: Recipient
}
type Entry = Pick<Item, 'id' | 'title' | 'body' | 'variables'> & {
  kind: Item['kind'] | 'role' | 'recipe' | 'workflow'
  contribution?: ContributionDefinition
  choices?: Record<string, string[]>
  defaults?: Record<string, string>
}
type DeclaredTool = {
  description?: string | null
  fieldCount?: number
  id: string
  name: string
  reviewApp?: boolean
  panelTitle?: string | null
  usage?: { used: number; limit: number | null; remaining: number }
}
type Addon = Reliability & {
  id: string
  name: string
  version: string
  digest: string
  signer: string
  description: string
  skill: string
  entries?: Entry[]
  tools: DeclaredTool[]
  unassigned?: number
  enabled: boolean
  revoked?: boolean
  grants: string[]
  limit: number
  used: number
  previous?: string
}
type Check = { verified: true; protocol: string; count: number; elapsedMs: number; digest: string }
type Health = {
  id: string
  digest: string
  current: 'verified' | 'invalid' | 'incompatible'
  rollback: 'none' | 'missing' | Health['current']
  api: number
  platform: string
}
type DraftHeader = Pick<Entry, 'kind' | 'title' | 'id'>
type Contribution = Omit<Addon, 'description' | 'skill' | 'entries'> & { entries?: DraftHeader[] }
type Result = {
  safeMode?: boolean
  active?: OperationId
  items: Addon[]
  message?: string
  text?: string
  table?: ToolTable
  inline?: unknown
  reviewApp?: { digest: string; tool: string; panel?: ReviewPayload['panel'] }
  check?: Check
  health?: Health
  review?: UpdateReview
}
type Action =
  | { op: 'enable' | 'disable' | 'rollback' | 'remove' | 'check' | 'health' | 'reset' | 'recover' }
  | { op: 'compare' }
  | { op: 'update' | 'discard'; ticket: string }
  | { op: 'limit'; limit: number }
  | { op: 'toolLimit'; tool: string; limit: number }
  | { op: 'clearToolLimit'; tool: string }
  | { op: 'defaults'; entry: string; values: Record<string, string> }
  | { op: 'grant' | 'revoke'; tool: string }
  | { op: 'toolDefaults'; tool: string; values: Record<string, string> }
  | ({ op: 'call'; tool: string; reviewApp?: true } & (
      { text: string } | { arguments: ToolArguments }
    ))
type Operation = Action | { op: 'list' | 'install' | 'pause' | 'resume' }
const credential =
  /(?:\b(?:authorization|password|api[_ -]?key|access[_ -]?token|secret)\s*[:=]\s*\S|\bbearer\s+\S|-----BEGIN [A-Z ]*PRIVATE KEY-----|\bsk-[a-zA-Z0-9_-]{10,})/i
const unsafe = /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f\u202a-\u202e\u2066-\u2069]/
const display = (s: string) =>
  s
    .split('\n')
    .map((line) =>
      credential.test(line)
        ? '[redacted]'
        : line.replace(
            /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f\u202a-\u202e\u2066-\u2069]/g,
            '�',
          ),
    )
    .join('\n')
const feedback = (e: unknown) =>
  typeof e === 'string'
    ? display(e.slice(0, 360))
    : 'The extension request did not complete. Refresh the list before retrying.'

export function Addons({ project, permission, globalSafe }: Props) {
  return project ? (
    <Manager
      key={JSON.stringify([project, permission, globalSafe])}
      project={project}
      permission={permission}
      globalSafe={globalSafe}
    />
  ) : null
}

function Manager({ project, permission, globalSafe = false }: Props) {
  const id = useId()
  const [open, toggle] = useState(false)
  const [rows, load] = useState<Addon[]>([])
  const [selected, choose] = useState('')
  const [pending, wait] = useState('')
  const [paused, suspend] = useState(false)
  const [active, activity] = useState<OperationId>()
  const [error, fail] = useState('')
  const [notice, report] = useState('')
  const [review, compare] = useState<UpdateReview>()
  const [checks, remember] = useState<Health[]>([])
  const locked = useRef(false)
  const current = rows.find((r) => r.id === selected) ?? rows[0]

  // Every action is explicit. Only the native host picks files, checks signatures,
  // grants permissions and starts the isolated process.
  async function run(action: Operation, item?: Addon) {
    if (locked.current) return
    locked.current = true
    wait(action.op)
    fail('')
    report('')
    compare(undefined)
    if (action.op === 'health') remember((prior) => prior.filter((h) => h.id !== item?.id))
    try {
      const operation =
        item && (action.op === 'call' || action.op === 'check') ? crypto.randomUUID() : undefined
      if (operation && item) activity({ id: item.id, operation })
      const result = await invoke<Result>('addons', {
        request: {
          project,
          ...(permission != null ? { permission } : {}),
          ...(item ? { id: item.id, digest: item.digest } : {}),
          ...(operation ? { operation } : {}),
          ...action,
        },
      })
      load(result.items)
      remember((prior) => {
        const latest =
          action.op === 'health' && result.health?.id === item?.id ? result.health : undefined
        return (latest ? [...prior, latest] : prior).filter((h) =>
          result.items.some((entry) => entry.id === h.id && entry.digest === h.digest),
        )
      })
      suspend(!!result.safeMode)
      activity(result.active)
      if (result.review && (action.op === 'install' || action.op === 'compare')) {
        const next = result.review
        const installed = result.items.find(
          (row) =>
            row.id === next.id &&
            row.digest === next.digest &&
            row.signer === next.pinned &&
            row.version === next.from,
        )
        if (!installed || (item && installed.id !== item.id)) {
          fail('This extension changed. Check the local package again.')
          return
        }
        choose(installed.id)
        compare(next)
      } else if (action.op === 'install') {
        const installed = result.items.find(
          (row) => !rows.some((old) => old.id === row.id && old.digest === row.digest),
        )
        if (installed) choose(installed.id)
      }
      report(result.message ? display(result.message) : '')
      return result
    } catch (e) {
      if (action.op === 'call' || action.op === 'check') {
        activity(undefined)
        // A failed approved invocation still spends one call. Read back the
        // new revision without replaying the tool or sending its input again.
        try {
          const updated = await invoke<Result>('addons', {
            request: { project, ...(permission != null ? { permission } : {}), op: 'list' },
          })
          load(updated.items)
          suspend(!!updated.safeMode)
          activity(updated.active)
        } catch {
          load([])
          fail(feedback(e) + ' Refresh the list to check remaining calls.')
          return
        }
      }
      fail(feedback(e))
    } finally {
      locked.current = false
      wait('')
    }
  }
  function reveal() {
    if (locked.current) return
    toggle(!open)
    if (!open) {
      load([])
      choose('')
      remember([])
      activity(undefined)
      void run({ op: 'list' })
    }
  }
  return (
    <section className="ah-addons">
      <button
        type="button"
        className="ah-toggle"
        aria-expanded={open}
        aria-controls={id}
        onClick={reveal}
        disabled={!!pending}
      >
        <ChevronRight />
        Offline MCP extensions
      </button>
      <div id={id} hidden={!open}>
        {open && (
          <>
            <small>
              Signed local .ahplugin packages can include tools, skills and prompts. Verify the
              signer with the publisher before installing. Updates start disabled and clear tool
              grants. Permissions apply to this project.
            </small>
            {active && (
              <StopOperation
                key={active.operation}
                scope={{ project, permission }}
                active={active}
              />
            )}
            <fieldset disabled={!!pending}>
              {!review && (rows.length > 0 || paused || globalSafe) && (
                <ProjectOverview
                  rows={rows}
                  checks={checks}
                  paused={paused}
                  globalSafe={globalSafe}
                  pause={() => void run({ op: paused ? 'resume' : 'pause' })}
                  select={choose}
                />
              )}
              {!review && (
                <div className="ah-actions">
                  <button
                    type="button"
                    disabled={paused || globalSafe}
                    onClick={() => run({ op: 'install' })}
                  >
                    <PackagePlus />
                    Install or update
                  </button>
                  <button type="button" onClick={() => run({ op: 'list' })}>
                    <RotateCw />
                    Refresh list
                  </button>
                </div>
              )}
              {!review && rows.length > 1 && (
                <label>
                  Extension
                  <select
                    value={current?.id}
                    onChange={(e) => {
                      choose(e.target.value)
                      compare(undefined)
                      fail('')
                      report('')
                    }}
                  >
                    {rows.map((row) => (
                      <option key={row.id} value={row.id}>
                        {row.name} · {row.id} · {row.version}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              {review &&
                current &&
                review.id === current.id &&
                review.digest === current.digest && (
                  <UpdatePanel
                    review={review}
                    previous={current.previous}
                    apply={(ticket) => run({ op: 'update', ticket }, current)}
                    dismiss={() => {
                      if (review.ticket) void run({ op: 'discard', ticket: review.ticket }, current)
                      else compare(undefined)
                    }}
                  />
                )}
              {current ? (
                <div className="ah-controls" hidden={!!review}>
                  <Controls
                    scope={{ project, permission }}
                    inspection={checks.find((h) => h.id === current.id)}
                    paused={paused}
                    globalSafe={globalSafe}
                    key={JSON.stringify([
                      current.id,
                      current.version,
                      current.signer,
                      current.enabled,
                    ])}
                    item={current}
                    run={(action) => run(action, current)}
                  />
                </div>
              ) : (
                !pending && !error && <p>No extensions installed for this project.</p>
              )}
            </fieldset>
            {pending && (
              <small role="status">
                {pending === 'list'
                  ? 'Reading installed extensions…'
                  : pending === 'call'
                    ? 'Waiting for approval and tool output…'
                    : 'Waiting for the native host…'}
              </small>
            )}
            {notice && <small role="status">{notice}</small>}
            {error && <p role="alert">{error}</p>}
          </>
        )}
      </div>
    </section>
  )
}

type Run = (
  action: Action,
) => Promise<
  Pick<Result, 'check' | 'health' | 'text' | 'table' | 'inline' | 'reviewApp'> | undefined
>
function Controls({
  scope,
  inspection,
  item,
  run,
  paused,
  globalSafe,
}: {
  inspection?: Health
  scope: ToolScope
  item: Addon
  run: Run
  paused: boolean
  globalSafe: boolean
}) {
  const suspended = paused || globalSafe
  const [tool, select] = useState('')
  const [check, record] = useState<Check>()
  const health =
    inspection?.id === item.id && inspection.digest === item.digest ? inspection : undefined
  const invalid = !!health && health.current !== 'verified'
  const canRestore = !!item.previous && (!health || (!invalid && health.rollback === 'verified'))
  const [confirm, ask] = useState<'remove' | 'rollback' | 'reset'>()
  const selected = item.tools.find((t) => t.id === tool) ?? item.tools[0]
  return (
    <>
      <div className="ah-actions">
        <strong>{item.name}</strong>
        <small>
          v{item.version} ·{' '}
          {item.quarantined
            ? 'Quarantined'
            : !item.enabled
              ? 'Disabled'
              : suspended
                ? 'Suspended'
                : 'Enabled'}
        </small>
      </div>
      <p>{display(item.description)}</p>
      {item.runtime && item.runtime.lastFailure > 0 && (
        <div className="ah-box">
          <strong>
            {item.runtime.failures} consecutive failures · {item.runtime.quarantines} quarantines
          </strong>
          <small>Last server failure · {new Date(item.runtime.lastFailure).toLocaleString()}</small>
          {item.quarantined ? (
            <>
              <p>
                Three consecutive server failures disabled this extension and cleared its grants.
                Recovery verifies the package and leaves access off. No call is retried.
              </p>
              <button
                type="button"
                disabled={suspended || invalid}
                onClick={() => run({ op: 'recover' })}
              >
                Verify and clear quarantine
              </button>
            </>
          ) : (
            !!item.runtime.failures && (
              <small>
                Check package health before retrying. Three consecutive server failures disable the
                extension.
              </small>
            )
          )}
        </div>
      )}
      {item.revoked && !item.enabled && (
        <p role="status">
          Project access changed. This extension was disabled and its grants were cleared. Review
          project permissions before enabling it again.
        </p>
      )}
      <details>
        <summary>
          <ShieldCheck />
          Package identity{item.skill && ' and skill'}
        </summary>
        <dl>
          <dt>Extension ID</dt>
          <dd>{item.id}</dd>
          <dt>Signer fingerprint</dt>
          <dd>{item.signer}</dd>
          <dt>Settings revision</dt>
          <dd>{item.digest}</dd>
        </dl>
        {item.skill && (
          <>
            <small>Untrusted skill text</small>
            <pre tabIndex={0}>{display(item.skill)}</pre>
          </>
        )}
      </details>
      <div className="ah-actions">
        <button
          type="button"
          disabled={globalSafe}
          onClick={() => {
            ask(undefined)
            void run({ op: 'health' })
          }}
        >
          Check package health
        </button>
        <small>Local signatures and compatibility only. No server starts.</small>
      </div>
      {health && (
        <div
          className="ah-box"
          role={invalid || !['none', 'verified'].includes(health.rollback) ? 'alert' : 'status'}
        >
          {invalid ? (
            <p>
              {health.current === 'incompatible'
                ? 'This package requires a different platform or extension API.'
                : 'The installed package could not be verified against its recorded identity.'}{' '}
              Keep access disabled. Obtain a compatible signed copy from the original publisher
              before removing and reinstalling.
            </p>
          ) : (
            <strong>
              Installed package verified · API {health.api} · {health.platform}
            </strong>
          )}
          {health.rollback === 'verified' ? (
            <small>Rollback copy verified · {item.previous}</small>
          ) : (
            health.rollback !== 'none' && (
              <small>
                Rollback copy {health.rollback}. Keep a separate verified package before updating.
              </small>
            )
          )}
        </div>
      )}
      {!!item.entries?.length && (
        <details>
          <summary>
            {item.entries.some((entry) => entry.contribution)
              ? 'Extension drafts'
              : 'Skills and prompts'}{' '}
            · {item.entries.length}
          </summary>
          <small>
            {item.tools.length === 0 && 'Text only. '}
            {invalid
              ? 'Verify the installed package before using these drafts.'
              : item.enabled
                ? 'Open Local tools in chat to preview and add text to a draft.'
                : 'Enable this project extension to use its drafts.'}{' '}
            Entries are never shared with workers automatically.
          </small>
          {item.entries.map((entry) => (
            <div key={entry.id} className="ah-entry">
              <strong>
                {kindName(entry.kind)} · {display(entry.title)}
              </strong>
              <pre tabIndex={0}>{display(entry.body)}</pre>
              {entry.contribution && <Definition definition={entry.contribution} />}
              {!!Object.keys(entry.choices ?? {}).length && (
                <DraftDefaults
                  key={JSON.stringify(entry.defaults)}
                  entry={entry}
                  enabled={item.enabled && !invalid && !suspended}
                  run={run}
                />
              )}
            </div>
          ))}
        </details>
      )}
      <div className="ah-actions">
        <button
          type="button"
          disabled={!!item.quarantined || ((invalid || suspended) && !item.enabled)}
          onClick={() => run({ op: item.enabled ? 'disable' : 'enable' })}
        >
          {item.enabled ? 'Disable and clear grants' : 'Enable for this project'}
        </button>
        <button type="button" disabled={suspended} onClick={() => run({ op: 'compare' })}>
          Check local update
        </button>
        {item.previous && (
          <button type="button" disabled={suspended || !canRestore} onClick={() => ask('rollback')}>
            Roll back
          </button>
        )}
        <button type="button" disabled={globalSafe} onClick={() => ask('reset')}>
          Reset access and defaults
        </button>
        <button type="button" onClick={() => ask('remove')}>
          Remove
        </button>
      </div>
      {confirm && (
        <div className="ah-box">
          <p>
            {confirm === 'reset'
              ? 'Disable this project extension and clear its tool grants, saved tool choices and draft defaults? Installed packages, rollback, daily limits and recorded usage will stay in place.'
              : confirm === 'remove'
                ? 'Remove ' + item.name + ', its grants, defaults and rollback copy from this project? Reinstalling today keeps recorded calls and tighter daily limits (UTC).'
                : 'Restore the previous package for ' + item.name + ' and clear its grants?'}{' '}
          </p>
          {confirm === 'rollback' && <small>Previous package · {item.previous}</small>}
          <div className="ah-actions">
            <button type="button" onClick={() => ask(undefined)}>
              Cancel
            </button>
            <button
              type="button"
              className="primary"
              disabled={confirm === 'rollback' && !canRestore}
              onClick={() => {
                ask(undefined)
                void run({ op: confirm })
              }}
            >
              {confirm === 'reset'
                ? 'Confirm reset'
                : confirm === 'remove'
                  ? 'Confirm removal'
                  : 'Confirm rollback'}
            </button>
          </div>
        </div>
      )}
      {selected && !invalid && !suspended && !item.quarantined && (
        <>
          <Limit key={item.limit} item={item} run={run} />
          <div className="ah-actions">
            <strong>Tools · {item.tools.length}</strong>
            <button
              type="button"
              disabled={!item.enabled}
              onClick={async () => {
                record(undefined)
                const result = await run({ op: 'check' })
                if (result?.check?.verified && result.check.digest === item.digest)
                  record(result.check)
              }}
            >
              Check tools
            </button>
          </div>
          <small>
            Check tools starts the isolated server to compare its tools with the signed package.
            Each call needs separate native approval.
          </small>
          {check?.digest === item.digest && (
            <div className="ah-check">
              <ShieldCheck aria-hidden="true" />
              <span>
                Last check · MCP {check.protocol} · {check.count} verified{' '}
                {check.count === 1 ? 'tool' : 'tools'} · {check.elapsedMs} ms
              </span>
              <small>Session closed. Each call starts a fresh server.</small>
            </div>
          )}
          <label>
            Declared tool
            <select value={selected.id} onChange={(e) => select(e.target.value)}>
              {item.tools.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name} · {t.id}
                  {item.grants.includes(t.id) ? ' · Allowed' : ''}
                  {t.usage ? ' · ' + t.usage.used + ' used' : ''}
                </option>
              ))}
            </select>
          </label>
          <ToolAccess key={selected.id} scope={scope} item={item} tool={selected.id} run={run} />
        </>
      )}
    </>
  )
}
function DraftDefaults({ entry, enabled, run }: { entry: Entry; enabled: boolean; run: Run }) {
  const [values, edit] = useState<Record<string, string>>(entry.defaults ?? {})
  const fields = Object.entries(entry.choices ?? {})
  const selected = (saved: Record<string, string> | undefined, name: string) =>
    saved && Object.hasOwn(saved, name) ? saved[name] : ''
  const dirty = fields.some(([name]) => selected(entry.defaults, name) !== selected(values, name))
  return (
    <fieldset className="ah-box" disabled={!enabled}>
      <legend>Project defaults · {display(entry.title)}</legend>
      <small>
        {enabled
          ? 'Pre-fill draft fields in this project. Review or change them in chat. Changing the template clears these choices.'
          : 'Enable this extension to edit draft defaults.'}
      </small>
      {fields.map(([name, choices]) => (
        <label key={name}>
          Default {name}
          <select
            value={selected(values, name)}
            onChange={(event) => {
              const next = { ...values }
              if (event.target.value) next[name] = event.target.value
              else delete next[name]
              edit(next)
            }}
          >
            <option value="">Ask each time</option>
            {choices.map((choice) => (
              <option key={choice} value={choice}>
                {display(choice)}
              </option>
            ))}
          </select>
        </label>
      ))}
      <div className="ah-actions">
        <button
          type="button"
          disabled={!dirty}
          onClick={() => run({ op: 'defaults', entry: entry.id, values })}
        >
          Save defaults
        </button>
        <button type="button" disabled={!Object.keys(values).length} onClick={() => edit({})}>
          Clear selections
        </button>
      </div>
    </fieldset>
  )
}
function Limit({ item, run, tool }: { item: Contribution; run: Run; tool?: DeclaredTool }) {
  const saved = tool ? tool.usage?.limit : item.limit
  const [value, edit] = useState(String(saved ?? ''))
  const valid = /^(?:[1-9][0-9]?|100)$/.test(value)
  const invalid = !valid && !(tool && !value)
  return (
    <>
      <div className="ah-actions">
        <label>
          {tool ? 'Daily tool limit' : 'Daily call limit'}
          <input
            type="number"
            placeholder={tool ? 'Shared' : undefined}
            min={1}
            max={100}
            step={1}
            value={value}
            aria-invalid={invalid}
            onChange={(e) => edit(e.target.value)}
          />
        </label>
        <button
          type="button"
          onClick={() =>
            run(
              tool
                ? { op: 'toolLimit', tool: tool.id, limit: Number(value) }
                : { op: 'limit', limit: Number(value) },
            )
          }
          disabled={!valid || Number(value) === saved}
        >
          {tool ? 'Save tool limit' : 'Save limit'}
        </button>
        {tool && saved != null && (
          <button type="button" onClick={() => run({ op: 'clearToolLimit', tool: tool.id })}>
            Use shared limit only
          </button>
        )}
      </div>
      <small>
        {tool
          ? 'The shared extension limit still applies. Changing a limit keeps existing calls and access unchanged.'
          : item.used + ' of ' + item.limit + ' calls used today (UTC) across this extension'}
        {invalid ? ' · Enter a whole number from 1 to 100.' : ''}
      </small>
    </>
  )
}

export function ChatTools({ project, permission, target }: Props & { target?: DraftTarget }) {
  const [active, activity] = useState<OperationId>()
  const [paused, suspend] = useState(false)
  const [rows, load] = useState<Contribution[]>([])
  const [worker, identify] = useState<Worker>()
  const [filter, query] = useState('')
  const [choice, pick] = useState('')
  const [busy, wait] = useState(true)
  const [problem, fail] = useState('')
  const available = rows
    .filter((r) => r.enabled)
    .flatMap((item) =>
      item.tools
        .filter((t) => item.grants.includes(t.id))
        .map((tool) => ({
          item,
          tool,
          key: JSON.stringify([item.id, item.signer, item.version, tool.id]),
        })),
    )
  const terms = filter.toLowerCase().trim().split(/\s+/)
  const visible = available.filter(({ item, tool }) => {
    const fields = [item.id, item.name, tool.name, tool.id, tool.description]
      .join(' ')
      .toLowerCase()
    return terms.every((term) => fields.includes(term))
  })
  const current = available.find((v) => v.key === choice)
  const drafts = rows
    .filter((item) => item.enabled)
    .flatMap((item) =>
      (item.entries ?? []).map((entry) => ({
        item,
        entry,
        key: JSON.stringify([item.id, item.digest, entry.id]),
      })),
    )
  const [search, find] = useState('')
  const [draft, selectDraft] = useState<{ key: string; entry: Entry }>()
  const words = search.trim().toLowerCase().split(/\s+/)
  const matches = drafts.filter(({ item, entry }) => {
    const fields = [item.id, item.name, entry.title, entry.id, entry.kind, kindName(entry.kind)]
      .join(' ')
      .toLowerCase()
    return words.every((word) => fields.includes(word))
  })
  const chosen = matches.find((d) => d.key === draft?.key)
  const locked = useRef(false)
  async function request(action: Operation, item?: Contribution) {
    if (locked.current || !project) return
    if (
      action.op !== 'list' &&
      !(action.op === 'call' && current && item === current.item && action.tool === current.tool.id)
    )
      return
    locked.current = true
    wait(true)
    fail('')
    try {
      const operation = action.op === 'call' && item ? crypto.randomUUID() : undefined
      if (operation && item) activity({ id: item.id, operation })
      const result = await invoke<{
        safeMode?: boolean
        items: Contribution[]
        worker?: Worker
        text?: string
        table?: ToolTable
        inline?: unknown
        reviewApp?: Result['reviewApp']
      }>('addons', {
        request: {
          project,
          permission,
          composer: true,
          ...(operation ? { operation } : {}),
          ...(action.op === 'list' && target?.worker ? { recipient: target.worker } : {}),
          ...(item ? { id: item.id, digest: item.digest } : {}),
          ...action,
        },
      })
      if (action.op === 'list') {
        if (target?.worker && !result.worker?.stamp)
          throw 'Recheck the selected worker before opening a draft.'
        identify(target?.worker ? result.worker : undefined)
      }
      load(result.items)
      suspend(!!result.safeMode)
      return result
    } catch (e) {
      load([])
      pick('')
      identify(undefined)
      selectDraft(undefined)
      fail(feedback(e) + ' Refresh the list to confirm current access and usage.')
    } finally {
      locked.current = false
      activity(undefined)
      wait(false)
    }
  }
  const recipient = target?.worker && worker ? { ...target.worker, stamp: worker.stamp } : undefined
  async function openDraft(key: string) {
    if (locked.current) return
    selectDraft(undefined)
    const source = matches.find((d) => d.key === key)
    if (!source || !target || (target.worker && !recipient)) return
    locked.current = true
    wait(true)
    fail('')
    try {
      const entry = await invoke<Entry>('addons', {
        request: {
          project,
          permission,
          op: 'preview',
          id: source.item.id,
          digest: source.item.digest,
          entry: source.entry.id,
          ...(recipient ? { recipient } : {}),
        },
      })
      if (
        entry.id !== source.entry.id ||
        entry.title !== source.entry.title ||
        entry.kind !== source.entry.kind ||
        typeof entry.body !== 'string' ||
        !Array.isArray(entry.variables)
      )
        throw 'The selected entry changed. Refresh the list and review it again.'
      selectDraft({ key, entry })
    } catch (e) {
      fail(feedback(e))
    } finally {
      locked.current = false
      wait(false)
    }
  }
  useEffect(() => {
    void request({ op: 'list' })
  }, [])
  return (
    <section className="ah-addons">
      {problem && <p role="alert">{problem}</p>}
      {active && (
        <StopOperation key={active.operation} scope={{ project, permission }} active={active} />
      )}
      {paused && <small>Project safe mode is on. Resume signed extensions in Settings.</small>}
      <fieldset disabled={busy}>
        <button
          type="button"
          onClick={() => {
            pick('')
            selectDraft(undefined)
            void request({ op: 'list' })
          }}
        >
          Refresh tools
        </button>
        {busy && <small role="status">Checking local tools…</small>}
        {worker && (
          <small>
            Draft target · Worker {worker.number} · {worker.role}. The worker has no direct access
            to these tools. Review the draft before sending.
          </small>
        )}
        {target && drafts.length > 0 && (
          <>
            <input
              type="search"
              maxLength={160}
              aria-label="Filter extension drafts"
              placeholder="Filter by type, name or ID"
              value={search}
              onChange={(e) => {
                find(e.target.value)
                selectDraft(undefined)
              }}
            />
            {!matches.length && <small role="status">No matching extension drafts.</small>}
            <label>
              {drafts.some(({ entry }) => ['role', 'workflow', 'recipe'].includes(entry.kind))
                ? 'Extension drafts'
                : 'Extension skills and prompts'}
              <select
                value={chosen?.key ?? ''}
                onChange={(event) => void openDraft(event.target.value)}
              >
                <option value="">Choose a draft</option>
                {matches.map(({ entry, item, key }) => (
                  <option key={key} value={key}>
                    {item.name} · {kindName(entry.kind)} · {display(entry.title)} · {item.id}/
                    {entry.id}
                  </option>
                ))}
              </select>
            </label>
            {chosen && draft && (
              <DraftEntry
                key={chosen.key}
                project={project}
                permission={permission}
                target={target}
                item={chosen.item}
                entry={draft.entry}
                recipient={recipient}
              />
            )}
          </>
        )}
        {!busy && !available.length && !(target && drafts.length) && !problem && (
          <p>No granted tools. Manage extensions in Settings.</p>
        )}
        {available.length > 0 && (
          <>
            <small>
              Only granted local tools are listed. Calling one requires approval. Output stays here
              and is never sent to chat automatically.
            </small>
            <input
              type="search"
              placeholder="Filter tools"
              aria-label="Filter tools"
              maxLength={160}
              value={filter}
              onChange={(e) => {
                query(e.target.value)
                pick('')
              }}
            />
            {visible.length === 0 && (
              <small role="status">No matching granted tools. Try another name or tool ID.</small>
            )}
            <label>
              Project tool
              <select value={current?.key ?? ''} onChange={(e) => pick(e.target.value)}>
                <option value="">Choose a tool</option>
                {visible.map(({ item, tool, key }) => (
                  <option key={key} value={key}>
                    {item.name} · {tool.name} · {item.id}/{tool.id}
                    {item.used >= item.limit || tool.usage?.remaining === 0
                      ? ' · Daily limit reached'
                      : ''}
                  </option>
                ))}
              </select>
            </label>
          </>
        )}
        {current && (
          <>
            <small>
              {current.item.used} of {current.item.limit} daily calls used across this extension
              (UTC)
            </small>
            <ToolAccess
              key={current.key}
              scope={{ project, permission }}
              compact
              item={current.item}
              tool={current.tool.id}
              run={(action) => request(action, current.item)}
            />
          </>
        )}
      </fieldset>
    </section>
  )
}

function DraftEntry({
  project,
  permission,
  item,
  entry,
  target,
  recipient,
}: Props & {
  item: Contribution
  entry: Entry
  target: DraftTarget
  recipient?: Recipient & { stamp: string }
}) {
  const [values, edit] = useState<Record<string, string>>(entry.defaults ?? {})
  const [error, fail] = useState('')
  const [pending, wait] = useState(false)
  const current = useRef<DraftTarget | null>(target)
  const locked = useRef(false)
  useLayoutEffect(() => {
    current.current = target
    return () => {
      current.current = null
    }
  }, [target])
  const [proposal, review] = useState<Proposal>()
  const declared = entry.contribution
  const body = declared
    ? (proposal?.text ?? entry.body)
    : preview({ kind: entry.kind === 'skill' ? 'skill' : 'prompt', body: entry.body }, values)
  const complete = entry.variables.every(
    (name) => Object.hasOwn(values, name) && values[name].trim() && bytes(values[name]) <= 1024,
  )
  // An origin label keeps standalone slash commands from becoming chat actions.
  const text = declared ? body : `Extension ${entry.kind} · ${item.id}/${entry.id}\n${body}`
  const invalid =
    credential.test(text) ||
    unsafe.test(text) ||
    Object.values(values).some((v) => credential.test(v) || unsafe.test(v))
  const limit = declared ? 4096 : 8192
  async function add(check = false) {
    if (
      locked.current ||
      invalid ||
      !complete ||
      bytes(body) > limit ||
      (declared && !check && (!proposal?.ready || !proposal.text))
    )
      return
    locked.current = true
    wait(true)
    fail('')
    try {
      const result = await invoke<Partial<Proposal>>('addons', {
        request: {
          project,
          permission,
          op: check ? 'propose' : 'render',
          ...(recipient ? { recipient } : {}),
          id: item.id,
          digest: item.digest,
          entry: entry.id,
          values,
        },
      })
      if (!current.current) return
      if (
        check &&
        declared &&
        current.current.draftStamp === target.draftStamp &&
        typeof result.ready === 'boolean' &&
        Array.isArray(result.checks) &&
        result.checks.length === (declared.checks?.length ?? 0) &&
        (!result.ready ||
          (result.text && bytes(result.text) <= limit && result.checks.every((v) => v.passed)))
      ) {
        review({ ready: result.ready, text: result.text, checks: result.checks })
        return
      }
      if (
        check ||
        current.current.draftStamp !== target.draftStamp ||
        result.text !== body ||
        (declared &&
          (result.ready !== true ||
            JSON.stringify(result.checks) !== JSON.stringify(proposal?.checks)))
      ) {
        fail('The draft or extension changed. Review the preview and try again.')
        return
      }
      current.current.insert(text)
    } catch (e) {
      fail(feedback(e))
    } finally {
      locked.current = false
      wait(false)
    }
  }
  return (
    <fieldset className="ah-box" disabled={pending}>
      <small>
        {item.name} · v{item.version} · {bytes(text)} bytes{' '}
        {declared && !proposal?.ready ? 'in signed template' : 'in draft'} · Untrusted text. Review
        before sending.
      </small>
      <details>
        <summary>Signed source</summary>
        <small>
          {item.id}/{entry.id} · Publisher key SHA-256
        </small>
        <code>{item.signer}</code>
      </details>
      {declared && <Definition definition={declared} result={proposal} />}
      {entry.defaults && (
        <small>Project defaults pre-fill this draft. Edits here apply once.</small>
      )}
      {entry.variables.map((name) => (
        <label key={name}>
          {name}
          {declared ? (
            <textarea
              aria-label={name}
              maxLength={1024}
              rows={3}
              autoComplete="off"
              spellCheck={false}
              value={Object.hasOwn(values, name) ? values[name] : ''}
              onChange={(e) => {
                review(undefined)
                edit({ ...values, [name]: e.target.value })
                fail('')
              }}
            />
          ) : (
            <input
              aria-label={name}
              aria-invalid={Object.hasOwn(values, name) && bytes(values[name]) > 1024}
              maxLength={1024}
              autoComplete="off"
              spellCheck={false}
              value={Object.hasOwn(values, name) ? values[name] : ''}
              onChange={(e) => {
                edit({ ...values, [name]: e.target.value })
                fail('')
              }}
            />
          )}
          {Object.hasOwn(values, name) && bytes(values[name]) > 1024 && (
            <small>Use at most 1,024 bytes.</small>
          )}
        </label>
      ))}
      {declared && (
        <button type="button" disabled={!complete || invalid} onClick={() => add(true)}>
          Check and preview proposal
        </button>
      )}
      <pre tabIndex={0} aria-label="Extension draft preview">
        {display(text)}
      </pre>
      {invalid && (
        <small role="alert">Remove possible credentials or hidden control characters.</small>
      )}
      {bytes(body) > limit && (
        <small role="alert">Shorten the filled text to {limit / 1024} KiB.</small>
      )}
      {error && <p role="alert">{error}</p>}
      <button
        type="button"
        className="primary"
        onClick={() => add()}
        disabled={
          !complete ||
          invalid ||
          bytes(body) > limit ||
          (!!declared && (!proposal?.ready || !proposal.text))
        }
      >
        {pending ? 'Verifying package…' : 'Add to draft'}
      </button>
      <small>This adds text only. No tool or model runs.</small>
    </fieldset>
  )
}

function ToolAccess({
  scope,
  item,
  tool,
  run,
  compact,
}: {
  item: Contribution
  tool: string
  scope: ToolScope
  run: Run
  compact?: boolean
}) {
  const [text, edit] = useState('')
  const [requestApp, enableApp] = useState(false)
  const [result, show] = useState<{
    text: string
    table?: ToolTable
    inline?: unknown
    app?: { digest: string; payload: ReviewPayload }
    unavailable?: boolean
  }>()
  const allowed = item.grants.includes(tool)
  const selected = item.tools.find((t) => t.id === tool)
  const fieldCount = selected?.fieldCount ?? 0
  const usage = selected?.usage
  const exhausted = item.used >= item.limit || usage?.remaining === 0
  const size = bytes(text)
  const invalid = credential.test(text) || unsafe.test(text)
  const callable =
    item.enabled && allowed && !exhausted && !!text.trim() && size <= 8192 && !invalid
  async function call(args?: ToolArguments) {
    if (
      !selected ||
      !allowed ||
      exhausted ||
      !item.enabled ||
      (fieldCount ? !args || Object.keys(args).length !== fieldCount : !callable || args)
    )
      return
    show(undefined)
    const requested = selected?.reviewApp && requestApp
    enableApp(false)
    const reply = await run({
      op: 'call',
      tool,
      ...(args ? { arguments: args } : { text }),
      ...(requested ? { reviewApp: true as const } : {}),
    })
    if (reply?.text != null) {
      edit('')
      const output = display(reply.text)
      const table = toolTable(reply.table, display)
      const panel = reply.reviewApp?.panel
      const approved =
        requested &&
        reply.reviewApp?.tool === tool &&
        (selected.panelTitle ?? undefined) === panel?.title &&
        (!panel ||
          (panel.version === 1 &&
            table &&
            JSON.stringify(panel.columns) === JSON.stringify(table.columns))) &&
        reply.reviewApp.digest
      show({
        text: output,
        table,
        inline: reply.inline,
        ...(approved
          ? {
              app: {
                digest: approved,
                payload: { input: args ?? text, text: output, table, panel },
              },
            }
          : { unavailable: !!requested }),
      })
    }
  }
  return (
    <>
      {selected?.description && <small>{display(selected.description)}</small>}
      {fieldCount > 0 && <small>Signed form · {fieldCount} required fields</small>}
      {selected && usage && (
        <>
          <small>
            This tool · {usage.used} recorded today ·{' '}
            {usage.limit == null ? 'Shared limit only' : 'Tool limit ' + usage.limit} ·{' '}
            {usage.remaining} remaining (UTC)
          </small>
          {!!item.unassigned && (
            <small>
              Earlier calls without tool records ({item.unassigned}) count against each separate
              limit until midnight UTC.
            </small>
          )}
          {!compact && (
            <details>
              <summary>Set a separate limit for {selected.name}</summary>
              <Limit key={usage.limit ?? 'shared'} item={item} tool={selected} run={run} />
            </details>
          )}
        </>
      )}
      {!compact && (
        <div className="ah-actions">
          <button
            type="button"
            disabled={!allowed && !item.enabled}
            onClick={() => {
              show(undefined)
              edit('')
              enableApp(false)
              void run({ op: allowed ? 'revoke' : 'grant', tool })
            }}
          >
            {allowed ? 'Revoke tool access' : 'Grant tool access'}
          </button>
          <small>
            {!item.enabled
              ? 'Enable the extension first.'
              : allowed
                ? 'Granted for this project'
                : 'Access off'}
          </small>
        </div>
      )}
      {allowed && item.enabled && (
        <div className="ah-box">
          {exhausted && (
            <small>
              {item.used >= item.limit
                ? 'Daily limit reached.'
                : 'This tool reached its daily limit.'}
            </small>
          )}
          {!exhausted && !fieldCount && (
            <>
              <label>
                Tool input
                <textarea
                  rows={4}
                  autoComplete="off"
                  spellCheck={false}
                  value={text}
                  onChange={(e) => edit(e.target.value)}
                  aria-invalid={invalid || size > 8192}
                />
              </label>
              <small>
                {size} / 8192 bytes · Plain text only. Exclude credentials. Approved calls count
                even if they fail.
              </small>
              {invalid && (
                <small role="alert">
                  Remove possible credentials or hidden control characters.
                </small>
              )}
            </>
          )}
          {!exhausted && (!fieldCount || !result) && selected?.reviewApp && (
            <label>
              <input
                type="checkbox"
                checked={requestApp}
                style={{ width: 'auto' }}
                onChange={(event) => enableApp(event.target.checked)}
              />
              Request the local review app with this call
              {selected.panelTitle && <small>Signed layout · {selected.panelTitle}</small>}
              <small>
                Opening the approved app shares this input and its result with the isolated view
                only.
              </small>
            </label>
          )}
          {fieldCount > 0
            ? !result &&
              (!compact || !exhausted) && (
                <ToolInputs
                  scope={scope}
                  id={item.id}
                  tool={tool}
                  digest={item.digest}
                  count={fieldCount}
                  blocked={(s) => credential.test(s) || unsafe.test(s)}
                  exhausted={exhausted}
                  call={call}
                  save={
                    compact
                      ? undefined
                      : (values) => {
                          enableApp(false)
                          void run({ op: 'toolDefaults', tool, values })
                        }
                  }
                />
              )
            : !exhausted && (
                <button
                  type="button"
                  className="primary"
                  disabled={!callable}
                  onClick={() => void call()}
                >
                  Review tool call
                </button>
              )}
          {result != null && (
            <>
              <strong>Untrusted tool output</strong>
              <pre tabIndex={0}>{result.text || 'No text returned.'}</pre>
              {result.app?.digest === item.digest && result.app && selected?.reviewApp && (
                <ReviewApp payload={result.app.payload} />
              )}
              {(result.unavailable || (result.app && result.app.digest !== item.digest)) && (
                <small>Review app unavailable or changed. Use the original report.</small>
              )}
              {result.table && <ToolReport table={result.table} />}
              {result.inline != null && <InlinePreview value={result.inline} display={display} />}
              <button type="button" onClick={() => show(undefined)}>
                Dismiss output
              </button>
            </>
          )}
        </div>
      )}
    </>
  )
}
