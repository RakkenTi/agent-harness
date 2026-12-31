import { useState } from 'react'

type Receipt = {
  project: string
  worker?: string
  role: string
  job: string
  lane: string
  status: string
  costMicros: number | null
  reservedMicros?: number
  inputTokens: number | null
  outputTokens: number | null
  cachedInputTokens?: number | null
  reasoningOutputTokens?: number | null
}

function subtotal(
  rows: Receipt[],
  field: 'inputTokens' | 'outputTokens' | 'costMicros' | 'reservedMicros' | 'cachedInputTokens' | 'reasoningOutputTokens',
  format: (v: number) => string = (v) => v.toLocaleString(),
) {
  let known = 0
  let total = 0
  for (const item of rows) {
    const v = item[field]
    if (v != null && Number.isSafeInteger(v) && v >= 0) {
      total += v
      known++
    }
  }
  if (!known || !Number.isSafeInteger(total)) return 'unknown'
  return (
    format(total) + (known === rows.length ? '' : ' (' + known + ' of ' + rows.length + ' records)')
  )
}

export function ProviderUsage({
  rows,
  label,
  usd,
}: {
  rows: Receipt[]
  label: (id: string) => string
  usd: (v: number) => string
}) {
  const [byWorker, group] = useState(false)
  const groups = new Map<string, Receipt[]>()
  for (const item of rows) {
    // A zero in a skipped route is a policy decision, not a usage receipt.
    if (
      ![
        'success',
        'failed',
        'network',
        'cancelled',
        'exhausted',
        'unavailable',
        'overrun',
      ].includes(item.status)
    )
      continue
    const key = JSON.stringify(
      byWorker ? [item.lane, item.project, item.job, item.worker, item.role] : [item.lane],
    )
    const list = groups.get(key) ?? []
    list.push(item)
    groups.set(key, list)
  }
  if (!groups.size) return null
  return (
    <details>
      <summary>Recorded usage across recent routes</summary>
      <label>
        <input type="checkbox" checked={byWorker} onChange={(e) => group(e.target.checked)} />
        Split by task and worker
      </label>
      <p>
        Closed attempts in the filtered history only. The ledger shows up to 50 recent entries.
        Cached input and reasoning are included in their respective totals. A zero dollar entry can still use
        subscription allowance.
      </p>
      {[...groups].map(([key, entries]) => {
        const first = entries[0]
        const held = entries.filter(r => r.costMicros == null && (r.reservedMicros ?? 0) > 0)
        const tokens = entries.filter(r => r.inputTokens != null && r.outputTokens != null).length
        const local = first.lane === 'local-gguf'
        const subscription = first.lane === 'native' || first.lane.startsWith('chatgpt-astra')
        return (
          <section className="pr-evidence" key={key}>
            <strong>
              {label(first.lane)} · {entries.length} closed
            </strong>
            {byWorker && (
              <small>
                {first.project || 'Project unknown'} · Task {first.job || 'unknown'} · {first.role}{' '}
                · {first.worker || 'Worker unknown'}
              </small>
            )}
            <span>
              Input tokens {subtotal(entries, 'inputTokens')} · Output tokens{' '}
              {subtotal(entries, 'outputTokens')}
            </span>
            <small>Cached input {subtotal(entries, 'cachedInputTokens')} · Reasoning output {subtotal(entries, 'reasoningOutputTokens')}</small>
            <small>Recorded cost {subtotal(entries, 'costMicros', (n) => '$' + usd(n))}</small>
            {held.length > 0 && (
              <small className="pr-warn">
                Still reserved {subtotal(held, 'reservedMicros', n => '$' + usd(n))} across {held.length} unconfirmed {held.length === 1 ? 'charge' : 'charges'}.
              </small>
            )}
            <small>
              Input and output reported for {tokens} of {entries.length} attempts.
              {local && ' Offline execution has no provider charge.'}
              {subscription && ' Subscription usage does not establish API funds.'}
            </small>
          </section>
        )
      })}
    </details>
  )
}
