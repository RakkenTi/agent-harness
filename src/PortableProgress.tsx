import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Check, Circle, CircleAlert, LoaderCircle, Pause, Square } from 'lucide-react'

const phases = {
  waiting: ['Waiting', Circle],
  held: ['On hold', Pause],
  working: ['Working', LoaderCircle],
  checking: ['Checking', LoaderCircle],
  saved: ['Saved for review', Check],
  verified: ['Verified locally', Check],
  failed: ['Failed', CircleAlert],
  stopped: ['Stopped', Square],
} as const

type Row = { phase: keyof typeof phases; path: string; selected?: string; hold?: string }
export function PortableProgress({ project, chat }: { project: string; chat: string }) {
  const [rows, set] = useState<Row[]>([])
  const [unavailable, failed] = useState(false)
  useEffect(() => {
    let disposed = false
    let polling = false
    let timer: number | undefined
    const poll = async () => {
      if (disposed || document.hidden || polling) return
      polling = true
      try {
        const latest = await invoke<Row[] | null>('portable_progress', { project, chat })
        if (!disposed) {
          set(latest ?? [])
          failed(false)
        }
      } catch {
        if (!disposed) {
          set([])
          failed(true)
        }
      } finally {
        polling = false
        if (!disposed && !document.hidden) timer = window.setTimeout(poll, 1200)
      }
    }
    const visibility = () => {
      window.clearTimeout(timer)
      if (!document.hidden) void poll()
    }
    timer = window.setTimeout(poll, 450)
    document.addEventListener('visibilitychange', visibility)
    return () => {
      disposed = true
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', visibility)
    }
  }, [project, chat])
  if (unavailable) return <small>Live status unavailable. The batch may still be running.</small>
  if (!rows.length) return null
  return (
    <section aria-label="Assignment progress" className="pt-progress">
      <small>Selected routes · Runtime identity unconfirmed</small>
      <ol>
        {rows.map(({ path, phase, selected, hold }, i) => {
          const [label, Icon] = phases[phase]
          return (
            <li key={path} data-phase={phase}>
              <span>
                {i + 1}. {path}
                <small>{hold || selected || 'Local replacement'}</small>
              </span>
              <strong>
                <Icon aria-hidden size={15} />
                {label}
              </strong>
            </li>
          )
        })}
      </ol>
      <small role="status">
        {rows.filter((r) => r.phase === 'saved' || r.phase === 'verified').length} of {rows.length}{' '}
        verified · Project files unchanged
      </small>
    </section>
  )
}
