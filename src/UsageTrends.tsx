import type { Context } from './App'
import type { Attempt } from './model'
import { displayCredits, estimate, summarize } from './usage'
import { comparisons, contextChanges, freshThreadReads, repeatedFailure, type Assignment } from './usageAttribution'
import { tokenReport } from './UsageBreakdown'
import { elapsed } from './swarm'

export function RunUsage({ rows, follow }: { rows: Assignment[]; follow?: Context['follow'] }) {
  const runs = new Map<string, Assignment[]>()
  for (const row of rows) {
    if (!row.run) continue
    const group = runs.get(row.run.id) ?? []
    group.push(row)
    runs.set(row.run.id, group)
  }
  if (!runs.size || (rows.length === 1 && !rows[0].run?.side)) return null
  return (
    <details>
      <summary>Effort by run · {runs.size}</summary>
      <small>
        Selected records only, including rejected and cancelled work. Shared outputs count once per
        assignment.
      </small>
      {[...runs].map(([id, items]) => {
        const run = items[0].run!
        const all = summarize(items.flatMap((r) => r.list))
        const direct = items.filter((r) => r.direct)
        const shared = items.filter((r) => r.outputs.length && !r.direct)
        const other = items.filter((r) => !r.outputs.length)
        return (
          <section className="usage-row" key={id}>
            <strong>
              {run.side ? 'Side chat' : 'Turn'} {run.turn} · {run.status} · {estimate(all)}
            </strong>
            <small>{[run.technical, run.user, tokenReport(all)].filter(Boolean).join(' · ')}</small>
            {(
              [
                ['Direct outputs', direct],
                ['Shared groups', shared],
                ['Other work', other],
              ] as const
            )
              .filter(([, group]) => group.length)
              .map(([name, group]) => (
                <span key={name}>
                  {name} · {group.length} · {estimate(summarize(group.flatMap((r) => r.list)))}
                </span>
              ))}
            {follow && <button onClick={() => follow(id, 'activity')}>Inspect run</button>}
          </section>
        )
      })}
    </details>
  )
}

export function Deliverable({ row, follow }: { row: Assignment; follow?: Context['follow'] }) {
  const { run, task, historical, files, reassigned, outputs, direct } = row
  const paths = reassigned ? [...new Set([...historical, ...files])] : files
  if (!run || !outputs.length)
    return (
      <>
        <span>
          {reassigned
            ? 'Shared across assignments · ' + paths.join(', ')
            : paths.length
              ? 'Collected changes · ' + paths.join(', ')
              : 'Shared work · no collected file attributed'}
        </span>
        {run?.technical === 'verified' &&
          task?.status === 'completed' &&
          !!files.length &&
          !reassigned && (
            <small>
              Verified output group · {files.length} {files.length === 1 ? 'file' : 'files'} touched
              · Installed paths unconfirmed
            </small>
          )}
      </>
    )
  return (
    <details>
      <summary>
        {direct
          ? 'Direct verified output · ' + outputs[0].path
          : 'Shared verified group · ' +
            outputs.length +
            (outputs.length === 1 ? ' output' : ' outputs')}
      </summary>
      <small>
        {direct
          ? 'The worker estimate covers this file, including retries.'
          : 'One assignment estimate covers the group. Individual file costs are unknown.'}
      </small>
      {outputs.map(({ path, digest, from }) => (
        <div key={path}>
          {path} · SHA-256 {digest}
          {from && <small>Exact content match · {from} → {path} · One removal and one addition</small>}
        </div>
      ))}
      {reassigned && <small>Shared across assignments · {paths.join(', ')}</small>}
      {files.length !== outputs.length && <small>All touched paths · {files.join(', ')}</small>}
      <small>
        Commit {run.commit} · Tested tree {run.testedTree} · User review {run.user || 'unknown'}
      </small>
      {follow && <button onClick={() => follow(run.id, 'review')}>Review committed changes</button>}
    </details>
  )
}

export function Investigation({
  rows,
  follow,
}: {
  rows: Assignment[]
  follow?: Context['follow']
}) {
  const suspect = rows.flatMap((r) => r.failedRepeats)
  const failed = rows.flatMap((r) => r.failed)
  const reused = rows.filter((r) => r.reused && r.outputs.length)
  const waits = rows.flatMap((r) => r.waits)
  const rereads = rows.flatMap(freshThreadReads)
  if (!failed.length && !suspect.length && !waits.length && !reused.length && !rereads.length) return null
  const cost = summarize(suspect)
  return (
    <details>
      <summary>Review effort · {failed.length} failed, blocked or interrupted attempts</summary>
      {!!rereads.length && (
        <section className="usage-row">
          <strong>Matching read results in fresh editing threads</strong>
          <small>
            Recent commands in the same checkout and app session only. Rechecking inputs may be
            necessary. Token savings are unknown.
          </small>
          {rereads.map(({ attempt: a, calls, bytes }) => {
            const label = a.role + ' · ' + calls + (calls === 1 ? ' matching read · ' : ' matching reads · ') + bytes.toLocaleString() + ' bytes'
            return follow ? (
              <button
                key={a.id}
                onClick={() => follow(a.run, 'activity', { task: a.task, attempt: a.id })}
              >
                Inspect {label}
              </button>
            ) : (
              <small key={a.id}>{label}</small>
            )
          })}
        </section>
      )}
      {!!waits.length && (
        <p>
          Recorded allowance waits · {waits.length} ·{' '}
          {(waits.reduce((a, b) => a + b, 0) / 1000).toLocaleString()} worker-seconds before
          dispatch. Workers can wait in parallel.
        </p>
      )}
      {!!reused.length && (
        <p>
          Verified after local collection · {reused.length} assignments reused retained work.
          The collection itself required no model call.
        </p>
      )}
      {!!suspect.length && (
        <p>
          Check repeated failures first.{' '}
          {cost.credits != null && !cost.partial && !cost.live
            ? 'Affected attempts used ≈ ' +
              displayCredits(cost.credits) +
              ' equivalent credits in total. This includes useful work. The avoidable portion could be zero or any part of that total.'
            : 'The full cost of affected attempts is unknown.'}{' '}
          No savings can be confirmed without per-command usage.
        </p>
      )}
      {rows
        .filter((r) => r.failedRepeats.length || r.failed.length)
        .map((r) => {
          const affected = [...new Set([...r.failedRepeats, ...r.failed])]
          return (
            <section key={r.key} className="usage-row">
              <strong>
                {r.worker} · Turn {r.run?.turn ?? '—'}
              </strong>
              {r.retries.length > 0 && r.outputs.length > 0 && (
                <small>Verified output after retry · User review {r.run?.user || 'unknown'}</small>
              )}
              {affected.map((a) => {
                const tools = [
                  ...new Set(
                    a.tools?.recent.filter(repeatedFailure).map((t) =>
                      t.failureCategory ? t.tool + ' (' + t.failureCategory + ')' : t.tool,
                    ),
                  ),
                ]
                const label = [
                  a.status,
                  tools.length ? 'Repeated failures · ' + tools.join(', ') : '',
                  new Date(a.at).toLocaleTimeString(),
                ]
                  .filter(Boolean)
                  .join(' · ')
                return follow && r.run ? (
                  <button
                    key={a.id}
                    onClick={() => follow(r.run!.id, 'diagnostics', { task: r.id, attempt: a.id })}
                  >
                    Inspect {label}
                  </button>
                ) : (
                  <small key={a.id}>{label}</small>
                )
              })}
            </section>
          )
        })}
    </details>
  )
}

function repeats(a: Attempt) {
  return Object.values(a.tools?.groups ?? {}).reduce((sum, group) => sum + group[2], 0)
}
function span(ms: number) {
  return ms < 1000 ? ms.toLocaleString() + ' ms' : elapsed(ms)
}

function PerformanceHistory({ items, follow }: { items: Assignment[]; follow?: Context['follow'] }) {
  const attempts = items.flatMap((i) => i.modelSteps)
  const measured = attempts.flatMap((a) =>
    a.ended != null && a.ended >= a.at && Number.isSafeInteger(a.ended - a.at)
      ? [{ a, time: a.ended - a.at }]
      : [],
  ).sort((a, b) => b.time - a.time)
  const missing = attempts.length - measured.length
  if (!measured.length) return <small>Attempt durations unavailable.</small>
  return (
    <details>
      <summary>Inspect recorded time · Longest attempt {span(measured[0].time)}</summary>
      <small>
        Showing the {Math.min(8, measured.length)} longest measured attempts. {missing} without
        elapsed time. Tools can overlap and may include explicit waits and reported frame times.
      </small>
      {measured.slice(0, 8).map(({ a, time }) => {
        const t = a.tools?.timing
        const stats = summarize([a])
        const label = new Date(a.at).toLocaleString() + ' · ' + a.status + ' · ' + span(time)
        const load = a.workload
        return (
          <section key={a.id} className="usage-row">
            {follow ? (
              <button onClick={() => follow(a.run, 'activity', { task: a.task, attempt: a.id })}>
                Inspect {label}
              </button>
            ) : <strong>{label}</strong>}
            <small>{tokenReport(stats)} · {estimate(stats)}</small>
            {t && t.timed > 0 && (
              <small>
                Tool time excluding overlap · {span(t.busyMs)}
                {t.waitMs > 0 && ' · Explicit waits ' + span(t.waitMs)}
                {t.reportedFrames > 0 && ' · Blender ' + t.reportedFrames + ' saved frames in ' + span(t.reportedMs)}
                {t.untimed > 0 && ' · ' + t.untimed + ' untimed'}
              </small>
            )}
            {load && (
              <small>
                Last job sample
                {load.cpuMs != null && ' · CPU time ' + span(load.cpuMs)}
                {load.peakBytes != null && ' · Peak memory ' + Math.ceil(load.peakBytes / 1048576) + ' MiB'}
                {load.gpu != null && ' · GPU ' + Math.round(load.gpu) + '%'}
              </small>
            )}
            {t && t.waitMs > 0 && <small>Inspect the waiting command and its dependency before rerunning.</small>}
            {t && t.duplicateBytes > 0 && (
              <small>Review {t.duplicateBytes.toLocaleString()} bytes of matching read results for repeated inspection.</small>
            )}
          </section>
        )
      })}
    </details>
  )
}
export function Trends({ rows, follow }: { rows: Assignment[]; follow?: Context['follow'] }) {
  const comparable = comparisons(rows)
  if (!comparable.length) return null
  // Check ambiguity against all visible attempts before grouping. A pair
  // spanning two models, tools or outcomes cannot describe either group.
  const links = new Map(contextChanges(rows).map(pair => [pair.next.a, pair]))
  return (
    <details>
      <summary>Similar completed assignments</summary>
      <p>
        Standard credit equivalents include retries. Different file sizes and context affect usage.
        Technical verification and user review are separate.
      </p>
      {comparable.map(([key, { label, items }]) => {
        const sorted = items
          .flatMap(({ usage }) => (usage.credits == null || usage.partial ? [] : [usage.credits]))
          .sort((a, b) => a - b)
        const median =
          (sorted[Math.floor(sorted.length / 2)] + sorted[Math.floor((sorted.length - 1) / 2)]) / 2
        const steps = items.flatMap((t) => t.modelSteps)
        const coverage = steps.filter((a) => a.tools && !a.tools.truncated).length
        const members = new Set(steps)
        const deltas = steps.flatMap(a => {
          const pair = links.get(a)
          return pair && members.has(pair.prev.a) ? [pair.delta] : []
        }).sort((a, b) => a - b)
        const waits = items.flatMap(item => item.waits)
        const retryOutputs = items.filter(item => item.retries.length && item.outputs.length)
        const touched = items.map(item => item.files.length).sort((a,b) => a - b)
        return (
          <section className="usage-row" key={key}>
            <strong>{label}</strong>
            <small>
              {items[0].direct ? 'Per verified deliverable' : 'Per assignment'} · {sorted.length} of{' '}
              {items.length} estimates available
            </small>
            {sorted.length > 0 && (
              <span>
                Median {displayCredits(median)} · Range {displayCredits(sorted[0])}–
                {displayCredits(sorted.at(-1)!)} credits
              </span>
            )}
            <small>
              {steps.reduce((sum, a) => sum + repeats(a), 0)} recorded repeats · Tool records
              within capture limits {coverage} of {steps.length}
            </small>
            <small>
              {items.reduce((sum, item) => sum + item.failed.length, 0)} failed, blocked or interrupted
              attempts · {items.filter((item) => item.reused).length} with local recovery
            </small>
            <small>
              Touched paths per assignment · {touched[0]}–{touched.at(-1)} · Verified after retry · {retryOutputs.length}
            </small>
            <small>
              {waits.length
                ? 'Allowance waits · ' + waits.length + ' recorded · ' +
                  (waits.reduce((sum, n) => sum + n, 0) / 1000).toLocaleString() + ' worker-seconds'
                : 'No recorded allowance waits'}
            </small>
            <small>
              {deltas.length
                ? 'Context change · ' + deltas[0].toLocaleString() +
                  (deltas[0] === deltas.at(-1) ? '' : ' to ' + deltas.at(-1)!.toLocaleString()) +
                  ' tokens · Linked transitions ' +
                  deltas.length + ' across ' + steps.length + ' attempts'
                : 'Context change unavailable for this group'}
            </small>
            <PerformanceHistory items={items} follow={follow} />
          </section>
        )
      })}
    </details>
  )
}
