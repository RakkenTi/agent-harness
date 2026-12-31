import { useEffect, useRef, useState } from 'react'
import type { Context } from './App'
import { MediaDiff, review, type Diff } from './Review'
import { errorText, forChat, running, type Run } from './model'
import { useBranchNavigation } from './useBranchNavigation'
import type { Card, VersionRef } from './boardModel'

type Props = {
  ctx: Context
  card: Card
  run: Run
  version: VersionRef
  current: boolean
  owned: boolean
  denied: string[]
}

function blocked({ ctx, card, run, current, owned, denied }: Props) {
  if (!current)
    return 'This saved version is for comparison only. Review the current linked run to revert.'
  if (!owned) return 'A matching verified integration receipt is required to revert.'
  if (
    denied.includes('isolatedEdit') ||
    denied.includes('integrate') ||
    run.permission !== ctx.project.permission
  )
    return 'Project access changed or editing is restricted. Review project permissions first.'
  if (
    card.decision === 'approve' ||
    ctx.state.board?.some(
      (c) => c.project === run.project && c.run === run.id && c.decision === 'approve',
    )
  )
    return 'An approved card references this run. Reopen it before reverting changes.'
  if (
    ctx.state.runs.some(
      (r) =>
        r.project === run.project &&
        (running(r.status) || r.status === 'paused' || r.status === 'interrupted'),
    )
  )
    return 'Finish or stop active work in this project before reverting.'
}

export default function BoardVersionFiles(props: Props) {
  const { ctx, run, version } = props
  const { project, state } = ctx
  const branch = useBranchNavigation(ctx)
  const [paths, list] = useState<string[]>()
  const [path, choose] = useState('')
  const [diff, loaded] = useState<Diff>()
  const [error, fail] = useState('')
  const [working, setWorking] = useState(false)
  const sending = useRef(false)
  const chat = state.chats.find(
    (c) =>
      c.id === run.chat &&
      c.project === run.project &&
      c.branch === run.branch &&
      !c.side &&
      !c.archived,
  )
  const reason =
    blocked(props) || (!chat && 'Open the original conversation to review restoration.')
  const busy = working || branch.opening
  const revision = version.commit
  useEffect(() => {
    let active = true
    review<string[]>(project.id, { op: 'files', revision }).then(
      (files) => {
        if (active) list(files)
      },
      (e) => {
        if (active) fail(errorText(e))
      },
    )
    return () => {
      active = false
    }
  }, [project.id, revision])
  useEffect(() => {
    if (!path) return
    let active = true
    review<Diff>(project.id, { op: 'inspect', source: 'commit', revision, path })
      .then((result) => {
        if (result.path !== path || !/^[a-f0-9]{64}$/i.test(result.digest))
          throw new Error('The comparison does not match this file. Reopen file review.')
        if (active) loaded(result)
      })
      .catch((e) => {
        if (active) fail(errorText(e))
      })
    return () => {
      active = false
    }
  }, [project.id, revision, path])

  async function revert(hunk?: number) {
    if (!chat || reason || busy || sending.current || !diff?.changed || diff.path !== path) return
    sending.current = true
    setWorking(true)
    fail('')
    try {
      const receipt = await ctx.act(
        { kind: 'revert', run: run.id, path, digest: diff.digest, hunk },
        forChat(chat),
      )
      branch.open(receipt)
    } catch (e) {
      fail(errorText(e))
    } finally {
      sending.current = false
      setWorking(false)
    }
  }
  return (
    <>
      {error && <p role="alert">{error}</p>}
      {!paths && !error && <small>Reading the commit…</small>}
      {paths &&
        (paths.length ? (
          <label>
            Changed file
            <select
              value={path}
              disabled={busy}
              onChange={(e) => {
                loaded(undefined)
                fail('')
                choose(e.target.value)
              }}
            >
              <option value="">Choose from {paths.length} files…</option>
              {paths.map((file) => (
                <option key={file} value={file}>
                  {file}
                </option>
              ))}
            </select>
          </label>
        ) : (
          <small>No files are available in this commit.</small>
        ))}
      {path && !diff && !error && <small>Reading the comparison…</small>}
      {diff && (
        <>
          <strong>{path}</strong>
          {(!diff.hunks.length || diff.before?.url || diff.after?.url) && (
            <MediaDiff ctx={ctx} diff={diff} revision={'Commit ' + revision} />
          )}
          <Comparison
            key={JSON.stringify([diff.digest, chat?.revision, reason])}
            diff={diff}
            revision={revision}
            reason={reason || undefined}
            busy={busy}
            revert={revert}
          />
        </>
      )}
      {busy && <small role="status">Opening the restoration branch…</small>}
    </>
  )
}

function Comparison({
  diff,
  revision,
  reason,
  busy,
  revert,
}: {
  diff: Diff
  revision: string
  reason?: string
  busy: boolean
  revert: (hunk?: number) => Promise<void>
}) {
  const [index, select] = useState(0)
  const [confirm, ask] = useState<'file' | 'hunk'>()
  const multiple = diff.hunks.length > 1
  const partial = diff.hunks.length !== diff.hunkCount || diff.hunks.some((h) => h.length >= 160000)
  const canSplit =
    multiple &&
    diff.before &&
    diff.after &&
    !diff.header.some((line) => /^(old mode|new mode|new file mode|deleted file mode)/.test(line))
  return (
    <>
      {multiple && (
        <label>
          Review hunk
          <select
            value={index}
            disabled={busy}
            onChange={(e) => {
              select(Number(e.target.value))
              ask(undefined)
            }}
          >
            {diff.hunks.map((h, i) => (
              <option key={i} value={i}>
                {i + 1} · {h.split('\n', 1)[0]}
              </option>
            ))}
          </select>
        </label>
      )}
      {!!diff.hunks.length && <pre className="board-patch">{diff.hunks[index]}</pre>}
      {!diff.changed ? (
        <small>No changes to revert.</small>
      ) : reason || partial ? (
        <small>
          {reason || 'This preview is truncated. Review the full change in Git changes.'}
        </small>
      ) : confirm ? (
        <div className="board-event">
          <p>
            Reverse {confirm === 'file' ? 'the entire file' : 'hunk ' + (index + 1)} in {diff.path}{' '}
            from {revision.slice(0, 10)}? This queues a new conversation branch and verification.
            The original history stays intact. Existing usage limits apply.
          </p>
          <div className="board-row">
            <button disabled={busy} onClick={() => ask(undefined)}>
              Cancel revert
            </button>
            <button
              disabled={busy}
              onClick={() => {
                ask(undefined)
                void revert(confirm === 'hunk' ? index : undefined)
              }}
            >
              Confirm and queue revert
            </button>
          </div>
        </div>
      ) : (
        <div className="board-row">
          <button disabled={busy} onClick={() => ask('file')}>
            Review file revert…
          </button>
          {canSplit && (
            <button disabled={busy} onClick={() => ask('hunk')}>
              Review hunk revert…
            </button>
          )}
        </div>
      )}
    </>
  )
}
