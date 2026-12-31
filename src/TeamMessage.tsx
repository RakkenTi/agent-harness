import { useState } from 'react'
import { type Run, type Task, errorText } from './model'
import type { Context } from './App'
import { title } from './swarm'
import { StudioFeedback } from './StudioFeedback'

export function TeamMessage({ ctx, run, tasks }: { ctx: Context; run: Run; tasks: Task[] }) {
  const [text, write] = useState('')
  const [busy, wait] = useState(false)
  const [notice, show] = useState('')
  const [choice, set] = useState<Record<string, number>>({})
  const project = ctx.project
  const members = tasks.filter(
    (t) =>
      t.run === run.id &&
      t.project === project.id &&
      t.chat === run.chat &&
      ['implementer', 'researcher'].includes(t.role) &&
      ['queued', 'working', 'redirecting', 'paused'].includes(t.status) &&
      !t.committing,
  )
  const selected = members.filter((t) => choice[t.id] === t.revision)
  const stale = selected.length !== Object.keys(choice).length
  if (
    run.options?.textResearch ||
    run.options?.hub ||
    run.background ||
    run.reverse ||
    run.side ||
    !['queued', 'working', 'redirecting'].includes(run.status) ||
    (!text && !notice && members.length < 2)
  )
    return null
  const editing = !!run.editing || run.options?.access === 'write'
  const tooLong = new TextEncoder().encode(text).length > 10000
  async function submit() {
    if (stale || busy || selected.length < 2 || !text.trim() || tooLong) return
    wait(true)
    show('')
    try {
      await ctx.act({
        kind: 'broadcast',
        run: run.id,
        revision: run.revision,
        permission: project.permission,
        access: editing ? 'write' : 'read',
        members: selected.map(({ id, revision }) => ({ id, revision })),
        text,
      })
      show('Message queued for ' + selected.length + ' workers.')
      set({})
      write('')
    } catch (e) {
      show(errorText(e))
    } finally {
      wait(false)
    }
  }
  return (
    <details className="team-note">
      <summary>Message multiple workers</summary>
      <fieldset disabled={busy}>
        <small>
          Select the recipients.{' '}
          {editing ? 'They retain their assigned edit permissions.' : 'They stay read only.'}{' '}
          Updating a brief can interrupt an attempt, use more allowance and repeat dependent checks.
          Paused workers stay paused.
        </small>
        <div className="actions">
          <button onClick={() => set(Object.fromEntries(members.map((t) => [t.id, t.revision])))}>
            Select all ({members.length})
          </button>
          <button onClick={() => set({})}>Clear</button>
        </div>
        {members.map((t) => (
          <label key={t.id}>
            <input
              type="checkbox"
              checked={choice[t.id] === t.revision}
              onChange={(e) => {
                const next = { ...choice }
                if (e.target.checked) next[t.id] = t.revision
                else delete next[t.id]
                set(next)
              }}
            />
            <span>
              {title(t)} · {t.status}
              <small>{t.objective.slice(0, 160)}</small>
            </span>
          </label>
        ))}
        {stale && (
          <p role="alert">
            A selected assignment changed. Clear the selection and check the current workers.
          </p>
        )}
        {selected.length > 1 && !stale && (
          <details
            className="studio-feedback"
            key={JSON.stringify(selected.map((t) => [t.id, t.revision]))}
          >
            <summary>Import selected Studio notes</summary>
            <StudioFeedback
              recipient={selected.length + ' selected workers'}
              onAdd={(body) => {
                const next = text ? text + '\n\n' + body : body
                if (new TextEncoder().encode(next).length > 10000) {
                  show('Choose fewer notes. Shared instructions are limited to 10 KB.')
                } else {
                  write(next)
                  show('Review the selected feedback before sending.')
                }
              }}
            />
          </details>
        )}
        <textarea
          rows={3}
          aria-label="Shared instruction"
          value={text}
          maxLength={10000}
          placeholder="Add an instruction to the selected assignments"
          onChange={(e) => write(e.target.value)}
        />
        {tooLong && <small role="alert">Shorten the message to 10 KB.</small>}
        <button
          className="primary"
          onClick={submit}
          disabled={busy || stale || selected.length < 2 || !text.trim() || tooLong}
        >
          Send to {selected.length} {selected.length === 1 ? 'worker' : 'workers'}
        </button>
        {notice && <p role="status">{notice}</p>}
      </fieldset>
    </details>
  )
}
