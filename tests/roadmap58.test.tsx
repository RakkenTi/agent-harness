// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, act } from '@testing-library/react'
import { Roadmap, stepLevels } from '../src/Roadmap'
import { WorkLog } from '../src/WorkLog'
import type { Context } from '../src/App'
import { invoke } from '@tauri-apps/api/core'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
vi.mock('../src/Layout', () => ({ floating: '' }))
afterEach(() => {
  cleanup()
  localStorage.clear()
  vi.resetAllMocks()
  vi.useRealTimers()
})
function fixture() {
  const scope = { project: 'p', chat: 'c', branch: 'main', expected: 2 }
  const run = {
    ...scope,
    id: 'run',
    permission: 4,
    revision: 2,
    status: 'working',
    mode: 'swarm',
    editing: true,
    at: 10,
    technical: 'pending',
  }
  const tasks = ['planner', 'implementer', 'implementer', 'verification', 'critic'].map((role, i) => ({
    ...scope,
    id: 't' + i,
    worker: 'w' + i,
    revision: 2,
    role,
    specialty: ['Plan', 'Sculpt', 'Texture', 'Verify', 'Critique'][i],
    dependencies: [[], ['t0'], ['t0'], ['t1', 't2'], ['t3']][i],
    objective: 'Assignment ' + i,
    status: ['completed', 'working', 'blocked', 'queued', 'queued'][i],
    reason: i === 2 ? 'Texture source unavailable' : '',
    run: 'run',
    paths: [],
  }))
  const project = { id: 'p', permission: 4, trusted: true }
  const attempt = {
    ...scope,
    run: 'run',
    task: 't1',
    status: 'working',
    at: 20,
    id: 'try',
    workload: { observed: 61, progress: 'File writes', frame: 2, frames: 7 },
    text: 'Worker result',
  }
  const ctx = {
    scope,
    project,
    state: {
      seq: 1,
      projects: [project],
      tasks,
      runs: [run],
      chats: [{ ...scope, id: 'c' }],
      attempts: [attempt],
      settings: [],
      reviews: [],
      evidence: [],
      activity: [],
    },
    follow: vi.fn(),
  } as unknown as Context
  return { ctx, run: ctx.state.runs[0] }
}
const page = {
  project: 'p',
  chat: 'c',
  branch: 'main',
  run: 'run',
  before: 55,
  events: [
    {
      seq: 57,
      id: 'try',
      at: 4000,
      kind: 'activity',
      task: 't1',
      attempt: 'try',
      label: 'Output grew',
      status: 'working',
      cpuMs: 200,
      tokens: 50,
      revision: 2,
    },
    {
      seq: 56,
      id: 'try',
      at: 2000,
      kind: 'command',
      task: 't1',
      attempt: 'try',
      label: 'Command finished',
      status: '',
      tool: 'blender',
      ms: 1132,
      cpuMs: 100,
      tokens: 30,
      revision: 1,
    },
  ],
}
it('updates branches, expands failures, keeps responses and collapses the finished roadmap', () => {
  const f = fixture()
  const ui = render(<Roadmap {...f} />)
  expect(screen.getByLabelText('Roadmap detail')).toHaveProperty('value', 'Balanced')
  expect(screen.getByText('Texture source unavailable')).toBeTruthy()
  expect(screen.getByText(/2 branches/)).toBeTruthy()
  expect(screen.getByText(/2 of 7 assigned frame files/)).toBeTruthy()
  expect(screen.getByText(/Waiting for Sculpt, Texture/)).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Inspect failure' }))
  expect(f.ctx.follow).toHaveBeenCalledWith('run', 'diagnostics', { task: 't2', attempt: undefined })
  fireEvent.change(screen.getByLabelText('Roadmap detail'), { target: { value: 'Compact' } })
  for (const t of f.ctx.state.tasks) {
    t.status = 'completed'
    t.reason = ''
  }
  f.run.status = 'ready_to_test'
  ui.rerender(<Roadmap {...f} />)
  expect(screen.getByText(/5 of 5 steps complete/)).toBeTruthy()
  expect(screen.queryByLabelText('Roadmap detail')).toBeNull()
  fireEvent.click(screen.getByText('Work summary'))
  fireEvent.click(screen.getByText('Sculpt'))
  expect(screen.getByText('Worker result')).toBeTruthy()
  ui.unmount()
  render(<Roadmap {...f} history />)
  expect(screen.getByLabelText('Roadmap detail')).toHaveProperty('value', 'Compact')
  expect(invoke).not.toHaveBeenCalled()
})
it('leaves simple replies alone and prevents stale sessions from exposing attempts', () => {
  const f = fixture()
  f.run.editing = false
  f.run.mode = 'solo'
  f.ctx.state.tasks = f.ctx.state.tasks.slice(1, 2)
  const ui = render(<Roadmap {...f} />)
  expect(ui.container.textContent).toBe('')
  f.run.editing = true
  f.ctx.state.attempts[0].branch = 'other'
  ui.rerender(<Roadmap {...f} />)
  fireEvent.click(screen.getByText('Sculpt'))
  expect(screen.queryByText('Worker result')).toBeNull()
  f.ctx.project.permission = 5
  ui.rerender(<Roadmap {...f} />)
  expect(ui.container.textContent).toBe('')
  expect(invoke).not.toHaveBeenCalled()
})
it('orders joined branches and isolates a missing dependency or a cycle, even on long plans', () => {
  const { ctx } = fixture()
  const tasks = ctx.state.tasks
  expect(stepLevels(tasks).levels.map((l) => l.map((t) => t.id))).toEqual([
    ['t0'],
    ['t1', 't2'],
    ['t3'],
    ['t4'],
  ])
  const many = Array.from({ length: 12000 }, (_, i) => ({
    ...tasks[0],
    id: 's' + i,
    dependencies: i ? ['s' + (i - 1)] : [],
  }))
  expect(stepLevels(many).levels.length).toBe(12000)
  tasks[1].dependencies = ['t3']
  tasks[2].dependencies = ['missing']
  expect(stepLevels(tasks).unresolved.length).toBe(4)
})
it('pages recorded events by sequence, renders real samples and never replays an action', async () => {
  const f = fixture()
  vi.mocked(invoke)
    .mockResolvedValueOnce(page)
    .mockResolvedValueOnce({ ...page, events: [], before: null })
  const ui = render(<WorkLog {...f} task="t1" />)
  await screen.findByText('Output grew')
  expect([...ui.container.querySelectorAll('li strong')].map((e) => e.textContent)).toEqual([
    'Command finished',
    'Output grew',
  ])
  expect(invoke).toHaveBeenCalledWith(
    'event_history',
    expect.objectContaining({ task: 't1', before: null, limit: 60, branch: 'main' }),
  )
  fireEvent.click(screen.getByText(/recorded samples/))
  expect(screen.getByRole('img', { name: /CPU time/ })).toBeTruthy()
  fireEvent.change(screen.getByLabelText('Recorded event'), { target: { value: '0' } })
  expect(screen.queryByText('Output grew')).toBeNull()
  fireEvent.change(screen.getByLabelText('Events per second'), { target: { value: '8' } })
  fireEvent.click(screen.getByRole('button', { name: 'Play recorded events' }))
  await screen.findByText('Output grew')
  fireEvent.click(screen.getByRole('button', { name: 'Older' }))
  await screen.findByText(/No matching events/)
  expect(invoke).toHaveBeenLastCalledWith(
    'event_history',
    expect.objectContaining({ before: 55, task: 't1' }),
  )
  expect(vi.mocked(invoke).mock.calls.every(([op]) => op === 'event_history')).toBe(true)
})
it('rejects foreign pages, late responses and failed reads without replaying prior samples', async () => {
  const f = fixture()
  let respond!: (p: unknown) => void
  vi.mocked(invoke)
    .mockReturnValueOnce(new Promise((r) => (respond = r)))
    .mockResolvedValueOnce({ ...page, run: 'wrong' })
    .mockRejectedValueOnce(new Error('private path'))
  const ui = render(<WorkLog {...f} task="t1" />)
  ui.rerender(<WorkLog {...f} task="t2" />)
  await screen.findByRole('alert')
  await act(async () => respond(page))
  expect(screen.queryByText('Output grew')).toBeNull()
  fireEvent.click(screen.getByLabelText('Refresh history'))
  await screen.findByRole('alert')
  expect(ui.container.textContent).not.toMatch(/private path/)
  f.ctx.project.denied = ['read']
  ui.rerender(<WorkLog {...f} />)
  await waitFor(() => expect(ui.container.textContent).toContain('current access'))
})
