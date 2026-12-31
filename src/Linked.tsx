import { useState } from 'react'
import { type Prerequisite, type Run, type State, forChat, remember, keep } from './model'
import type { Context } from './App'

export type LinkedChoice = { key: Prerequisite; label: string }
export function linkedChoices(
  state: Pick<State, 'links' | 'projects' | 'runs'>,
  project: string,
): LinkedChoice[] {
  const linked = new Set(state.links.filter((l) => l.project === project).map((l) => l.target))
  if (!linked.size) return []
  const projects = new Map(state.projects.filter((p) => linked.has(p.id)).map((p) => [p.id, p]))
  return state.runs
    .filter(
      (r) =>
        r.editing &&
        projects.has(r.project) &&
        projects.get(r.project)!.permission === r.permission &&
        !['cancelled', 'reopened', 'failed'].includes(r.status),
    )
    .sort((a, b) => b.at - a.at)
    .map((r) => ({
      key: { project: r.project, run: r.id, revision: r.revision, permission: r.permission! },
      label:
        projects.get(r.project)!.name +
        ' · ' +
        r.objective.split('\n')[0].slice(0, 68) +
        ' · r' +
        r.revision +
        ' · ' +
        r.status.replaceAll('_', ' '),
    }))
}
export function usePrerequisite(scope?: string, choices: LinkedChoice[] = []) {
  const storage = 'prerequisite.' + scope
  const [after, save] = useState<Prerequisite | undefined>(() =>
    scope ? remember(storage, undefined) : undefined,
  )
  function change(value?: Prerequisite) {
    if (scope) keep(storage, value ?? null)
    save(value)
  }
  const selected =
    after &&
    choices.find(
      ({ key }) =>
        key.project === after.project &&
        key.run === after.run &&
        key.revision === after.revision &&
        key.permission === after.permission,
    )
  const stale = Boolean(after && !selected)
  const picker = (choices.length > 0 || after) && (
    <>
      <label className="linked-control">
        Start after
        <select
          value={stale ? 'stale' : (after?.run ?? '')}
          onChange={(e) => change(choices.find((c) => c.key.run === e.target.value)?.key)}
        >
          <option value="">No linked prerequisite</option>
          {stale && (
            <option value="stale" disabled>
              Review the changed revision
            </option>
          )}
          {choices.map((c) => (
            <option key={c.key.run} value={c.key.run}>
              {c.label}
            </option>
          ))}
        </select>
      </label>
      {after && (
        <p>
          Queues a new request until the linked project records its verified commit. Permissions and
          files remain separate.
        </p>
      )}
    </>
  )
  return {
    after,
    picker,
    stale,
    label: selected?.label ?? 'Review changed prerequisite',
    clear: () => change(),
  }
}

export function LinkedStatus({ run, ctx }: { run: Run; ctx: Context }) {
  const key = run.options?.after
  if (!key) return null
  const linked = ctx.state.links.some((l) => l.project === run.project && l.target === key.project)
  const other = linked && ctx.state.runs.find((r) => r.id === key.run && r.project === key.project)
  const chat = other && ctx.state.chats.find((c) => c.id === other.chat && c.project === key.project)
  if (!chat || !other) return <small>Linked revision unavailable</small>
  const project = ctx.state.projects.find((p) => p.id === key.project)
  const status =
    project?.permission === key.permission && other.revision === key.revision
      ? other.status.replaceAll('_', ' ')
      : 'revision changed'
  return (
    <button className="chip" onClick={() => ctx.navigate(forChat(chat))}>
      <span className="ellipsis">
        After {project?.name} · r{key.revision} · {status}
      </span>
    </button>
  )
}
