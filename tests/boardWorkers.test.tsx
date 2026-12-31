// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Context } from '../src/App'
import { Board } from '../src/Board'

const ipc = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke: ipc }))
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
const chat = { id: 'original', branch: 'main', revision: 9, project: 'demo' }
const scope = { chat: 'original', branch: 'main', expected: 9, project: 'demo' }
const card = {
  id: 'layout',
  title: 'Layout',
  project: 'demo',
  run: 'run',
  source: 'manual',
  chat: 'planning',
  sourceVersion: 4,
  reference: '',
  dependencies: [],
  status: 'working',
  version: 2,
  body: '',
  draft: '',
  decision: '',
  at: 1,
  history: [],
}
const task = {
  id: 'layout-task',
  run: 'run',
  project: 'demo',
  chat: 'original',
  branch: 'main',
  worker: 'first',
  number: 1,
  role: 'implementer',
  status: 'paused',
  revision: 3,
  attempts: 0,
  specialty: 'Layout',
  objective: 'Build the layout',
  paths: ['layout.ts'],
}
const run = {
  id: 'run',
  project: 'demo',
  chat: 'original',
  branch: 'main',
  revision: 4,
  permission: 2,
  status: 'working',
  editing: true,
  objective: 'Edit page',
  options: { access: 'write' },
}
const change = {
  entry: 'layout',
  version: 2,
  permission: 2,
  task: task.id,
  revision: 3,
  worker: 'first',
  status: 'paused',
}

function fixture(state = {}) {
  return {
    project: { id: 'demo', permission: 2, trusted: true, git: true },
    scope: { project: 'demo', chat: 'planning', branch: 'draft', expected: 1 },
    state: {
      board: [card],
      chats: [chat],
      runs: [run],
      tasks: [task],
      evidence: [],
      messages: [],
      connector: [],
      settings: [],
      receipts: [],
      ...state,
    },
    act: vi.fn().mockResolvedValue({}),
    follow: vi.fn(),
    panel: vi.fn(),
  } as unknown as Context
}
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const edit = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
function open(ctx: Context) {
  const view = render(<Board ctx={ctx} />)
  click('Inspect Layout')
  fireEvent.click(screen.getByText(/Worker assignments · /))
  return view
}

it('links only source attempts, preserves worker context, and drops access when read is denied', () => {
  const attempt = {
    run: run.id,
    project: run.project,
    branch: chat.branch,
    chat: chat.id,
    task: task.id,
    id: 'first-try',
    at: 200,
    status: 'blocked',
  }
  const ctx = fixture({ attempts: [attempt, { ...attempt, id: 'unrelated', branch: 'other' }] })
  const view = open(ctx)
  fireEvent.click(screen.getByText('Recorded attempts · 1'))
  click('Inspect attempt')
  click('Diagnose attempt')
  const focus = { task: task.id, attempt: attempt.id }
  expect(ctx.follow).toHaveBeenCalledWith(run.id, 'activity', focus)
  expect(ctx.follow).toHaveBeenCalledWith(run.id, 'diagnostics', focus)
  expect(ctx.act).not.toHaveBeenCalled()
  ctx.state.tasks = [{ ...ctx.state.tasks[0], denied: ['read'] }]
  view.rerender(<Board ctx={ctx} />)
  expect(screen.queryByText('Recorded attempts · 1')).toBeNull()
  expect(screen.queryByText('Build the layout')).toBeNull()
})

it('offers live controls only on the matching conversation and revision', () => {
  const worker = { ...task, status: 'working' }
  const ctx = fixture({ tasks: [worker, { ...worker, id: 'sibling', worker: 'other', number: 2 }] })
  ctx.scope = scope
  ctx.direct = vi.fn()
  const view = open(ctx)
  click('Message worker')
  expect(ctx.direct).toHaveBeenCalledWith(task.id)
  expect(screen.getByText('Message multiple workers')).toBeTruthy()
  expect(screen.getByText('Pause')).toBeTruthy()
  ctx.scope = { ...scope, expected: 10 }
  view.rerender(<Board ctx={ctx} />)
  expect(screen.queryByText('Message worker')).toBeNull()
  expect(screen.queryByText('Pause')).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
})

it('updates only the selected specialty on the source branch and discards a stale edit', async () => {
  const second = {
    ...task,
    id: 'colors-task',
    number: 2,
    worker: 'second',
    specialty: 'Colors',
    paths: ['colors.ts'],
  }
  const tasks = [
    task,
    second,
    { ...task, id: 'other', branch: 'other' },
    { ...task, id: 'other2', project: 'elsewhere' },
  ]
  const ctx = fixture({ tasks })
  const view = open(ctx)
  expect(screen.getByText('Worker assignments · 2')).toBeTruthy()
  edit('Assigned worker', second.id)
  expect(screen.getByText('Owned files · colors.ts')).toBeTruthy()
  click('Inspect worker')
  expect(ctx.follow).toHaveBeenCalledWith('run', 'activity', { task: second.id })
  edit('Worker specialty', '  Contrast  ')
  vi.mocked(ctx.act).mockRejectedValueOnce(Error('Worker changed'))
  click('Apply specialty')
  await screen.findByText('Worker changed')
  expect(ctx.act).toHaveBeenCalledExactlyOnceWith(
    {
      kind: 'boardWorker',
      change: { ...change, task: second.id, worker: 'second', specialty: 'Contrast' },
    },
    scope,
  )
  expect((screen.getByLabelText('Worker specialty') as HTMLInputElement).value).toBe('  Contrast  ')
  expect(ipc).not.toHaveBeenCalled()
  view.rerender(<Board ctx={fixture({ tasks: [task, { ...second, revision: 4 }] })} />)
  expect((screen.getByLabelText('Worker specialty') as HTMLInputElement).value).toBe('Colors')
  expect(screen.queryByText('Apply specialty')).toBeNull()
})
it('uses the saved team preview with the worker identity and saves only after confirmation', async () => {
  const ctx = fixture()
  open(ctx)
  expect(ipc).not.toHaveBeenCalled()
  ipc
    .mockResolvedValueOnce({
      revision: 6,
      policy: {
        enabled: true,
        teams: [{ id: 'dev', name: 'Development', roles: [], workers: [] }],
        order: [],
        overrides: [],
      },
      lanes: [],
      preset: [],
      recent: [],
    })
    .mockResolvedValueOnce({
      revision: 6,
      team: 'dev',
      source: 'team-role',
      order: [],
      checks: [],
      reason: 'No evidence',
    })
  click('Worker routing')
  await screen.findByLabelText('Team preset')
  edit('Team preset', 'dev')
  click('Preview order')
  await screen.findByText('No evidence')
  expect(ipc).toHaveBeenCalledTimes(2)
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: {
      op: 'preview',
      native: { task: task.id, revision: task.revision },
      project: 'demo',
      role: 'implementer',
      slot: 1,
      worker: 'first',
      job: 'run',
      capabilities: ['tools'],
      expected: 6,
      private: true,
      team: 'dev',
    },
  })
  expect(ctx.act).not.toHaveBeenCalled()
  click('Apply to worker')
  await waitFor(() =>
    expect(ctx.act).toHaveBeenCalledExactlyOnceWith(
      { kind: 'boardWorker', change: { ...change, provider: { revision: 6, team: 'dev' } } },
      scope,
    ),
  )
})

it('confirms an exact two-specialist reassignment and invalidates a changed target', async () => {
  const second = {
    ...task,
    id: 'second-task',
    worker: 'second',
    specialty: 'Colors',
    number: 2,
    objective: 'Improve contrast',
    paths: ['colors.ts'],
    criteria: ['Check contrast'],
  }
  const ctx = fixture({ tasks: [task, second] })
  const view = open(ctx)
  fireEvent.click(screen.getByText('Reassign unstarted work'))
  const choosePeer = () => {
    const input = screen.getByLabelText('Exchange assignments with') as HTMLSelectElement
    fireEvent.change(input, { target: { value: input.options[1].value } })
  }
  choosePeer()
  expect(screen.getByText(/Colors will own layout.ts/)).toBeTruthy()
  expect(screen.getByText(/Layout will own colors.ts/)).toBeTruthy()
  expect(ctx.act).not.toHaveBeenCalled()
  ctx.state.tasks[1].revision++
  view.rerender(<Board ctx={ctx} />)
  expect(screen.queryByText('Confirm reassignment')).toBeNull()
  choosePeer()
  click('Confirm reassignment')
  await waitFor(() =>
    expect(ctx.act).toHaveBeenCalledExactlyOnceWith(
      {
        kind: 'boardWorker',
        change: {
          ...change,
          exchange: { task: 'second-task', worker: 'second', status: 'paused', revision: 4 },
        },
      },
      scope,
    ),
  )
  ctx.state.tasks[1].attempts++
  view.rerender(<Board ctx={ctx} />)
  expect(screen.queryByText('Reassign unstarted work')).toBeNull()
})
it('preserves prior work and removes edits when the worker starts or collection is pending', () => {
  const view = open(fixture({ tasks: [{ ...task, attempts: 1 }] }))
  expect(screen.queryByLabelText('Worker specialty')).toBeNull()
  expect(screen.getByText('Worker routing')).toBeTruthy()
  for (const update of [{ status: 'working' }, { retryCollection: {} }, { committing: true }]) {
    view.rerender(<Board ctx={fixture({ tasks: [{ ...task, ...update }] })} />)
    expect(screen.queryByText('Worker routing')).toBeNull()
    expect(screen.queryByLabelText('Worker specialty')).toBeNull()
  }
  expect(ipc).not.toHaveBeenCalled()
})
it('withholds assignment controls on approvals, unresolved prerequisites and changes of scope', () => {
  const view = open(fixture())
  for (const state of [
    { board: [card, { ...card, id: 'peer', decision: 'approve', status: 'complete' }] },
    {
      board: [
        { ...card, dependencies: ['peer'] },
        { ...card, id: 'peer', run: '' },
      ],
    },
    { runs: [{ ...run, revision: 5 }] },
    { runs: [{ ...run, permission: 3 }] },
    { runs: [{ ...run, user: 'accepted' }] },
    { chats: [{ ...chat, archived: true }] },
  ]) {
    view.rerender(<Board ctx={fixture(state)} />)
    expect(screen.queryByText(/Worker assignments · /)).toBeNull()
  }
  expect(ipc).not.toHaveBeenCalled()
})
