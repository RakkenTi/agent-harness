import { invoke } from '@tauri-apps/api/core'
import { useEffect, useRef, useState } from 'react'
import type { Context } from './App'
import { errorText } from './model'
type Location = {
  missing?: boolean
  archived?: number
  category: string
  scope: string
  version: number
  medium: string
  preferred: string
  base: string
  available: number | null
  bytes: number
  pending: string[]
  days: number
  reserve: number
}
export function bytes(n: number) {
  let i = 0
  while (n >= 1024 && i < 4) {
    n /= 1024
    i++
  }
  return (
    n.toLocaleString(undefined, { maximumFractionDigits: 1 }) +
    ' ' +
    ['B', 'KiB', 'MiB', 'GiB', 'TiB'][i]
  )
}
const names: Record<string, string> = {
  cache: 'Cache',
  worktrees: 'Git worktrees',
  builds: 'Builds',
  renders: 'Renders',
  verification: 'Verification archives',
  raw: 'Raw footage',
  deliverables: 'Deliverables',
  history: 'History and attachments',
  memory: 'Memory',
  backups: 'Backups',
  checkpoints: 'Checkpoints',
}
export function Storage({ ctx, page }: { ctx: Context; page?: boolean }) {
  const [open, toggle] = useState(!!page)
  const [global, change] = useState(true)
  const scope = global ? 'global' : ctx.project.id
  const [rows, set] = useState<Location[]>([])
  const [busy, working] = useState(false)
  const [error, report] = useState('')
  const [message, note] = useState('')
  const [category, select] = useState('verification')
  const row = rows.find((a) => a.category === category)
  const request = useRef(0)
  const [limits, edit] = useState({ reserve: 512, days: 30 })
  async function call(op: string) {
    const id = ++request.current
    report('')
    note('')
    working(true)
    try {
      if (op === 'verify') {
        const count = await invoke<number>('storage', { request: { op, scope } })
        if (id === request.current)
          note(count ? count + ' private archives verified.' : 'No archived records yet.')
        return
      }
      const data = await invoke<Location[]>('storage', {
        request: { op, scope, category, ...limits, version: row?.version ?? 0 },
      })
      if (id === request.current) {
        set(data)
        if (op === 'archive')
          note('Checked current records and archived changes. Review any pending transfers below.')
      }
    } catch (e) {
      if (id === request.current) report(errorText(e))
    } finally {
      if (id === request.current) working(false)
    }
  }
  useEffect(() => {
    if (open) {
      set([])
      void call('report')
    }
    return () => {
      request.current++
    }
  }, [scope, open])
  useEffect(() => {
    if (row) edit({ reserve: row.reserve, days: row.days })
  }, [row])
  const archive = ['history', 'memory', 'checkpoints', 'backups'].includes(category)
  const disposable = archive || ['cache', 'renders', 'raw', 'verification', 'builds'].includes(category)
  return (
    <details data-page={page} open={page} onToggle={(e) => toggle(e.currentTarget.open)}>
      <summary>Storage and retention</summary>
      {error && (
        <p role="alert" className="warning">
          {error}
        </p>
      )}
      <fieldset disabled={busy} className="stack">
        <label>
          Apply to
          <select
            value={global ? 'global' : 'project'}
            onChange={(e) => change(e.target.value === 'global')}
          >
            <option value="global">All projects</option>
            <option value="project">{ctx.project.name}</option>
          </select>
        </label>
        <label>
          Category
          <select value={category} onChange={(e) => select(e.target.value)}>
            {Object.entries(names).map(([key, name]) => {
              const r = rows.find((v) => v.category === key)
              return (
                <option key={key} value={key}>
                  {name}
                  {r
                    ? ' · ' +
                      bytes(r.bytes) +
                      (r.pending.length || r.available == null || r.missing ? ' · Attention' : '')
                    : ''}
                </option>
              )
            })}
          </select>
        </label>
        {row && (
          <>
            <p>
              {row.scope === 'automatic'
                ? 'Automatic · prefers ' + row.preferred
                : row.scope === 'global'
                  ? 'All projects'
                  : 'Project override'}
              {row.medium ? ' · ' + row.medium.toUpperCase() : ''}
            </p>
            <code>{row.base}</code>
            <p>
              {bytes(row.bytes)} stored ·{' '}
              {row.available == null ? 'Destination offline' : bytes(row.available) + ' free'}
            </p>
            {row.pending.map((msg) => (
              <p className="warning" key={msg}>
                {msg}
              </p>
            ))}
            {category === 'worktrees' && (
              <p>Existing Git worktrees keep their registered paths. This controls new worktrees.</p>
            )}
            {archive && (
              <>
                <p>
                  Working records stay in the local profile. Private copies use your Windows account.
                  Cleanup always keeps the latest verified copy.
                </p>
                {row.archived && <small>Last archive · {new Date(row.archived).toLocaleString()}</small>}
                <div className="actions">
                  <button onClick={() => call('archive')}>Archive now</button>
                  <button onClick={() => call('verify')}>Verify archives</button>
                </div>
              </>
            )}
            <label>
              Free space reserve (MiB)
              <input
                type="number"
                min={0}
                step={1}
                max={10485760}
                value={limits.reserve}
                onChange={(e) => edit({ ...limits, reserve: Number(e.target.value) })}
              />
            </label>
            {disposable && (
              <label>
                Keep unused files (days)
                <input
                  type="number"
                  min={0}
                  max={3650}
                  value={limits.days}
                  onChange={(e) => edit({ ...limits, days: Number(e.target.value) })}
                />
              </label>
            )}
            <p>
              Relocation verifies each file before removing its managed source. Cleanup keeps pins,
              current evidence and deliverables.
            </p>
            <div className="row">
              <button onClick={() => call('choose')}>Choose folder and move</button>
              <button onClick={() => call('save')}>Save limits</button>
            </div>
            <div className="row">
              <button disabled={scope !== row.scope} onClick={() => call('inherit')}>
                {global ? 'Use automatic location' : 'Use global settings'}
              </button>
              <button onClick={() => call('maintain')}>Retry transfers and clean up</button>
            </div>
          </>
        )}
        <button onClick={() => call('report')}>{busy ? 'Checking storage…' : 'Refresh storage'}</button>
      </fieldset>
    </details>
  )
}
