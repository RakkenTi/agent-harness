import { useEffect, useRef, useState } from 'react'
import type { Device, Snapshot } from './Hub'

export type Placement = {
  slots?: number | null
  active?: number
  available?: number | null
  reason?: string | null
  renderHold?: boolean | null
}

export function localHold(placement: Placement | undefined, required: string[]) {
  if (placement?.available === 0) return placement.reason || 'No local worker slot available'
  if (placement?.renderHold && required.some((label) => label.toLowerCase() === 'render'))
    return 'Waiting for local render headroom'
  return ''
}

export function rankDevices(data: Snapshot, required: string[], edit: boolean) {
  // Only declared, available worker slots. Prefer the less occupied device,
  // then preserve specialist computers for tasks that need their capabilities.
  const load = (d: Device) => (d.capacity && d.reserved != null ? d.reserved / d.capacity : 1)
  return data.devices
    .filter(
      (d) =>
        (!d.role || d.role === 'worker') &&
        (!edit || (d.id !== data.self.id && d.writeProtocol === 1 && d.role === 'worker')) &&
        (d.id !== data.self.id || !localHold(data.placement, required)) &&
        d.online &&
        d.status === 'idle' &&
        (d.available ?? 0) > 0 &&
        required.every((v) => d.capabilities.includes(v)),
    )
    .sort(
      (a, b) =>
        load(a) - load(b) ||
        a.capabilities.length - b.capabilities.length ||
        (b.available ?? 0) - (a.available ?? 0) ||
        a.id.localeCompare(b.id),
    )
}

export function SlotAdvice({
  placement,
  limit,
  reserved,
  status,
  reduce,
  busy,
}: {
  placement: Placement
  limit: number
  reserved: number
  status: string
  reduce: (count: number) => void
  busy: () => void
}) {
  const free = placement.available
  return (
    <div className="hub-event">
      <strong>Local scheduler at last check</strong>
      {free != null && (
        <small>
          {free} free · {placement.active} active · {placement.slots} worker limit
        </small>
      )}
      {placement.reason && <small>{placement.reason}</small>}
      {placement.renderHold && <small>Render starts are on hold.</small>}
      {free === 0 && status === 'idle' && (
        <button type="button" onClick={busy}>
          Set status to busy
        </button>
      )}
      {free != null && free > 0 && free >= reserved && free < limit && (
        <button type="button" onClick={() => reduce(free)}>
          Lower reservation limit to {free}
        </button>
      )}
      <small>
        Local readings stay on this computer. Sync now publishes your chosen limit and status. The
        scheduler checks capacity again before launch.
      </small>
    </div>
  )
}

function attention(data: Snapshot) {
  return new Set([
    ...data.requests.filter((r) => r.status === 'pending').map((r) => 'decision:' + r.id),
    ...data.work
      .filter((w) => w.needsRecovery === 1)
      .map((w) => 'recovery:' + w.id + ':' + w.fence),
    ...(data.transfers ?? [])
      .filter((t) => t.target === data.self.id && t.status === 'offered')
      .map((t) => 'file:' + t.id),
  ])
}

// Ephemeral, count-only alerts. An initial snapshot never raises an alert.
// Clicks navigate within this panel. No OS permissions or saved event payloads.
export function DecisionAlerts({ data }: { data: Snapshot }) {
  const [enabled, toggle] = useState(false)
  const [changes, setChanges] = useState<string[]>([])
  const previous = useRef<Set<string>>(new Set())
  const region = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const next = attention(data)
    if (enabled) {
      const additions = [...next].filter((k) => !previous.current.has(k))
      setChanges((before) => [...before.filter((k) => next.has(k)), ...additions])
    } else setChanges([])
    previous.current = next
  }, [enabled, data])
  const current = attention(data)
  const recent = changes.filter((k) => current.has(k))
  return (
    <div ref={region}>
      <label>
        <input type="checkbox" checked={enabled} onChange={(e) => toggle(e.target.checked)} />
        Announce new decisions in this panel
      </label>
      <div role="status" aria-live="polite" aria-atomic="true">
        {enabled && !!recent.length && (
          <button
            type="button"
            onClick={() => {
              const root = region.current?.closest('.hub-client')
              const item = Array.from(
                root?.querySelectorAll<HTMLElement>('[data-hub-attention]') ?? [],
              ).find((el) =>
                el.dataset.hubAttention === 'files'
                  ? recent.some((key) => key.startsWith('file:'))
                  : recent.includes(el.dataset.hubAttention ?? ''),
              )
              item?.focus()
              setChanges([])
            }}
          >
            Review new items · {recent.length}
          </button>
        )}
      </div>
    </div>
  )
}
