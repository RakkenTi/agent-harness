import type { Attempt, Draft, Message, Options, Run, Scope } from './model'

export function draftChoices(draft: Draft, trusted: boolean, permission?: number): Options {
  const choices = draft.options
  const fresh = !draft.text && !draft.attachments.length && !draft.stamp
  const write =
    trusted && (choices ? choices.access === 'write' && draft.permission === permission : fresh)
  return {
    mode: choices?.mode ?? 'auto',
    strategy: choices?.strategy ?? 'automatic',
    strategySlots: choices?.strategySlots || 2,
    count: choices?.count ?? 3,
    priority: choices?.priority ?? 'normal',
    route: choices?.target ? 'steer' : (choices?.route ?? 'auto'),
    target: choices?.target || undefined,
    access: write ? 'write' : 'read',
    effort: choices?.effort || 'medium',
    astra: choices?.astra ?? 'auto',
    workerModes: choices?.workerModes ?? {},
    ...(choices?.provider ? { provider: choices.provider } : {}),
  }
}

// Change the route in the same draft update as the worker selection. A
// restarted composer must never mistake a correction for a new assignment.
export function messageWorker(
  draft: Draft,
  trusted: boolean,
  permission: number,
  target: string,
): Draft {
  return {
    ...draft,
    options: { ...draftChoices(draft, trusted, permission), target, route: 'steer' },
    permission,
    stamp: Math.max(Date.now(), draft.stamp + 1),
  }
}

// A completed planner or research task also has a thread. Only a verified
// reply on the main branch can continue the visible conversation.
export function canCompactBranch(
  scope: Scope,
  permission: number,
  messages: Message[],
  runs: Run[],
  attempts: Attempt[],
) {
  const last = messages.at(-1)
  if (!last?.run || last.role !== 'assistant' || last.chat !== scope.chat) return false
  const run = runs.find((r) => r.id === last.run)
  if (
    !run ||
    run.permission !== permission ||
    run.project !== scope.project ||
    run.branch !== scope.branch
  )
    return false
  return attempts.some(
    (a) =>
      a.run === run.id &&
      a.chat === scope.chat &&
      a.branch === scope.branch &&
      a.project === scope.project &&
      a.status === 'completed' &&
      (a.role === 'assistant' || a.role === 'compact') &&
      Boolean(a.thread && a.resumeVersion && a.historyThrough && a.checkpoint) &&
      a.runtimeSandbox === 'read-only' &&
      a.continuityValid !== false,
  )
}
