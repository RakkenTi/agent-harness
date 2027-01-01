import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import './plugin-installers.css'

type Action = 'inspect' | 'install' | 'enable' | 'disable'
type Adapter = {
  name: string
  version: string
  connector: string | null
  digest: string
  capabilities: string
  enabled: boolean
  running: boolean
}

function label(value: unknown, limit = 100): value is string {
  return (
    typeof value === 'string' &&
    value.length > 0 &&
    value.length <= limit &&
    !/[\u0000-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/u.test(value)
  )
}

// The native side owns the file, the confirmation and the installation.
// Retain only bounded display fields. Never send metadata back as authority.
function unpack(value: unknown): { adapter: Adapter | null; cancelled: boolean } {
  if (!value || typeof value !== 'object') throw new Error()
  const info = value as Record<string, unknown>
  const cancelled = info.cancelled === true
  if (info.installed === false && info.enabled === false && info.running === false) {
    return { adapter: null, cancelled }
  }
  if (
    info.installed !== true ||
    typeof info.enabled !== 'boolean' ||
    typeof info.running !== 'boolean' ||
    !label(info.name) ||
    !label(info.version) ||
    !label(info.capabilities, 240) ||
    (info.connector !== null && !label(info.connector)) ||
    typeof info.digest !== 'string' ||
    !/^[0-9a-f]{64}$/.test(info.digest)
  )
    throw new Error()
  const { name, version, connector, capabilities, digest, enabled, running } = info
  return {
    adapter: { name, version, connector, capabilities, digest, enabled, running },
    cancelled,
  }
}

export function ProjectAdapterInstaller() {
  const [adapter, setAdapter] = useState<Adapter | null>()
  const [pending, wait] = useState<Action | null>('inspect')
  const [failure, report] = useState('')
  const [notice, note] = useState('')
  const mounted = useRef(false)
  const locked = useRef(false)

  async function run(action: Action) {
    if (!mounted.current || locked.current) return
    locked.current = true
    wait(action)
    report('')
    note('')
    try {
      const state = unpack(await invoke('project_adapter', { action }))
      if (!mounted.current) return
      setAdapter(state.adapter)
      if (state.cancelled) note('Cancelled. No changes were made.')
    } catch {
      if (!mounted.current) return
      // The operation may have completed before the reply was interrupted.
      // Require a fresh inspection rather than replaying the user's action.
      setAdapter(undefined)
      report(
        action === 'inspect'
          ? 'Could not verify the existing registration. Keep the files in place and review the installation with the app closed.'
          : action === 'install'
            ? 'Installation could not be confirmed. Check the installed adapter before trying another local API 1 JSON file.'
            : 'The change could not be confirmed. Check the installed adapter before trying again.',
      )
    } finally {
      locked.current = false
      if (mounted.current) wait(null)
    }
  }

  useEffect(() => {
    mounted.current = true
    const refresh = () => void run('inspect')
    refresh()
    window.addEventListener('focus', refresh)
    return () => {
      mounted.current = false
      window.removeEventListener('focus', refresh)
    }
  }, [])

  const busy = pending !== null
  const status =
    adapter === undefined
      ? failure
        ? 'Check failed'
        : 'Checking…'
      : adapter === null
        ? 'Not installed'
        : adapter.enabled
          ? 'Installed · enabled'
          : 'Installed · disabled'

  return (
    <div className="plugin-installers">
      <section className="plugin" aria-label="Local project adapter" aria-busy={busy}>
        <div className="row">
          <strong>Project adapter</strong>
          <small role="status">{status}</small>
        </div>
        {adapter === null && (
          <p>
            Choose a separate local API 1 JSON file up to 256 KiB. Verify its SHA-256 with the
            publisher in the Windows review dialog. Adapters can run code under your account.
            Installation starts disabled.
          </p>
        )}
        {adapter && (
          <>
            <p>
              <strong>
                {adapter.name}
                {adapter.connector && ' · ' + adapter.connector}
              </strong>{' '}
              v{adapter.version}
            </p>
            <details>
              <summary>Review package identity</summary>
              <p>{adapter.capabilities}</p>
              <code>SHA-256 {adapter.digest}</code>
            </details>
            {adapter.enabled !== adapter.running && (
              <p role="status">
                {adapter.running ? 'Still active in this session.' : 'Activation is pending.'} Save
                work, choose Quit and reopen the app. Refresh the project files.
              </p>
            )}
            <p>
              Review trust and enable the adapter separately for each matching project. Previous
              approvals for this exact version can resume. Connecting a service and publishing each
              require separate approval.
            </p>
          </>
        )}
        {failure && <p role="alert">{failure}</p>}
        {notice && <p role="status">{notice}</p>}
        <div className="package-actions">
          {adapter === null && (
            <button type="button" disabled={busy} onClick={() => void run('install')}>
              Install project adapter
            </button>
          )}
          {adapter && (
            <button
              type="button"
              disabled={busy}
              onClick={() => void run(adapter.enabled ? 'disable' : 'enable')}
            >
              {adapter.enabled ? 'Disable on next launch' : 'Enable on next launch'}
            </button>
          )}
          <button type="button" disabled={busy} onClick={() => void run('inspect')}>
            Check installed adapter
          </button>
        </div>
      </section>
    </div>
  )
}
