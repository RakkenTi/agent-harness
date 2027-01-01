import { useState } from 'react'
import type { Context } from './App'
import { type Task, errorText } from './model'

const permissions = {
  read: 'Reading',
  isolatedEdit: 'Worktree edits',
  integrate: 'Integration',
  push: 'Git pushes',
  terminal: 'Terminals',
  editor: 'External editor',
  gameTest: 'Project tests and game captures',
  connectorRead: 'Connector reads',
  connectorWrite: 'Connector writes',
  installLocal: 'Local installs',
  installMachine: 'Machine installs',
  publish: 'Release publishing',
  announce: 'Announcements',
}
export function PreferencesPanel({ ctx, task, page }: { ctx: Context; task?: Task; page?: boolean }) {
  const [area, select] = useState('global')
  const [error, report] = useState('')
  const [pending, set] = useState(false)
  const target = task?.id ?? area
  const general = ctx.state.settings.find((s) => s.id === 'global')!
  const current = task ?? (area === 'global' ? general : ctx.project)
  async function update(key: string, value: unknown) {
    report('')
    set(true)
    try {
      await ctx.act({
        kind: 'configure',
        key,
        value,
        target,
        version: current.preferencesRevision ?? 0,
      })
    } catch (e) {
      report(errorText(e))
    } finally {
      set(false)
    }
  }
  const denied = current.denied ?? []
  const levels = ctx.cap?.efforts?.length ? ctx.cap.efforts : ['medium', 'high', 'xhigh', 'max']
  const efforts = levels.map((v) => (
    <option key={v} value={v}>
      {v === 'xhigh' ? 'Extra high' : v[0].toUpperCase() + v.slice(1)}
    </option>
  ))
  return (
    <details data-page={page} open={page}>
      <summary>{task ? 'Task settings' : 'Workers and context'}</summary>
      {error && (
        <p className="warning" role="alert">
          {error}
        </p>
      )}
      <fieldset className="stack" disabled={pending}>
        {!task && (
          <>
            <label>
              Apply to
              <select
                value={area}
                onChange={(e) => {
                  report('')
                  select(e.target.value)
                }}
              >
                <option value="global">All projects</option>
                <option value="project">{ctx.project.name}</option>
              </select>
            </label>
            <label>
              Concurrent workers
              <select
                value={current.workers ?? general.workers}
                onChange={(e) => update('workers', Number(e.target.value))}
              >
                {Array.from({ length: 32 }, (_, i) => (
                  <option key={i} value={i + 1}>
                    {i + 1}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Compact at
              <select
                value={current.threshold ?? general.threshold}
                onChange={(e) => update('threshold', Number(e.target.value))}
              >
                <option value={0}>Automatic</option>
                {Array.from({ length: 41 }, (_, i) => (
                  <option key={i} value={i + 50}>
                    {i + 50}%
                  </option>
                ))}
              </select>
            </label>
            <p>
              Capacity {ctx.cap?.window?.toLocaleString() ?? 'unknown'} tokens. Each worker keeps a
              continuity checkpoint before sending a turn.
            </p>
          </>
        )}
        {task && (
          <label>
            Priority
            <select value={task.priority} onChange={(e) => update('priority', e.target.value)}>
              {['low', 'normal', 'high', 'urgent'].map((p) => (
                <option value={p} key={p}>
                  {p}
                </option>
              ))}
            </select>
          </label>
        )}
        {(!task ||
          (!['verification', 'coordinator'].includes(task.role) &&
            task.resolvedMode !== 'persistent')) && (
          <label>
            Minimum reasoning
            <select
              value={current.effort ?? general.effort ?? 'medium'}
              onChange={(e) => update('effort', e.target.value)}
            >
              {efforts}
            </select>
          </label>
        )}
        {!task && (
          <details>
            <summary>Reasoning by role</summary>
            {[
              'assistant',
              'planner',
              'implementer',
              'critic',
              'researcher',
              'advisor',
              'teamLead',
              'lead',
            ].map((role) => (
              <label className="row" key={role}>
                {role}
                <select
                  value={current.roleEffort?.[role] ?? current.effort ?? general.effort ?? 'medium'}
                  onChange={(e) =>
                    update('roleEffort', { ...current.roleEffort, [role]: e.target.value })
                  }
                >
                  {efforts}
                </select>
              </label>
            ))}
          </details>
        )}
        <details>
          <summary>Restricted operations · {denied.length}</summary>
          <p>
            Checked operations are blocked. Inherited restrictions and approval requirements still
            apply.
          </p>
          <div className="columns">
            {Object.entries(permissions).map(([key, label]) => (
              <label key={key}>
                <input
                  type="checkbox"
                  checked={denied.includes(key)}
                  onChange={(e) =>
                    update(
                      'denied',
                      e.target.checked ? [...denied, key] : denied.filter((x) => x !== key),
                    )
                  }
                />
                {label}
              </label>
            ))}
          </div>
        </details>
        {!task && area === 'global' && (
          <>
            <details>
              <summary>Swarm and editing limits</summary>
              <div className="stack">
                {(
                  [
                    ['workerCpu', 'CPU per worker', 35, [10, 20, 25, 35, 50, 75, 100]],
                    ['renderSlots', 'Concurrent 3D or video workers', 1, [1, 2, 3, 4]],
                    [
                      'workerMinutes',
                      'Minutes per attempt',
                      90,
                      [5, 15, 30, 60, 90, 120, 180, 240, 360],
                    ],
                    [
                      'workerTokens',
                      'Tokens per worker',
                      null,
                      [50000, 100000, 200000, 300000, 500000, 1000000, 2000000, 0],
                    ],
                    [
                      'runTokens',
                      'Tokens per run',
                      null,
                      [100000, 300000, 600000, 900000, 1500000, 3000000, 5000000, 0],
                    ],
                  ] as const
                ).map(([key, label, initial, choices]) => {
                  const raw = general[key] ?? initial
                  const value = raw == null ? 'auto' : Number(raw)
                  return (
                    <label key={key}>
                      {label}
                      <select
                        value={value}
                        onChange={(e) =>
                          update(key, e.target.value === 'auto' ? null : Number(e.target.value))
                        }
                      >
                        {initial === null && <option value="auto">Auto · warn in chat runs</option>}
                        {Array.from(
                          new Set<number>([
                            ...choices,
                            ...(typeof value === 'number' ? [value] : []),
                          ]),
                        ).map((n) => (
                          <option key={n} value={n}>
                            {n === 0
                              ? 'Off'
                              : n.toLocaleString() + (key === 'workerCpu' ? '%' : '')}
                          </option>
                        ))}
                      </select>
                    </label>
                  )
                })}
                <small>
                  CPU and time limits apply to new attempts. Render slots cover assigned 3D and
                  video files. Other workers can run alongside them.
                </small>
                <small>
                  Auto shows high usage in Activity and lets chat runs continue. For unattended
                  tasks, Auto stops at 300,000 uncached or 1,200,000 total tokens per worker and
                  900,000 uncached or 3,600,000 total per run. Numeric limits always count all
                  tokens, including cache and retries. Daily limits still apply.
                </small>
              </div>
            </details>
            <label>
              Text size
              <select
                value={general.textScale ?? 100}
                onChange={(e) => update('textScale', Number(e.target.value))}
              >
                {[85, 90, 100, 110, 120, 130, 145, 160].map((p) => (
                  <option key={p} value={p}>
                    {p}%
                  </option>
                ))}
              </select>
            </label>
          </>
        )}
      </fieldset>
    </details>
  )
}
