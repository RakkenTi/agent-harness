import { useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { FolderOpen } from 'lucide-react'
import type { Context } from './App'
import { errorText, formatTime, type Run, type Release } from './model'

type Preview = { id: string; prompt: string; digest: string }
type Change = (entry: string, op: string) => Promise<boolean>
const milestone = (r: Run) => ({ run: r.id, revision: r.revision })
const title = (r: Run) => r.objective.split('\n')[0].slice(0, 112)
function Delivery({ ctx, row, change }: { ctx: Context; row: Release; change: Change }) {
  const done = ['delivered', 'cancelled'].includes(row.status)
  const receipt = ctx.state.receipts.find((v) => v.id === row.receipt && v.release === row.id)
  const selected = row.refinement ? [...row.milestones, row.refinement] : row.milestones
  return (
    <details>
      <summary>
        {row.label} · {row.status}
      </summary>
      <p>
        {formatTime(row.at)} · {row.reason}
      </p>
      {row.wakeAt && row.status !== 'blocked' && !done && <p>Recheck {formatTime(row.wakeAt)}</p>}
      {selected.map((item) => (
        <p key={item.run}>
          {item === row.refinement ? 'Refinement' : 'Milestone'} · v{item.revision} ·{' '}
          {ctx.state.runs.find((r) => r.id === item.run)?.objective.slice(0, 100) ?? item.run}
        </p>
      ))}
      {row.commit && <code>{row.commit}</code>}
      {ctx.state.effects
        .filter((e) => e.release === row.id)
        .map((e) => (
          <p key={e.id}>
            {String(e.target)} · {String(e.version)} · {String(e.status)}
          </p>
        ))}
      {receipt && (
        <details>
          <summary>Receipt · {formatTime(receipt.at!)}</summary>
          <pre>{JSON.stringify(receipt.outcome, null, 2)}</pre>
        </details>
      )}
      <div className="actions">
        {!done && !row.started && (
          <button onClick={() => change(row.id, 'cancel')}>Cancel release</button>
        )}
        {['blocked', 'waiting', 'reconciling'].includes(row.status) && (
          <button onClick={() => change(row.id, 'recheck')}>
            {row.started ? 'Reconcile receipts' : 'Check conditions now'}
          </button>
        )}
        <button onClick={() => ctx.panel('check')}>Review verification</button>
      </div>
    </details>
  )
}
import { enabled } from './Plugins'
export default function Publish({ ctx }: { ctx: Context }) {
  const { state, project } = ctx
  const runs = state.runs
    .filter(
      (r) =>
        r.project === project.id &&
        r.editing &&
        r.permission === project.permission &&
        !['reopened', 'cancelled'].includes(r.status),
    )
    .sort((a, b) => b.at - a.at)
  const deliveries = state.releases
    .filter((v) => v.project === project.id)
    .sort((a, b) => b.at - a.at)
  const [keys, choose] = useState<string[]>([])
  const [last, refine] = useState('')
  const [query, search] = useState('')
  const [target, select] = useState('folder')
  const [folder, pick] = useState('')
  const [file, edit] = useState('')
  const [busy, wait] = useState(false)
  const [error, report] = useState('')
  const [quote, show] = useState<Preview>()
  const selected = runs.filter((v) => keys.includes(v.id))
  const pass = runs.find((v) => v.id === last)
  const matches = runs.filter(
    (v) =>
      v.objective.toLowerCase().includes(query.trim().toLowerCase()) ||
      v.commit?.startsWith(query.trim()) ||
      keys.includes(v.id),
  )
  const possible = project.git && project.trusted
  async function preview() {
    wait(true)
    report('')
    try {
      const spec = {
        milestones: selected.map(milestone),
        refinement: pass ? milestone(pass) : null,
        target,
        artifact: target === 'folder' ? file.trim() : '',
        folder: target === 'folder' ? folder : '',
      }
      show(await invoke<Preview>('release_preview', { project: project.id, spec }))
    } catch (e) {
      report(errorText(e))
    } finally {
      wait(false)
    }
  }
  const change: Change = async (entry, op) => {
    wait(true)
    report('')
    try {
      await ctx.act({ kind: 'publication', change: { entry, op } })
      show(undefined)
      if (op === 'authorize') {
        choose([])
        refine('')
        edit('')
        pick('')
      }
      return true
    } catch (e) {
      report(errorText(e))
      return false
    } finally {
      wait(false)
    }
  }
  return (
    <div className="operating">
      <fieldset disabled={busy}>
        <div className="row">
          <strong className="grow">{project.name}</strong>
          <button onClick={() => ctx.panel('check')}>Verification</button>
        </div>
        {deliveries.length > 0 && (
          <section>
            <h3>Releases</h3>
            {deliveries.map((v) => (
              <Delivery ctx={ctx} key={v.id} row={v} change={change} />
            ))}
          </section>
        )}
        {!possible ? (
          <p>
            Choose a trusted Git project to publish verified work.{' '}
            <button onClick={() => ctx.panel('projects')}>Projects and trust</button>
          </p>
        ) : !runs.length ? (
          <p>
            No implementation milestones available. A completed chat or a Git push alone cannot
            authorize a release.
          </p>
        ) : quote ? (
          <div className="stack">
            <h3>Review one release</h3>
            <pre>{quote.prompt}</pre>
            <small>Scope {quote.digest.slice(0, 16)} · Review expires in five minutes.</small>
            <div className="actions">
              <button onClick={() => show(undefined)}>Back</button>
              <button className="primary" onClick={() => change(quote.id, 'authorize')}>
                Confirm in Windows…
              </button>
            </div>
          </div>
        ) : (
          <div className="stack">
            <h3>New release</h3>
            <p>
              Select consecutive assignments on the current branch. Work can still be in progress. A
              release waits for all checks and required playtest decisions.
            </p>
            <input
              type="search"
              value={query}
              onChange={(e) => search(e.target.value)}
              placeholder="Search milestones or commits"
            />
            <div className="gate stack">
              {matches.map((run) => (
                <label key={run.id}>
                  <input
                    type="checkbox"
                    disabled={run.id === last}
                    checked={keys.includes(run.id)}
                    onChange={(e) =>
                      choose(
                        e.target.checked ? [...keys, run.id] : keys.filter((v) => v !== run.id),
                      )
                    }
                  />
                  {title(run)}{' '}
                  <span className="sub">
                    · {run.status.replaceAll('_', ' ')} · v{run.revision} ·{' '}
                    {run.commit?.slice(0, 8) ?? formatTime(run.at)}
                  </span>
                </label>
              ))}
            </div>
            <label>
              Final refinement pass{' '}
              <select value={last} onChange={(e) => refine(e.target.value)}>
                <option value="">None</option>
                {runs
                  .filter((r) => !keys.includes(r.id))
                  .map((r) => (
                    <option key={r.id} value={r.id}>
                      {title(r)} · v{r.revision}
                    </option>
                  ))}
              </select>
            </label>
            <label>
              Destination{' '}
              <select value={target} onChange={(e) => select(e.target.value)}>
                <option value="folder">Local release folder</option>
                {project.connector && project.provider?.destination && enabled(project, 'connector') && (
                  <option value="extension">{project.provider.destination} · paired release</option>
                )}
              </select>
            </label>
            {target === 'folder' ? (
              <>
                <label>
                  Tracked deliverable
                  <input
                    value={file}
                    onChange={(e) => edit(e.target.value)}
                    placeholder="Relative path, such as release/build.zip"
                  />
                </label>
                <p>
                  The selected work must produce this file. A 256 MiB limit applies. Review its
                  contents for private data before publishing.
                </p>
                <div className="actions">
                  <button
                    onClick={async () => {
                      try {
                        const result = await invoke<string | null>('release_folder')
                        if (result) pick(result)
                      } catch (e) {
                        report(errorText(e))
                      }
                    }}
                  >
                    <FolderOpen />
                    Choose destination
                  </button>
                  <span>{folder}</span>
                </div>
              </>
            ) : (
              <p>
                Review reads current channel IDs through your Butler session. Verify the existing
                itch.io page is restricted. Delivery checks both builds before syncing the accepted
                snapshot to Connector. No announcements are sent.
              </p>
            )}
            <div className="actions">
              <button
                disabled={
                  selected.length === 0 ||
                  selected.length !== keys.length ||
                  (!!last && !pass) ||
                  (target === 'folder' && (!file.trim() || !folder))
                }
                onClick={preview}
              >
                Review one release
              </button>
            </div>
          </div>
        )}
      </fieldset>
      {busy && <p role="status">Checking the selected operation…</p>}
      {error && (
        <p role="alert" className="warning">
          {error}
        </p>
      )}
    </div>
  )
}
