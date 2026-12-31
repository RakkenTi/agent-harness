import { invoke } from '@tauri-apps/api/core'
import { Bell } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { EditReview, PendingAssignments } from './PortableEdits'
import { Dialog } from './ui'

type Source = {
  project: string
  chat: string
  edits?: EditReview | null
  recovery?: PendingAssignments | null
}
type Coverage = { project: string; chat: string; digest: string; slots: number[] }
const observers = new Set<(report: Coverage) => void>()
export function coverageChecked(report: Coverage) {
  for (const receive of observers) receive(report)
}

const disabled =
  'Desktop alerts unavailable here. Fedora needs a local session bus and notify-send with action support. Check Changes in the app.'
const invokeAlert = (request: object) => invoke<boolean>('portable_notice', { request })

// Count only proposals and usage holds recorded in a checkpoint.
function current({ project, chat, edits, recovery }: Source) {
  const ready = edits?.status === 'ready' && edits.chat === chat && edits.digest ? edits : null
  const saved = ready ? null : recovery
  const slots = (saved?.assignments ?? []).flatMap((a, i) =>
    a.content === null && a.quota && ['subscription', 'credits'].includes(a.quota.kind) ? [i] : [],
  )
  const proposals = ready
    ? ready.changes.filter((c) => c.worker || c.retained).length
    : (saved?.assignments.filter((a) => a.retained && a.content !== null).length ?? 0)
  const scope = JSON.stringify([project, chat])
  const id = JSON.stringify([scope, ready?.digest, saved?.digest])
  return { scope, id, slots, proposals, review: ready?.changes.length ?? 0 }
}

export function PortableNotices({
  view,
  locked,
  inspect,
}: {
  view: Source
  locked: boolean
  inspect: () => void
}) {
  const [open, show] = useState(false)
  const [enabled, enable] = useState(false)
  const [saving, save] = useState(false)
  const [failed, fail] = useState(false)
  const snapshot = current(view)
  const latest = useRef({ snapshot, locked, inspect, enabled })
  latest.current = { snapshot, locked, inspect, enabled }
  const previous = useRef(snapshot)
  const verified = useRef('')
  const sequence = useRef(0)
  const [coverage, setCoverage] = useState({ id: '', count: 0 })
  const count = coverage.id === snapshot.id ? coverage.count : 0
  const present = !!(snapshot.review || snapshot.proposals || snapshot.slots.length)
  const visit = () => {
    if (latest.current.locked) return
    show(false)
    latest.current.inspect()
  }
  async function toggle() {
    if (saving) return
    sequence.current++
    save(true)
    fail(false)
    const next = !enabled
    enable(false)
    try {
      await invokeAlert({ op: next ? 'enable' : 'disable' })
      enable(next)
    } catch {
      fail(true)
    } finally {
      save(false)
    }
  }
  async function send(held: number, proposals: number, review: number, verified: number) {
    if (!latest.current.enabled) return
    const serial = ++sequence.current
    const id = latest.current.snapshot.id
    try {
      const clicked = await invokeAlert({ op: 'show', held, proposals, review, verified })
      if (
        clicked &&
        serial === sequence.current &&
        latest.current.enabled &&
        latest.current.snapshot.id === id &&
        !document.querySelector('dialog[open]')
      )
        visit()
    } catch {
      if (serial === sequence.current) {
        enable(false)
        fail(true)
      }
    }
  }
  useEffect(() => {
    const before = previous.current
    previous.current = snapshot
    if (before.id === snapshot.id) return
    sequence.current++
    verified.current = ''
    setCoverage({ id: '', count: 0 })
    // Loading a saved conversation is a passive action.
    if (before.scope === snapshot.scope && present)
      void send(snapshot.slots.length, snapshot.proposals, snapshot.review, 0)
  }, [snapshot.id])
  useEffect(() => {
    const receive = (report: Coverage) => {
      if (
        report.chat !== view.chat ||
        report.project !== view.project ||
        !view.recovery ||
        report.digest !== view.recovery.digest ||
        !snapshot.slots.length
      )
        return
      const slots = snapshot.slots.filter((i) => report.slots.includes(i))
      const key = JSON.stringify(slots)
      if (verified.current === key) return
      verified.current = key
      setCoverage({ id: snapshot.id, count: slots.length })
      if (slots.length) void send(0, 0, 0, slots.length)
    }
    observers.add(receive)
    return () => {
      observers.delete(receive)
    }
  }, [snapshot.id])
  useEffect(
    () => () => {
      sequence.current++
    },
    [],
  )
  return (
    <>
      <button
        className="icon"
        aria-label="Work notifications"
        aria-haspopup="dialog"
        title={failed ? disabled : 'Work notifications'}
        onClick={() => show(true)}
      >
        <Bell size={17} />
        {failed ? '!' : present ? '•' : ''}
      </button>
      {open && (
        <Dialog title="Work notifications" onClose={() => show(false)}>
          <div className="stack">
            <strong>Current conversation</strong>
            {present ? (
              <>
                {snapshot.review > 0 && <span>Changes ready for review · {snapshot.review}</span>}
                {snapshot.proposals > 0 && <span>Saved proposals · {snapshot.proposals}</span>}
                {snapshot.slots.length > 0 && <span>Usage holds · {snapshot.slots.length}</span>}
                {count > 0 && <span>Coverage verified at last check · {count}</span>}
                <button disabled={locked} onClick={visit}>
                  Inspect changes
                </button>
              </>
            ) : (
              <p>No current review or usage hold.</p>
            )}
            <label>
              <input
                type="checkbox"
                disabled={saving}
                checked={enabled}
                onChange={() => void toggle()}
              />
              Desktop alerts for this session
            </label>
            <small>
              Requires a Linux desktop with notify-send action support. Only counts appear in
              previews. Inspecting changes never starts workers, spends
              credits or applies files.
            </small>
            {failed && <p role="alert">{disabled}</p>}
          </div>
        </Dialog>
      )}
    </>
  )
}
