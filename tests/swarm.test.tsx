// @vitest-environment jsdom
import { afterEach, it, expect, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import Activity from '../src/Activity'
import type { Context } from '../src/App'
import { frame, clusters, positions, type Step } from '../src/swarm'
import { swarmAccounting } from '../src/SwarmCosts'
import { workSummary } from '../src/usage'
import { formatTime, type Attempt } from '../src/model'
import { invoke } from '@tauri-apps/api/core'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))

afterEach(() => {
  cleanup()
  localStorage.clear()
})
function fixture(count = 3) {
  const run = {
    id: 'r',
    chat: 'c',
    project: 'p',
    branch: 'b',
    objective: 'Build a chest',
    at: 100,
    status: 'working',
    mode: 'swarm',
    count,
  }
  const tasks = Array.from({ length: count }, (_, i) => ({
    ...run,
    id: 't' + i,
    run: 'r',
    worker: 'w' + i,
    role: 'implementer',
    specialty: 'Artist ' + (i + 1),
    team: 1 + Math.floor(i / 4),
    number: i + 1,
    dependencies: i ? ['t0'] : [],
    paths: ['art/' + i],
    status: i ? 'queued' : 'working',
  }))
  const project = { id: 'p', name: 'Studio' }
  return {
    scope: run,
    project,
    act: vi.fn().mockResolvedValue({}),
    direct: vi.fn(),
    state: {
      runs: [run],
      tasks,
      projects: [project],
      settings: [{ id: 'global' }],
      chats: [{ id: 'c', project: 'p', branch: run.branch, title: 'Chest', revision: 3 }],
      activity: [],
      attempts: [],
      messages: [],
      effects: [],
      inbox: [],
    },
  } as unknown as Context
}
it('identifies the local scheduler separately from a single blocked model worker', () => {
  const ctx = fixture(1)
  const run = ctx.state.runs[0]
  Object.assign(run, { mode:'solo', status:'blocked', reason:'Sign-in needed' })
  Object.assign(ctx.state.tasks[0], {role:'planner',specialty:'',number:0,status:'blocked'})
  ctx.state.attempts=[{id:'read',task:'t0',role:'planner',run:'r',status:'blocked',at:105,
    usage:{total_tokens:80}} as Attempt]
  render(<Activity ctx={ctx}/>)
  expect(screen.getByRole('button',{name:'Local scheduler · blocked · No model'})).toBeTruthy()
  expect(screen.getByText('1 model worker')).toBeTruthy()
  expect(screen.getByRole('button',{name:/^Planner · blocked/})).toBeTruthy()
})
it('separates repeated model attempts, local operations and requests with no receipt',()=>{
  const rows = [
    {id:'a',task:'one',role:'planner',thread:'turn'},
    {id:'b',task:'one',role:'planner',usage:{total_tokens:90}},
    {id:'c',task:'two',role:'coordinator'},
    {id:'d',task:'three',role:'implementer',localStep:true},
    {id:'e',task:'four',role:'assistant',model:'native'},
  ] as Attempt[]
  expect(workSummary([...rows,rows[0]])).toBe('1 model worker · 2 model attempts · 2 local steps · 1 unconfirmed attempt')
})

it('selects a worker, identifies the prerequisite and lets the user steer the correct worker', () => {
  const ctx = fixture()
  render(<Activity ctx={ctx} />)
  fireEvent.click(screen.getByRole('button', { name: 'Artist 2 · queued' }))
  fireEvent.click(screen.getByRole('button', { name: /message worker/i }))
  expect(ctx.direct).toHaveBeenCalledWith('t1')
  fireEvent.click(screen.getByRole('button', { name: /requires Artist 1/i }))
  fireEvent.click(screen.getByRole('button', { name: /message worker/i }))
  expect(ctx.direct).toHaveBeenLastCalledWith('t0')
})

it('keeps every worker reachable in a large swarm, including a blocked worker', () => {
  const ctx = fixture(32)
  ctx.state.tasks[30].status = 'blocked'
  const groups = clusters(ctx.state.tasks)
  expect(groups).toHaveLength(8)
  expect(groups.flatMap((g) => g.members)).toHaveLength(32)
  expect(groups[7].status).toBe('blocked')
  expect(positions(groups.length)).toHaveLength(8)
  render(<Activity ctx={ctx} />)
  fireEvent.click(screen.getByRole('button', { name: /Team 8 · blocked/ }))
  fireEvent.click(screen.getByRole('button', { name: /Artist 31 blocked/i }))
  expect(screen.getByText('art/30')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(ctx.act).toHaveBeenCalledWith(
    { kind: 'control', command: 'retry', run: 'r', task: 't30' },
    expect.objectContaining({ project: 'p', chat: 'c', branch: 'b', expected: 3 }),
  )
})
const steps: Step[] = [
  { kind: 'runs', id: 'r', status: 'working', at: 100 },
  { kind: 'tasks', id: 't0', status: 'working', at: 102 },
  { kind: 'tasks', id: 't0', status: 'completed', at: 103 },
  { kind: 'tasks', id: 't1', status: 'working', at: 110 },
  { kind: 'inbox', id: 'msg', status: 'pending', at: 111 },
  { kind: 'tasks', id: 't1', status: 'blocked', at: 115 },
  { kind: 'tasks', id: 't1', status: 'working', at: 120 },
  { kind: 'tasks', id: 't1', status: 'completed', at: 130 },
  { kind: 'runs', id: 'r', status: 'completed', at: 144 },
]
it('reconstructs creation, retries and handoffs in order without changing a live record', () => {
  const ctx = fixture(2)
  const tasks = ctx.state.tasks
  const view = (i: number) => frame(steps, i, ctx.state.runs[0], tasks, [{ id: 'msg' }])
  expect(view(0).tasks).toHaveLength(0)
  expect(view(1).tasks.map((t) => t.status)).toEqual(['working'])
  expect(view(3).messages).toHaveLength(0)
  expect(view(4).messages[0].status).toBe('pending')
  expect(view(5).tasks[1].status).toBe('blocked')
  expect(view(6).tasks[1].status).toBe('working')
  expect(view(8).run.status).toBe('completed')
  expect(tasks[1].status).toBe('queued')
})
it('replays plan edits in event order without pulling in future dependencies or another project', () => {
  const ctx = fixture(2)
  const run = ctx.state.runs[0]
  const log: Step[] = [...steps.slice(0, 4),
    { kind: 'plans', id: 'first', at: 110, status: 'recorded' },
    { kind: 'plans', id: 'changed', at: 110, status: 'recorded' },
    { kind: 'plans', id: 'other', at: 110, status: 'recorded' }]
  const plans = [
    { id: 'first', run: 'r', project: 'p', chat: 'c', tasks: [{ id: 't1', specialty: 'Sketch', dependencies: [] }] },
    { id: 'changed', run: 'r', project: 'p', chat: 'c', tasks: [{ id: 't1', specialty: 'Paint', team: 2, dependencies: ['t0'] }] },
    { id: 'other', run: 'r', project: 'elsewhere', chat: 'c', tasks: [{ id: 't1', specialty: 'Hidden' }] },
  ]
  const at = (index: number) => frame(log, index, run, ctx.state.tasks, [], plans).tasks[1]
  expect(at(3).specialty).toBeUndefined()
  expect(at(4)).toMatchObject({ specialty: 'Sketch', dependencies: [], paths: [] })
  expect(at(5)).toMatchObject({ specialty: 'Paint', team: 2, dependencies: ['t0'] })
  expect(at(6).specialty).toBeUndefined()
  expect(ctx.state.tasks[1].specialty).toBe('Artist 2')
})
it('offers a read-only replay and loads transitions only on request', async () => {
  const ctx = fixture(2)
  ctx.state.runs[0].status = 'completed'
  ctx.state.tasks.forEach((t) => (t.status = 'completed'))
  ctx.state.attempts = [modelAttempt('cost', 12, 100000, 0, 10000)]
  vi.mocked(invoke).mockResolvedValueOnce(steps)
  render(<Activity ctx={ctx} />)
  fireEvent.click(screen.getByRole('button', { name: 'Show credit estimates on workers' }))
  expect(invoke).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Replay' }))
  const slider = await screen.findByRole('slider', { name: 'Playback position' })
  expect(screen.queryByText(/30\.00 credits/)).toBeNull()
  fireEvent.change(slider, { target: { value: '5' } })
  fireEvent.click(screen.getByRole('button', { name: 'Artist 2 · blocked' }))
  expect(screen.queryByText('Retry')).toBeNull()
  expect(screen.queryByText('Message worker')).toBeNull()
  expect(invoke).toHaveBeenCalledWith('swarm_history', { run: 'r' })
  fireEvent.click(screen.getByRole('button', { name: 'Exit replay' }))
  expect(screen.getByRole('button', { name: /Artist 1 · completed · ≈ 30\.00 credits/ })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Artist 2 · completed' })).toBeTruthy()
  expect(ctx.act).not.toHaveBeenCalled()
})
it('keeps previous results searchable and diagnostics separate from the live view', () => {
  const ctx = fixture()
  ctx.state.attempts.push({
    id: 'a',
    run: 'r',
    task: 't0',
    at: 123,
    status: 'working',
    thread: 'sample-thread',
    text: 'worker output',
  } as Context['state']['attempts'][number])
  render(<Activity ctx={ctx} />)
  expect(screen.queryByText(/sample-thread/)).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'History' }))
  fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'sample-thread' } })
  fireEvent.click(screen.getByText('Build a chest'))
  fireEvent.click(screen.getByRole('button', { name: 'Diagnostics' }))
  expect(screen.getByText(/sample-thread/)).toBeTruthy()
})

it('keeps the inspected run stable as another run starts and supports a paused map and list', () => {
  const ctx = fixture()
  const ui = render(<Activity ctx={ctx} />)
  fireEvent.click(screen.getByRole('button', { name: 'Pause map motion' }))
  expect(ui.container.querySelector('.sw-field.still')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Artist 1 · working' }))
  const newer = { ...ctx.state.runs[0], id: 'new', updated: 800 }
  ui.rerender(
    <Activity ctx={{ ...ctx, state: { ...ctx.state, runs: [newer, ...ctx.state.runs] } }} />,
  )
  expect(screen.getByText('art/0')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Show worker list' }))
  expect(ui.container.querySelector('.sw-field')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Show swarm map' }))
  expect(screen.getByRole('button', { name: 'Resume map motion' })).toBeTruthy()
})

it('shows a newly delegated advisor on the requester branch', () => {
  const ctx = fixture()
  const ui = render(<Activity ctx={ctx} />)
  const advisor = {
    ...ctx.state.tasks[0],
    id: 'helper',
    role: 'advisor',
    specialty: 'Research',
    requester: 't0',
  }
  const next = { ...ctx, state: { ...ctx.state, tasks: [...ctx.state.tasks, advisor] } }
  ui.rerender(<Activity ctx={next} />)
  expect(
    screen.getByRole('button', { name: 'Research · working' }).classList.contains('arriving'),
  ).toBe(true)
  const stems = ui.container.querySelectorAll('.sw-stem')
  expect(stems.length).toBe(4)
  expect(stems[3].getAttribute('d')).toMatch(/^M20 18 /)
})

it('shows reported usage across attempts and offers an explicit partial copy on a stopped worker', async () => {
  const ctx = fixture()
  ctx.state.tasks[0].tree = 'C:/managed/tree'
  ctx.state.tasks[0].status = 'blocked'
  ctx.state.attempts = [100, 200].map((total_tokens) => ({
    task: 't0',
    run: 'r',
    usage: { total_tokens, cached_input_tokens: 20, output_tokens: 3 },
  })) as Context['state']['attempts']
  vi.mocked(invoke)
    .mockResolvedValueOnce({
      stopped: true,
      files: [{ path: 'chest.wav', bytes: 128, recover: true }],
    })
    .mockResolvedValueOnce('C:/Archive/Unverified-chest.wav')
  render(<Activity ctx={ctx} />)
  expect(screen.getByText('300 reported tokens · run')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Artist 1 · blocked' }))
  expect(screen.getByText('300 reported tokens · worker')).toBeTruthy()
  expect(screen.getByText('40 cached')).toBeTruthy()
  fireEvent.click(screen.getByText('Working files'))
  fireEvent.click(await screen.findByRole('button', { name: /Save unverified copy/ }))
  expect(await screen.findByText(/Saved an unverified copy/)).toBeTruthy()
  expect(invoke).toHaveBeenLastCalledWith('worker_files', {
    project: 'p',
    task: 't0',
    save: 'chest.wav',
  })
})

it('explains a legacy cache stop and preserves explicit total-token limits', () => {
  const ctx = fixture()
  const task = ctx.state.tasks[0]
  task.status = 'blocked'
  task.reason =
    'Worker token budget reached (326748 of 300000, including cached input). Retained files are available in Activity.'
  ctx.state.attempts = [
    {
      task: task.id,
      run: task.run,
      usage: { total_tokens: 326748, cached_input_tokens: 270190, output_tokens: 16883 },
    },
  ] as Context['state']['attempts']
  const panel = render(<Activity ctx={ctx} />)
  fireEvent.click(screen.getByRole('button', { name: 'Artist 1 · blocked' }))
  expect(screen.getByText(/Retry reuses retained work/)).toBeTruthy()
  expect(screen.getByText((56558).toLocaleString() + ' uncached')).toBeTruthy()
  ctx.state.settings[0].workerTokens = 300000
  panel.rerender(<Activity ctx={{ ...ctx }} />)
  expect(screen.getByText(task.reason)).toBeTruthy()
})

it('shows a warning instead of telling a chat user to raise the former total limit', () => {
  const ctx = fixture()
  const task = ctx.state.tasks[0]
  task.status = 'blocked'
  task.reason =
    'Worker token budget reached (1297576 of 1200000 total tokens including cached input). Check Activity for retained work.'
  ctx.state.attempts = [
    {
      task: task.id,
      run: task.run,
      usage: { total_tokens: 1297576, cached_input_tokens: 1157196 },
    },
  ] as Context['state']['attempts']
  const panel = render(<Activity ctx={ctx} />)
  fireEvent.click(screen.getByRole('button', { name: 'Artist 1 · blocked' }))
  expect(screen.getByText(/High usage/)).toBeTruthy()
  expect(screen.getByText(/Retry reuses retained work/)).toBeTruthy()
  ctx.state.runs[0].background = true
  panel.rerender(<Activity ctx={{ ...ctx }} />)
  expect(screen.getByText(task.reason)).toBeTruthy()
  expect(screen.queryByText(/High usage/)).toBeNull()
})

function modelAttempt(id: string, at: number, input: number, cached: number, output: number): Attempt {
  return {
    id, at, project: 'p', chat: 'c', branch: 'b', task: 't0', run: 'r',
    role: 'implementer', model: 'gpt-6.3-astra', effort: 'medium', status: 'cancelled',
    sampledAt: at + 500, updated: at + 600, ended: at + 900,
    usage: {
      total_tokens: input + output, input_tokens: input, cached_input_tokens: cached,
      output_tokens: output,
    },
  }
}

it('shares scoped retry totals across the overview, accessible worker labels and inspector', () => {
  const ctx = fixture()
  const earlier = modelAttempt('one', 100, 309865, 270190, 16883)
  const latest = modelAttempt('two', 3000, 947496, 887006, 23332)
  latest.tools = { groups: { blender: [1, 0, 0, 800], git: [1, 0, 0, 200] }, recent: [] }
  ctx.state.attempts = [
    latest, earlier, { ...earlier, updated: 101, usage: { total_tokens: 37 } },
    { ...latest, updated: 9000, branch: 'another', usage: { total_tokens: 800 } },
    { ...latest, id: 'other', chat: 'other' },
    { ...latest, id: 'other2', project: 'other' },
  ]
  render(<Activity ctx={ctx} />)
  const toggle = screen.getByRole('button', { name: 'Show credit estimates on workers' })
  expect(toggle.textContent).toContain('≈ 71.82 credits')
  expect(toggle.textContent).toContain('Updated ' + formatTime(3500))
  expect(screen.getByRole('button', { name: 'Artist 1 · working' })).toBeTruthy()
  fireEvent.click(toggle)
  fireEvent.click(screen.getByRole('button', { name: 'Artist 1 · working · ≈ 71.82 credits' }))
  expect(screen.getByText((1297576).toLocaleString() + ' reported tokens · worker')).toBeTruthy()
  expect(screen.getByText('Compare attempts · 2')).toBeTruthy()
  expect(screen.getByText(/#1 .*≈ 27\.52 credits/)).toBeTruthy()
  fireEvent.click(screen.getByText('Cost and timing'))
  const breakdown = screen.getByLabelText('Estimated credits by token type')
  expect([...breakdown.querySelectorAll('dd')].map(e => e.textContent)).toEqual(['≈ 20.03', '≈ 11.57', '≈ 40.22'])
  expect(screen.getByText(/1s including 800 ms for Blender commands/)).toBeTruthy()
  expect(screen.getByText(/Active model time · unreported/).textContent).toContain('Local render time · unreported')
  expect(ctx.act).not.toHaveBeenCalled()
})

it('keeps mixed-lane subtotals partial and separates local-only workers from unreported ones', () => {
  const ctx = fixture()
  const a = modelAttempt('one', 10, 100000, 0, 10000)
  const accounting = swarmAccounting([
    a,
    { ...a, id: 'api', providerLane: 'api', task: 't1' },
    { ...a, id: 'verify', task: 't2', role: 'verification', usage: undefined },
  ], ctx.state.runs[0])
  expect(accounting.cost(ctx.state.tasks)).toBe('Partial · ≈ 30.00 credits')
  expect(accounting.cost([ctx.state.tasks[1]])).toBe('Estimate unavailable')
  expect(accounting.cost([ctx.state.tasks[2]])).toBe('Local only')
  expect(accounting.summary.credits).toBeNull()
})

it('explains Auto, inspects the affected worker, and keeps working without dispatching', () => {
  const ctx = fixture()
  ctx.follow = vi.fn()
  ctx.state.attempts = [modelAttempt('one', 10, 310000, 0, 0)]
  const panel = render(<Activity ctx={ctx} />)
  expect(screen.getByText('High usage · Artist 1')).toBeTruthy()
  expect(screen.getByText(/Auto warns for high uncached usage/)).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Inspect usage' }))
  expect(ctx.follow).toHaveBeenCalledWith('r', 'usage', { task: 't0' })
  fireEvent.click(screen.getByRole('button', { name: 'Keep working' }))
  expect(ctx.act).not.toHaveBeenCalled()
  expect(screen.queryByText(/High usage/)).toBeNull()
  ctx.state.attempts = [modelAttempt('one', 10, 650000, 0, 0)]
  panel.rerender(<Activity ctx={{ ...ctx }} />)
  fireEvent.click(screen.getByRole('button', { name: 'Pause worker' }))
  expect(ctx.act).toHaveBeenCalledWith(
    { kind: 'control', run: 'r', task: 't0', command: 'pause' },
    { project: 'p', chat: 'c', branch: 'b', expected: 3 },
  )
})

it('explains cached tokens under an explicit run cap without bypassing the cap', () => {
  const ctx = fixture()
  ctx.state.settings[0].runTokens = 1000
  ctx.state.attempts = [modelAttempt('one', 10, 1000, 999, 0)]
  render(<Activity ctx={ctx} />)
  expect(screen.getByText('Cap reached · Run')).toBeTruthy()
  expect(screen.getByText(/Cached input counts toward this cap/)).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Keep working' })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }))
  expect(ctx.state.settings[0].runTokens).toBe(1000)
  expect(ctx.act).not.toHaveBeenCalled()
})
