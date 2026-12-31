import { useState } from 'react'
import type { Context } from './App'
import { errorText, formatTime, type RecordRow } from './model'
import { Artifact } from './Game'
const blank = {
  entry: '',
  version: 0,
  title: '',
  requirement: '',
  rationale: '',
  lore: [] as string[],
  paths: [] as string[],
  artifacts: [] as string[],
  run: '',
  archived: false,
}
type Edit = typeof blank
type Item = Edit & RecordRow & { status: string; commit?: string; source: string }
export function Decisions({ ctx }: { ctx: Context }) {
  const [q, search] = useState('')
  const [draft, set] = useState<Edit>()
  const [error, failure] = useState('')
  const [all, archive] = useState(false)
  const [busy, wait] = useState(false)
  const rows = (ctx.state.decisions as Item[])
    .filter(
      (r) =>
        r.project === ctx.project.id &&
        (all || r.status === 'current') &&
        JSON.stringify([r.title, r.requirement, r.rationale, r.lore, r.paths, r.commit])
          .toLowerCase()
          .includes(q.toLowerCase()),
    )
    .reverse()
  async function save(change: Edit) {
    failure('')
    wait(true)
    try {
      await ctx.act({ kind: 'decision', change })
      set(undefined)
    } catch (e) {
      failure(errorText(e))
    } finally {
      wait(false)
    }
  }
  function edit(row: Item) {
    return {
      entry: row.id,
      title: row.title,
      version: row.version,
      requirement: row.requirement,
      rationale: row.rationale,
      lore: row.lore,
      paths: row.paths,
      artifacts: row.artifacts,
      run: row.run ?? '',
      archived: false,
    }
  }
  const runs = ctx.state.runs.filter((r) => r.project === ctx.project.id)
  return (
    <>
      <div className="row">
        <input
          type="search"
          placeholder="Find a decision, file or lore key"
          value={q}
          onChange={(e) => search(e.target.value)}
        />
        <button disabled={!!draft} onClick={() => set(blank)}>
          Add decision
        </button>
      </div>
      <label>
        <input type="checkbox" checked={all} onChange={(e) => archive(e.target.checked)} />
        Include archived
      </label>
      {error && (
        <p className="warning" role="alert">
          {error}
        </p>
      )}
      {draft && (
        <fieldset className="stack" disabled={busy}>
          <label>
            Title
            <input value={draft.title} onChange={(e) => set({ ...draft, title: e.target.value })} />
          </label>
          <label>
            Requirement
            <textarea
              value={draft.requirement}
              onChange={(e) => set({ ...draft, requirement: e.target.value })}
            />
          </label>
          <label>
            Why this decision
            <textarea
              rows={4}
              value={draft.rationale}
              onChange={(e) => set({ ...draft, rationale: e.target.value })}
            />
          </label>
          {(['lore', 'paths'] as const).map((k) => (
            <label key={k}>
              {k === 'lore' ? 'Lore keys' : 'Changed files'} · one per line
              <textarea
                value={draft[k].join('\n')}
                onChange={(e) => set({ ...draft, [k]: e.target.value.split('\n') })}
              />
            </label>
          ))}
          <label>
            Linked work
            <select value={draft.run} onChange={(e) => set({ ...draft, run: e.target.value })}>
              <option value="">Project only</option>
              {runs.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.objective.slice(0, 72)}
                </option>
              ))}
            </select>
          </label>
          <details>
            <summary>Evidence · {draft.artifacts.length}</summary>
            {ctx.state.artifacts
              .filter((a) => a.project === ctx.project.id && !a.expired)
              .map((a) => (
                <label key={a.id}>
                  <input
                    type="checkbox"
                    checked={draft.artifacts.includes(a.id)}
                    onChange={(e) =>
                      set({
                        ...draft,
                        artifacts: e.target.checked
                          ? [...draft.artifacts, a.id]
                          : draft.artifacts.filter((id) => id !== a.id),
                      })
                    }
                  />
                  {String(a.label)}
                </label>
              ))}
          </details>
          <div className="actions">
            <button onClick={() => set(undefined)}>Cancel</button>
            <button
              className="primary"
              onClick={() =>
                save({
                  ...draft,
                  lore: draft.lore.map((s) => s.trim()).filter(Boolean),
                  paths: draft.paths.map((s) => s.trim()).filter(Boolean),
                })
              }
            >
              Save decision
            </button>
          </div>
        </fieldset>
      )}
      {!rows.length && !draft && (
        <p>
          Record the reason behind a design choice. Verified implementations link here with their
          evidence.
        </p>
      )}
      {rows.map((r) => {
        const run = runs.find((o) => o.id === r.run)
        return (
          <details key={r.id}>
            <summary>
              <span>{r.title}</span>
              <small>
                {r.status} · v{r.version}
              </small>
            </summary>
            <p>
              {r.source} · {formatTime(r.at!)}
            </p>
            <h3>Requirement</h3>
            <p>{r.requirement}</p>
            <h3>Rationale</h3>
            <p>{r.rationale}</p>
            {r.lore.length > 0 && <p>Connector · {r.lore.join(', ')}</p>}
            {run && (
              <p>
                {run.technical} · playtest {run.user} · writing {run.writing}
              </p>
            )}
            {r.commit && <code>{r.commit}</code>}
            {r.paths.map((path) => (
              <button key={path} onClick={() => ctx.inspect({ type: 'file', id: path, label: path })}>
                {path}
              </button>
            ))}
            {r.artifacts.length > 0 && (
              <details>
                <summary>Evidence · {r.artifacts.length}</summary>
                {r.artifacts.map((id) => (
                  <Artifact key={id} id={id} ctx={ctx} />
                ))}
              </details>
            )}
            {ctx.state.versions
              .filter((v) => v.kind === 'decision' && v.decision === r.id)
              .map((v) => (
                <details key={v.id}>
                  <summary>Version {String(v.version)}</summary>
                  <pre>{JSON.stringify(v.value, null, 2)}</pre>
                  <button onClick={() => set({ ...edit(v.value as Item), version: r.version })}>
                    Restore as a new revision
                  </button>
                </details>
              ))}
            <div className="actions">
              <button disabled={!!draft || busy} onClick={() => set(edit(r))}>
                Revise
              </button>
              <button
                disabled={!!draft || busy}
                onClick={() => save({ ...edit(r), archived: r.status === 'current' })}
              >
                {r.status === 'current' ? 'Archive' : 'Restore'}
              </button>
            </div>
          </details>
        )
      })}
    </>
  )
}
