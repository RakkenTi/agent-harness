import { useEffect, useId, useState } from 'react'
import { GitCommitHorizontal } from 'lucide-react'
import type { Context } from './App'
import { errorText, type Run } from './model'
import { Asset, MediaDiff, review, type Diff } from './Review'
import './workHistory.css'

export function CommitPreview({ ctx, run }: { ctx: Context; run: Run }) {
  const { state, project, scope } = ctx
  if (!run.commit) return null
  if (run.project !== scope.project || project.id !== run.project)
    return <p>Open this project to inspect the committed files.</p>
  const current = state.runs.find((r) => r.id === run.id)
  const source = state.chats.find((c) => c.project === run.project && c.id === run.chat)
  if (
    !project.trusted ||
    !project.git ||
    !project.permission ||
    run.permission !== project.permission ||
    current?.revision !== run.revision ||
    current.commit !== run.commit ||
    current.project !== run.project ||
    current.permission !== run.permission ||
    current.chat !== run.chat ||
    current.branch !== run.branch ||
    !source ||
    source.branch !== run.branch ||
    source.side ||
    project.denied?.includes('read') ||
    state.settings.some((s) => s.id === 'global' && s.denied?.includes('read')) ||
    state.tasks.some(
      (t) => t.project === run.project && t.run === run.id && t.denied?.includes('read'),
    )
  )
    return (
      <p>Commit preview unavailable. Check the original conversation and repository permissions.</p>
    )
  return (
    <Files
      key={JSON.stringify([
        project.id,
        project.permission,
        run.chat,
        run.branch,
        run.id,
        run.revision,
        run.commit,
      ])}
      ctx={ctx}
      project={run.project}
      revision={run.commit}
    />
  )
}

function Files({ ctx, project, revision }: { ctx:Context; project: string; revision: string }) {
  const id = useId()
  const [open, setOpen] = useState(false)
  const [files, setFiles] = useState<string[]>()
  const [path, select] = useState('')
  const [error, report] = useState('')
  async function toggle() {
    setOpen(!open)
    if (open || files) return
    report('')
    try {
      setFiles(await review<string[]>(project, { op: 'files', revision }))
    } catch (e) {
      report(errorText(e))
    }
  }
  return (
    <div className="wh-commit">
      <button
        aria-expanded={open}
        aria-controls={id}
        onClick={toggle}
        disabled={open && !files && !error}
      >
        <GitCommitHorizontal aria-hidden="true" />
        {open ? 'Hide commit' : 'Inspect commit'} {revision.slice(0, 9)}
      </button>
      <div hidden={!open} id={id}>
        {error ? (
          <p role="alert">{error}</p>
        ) : !files ? (
          <p role="status">Reading changed files…</p>
        ) : !files.length ? (
          <p>No files available for this commit.</p>
        ) : (
          <label>
            <select aria-label="Changed file" value={path} onChange={(e) => select(e.target.value)}>
              <option value="">Choose a file · {files.length} changed</option>
              {files.map((file) => (
                <option key={file}>{file}</option>
              ))}
            </select>
          </label>
        )}
        {open && path && <Change ctx={ctx} key={path} project={project} path={path} revision={revision} />}
      </div>
    </div>
  )
}

function Change({ ctx, project, path, revision }: { ctx:Context; project: string; path: string; revision: string }) {
  const [diff, setDiff] = useState<Diff>()
  const [error, report] = useState('')
  const [piece, choose] = useState(0)
  useEffect(() => {
    let current = true
    review<Diff>(project, { op: 'inspect', source: 'commit', revision, path })
      .then((v) => {
        if (v.path !== path) throw Error('This comparison belongs to a different file.')
        if (current) setDiff(v)
      })
      .catch((e) => {
        if (current) report(errorText(e))
      })
    return () => {
      current = false
    }
  }, [project, revision, path])
  if (error) return <p role="alert">{error}</p>
  if (!diff) return <p role="status">Reading this revision…</p>
  const hunk = diff.hunks[piece]
  const lines = hunk?.split('\n') ?? []
  return (
    <>
      <p className="wh-path">{path}</p>
      {(diff.before?.url || diff.after?.url) ? <MediaDiff ctx={ctx} diff={diff} revision={'Commit '+revision}/> : !hunk && (
        <div className="wh-versions">
          <Asset version={diff.before} label="Before" />
          <Asset version={diff.after} label="After" />
        </div>
      )}
      {diff.hunks.length > 1 && (
        <select
          aria-label="Change section"
          value={piece}
          onChange={(e) => choose(Number(e.target.value))}
        >
          {diff.hunks.map((_, i) => (
            <option key={i} value={i}>
              Section {i + 1} of {diff.hunks.length}
            </option>
          ))}
        </select>
      )}
      {hunk && (
        <pre className="wh-diff" aria-label="Committed changes" tabIndex={0}>
          {lines.slice(0, 1000).map((line, i) => (
            <span key={i} data-mark={line[0]}>
              {line}
              {'\n'}
            </span>
          ))}
        </pre>
      )}
      {(lines.length > 1000 || diff.hunkCount > diff.hunks.length || hunk?.length >= 160000) && (
        <small>Partial comparison. Large changes exceed the inline preview limit.</small>
      )}
    </>
  )
}
