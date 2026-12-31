import { useState } from 'react'
import type { Attempt, State } from './model'
import { routeLabel } from './providerEvidence'
import { displayCredits, estimate, localStep, summarize, uniqueAttempts } from './usage'
import { usageForecast } from './usageForecast'
import { elapsed } from './swarm'

function span(ms: number) {
  return ms < 1000 ? ms.toLocaleString() + ' ms' : elapsed(ms)
}

function counter(value: number) {
  return Number.isSafeInteger(value) ? value.toLocaleString() : 'Unknown'
}

export function tokenReport(s: ReturnType<typeof summarize>) {
  if (!s.modelSteps) return 'Local only'
  if (!s.reported) return 'Tokens unreported'
  const coverage =
    s.reported === s.modelSteps ? '' : ' · ' + s.reported + ' of ' + s.modelSteps + ' attempts'
  return counter(s.total) + ' reported tokens' + coverage
}

export function UsageBreakdown({ attempts }: { attempts: Attempt[] }) {
  const groups = new Map<string, Attempt[]>()
  for (const a of uniqueAttempts(attempts)) {
    if (localStep(a)) continue
    const key = JSON.stringify([a.providerLane, routeLabel(a)])
    const list = groups.get(key) ?? []
    list.push(a)
    groups.set(key, list)
  }
  if (!groups.size) return null
  const note = (
    <small>
      Credits are Standard Astra equivalents. Provider charges, credit balances and remaining
      allowance cannot be inferred from tokens. See Providers → History for recorded costs.
    </small>
  )
  if (groups.size === 1) return note
  return (
    <details open>
      <summary>Usage by provider and model</summary>
      {[...groups].map(([key, list]) => {
        const s = summarize(list)
        return (
          <section key={key} className="usage-row">
            <strong>{routeLabel(list[0])}</strong>
            <span>
              {tokenReport(s)} · {estimate(s)}
            </span>
            {s.complete === list.length && (
              <small>
                {counter(s.fresh)} fresh input · {counter(s.cached)} cached input ·{' '}
                {counter(s.output)} output
              </small>
            )}
            {s.complete !== list.length && (
              <small>
                Breakdown unavailable for {list.length - s.complete} of {list.length} attempts.
              </small>
            )}
          </section>
        )
      })}
      {note}
    </details>
  )
}

export function Forecast({ attempts, state }: { attempts: Attempt[]; state: State }) {
  const [open, setOpen] = useState(false)
  const result = open ? usageForecast(state, attempts) : undefined
  return (
    <details onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary>Forecast from earlier work</summary>
      {open &&
        (result ? (
          <>
            <strong>Typical full task · {result.tokens.median.toLocaleString()} tokens</strong>
            <p>
              {result.count} earlier tasks · Observed range {counter(result.tokens.low)}–
              {counter(result.tokens.high)} tokens.
              {result.credits &&
                ' Median ≈ ' +
                  displayCredits(result.credits.median) +
                  ' Standard Astra credits (' +
                  displayCredits(result.credits.low) +
                  '–' +
                  displayCredits(result.credits.high) +
                  ').'}
            </p>
            <p>
              Earlier elapsed time · Median {span(result.elapsed.median)} · Range{' '}
              {span(result.elapsed.low)}–{span(result.elapsed.high)}. Includes time between retries
              on {result.retried} of {result.count} tasks.
            </p>
            <small>
              {result.credits
                ? 'Observed credit ranges can widen. No billing or completion time is guaranteed.'
                : 'Credit range unavailable for this route or incomplete billing evidence.'}
            </small>
            <small>
              Median of up to 20 completed assignments on this branch with matching role, work mode,
              file types and model route. Includes retries. File size, tools and context may put
              this task outside the range. This covers the full task including work already done.
            </small>
          </>
        ) : (
          <p>
            Insufficient comparable history. A forecast needs a stable assignment and at least three
            earlier tasks on this branch with matching work and confirmed usage.
          </p>
        ))}
    </details>
  )
}
