import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { type AstraMode, type Options, type ProviderSelection, type Task, errorText, formatTime } from './model'
import { WorkerProviderSelector } from './Providers'
import type { Context } from './App'

type Selection = { resolvedMode: 'standard' | 'persistent'; modeReason: string }
const names = { auto: 'Auto', standard: 'Standard Astra', persistent: 'Persistent Astra' }
function Select({
  label,
  value,
  change,
}: {
  label: string
  value: AstraMode
  change: (m: AstraMode) => void
}) {
  return (
    <label>
      {label}
      <select value={value} onChange={(e) => change(e.target.value as AstraMode)}>
        {(['auto', 'standard', 'persistent'] as const).map((m) => (
          <option value={m} key={m}>
            {names[m]}
          </option>
        ))}
      </select>
    </label>
  )
}
export function activeWorkerModes(options: Options): Record<string, AstraMode> {
  if (options.mode !== 'swarm') return {}
  return Object.fromEntries(
    Object.entries(options.workerModes ?? {}).filter(
      ([id]) => Number(id) >= 1 && Number(id) <= options.count,
    ),
  )
}
export function AstraPicker({
  options,
  patch,
  text,
}: {
  options: Options
  patch: (v: Partial<Options>) => void
  text: string
}) {
  const [choice, recommend] = useState<Selection & { text: string }>()
  const mode = choice?.text === text ? choice : undefined
  const request = options.astra ?? 'auto'
  const team = options.mode === 'swarm'
  const strategySelects = options.strategy === 'fast' || options.strategy === 'economy'
  useEffect(() => {
    let gone = false
    if (request === 'auto' && !team && !strategySelects) {
      void invoke<Selection>('resolve_mode', { text })
        .then((result) => {
          if (!gone) recommend({ ...result, text })
        })
        .catch(() => {
          if (!gone) recommend(undefined)
        })
    }
    return () => {
      gone = true
    }
  }, [request, text, team, strategySelects])
  const persistent =
    request === 'persistent' ||
    (request === 'auto' && !team && !strategySelects && mode?.resolvedMode === 'persistent')
  return (
    <>
      <Select
        label={team ? 'Default for workers' : 'Astra mode'}
        value={request}
        change={(astra) => patch({ astra })}
      />
      {team && (
        <details>
          <summary>Per-worker overrides</summary>
          <p>Auto resolves separately when each assignment is known.</p>
          {Array.from({ length: options.count }, (_, i) => (
            <Select
              key={i}
              label={'Worker ' + (i + 1)}
              value={options.workerModes?.[i + 1] ?? request}
              change={(m) => patch({ workerModes: { ...options.workerModes, [i + 1]: m } })}
            />
          ))}
        </details>
      )}
      {!team && !strategySelects && request === 'auto' && mode && (
        <small>
          {names[mode.resolvedMode]} · {mode.modeReason}
        </small>
      )}
      {!persistent &&
        (team || strategySelects || request === 'standard' || mode?.resolvedMode === 'standard') &&
        !Object.values(activeWorkerModes(options)).includes('persistent') && (
          <label>
            {team ? 'Standard reasoning' : 'Reasoning'}
            <select
              value={options.effort ?? 'medium'}
              onChange={(e) => patch({ effort: e.target.value })}
            >
              <option value="medium">Medium</option>
              <option value="high">High</option>
              <option value="xhigh">Extra high</option>
              <option value="max">Maximum</option>
            </select>
          </label>
        )}
    </>
  )
}
export function WorkerMode({ task, ctx }: { task: Task; ctx: Context }) {
  const [error, report] = useState('')
  if (['verification', 'coordinator'].includes(task.role)) return null
  const change = async (mode: AstraMode) => {
    report('')
    try {
      const c = ctx.state.chats.find((c) => c.id === task.chat)
      if (!c) throw Error('Open the original conversation.')
      await ctx.act(
        { kind: 'setMode', task: task.id, revision: task.revision, mode },
        { chat: c.id, project: c.project, expected: c.revision, branch: c.branch },
      )
    } catch (e) {
      report(errorText(e))
    }
  }
  const pending = !['completed', 'stopping', 'cancelled'].includes(task.status)
  const run = ctx.state.runs.find((r) => r.id === task.run)
  const provider = task.provider ?? run?.options?.provider
  const editable =
    ['queued', 'blocked', 'interrupted', 'paused', 'cancelled'].includes(task.status) &&
    !!run &&
    !run.side &&
    !run.options?.hub &&
    !run?.commit &&
    !task.committing &&
    !task.retryCollection
  const modelTask = [
    'planner',
    'assistant',
    'implementer',
    'researcher',
    'advisor',
    'lead',
    'teamLead',
    'critic',
  ].includes(task.role)
  const message = ctx.state.messages?.find((m) => m.run === task.run && m.role === 'user')
  const unchangedBrief =
    task.role === 'researcher' &&
    run?.options?.textResearch &&
    run.options.access === 'read' &&
    !run.editing &&
    run.mode === 'swarm' &&
    run.revision === 1 &&
    task.attempts === 0 &&
    task.revision === task.briefRevision &&
    task.objective === run.objective
  const textOnly =
    (['planner', 'assistant'].includes(task.role) || unchangedBrief) &&
    !run?.background &&
    !(run?.attachments ?? message?.attachments)?.length
  const partial = task.role === 'researcher' && run?.options?.textResearch && !run.editing &&
    run.options.access === 'read' && run.revision === 1 && task.attempts === 1 &&
    task.briefRevision === task.revision && task.status !== 'queued' && task.attempt
    ? ctx.state.attempts?.find(a => a.id === task.attempt && a.project === task.project &&
      a.chat === task.chat && a.run === task.run && a.task === task.id && a.worker === task.worker)
    : undefined
  const apply = async (provider: ProviderSelection, checkpoint?: string) => {
    const chat = ctx.state.chats.find((c) => c.id === task.chat)
    if (
      !editable ||
      !chat ||
      chat.archived ||
      chat.project !== task.project ||
      (task.branch && chat.branch !== task.branch)
    )
      throw Error('Open the original conversation and wait for this worker to stop.')
    await ctx.act(
      { kind: 'setProvider', task: task.id, revision: task.revision, provider,
        ...(checkpoint ? { checkpoint } : {}) },
      { chat: chat.id, project: chat.project, expected: chat.revision, branch: chat.branch },
    )
  }
  const label =
    task.resolvedMode === 'persistent'
      ? 'Persistent Astra'
      : task.ultra
        ? 'Astra Ultra'
        : 'Standard Astra'
  return (
    <section>
      <p>
        <strong>Native setting · {label}</strong> · {task.modeReason ?? 'Awaiting assignment'}
      </p>
      {modelTask && (
        <>
          {task.usageWait?.routed && task.usageWait.lane && (
            <small>Held route · {task.usageWait.lane} · Keep this route in the worker order to verify its coverage.</small>
          )}
          {task.usageWait?.lastProbe && (
            <small>Last coverage check · {formatTime(task.usageWait.lastProbe)}
              {task.usageWait.verifiedLane && task.usageWait.verifiedUntil && task.usageWait.verifiedUntil > Date.now()
                ? ' · Verified for ' + task.usageWait.verifiedLane + ' pending dispatch checks'
                : ' · Fresh confirmation required before dispatch'}
            </small>
          )}
          {provider && (
            <small>
              {task.provider ? 'Worker' : 'Request'} ·{' '}
              {provider.order?.length === 0
                ? 'Pause provider work'
                : provider.order
                  ? 'Custom provider order'
                  : provider.team
                    ? 'Team preset'
                    : 'Inherited order'}{' '}
              · v{provider.revision}
            </small>
          )}
          {task.researchReceipt && (
            <small>Approved offline continuation · {task.researchReceipt.bytes.toLocaleString()} bytes · No API fallback</small>
          )}
          {editable ? (
            <WorkerProviderSelector
              key={task.id}
              retainedEdit={!!task.apiCheckpoint}
              offlineSource={partial?.text ? {
                id: partial.id, lane: partial.providerLane,
                brief: task.objective, focus: task.specialty, output: partial.text,
                held: !!task.usageWait,
                eligible: !!partial.researchOutput && !partial.researchToolEvent && !partial.tools,
              } : undefined}
              nativeWorker={{ task: task.id, revision: task.revision }}
              project={task.project}
              role={task.role}
              worker={/^[a-zA-Z0-9_-]{1,100}$/.test(task.worker || '') ? task.worker : task.id}
              slot={task.number}
              job={task.run}
              capabilities={[textOnly || task.researchReceipt ? 'text' : 'tools']}
              {...provider}
              onApply={apply}
            />
          ) : (
            pending && (
              <small>
                Provider changes require an inactive worker with a pending model assignment.
              </small>
            )
          )}
        </>
      )}
      {pending && task.role !== 'compact' && (
        <>
          <Select label="Worker mode" value={task.astra ?? 'auto'} change={change} />
          {((task.resolvedMode === 'persistent' &&
            (task.status === 'blocked' || ctx.cap?.persistent === false)) ||
            (task.ultra && (task.status === 'blocked' || ctx.cap?.ultra === false))) && (
            <>
              <p>{task.reason} Work stays in this worker’s folder.</p>
              <button onClick={() => change('standard')}>Use Standard Astra for this worker</button>
            </>
          )}
        </>
      )}
      {error && (
        <p className="warning" role="alert">
          {error}
        </p>
      )}
    </section>
  )
}
