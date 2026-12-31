import { Component, useState, type ReactNode } from 'react'
import { errorText, type Project, type Settings } from './model'
import type { Context } from './App'
import inventory from './plugin-packages/local.inventory-1.0.0.json'
import inventoryPlus from './plugin-packages/local.inventory-1.1.0.json'
import portable from './plugin-packages/local.portable-1.0.0.json'
import './plugin-packages.css'

// The native host independently resolves every ID and version from its image.
// A selected file can identify an exact local package. Its content never crosses IPC.
export const catalog = [
  { ...inventory, digest: '10417ee91cf462db2f4c69da5e2f5f8ec6f9df75646276b9212ee22cf15145ac' },
  { ...inventoryPlus, digest: '00a720e2f1a46a7db6e6f94aafb340882b72a72a0be6ea375fd163657a8205a9' },
  { ...portable, digest: 'f58579c3f5de96e7675335a5543969da94d804e13ceeba2ba657fcd77c4fd795' },
]
type Manifest = (typeof catalog)[number]
type Slot = { version: string; digest: string; enabled: boolean; limit: number; previous?: Slot }
type Global = Settings & { pluginPackages?: Record<string, Slot>; pluginSafeMode?: boolean }
type Local = Project & { pluginDenied?: Record<string, boolean> }
type Change = { op: string; id?: string; version?: string; limit?: number }
const tabs = ['Installed', 'Available locally', 'Updates', 'Problems'] as const
const lookup = (id: string, version: string) =>
  catalog.find((m) => m.id === id && m.version === version)
function problem(m: Manifest | undefined, slot: Slot): string {
  if (!m || slot?.digest !== m.digest) return 'Identity or integrity mismatch'
  const [min, max] = m.settings.limit
  if (
    !Number.isInteger(slot.limit) ||
    slot.limit < min ||
    slot.limit > max ||
    typeof slot.enabled !== 'boolean'
  )
    return 'Invalid settings'
  if (
    slot.previous &&
    problem(lookup(m.id, slot.previous.version), { ...slot.previous, previous: undefined })
  )
    return 'Invalid rollback package'
  return ''
}

export function availability(global: Global, project: Local, id: string): string {
  if (global.pluginSafeMode) return 'Safe mode'
  const slot = global.pluginPackages?.[id]
  if (!slot) return 'Not installed'
  const m = lookup(id, slot.version)
  if (!m || problem(m, slot)) return 'Quarantined'
  if (!slot.enabled) return 'Disabled globally'
  if (project.pluginDenied?.[id]) return 'Denied here'
  if (global.denied?.includes('read') || project.denied?.includes('read')) return 'Read denied'
  if (id === portable.id && availability(global, project, inventory.id) !== 'Enabled')
    return 'Requires Asset inventory'
  return 'Enabled'
}

class Guard extends Component<{ children: ReactNode }, { problem: boolean; retried: boolean }> {
  state = { problem: false, retried: false }
  static getDerivedStateFromError() {
    return { problem: true }
  }
  render() {
    if (!this.state.problem) return this.props.children
    return (
      <p role="alert">
        Inventory view stopped. Other work can continue.{' '}
        {!this.state.retried && (
          <button onClick={() => this.setState({ problem: false, retried: true })}>
            Retry view
          </button>
        )}
      </p>
    )
  }
}
const workflow =
  'Review this project’s requested outputs in read-only mode. Compare expected files with the available evidence. Report missing items and cite the relevant paths. Do not edit or approve anything.'
function Inventory({ ctx, limit, expanded }: { ctx: Context; limit: number; expanded: boolean }) {
  const { state, project: p, scope } = ctx
  const run = state.runs.findLast(
    (r) => r.project === p.id && r.chat === scope.chat && r.branch === scope.branch,
  )
  const tasks = run
    ? state.tasks.filter((t) => t.project === p.id && t.chat === scope.chat && t.run === run.id)
    : []
  if (tasks.some((t) => t.denied?.includes('read'))) return <p>Task metadata is restricted.</p>
  const done = tasks.filter((t) => t.status === 'completed').length
  const items =
    expanded && run
      ? state.artifacts
          .filter((a) => a.project === p.id && a.run === run.id && !a.expired)
          .slice(-limit)
      : []
  return (
    <details>
      <summary>
        Inspect current conversation · {done} of {tasks.length} tasks complete
      </summary>
      {tasks.length > 0 && (
        <progress aria-label="Completed tasks" value={done} max={tasks.length} />
      )}
      {tasks.slice(-limit).map((t) => (
        <p key={t.id}>
          {t.role} · {t.status} · {t.paths?.length ?? 0} assigned files
        </p>
      ))}
      {items.map((a) => (
        <button
          key={a.id}
          onClick={() =>
            ctx.inspect({
              type: 'attachment',
              project: p.id,
              id: a.id,
              label: String(a.label),
              mime: String(a.mime),
              digest: String(a.digest),
            })
          }
        >
          {String(a.label)} · {String(a.mime)}
        </button>
      ))}
      <p>{workflow}</p>
      <button onClick={() => ctx.insert(workflow)}>Add review to draft</button>
    </details>
  )
}

export async function identify(file: File) {
  if (!file.size || file.size > 8192)
    throw new Error('Choose an unmodified local package up to 8 KB.')
  const digest = await crypto.subtle.digest('SHA-256', await file.arrayBuffer())
  const hash = Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('')
  const m = catalog.find((m) => m.digest === hash)
  if (!m)
    throw new Error(
      'Unverified package. Select an exact package from this version of Agent Harness.',
    )
  return m
}

export function LocalPackages({ ctx }: { ctx: Context }) {
  const p = ctx.project as Local
  const global = ctx.state.settings.find((v) => v.id === 'global') as Global | undefined
  const [tab, show] = useState<(typeof tabs)[number]>('Installed')
  const [error, report] = useState('')
  const [busy, setBusy] = useState(false)
  const [selection, select] = useState<Manifest>()
  if (!global) return null
  const slots = global.pluginPackages ?? {}
  const installed = Object.entries(slots)
  const problems = installed.filter(([id, row]) => problem(lookup(id, row?.version), row))
  const updates = catalog.filter((m, index) =>
    catalog
      .slice(0, index)
      .some((prior) => prior.id === m.id && prior.version === slots[m.id]?.version),
  )
  const list =
    tab === 'Installed'
      ? catalog.filter((m) => slots[m.id]?.version === m.version)
      : tab === 'Available locally'
        ? catalog.filter((m) => !slots[m.id])
        : tab === 'Updates'
          ? updates
          : []
  async function apply(change: Change, target: 'global' | 'project' = 'global') {
    setBusy(true)
    report('')
    try {
      await ctx.act({
        kind: 'configure',
        key: 'pluginPackages',
        target,
        version: (target === 'global' ? global : p)?.preferencesRevision ?? 0,
        value: { api: 1, ...change },
      })
      select(undefined)
      if (change.op === 'install' || change.op === 'update') show('Installed')
    } catch (e) {
      report(errorText(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <section className="local-packages">
      <div className="row">
        <strong>Local packages</strong>
        <button
          disabled={busy}
          onClick={() => void apply({ op: global.pluginSafeMode ? 'resume' : 'safe' })}
        >
          {global.pluginSafeMode ? 'Leave safe mode' : 'Enter safe mode'}
        </button>
      </div>
      <p>
        Safe mode suspends local packages and signed MCP extensions across projects. Built-in integrations have separate
        switches below.
      </p>
      <div className="package-actions" role="group" aria-label="Local packages">
        {tabs.map((t) => (
          <button
            aria-pressed={t === tab}
            key={t}
            onClick={() => {
              select(undefined)
              show(t)
            }}
          >
            {t}
            {t === 'Problems' && problems.length ? ' (' + problems.length + ')' : ''}
          </button>
        ))}
      </div>
      {error && <p role="alert">{error}</p>}
      {tab === 'Problems' &&
        (problems.length ? (
          problems.map(([id, slot]) => (
            <section className="plugin" key={id}>
              <strong>{id} · Quarantined</strong>
              <p>
                {problem(lookup(id, slot?.version), slot)}. Enter safe mode to keep working, then
                restore the verified version.
              </p>
              <button disabled={busy} onClick={() => void apply({ op: 'uninstall', id })}>
                Uninstall
              </button>
            </section>
          ))
        ) : (
          <p>No package problems found.</p>
        ))}
      {tab === 'Available locally' && (
        <>
          <p>
            Install a package included in this build, or identify a matching local file. New
            packages start disabled.
          </p>
          <label>
            Inspect local package{' '}
            <input
              type="file"
              accept=".json"
              disabled={busy}
              onChange={async (e) => {
                const file = e.target.files?.[0]
                e.target.value = ''
                select(undefined)
                report('')
                if (!file) return
                setBusy(true)
                try {
                  const m = await identify(file)
                  select(m)
                  if (slots[m.id]) show(m.version === slots[m.id].version ? 'Installed' : 'Updates')
                } catch (e) {
                  report(errorText(e))
                } finally {
                  setBusy(false)
                }
              }}
            />
          </label>
          {!list.length && <p>All local packages are installed.</p>}
        </>
      )}
      {tab === 'Installed' && !list.length && (
        <p>
          No local packages installed. Browse Available locally to inspect the optional tools and
          checks.
        </p>
      )}
      {tab === 'Updates' && !list.length && <p>No newer packages in this build.</p>}
      {selection && (
        <p>
          Verified match · {selection.name} {selection.version}
        </p>
      )}
      {list.map((m) => {
        const { id, version } = m
        const row = slots[id]
        const active = availability(global, p, id)
        const dependencies = Object.entries(m.dependencies)
        const affected = ctx.state.projects
          .filter((q) => availability(global, q, id) === 'Enabled')
          .map((q) => q.name)
        const [min, max] = m.settings.limit
        const denied = p.pluginDenied?.[id]
        return (
          <section key={id + version} className="plugin">
            <strong>
              {m.name} · {version}
            </strong>
            <p>{m.description}</p>
            <small>
              Windows · API {m.api.join('–')} · {m.publisher} · Included locally
            </small>
            <p>Access · {m.permissions.join(', ')}</p>
            {dependencies.map(([k, v]) => (
              <p key={k}>
                Requires {k} {String(v)}
              </p>
            ))}
            <details>
              <summary>Inspect package</summary>
              <p>
                {id} · {m.entryPoints.join(', ')}
              </p>
              <small>SHA-256 · {m.digest}</small>
              <p>
                Uninstall removes package settings. Existing evidence and project restrictions stay
                in place.
              </p>
            </details>
            {tab === 'Installed' && row ? (
              <>
                <p>
                  {p.name} · {active}
                </p>
                <small>Enabled in · {affected.join(', ') || 'No projects'}</small>
                {id === inventory.id && row.enabled && slots[portable.id]?.enabled && (
                  <p>
                    Disabling Asset inventory also disables Portable filenames. Re-enable each
                    separately.
                  </p>
                )}
                <div className="package-actions">
                  <button
                    disabled={busy}
                    onClick={() => void apply({ op: row.enabled ? 'disable' : 'enable', id })}
                  >
                    {row.enabled ? 'Disable globally' : 'Enable globally'}
                  </button>
                  <button
                    disabled={busy}
                    onClick={() => void apply({ op: denied ? 'inherit' : 'deny', id }, 'project')}
                  >
                    {denied ? 'Use global default' : 'Deny in this project'}
                  </button>
                </div>
                {active === 'Enabled' && id === inventory.id && (
                  <Guard key={version}>
                    <Inventory
                      ctx={ctx}
                      limit={row.limit}
                      expanded={m.entryPoints.includes('artifact-list')}
                    />
                  </Guard>
                )}
                <details>
                  <summary>Settings and removal</summary>
                  <form
                    className="package-actions"
                    onSubmit={(e) => {
                      e.preventDefault()
                      void apply({
                        op: 'limit',
                        id,
                        limit: Number(new FormData(e.currentTarget).get('limit')),
                      })
                    }}
                  >
                    <label>
                      {id === inventory.id ? 'Rows per list' : 'Path limit in UTF-16 units'}{' '}
                      <input
                        key={row.limit}
                        type="number"
                        name="limit"
                        min={min}
                        max={max}
                        defaultValue={row.limit}
                        required
                      />
                    </label>
                    <button disabled={busy}>Save globally</button>
                  </form>
                  <div className="package-actions">
                    <button disabled={busy} onClick={() => void apply({ op: 'reset', id })}>
                      Reset settings
                    </button>
                    {row.previous && (
                      <button
                        disabled={busy}
                        onClick={() =>
                          void apply({ op: 'revert', id, version: row.previous?.version })
                        }
                      >
                        Revert to {row.previous.version}
                      </button>
                    )}
                    <button disabled={busy} onClick={() => void apply({ op: 'uninstall', id })}>
                      Uninstall
                    </button>
                  </div>
                </details>
              </>
            ) : (
              <>
                {row && (
                  <p>
                    Current version · {row.version}. Review the new permissions before updating.
                    Affected projects · {affected.join(', ') || 'None'}
                  </p>
                )}
                <button
                  disabled={busy}
                  onClick={() => void apply({ op: row ? 'update' : 'install', id, version })}
                >
                  {row ? 'Update' : 'Install'} {m.name} {version}
                </button>
              </>
            )}
          </section>
        )
      })}
    </section>
  )
}
