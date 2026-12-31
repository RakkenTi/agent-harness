import type { Attempt, Run, Task } from './model'
import { localStep, summarize, uniqueAttempts } from './usage'
import { routeLabel } from './providerEvidence'

export function repeatedFailure(event: NonNullable<Attempt['tools']>['recent'][number]) {
  // Historical tools only recorded command and exit state.
  return event.failed && (event.repeatedFailure ?? event.repeated)
}

// Native integration records the digest of every installed file. A patch alone
// also names deleted paths and does not prove what landed in the tested tree.
export function installed(run: Run | undefined, paths: string[]) {
  if (!run?.commit || !run.testedTree || run.technical !== 'verified') return []
  const assets = run.reviewedAssets
  if (!assets) return []
  const touched = new Set(paths)
  const moves = run.reviewedMoves
  return [...touched].flatMap((path) => {
    if (!Object.hasOwn(assets, path) || !/^[0-9a-f]{64}$/i.test(assets[path])) return []
    const prior = moves && Object.hasOwn(moves, path) ? moves[path] : undefined
    // Only name a deletion that belongs to this same visible patch.
    const from = prior && prior !== path && touched.has(prior) && !Object.hasOwn(assets, prior)
      ? prior : undefined
    return [{ path, digest: assets[path], from }]
  })
}

function allowanceWait(a: Attempt) {
  const since = (a as Attempt & { usageRecovery?: { since?: number } }).usageRecovery?.since
  return since != null && Number.isSafeInteger(since) && since > 0 && since <= a.at
    ? a.at - since
    : undefined
}

export function assignmentRows(tasks: Task[], runs: Run[], attempts: Attempt[], selected?: string) {
  const byRun = new Map(runs.map((r) => [r.id, r]))
  const permitted = (a: Attempt) =>
    a.usagePermission == null || a.usagePermission === byRun.get(a.run)?.permission
  const byTask = new Map(tasks.map((t) => [t.id, t]))
  const groups = new Map<string, Attempt[]>()
  const owners = new Map<string, Set<string>>()
  for (const t of tasks) {
    for (const path of t.patch?.touched ?? []) {
      const key = JSON.stringify([t.run, path])
      const ids = owners.get(key) ?? new Set<string>()
      ids.add(t.id)
      owners.set(key, ids)
    }
  }
  for (const a of uniqueAttempts(attempts)) {
    // A permission change can leave older receipts on a still-readable
    // assignment. Keep the numeric totals without joining old paths or tools.
    const key = JSON.stringify([a.project, a.chat, a.branch, a.run, a.task, permitted(a)])
    const list = groups.get(key) ?? []
    list.push(a)
    groups.set(key, list)
  }
  return [...groups]
    .map(([key, list]) => {
      list.sort((a, b) => a.at - b.at || a.id.localeCompare(b.id))
      const a = list[0]
      const id = a.task
      const t = byTask.get(id)
      const r = permitted(a) ? byRun.get(a.run) : undefined
      const run =
        r && r.project === a.project && r.chat === a.chat && r.branch === a.branch ? r : undefined
      const task =
        run &&
        t &&
        t.project === a.project &&
        t.chat === a.chat &&
        t.run === a.run &&
        (t.branch == null || t.branch === a.branch) &&
        !t.denied?.includes('read')
          ? t
          : undefined
      const historical = task && run ? [...new Set(list.flatMap((v) => v.ownedPaths ?? []))] : []
      const files = run ? [...new Set(task?.patch?.touched ?? [])] : []
      const reassigned =
        historical.some((p) => !task?.paths?.includes(p)) ||
        list.some((v) => v.revision != null && v.revision !== task?.revision)
      const worker = task?.specialty || task?.role || a.role
      const modelSteps = list.filter((v) => !localStep(v))
      const recoveries = list.filter((v) => localStep(v) && v.localCollection).length
      const last = list.at(-1)!
      const reused = !!(localStep(last) && last.localCollection && last.status === 'completed')
      const retries = modelSteps.slice(1)
      const failedRepeats = modelSteps.filter((v) =>
        v.tools?.recent.some(repeatedFailure),
      )
      const failed = list.filter((v) => ['blocked', 'failed', 'interrupted'].includes(v.status))
      const target = failedRepeats.at(-1) ?? failed.at(-1) ?? retries.at(-1)
      const outputs = task?.status === 'completed' ? installed(run, files) : []
      const direct =
        !!task &&
        files.length === 1 &&
        outputs.length === 1 &&
        !Object.hasOwn(run?.reviewedMoves ?? {}, outputs[0].path) &&
        !reassigned &&
        task.paths?.length === 1 &&
        task.paths[0] === outputs[0].path &&
        owners.get(JSON.stringify([a.run, outputs[0].path]))?.size === 1 &&
        modelSteps.length > 0 &&
        modelSteps.every(
          (v) =>
            v.revision != null && v.ownedPaths?.length === 1 && v.ownedPaths[0] === outputs[0].path,
        )
      const waits = list.map(allowanceWait).filter((n) => n != null)
      return {
        key,
        id,
        list,
        task,
        run,
        historical,
        files,
        reassigned,
        worker,
        modelSteps,
        retries,
        recoveries,
        reused,
        failedRepeats,
        failed,
        target,
        outputs,
        direct,
        waits,
        usage: summarize(list),
      }
    })
    .sort(
      (a, b) =>
        Number(b.id === selected) - Number(a.id === selected) || b.usage.total - a.usage.total,
    )
}
export type Assignment = ReturnType<typeof assignmentRows>[number]

// A native resume receipt names the preceding runtime turn. Never infer a
// continuation from chat order, timestamps or similar token counts.
export function contextChanges(rows: Assignment[]) {
  const samples = rows.flatMap(({ run, task, modelSteps }) => {
    if (!run || !task || run.permission == null) return []
    return modelSteps.flatMap((a) => {
      const boundary = a.usageBoundary
      if (!a.thread || !a.runtimeTurn || boundary?.thread !== a.thread ||
          a.usagePermission !== run.permission || a.status !== 'completed' ||
          a.usageStatus === 'reset' || !a.runtimeModel || !a.runtimeSelector ||
          !Number.isSafeInteger(boundary.startedTurns) || boundary.startedTurns! < 0 ||
          !Number.isSafeInteger(a.window) || !Number.isSafeInteger(a.context) ||
          a.window! <= 0 || a.context! < 0 || a.context! > a.window!) return []
      const scope = JSON.stringify([a.project, a.chat, a.branch, a.usagePermission,
        a.thread, a.providerLane, a.runtimeModel, a.runtimeSelector, a.window])
      return [{ a, scope, turn: run.turn, prior: boundary.runtimeTurn,
        index: boundary.startedTurns!, count: a.context! }]
    })
  })
  const byTurn = new Map<string, typeof samples[number] | null>()
  for (const sample of samples) {
    const key = JSON.stringify([sample.scope, sample.a.runtimeTurn])
    byTurn.set(key, byTurn.has(key) ? null : sample)
  }
  return samples.flatMap((next) => {
    if (!next.prior || byTurn.get(JSON.stringify([next.scope, next.a.runtimeTurn])) !== next) return []
    const prev = byTurn.get(JSON.stringify([next.scope, next.prior]))
    if (!prev || prev.index + 1 !== next.index || prev.a.at > next.a.at) return []
    return [{ prev, next, delta: next.count - prev.count }]
  }).sort((x, y) => y.next.a.at - x.next.a.at)
}

// Compare bounded observations only in the original worker's authorized
// checkout. A fresh thread can legitimately need the same inputs again.
export function freshThreadReads(row: Assignment) {
  const { task, run } = row
  if (!task || !run || !task.worker || !run.branch || run.permission == null || row.reassigned)
    return []
  const firstSeen = new Map<string, string>()
  // An explicit retry rotates the worker token. Match that case only when
  // both native preflight receipts attest to the same assignment and inputs.
  const current = row.modelSteps.findLast((a) => a.worker === task.worker)
  const binding = current?.mediaSetup?.assignment
  return row.modelSteps.flatMap((a) => {
    const boundary = a.usageBoundary
    if (
      !a.thread ||
      (a.worker !== task.worker && (!binding || a.mediaSetup?.assignment !== binding)) ||
      a.usagePermission !== run.permission ||
      a.revision !== task.revision ||
      a.branch !== run.branch ||
      !boundary?.writable ||
      boundary.startedTurns !== 0 ||
      boundary.thread !== a.thread ||
      !boundary.roots?.length ||
      !a.ownedPaths?.length ||
      a.ownedPaths.length !== task.paths?.length ||
      !task.paths.every((p) => a.ownedPaths!.includes(p))
    ) return []
    let calls = 0
    let bytes = 0
    for (const t of a.tools?.recent ?? []) {
      if (t.failed || !t.readTag || !t.readBytes || !Number.isSafeInteger(t.readBytes) || t.readBytes < 1)
        continue
      const key = JSON.stringify([boundary.roots, a.mediaSetup?.assignment, t.readTag, t.readBytes])
      const previous = firstSeen.get(key)
      if (!previous) firstSeen.set(key, a.thread)
      else if (previous !== a.thread) {
        calls++
        bytes += t.readBytes
      }
    }
    return calls ? [{ attempt: a, calls, bytes }] : []
  })
}

export function comparisons(rows: Assignment[]) {
  const result = new Map<string, { label: string; items: Assignment[] }>()
  for (const item of rows) {
    const { task, run, modelSteps, usage, reassigned, outputs, files } = item
    if (
      !task ||
      !run ||
      reassigned ||
      !modelSteps.length ||
      usage.live ||
      task.status !== 'completed'
    )
      continue
    const first = modelSteps[0]
    if (
      modelSteps.some(
        (a) =>
          a.providerLane !== first.providerLane ||
          routeLabel(a) !== routeLabel(first) ||
          a.resolvedMode !== first.resolvedMode,
      )
    )
      continue
    const paths = outputs.length ? outputs.map((o) => o.path) : files
    const kinds = [
      ...new Set(paths.map((p) => p.match(/\.([a-z0-9]+)$/i)?.[1].toLowerCase() ?? 'other')),
    ].sort()
    const tools = [...new Set(modelSteps.flatMap((a) => Object.keys(a.tools?.groups ?? {})))].sort()
    const fields = [
      item.worker,
      kinds.join(', ') || 'No collected files',
      routeLabel(first),
      run.mode,
      first.resolvedMode,
      run.technical,
      run.user,
      tools.join(', ') || 'Tools unknown',
    ]
    const key = JSON.stringify([
      run.project,
      run.chat,
      run.branch,
      task.role,
      first.providerLane,
      fields,
      item.direct,
    ])
    const entry = result.get(key) ?? { label: fields.filter(Boolean).join(' · '), items: [] }
    entry.items.push(item)
    result.set(key, entry)
  }
  return [...result].filter(([, { items }]) => items.length >= 2)
}
