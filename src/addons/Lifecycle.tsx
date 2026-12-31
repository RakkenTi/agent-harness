import { useState } from 'react'
import { invoke } from '@tauri-apps/api/core'

export type OperationId = { id: string; operation: string }
export type Reliability = {
  quarantined?: boolean
  runtime?: { failures: number; quarantines: number; lastFailure: number }
}

export function StopOperation({
  scope,
  active,
}: {
  scope: { project: string; permission?: number }
  active: OperationId
}) {
  const [status, set] = useState<'idle' | 'stopping' | 'finished'>('idle')
  async function stop() {
    set('stopping')
    try {
      await invoke('addons', { request: { ...scope, ...active, op: 'cancel' } })
    } catch {
      set('finished')
    }
  }
  return (
    <div className="ah-actions">
      <button type="button" disabled={status === 'stopping'} onClick={() => void stop()}>
        {status === 'stopping' ? 'Stopping extension…' : 'Stop extension operation'}
      </button>
      <small>
        {status === 'finished'
          ? 'Could not confirm a stop. Refresh to check the current operation.'
          : 'Approved calls still count. Wait for the operation to close before updating or removing the package.'}
      </small>
    </div>
  )
}

type OverviewItem = Reliability & {
  id: string
  digest: string
  enabled: boolean
  grants: string[]
  previous?: string
}
export function ProjectOverview({
  rows,
  checks,
  paused,
  globalSafe,
  pause,
  select,
}: {
  rows: OverviewItem[]
  checks: { id: string; digest: string; current: string; rollback: string }[]
  paused: boolean
  globalSafe: boolean
  pause: () => void
  select: (id: string) => void
}) {
  const flagged = rows.filter((item) => item.quarantined || item.runtime?.failures)
  return (
    <div className="ah-box">
      <details>
        <summary>
          This project · {rows.length} installed · {flagged.length} with failures
        </summary>
        <small>
          Recorded status only. Choose a package to verify its signature or reset access and
          defaults.
        </small>
        {rows.map((item) => {
          const health = checks.find((h) => h.id === item.id && h.digest === item.digest)
          return (
            <div key={item.id} className="ah-actions">
              <button type="button" onClick={() => select(item.id)}>
                Inspect {item.id}
              </button>
              <small>
                {item.quarantined
                  ? 'Quarantined'
                  : !item.enabled
                    ? 'Disabled'
                    : paused || globalSafe
                      ? 'Suspended'
                      : 'Enabled'}
                {' · '}
                {item.grants.length} grants · {item.runtime?.failures ?? 0} consecutive failures
                {' · Package '}
                {health?.current ?? 'not checked'}
                {item.previous && ' · Backup ' + (health?.rollback ?? 'not checked')}
              </small>
            </div>
          )
        })}
      </details>
      {globalSafe ? (
        <small>Global safe mode is on. Leave it in Local packages to manage signed tools.</small>
      ) : (
        <>
          <button type="button" onClick={pause}>
            {paused ? 'Leave project safe mode' : 'Enter project safe mode'}
          </button>
          <small>
            {paused
              ? 'Signed extensions are suspended here. Resuming keeps your saved settings and any remaining grants. No tools start automatically.'
              : 'Suspend all signed extensions in this project. Saved grants and usage stay in place.'}
          </small>
        </>
      )}
    </div>
  )
}
