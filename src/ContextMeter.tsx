import { useState, useId } from 'react'
import { createPortal } from 'react-dom'
import type { Attempt } from './model'
export function ContextMeter({ a, owner, open }: { a?: Attempt; owner: string; open: () => void }) {
  const id = useId()
  const [pos, set] = useState<DOMRect>()
  const used = a?.context,
    max = a?.window
  const ok = used != null && used >= 0 && max != null && max > 0
  const pct = ok ? Math.min(100, Math.round((100 * used) / max)) : 0
  const label = ok
    ? used.toLocaleString() + ' / ' + max.toLocaleString() + ' tokens'
    : 'Context unavailable'
  const sample = a?.sampledAt ?? (a?.status !== 'working' ? a?.updated : undefined)
  return (
    <button
      type="button"
      className="icon"
      aria-label={'Context and usage · ' + owner + ' · ' + label}
      aria-describedby={pos ? id : undefined}
      onClick={() => {
        set(undefined)
        open()
      }}
      onFocus={(e) => set(e.currentTarget.getBoundingClientRect())}
      onMouseEnter={(e) => set(e.currentTarget.getBoundingClientRect())}
      onMouseLeave={() => set(undefined)}
      onBlur={() => set(undefined)}
      onKeyDown={(e) => {
        if (e.key === 'Escape' && pos) {
          e.stopPropagation()
          set(undefined)
        }
      }}
    >
      <span className="meter" style={{ '--percent': pct + '%' } as React.CSSProperties} />
      {pos &&
        createPortal(
          <div
            id={id}
            role="tooltip"
            className="context-card"
            style={{
              right: Math.max(8, Math.min(window.innerWidth - 312, window.innerWidth - pos.right)),
              bottom: window.innerHeight - pos.top + 6,
            }}
          >
            <small>{owner} · Last reported</small>
            <strong>{label}</strong>
            {ok && (
              <span>
                {pct}% used · {Math.max(0, max - used).toLocaleString()} remaining
              </span>
            )}
            <small>
              {sample ? new Date(sample).toLocaleTimeString() : 'No sample time'} · Compactions{' '}
              {a?.compactions ?? 'unknown'}
            </small>
            <small>CLI estimate · Open usage for all workers</small>
          </div>,
          document.body,
        )}
    </button>
  )
}
