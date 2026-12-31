import { enabled } from './Plugins'
import { Artifact } from './Game'
import { useState } from 'react'
import { candidate, useReviewDraft } from './reviewDrafts'
import { ChevronRight, CheckCircle2 } from 'lucide-react'
import { forChat, type RecordRow, type Run, errorText, formatTime } from './model'
import type { Context } from './App'
import { assignedFiles, assessment, checks, checkTitle, inRun, inspectable, reuse } from './verificationState'
import './inspection.css'
import { Controls } from './Timeline'
import { cause, sanitized } from './Diagnostics'
import { title } from './swarm'
import { installed } from './usageAttribution'

export function verdictLabel(run: Run) {
  if (run.technical === 'superseded' || run.status === 'reopened') return 'Out of date'
  if (run.technical === 'failed') return 'Failed'
  if (run.status === 'blocked') return 'Blocked'
  if (run.status === 'ready_to_test') return 'Needs your review'
  if (run.technical === 'verified') return 'Passed'
  if (['cancelled', 'paused', 'interrupted'].includes(run.status)) return run.status
  return run.status === 'verifying' ? 'Checking' : 'Waiting'
}

function excerpt(value: unknown) {
  const text = sanitized(String(value ?? '')).trim()
  if (!text) return 'No result recorded.'
  if (/^(?:\{|\[\s*(?:\{|\d))/.test(text))
    return 'Structured measurements are available in the check details.'
  return text
    .split('\n')[0]
    .replace(/\b[\da-f]{32,}\b/gi, '[identifier]')
    .slice(0, 280)
}

function Expectation({ run, kind, optional }: { run: Run; kind: string; optional?: boolean }) {
  function reason() {
    if (run.options?.checks?.includes(kind)) return 'Requested for this run'
    if (kind === 'workspace') return 'Checks the combined project before integration'
    if (kind === 'ownership' || kind === 'diff') return 'Applies to proposed file changes'
    if (/^(runtime|build|dependencies)-/.test(kind)) return 'Covers project code or build inputs'
    if (kind.endsWith('-export')) return 'The source alone cannot demonstrate the finished output'
    return optional ? 'Additional observation' : 'Included in the verification plan'
  }
  return (
    <>
      <p>
        {optional ? 'Optional' : 'Required'} · {reason()}
      </p>
      <p>Expected · {checks[kind]?.[1] ?? 'Meet this project requirement.'}</p>
    </>
  )
}

function Measurement({ row }: { row: RecordRow }) {
  return (
    <details>
      <summary>Check details · revision {String(row.revision)}</summary>
      <pre>{sanitized(String(row.observed ?? ''))}</pre>
      <code>Environment {sanitized(String(row.environment ?? 'unknown'))}</code>
      <br />
      <code>Tree {sanitized(String(row.tree ?? 'unknown'))}</code>
      <br />
      <code>Dependencies {sanitized(String(row.fingerprint ?? 'unknown'))}</code>
    </details>
  )
}
function Result({
  ctx,
  run,
  focused,
  revision,
  visible,
  resume,
}: {
  ctx: Context
  run: Run
  focused: boolean
  revision: string
  visible: boolean
  resume: () => void
}) {
  const { state } = ctx
  const { feedback, paths, error, busy, clear: discard, update, submitting } = useReviewDraft(run, ctx.reviewDrafts)
  const choose = (paths: string[]) => update({ paths })
  const pending = !!feedback || !!paths.length
  const reminder = pending || busy ? (
    <aside className="row" aria-busy={busy}>
      <button data-pending-review disabled={busy} onClick={resume}>
        {busy ? 'Submitting feedback' : 'Return to unsent feedback'} · Turn {run.turn ?? '—'} · Revision {run.revision}
      </button>
      {!busy && <button onClick={discard}>Discard unsent feedback</button>}
    </aside>
  ) : null
  if (!visible) return reminder
  const source = state.chats.find((c) => c.id === run.chat)
  const result = assessment(state, run)
  const { workers, decision, blocked, failed } = result
  const matches = (row: RecordRow) => !revision || String(row.revision) === revision
  const records = result.records.filter(matches)
  const reviews = result.reviews.filter(matches)
  if (revision && revision !== String(run.revision))
    return (
      <details className="result" open>
        <summary>
          <span>{run.objective.slice(0, 96)}</span>
          <small>Revision {revision} · Out of date</small>
        </summary>
        <p>Archived evidence only. Select revision {run.revision} to see the current result.</p>
        {reminder}
        {records.map((row) => (
          <details key={row.id}>
            <summary>
              {checkTitle(String(row.kind))} · {row.at ? formatTime(row.at) : 'Time unknown'}
            </summary>
            <p>Observed · {excerpt(row.observed)}</p>
            <Measurement row={row} />
          </details>
        ))}
        {reviews.map((review) => (
          <p key={review.id}>
            Independent review ·{' '}
            {sanitized(String(review.observations ?? 'No observations recorded.'))}
          </p>
        ))}
      </details>
    )
  const link = focused && ctx.selection?.run === run.id ? ctx.selection : undefined
  const linkedRecord = link?.evidence && records.find(e => e.id === link.evidence)
  const archivedLink = !!link?.evidence && !revision && (!linkedRecord || !result.current(linkedRecord))
  const sourceCurrent =
    source &&
    source.branch === run.branch &&
    source.project === run.project &&
    !source.archived &&
    (!ctx.project || ctx.project.permission === run.permission)
  const waiting =
    run.status === 'ready_to_test' &&
    run.user === 'required' &&
    !!run.commit &&
    run.technical === 'verified' &&
    !decision &&
    !!sourceCurrent && !archivedLink
  const order = (a: { id: string }, b: { id: string }) =>
    Number(b.id === link?.task) - Number(a.id === link?.task)
  const readOnly =
    !run.editing &&
    !run.commit &&
    !workers.length &&
    !result.verifier &&
    !result.records.length &&
    !result.reviews.length &&
    run.status === 'completed'
  const reviewBlocked = run.status === 'ready_to_test' && !decision && !waiting
  const label = readOnly
    ? 'Not applicable'
    : (decision ?? (reviewBlocked ? 'Blocked' : verdictLabel(run)))
  const attention = failed ?? blocked
  const pendingBlocked =
    run.status === 'blocked' || decision === 'Blocked' || result.verifier?.status === 'blocked'
  const belongs = inRun(run)
  function automaticStatus() {
    if (decision === 'Out of date') return decision
    if (failed) return 'Failed'
    if (blocked || (result.unresolved.length && pendingBlocked)) return 'Blocked'
    if (result.required.size && !result.unresolved.length) return 'Passed'
    return run.status === 'verifying' ? 'Checking' : 'Waiting'
  }
  const stops = state.tasks.filter(
    (t) => belongs(t) && ['blocked', 'interrupted'].includes(t.status),
  )
  const step =
    stops.find((t) => t.id === attention?.task) ??
    stops.find((t) => t.id === link?.task) ??
    stops[0]
  const explanation = step && cause(step.reason || run.reason || '')
  const note = readOnly
    ? 'No files were changed. No checks were required.'
    : attention
      ? checkTitle(String(attention.kind)) +
        ' · ' +
        (failed
          ? 'The result did not meet the requirement. Inspect the failed check.'
          : 'The check could not be confirmed. Inspect the missing evidence or tool setup.')
      : decision === 'Out of date'
        ? 'Inspect the latest revision before deciding.'
        : decision === 'Blocked'
          ? 'The current evidence does not establish acceptance. Inspect the checks and review.'
          : waiting
            ? 'Review the delivered files and decide whether they meet your request.'
            : reviewBlocked
              ? 'This review is unavailable. Check the original conversation, access and applied revision.'
              : sanitized(run.reason)
  const outputs = [...new Set(workers.flatMap((worker) => worker.paths ?? []))]
  const showFiles = enabled(ctx.project, 'files')
  const inventory = new Set(showFiles ? workers.flatMap(assignedFiles) : [])
  const delivered = new Map(
    (showFiles && !decision ? installed(run, [...inventory]) : []).map(item => [item.path, item.digest]),
  )
  // Mentions are navigation hints. Only the installation receipt establishes delivery.
  const mentions = new Map<string, RecordRow[]>()
  if (showFiles) {
    for (const row of result.active) {
      const observation = sanitized(String(row.observed ?? ''))
      const tokens: string[] = []
      const plain = observation.replace(/(["`'])([^"`'\r\n]+)\1/g, (_, _quote, path) => {
        tokens.push(path)
        return ' '
      })
      tokens.push(...plain.split(/[\s"'(),;]+/))
      for (const path of new Set(tokens.map(t => t.replace(/[.:]$/, '')))) {
        if (!inventory.has(path)) continue
        const list = mentions.get(path) ?? []
        list.push(row)
        mentions.set(path, list)
      }
    }
  }
  const overLimit = new TextEncoder().encode(feedback.trim()).length > 10000
  const reportable =
    !!sourceCurrent &&
    !archivedLink &&
    !decision &&
    !!run.commit &&
    run.technical === 'verified' &&
    !run.writerChange &&
    (waiting || run.status === 'completed')
  async function verdict(value: 'accept' | 'changes' | 'regression') {
    if (!source || !sourceCurrent || decision || busy || overLimit) return
    if (value === 'regression' ? !reportable : !waiting) return
    if (value === 'accept' && paths.length) return
    if (value !== 'accept' && !feedback.trim()) return
    const finish = submitting()
    try {
      const r = await ctx.act(
        {
          kind: 'feedback',
          run: run.id,
          revision: run.revision,
          verdict: value,
          text: feedback,
          paths,
        },
        forChat(source),
      )
      if (finish() && value !== 'accept') ctx.navigate({ ...forChat(source), expected: r.revision })
    } catch (e) {
      finish(errorText(e))
    }
  }
  return (
    <details className="result" open={focused || undefined}>
      <summary>
        <span>{run.objective.slice(0, 96)}</span>
        <small>{label}</small>
      </summary>
      <p>{note}</p>
      {archivedLink && <p role="status">
        The linked evidence is missing or out of date. Choose revision {run.revision} to review the current result.
      </p>}
      {step && run.status !== 'reopened' && (
        <section className="recovery-plan">
          <strong>
            {title(step)} · {explanation?.[0] || 'Step stopped'}
          </strong>
          {step.reason && <p>{sanitized(step.reason).slice(0, 300)}</p>}
          {!!explanation && <p>{explanation[1]}</p>}
          <div className="actions">
            <button onClick={() => ctx.follow(run.id, 'diagnostics', { task: step.id })}>
              Inspect blocker
            </button>
            {step.role === 'coordinator' && (
              <button onClick={() => ctx.panel('git')}>Inspect Git changes</button>
            )}
            <button onClick={() => ctx.follow(run.id, 'usage')}>Review usage</button>
          </div>
        </section>
      )}
      {!readOnly && (
        <p>
          {result.required.size} required checks · {result.unresolved.length} unresolved ·{' '}
          {new Set(result.active.filter((e) => e.optional === true && !result.required.has(String(e.kind))).map((e) => e.kind)).size}{' '}
          optional
        </p>
      )}
      {run.commit && (
        <p>
          Changes applied to the project
          {label === 'Out of date' ? ' on a previous revision' : ''}.
        </p>
      )}
      {!run.commit && workers.length > 0 && (
        <p>Delivery has not been confirmed. Worker files stay isolated until integration.</p>
      )}
      {result.pending.map((k) => (
        <details key={k}>
          <summary>
            {checkTitle(k)} ·{' '}
            {decision === 'Out of date' ? decision : pendingBlocked ? 'Blocked' : 'Waiting'}
          </summary>
          <Expectation run={run} kind={k} />
          <p>No current evidence is available for this check.</p>
        </details>
      ))}
      {showFiles && outputs.length > 0 && (
        <p>
          Assigned paths · {outputs.length}
          {run.commit && !decision && ' · Verified file receipts · ' + delivered.size}
        </p>
      )}
      {showFiles &&
        [...workers].sort(order).map((t) => (
          <section
            key={t.id ?? t.paths.join()}
            className={'output-list' + (t.id && t.id === link?.task ? ' inspection-focus' : '')}
          >
            <strong>
              {t.specialty || 'Requested files'} ·{' '}
              {t.status === 'completed' ? 'Prepared' : (t.status ?? 'Assigned')}
            </strong>
            {t.id && (
              <div className="actions">
                <button onClick={() => ctx.follow(run.id, 'activity', { task: t.id })}>
                  Inspect worker
                </button>
                <button onClick={() => ctx.follow(run.id, 'diagnostics', { task: t.id })}>
                  Open Diagnostics
                </button>
              </div>
            )}
            {assignedFiles(t).map((p) => {
              const digest = delivered.get(p)
              const named = mentions.get(p) ?? []
              return (
                <div key={p}>
                  <code>{p}</code>{' '}
                  <small>
                    {decision === 'Out of date' ? 'Out of date' :
                      digest ? 'Verified at integration' :
                      t.patch?.touched?.some(file => file.startsWith(p + '/')) ? 'Assigned folder' :
                      run.commit ? 'No confirmed file receipt' :
                      t.patch?.touched?.includes(p) ? 'Collected in isolation' : 'Awaiting collection'}
                  </small>
                  {digest && <details>
                    <summary>File receipt</summary>
                    <code>SHA-256 · {digest}</code>
                    <small>Recorded when installed. The file may have changed since then.</small>
                  </details>}
                  {named.map(e => (
                    <button key={e.id} onClick={() => ctx.follow(run.id, 'check', {
                      task:t.id, evidence:e.id,
                    })}>
                      Mentioned in {checkTitle(String(e.kind))} · {result.status(e)}
                    </button>
                  ))}
                </div>
              )
            })}
            {t.id && !run.commit && t.tree && (
              <button onClick={() => ctx.follow(run.id, 'activity', { task: t.id })}>
                View isolated files
              </button>
            )}
            {t.criteria?.map((c) => (
              <p key={c}>Expected · {c}</p>
            ))}
          </section>
        ))}
      {sourceCurrent && ctx.askSide && <button onClick={() => ctx.askSide?.(run.id)}>Ask about this result</button>}
      <div className="row">
        <small>
          {formatTime(run.at)} · Plan v{run.revision}
        </small>
        {source && sourceCurrent && (
          <button onClick={() => ctx.navigate(forChat(source))}>
            Open chat
            <ChevronRight />
          </button>
        )}
      </div>
      {!readOnly && (
        <div className="check-stages">
          <div>
            <small>Automatic checks</small>
            <strong>{automaticStatus()}</strong>
          </div>
          <div>
            <small>Independent review</small>
            <strong>{result.review}</strong>
          </div>
          <div>
            <small>Integration</small>
            <strong>
              {run.status === 'reopened' || run.technical === 'superseded'
                ? 'Out of date'
                : run.commit
                  ? 'Applied to project'
                  : workers.some((t) => t.tree)
                    ? 'Still isolated'
                    : 'Waiting'}
            </strong>
            {run.commit && <code>{run.commit.slice(0, 10)}</code>}
          </div>
          {(waiting || run.user === 'accepted') && (
            <div>
              <small>Your review</small>
              <strong>
                {waiting ? 'Needs your review' : decision ? 'Out of date' : 'Accepted'}
              </strong>
            </div>
          )}
          {ctx.project?.connector &&
            enabled(ctx.project, 'connector') &&
            run.writing &&
            run.writing !== 'none' && (
              <div>
                Writing · {run.writing}
                <button onClick={() => ctx.panel('connector')}>Review writing</button>
              </div>
            )}
          {run.publication && run.publication !== 'none' && (
            <div>
              Publishing · {run.publication}
              <button onClick={() => ctx.panel('publish')}>Review publishing separately</button>
            </div>
          )}
        </div>
      )}
      {sourceCurrent && !archivedLink && decision !== 'Out of date' && <Controls ctx={ctx} run={run} />}
      {records
        .slice()
        .sort((a, b) => Number(b.id === link?.evidence) - Number(a.id === link?.evidence))
        .map((e) => {
          const kind = String(e.kind)
          const status = result.status(e)
          const selected = link?.evidence === e.id
          const taskId = typeof e.task === 'string' ? e.task : undefined
          const findAttempt = (id: unknown) => taskId && typeof id === 'string'
            ? (state.attempts ?? []).find(a => inRun(run)(a) && a.task === taskId && a.id === id)?.id
            : undefined
          const attemptId = findAttempt(e.attempt)
          const reusedBy = e.lastReuseAttempt !== e.attempt && findAttempt(e.lastReuseAttempt)
          const detail = { task: taskId, ...(attemptId ? { attempt: attemptId } : {}) }
          const paths =
            result.current(e) && enabled(ctx.project, 'files')
              ? [...inventory]
              : []
          const affected = paths.filter((p) => mentions.get(p)?.includes(e))
          return (
            <details
              key={e.id}
              open={selected || e === attention || undefined}
              className={selected ? 'inspection-focus' : ''}
            >
              <summary>
                {checkTitle(kind)} · {status}{' '}
                <small>{e.at ? formatTime(e.at) : 'Time unknown'}</small>
              </summary>
              <Expectation run={run} kind={kind} optional={e.optional === true && !result.required.has(kind)} />
              <p>
                Source ·{' '}
                {e.capture
                  ? 'Scene capture'
                  : e.assetProof
                    ? 'Deliverable inspection'
                    : 'Supervisor check'}{' '}
                · Environment · {e.environment ? excerpt(e.environment) : 'Unavailable'}
              </p>
              {paths.length > 0 && (
                <p>
                  {affected.length ? 'Named in report' : 'Candidate files'} ·{' '}
                  {(affected.length ? affected : paths).join(', ')}
                </p>
              )}
              {status === 'Blocked' && e.status === 'passed' && (
                <p>Cannot confirm the recorded pass. {result.evidenceGap(e)}</p>
              )}
              <p>Observed · {excerpt(e.observed)}</p>
              {e.reason != null && <p>{excerpt(e.reason)}</p>}
              <p>{sanitized(reuse(e, result.records))}</p>
              {reusedBy && <small>Original measurement</small>}
              <div className="actions">
                {attemptId && <button onClick={() => ctx.follow(run.id, 'activity', detail)}>
                  Inspect check attempt
                </button>}
                <button
                  onClick={() =>
                    ctx.follow(run.id, 'diagnostics', {
                      ...detail,
                      evidence: e.id,
                    })
                  }
                >
                  Check in Diagnostics
                </button>
                {result.current(e) && sourceCurrent && ctx.askSide && (
                  <button
                    onClick={() =>
                      ctx.askSide?.(
                        run.id,
                        typeof e.task === 'string' ? e.task : undefined,
                        undefined,
                        { evidence: e.id, ...(attemptId ? { attempt: attemptId } : {}) },
                      )
                    }
                  >
                    Ask about this check
                  </button>
                )}
              </div>
              {typeof e.lastReuseAt === 'number' && <small>Last reused · {formatTime(e.lastReuseAt)}</small>}
              {reusedBy && (
                <div className="actions">
                  {selected && link?.attempt === reusedBy && <small>Selected reuse attempt</small>}
                  <button onClick={() => ctx.follow(run.id, 'activity', { task: taskId, attempt: reusedBy })}>
                    Inspect reuse attempt
                  </button>
                  <button onClick={() => ctx.follow(run.id, 'diagnostics', { task: taskId, attempt: reusedBy })}>
                    Reuse in Diagnostics
                  </button>
                  {result.current(e) && sourceCurrent && ctx.askSide && (
                    <button onClick={() => ctx.askSide?.(run.id, taskId, undefined, { attempt: reusedBy })}>
                      Ask about reuse
                    </button>
                  )}
                </div>
              )}
              <Measurement row={e} />
              {Array.isArray(e.artifacts) &&
                e.artifacts.map((a) => <Artifact key={String(a)} ctx={ctx} id={String(a)} />)}
            </details>
          )
        })}
      {reviews.map((v) => (
        <details key={v.id}>
          <summary>
            Independent review ·{' '}
            {!result.current(v) || v.status !== 'current'
              ? 'Out of date'
              : !result.independent(v)
                ? 'Reviewer independence unconfirmed'
                : result.review}
          </summary>
          <p>{sanitized(String(v.observations ?? 'No observations available'))}</p>
          {Array.isArray(v.criterionReviews) &&
            v.criterionReviews.map((item, i) => (
              <p key={i}>
                {sanitized(String(item?.criterion ?? 'Criterion'))} ·{' '}
                {item?.passed === true ? 'Reported pass' : 'Unconfirmed'} ·{' '}
                {sanitized(String(item?.path ?? ''))} · {excerpt(item?.observed)}
              </p>
            ))}
          {Array.isArray(v.issues) ? (
            v.issues.map((item, i) => (
              <p key={i}>
                {sanitized(
                  typeof item === 'string'
                    ? item
                    : [
                        item?.path,
                        item?.title,
                        item?.message,
                        item?.reason,
                        item?.description,
                        item?.issue,
                      ]
                        .filter(Boolean)
                        .join(' · ') || JSON.stringify(item),
                )}
              </p>
            ))
          ) : (
            <p>{sanitized(String(v.issues ?? ''))}</p>
          )}
          <details>
            <summary>Reviewed version</summary>
            <code>{String(v.tree)}</code>
            <p>Reviewer · {String(v.critic ?? 'Unknown')}</p>
          </details>
        </details>
      ))}
      {state.approvals.filter(inRun(run)).map((v) => (
        <p key={v.id}>
          {v.operation === 'playtest' && !enabled(ctx.project,'godot')
            ? 'Result feedback' : String(v.operation)} · {String(v.source)} · {String(v.status)}
        </p>
      ))}
      {state.effects.filter(inRun(run)).map((v) => (
        <p key={v.id}>
          {String(v.kind)} · {String(v.status)} {sanitized(String(v.reason ?? ''))}
        </p>
      ))}
      {run.recovery && (
        <p>
          {run.reverse ? 'Reversal of' : 'Repair for'}{' '}
          <code>{run.recovery.commit.slice(0, 10)}</code> · {run.recovery.paths.length} selected
          file(s)
        </p>
      )}
      {!waiting && !reportable && (pending || busy) && (
        <section className="stack" aria-busy={busy}>
          <p>Review is unavailable. Copy your notes or discard them before closing this panel.</p>
          <textarea aria-label="Unsent feedback" readOnly data-pending-review value={feedback} />
          {paths.length > 0 && <small>{paths.join(', ')}</small>}
          {archivedLink && <button onClick={resume}>Return to current revision</button>}
          <button disabled={busy} onClick={discard}>Discard unsent feedback</button>
        </section>
      )}
      {(waiting || reportable) && (
        <section className="stack" aria-busy={busy}>
          {waiting && (
            <>
              <h3>Does the result meet your request?</h3>
              <p>
                Accept result records feedback for this tested revision. It starts no model work,
                changes no files and grants no publishing approval.
              </p>
              <p>
                Request changes queues model work. Repairs must pass the affected checks and
                independent review before integration under the existing project settings.
              </p>
            </>
          )}
          {!waiting && <h3>Report regression</h3>}
          <label htmlFor={'review-' + run.id}>
            Which output needs attention? What did you expect?
          </label>
          <textarea
            id={'review-' + run.id}
            data-review-feedback
            data-pending-review={pending || undefined}
            rows={3}
            disabled={busy}
            aria-label={waiting ? 'Result feedback' : 'Regression report'}
            value={feedback}
            placeholder={
              waiting
                ? 'Which output should change and what did you expect?'
                : 'Which output broke? What did you expect and how can it be reproduced?'
            }
            onChange={(e) => update({ feedback: e.target.value })}
          />
          {pending && (
            <div className="row">
              <small>Feedback stays in this window until you send or discard it, the result changes or access ends.</small>
              <button disabled={busy} onClick={discard}>Discard unsent feedback</button>
            </div>
          )}
          {overLimit && <p role="alert">Shorten feedback to 10,000 bytes or less.</p>}
          {outputs.length > 0 && (
            <details>
              <summary>Affected files · {paths.length || 'all'}</summary>
              <p>
                Choose assignments for repairs. Leaving every box clear includes all assignments.
              </p>
              {outputs.map((p) => (
                <label key={p}>
                  <input
                    type="checkbox"
                    disabled={busy}
                    checked={paths.includes(p)}
                    onChange={(e) =>
                      choose(e.target.checked ? [...paths, p] : paths.filter((s) => s !== p))
                    }
                  />
                  {p}
                </label>
              ))}
            </details>
          )}
          {!!paths.length && (
            <section aria-label="Repair scope">
              <strong>Repair only · {paths.length} of {outputs.length} assigned paths</strong>
              <p>{paths.join(', ')}</p>
              <small>The revised result needs fresh review. Unselected paths are outside the edit scope.
                {waiting && ' Acceptance covers the entire result. Clear this selection before accepting.'}</small>
              <button disabled={busy} onClick={() => choose([])}>Clear repair selection</button>
            </section>
          )}
          {waiting && (
            <div className="actions">
              <button
                className="primary"
                disabled={busy || overLimit || !!paths.length}
                onClick={() => verdict('accept')}
              >
                <CheckCircle2 />
                Accept result
              </button>
              <button
                disabled={busy || overLimit || !feedback.trim()}
                onClick={() => verdict('changes')}
              >
                Request changes
              </button>
            </div>
          )}
          {reportable && (!waiting || feedback.trim()) && (
            <details>
              <summary>
                {waiting ? 'Report regression · ' : ''}Repair a regression in{' '}
                {run.commit?.slice(0, 10)}
              </summary>
              <p>
                This starts model work to repair the defect. If two distinct repairs fail checks or
                independent review, prepare a new commit that reverses the selected changes. With no
                selection this covers all assigned files changed in this commit.
              </p>
              <p>
                The reversal must pass verification and independent review. A push follows the
                project's existing policy. Publication stays separate.
              </p>
              <button
                disabled={busy || overLimit || !feedback.trim()}
                onClick={() => verdict('regression')}
              >
                Repair, then revert if needed
              </button>
            </details>
          )}
        </section>
      )}
      {error && (
        <p className="warning" role="alert">
          {error}
        </p>
      )}
    </details>
  )
}
export function Verification({ ctx, runs }: { ctx: Context; runs: Run[] }) {
  const [chat, setChat] = useState('')
  const [only, setOnly] = useState('')
  const [revision, setRevision] = useState('')
  const [unresolved, limit] = useState(false)
  const allowed = inspectable(ctx.state, ctx.project)
  const eligible = runs.filter(
    (r) =>
      allowed(r) &&
      (r.technical !== 'pending' ||
        r.editing ||
        r.status === 'completed' ||
        ctx.state.tasks.some((t) => inRun(r)(t) && t.role === 'verification')),
  )
  const target = only || ctx.selection?.run
  const byId = new Map(eligible.map((r) => [r.id, r]))
  const revisions = new Set(eligible.map((r) => r.revision))
  const archived = new Set<string>()
  for (const row of [...ctx.state.evidence, ...ctx.state.reviews]) {
    const run = byId.get(row.run ?? '')
    if (
      !run ||
      !inRun(run)(row) ||
      typeof row.revision !== 'number' ||
      row.revision >= run.revision
    )
      continue
    revisions.add(row.revision)
    if (String(row.revision) === revision) archived.add(run.id)
  }
  function needsAttention(run: Run) {
    if (archived.has(run.id) || run.technical === 'failed' ||
      !['completed', 'cancelled'].includes(run.status)) return true
    const result = assessment(ctx.state, run)
    return !!result.decision || !!result.unresolved.length
  }
  const applicable = eligible.filter(
    (r) =>
      (!target || target === r.id) &&
      (!chat || r.chat === chat) &&
      (!revision || String(r.revision) === revision || archived.has(r.id)) &&
      (!unresolved || needsAttention(r)),
  )
  const visible = new Set(applicable.map(r => r.id))
  return (
    <div className="verification-view">
      <section className="verification-intro">
        <h3>What was checked?{ctx.project?.name && ' · ' + ctx.project.name}</h3>
        <div className="inspection-filters">
          <select
            aria-label="Verification conversation"
            value={chat}
            onChange={(e) => setChat(e.target.value)}
          >
            <option value="">All conversations</option>
            {ctx.state.chats
              .filter((c) => eligible.some((r) => r.chat === c.id))
              .map((c) => (
                <option key={c.id} value={c.id}>
                  {c.title}
                </option>
              ))}
          </select>
          <select
            aria-label="Verification run"
            value={target ?? ''}
            onChange={(e) => {
              setOnly(e.target.value)
              if (!e.target.value && ctx.selection?.run) ctx.panel('check')
            }}
          >
            <option value="">All runs</option>
            {eligible.map((r) => (
              <option key={r.id} value={r.id}>
                Turn {r.turn ?? '—'} · {formatTime(r.at)}
              </option>
            ))}
          </select>
          <select
            aria-label="Verification revision"
            value={revision}
            onChange={(e) => setRevision(e.target.value)}
          >
            <option value="">All revisions</option>
            {[...revisions]
              .sort((a, b) => b - a)
              .map((n) => (
                <option value={n} key={n}>
                  Revision {n}
                </option>
              ))}
          </select>
          <label>
            <input type="checkbox" checked={unresolved} onChange={(e) => limit(e.target.checked)} />{' '}
            Unresolved only
          </label>
        </div>
        <p>
          Review the requested files, automatic checks and independent feedback for each change.
        </p>
        <details>
          <summary>How verification works</summary>
          <p>
            Workers prepare a change in isolation. The supervisor checks the files against the
            request. A separate reviewer inspects the tested version before integration. Changes to
            the files or test conditions can make an older result out of date.
          </p>
          <p>
            For creative work, you may also need to judge how it looks or sounds. Accepting a result
            records your decision for that version. Publishing needs separate approval.
          </p>
        </details>
      </section>
      {enabled(ctx.project, 'godot') &&
        applicable.some(
          (r) =>
            !archived.has(r.id) &&
            (r.editing || ctx.state.evidence.some((e) => inRun(r)(e) && e.capture)),
        ) && (
          <div className="row">
            <button onClick={() => ctx.panel('game')}>Run Godot scene</button>
            <button onClick={() => ctx.panel('evidence')}>View captures</button>
          </div>
        )}
      {eligible.map((r) => (
        <Result
          key={candidate(r)}
          ctx={ctx}
          run={r}
          revision={revision}
          visible={visible.has(r.id)}
          focused={target === r.id}
          resume={() => {
            setChat(r.chat)
            setOnly(r.id)
            setRevision(String(r.revision))
            limit(false)
          }}
        />
      ))}
      {!applicable.length && (
        <div>
          {eligible.length
            ? 'No matching results. Check the filters.'
            : 'No results yet. Editing tasks will appear here when their checks begin.'}
          {!!eligible.length && (
            <button
              onClick={() => {
                setChat('')
                setOnly('')
                setRevision('')
                limit(false)
                if (ctx.selection?.run) ctx.panel('check')
              }}
            >
              Clear filters
            </button>
          )}
        </div>
      )}
    </div>
  )
}
