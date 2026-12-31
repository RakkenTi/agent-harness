import { useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { errorText } from './model'
import './quitNotice.css'

// A stale reminder must never keep a detached form or its contents alive.
export type QuitBlock = { reason: string; field?: WeakRef<HTMLElement> }

export function QuitNotice({ hold, dismiss }: { hold: QuitBlock; dismiss: () => void }) {
  const [message, tell] = useState('')
  const [busy, setBusy] = useState(false)
  const focusEdit = () => {
    const field = hold.field?.deref()
    if (!field?.isConnected) {
      tell('That form is closed. Try Quit again to check the workspace.')
      return
    }
    for (let parent = field.parentElement; parent; parent = parent.parentElement)
      if (parent instanceof HTMLDetailsElement) parent.open = true
    field.focus({ preventScroll: true })
    if (document.activeElement !== field)
      tell('Return to the edited panel or close it, then try Quit again.')
    else {
      field.scrollIntoView?.({ block: 'center' })
      tell('')
    }
  }
  async function retry() {
    setBusy(true)
    tell('')
    try {
      // This is the same checkpoint as tray Quit. Never exit from the renderer.
      await invoke('quit')
    } catch (error) {
      tell(errorText(error))
    } finally {
      setBusy(false)
    }
  }
  return (
    <section className="toast quit-notice" aria-label="Quit paused">
      <p role="alert">{hold.reason}</p>
      {message && <p role="status">{message}</p>}
      <div>
        {hold.field && <button onClick={focusEdit}>Show edit</button>}
        <button onClick={dismiss}>Keep open</button>
        <button disabled={busy} onClick={() => void retry()}>
          Retry Quit
        </button>
      </div>
    </section>
  )
}
