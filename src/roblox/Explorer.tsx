import { useCallback, useEffect, useRef, useState } from 'react'
import { Box, ChevronRight, Code2, Folder, RefreshCw, Search, Undo2 } from 'lucide-react'
import { Properties, type ObjectView } from './Properties'
import { displayPath, errorText, type LiveProps, type Model, type Undo } from './session'

type Entry = Pick<ObjectView, 'path' | 'class'> & {
  children: number
  reference?: { key: string; value: string }
}
type Listing = { items: Entry[]; scanned: number; limited: boolean; more: boolean }
type Review = {
  ticket: string
  path: string[]
  undo: boolean
  change: { label: string; before: string; after: string; reversible: boolean }
}
type Source = { original: string; draft: string }
type Mode = 'browse' | 'search' | 'assets'
const names: Record<Mode, string> = {
  browse: 'Children',
  search: 'Descendants',
  assets: 'Asset references',
}

export type ScriptDraft = { text: string; path: string[]; token?: string }
export function Explorer({
  call,
  session,
  refresh,
  onDraft,
}: LiveProps & { onDraft: (value: ScriptDraft | undefined) => void }) {
  const playing = session.selected?.mode === 'Play'
  const [target, choose] = useState<Model>('Client')
  const model = playing ? target : 'Edit'
  const [path, folder] = useState<string[]>([])
  const [view, setView] = useState<Mode>('browse')
  const [filter, setFilter] = useState('')
  const [search, find] = useState('')
  const [offset, page] = useState(0)
  const [list, show] = useState<Listing>()
  const [object, select] = useState<ObjectView>()
  const [source, change] = useState<Source>()
  const [review, preview] = useState<Review>()
  const [history, setHistory] = useState<Undo[]>(session.history ?? [])
  const [busy, wait] = useState(false)
  const [note, set] = useState('')
  const [error, warn] = useState('')
  const [serial, reload] = useState(0)
  const [line, goTo] = useState('1')
  const entry = useRef<HTMLTextAreaElement>(null)
  const pending = useRef(false)
  const mounted = useRef(true)
  const details = useRef<HTMLDivElement>(null)
  const dirty = !!source && source.original !== source.draft
  const discard = () => !dirty || window.confirm('Discard the unsaved Luau draft?')
  useEffect(() => {
    onDraft(
      dirty && object && source
        ? { text: source.draft, path: object.path, token: session.token }
        : undefined,
    )
  }, [dirty, object, source, session.token, onDraft])
  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])

  const run = useCallback(async (work: () => Promise<void>) => {
    if (pending.current) return
    pending.current = true
    wait(true)
    warn('')
    set('')
    try {
      await work()
    } catch (e) {
      if (mounted.current) warn(errorText(e))
    } finally {
      pending.current = false
      if (mounted.current) wait(false)
    }
  }, [])
  useEffect(() => {
    let ignored = false
    show(undefined)
    // Wait until the first committed render before opening the native pipe.
    const timer = window.setTimeout(() => {
      void run(async () => {
        const result = await call<Listing>('studio.' + view, {
          path,
          filter: search,
          offset,
          model,
        })
        if (!ignored) show({ ...result, items: Array.isArray(result.items) ? result.items : [] })
      })
    }, 0)
    return () => {
      ignored = true
      window.clearTimeout(timer)
    }
  }, [call, path, view, search, offset, model, serial, run])
  const home = (next: string[]) => {
    if (!discard()) return
    folder(next)
    page(0)
    setView('browse')
    find('')
    setFilter('')
    preview(undefined)
    select(undefined)
    change(undefined)
  }
  const open = async (next: string[]) => {
    const data = await call<ObjectView>('studio.inspect', { path: next, model })
    if (!mounted.current) return
    select(data)
    change(undefined)
    preview(undefined)
    if (details.current && details.current.getBoundingClientRect().width > window.innerWidth * 0.6)
      details.current.scrollIntoView({ block: 'nearest' })
  }
  const inspect = (next: string[]) => {
    if (discard()) void run(() => open(next))
  }
  const propose = (patch: Record<string, unknown>) =>
    void run(async () => {
      const result = await call<Review>('studio.preview', {
        edit: { ...patch, path: object?.path, class: object?.class },
      })
      preview(result)
    })
  const apply = () =>
    void run(async () => {
      if (!review) return
      const ticket = review.ticket
      preview(undefined)
      const response = await call<{ result: { path: string[] }; history: Undo[] }>('studio.apply', {
        ticket,
      })
      if (!mounted.current) return
      setHistory(response.history)
      change(undefined)
      set(
        review.undo
          ? 'Restored the reviewed value.'
          : 'Change applied. Check Studio before saving.',
      )
      await open(response.result.path)
      reload((i) => i + 1)
      await refresh()
    })
  const chooseView = (next: Mode) => {
    page(0)
    setView(next)
    find(filter)
    if (offset === 0 && view === next && search === filter) reload((x) => x + 1)
  }
  const readSource = () =>
    void run(async () => {
      if (!object || !discard()) return
      const { source: original } = await call<{ source: string }>('studio.source', {
        path: object.path,
        model,
      })
      if (typeof original !== 'string') throw Error('No script source returned.')
      change({ original, draft: original })
      preview(undefined)
    })
  const jump = () => {
    if (!source || !entry.current) return
    const rows = source.draft.split('\n')
    const row = Math.max(0, Math.min(Math.floor(Number(line)) || 1, rows.length) - 1)
    const start = rows.slice(0, row).join('\n').length + (row ? 1 : 0)
    const box = entry.current
    box.focus()
    box.setSelectionRange(start, start + rows[row].length)
    box.scrollTop = Math.max(0, (row - 3) * Number.parseFloat(getComputedStyle(box).lineHeight))
  }

  return (
    <div className="rb-section">
      <div className="rb-title">
        <div>
          <h3>Explorer</h3>
          <p className="rb-note">
            Inspect one place at a time. Read scripts and review edits in Edit mode.
          </p>
        </div>
        {playing && (
          <label>
            Simulation
            <select
              disabled={busy}
              value={target}
              onChange={(e) => {
                if (discard()) {
                  change(undefined)
                  select(undefined)
                  preview(undefined)
                  choose(e.target.value as Model)
                }
              }}
            >
              <option>Client</option>
              <option>Server</option>
            </select>
          </label>
        )}
      </div>
      {(busy || note) && <div role="status">{busy ? 'Waiting for Studio…' : note}</div>}
      {error && (
        <p role="alert" className="rb-error">
          {error}
        </p>
      )}
      {review && (
        <section className="rb-review" aria-label="Review Studio change">
          <h4>{review.undo ? 'Restore previous value' : review.change.label}</h4>
          <p>{displayPath(review.path)}</p>
          <div className="rb-grid">
            <div>
              <small>Current</small>
              <pre className="rb-code">{review.change.before || '(empty)'}</pre>
            </div>
            <div>
              <small>Proposed</small>
              <pre className="rb-code">{review.change.after || '(empty)'}</pre>
            </div>
          </div>
          <p className="rb-note">
            {review.change.reversible
              ? 'You can review a reversal in this session if the result is still unchanged.'
              : 'Use Studio Undo to reverse this change.'}{' '}
            A change can affect collaborators in Team Create.
          </p>
          <div className="rb-actions">
            <button disabled={busy || playing} className="primary" onClick={apply}>
              Confirm in Studio…
            </button>
            <button disabled={busy} onClick={() => preview(undefined)}>
              Cancel review
            </button>
          </div>
        </section>
      )}
      <div className="rb-browser" aria-busy={busy}>
        <div className="rb-section rb-nodes">
          <div className="rb-crumbs">
            <button onClick={() => home([])} disabled={busy}>
              Game
            </button>
            {path.map((n, i) => (
              <button disabled={busy} key={i} onClick={() => home(path.slice(0, i + 1))}>
                <ChevronRight size={14} />
                {n}
              </button>
            ))}
          </div>
          <form
            className="rb-search"
            onSubmit={(e) => {
              e.preventDefault()
              chooseView(view === 'browse' ? 'search' : view)
            }}
          >
            <input
              type="search"
              aria-label="Search hierarchy"
              placeholder="Name, class or asset ID"
              maxLength={96}
              disabled={busy}
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
            />
            <button type="submit" disabled={busy} aria-label="Find in place">
              <Search size={17} />
            </button>
          </form>
          <div className="rb-actions">
            {(Object.keys(names) as Mode[]).map((v) => (
              <button
                key={v}
                disabled={busy}
                aria-pressed={view === v}
                onClick={() => chooseView(v)}
              >
                {names[v]}
              </button>
            ))}
          </div>
          {list && (
            <>
              <ul>
                {list.items.map(({ path: at, class: className, children, reference }, i) => (
                  <li key={i}>
                    <button
                      disabled={busy}
                      aria-current={
                        JSON.stringify(object?.path) === JSON.stringify(at) ? 'true' : undefined
                      }
                      onClick={() => inspect(at)}
                    >
                      {className.endsWith('Script') ? <Code2 /> : children ? <Folder /> : <Box />}
                      <span>
                        {at.at(-1)}
                        <small>
                          {className}
                          {view !== 'browse' ? ' · ' + displayPath(at.slice(0, -1)) : ''}
                        </small>
                        {reference && (
                          <small>
                            {reference.key} · {reference.value}
                          </small>
                        )}
                      </span>
                    </button>
                    {children > 0 && (
                      <button
                        aria-label={'Open children of ' + displayPath(at)}
                        disabled={busy}
                        onClick={() => home(at)}
                      >
                        {children}
                        <ChevronRight size={16} />
                      </button>
                    )}
                  </li>
                ))}
              </ul>
              {!list.items.length && <small>No matching objects in this view.</small>}
              {list.limited && (
                <small>Some objects are outside the scan limit. Open a smaller branch.</small>
              )}
              <div className="rb-actions">
                <button disabled={!offset || busy} onClick={() => page(Math.max(0, offset - 20))}>
                  Previous
                </button>
                <button disabled={!list.more || busy} onClick={() => page(offset + 20)}>
                  Next
                </button>
                <button
                  aria-label="Reload hierarchy"
                  disabled={busy}
                  onClick={() => reload((v) => v + 1)}
                >
                  <RefreshCw size={16} />
                </button>
              </div>
            </>
          )}
        </div>
        <div className="rb-section rb-inspector" ref={details}>
          {!object ? (
            <div className="rb-setup">
              <h4>Select an object</h4>
              <p>
                Choose a row to inspect its properties, create a child or review a script. Use the
                arrow beside a row to open its children.
              </p>
              <p className="rb-note">
                For rigs, inspect a Motor6D or Bone. To animate a pose, add a KeyframeSequence, a
                Keyframe, then a Pose named for the joint. Load the sequence from an Animator during
                Play.
              </p>
            </div>
          ) : (
            <>
              <div className="rb-title">
                <div>
                  <h4>{object.path.at(-1)}</h4>
                  <small>
                    {object.class} · {displayPath(object.path)}
                  </small>
                </div>
                <button onClick={() => inspect(object.path)} disabled={busy}>
                  Refresh
                </button>
              </div>
              {object.script && !playing && (
                <div className="rb-section">
                  <div className="rb-actions">
                    <button disabled={busy} onClick={readSource}>
                      {source ? 'Reload script' : 'Read Luau'}
                    </button>
                    {source && (
                      <>
                        <label className="rb-line">
                          Line
                          <input
                            type="number"
                            min={1}
                            value={line}
                            onChange={(e) => goTo(e.target.value)}
                          />
                        </label>
                        <button onClick={jump}>Go</button>
                      </>
                    )}
                  </div>
                  {source && (
                    <>
                      <textarea
                        ref={entry}
                        aria-label="Luau script"
                        className="rb-script"
                        spellCheck={false}
                        rows={14}
                        value={source.draft}
                        disabled={busy}
                        onChange={(e) => {
                          change({ ...source, draft: e.target.value })
                          preview(undefined)
                        }}
                      />
                      <div className="rb-actions">
                        <button
                          disabled={busy || !dirty}
                          onClick={() =>
                            propose({
                              kind: 'source',
                              expected: source.original,
                              value: source.draft,
                            })
                          }
                        >
                          Review script
                        </button>
                        <small>
                          {dirty ? 'Unsaved draft' : 'Current Studio source'} ·{' '}
                          {source.draft.split('\n').length} lines
                        </small>
                      </div>
                    </>
                  )}
                </div>
              )}
              <fieldset className="rb-fieldless" disabled={busy || dirty}>
                <Properties
                  key={JSON.stringify([object.path, model])}
                  object={object}
                  model={model}
                  review={propose}
                  animate={(values) =>
                    void run(async () => {
                      await call('studio.animate', { ...values, path: object.path, model })
                      await open(object.path)
                      set(
                        'Studio accepted the animation command. Refresh to sample track positions.',
                      )
                    })
                  }
                />
              </fieldset>
            </>
          )}
        </div>
      </div>
      {!!history.length && (
        <details>
          <summary>Recent property and script changes</summary>
          <p className="rb-note">
            Available in this session. Restore one exact value after checking for later edits.
          </p>
          {history.map((row) => (
            <div className="rb-window" key={row.ticket}>
              <Undo2 size={17} />
              <span>{row.label}</span>
              <button
                disabled={busy || playing || dirty}
                onClick={() =>
                  void run(async () => {
                    preview(await call<Review>('studio.rollback', { ticket: row.ticket }))
                  })
                }
              >
                Review reversal
              </button>
            </div>
          ))}
        </details>
      )}
    </div>
  )
}
