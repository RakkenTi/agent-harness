import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'

const folders = ['ready', 'missing', 'changed', 'removed', 'conflict'] as const
type Folder = (typeof folders)[number]
export type CompanionStatus = { workspace: Folder; tools: Folder; runtime: boolean; disabled: boolean }
type Action = 'inspect' | 'disable' | 'enable' | 'remove' | 'reinstate'

export function CompanionRecovery({
  restored,
  onStatus,
}: {
  restored: () => void
  onStatus?: (status?: CompanionStatus) => void
}) {
  const [missing, show] = useState(false)
  const [busy, loading] = useState<Action | 'restore'>()
  const [error, warn] = useState('')
  const [status, update] = useState<CompanionStatus>()
  const [failure, report] = useState('')
  const disclosure = useRef<HTMLDetailsElement>(null)
  const active = useRef(false)
  useEffect(() => {
    let current = true
    void invoke<boolean>('restore_companions', { inspect: true })
      .then((needed) => {
        if (current && needed === true) show(true)
      })
      .catch(() => {
        /* Each affected tool displays its own verification failure. */
      })
    return () => {
      current = false
    }
  }, [])
  async function manage(action: Action | 'restore') {
    if (active.current) return
    active.current = true
    loading(action)
    warn('')
    report('')
    try {
      if (action === 'restore') {
        await invoke('restore_companions', { inspect: false })
        show(false)
        restored()
        if (!disclosure.current?.open) {
          update(undefined)
          // Folder recovery never clears an existing preference to stay off.
          if (!status?.disabled) onStatus?.(undefined)
          return
        }
        action = 'inspect'
      }
      const next = await invoke<CompanionStatus>('manage_companions', { action })
      if (
        !folders.includes(next?.tools) ||
        !folders.includes(next.workspace) ||
        typeof next.runtime !== 'boolean' ||
        typeof next.disabled !== 'boolean'
      )
        throw Error('Unable to verify the bundled tools. Check again.')
      update(next)
      onStatus?.(next)
    } catch (reason) {
      if (action === 'restore') warn(String(reason))
      else report(String(reason) || 'Check the bundled tools again.')
    } finally {
      active.current = false
      loading(undefined)
    }
  }
  const states = [status?.workspace, status?.tools]
  const removed = states.includes('removed')
  const unsafe = states.includes('changed') || states.includes('conflict')
  const ready = states.every((state) => state === 'ready')
  const canRestore = status ? !unsafe && !removed && states.includes('missing') : missing
  return (
    <>
      {onStatus && (
        <details
          className="companion-manager"
          ref={disclosure}
          onToggle={(e) => {
            if (e.currentTarget.open) void manage('inspect')
          }}
        >
          <summary>Manage bundled tools</summary>
          <div>
            <small role="status">
              {!busy && status && failure && 'Last known state · '}
              {busy
                ? 'Checking bundled tools…'
                : status &&
                  [
                    status.disabled ? 'Disabled' : 'Enabled',
                    'Workspace ' + status.workspace,
                    'Desktop tools ' + status.tools,
                    'Python runtime ' + (status.runtime ? 'verified' : 'unavailable'),
                  ].join(' · ')}
            </small>
            {failure && <small role="alert">{failure}</small>}
            {status && !failure && (
              <>
                {unsafe && (
                  <small>
                    Back up any changed folders and move them aside before checking again. If two copies
                    conflict, preserve both and keep only the verified copy in place.
                  </small>
                )}
                {!status.runtime && (
                  <small>
                    Desktop tools and paid audio need the exact Python installation verified for this build.
                    Restoring tool folders won’t replace Python.
                  </small>
                )}
                {removed && !unsafe && (
                  <small>Reinstate the removed folders first, then enable the tools separately.</small>
                )}
                {ready && (
                  <small>
                    Removal moves both verified folders aside after confirmation. You can reinstate them
                    here.
                  </small>
                )}
              </>
            )}
            <small>
              Disabling or removing blocks new browser and desktop launches and paid audio. Already open
              tools and installed editor plugins are unaffected. Project permissions stay unchanged.
            </small>
            <div aria-busy={!!busy}>
              {status && !failure && (
                <>
                  {!status.disabled && (
                    <button type="button" disabled={!!busy} onClick={() => manage('disable')}>
                      Disable both
                    </button>
                  )}
                  {status.disabled && !removed && !unsafe && (
                    <button type="button" disabled={!!busy} onClick={() => manage('enable')}>
                      Enable both
                    </button>
                  )}
                  {removed && !unsafe && (
                    <button type="button" disabled={!!busy} onClick={() => manage('reinstate')}>
                      Reinstate removed tools
                    </button>
                  )}
                  {ready && (
                    <button type="button" disabled={!!busy} onClick={() => manage('remove')}>
                      Remove both…
                    </button>
                  )}
                </>
              )}
              <button type="button" disabled={!!busy} onClick={() => manage('inspect')}>
                {failure ? 'Retry inspection' : 'Check again'}
              </button>
            </div>
          </div>
        </details>
      )}
      {canRestore && !failure && (!busy || busy === 'restore') && (
        <div>
          <button type="button" disabled={!!busy} onClick={() => manage('restore')}>
            {busy ? 'Verifying files…' : 'Restore bundled tools'}
          </button>
          <small>
            Recreate missing folders beside Agent Harness using this build’s verified files. Existing
            folders stay untouched.
          </small>
          {error && <small role="alert">{error}</small>}
        </div>
      )}
    </>
  )
}
