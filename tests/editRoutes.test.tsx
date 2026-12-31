// @vitest-environment jsdom
import { it, expect, vi, afterEach } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { EditRoutes } from '../src/EditRoutes'
import { Controls } from '../src/Timeline'
import type { Context } from '../src/App'
import type { Run, Task } from '../src/model'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => { cleanup(); vi.resetAllMocks() })
const scope = { project: 'project', chat: 'chat', branch: 'branch' }
const run = { ...scope, id: 'edit', revision: 1, permission: 5, editing: true,
  options: { reviewRoutes: true }, status: 'paused' } as Run
const tasks = ['implementer', 'implementer', 'verification', 'critic', 'coordinator'].map((role, i) => ({
  ...scope, id: 't' + i, worker: 'w' + i, run: run.id, role, status: 'paused', revision: 1,
  paths: i < 2 ? [i + '.txt'] : [], number: i < 2 ? i + 1 : 0,
  routeReview: i < 2 || i === 3, attempts: 0,
})) as Task[]
const settings = {
  revision: 6, policy: { enabled: true, teams: [{ id: 'team', name: 'Editors' }] },
  lanes: [
    { id: 'native', provider: 'Codex', model: 'Astra', billing: 'subscription' },
    { id: 'backup', provider: 'Backup', model: 'Model', billing: 'balance' },
  ],
}
const data = {
  revision: 6, enabled: true, order: ['native', 'backup'], nativeSelector: 'high', source: 'team-role',
  team: 'team', lane: 'native', checks: [{ lane: 'native', status: 'ready', reason: 'Verified' }],
}
const reviews = [{ task: 't0', stamp: 'a' }, { task: 't1', stamp: 'b' }]
const page = { revision: 6, rows: [
  { ...reviews[0], revision: 1, data },
  { ...reviews[1], revision: 1, data: { ...data, nativeSelector: 'medium', source: 'worker' } },
  { task: 't3', revision: 1, hold: 'Refresh this choice.' },
] }
function setup() {
  const ctx = {
    act: vi.fn().mockResolvedValue({}), follow: vi.fn(),
    state: { projects: [{ id: scope.project, trusted: true, permission: 5 }], tasks, attempts: [],
      chats: [{ id: scope.chat, project: scope.project, branch: scope.branch, revision: 8 }] },
  } as unknown as Context
  vi.mocked(invoke).mockImplementation(async (_name, args) =>
    (args as {request:{op:string}}).request.op === 'get' ? settings : page)
  return { ctx, run, tasks, attempts: new Map(), select: vi.fn() }
}
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))

it('previews effective orders without dispatch and resumes only the stamped group', async () => {
  const props = setup()
  render(<EditRoutes {...props} />)
  expect(invoke).not.toHaveBeenCalled()
  click('Preview routes')
  await screen.findByText('Resume 2 reviewed workers')
  expect(invoke).toHaveBeenCalledWith('providers', { request: { op: 'editPreview', ...scope, run: run.id, revision: 1 } })
  expect(screen.getByText('Editors · Team role')).toBeTruthy()
  expect(screen.getByText('Editors · Custom order')).toBeTruthy()
  expect(screen.getByText(/Astra · high · Subscription/)).toBeTruthy()
  expect(screen.getByText(/Astra · medium · Subscription/)).toBeTruthy()
  expect(screen.getAllByText(/Backup · Model · API balance/)).toHaveLength(2)
  expect(screen.getAllByText('Local step')).toHaveLength(2)
  expect(screen.getByText('Refresh this choice.')).toBeTruthy()
  expect(screen.queryByText('Resume Critic')).toBeNull()
  expect(props.ctx.act).not.toHaveBeenCalled()
  click('Worker 1')
  expect(props.select).toHaveBeenCalledWith('t0')
  click('Resume 2 reviewed workers')
  expect(props.ctx.act).toHaveBeenCalledWith({ kind: 'resumeRoutes', run: run.id, reviews }, { ...scope, expected: 8 })
  await waitFor(() => expect(screen.queryByText('Resume Worker 1')).toBeNull())
})

it('shows the assignment and keeps route approval separate from coverage', async () => {
  const props = setup()
  const held: Task = { ...tasks[0], objective: 'Update the timing rule',
    usageWait: { kind: 'subscription', automatic: false } }
  render(<EditRoutes {...props} tasks={[held, ...tasks.slice(1)]} />)
  click('Preview routes')
  expect(await screen.findByText('Update the timing rule')).toBeTruthy()
  expect(screen.getByText(/keeps the usage hold/)).toBeTruthy()
  click('Resume Worker 1')
  expect(props.ctx.act).toHaveBeenCalledWith({kind:'resumeRoutes',run:run.id,reviews:[reviews[0]]}, {...scope, expected:8})
  await waitFor(() => expect(screen.queryByText('Resume Worker 1')).toBeNull())
})

it('queues a single chosen worker and discards a rejected preview', async () => {
  const props = setup()
  vi.mocked(props.ctx.act).mockRejectedValueOnce(Error('Settings changed. Preview again.'))
  render(<EditRoutes {...props} />)
  click('Preview routes')
  await screen.findByText('Resume Worker 2')
  click('Resume Worker 2')
  expect(props.ctx.act).toHaveBeenCalledWith({ kind: 'resumeRoutes', run: run.id, reviews: [reviews[1]] }, { ...scope, expected: 8 })
  expect(await screen.findByText('Settings changed. Preview again.')).toBeTruthy()
  expect(screen.queryByText('Resume Worker 1')).toBeNull()
})

it('rejects results after a worker change and hides review after access changes', async () => {
  const props = setup()
  let resolve!: (value: unknown) => void
  vi.mocked(invoke).mockResolvedValueOnce(settings).mockReturnValueOnce(new Promise(r => { resolve = r }))
  const { rerender } = render(<EditRoutes {...props} />)
  click('Preview routes')
  rerender(<EditRoutes {...props} tasks={[{ ...tasks[0], revision: 2 }, ...tasks.slice(1)]} />)
  await act(async () => resolve(page))
  expect(screen.queryByText('Resume Worker 1')).toBeNull()
  rerender(<EditRoutes {...props} run={{ ...run, permission: 4 }} />)
  expect(screen.queryByText('Preview routes')).toBeNull()
  expect(props.ctx.act).not.toHaveBeenCalled()
})

it('links the paused request to review instead of generic Resume', () => {
  const { ctx } = setup()
  render(<Controls ctx={ctx} run={run} />)
  expect(screen.queryByText('Resume')).toBeNull()
  click('Review routes')
  expect(ctx.follow).toHaveBeenCalledWith(run.id, 'activity')
  expect(ctx.act).not.toHaveBeenCalled()
})
