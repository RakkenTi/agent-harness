import { useState } from 'react'
import type { Context } from './App'
import { BoardVersion } from './BoardVersion'
import { type Card, type Checkpoint, type Submit } from './boardModel'
import { fieldTitles, prerequisiteError, type Field } from './boardMarkdown'

type Saved = Required<Pick<Checkpoint, 'name' | 'version' | 'snapshot'>> &
  Pick<Checkpoint, 'versionRef'>
type Props = { ctx?: Context; card: Card; cards: Card[]; submit: Submit }
const keys = Object.keys(fieldTitles) as Field[]
const label = (point: Checkpoint) => point.name + ' · v' + point.version

export function savedCheckpoints(card: Card) {
  return card.history
    .flatMap((h): Saved[] => {
      const c = h.checkpoint
      return (h.op === 'checkpoint' || h.op === 'revise') && c?.snapshot
        ? [{ ...c, snapshot: c.snapshot }]
        : []
    })
    .reverse()
}

export function CheckpointEvent({
  checkpoint,
  cards,
  select,
}: {
  checkpoint: Checkpoint
  cards: Card[]
  select: (card: Card) => void
}) {
  const origin = checkpoint.origin && cards.find((c) => c.id === checkpoint.origin)
  return (
    <div className="board-row">
      <small>
        {label(checkpoint)}
        {checkpoint.fields &&
          ' · ' + checkpoint.fields.map((field) => fieldTitles[field]).join(', ')}
      </small>
      {origin && <button onClick={() => select(origin)}>Open original · {origin.title}</button>}
    </div>
  )
}

export function BoardCheckpoints(props: Props) {
  const { card, submit } = props
  const [open, toggle] = useState(false)
  const [name, rename] = useState('')
  const [version, choose] = useState<number>()
  const saved = savedCheckpoints(card)
  const duplicate = saved.some((c) => c.name.toLowerCase() === name.trim().toLowerCase())
  const point = saved.find((c) => c.version === version) ?? saved[0]
  return (
    <>
      <button className="board-toggle" aria-expanded={open} onClick={() => toggle(!open)}>
        Checkpoints · {saved.length}
      </button>
      {open && (
        <div className="board-box">
          <small>
            Save this card’s text and prerequisites. Drafts, decisions and project files stay
            separate.
            {card.run && ' A current linked commit is bookmarked for comparison.'}
          </small>
          {saved.length < 24 ? (
            <>
              <label>
                Checkpoint name
                <input value={name} maxLength={80} onChange={(e) => rename(e.target.value)} />
              </label>
              {duplicate && <small>Choose a different checkpoint name.</small>}
              <button
                disabled={!name.trim() || duplicate}
                onClick={() =>
                  submit(
                    [
                      {
                        op: 'checkpoint',
                        entry: card.id,
                        version: card.version,
                        checkpointName: name.trim(),
                      },
                    ],
                    'Checkpoint saved.',
                  )
                }
              >
                Save checkpoint
              </button>
            </>
          ) : (
            <small>Retire one of the 24 checkpoints to save another.</small>
          )}
          {point && (
            <>
              <label>
                Saved checkpoint
                <select value={point.version} onChange={(e) => choose(Number(e.target.value))}>
                  {saved.map((c) => (
                    <option value={c.version} key={c.version}>
                      {label(c)}
                    </option>
                  ))}
                </select>
              </label>
              <Review key={point.version} {...props} point={point} saved={saved} />
            </>
          )}
        </div>
      )}
    </>
  )
}

function Review({
  ctx,
  card,
  cards,
  submit,
  point,
  saved,
}: Props & { point: Saved; saved: Saved[] }) {
  const [compare, compareTo] = useState(0)
  const [selected, pick] = useState<Field[]>([])
  const [title, name] = useState('')
  const [pending, preview] = useState<'restore' | 'branch' | 'retire'>()
  const other = saved.find((c) => c.version === compare)
  const baseline = other?.snapshot ?? card
  const changes = keys.filter(
    (key) => JSON.stringify(baseline[key] ?? '') !== JSON.stringify(point.snapshot[key]),
  )
  const canRestore = !other && card.status !== 'complete'
  const graph = new Map(cards.map((c) => [c.id, c.dependencies]))
  const names = new Map(cards.map((c) => [c.id, c.title]))
  if (selected.includes('dependencies') || pending === 'branch')
    graph.set(pending === 'branch' ? '@branch' : card.id, point.snapshot.dependencies)
  const error = pending === 'retire' ? undefined : prerequisiteError(graph)
  const target = { entry: card.id, version: card.version, checkpointVersion: point.version }
  function display(value: string | string[] | undefined) {
    if (Array.isArray(value))
      return value.map((id) => (names.get(id) ?? 'Missing') + ' · ' + id).join('\n') || 'None'
    return value || 'Empty'
  }
  return (
    <>
      {saved.length > 1 && (
        <label>
          Compare with
          <select
            value={compare}
            onChange={(e) => {
              compareTo(Number(e.target.value))
              pick([])
              preview(undefined)
            }}
          >
            <option value={0}>Current card · v{card.version}</option>
            {saved
              .filter((c) => c !== point)
              .map((c) => (
                <option key={c.version} value={c.version}>
                  {label(c)}
                </option>
              ))}
          </select>
        </label>
      )}
      <small>
        {changes.length ? changes.length + ' changed fields' : 'All fields match.'}
        {other
          ? ' Compare with the current card to restore fields.'
          : card.status === 'complete' && ' Reopen to restore fields.'}
      </small>
      {ctx && point.versionRef && !pending && (
        <BoardVersion ctx={ctx} card={card} version={point.versionRef} checkpoint />
      )}
      <div className="board-options">
        {keys.map((key) => (
          <div className="board-compare" key={key}>
            {canRestore && changes.includes(key) ? (
              <label className="board-option">
                <input
                  type="checkbox"
                  checked={selected.includes(key)}
                  onChange={(e) => {
                    preview(undefined)
                    pick(e.target.checked ? [...selected, key] : selected.filter((f) => f !== key))
                  }}
                />
                Restore {fieldTitles[key].toLowerCase()}
              </label>
            ) : (
              <strong>
                {fieldTitles[key]}
                {changes.includes(key) && ' · Changed'}
              </strong>
            )}
            <div className={changes.includes(key) ? 'board-fields' : undefined}>
              {changes.includes(key) && (
                <div>
                  <small>{other ? label(other) : 'Current · v' + card.version}</small>
                  <p>{display(baseline[key])}</p>
                </div>
              )}
              <div>
                <small>{changes.includes(key) ? label(point) : 'Unchanged'}</small>
                <p>{display(point.snapshot[key])}</p>
              </div>
            </div>
          </div>
        ))}
      </div>
      {!pending && (
        <div className="board-row">
          {canRestore && !!changes.length && (
            <button disabled={!selected.length || !!error} onClick={() => preview('restore')}>
              Review restore
            </button>
          )}
          <button
            onClick={() => {
              pick([])
              preview('branch')
            }}
          >
            Branch task
          </button>
          <button onClick={() => preview('retire')}>Retire checkpoint</button>
        </div>
      )}
      {error && <p role="alert">{error}</p>}
      {pending && (
        <div className="board-source">
          <strong>{label(point)}</strong>
          {pending === 'restore' && (
            <>
              <p>
                Restore {selected.map((key) => fieldTitles[key]).join(', ')} and move this card to
                Review. Other fields, source links, drafts and history stay in place.
              </p>
              <button
                className="primary"
                disabled={!!error}
                onClick={() =>
                  submit(
                    [{ op: 'restore', ...target, restoreFields: selected }],
                    'Selected fields restored for review.',
                  )
                }
              >
                Confirm restore
              </button>
            </>
          )}
          {pending === 'branch' && (
            <>
              <p>
                Copy all saved details and prerequisites into a new Backlog task. The original stays
                intact. No links, approvals or feedback carry over.
              </p>
              <label>
                New task title
                <input value={title} onChange={(e) => name(e.target.value)} maxLength={220} />
              </label>
              <button
                className="primary"
                disabled={!title.trim() || !!error}
                onClick={() =>
                  submit(
                    [{ op: 'branch', ...target, title: title.trim() }],
                    'Branch created in Backlog.',
                  )
                }
              >
                Create branch
              </button>
            </>
          )}
          {pending === 'retire' && (
            <>
              <p>
                Permanently remove the saved field values. The checkpoint name and its history
                remain.
              </p>
              <button onClick={() => submit([{ op: 'retire', ...target }], 'Checkpoint retired.')}>
                Confirm retirement
              </button>
            </>
          )}
          <button onClick={() => preview(undefined)}>Cancel</button>
        </div>
      )}
    </>
  )
}
