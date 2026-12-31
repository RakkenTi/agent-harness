import { useRef, useState } from 'react'
import type { Context } from './App'
import { type Card, pendingRevision } from './boardModel'
import { type Task, errorText } from './model'
import { enabled } from './Plugins'
import { assignedFiles, inRun, inspectable } from './verificationState'
import { installed } from './usageAttribution'

type Draft = { card: Card; text: string }
type Assignment = { task: Task; paths: string[] }
type Ready = Draft & {
  assignments: Assignment[]
  commit: string
  label: string
}
type Selection = { task: string; paths: string[] }

function eligible(ctx: Context, { card, text }: Draft): Ready | undefined {
  const { state, project } = ctx
  const request = pendingRevision(card)
  if (
    !request?.sourceRun ||
    request.sourceRun !== card.run ||
    request.sourceVersion !== card.sourceVersion ||
    !text.includes(request.note) ||
    new TextEncoder().encode(text).length > 24000
  )
    return
  const run = state.runs.find((r) => r.id === card.run && r.project === card.project)
  if (
    !run ||
    !inspectable(state, project)(run) ||
    !run.commit ||
    !run.editing ||
    run.permission !== project.permission ||
    run.revision !== card.sourceVersion ||
    run.writerChange ||
    run.background ||
    run.options?.hub ||
    run.reverse ||
    run.recovery ||
    !(
      (run.status === 'completed' && run.user === 'not_required') ||
      (run.status === 'ready_to_test' && run.user === 'required')
    ) ||
    state.board?.some(
      (c) => c.project === card.project && c.run === run.id && c.decision === 'approve',
    ) ||
    !state.chats.some(
      (c) =>
        c.project === project.id &&
        c.id === run.chat &&
        c.branch === run.branch &&
        !c.archived &&
        !c.side,
    ) ||
    !state.receipts?.some(
      (r) =>
        r.kind === 'integration' &&
        r.project === project.id &&
        r.chat === run.chat &&
        r.run === run.id &&
        r.commit === run.commit &&
        r.tree === run.testedTree,
    )
  )
    return
  const tasks = state.tasks.filter(inRun(run))
  if (tasks.some((t) => t.denied?.length)) return
  const assignments: Assignment[] = []
  for (const task of tasks) {
    if (
      task.status !== 'completed' ||
      task.role !== 'implementer' ||
      task.project !== project.id ||
      task.chat !== run.chat ||
      task.branch !== run.branch
    )
      continue
    const paths = installed(run, assignedFiles(task)).map((f) => f.path)
    if (paths.length) assignments.push({ task, paths })
  }
  if (!assignments.length) return
  return {
    card,
    text,
    commit: run.commit,
    assignments,
    label: card.title === 'Linked run' ? run.objective.slice(0, 90) : card.title,
  }
}

export function BoardHandoff({
  ctx,
  items,
  onSubmitted,
}: {
  ctx: Context
  items: Draft[]
  onSubmitted: () => void
}) {
  const { project } = ctx
  if (
    !project.trusted ||
    !project.git ||
    project.permission == null ||
    ctx.scope.project !== project.id ||
    project.denied?.includes('isolatedEdit') ||
    !enabled(project, 'files') ||
    ctx.state.settings?.some((s) => s.id === 'global' && s.denied?.includes('isolatedEdit')) ||
    !items.some((i) => i.card.run && pendingRevision(i.card))
  )
    return null
  const rows = items.flatMap((item) => eligible(ctx, item) ?? [])
  if (rows.length !== items.length || rows.length > 32)
    return (
      <small>
        To queue directly, select up to 32 saved revision requests with current verified files and
        available original assignments. Older requests without a recorded source can still use the
        composer.
      </small>
    )
  const identity = rows.map((r) => [
    r.card.id,
    r.card.version,
    r.text,
    r.commit,
    r.assignments.map((a) => [a.task.id, a.task.revision, a.paths]),
  ])
  return (
    <Targets
      key={JSON.stringify(identity)}
      ctx={ctx}
      rows={rows}
      permission={project.permission}
      onSubmitted={onSubmitted}
    />
  )
}

function Targets({
  ctx,
  rows,
  permission,
  onSubmitted,
}: {
  ctx: Context
  rows: Ready[]
  permission: number
  onSubmitted: () => void
}) {
  const [choices, choose] = useState<Record<string, Selection>>({})
  const [busy, wait] = useState(false)
  const sending = useRef(false)
  const [message, report] = useState('')
  const items = rows.flatMap(({ card, text, assignments, commit }) => {
    const selection = choices[card.id]
    const recipient = assignments.find((a) => a.task.id === selection?.task)
    if (
      !recipient ||
      !selection.paths.length ||
      selection.paths.length > 64 ||
      !selection.paths.every((p) => recipient.paths.includes(p))
    )
      return []
    return [
      {
        entry: card.id,
        version: card.version,
        task: recipient.task.id,
        revision: recipient.task.revision,
        commit,
        text,
        paths: selection.paths,
      },
    ]
  })
  const paths = items.flatMap((i) => i.paths.map((p) => p.replaceAll('\\', '/').toLowerCase()))
  const conflicting = paths.length !== new Set(paths).size
  const ready = items.length === rows.length && !conflicting
  async function submit() {
    if (sending.current || !ready) return
    sending.current = true
    wait(true)
    report('')
    try {
      await ctx.act({ kind: 'boardRevisions', change: { permission, items } })
      onSubmitted()
    } catch (e) {
      report(errorText(e))
      sending.current = false
      wait(false)
    }
  }
  return (
    <details className="board-source">
      <summary>
        Queue selected file revisions · {items.length} of {rows.length}
      </summary>
      <small>
        Choose one assignment per card. A fresh conversation branch gets only its card instructions
        and shared feedback, with project context and independent checks. Existing drafts stay in
        place. Uses your allowance. The desktop asks for confirmation before starting.
      </small>
      <fieldset disabled={busy}>
        {rows.map(({ card, label, commit, text, assignments }) => {
          const selected = choices[card.id]
          const request = pendingRevision(card)
          return (
            <div key={card.id} className="board-event">
              <strong>{label}</strong>
              <small>
                {request?.checkpoint?.name && request.checkpoint.name + ' · '}
                Revision {card.sourceVersion} · {commit.slice(0, 10)}
              </small>
              <details>
                <summary>Instructions for this branch</summary>
                <p>{text}</p>
              </details>
              {assignments.map(({ task, paths }) => (
                <fieldset key={task.id}>
                  <legend>
                    #{task.number} · {task.specialty || 'Implementer'}
                  </legend>
                  {paths.map((path) => (
                    <label key={path} className="board-option">
                      <input
                        type="checkbox"
                        checked={selected?.task === task.id && selected.paths.includes(path)}
                        disabled={!!selected?.paths.length && selected.task !== task.id}
                        onChange={(e) => {
                          report('')
                          const current = selected?.paths ?? []
                          choose({
                            ...choices,
                            [card.id]: {
                              task: task.id,
                              paths: e.target.checked
                                ? [...current, path]
                                : current.filter((p) => p !== path),
                            },
                          })
                        }}
                      />
                      {path}
                    </label>
                  ))}
                </fieldset>
              ))}
              {selected?.paths.length > 64 && (
                <p role="alert">Select up to 64 files per assignment.</p>
              )}
            </div>
          )
        })}
        {conflicting && (
          <p role="alert">
            The same file is selected for more than one card. Choose a single owner.
          </p>
        )}
        {message && <p role="alert">{message}</p>}
        <button onClick={submit} disabled={!ready || busy}>
          Review {items.length} revision {items.length === 1 ? 'branch' : 'branches'} on desktop
        </button>
      </fieldset>
    </details>
  )
}
