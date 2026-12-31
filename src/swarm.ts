import { type Run, type Task, type Attempt, type RecordRow, running } from './model'

export type Step = { kind: 'runs' | 'tasks' | 'inbox' | 'plans'; id: string; status: string; at: number }
export type Unit = { id: string; name: string; status: string; members: Task[] }
export type Point = { x: number; y: number }

export const labels: Record<string, string> = {
  teamLead: 'Team lead',
  verification: 'Verification',
  critic: 'Critic',
  coordinator: 'Integration',
  lead: 'Synthesis',
  implementer: 'Worker',
  advisor: 'Investigator',
  compact: 'Compaction',
}
export const title = (t: Task) =>
  t.specialty?.trim() ||
  (labels[t.role] ?? t.role[0]?.toUpperCase() + t.role.slice(1)) + (t.number ? ' ' + t.number : '')
export const phase = (s: string) => s.replaceAll('_', ' ')
export const active = (s: string) => ['working', 'redirecting', 'verifying'].includes(s)
export function workerSignal(t: Task, tasks: Task[], attempt?: Attempt) {
  if (t.status === 'queued') {
    if (t.usageWait) return 'Waiting for allowance'
    const pending = t.dependencies?.find(id => tasks.some(d => d.id === id && d.status !== 'completed'))
    if (pending) return 'Waiting on ' + title(tasks.find(d => d.id === pending)!)
  }
  if (!active(t.status) || !attempt || !active(attempt.status) || attempt.task !== t.id ||
      (attempt.revision != null && t.revision !== attempt.revision)) return ''
  const sample = attempt.workload
  if (!sample) return ''
  const { frame, frames } = sample
  if (frame != null && frames != null && Number.isSafeInteger(frame) && Number.isSafeInteger(frames) &&
      frames > 0 && frame >= 0 && frame <= frames) return frame + '/' + frames + ' frame files'
  if (sample.progress === 'Assigned output grew') return 'Output grew'
  return ''
}
export const attention = (s: string) => ['blocked', 'failed', 'interrupted'].includes(s)
export function tone(status: string, role?: string) {
  if (attention(status)) return 'issue'
  if (active(status))
    return ['critic', 'verification'].includes(role ?? '') || status === 'verifying'
      ? 'review'
      : 'busy'
  return status === 'completed' || status === 'ready_to_test' ? 'done' : 'rest'
}
export function elapsed(ms: number) {
  const secs = Math.max(0, Math.floor(ms / 1000))
  if (secs < 60) return secs + 's'
  return secs < 3600
    ? Math.floor(secs / 60) + 'm ' + (secs % 60) + 's'
    : Math.floor(secs / 3600) + 'h ' + Math.floor((secs % 3600) / 60) + 'm'
}
export function groupStatus(team: Task[]) {
  return (
    team.find((t) => attention(t.status))?.status ??
    team.find((t) => active(t.status))?.status ??
    team.find((t) => t.status !== 'completed')?.status ??
    'completed'
  )
}
export function clusters(tasks: Task[]): Unit[] {
  const one = (t: Task) => ({ id: t.id, name: title(t), status: t.status, members: [t] })
  if (tasks.length <= 8) return tasks.map(one)
  const groups = new Map<string, Task[]>()
  for (const t of tasks) {
    const name = t.team
      ? 'Team ' + t.team
      : ['verification', 'critic', 'coordinator', 'lead', 'teamLead'].includes(t.role)
        ? 'Review & delivery'
        : t.role === 'planner'
          ? 'Planning'
          : 'Other workers'
    if (!groups.has(name)) groups.set(name, [])
    groups.get(name)!.push(t)
  }
  // Keep the overview legible even across several rounds of new assignments.
  const entries = [...groups]
  const step = Math.ceil(entries.length / 9)
  const units: Unit[] = []
  for (let i = 0; i < entries.length; i += step) {
    const part = entries.slice(i, i + step)
    const group = part.flatMap(([, team]) => team)
    const name = part.map(([label]) => label).join(' / ')
    if (group.length === 1) units.push(one(group[0]))
    else units.push({ id: 'group:' + name, name, status: groupStatus(group), members: group })
  }
  return units
}
export function frame(
  steps: Step[],
  index: number,
  run: Run,
  tasks: Task[],
  messages: RecordRow[],
  plans: RecordRow[] = [],
) {
  const states = new Map<string, string>()
  let planId: string | undefined
  for (let i = 0; i <= index && i < steps.length; i++) {
    const e = steps[i]
    if (e.kind === 'plans') planId = e.status ? e.id : undefined
    states.set(e.kind + e.id, e.status)
  }
  // Use event sequence, not timestamps. Reassignment and a transition can share a millisecond.
  const plan = planId && plans.find(p => p.id === planId && p.run === run.id &&
    p.project === run.project && p.chat === run.chat && (p.branch == null || p.branch === run.branch))
  const recorded = new Map<string, Partial<Task>>()
  if (plan && Array.isArray(plan.tasks)) {
    for (const task of plan.tasks) if (typeof task?.id === 'string') recorded.set(task.id, task)
  }
  const legacy = !steps.some(s => s.kind === 'plans')
  const view = tasks
    .filter((t) => states.get('tasks' + t.id))
    .map((t) => {
      const snapshot = recorded.get(t.id)
      return {
        ...t, status: states.get('tasks' + t.id)!,
        role: snapshot?.role ?? t.role,
        specialty: legacy ? t.specialty : snapshot?.specialty,
        number: snapshot?.number ?? t.number,
        team: snapshot?.team ?? undefined,
        paths: [], dependencies: snapshot?.dependencies ?? [],
      }
    })
  return {
    tasks: view,
    legacy,
    run: {
      ...run,
      status: states.get('runs' + run.id) ?? (view.length ? groupStatus(view) : 'queued'),
    },
    messages: messages
      .filter((m) => states.get('inbox' + m.id))
      .map((m) => ({ ...m, status: states.get('inbox' + m.id) })),
  }
}
export function positions(count: number): Point[] {
  // Symmetric layouts leave a clear line for the coordinator label.
  const places: Record<number, number[][]> = {
    1: [[50, 13]],
    2: [
      [20, 36],
      [80, 36],
    ],
    3: [
      [19, 21],
      [81, 21],
      [50, 80],
    ],
    4: [
      [20, 18],
      [80, 18],
      [20, 73],
      [80, 73],
    ],
    5: [
      [23, 15],
      [77, 15],
      [16, 60],
      [84, 60],
      [50, 81],
    ],
    6: [
      [22, 13],
      [78, 13],
      [14, 45],
      [86, 45],
      [25, 79],
      [75, 79],
    ],
    7: [
      [20, 13],
      [80, 13],
      [13, 45],
      [87, 45],
      [19, 79],
      [50, 81],
      [81, 79],
    ],
    8: [
      [19, 13],
      [50, 11],
      [81, 13],
      [13, 45],
      [87, 45],
      [19, 79],
      [50, 81],
      [81, 79],
    ],
    9: [
      [17, 12],
      [50, 10],
      [83, 12],
      [12, 42],
      [88, 42],
      [12, 75],
      [37, 82],
      [63, 82],
      [88, 75],
    ],
  }
  return (places[count] ?? []).map(([x, y]) => ({ x, y }))
}
export const focusRun = (runs: Run[], chat: string) =>
  runs.find((r) => r.chat === chat && running(r.status)) ??
  runs.find((r) => running(r.status)) ??
  runs.find((r) => r.chat === chat) ??
  runs[0]
