import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { errorText } from './model'
type Mode = 'off' | 'open' | 'tray'
type StartupState = { mode: Mode; rehearsal: boolean }
export function Startup() {
  const [state, set] = useState<StartupState>()
  const [busy, wait] = useState(false)
  const [error, report] = useState('')
  async function read(mode?: Mode) {
    wait(true)
    report('')
    try {
      set(await invoke<StartupState>('startup', { mode: mode ?? null }))
    } catch (e) {
      report(errorText(e))
    } finally {
      wait(false)
    }
  }
  useEffect(() => {
    void read()
  }, [])
  return (
    <>
      {state && (
        <label>
          At Windows sign-in{' '}
          <select value={state.mode} disabled={busy} onChange={(e) => read(e.target.value as Mode)}>
            <option value="off">Stay closed</option>
            <option value="open">Open the workspace</option>
            <option value="tray">Start silently in the tray</option>
          </select>
        </label>
      )}
      {state?.rehearsal && (
        <small>Rehearsal only. Sign-in changes stay in the disposable profile.</small>
      )}
      {error && (
        <p className="warning">
          {error}{' '}
          <button disabled={busy} onClick={() => read()}>
            Check again
          </button>
        </p>
      )}
    </>
  )
}
