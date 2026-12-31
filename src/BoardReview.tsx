import { useState, type ReactNode } from 'react'
import { formatTime } from './model'
import { savedCheckpoints } from './BoardCheckpoints'
import {
  actions,
  lanes,
  pendingRevision,
  revisionText,
  type Card,
  type DraftDecision,
  type Edit,
} from './boardModel'
import type { Graph } from './boardDependencies'

type Rows = { cards: Card[]; names: Map<string, string>; graph: Graph }

export function RevisionRequests({
  cards,
  names,
  graph,
  select,
}: Rows & { select: (cards: Card[], preview?: boolean) => void }) {
  const batches = new Map<string, { at: number; items: Card[] }>()
  let count = 0
  for (const card of cards) {
    const request = pendingRevision(card)
    if (!request) continue
    const group = batches.get(request.batch) ?? { at: request.at, items: [] }
    group.items.push(card)
    batches.set(request.batch, group)
    count++
  }
  if (!count) return null
  return (
    <details className="board-box">
      <summary>Revision requests · {count}</summary>
      <small>
        Visible requests grouped by review. Select ready items to prepare one chat draft. Moving a
        card out of Backlog removes it from this list.
      </small>
      <div className="board-options">
        {[...batches]
          .sort((a, b) => b[1].at - a[1].at)
          .map(([id, { at, items }]) => {
            const ready = items.filter((c) => graph.ready.has(c.id))
            return (
              <section className="board-event" key={id}>
                <div className="board-row">
                  <strong>
                    {formatTime(at)} · Batch {id.slice(0, 8)}
                  </strong>
                  <button disabled={!ready.length} onClick={() => select(ready)}>
                    Select ready revisions · {ready.length}
                  </button>
                  {!!ready.length && (
                    <button onClick={() => select(ready, true)}>Preview ready draft</button>
                  )}
                </div>
                {items.map((c) => (
                  <div key={c.id}>
                    <button onClick={() => select([c])}>{names.get(c.id)}</button>
                    <small>
                      {graph.why(c) || 'Ready'} · {pendingRevision(c)?.note}
                    </small>
                  </div>
                ))}
              </section>
            )
          })}
      </div>
    </details>
  )
}

// Follow-up comments belong to this preview only. Never append them to the
// saved draft or implicitly include earlier reviews or another source version.
export function RevisionDraft({
  cards,
  names,
  graph,
  notes,
  shared,
  fits,
  insert,
  draftActions,
}: Rows & {
  notes: Record<string, string>
  shared: string
  fits?: (text: string) => boolean
  insert: (text: string) => void
  draftActions?: (items: { card: Card; text: string }[]) => ReactNode
}) {
  const [included, include] = useState<Record<string, boolean>>({})
  const feedback = { ...notes }
  const comments = cards.flatMap((card) => {
    const request = pendingRevision(card)
    if (!request) return []
    const options = card.history
      .filter(
        (h) =>
          h.op === 'annotate' &&
          h.note &&
          h.version > request.version &&
          (h.sourceRun == null || h.sourceRun === card.run) &&
          h.sourceVersion === card.sourceVersion,
      )
      .map((h) => ({ key: JSON.stringify([card.id, h.version]), card, text: h.note }))
    const chosen = options.filter((item) => included[item.key]).map((item) => item.text)
    if (chosen.length)
      feedback[card.id] = [...chosen, notes[card.id] ?? card.draft].filter(Boolean).join('\n')
    return options
  })
  const combined = revisionText(cards, feedback, shared, graph.ready)
  if (!combined) return null
  const tooLong = fits ? !fits(combined) : combined.length > 24000
  return (
    <div className="board-source">
      {!!comments.length && (
        <details>
          <summary>
            Include follow-up notes · {comments.filter((c) => included[c.key]).length} of{' '}
            {comments.length}
          </summary>
          {comments.map((item) => (
            <label className="board-option" key={item.key}>
              <input
                type="checkbox"
                checked={!!included[item.key]}
                onChange={(e) => include({ ...included, [item.key]: e.target.checked })}
              />
              {names.get(item.card.id)} · {item.text}
            </label>
          ))}
        </details>
      )}
      <textarea rows={6} readOnly aria-label="Revision draft" value={combined} />
      <small>Appends to the current chat draft. Nothing is sent.</small>
      <button disabled={tooLong} onClick={() => insert(combined)}>
        Add to composer
      </button>
      {tooLong && <small>Choose a smaller batch.</small>}
      {draftActions?.(
        cards.map((card) => ({
          card,
          text: revisionText([card], feedback, shared, graph.ready),
        })),
      )}
    </div>
  )
}

const decisions = {
  approve: 'Approve',
  revise: 'Request revision',
  reject: 'Reject',
  annotate: 'Annotate',
}
type Decision = DraftDecision | ''

export function SavedReviews({
  cards,
  names,
  resume,
}: Pick<Rows, 'cards' | 'names'> & {
  resume: (cards: Card[]) => void
}) {
  const groups = new Map<string, Card[]>()
  for (const card of cards) {
    const draft = card.draftReview
    if (!draft || draft.version !== card.version || card.decision === 'approve') continue
    const group = groups.get(draft.batch) ?? []
    group.push(card)
    groups.set(draft.batch, group)
  }
  if (!groups.size) return null
  return (
    <details className="board-box">
      <summary>Saved reviews · {groups.size}</summary>
      <small>
        Proposals only. Resume to check the current prerequisites and confirm each decision.
      </small>
      <div className="board-options">
        {[...groups].map(([batch, group]) => {
          const first = group[0]
          const total = first.draftReview!.count
          return (
            <section key={batch} className="board-event">
              <strong>
                {formatTime(first.at)} · {group.length} of {total} saved choices
              </strong>
              {group.length < total && (
                <small>Some cards changed. Their proposals were removed.</small>
              )}
              {group.map((c) => (
                <small key={c.id}>
                  {names.get(c.id)} · {decisions[c.draftReview!.decision]}
                </small>
              ))}
              <button onClick={() => resume(group)}>Resume review · {group.length}</button>
            </section>
          )
        })}
      </div>
    </details>
  )
}

export function BoardReview({
  cards,
  names,
  graph,
  notes,
  write,
  submit,
  resume,
  cancel,
}: Rows & {
  notes: Record<string, string>
  write: (id: string, value: string) => void
  submit: (items: Edit[]) => void
  resume?: boolean
  cancel: () => void
}) {
  const [choices, choose] = useState<Record<string, Decision>>(() =>
    resume ? Object.fromEntries(cards.map((c) => [c.id, c.draftReview?.decision ?? ''])) : {},
  )
  const [bookmark, enableBookmark] = useState(false)
  const [name, rename] = useState('')
  const checkpointName = name.trim()
  const items: Edit[] = []
  const approving: Card[] = []
  const errors = new Map<string, string>()
  for (const card of cards) {
    const op = choices[card.id]
    if (!op) continue
    const note = (notes[card.id] ?? card.draft).trim()
    if (op === 'approve') approving.push(card)
    if ((op === 'revise' || op === 'annotate') && !note) errors.set(card.id, 'Add feedback first.')
    if (new TextEncoder().encode(note).length > 4000)
      errors.set(card.id, 'Limit feedback to 4,000 bytes.')
    if ((op === 'revise' || op === 'approve') && graph.changed.has(card.id))
      errors.set(card.id, 'Check the source revision first.')
    const saving = op === 'revise' && bookmark
    if (saving) {
      const saved = savedCheckpoints(card)
      if (saved.length >= 24) errors.set(card.id, 'Retire a checkpoint on this card first.')
      else if (saved.some((point) => point.name.toLowerCase() === checkpointName.toLowerCase()))
        errors.set(card.id, 'A checkpoint already uses this name.')
    }
    items.push({
      entry: card.id,
      version: card.version,
      op,
      note,
      ...(saving ? { checkpointName } : {}),
    })
  }
  const revisions = items.filter((item) => item.op === 'revise').length
  const blocked = approving.length > 0 && !graph.canApprove(approving)
  return (
    <section className="board-source" aria-label="Individual decisions">
      <strong>Individual decisions</strong>
      <small>
        Only chosen decisions and their notes will be saved. Shared feedback stays separate.
        Revision requests return to Backlog and wait for approved prerequisites. Nothing starts
        automatically.
      </small>
      <div className="board-options">
        {cards.map((c) => (
          <div key={c.id} className="board-event">
            <div className="board-row">
              <strong>{names.get(c.id)}</strong>
              <small>{actions[c.decision] || lanes[c.status]}</small>
              {c.decision !== 'approve' && (
                <select
                  aria-label={'Decision for ' + names.get(c.id)}
                  value={choices[c.id] ?? ''}
                  onChange={(e) => choose({ ...choices, [c.id]: e.target.value as Decision })}
                >
                  <option value="">Keep unchanged</option>
                  {c.status === 'review' && <option value="approve">{decisions.approve}</option>}
                  {(c.status === 'review' ||
                    c.decision === 'reject' ||
                    (c.status === 'working' && c.decision === 'incomplete')) && (
                    <option value="revise">{decisions.revise}</option>
                  )}
                  {c.status !== 'complete' && <option value="reject">{decisions.reject}</option>}
                  <option value="annotate">{decisions.annotate}</option>
                </select>
              )}
            </div>
            {choices[c.id] && (
              <textarea
                aria-label={'Feedback for ' + names.get(c.id)}
                data-board-note
                rows={2}
                value={notes[c.id] ?? c.draft}
                onChange={(e) => write(c.id, e.target.value)}
              />
            )}
            {errors.has(c.id) && <small className="warning">{errors.get(c.id)}</small>}
          </div>
        ))}
      </div>
      {revisions > 0 && (
        <>
          <label className="board-option">
            <input
              type="checkbox"
              checked={bookmark}
              onChange={(e) => enableBookmark(e.target.checked)}
            />
            Save a checkpoint on each revision request · {revisions}
          </label>
          {bookmark && (
            <>
              <label>
                Revision checkpoint name
                <input value={name} maxLength={80} onChange={(e) => rename(e.target.value)} />
              </label>
              <small>
                Save the current card fields and prerequisites before moving to Backlog. Open
                Checkpoints on a card to compare or restore selected fields. Files stay unchanged.
              </small>
            </>
          )}
        </>
      )}
      {blocked && (
        <p>
          Approvals require current sources and approved prerequisites in this batch or earlier.
        </p>
      )}
      <div className="board-row">
        <button onClick={cancel}>Cancel decisions</button>
        <button
          disabled={
            !items.length ||
            (bookmark && !!revisions) ||
            items.some((i) => new TextEncoder().encode(i.note ?? '').length > 4000)
          }
          onClick={() =>
            submit(
              items.map(({ entry, version, op, note }) => ({
                entry,
                version,
                op: 'draft',
                draftDecision: op as DraftDecision,
                note,
              })),
            )
          }
        >
          Save review for later
        </button>
        <button
          className="primary"
          disabled={
            !items.length ||
            blocked ||
            errors.size > 0 ||
            (revisions > 0 && bookmark && !checkpointName)
          }
          onClick={() => submit(items)}
        >
          Save decisions · {items.length}
        </button>
      </div>
      <small>
        Saving for later replaces the selected cards’ draft choices and notes. No decisions are
        applied. {bookmark && !!revisions && 'Uncheck the checkpoint option to save a draft.'}
      </small>
    </section>
  )
}
