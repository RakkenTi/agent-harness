import { useLayoutEffect, useRef, useState } from 'react'
import { connectReview, type ReviewPayload } from './reviewBridge'

export function ReviewApp({ payload }: { payload: ReviewPayload }) {
  const frame = useRef<HTMLIFrameElement>(null)
  const bridge = useRef<ReturnType<typeof connectReview> | null>(null)
  const [open, show] = useState(false)
  const [status, report] = useState('')
  useLayoutEffect(() => {
    if (!open || !frame.current) return
    const session = connectReview(
      frame.current,
      payload,
      () => report('Isolated view active. Selection stays inside this view.'),
      () => {
        show(false)
        report('The isolated app could not start. The original report remains available.')
      },
    )
    bridge.current = session
    return () => {
      session.dispose()
      bridge.current = null
    }
  }, [open, payload])
  return (
    <div className="ah-entry">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => {
          if (open)
            bridge.current?.close(() => {
              show(false)
              report('')
            })
          else {
            report('Opening isolated app…')
            show(true)
          }
        }}
      >
        {open ? 'Close review app' : 'Open review app'}
      </button>
      <small role="status">
        {status ||
          (payload.panel
            ? payload.panel.title + ' · Local controls only. No extra tool calls.'
            : 'Filter, sort and select rows locally. No extra tool calls.')}
      </small>
      {open && (
        <iframe
          ref={frame}
          sandbox="allow-scripts"
          referrerPolicy="no-referrer"
          title="Isolated MCP review app"
          style={{ width: '100%', height: 220, border: '1px solid var(--line)', borderRadius: 8 }}
        />
      )}
    </div>
  )
}
