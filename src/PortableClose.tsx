import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Dialog } from './ui'

// Do the final draft check in the window that owns the text. A native dirty
// bit can lag behind the last keystroke or a save completing in a closed board.
export function usePortableClose(native: boolean, unsent: () => boolean) {
  const latest = useRef(unsent)
  useLayoutEffect(() => { latest.current = unsent })
  const active = useRef('')
  const answering = useRef(false)
  const [ready, arm] = useState(!native)
  const [attempt, retry] = useState(0)
  const [error, report] = useState('')
  const [review, show] = useState(false)

  async function answer(action: 'keep' | 'quit') {
    if (!active.current || answering.current) return
    answering.current = true
    if (action === 'quit') document.body.inert = true
    try {
      await invoke('portable_close', { action, ticket: active.current })
      if (action === 'quit') return
      active.current = ''
      report('')
      show(false)
    } catch {
      document.body.inert = false
      if (action === 'keep') {
        // An expired ticket must never trap someone in the quit dialog.
        // If native is still waiting, another close repeats the request.
        active.current = ''
        report('')
        show(false)
      } else {
        report('Could not confirm the close request. Your work is still here.')
        show(true)
      }
    }
    answering.current = false
  }

  useEffect(() => {
    if (!native) return
    let disposed = false
    let remove: (() => void) | undefined
    async function start() {
      try {
        const stop = await listen<string>('portable-close-requested', ({ payload }) => {
          if (disposed || active.current || !payload) return
          active.current = payload
          if (latest.current()) show(true)
          else void answer('quit')
        }, { target: 'portable' })
        if (disposed) return stop()
        remove = stop
        await invoke('portable_close', { action: 'ready', ticket: null })
        if (!disposed) arm(true)
      } catch {
        if (!disposed) report('Could not start draft protection.')
      }
    }
    void start()
    return () => {
      disposed = true
      remove?.()
      document.body.inert = false
    }
  }, [native, attempt])

  return {
    ready,
    loading: (
      <div className="portable-loading" role="status">
        {error || 'Starting draft protection…'}
        {error && <button onClick={() => { report(''); retry((n) => n + 1) }}>Try again</button>}
      </div>
    ),
    dialog: review && (
      <Dialog title="Quit Agent Harness?" onClose={() => void answer('keep')}>
        <p>Unsent messages, board edits and file assignments in this window will be lost.</p>
        {error && <p role="alert">{error}</p>}
        <div className="board-row">
          <button className="primary" onClick={() => void answer('keep')}>Keep editing</button>
          <button onClick={() => void answer('quit')}>Discard drafts and quit</button>
        </div>
      </Dialog>
    ),
  }
}
