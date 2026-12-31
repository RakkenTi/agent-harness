import { AssetReview } from './AssetReview'
import { useBranchNavigation } from './useBranchNavigation'
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { RefreshCw, ExternalLink, MessageSquare, Columns2, AlignJustify } from 'lucide-react'
import { errorText, forChat, remember, keep, running } from './model'
import type { Context } from './App'
import { Tool } from './ui'
import { SceneComparison } from './SceneComparison'

type Source = 'commit' | 'working' | 'staged'
type FileChange = { path: string; working: string; staged: string }
type RestorePoint = {
  token: string
  path: string
  status: 'saved' | 'restoring' | 'undoing' | 'preserved' | 'checkout'
  revision?: { ref: string; head: string }
}
type Snapshot = {
  restores?: RestorePoint[]
  head: string
  branch: string
  commits: { sha: string; date: string; title: string }[]
  files: FileChange[]
}
type Version = {
  size: number
  digest: string
  type: string
  text?: string
  url?: string
}
export type Diff = {
  path: string
  digest: string
  header: string[]
  hunks: string[]
  changed: boolean
  hunkCount: number
  before?: Version
  after?: Version
}
type Request = {
  op: string
  task?: string
  path?: string
  revision?: string
  source?: Source
  digest?: string
  hunk?: number
  token?: string
}
export const review = <T,>(project: string, request: Request) => invoke<T>('review', { project, request })
export const external = (project: string, path: string, line = 1, task = '') =>
  invoke('open_external', { project, path, line, task, tool: 'editor' })

type Piece = {
  number: number
  kind: 'added' | 'removed' | 'context'
  text: string
}
export function diffRows(hunk: string, split: boolean) {
  const [header, ...lines] = hunk.replace(/\n$/, '').split('\n')
  const match = header.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)/)
  let a = Number(match?.[1] ?? 1),
    b = Number(match?.[2] ?? 1)
  const out: [Piece?, Piece?][] = []
  let minus: Piece[] = [],
    plus: Piece[] = []
  function flush() {
    if (split) for (let i = 0; i < Math.max(minus.length, plus.length); i++) out.push([minus[i], plus[i]])
    else {
      for (const item of minus) out.push([item])
      for (const item of plus) out.push([item])
    }
    minus = []
    plus = []
  }
  for (const line of lines) {
    const text = line.slice(1)
    if (line.startsWith('-')) minus.push({ number: a++, kind: 'removed', text })
    else if (line.startsWith('+')) plus.push({ number: b++, kind: 'added', text })
    else if (line.startsWith(' ')) {
      flush()
      const left: Piece = { number: a++, kind: 'context', text },
        right: Piece = { number: b++, kind: 'context', text }
      out.push(split ? [left, right] : [right])
    }
  }
  flush()
  return { header, out }
}
function Hunk({ text, split, onLine }: { text: string; split: boolean; onLine: (v: number) => void }) {
  const { header, out } = diffRows(text, split)
  return (
    <>
      <code>{header}</code>
      <div className={'diff-lines ' + (split ? 'split' : '')}>
        {out.map((parts, i) => (
          <div key={i}>
            {parts.map((part, index) =>
              part ? (
                <div className={part.kind} key={index}>
                  <button title={'Comment on line ' + part.number} onClick={() => onLine(part.number)}>
                    {part.number}
                  </button>
                  <span>
                    {part.kind === 'context' ? ' ' : part.kind === 'added' ? '+' : '−'}
                    {part.text}
                  </span>
                </div>
              ) : (
                <div key={index} />
              ),
            )}
          </div>
        ))}
      </div>
    </>
  )
}
export function Asset({ version, label }: { version?: Version; label: string }) {
  return (
    <div>
      <h3>{label}</h3>
      {!version ? (
        <p>Absent</p>
      ) : (
        <>
          <small>
            {version.size.toLocaleString()} bytes · {version.digest.slice(0, 12)}
          </small>
          {version.text != null && <pre>{version.text}</pre>}
        </>
      )}
    </div>
  )
}
export function MediaDiff({ ctx, diff, revision }: { ctx: Context; diff: Diff; revision: string }) {
  const version = (phase: 'Before' | 'After', v?: Version) =>
    v?.url
      ? { url: v.url, name: diff.path, digest: v.digest, size: v.size, origin: phase + ' · ' + revision, phase }
      : undefined
  const before = version('Before', diff.before)
  const after = version('After', diff.after)
  const primary = after ?? before
  if (!primary)
    return (
      <div className="compare">
        <Asset version={diff.before} label="Before" />
        <Asset version={diff.after} label="After" />
      </div>
    )
  return (
    <>
      {!before && <Asset version={diff.before} label="Before" />}
      <AssetReview ctx={ctx} source={primary} before={after ? before : undefined} />
      {!after && <Asset version={diff.after} label="After" />}
    </>
  )
}
export default function ReviewPanel({ ctx, initial }: { ctx: Context; initial?: string }) {
  const [task, setTask] = useState('')
  const [session, set] = useState<{
    project: string
    task: string
    data: Snapshot
  }>()
  const [revision, history] = useState(initial ?? '')
  const [paths, files] = useState<string[]>([])
  const [path, open] = useState('')
  const [source, choose] = useState<Source>('working')
  const [loaded, show] = useState<{ scope: string; diff: Diff }>()
  const [split, columns] = useState(remember('split-diff', true))
  const [error, report] = useState('')
  const [note, write] = useState('')
  const [line, mark] = useState(0)
  const [refresh, reload] = useState(0)
  const [writing, wait] = useState(false)
  const branch = useBranchNavigation(ctx)
  const busy = writing || branch.opening
  const [pending, ask] = useState<{ op: string; hunk?: number }>()
  const project = ctx.project.id
  const scope = JSON.stringify([project, ctx.project.permission, task, path, source, revision, refresh])
  const diff = loaded?.scope === scope ? loaded.diff : undefined
  const summary = session?.project === project && session.task === task ? session.data : undefined
  const workers = ctx.state.tasks.filter((t) => t.project === project && t.tree)
  const responsible = workers
    .slice()
    .reverse()
    .find((t) => t.paths.some((p) => path === p || path.startsWith(p + '/')) && (!task || t.id === task))
  const past = ctx.state.runs.find((r) => r.project === project && r.commit === revision)
  useEffect(() => {
    if (!ctx.project.git || !ctx.project.trusted) return
    let skip = false
    if (!refresh) {
      report('')
      set(undefined)
    }
    review<Snapshot>(project, { op: 'summary', task })
      .then((v) => {
        if (!skip) set({ project, task, data: v })
      })
      .catch((e) => {
        if (!skip) report(errorText(e))
      })
    return () => {
      skip = true
    }
  }, [project, task, refresh, ctx.project.trusted])
  useEffect(() => {
    let skip = false
    files([])
    if (revision)
      review<string[]>(project, { op: 'files', task, revision })
        .then((v) => {
          if (!skip) files(v)
        })
        .catch((e) => {
          if (!skip) report(errorText(e))
        })
    return () => {
      skip = true
    }
  }, [project, task, revision])
  useEffect(() => {
    let skip = false
    show(undefined)
    mark(0)
    ask(undefined)
    if (path && ctx.project.trusted && ctx.project.git)
      review<Diff>(project, { op: 'inspect', task, path, source, revision })
        .then((v) => {
          if (v.path !== path) throw Error('This comparison belongs to a different file.')
          if (!skip) show({ scope, diff: v })
        })
        .catch((e) => {
          if (!skip) report(errorText(e))
        })
    return () => {
      skip = true
    }
  }, [scope, ctx.project.trusted, ctx.project.git])
  if (!ctx.project.git || !ctx.project.trusted)
    return (
      <>
        <p>
          {ctx.project.git
            ? 'Git operations require a trusted project.'
            : 'Harness sets up local Git history on the first edit in a trusted folder.'}
        </p>
        <button onClick={() => ctx.panel('projects')}>Projects and trust</button>
      </>
    )
  function select(file: string, view: Source) {
    report('')
    open(file)
    choose(view)
    write('')
  }
  async function apply(op: string, hunk?: number, point?: RestorePoint) {
    if (busy || (!diff && !point)) return
    report('')
    wait(true)
    try {
      if (op === 'revert' && past && diff) {
        const c = ctx.state.chats.find((c) => c.id === past.chat)
        if (!c) throw Error('The source chat is unavailable.')
        const result = await ctx.act(
          { kind: 'revert', run: past.id, path, digest: diff.digest, hunk },
          forChat(c),
        )
        branch.open(result)
        return
      }
      await review(project, {
        op,
        task,
        path: point?.path ?? path,
        source,
        revision,
        digest: diff?.digest,
        hunk,
        token: point?.token,
      })
      reload((n) => n + 1)
    } catch (e) {
      report(errorText(e))
      if (point || op === 'restore') reload((n) => n + 1)
    } finally {
      ask(undefined)
      wait(false)
    }
  }
  const actions = (hunk?: number) =>
    !task &&
    diff?.changed && (
      <div className="actions">
        {source === 'working' && (
          <button disabled={busy} onClick={() => apply('stage', hunk)}>
            Stage
          </button>
        )}
        {source === 'staged' && (
          <button disabled={busy} onClick={() => apply('unstage', hunk)}>
            Unstage
          </button>
        )}
        {source === 'working' && diff.before && diff.after && (
          <button disabled={busy} onClick={() => ask({ op: 'restore', hunk })}>
            Restore…
          </button>
        )}
        {source === 'commit' && past && (
          <button disabled={busy} onClick={() => ask({ op: 'revert', hunk })}>
            Revert in a new commit…
          </button>
        )}
      </div>
    )
  async function comment() {
    try {
      await ctx.act({
        kind: 'comment',
        task: responsible?.id ?? '',
        path,
        line,
        revision: revision || diff?.digest || '',
        text: note,
      })
      write('')
      mark(0)
    } catch (e) {
      report(errorText(e))
    }
  }
  return (
    <>
      <div className="row">
        <select
          aria-label="Inspect worktree"
          value={task}
          onChange={(e) => {
            setTask(e.target.value)
            history('')
            open('')
          }}
        >
          <option value="">
            {ctx.project.name} · {summary?.branch ?? 'project'}
          </option>
          {workers.map((t) => (
            <option key={t.id} value={t.id}>
              {t.role} {t.number || ''} · {t.objective.slice(0, 40)}
            </option>
          ))}
        </select>
        <select
          aria-label="Select revision"
          value={revision}
          onChange={(e) => {
            history(e.target.value)
            open('')
          }}
        >
          <option value="">Current changes</option>
          {revision && summary && !summary.commits.some((c) => c.sha === revision) && (
            <option value={revision}>{revision.slice(0, 8)} · Selected commit</option>
          )}
          {summary?.commits.map((c) => (
            <option key={c.sha} value={c.sha}>
              {c.sha.slice(0, 8)} · {c.title.slice(0, 42)}
            </option>
          ))}
        </select>
        <div className="actions">
          <Tool label="Refresh changes" onClick={() => reload((n) => n + 1)}>
            <RefreshCw />
          </Tool>
          <Tool
            label={split ? 'Use unified diff' : 'Use side-by-side diff'}
            onClick={() => {
              keep('split-diff', !split)
              columns(!split)
            }}
          >
            {split ? <AlignJustify /> : <Columns2 />}
          </Tool>
        </div>
      </div>
      {error && (
        <p role="alert" className="warning">
          {error}
        </p>
      )}
      {!task &&
        summary?.restores?.map((point) => {
          const undo = point.status === 'saved'
          if (point.status === 'checkout')
            return (
              <p key={point.token} role="status" className="warning" style={{ overflowWrap: 'anywhere' }}>
                Recovery paused for {point.path}.{' '}
                {point.revision && (
                  <>
                    Return to {point.revision.ref} at {point.revision.head.slice(0, 12)} with the reviewed
                    staged file, then refresh changes.{' '}
                  </>
                )}
                Recovery copies remain under{' '}
                <code>
                  recovery/{project}/{point.token}
                </code>
                .
              </p>
            )
          if (point.status === 'preserved')
            return (
              <p key={point.token} role="status" className="warning">
                Kept your newer changes to {point.path}. Recovery copies remain in the private workspace under{' '}
                <code style={{ overflowWrap: 'anywhere' }}>
                  recovery/{project}/{point.token}
                </code>
                .
              </p>
            )
          return (
            <div key={point.token} className="row">
              <p style={{ minWidth: 0, overflowWrap: 'anywhere' }}>
                {undo ? 'Restored' : 'Recovery pending for'} {point.path}
              </p>
              <button
                disabled={busy}
                onClick={() => apply(undo ? 'undoRestore' : 'retryRestore', undefined, point)}
              >
                {undo ? 'Undo restore' : 'Retry recovery'}
              </button>
            </div>
          )
        })}
      {!summary && !error && <p>Reading Git state…</p>}
      {summary && (
        <div className="changes">
          {!revision && !summary.files.length && (
            <p>No pending changes on {summary.branch}. Choose a revision to inspect its files.</p>
          )}
          {revision
            ? paths.map((p) => (
                <button key={p} aria-pressed={p === path} onClick={() => select(p, 'commit')}>
                  {p}
                </button>
              ))
            : summary.files.map((f) => (
                <div className="row" key={f.path}>
                  <strong>{f.path}</strong>
                  <div className="actions">
                    {f.staged !== ' ' && f.staged !== '?' && (
                      <button
                        aria-pressed={f.path === path && source === 'staged'}
                        onClick={() => select(f.path, 'staged')}
                      >
                        Staged · {f.staged}
                      </button>
                    )}
                    {f.working !== ' ' && (
                      <button
                        aria-pressed={f.path === path && source === 'working'}
                        onClick={() => select(f.path, 'working')}
                      >
                        {f.working === '?' ? 'Untracked' : 'Working · ' + f.working}
                      </button>
                    )}
                  </div>
                </div>
              ))}
        </div>
      )}
      {path && !diff && !error && <p role="status">Reading the diff for {path}…</p>}
      {path && diff && (
        <>
          <div className="row">
            <h3>{path}</h3>
            <button
              onClick={() => void external(project, path, line || 1, task).catch((e) => report(errorText(e)))}
            >
              <ExternalLink />
              Open at line {line || 1}
            </button>
          </div>
          {responsible && (
            <p>
              Owner · {responsible.role} {responsible.number} · {responsible.status}
            </p>
          )}
          {!diff.changed && diff.before && <p>No pending difference in this view.</p>}
          {actions()}
          {pending && (
            <section className="record">
              <p>
                {pending.op === 'restore'
                  ? 'Replace the selected working changes with the index version? A verified backup will be kept.'
                  : 'Prepare the reverse change in a separate branch of the conversation? Verification and review run again before a new commit.'}
              </p>
              <div className="actions">
                <button disabled={busy} onClick={() => apply(pending.op, pending.hunk)}>
                  Confirm {pending.hunk === undefined ? 'file' : 'hunk ' + (pending.hunk + 1)}
                </button>
                <button onClick={() => ask(undefined)}>Cancel</button>
              </div>
            </section>
          )}
          {path.toLowerCase().endsWith('.tscn') ? (
            <>
              {(diff.before && diff.before.text === undefined) ||
              (diff.after && diff.after.text === undefined) ? (
                <p>Scene layout unavailable. Each saved scene must be plain text up to 512 KiB.</p>
              ) : (
                <SceneComparison key={diff.digest} before={diff.before?.text} after={diff.after?.text} />
              )}
              <details>
                <summary>Scene sources</summary>
                <div className="compare">
                  <Asset version={diff.before} label="Before" />
                  <Asset version={diff.after} label="After" />
                </div>
              </details>
            </>
          ) : (
            (diff.before?.url || diff.after?.url || !diff.hunks.length) && (
              <MediaDiff
                ctx={ctx}
                diff={diff}
                revision={revision ? 'Commit ' + revision : source + (task ? ' · Worker ' + task : '')}
              />
            )
          )}
          {diff.hunks.map((h, i) => (
            <section key={i}>
              <div className="row">
                <small>Hunk {i + 1}</small>
                {diff.hunks.length > 1 && actions(i)}
              </div>
              <Hunk text={h} split={split} onLine={mark} />
            </section>
          ))}
          {diff.hunks.length !== diff.hunkCount && (
            <p>Only the first {diff.hunks.length} hunks are shown. Open the editor for the rest.</p>
          )}
          {line > 0 && (
            <div className="stack">
              <label>
                Line {line}
                <textarea
                  value={note}
                  onChange={(e) => write(e.target.value)}
                  placeholder="Add a review note"
                />
              </label>
              <div className="actions">
                <button disabled={!note.trim()} onClick={comment}>
                  <MessageSquare />
                  Save comment
                </button>
                <button onClick={() => mark(0)}>Close</button>
              </div>
            </div>
          )}
          {ctx.state.comments
            .filter((c) => c.project === project && c.path === path)
            .map((c) => (
              <section className="record" key={c.id}>
                <small>
                  Line {String(c.line)} · {String(c.revision).slice(0, 10)}
                </small>
                <p>{String(c.text)}</p>
                <button
                  onClick={() => {
                    ctx.insert(path + ':' + c.line + ' — ' + c.text)
                    if (responsible?.chat === ctx.scope.chat && running(responsible.status))
                      ctx.direct(responsible.id)
                  }}
                >
                  Discuss in chat
                </button>
              </section>
            ))}
        </>
      )}
    </>
  )
}
