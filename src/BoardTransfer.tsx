import { useMemo, useRef, useState } from 'react'
import { actions, lanes, type Card, type Edit, type Submit } from './boardModel'
import {
  copyLane,
  defaultChoice,
  fieldTitles,
  importLimit,
  markdown,
  prepareImport,
  previewImport,
  type Choice,
  type Field,
  type ImportRow,
} from './boardMarkdown'

const revisions = (cards: Card[]) => cards.map((c) => c.id + '/' + c.version).join(',')
const size = (v: string) => new TextEncoder().encode(v).length

export function BoardExport({
  cards,
  chosen,
  stale,
}: {
  cards: Card[]
  chosen: Card[]
  stale: boolean
}) {
  if (stale) return <p role="alert">Selection changed. Review current versions before exporting.</p>
  const group = chosen.length ? chosen : cards
  const available = new Map(cards.map((c) => [c.id, c]))
  const included = new Set(group.map((c) => c.id))
  const expanded = [...group]
  for (const card of expanded) {
    for (const id of card.dependencies) {
      const dep = available.get(id)
      if (dep && !included.has(id)) {
        included.add(id)
        expanded.push(dep)
      }
    }
  }
  return (
    <ExportPreview
      key={group.length + ':' + revisions(expanded)}
      initial={group}
      expanded={expanded}
      selected={!!chosen.length}
    />
  )
}

function ExportPreview({
  initial,
  expanded,
  selected,
}: {
  initial: Card[]
  expanded: Card[]
  selected: boolean
}) {
  const [rich, include] = useState(false)
  const [dependencies, addDependencies] = useState(false)
  const [message, report] = useState('')
  const group = rich && dependencies ? expanded : initial
  const out = markdown(group, rich)
  const ids = new Set(group.map((c) => c.id))
  const missing = new Set(group.flatMap((c) => c.dependencies).filter((id) => !ids.has(id)))
  function download() {
    try {
      const link = document.createElement('a')
      const url = URL.createObjectURL(new Blob([out], { type: 'text/markdown;charset=utf-8' }))
      // Allow the WebView to consume the local URL after the click returns.
      setTimeout(() => URL.revokeObjectURL(url), 30000)
      link.href = url
      link.download = rich ? 'board.md' : 'checklist.md'
      link.click()
      report('Download requested. If your app blocks downloads, use Copy Markdown.')
    } catch {
      report('Download unavailable. Use Copy Markdown or select the export text.')
    }
  }
  return (
    <>
      <p>
        {selected ? group.length + ' cards in export' : 'All cards'} · Local titles, descriptions
        and version references. Linked content, feedback and drafts stay private.
      </p>
      <label className="board-option">
        <input
          type="checkbox"
          checked={rich}
          onChange={(e) => {
            include(e.target.checked)
            addDependencies(false)
            report('')
          }}
        />
        Include owner, requirements, acceptance criteria, prerequisites and review state
      </label>
      {rich && (
        <small>
          Keep the version tags and task blocks together. Review decisions are for reference only.
        </small>
      )}
      {rich && expanded.length > initial.length && (
        <label className="board-option">
          <input
            type="checkbox"
            checked={dependencies}
            onChange={(e) => {
              addDependencies(e.target.checked)
              report('')
            }}
          />
          Include prerequisite cards and their fields · {expanded.length - initial.length} more
        </label>
      )}
      {rich && missing.size > 0 && (
        <p role="alert">
          {missing.size} prerequisites outside the selection. Only their IDs are included.
        </p>
      )}
      {(group.length > 100 || size(out) > importLimit) && (
        <p role="alert">
          Select fewer cards to reimport in one batch. Each import supports 100 tasks and 256 KB.
        </p>
      )}
      <textarea
        aria-label="Markdown export"
        readOnly
        rows={8}
        value={out}
        onFocus={(e) => e.target.select()}
      />
      <div className="board-row">
        <button onClick={download} disabled={!out}>
          Download Markdown
        </button>
        <button
          disabled={!out}
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(out)
              report('Markdown copied.')
            } catch {
              report('Select the export text and copy it manually.')
            }
          }}
        >
          Copy Markdown
        </button>
      </div>
      {message && <p role="status">{message}</p>}
    </>
  )
}

function Comparison({
  row,
  choice,
  choose,
  labels,
}: {
  row: ImportRow
  choice: Choice
  choose: (choice: Choice) => void
  labels: Map<string, string>
}) {
  const { copy, current, changes } = row
  const selecting = (choice.mode === 'proposed' || choice.mode === 'merge') && !!current
  const selected = choice.fields ?? (choice.mode === 'merge' ? [] : changes)
  function display(card: Edit | Card, field: Field) {
    const value = card[field]
    if (Array.isArray(value))
      return value.map((id) => (labels.get(id) ?? 'Unknown') + ' · ' + id).join('\n') || 'None'
    return value || 'Empty'
  }
  const fields = (Object.keys(fieldTitles) as Field[]).filter((key) => copy[key] !== undefined)
  return (
    <details open={selecting}>
      <summary>{current ? 'Compare fields' : 'Preview fields'}</summary>
      {fields.map((field) => {
        const different = changes.includes(field)
        return (
          <div key={field} className="board-compare">
            {selecting && different ? (
              <label className="board-option">
                <input
                  type="checkbox"
                  checked={selected.includes(field)}
                  onChange={(e) =>
                    choose({
                      ...choice,
                      fields: e.target.checked
                        ? [...selected, field]
                        : selected.filter((f) => f !== field),
                    })
                  }
                />
                Use incoming {fieldTitles[field].toLowerCase()}
              </label>
            ) : (
              <strong>
                {fieldTitles[field]}
                {different && ' · Changed'}
              </strong>
            )}
            <div className={current ? 'board-fields' : undefined}>
              {current && (
                <div>
                  <small>Local · v{current.version}</small>
                  <p>{display(current, field)}</p>
                </div>
              )}
              <div>
                <small>Incoming</small>
                <p>{display(copy, field)}</p>
              </div>
            </div>
          </div>
        )
      })}
    </details>
  )
}

export function BoardImport({
  cards,
  chosen = [],
  selectionStale = false,
  submit,
  close,
}: {
  cards: Card[]
  chosen?: Card[]
  selectionStale?: boolean
  submit: Submit
  close: () => void
}) {
  const [body, write] = useState('')
  const [error, fail] = useState('')
  const [choices, pick] = useState<Record<number, Choice>>({})
  const [baseline, bind] = useState('')
  const [reading, setReading] = useState(false)
  const [scoped, restrict] = useState(false)
  const sequence = useRef(0)
  const stamp = (limited: boolean) => revisions(cards) + (limited ? '|' + revisions(chosen) : '')
  const current = stamp(scoped)
  const stale = !!body && baseline !== current
  const selectionBlocked = scoped && (!chosen.length || selectionStale)
  const all = useMemo(() => previewImport(body, cards), [body, cards])
  const rows = useMemo(() => {
    if (!scoped) return all
    const selected = new Set(chosen.map((c) => c.id))
    return all.filter((row) => row.current && selected.has(row.current.id))
  }, [scoped, chosen, all])
  const batch = useMemo(() => prepareImport(rows, choices, cards), [rows, choices, cards])
  const labels = new Map(rows.map((r) => [r.id ?? '', r.copy.title ?? '']))
  for (const c of cards) labels.set(c.id, c.title)
  const conflict = rows.some((_, i) => choices[i]?.mode === 'merge' && !choices[i]?.fields?.length)
  const invalid = rows.some((row) => row.invalid)
  const blocked =
    reading ||
    selectionBlocked ||
    stale ||
    !!error ||
    invalid ||
    rows.length > 100 ||
    !!batch.error ||
    conflict
  function input(text: string, problem = '') {
    sequence.current++
    setReading(false)
    if (size(text) > importLimit) problem = 'Import up to 256 KB at a time.'
    fail(problem)
    pick({})
    bind(current)
    write(problem ? '' : text)
  }
  async function read(file: File) {
    const token = ++sequence.current
    if (file.size > importLimit) return input('', 'Choose a file up to 256 KB.')
    setReading(true)
    try {
      const text = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer())
      if (token === sequence.current) input(text)
    } catch {
      if (token === sequence.current)
        input('', 'Unable to read this checklist. Choose a UTF-8 text file.')
    }
  }
  return (
    <>
      <label>
        Choose a Markdown file
        <input
          type="file"
          accept=".md,.markdown,.txt,text/markdown,text/plain"
          onChange={(e) => {
            const file = e.target.files?.[0]
            e.target.value = ''
            if (file) void read(file)
          }}
        />
      </label>
      <label>
        Paste a checklist
        <textarea
          value={body}
          rows={4}
          placeholder="- [ ] Check a result"
          onChange={(e) => input(e.target.value)}
        />
      </label>
      <small>
        Existing lanes, decisions and links stay local. Checked and closed copies enter Review.
        Importing never starts work or grants approval.
      </small>
      {(scoped || chosen.length > 0) && (
        <label className="board-option">
          <input
            type="checkbox"
            checked={scoped}
            disabled={reading || stale}
            onChange={(e) => {
              const limited = e.target.checked
              restrict(limited)
              bind(stamp(limited))
              // Removing a scope must never opt new tasks into an import.
              pick(Object.fromEntries(all.map((_, i) => [i, { mode: 'keep' }])))
            }}
          />
          Sync selected cards only · {chosen.length}
        </label>
      )}
      {selectionBlocked && <p role="alert">Select current cards before syncing.</p>}
      {scoped && body && !stale && (
        <small>
          {rows.length} matched · {all.length - rows.length} excluded. Only existing selected cards
          can change. No new cards or copies will be created.
        </small>
      )}
      {error && <p role="alert">{error}</p>}
      {body && !all.length && <p>No Markdown checklist items found.</p>}
      {stale && (
        <div className="board-source">
          <p role="alert">The board changed. Refresh the preview and select your changes again.</p>
          <button onClick={() => input(body)}>Refresh preview</button>
        </div>
      )}
      {rows.length > 100 && <p role="alert">Split this checklist into batches of 100 or fewer.</p>}
      {!stale && rows.length <= 100 && (
        <>
          {scoped && rows.some((row) => row.proposed?.op === 'edit') && !invalid && (
            <div className="board-row">
              <button
                onClick={() =>
                  pick(
                    Object.fromEntries(
                      rows.map((row, i) => [
                        i,
                        row.proposed?.op === 'edit' && choices[i]?.mode !== 'proposed'
                          ? { mode: 'proposed' }
                          : (choices[i] ?? { mode: 'keep' }),
                      ]),
                    ),
                  )
                }
              >
                Choose matching updates
              </button>
              <button onClick={() => pick({})}>Reset choices</button>
              <small>Check field changes below. Conflicts still need individual decisions.</small>
            </div>
          )}
          {!scoped && rows.some((row) => row.copy.imported) && !invalid && (
            <div className="board-row">
              <button
                onClick={() =>
                  pick(
                    Object.fromEntries(
                      rows.map((row, i) => [
                        i,
                        row.copy.imported ? { mode: 'copy' } : defaultChoice(row),
                      ]),
                    ),
                  )
                }
              >
                Copy all versioned tasks
              </button>
              <button onClick={() => pick({})}>Reset choices</button>
              <small>
                Copies use copied prerequisites first. Existing cards keep local references when
                available.
              </small>
            </div>
          )}
          <div className="board-options">
            {rows.map((row, i) => {
              const choice = choices[i] ?? defaultChoice(row)
              const choose = (v: Choice) => pick({ ...choices, [i]: v })
              const review = row.copy.imported
              return (
                <div className="board-import" key={i}>
                  <strong>{row.copy.title}</strong>
                  <small role={row.invalid ? 'alert' : undefined}>{row.reason}</small>
                  {review && (
                    <small>
                      Incoming · v{review.version} · {lanes[review.status]}
                      {review.decision && ' · ' + actions[review.decision]}
                      {row.current &&
                        ' / Local · ' +
                          lanes[row.current.status] +
                          (row.current.decision ? ' · ' + actions[row.current.decision] : '')}
                    </small>
                  )}
                  {!row.invalid && (
                    <>
                      <select
                        aria-label={'Import choice ' + (i + 1)}
                        value={choice.mode}
                        onChange={(e) => {
                          const mode = e.target.value as Choice['mode']
                          choose(mode === 'merge' ? { mode, fields: [] } : { mode })
                        }}
                      >
                        <option value="keep">Skip</option>
                        {row.proposed && (
                          <option value="proposed">
                            {row.proposed.op === 'create' ? 'Add task' : 'Choose updates'}
                          </option>
                        )}
                        {row.merge && <option value="merge">Resolve field conflicts</option>}
                        {!scoped && row.proposed?.op !== 'create' && (
                          <option value="copy">Add separate copy</option>
                        )}
                      </select>
                      {choice.mode === 'copy' && (
                        <small>New card · {lanes[copyLane(review, row.copy.checked)]}</small>
                      )}
                      {(row.current || review || row.copy.body) && (
                        <Comparison {...{ row, choice, choose, labels }} />
                      )}
                    </>
                  )}
                </div>
              )
            })}
          </div>
          {conflict && (
            <p role="alert">Choose which incoming fields to use or skip the conflict.</p>
          )}
          {batch.error && <p role="alert">{batch.error}</p>}
        </>
      )}
      <button
        className="primary"
        disabled={blocked || !batch.edits.length}
        onClick={async () => {
          if (await submit(batch.edits, 'Saved ' + batch.edits.length + ' to the board.')) close()
        }}
      >
        Import {batch.edits.length}
      </button>
    </>
  )
}
