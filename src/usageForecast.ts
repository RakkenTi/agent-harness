import { readableRuns } from './historyAccess'
import type { Attempt, Run, State, Task } from './model'
import { requestedSelector } from './providerEvidence'
import { localStep, summarize, uniqueAttempts } from './usage'

function assignment(task: Task, run: Run) {
  const types = (task.paths ?? []).map(
    (path) => path.match(/\.([a-z0-9]+)$/i)?.[1].toLowerCase() ?? 'other',
  )
  return JSON.stringify([
    task.role,
    task.specialty,
    types.sort(),
    run.mode,
    !!run.editing,
    run.origin === 'proactive',
  ])
}

function route(a: Attempt) {
  return JSON.stringify([
    a.providerLane,
    a.runtimeModel || a.model,
    a.runtimeSelector || requestedSelector(a),
  ])
}

function range(values: number[]) {
  values.sort((a, b) => a - b)
  const mid = Math.floor(values.length / 2)
  const median = values.length % 2 ? values[mid] : values[mid - 1] / 2 + values[mid] / 2
  return { low: values[0], high: values.at(-1)!, median }
}

// Compare whole assignments, including retries. Use only evidence available
// before this assignment started, even when inspecting a past turn.
export function usageForecast(state: State, target: Attempt[]) {
  const steps = uniqueAttempts(target).filter((a) => !localStep(a))
  const first = steps[0]
  if (!first || !(first.runtimeSelector || requestedSelector(first))) return
  const project = state.projects.find((p) => p.id === first.project)
  if (project?.permission == null) return
  const runs = new Map(
    readableRuns(state)
      .filter(
        (r) =>
          r.project === first.project &&
          r.chat === first.chat &&
          r.branch === first.branch &&
          r.permission === project.permission,
      )
      .map((r) => [r.id, r]),
  )
  const run = runs.get(first.run)
  const tasks = state.tasks.filter(
    (t) =>
      runs.has(t.run) &&
      t.project === first.project &&
      t.chat === first.chat &&
      (t.branch == null || t.branch === first.branch),
  )
  const task = tasks.find((t) => t.id === first.task && t.run === first.run)
  if (!task || !run) return
  const key = route(first)
  const kind = assignment(task, run)
  const sameRoute = (a: Attempt, t: Task) =>
    a.run === t.run &&
    a.task === t.id &&
    a.project === first.project &&
    a.chat === first.chat &&
    a.branch === first.branch &&
    (a.usagePermission == null || a.usagePermission === project.permission) &&
    a.revision === t.revision &&
    a.role === t.role &&
    route(a) === key &&
    (!a.ownedPaths ||
      (a.ownedPaths.length === t.paths?.length && t.paths.every((path) => a.ownedPaths!.includes(path))))
  if (!steps.every((a) => sameRoute(a, task))) return

  const start = Math.min(...steps.map((a) => a.at))
  const groups = new Map<string, Attempt[]>()
  for (const a of uniqueAttempts(state.attempts)) {
    if (
      !runs.has(a.run) ||
      a.run === first.run ||
      a.project !== first.project ||
      a.chat !== first.chat ||
      a.branch !== first.branch
    )
      continue
    const list = groups.get(a.task) ?? []
    list.push(a)
    groups.set(a.task, list)
  }
  const samples = []
  for (const t of tasks) {
    const list = groups.get(t.id)
    if (
      !list ||
      t.status !== 'completed' ||
      t.attempts !== list.length ||
      assignment(t, runs.get(t.run)!) !== kind ||
      list.some(
        (a) =>
          a.run !== t.run ||
          !a.ended ||
          a.ended < a.at ||
          Math.max(a.ended, a.sampledAt ?? 0, a.updated ?? 0) >= start,
      )
    )
      continue
    const model = list.filter((a) => !localStep(a))
    if (
      !model.length ||
      model.some(
        (a) =>
          !sameRoute(a, t) || !a.runtimeModel || !a.runtimeSelector || a.usageStatus !== 'complete',
      )
    )
      continue
    const stats = summarize(model)
    if (stats.live || stats.complete !== model.length || !Number.isSafeInteger(stats.total))
      continue
    const at = Math.max(...list.map((a) => a.ended!))
    samples.push({
      at,
      elapsed: at - Math.min(...list.map((a) => a.at)),
      retried: model.length > 1,
      ...stats,
    })
  }
  const recent = samples.sort((a, b) => b.at - a.at).slice(0, 20)
  if (recent.length < 3) return
  return {
    count: recent.length,
    retried: recent.filter((s) => s.retried).length,
    elapsed: range(recent.map((s) => s.elapsed)),
    tokens: range(recent.map((s) => s.total)),
    credits:
      recent.every((s) => s.credits != null) && !summarize(steps).missing
        ? range(recent.map((s) => s.credits!))
        : undefined,
  }
}
