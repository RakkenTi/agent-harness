import { useEffect, useRef, useState } from 'react'
import type { RobloxCall } from './api'
import {
  changedLines,
  lineEndings,
  type RojoReport,
  type ScriptDraft,
  type ScriptReview,
  type ScriptSource,
} from './rojoModel'

type Props = {
  call: RobloxCall
  report: RojoReport
  busy: boolean
  act: (label: string, task: () => Promise<void>) => void
  refresh: () => Promise<void>
  onDirty?: (dirty: boolean) => void
}

function ReviewText({ review }: { review: ScriptReview }) {
  const change = changedLines(review.before, review.after)
  return (
    <div className="rojo-comparison">
      <strong>{review.rollback ? 'Restore from checkpoint' : 'Review script change'}</strong>
      <span>
        {review.path} · First change on line {change.line}
      </span>
      <div className="rb-grid">
        <div>
          <small>Current lines</small>
          <pre className="rojo-before">{change.removed || '(empty)'}</pre>
        </div>
        <div>
          <small>Proposed lines</small>
          <pre className="rojo-after">{change.added || '(empty)'}</pre>
        </div>
      </div>
      <details>
        <summary>Full versions and SHA-256</summary>
        <div className="rb-grid">
          <div>
            <small>Current · {review.beforeHash}</small>
            <pre>{review.before}</pre>
          </div>
          <div>
            <small>Proposed · {review.afterHash}</small>
            <pre>{review.after}</pre>
          </div>
        </div>
      </details>
      <p className="rb-note">
        Only this script will change. A local Git checkpoint keeps both versions. Studio sync is separate.
      </p>
    </div>
  )
}

export function RojoEditor({ call, report, busy, act, refresh, onDirty }: Props) {
  const [query, filter] = useState('')
  const [draft, setDraft] = useState<ScriptDraft>()
  const [disk, setDisk] = useState<ScriptSource>()
  const [review, setReview] = useState<ScriptReview>()
  const [discard, setDiscard] = useState(false)
  const [receipt, setReceipt] = useState('')
  const editor = useRef<HTMLDivElement>(null)
  const dirty = !!draft && draft.content !== draft.source.content
  const matches = report.scripts.filter((script) =>
    [script.path, script.kind, ...script.instances.map((m) => m.instance + ' ' + m.kind)].some((text) =>
      text.toLowerCase().includes(query.toLowerCase().trim()),
    ),
  )
  const [limit, setLimit] = useState(60)

  useEffect(() => {
    onDirty?.(dirty)
  }, [dirty, onDirty])
  useEffect(() => {
    if (review) editor.current?.scrollIntoView?.({ block: 'nearest' })
  }, [review])

  function open(path: string) {
    act('Opening script', async () => {
      const source = await call<ScriptSource>('rojo.read', { path })
      setDraft({ source, content: source.content })
      setDisk(undefined)
      setReceipt('')
      requestAnimationFrame(() => editor.current?.scrollIntoView?.({ block: 'nearest' }))
    })
  }

  function compare() {
    if (!draft) return
    act('Checking current file', async () => {
      const current = await call<ScriptSource>('rojo.read', { path: draft.source.path })
      setDisk(current)
    })
  }

  function preview() {
    if (!draft) return
    act('Preparing review', async () => {
      setReview(
        await call<ScriptReview>('rojo.preview', {
          path: draft.source.path,
          base: draft.source.base,
          content: draft.content,
        }),
      )
    })
  }

  function rollback(commit: string) {
    act('Reading checkpoint', async () => {
      const replacement = await call<ScriptReview>('rojo.rollback', { commit })
      setReview(replacement)
      setReceipt('')
      setDisk(undefined)
    })
  }

  function apply() {
    if (!review) return
    act('Saving checkpoint and script', async () => {
      // A native review is single use, even if the dialog is cancelled.
      setReview(undefined)
      const result = await call<{ commit: string }>('rojo.apply', { ticket: review.ticket })
      setDraft(undefined)
      setDisk(undefined)
      setReceipt('Saved ' + review.path + ' · Git checkpoint ' + result.commit.slice(0, 10))
      await refresh()
    })
  }

  return (
    <section className="rb-section rojo-editor" aria-label="Script review">
      <div className="rojo-heading">
        <h4>Scripts</h4>
        <span className="rb-note">
          {report.scripts.filter((s) => s.instances.length).length} mapped · {report.scripts.length} found
        </span>
      </div>
      {report.scripts.length > 0 ? (
        <>
          <input
            type="search"
            aria-label="Filter scripts"
            placeholder="Find a script, class or Studio path"
            autoComplete="off"
            value={query}
            onChange={(e) => {
              filter(e.target.value)
              setLimit(60)
            }}
          />
          <div className="rojo-script-list">
            {matches.slice(0, limit).map((script) => (
              <button
                type="button"
                key={script.path}
                disabled={busy || dirty || !!review}
                aria-pressed={draft?.source.path === script.path}
                onClick={() => open(script.path)}
              >
                <span>{script.path}</span>
                {script.instances.length ? (
                  script.instances.map((m) => (
                    <small key={m.instance}>
                      {m.kind} · {m.instance}
                    </small>
                  ))
                ) : (
                  <small>{script.kind} · Outside the selected mapping</small>
                )}
              </button>
            ))}
            {!matches.length && <p className="rb-note">No matching scripts.</p>}
            {matches.length > limit && (
              <button type="button" onClick={() => setLimit(limit + 60)}>
                Show more scripts
              </button>
            )}
          </div>
        </>
      ) : (
        <p className="rb-note">
          No Lua or Luau files found. A saved place alone does not expose editable scripts here.
        </p>
      )}
      <div ref={editor} className="rojo-edit-area">
        {!report.gitAvailable && (
          <p className="rb-note">
            Install Git for Windows in Program Files to apply changes with checkpoints. Script inspection is
            available.
          </p>
        )}
        {draft && !review && (
          <>
            <label htmlFor="rojo-source">{draft.source.path}</label>
            {dirty && (
              <div className="rb-note">
                Unsaved draft · Kept in memory while this project workspace stays open. Switching projects or
                changing permissions clears it.
              </div>
            )}
            <textarea
              id="rojo-source"
              value={draft.content}
              readOnly={busy || !report.gitAvailable}
              spellCheck={false}
              autoComplete="off"
              autoCapitalize="off"
              autoCorrect="off"
              rows={11}
              onChange={(e) => {
                setDiscard(false)
                setDraft({ ...draft, content: lineEndings(draft.source.content, e.target.value) })
              }}
            />
            {disk &&
              (disk.base === draft.source.base ? (
                <p className="rb-note">The file on disk still matches the opened version.</p>
              ) : (
                <div className="rojo-comparison">
                  <strong>The file changed on disk</strong>
                  <p className="rb-note">
                    Merge any changes you want to keep into your draft. Review both versions before applying.
                  </p>
                  <pre>{disk.content}</pre>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => {
                      setDraft({ source: disk, content: draft.content })
                      setDisk(undefined)
                    }}
                  >
                    Keep draft and compare against this version
                  </button>
                </div>
              ))}
            <div className="rb-actions">
              <button
                type="button"
                className="primary"
                disabled={busy || !dirty || !report.gitAvailable}
                onClick={preview}
              >
                Preview changes
              </button>
              <button type="button" disabled={busy} onClick={compare}>
                Compare with disk
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  if (dirty && !discard) {
                    setDiscard(true)
                    return
                  }
                  setDiscard(false)
                  setDraft(undefined)
                  setDisk(undefined)
                }}
              >
                {dirty ? (discard ? 'Confirm discard' : 'Discard draft') : 'Close script'}
              </button>
              {discard && (
                <button type="button" disabled={busy} onClick={() => setDiscard(false)}>
                  Keep editing
                </button>
              )}
            </div>
          </>
        )}
        {review && (
          <>
            <ReviewText review={review} />
            <div className="rb-actions">
              <button type="button" disabled={busy} className="primary" onClick={apply}>
                {review.rollback ? 'Restore and checkpoint' : 'Apply and checkpoint'}
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setReview(undefined)
                  act('Closing review', async () => {
                    await call('rojo.discard', { ticket: review.ticket })
                  })
                }}
              >
                {review.rollback ? 'Cancel rollback' : 'Back to draft'}
              </button>
            </div>
          </>
        )}
        {receipt && <p role="status">{receipt}</p>}
      </div>
      {report.historyError && <p className="rb-error">{report.historyError}</p>}
      <details>
        <summary>Local Git checkpoints ({report.checkpoints.length})</summary>
        <p className="rb-note">
          Each checkpoint protects one script. Restoring it leaves other files, staging and branch history
          untouched.
        </p>
        {report.checkpoints.map((c) => (
          <div className="rojo-checkpoint" key={c.commit}>
            <span>
              {c.path}
              <small>
                {new Date(c.at).toLocaleString()} · {c.commit.slice(0, 10)}
              </small>
            </span>
            <button
              type="button"
              disabled={busy || dirty || !!review || !report.gitAvailable}
              onClick={() => rollback(c.commit)}
            >
              Preview rollback
            </button>
          </div>
        ))}
      </details>
    </section>
  )
}
