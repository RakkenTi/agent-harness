import { useEffect, useRef, useState } from 'react'
import { checks, compareSamples, correctionBrief, outcomes, rerunPlan, sameScenario } from './playtest'
import type { Check, Measurement, PlaytestPlan, PlaytestReport } from './playtest'

type Review = { file?: File; notes: { time?: number; text: string }[] }
type Props = {
  report: PlaytestReport
  reports: PlaytestReport[]
  origin: string
  disabled: boolean
  prepare: (plan: PlaytestPlan) => void
  insert?: (brief: string) => void
}
const number = new Intl.NumberFormat(undefined, { maximumFractionDigits: 3 })
const metricNames: Record<string, string> = {
  memory: 'Process memory',
  instances: 'Instances',
  received: 'Incoming data',
  sent: 'Outgoing data',
  luaHeap: 'Luau heap',
  moving: 'Moving physics components',
  physicsReceived: 'Incoming physics',
  physicsSent: 'Outgoing physics',
  physics: 'Physics step',
  scheduler: 'Scheduler',
  frame: 'Render frame',
  drawCalls: 'Scene draw calls',
  triangles: 'Scene triangles',
}
function metricName(row: Measurement) {
  return row.metric.startsWith('phase.')
    ? checks[row.metric.slice(6) as Check] + ' elapsed'
    : metricNames[row.metric]
}
function unit(row: Measurement) {
  return ' ' + row.unit
}
function change(row: Measurement, difference?: number) {
  return difference === undefined ? '—' : (difference > 0 ? '+' : '') + number.format(difference) + unit(row)
}
const time = (ms: number) => number.format(ms / 1000) + ' s'
function PlayerMedia({
  review,
  title,
  video,
}: {
  review?: Review
  title: string
  video?: React.RefObject<HTMLVideoElement | null>
}) {
  const file = review?.file
  const [link, setLink] = useState('')
  useEffect(() => {
    if (!file) {
      setLink('')
      return
    }
    const source = URL.createObjectURL(file)
    setLink(source)
    return () => URL.revokeObjectURL(source)
  }, [file])
  if (!file || !link) return null
  return (
    <figure>
      {file.type.startsWith('image/') ? (
        <img src={link} alt={title + ' playtest screenshot'} />
      ) : (
        <video
          ref={video}
          aria-label={title + ' playtest clip'}
          controls
          muted
          preload="metadata"
          src={link}
        />
      )}
      <figcaption>
        {title} · {file.name}
      </figcaption>
    </figure>
  )
}

function ReviewMedia({
  review,
  before,
  update,
}: {
  review: Review
  before?: Review
  update: (value: Review) => void
}) {
  const [draft, setDraft] = useState('')
  const [error, setError] = useState('')
  const video = useRef<HTMLVideoElement>(null)
  const file = review.file
  return (
    <details>
      <summary>Review a screenshot or clip · {review.notes.length} notes</summary>
      <p className="rb-note">
        Choose a local PNG, JPEG, WebP, MP4 or WebM up to 64 MiB. Pause a clip to mark a moment. Files and
        notes stay in this panel until it closes.
      </p>
      <label>
        Local capture
        <input
          type="file"
          accept="image/png,image/jpeg,image/webp,video/mp4,video/webm"
          disabled={!!file}
          onChange={(event) => {
            const selected = event.target.files?.[0]
            event.target.value = ''
            if (!selected) return
            if (
              !['image/png', 'image/jpeg', 'image/webp', 'video/mp4', 'video/webm'].includes(selected.type) ||
              !selected.size ||
              selected.size > 64 * 1024 * 1024
            ) {
              setError('Choose a supported local capture up to 64 MiB.')
              return
            }
            setError('')
            update({ ...review, file: selected })
          }}
        />
      </label>
      {error && (
        <p role="alert" className="rb-error">
          {error}
        </p>
      )}
      <div className="pt-media">
        <PlayerMedia review={before} title="Before" />
        <PlayerMedia review={review} title="Current" video={video} />
      </div>
      {file && (
        <button type="button" onClick={() => update({ notes: review.notes.map(({ text }) => ({ text })) })}>
          Remove capture and timestamps
        </button>
      )}
      <label>
        Observed issue or suggested correction
        <textarea value={draft} maxLength={600} onChange={(event) => setDraft(event.target.value)} rows={2} />
      </label>
      <button
        type="button"
        disabled={!draft.trim() || review.notes.length >= 12}
        onClick={() => {
          const player = video.current
          const at = player && Number.isFinite(player.currentTime) ? player.currentTime : undefined
          update({ ...review, notes: [...review.notes, { time: at, text: draft.trim() }] })
          setDraft('')
        }}
      >
        Add review note
      </button>
      {review.notes.map((note, index) => (
        <p key={index}>
          {note.time !== undefined && (
            <button
              type="button"
              onClick={() => {
                if (video.current) {
                  video.current.pause()
                  video.current.currentTime = note.time!
                }
              }}
            >
              {time(note.time * 1000)}
            </button>
          )}{' '}
          {note.text}{' '}
          <button
            type="button"
            aria-label={'Remove note ' + (index + 1)}
            onClick={() => update({ ...review, notes: review.notes.filter((_, n) => n !== index) })}
          >
            Remove
          </button>
        </p>
      ))}
      {before?.notes.map((note, index) => (
        <p key={'prior' + index}>
          <strong>Before</strong> {note.time !== undefined ? time(note.time * 1000) + ' · ' : ''}
          {note.text}
        </p>
      ))}
    </details>
  )
}
function Measurements({ report, before }: { report: PlaytestReport; before?: PlaytestReport }) {
  const samples = compareSamples(before, report)
  const [actor, setActor] = useState('Server')
  const [fps, setFps] = useState(60)
  const actors = [...new Set(samples.map((s) => s.actor))].sort()
  const shown = actors.includes(actor) ? actor : actors[0]
  const rows = samples.filter((v) => v.actor === shown).sort((a, b) => a.metric.localeCompare(b.metric))
  const spans = rows.filter((s) => s.metric.startsWith('phase.')).sort((a, b) => b.peak - a.peak)
  const frame = rows.find((s) => s.metric === 'frame')
  return (
    <details>
      <summary>Performance · {actors.length} sources</summary>
      {!samples.length ? (
        <p>No local performance samples were reported.</p>
      ) : (
        <>
          <label>
            Measurement source
            <select value={shown} onChange={(event) => setActor(event.target.value)}>
              {actors.map((source) => (
                <option key={source}>{source}</option>
              ))}
            </select>
          </label>
          {!!spans.length && (
            <p>
              Longest observed step · {metricName(spans[0])} · {number.format(spans[0].peak)} ms
            </p>
          )}
          {frame && (
            <>
              <label>
                Frame rate goal
                <select value={fps} onChange={(e) => setFps(Number(e.target.value))}>
                  {[30, 60, 120].map((value) => (
                    <option key={value} value={value}>
                      {value} FPS
                    </option>
                  ))}
                </select>
              </label>
              <p className="rb-note">
                Peak frame · {number.format(frame.peak)} ms · budget {number.format(1000 / fps)} ms.
                {frame.peak > 1000 / fps
                  ? ' Check draw calls, triangle counts and a Studio MicroProfiler capture at the same viewpoint.'
                  : ' Sampled frames were within budget.'}
              </p>
            </>
          )}
          <p className="rb-note">
            Elapsed phase time includes waits. Compare the same machine and workload. Traffic includes all
            network data.
          </p>
          {before && report.request.checks.join(',') !== before.request.checks.join(',') && (
            <p className="rb-note">
              These runs used different checks. Workload differences can change performance.
            </p>
          )}
          <div className="pt-table" tabIndex={0}>
            <table aria-label="Performance samples">
              <thead>
                <tr>
                  <th>Metric</th>
                  <th>Mean</th>
                  <th>Peak</th>
                  <th>Samples</th>
                  {before && (
                    <>
                      <th>Prior mean</th>
                      <th>Mean change</th>
                      <th>Prior peak</th>
                      <th>Peak change</th>
                    </>
                  )}
                </tr>
              </thead>
              <tbody>
                {rows.map((row) => (
                  <tr key={row.metric}>
                    <th>{metricName(row)}</th>
                    <td>
                      {number.format(row.average)}
                      {unit(row)}
                    </td>
                    <td>
                      {number.format(row.peak)}
                      {unit(row)}
                    </td>
                    <td>{row.count}</td>
                    {before && (
                      <>
                        <td>{row.prior ? number.format(row.prior.average) + unit(row) : '—'}</td>
                        <td>{change(row, row.delta)}</td>
                        <td>{row.prior ? number.format(row.prior.peak) + unit(row) : '—'}</td>
                        <td>{change(row, row.peakDelta)}</td>
                      </>
                    )}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
      {report.limitations.map((line, i) => (
        <p className="rb-note" key={i}>
          {line}
        </p>
      ))}
    </details>
  )
}
function Inspection({
  report,
  reports,
  origin,
  prepare,
  disabled,
  reviews,
  update,
  insert,
}: Props & { reviews: Map<string, Review>; update: (value: Review) => void }) {
  const rows = outcomes(report)
  const failures = rows.filter((v) => v.result === 'fail')
  const affected = new Set(
    report.assertions
      .filter((r) => (r.check === 'movement' || r.check === 'combat') && r.result !== 'pass')
      .map((r) => r.actor),
  )
  const slowest = report.samples
    .filter((s) => s.metric === 'frame' && affected.has(s.actor))
    .sort((a, b) => b.peak - a.peak)[0]
  const [chosen, select] = useState<Check[]>(() =>
    (failures.length ? failures : rows.filter((v) => v.result !== 'pass')).map((v) => v.check),
  )
  const [approved, approve] = useState(false)
  const [brief, setBrief] = useState('')
  const compatible = reports.filter((v) => v.id !== report.id && sameScenario(v.request, report.request))
  const [baseline, compare] = useState(
    () => compatible.find((v) => v.id === report.request.baselineId)?.id ?? '',
  )
  const before = compatible.find((v) => v.id === baseline)
  const old = before ? outcomes(before) : []
  const duplicate =
    report.request.mode === 'demo' && report.request.demoFault && failures.some((f) => f.check === 'rewards')
  const includesLeave =
    chosen.includes('rewards') && report.request.checks.some((k) => k === 'leave' || k === 'reconnect')
  return (
    <div className="pt-inspection">
      <div className="pt-summary">
        <strong>{rows.filter((r) => r.result === 'pass').length} passed</strong>
        <span>{failures.length} failed</span>
        <span>
          {rows.filter((r) => r.result === 'unavailable' || r.result === 'not run').length} incomplete
        </span>
      </div>
      <p className="rb-note">
        {origin} · {report.request.mode === 'demo' ? 'Signal Relay' : 'Game adapters'} ·{' '}
        {report.request.players} players · seed {report.request.seed} · {time(report.elapsedMs)}
      </p>
      {slowest && (
        <p className="rb-note">
          Longest sampled frame among clients with input issues · {slowest.actor} ·{' '}
          {number.format(slowest.peak)} ms. Samples include startup. Rerun the affected checks with Profile to
          see whether the delay repeats.
        </p>
      )}
      {compatible.length > 0 && (
        <label>
          Compare with a prior run
          <select value={before?.id ?? ''} onChange={(e) => compare(e.target.value)}>
            <option value="">No comparison</option>
            {compatible.map((r) => (
              <option value={r.id} key={r.id}>
                {r.id}
              </option>
            ))}
          </select>
        </label>
      )}
      {report.request.baselineId && !compatible.some((r) => r.id === report.request.baselineId) && (
        <p className="rb-note">
          Baseline unavailable. Compare runs with the same scenario, player count and seed.
        </p>
      )}
      {rows.map((group) => (
        <details
          key={group.check}
          open={group.result === 'fail'}
          className={'pt-result pt-' + group.result.replace(' ', '-')}
        >
          <summary>
            {checks[group.check]} ·{' '}
            {before ? (old.find((v) => v.check === group.check)?.result ?? 'not run') + ' → ' : ''}
            {group.result}
          </summary>
          {!group.rows.length && <p>Studio stopped before returning this check.</p>}
          {group.rows.map((a, i) => (
            <div className="pt-observation" key={i}>
              <small>
                {a.actor} · {time(a.ms)} · {a.result}
              </small>
              <span>
                <b>Expected</b> {a.expected}
              </span>
              <span>
                <b>Observed</b> {a.observed}
              </span>
            </div>
          ))}
        </details>
      ))}
      {before && old.some((a) => !rows.some((b) => b.check === a.check)) && (
        <p className="rb-note">
          Not repeated ·{' '}
          {old
            .filter((a) => !rows.some((b) => b.check === a.check))
            .map((a) => checks[a.check])
            .join(', ')}
        </p>
      )}
      <Measurements report={report} before={before} />
      <ReviewMedia
        review={reviews.get(report.id) ?? { notes: [] }}
        before={before && reviews.get(before.id)}
        update={update}
      />
      <fieldset disabled={disabled} className="pt-planning">
        <legend>Review and rerun</legend>
        {!!failures.length && !brief && (
          <button type="button" onClick={() => setBrief(correctionBrief(report))}>
            Prepare correction brief
          </button>
        )}
        {brief && (
          <>
            <p className="rb-note">
              Only failed check names and standard guidance appear here. Review the draft before sharing. No
              changes have been made.
            </p>
            <label>
              Correction brief
              <textarea rows={6} readOnly value={brief} onFocus={(e) => e.target.select()} />
            </label>
            <div className="rb-actions">
              {insert && (
                <button
                  type="button"
                  onClick={() => {
                    insert(brief)
                    setBrief('')
                  }}
                >
                  Insert in chat
                </button>
              )}
              <button type="button" onClick={() => setBrief('')}>
                Dismiss brief
              </button>
            </div>
          </>
        )}
        {duplicate ? (
          <>
            <p>
              Settlement ran twice. The demo correction ignores a second claim while keeping departed players
              ineligible.
            </p>
            <label className="pt-toggle">
              <input type="checkbox" checked={approved} onChange={(e) => approve(e.target.checked)} />
              Use the one-payout correction in the next demo
            </label>
          </>
        ) : report.request.mode === 'instrumented' ? (
          <p className="rb-note">
            Review and apply game changes in the local Studio copy first. A rerun sends only the selected test
            settings.
          </p>
        ) : null}
        <div className="pt-checks">
          {rows.map(({ check }) => (
            <label key={check} className="pt-toggle">
              <input
                type="checkbox"
                checked={chosen.includes(check)}
                onChange={(e) =>
                  select(e.target.checked ? [...chosen, check] : chosen.filter((v) => v !== check))
                }
              />{' '}
              {checks[check]}
            </label>
          ))}
        </div>
        {includesLeave && (
          <p className="rb-note">The rewards check also repeats the original departure conditions.</p>
        )}
        <button
          type="button"
          disabled={!chosen.length || (approved && !chosen.includes('rewards'))}
          onClick={() => prepare(rerunPlan(report, chosen, approved, crypto.randomUUID()))}
        >
          {approved ? 'Prepare corrected rerun' : 'Prepare selected rerun'}
        </button>
      </fieldset>
    </div>
  )
}
export function PlaytestResults(props: Props) {
  const [reviews, setReviews] = useState<Map<string, Review>>(new Map())
  useEffect(() => {
    setReviews((previous) => {
      const retained = new Map([...previous].filter(([id]) => props.reports.some((r) => r.id === id)))
      return retained.size === previous.size ? previous : retained
    })
  }, [props.reports])
  return (
    <Inspection
      key={props.report.id}
      {...props}
      reviews={reviews}
      update={(value) => setReviews((previous) => new Map(previous).set(props.report.id, value))}
    />
  )
}
