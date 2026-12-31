import { useState } from 'react'
import type { Context } from './App'
import type { BoardChanges } from './BoardDrafts'
import { BoardFields, fieldChanges, invalidFields, taskFields } from './BoardFields'
import { BoardExport, BoardImport } from './BoardTransfer'
import { sourceKey, type Link, type Card, type Edit, type Submit } from './boardModel'

export const modes = {
  manual: 'Add task',
  checklist: 'Markdown',
  message: 'From chat',
  run: 'Unfinished runs',
  connector: 'Linked records',
  export: 'Export',
}
export type Mode = keyof typeof modes

export function BoardIntake({
  ctx,
  cards,
  links,
  chosen,
  stale,
  mode,
  submit,
  close,
  pending,
}: {
  ctx?: Context
  cards: Card[]
  links: Map<string, Link>
  chosen: Card[]
  stale: boolean
  mode: Mode
  submit: Submit
  close: () => void
  pending: BoardChanges
}) {
  const [query, search] = useState('')
  const current = pending.manual ?? { title: '', body: '', fields: taskFields() }
  const { title, body, fields } = current
  const [choices, pick] = useState<Record<string, 'keep' | 'proposed'>>({})
  const existing = new Set(cards.map(sourceKey))
  const options = [...links.values()]
    .reverse()
    .filter(
      (v) =>
        v.source === mode &&
        (mode !== 'run' || !['completed', 'cancelled', 'rejected', 'published'].includes(v.status)),
    )
  const edits: Edit[] = []
  if (mode === 'manual') {
    if (title.trim() && !invalidFields(fields))
      edits.push({ op: 'create', source: 'manual', title, body, ...fieldChanges(fields) })
  } else {
    for (const l of options)
      if (choices[l.id] === 'proposed' && l.available && !existing.has(l.source + '/' + l.id))
        edits.push({ op: 'create', source: l.source, reference: l.id, sourceVersion: l.version })
  }
  return (
    <section className="board-box" data-board-edit={mode === 'manual' ? true : undefined}>
      <div className="board-row">
        <strong>{modes[mode]}</strong>
        <span className="grow" />
        <button onClick={close}>Close</button>
      </div>
      {mode === 'manual' ? (
        <>
          <label>
            Task title
            <input maxLength={220} value={title} onChange={(e) => pending.create({ ...current, title: e.target.value })} />
          </label>
          <label>
            Details
            <textarea rows={3} value={body} onChange={(e) => pending.create({ ...current, body: e.target.value })} />
          </label>
          <BoardFields value={fields} change={(fields) => pending.create({ ...current, fields })} />
        </>
      ) : mode === 'export' ? (
        <BoardExport {...{ cards, chosen, stale }} />
      ) : mode === 'checklist' ? (
        <BoardImport {...{ cards, chosen, submit, close }} selectionStale={stale} />
      ) : (
        <>
          <small>
            Link existing records without copying their contents or updating the source.
          </small>
          {mode === 'connector' && ctx && (
            <button onClick={() => ctx.panel('connector')}>Open Connector</button>
          )}
          <input
            type="search"
            aria-label="Filter sources"
            placeholder="Filter sources"
            value={query}
            onChange={(e) => search(e.target.value)}
          />
          {!options.length && <p>No eligible sources here.</p>}
          <div className="board-options">
            {options
              .filter((l) => l.label.toLowerCase().includes(query.toLowerCase()))
              .map((l) => {
                const used = existing.has(l.source + '/' + l.id)
                return (
                  <label className="board-option" key={l.id}>
                    <input
                      disabled={!l.available || used}
                      type="checkbox"
                      checked={!used && l.available && choices[l.id] === 'proposed'}
                      onChange={(e) =>
                        pick({ ...choices, [l.id]: e.target.checked ? 'proposed' : 'keep' })
                      }
                    />
                    <span>
                      {l.label.slice(0, 240)}
                      <small>
                        {used ? 'Already linked' : l.available ? l.status : 'Refresh in Connector'}
                      </small>
                    </span>
                  </label>
                )
              })}
          </div>
        </>
      )}
      {mode !== 'export' && mode !== 'checklist' && (
        <button
          className="primary"
          disabled={!edits.length || edits.length > 100}
          onClick={async () => {
            if (await submit(edits, 'Saved ' + edits.length + ' to the board.')) {
              if (mode === 'manual') pending.discard('manual')
              close()
            }
          }}
        >
          {mode === 'manual' ? 'Save task' : 'Import ' + edits.length}
        </button>
      )}
    </section>
  )
}
