import { invoke } from '@tauri-apps/api/core'
import { useEffect, useRef, useState } from 'react'
import type { PendingAssignments } from './PortableEdits'
import { coverageChecked } from './PortableNotices'

export type Wait = {
  kind: 'subscription' | 'credits'
  lane: string
  automatic: boolean
  since: number
  resetAt: number | null
}

type Report = {
  digest: string
  checkedAt: number
  workers: (Wait & { slot: number; policyChanged: boolean; verified: boolean })[]
}
type Props = {
  project: string
  chat: string
  saved: PendingAssignments
  busy: boolean
  perform: (kind: string, work: () => Promise<void>) => Promise<void>
}
const date = (at: number) => new Date(at).toLocaleString()

// Quota checks only inspect the checkpoint. They have no way to submit it.
// Passive refreshes consult cached observations while this panel is visible.
export function PortableQuota({ project, chat, saved, busy, perform }: Props) {
  const [report, show] = useState<Report>()
  const [error, fail] = useState('')
  const [checking, setChecking] = useState(false)
  const sequence = useRef(0)
  const inFlight = useRef(false)
  const digest = saved.digest
  const pending = saved.assignments.flatMap((a, slot) =>
    a.quota && a.content === null ? [{ slot, path: a.path, quota: a.quota }] : [],
  )
  const automatic = report
    ? report.workers.some((w) => w.automatic && !w.policyChanged)
    : pending.some((p) => p.quota.automatic)

  async function check(manual: boolean) {
    if (inFlight.current) return
    inFlight.current = true
    const current = ++sequence.current
    fail('')
    setChecking(true)
    try {
      const next = await invoke<Report>('portable_quota', { project, chat, digest, manual })
      if (current !== sequence.current) return
      if (
        next.digest !== digest ||
        next.workers.length !== pending.length ||
        next.workers.some(
          (w, i) =>
            w.slot !== pending[i].slot ||
            w.lane !== pending[i].quota.lane ||
            w.kind !== pending[i].quota.kind,
        )
      )
        throw Error('Saved assignments changed. Reopen Changes.')
      show(next)
      coverageChecked({
        project, chat, digest,
        slots: next.workers
          .filter((w) => w.verified === true && w.policyChanged === false)
          .map((w) => w.slot),
      })
    } catch (e) {
      if (current === sequence.current) {
        show(undefined)
        coverageChecked({ project, chat, digest, slots: [] })
        fail(String(e))
      }
    } finally {
      if (current === sequence.current) {
        inFlight.current = false
        setChecking(false)
      }
    }
  }
  useEffect(() => {
    if (!automatic) return
    let timer: number | undefined
    let last = Number.NEGATIVE_INFINITY
    const due = Math.min(
      ...pending.filter((p) => p.quota.automatic).map((p) => p.quota.resetAt ?? 0),
    )
    function observe() {
      window.clearTimeout(timer)
      if (document.hidden) return
      const now = Date.now()
      if (now >= due && now - last >= 30_000) {
        last = now
        void check(false)
      }
      timer = window.setTimeout(
        observe,
        Math.min(3_600_000, Math.max(1000, due - now, 30_000 - (now - last))),
      )
    }
    observe()
    document.addEventListener('visibilitychange', observe)
    return () => {
      sequence.current++
      inFlight.current = false
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', observe)
    }
  }, [project, chat, digest, automatic])
  return (
    <section className="pt-quota" aria-label="Usage holds">
      <strong>
        Waiting for coverage · {pending.length} {pending.length === 1 ? 'worker' : 'workers'}
      </strong>
      <small>
        Automatic checks use cached account data. Check now to refresh subscription limits. Each
        dispatch needs your approval. No credit spending is authorized by these checks.
      </small>
      {pending.map(({ slot, path, quota }) => {
        const state = report?.workers.find((w) => w.slot === slot)
        const wait = state ?? quota
        return (
          <div key={slot}>
            <strong>
              Worker {slot + 1} · {path}
            </strong>
            <small>
              {wait.kind === 'subscription' ? 'Subscription allowance' : 'Credit refill'} ·{' '}
              {wait.lane} · Automatic checks {wait.automatic ? 'on' : 'off'}
            </small>
            <small>
              Held since {date(wait.since)}
              {wait.resetAt ? ' · Confirmed reset ' + date(wait.resetAt) : ''}
            </small>
            {state && (
              <span>
                {state.policyChanged
                  ? 'Routing settings changed. Review the saved worker choice.'
                  : state.verified
                    ? 'Coverage verified at last check. Review before resuming.'
                    : 'Coverage unconfirmed. Worker remains paused.'}
              </span>
            )}
          </div>
        )
      })}
      <div className="pt-buttons">
        <button
          disabled={busy || checking}
          onClick={() => void perform('quota', () => check(true))}
        >
          Check coverage now
        </button>
        <small role="status">
          {checking ? 'Checking coverage…' : report ? 'Checked ' + date(report.checkedAt) : ''}
        </small>
      </div>
      {error && <p role="alert">{error}</p>}
    </section>
  )
}
