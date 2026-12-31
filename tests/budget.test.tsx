// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { BatchUsage, BudgetNotice, recentWork, usagePressure } from '../src/Budget'
import { Controls, retryHold } from '../src/Timeline'
import { Diagnostics } from '../src/Diagnostics'
import { Verification } from '../src/Verification'
import { SwarmMap } from '../src/SwarmMap'
import { assessment } from '../src/verificationState'
import { UsageSummary } from '../src/UsageSummary'
import { SideChat, localQuestion } from '../src/SideChat'
import { summarize, estimate } from '../src/usage'
import { emptyDraft } from '../src/model'
import type { Context } from '../src/App'
vi.mock('../src/Layout', () => ({ floating: '' }))
afterEach(() => {
  cleanup()
  localStorage.clear()
})
it('allows a local collection through an exhausted model cap but never overrides denied edits', () => {
  const ctx = fixture()
  const t = ctx.state.tasks[0]
  ctx.state.settings[0].workerTokens = 50
  t.status = 'blocked'
  expect(retryHold(ctx, ctx.state.runs[0], t.id)).toContain('cap')
  t.retryCollection = { files: ['clip.py'] }
  expect(retryHold(ctx, ctx.state.runs[0], t.id)).toBe('')
  t.denied = ['isolatedEdit']
  expect(retryHold(ctx, ctx.state.runs[0], t.id)).toContain('denied')
})

function fixture() {
  const scope = { project: 'p', chat: 'c', branch: 'b', expected: 3 }
  const at = Date.now() - 3000
  const run = {
    ...scope,
    id: 'r',
    mode: 'swarm',
    objective: 'Build a fixture',
    editing: true,
    at,
    status: 'working',
    technical: 'pending',
    revision: 1,
  }
  const task = {
    ...scope,
    run: 'r',
    id: 't',
    number: 1,
    role: 'implementer',
    specialty: 'Sound',
    status: 'working',
    dependencies: [],
    paths: ['clip.wav'],
    at,
  }
  const attempt = {
    ...scope,
    at,
    run: 'r',
    task: 't',
    role: 'implementer',
    id: 'a',
    model: 'gpt-6.3-astra',
    status: 'working',
    usage: {
      total_tokens: 1297576,
      input_tokens: 1257361,
      cached_input_tokens: 1157196,
      output_tokens: 40215,
    },
  }
  const project = { id: 'p', name: 'Fixture', permission: 1 }
  const state = {
    settings: [{ id: 'global' }],
    runs: [run],
    tasks: [task],
    attempts: [attempt],
    projects: [project],
    chats: [{ ...scope, id: 'c', title: 'Main', revision: 3 }],
    effects: [],
    approvals: [],
    evidence: [],
    reviews: [],
    activity: [],
    messages: [],
  }
  return {
    state,
    project,
    scope,
    follow: vi.fn(),
    panel: vi.fn(),
    act: vi.fn().mockResolvedValue({}),
    sideDraft: emptyDraft,
  } as unknown as Context
}
it('alerts for the worker even when the run stays below Auto and never sends a command on dismissal', () => {
  const ctx = fixture(),
    run = ctx.state.runs[0]
  const ui = render(<BudgetNotice ctx={ctx} run={run} draft={false} />)
  expect(screen.getByRole('status').textContent).toContain('Sound')
  fireEvent.click(screen.getByText('Inspect usage'))
  expect(ctx.follow).toHaveBeenCalledWith('r', 'usage', { task: 't' })
  fireEvent.click(screen.getByText('Keep working'))
  expect(ctx.act).not.toHaveBeenCalled()
  expect(screen.queryByRole('status')).toBeNull()
  ctx.state.settings = [{ ...ctx.state.settings[0], workerTokens: 1500000 }]
  ui.rerender(<BudgetNotice ctx={ctx} run={run} draft={false} />)
  expect(screen.getByRole('status').textContent).toContain('Approaching cap')
  fireEvent.click(screen.getByText('Pause run'))
  expect(ctx.act).toHaveBeenCalledWith({ kind: 'control', run: 'r', command: 'pause' }, ctx.scope)
})
it('shows enforced Auto limits and the separate proactive lane for unattended solo work', () => {
  const ctx = fixture()
  const run = { ...ctx.state.runs[0], editing: false, mode: 'auto', origin: 'proactive' }
  ctx.state.attempts[0].proactive = true
  ctx.state.settings[0].usagePlan = {
    mode: 'custom', assigned: { dailyTokens: 1 }, proactive: { dailyTokens: 1500000 },
  } as typeof ctx.project.usagePlan
  const ui = render(<BudgetNotice ctx={ctx} run={run} draft={false} />)
  expect(screen.getByRole('status').textContent).toContain('Proactive work')
  expect(screen.getByRole('status').textContent).toContain((202424).toLocaleString())
  ctx.state.settings = [{ ...ctx.state.settings[0], usagePlan: undefined }]
  ui.rerender(<BudgetNotice ctx={ctx} run={run} draft={false} />)
  expect(screen.getByRole('status').textContent).toContain('Cap reached')
  expect(screen.queryByText('Keep working')).toBeNull()
  expect(ui.container.textContent).toContain('Stops are checked as usage arrives')
  expect(ctx.act).not.toHaveBeenCalled()
})
it('accounts for cache, cancellation, deduplication, local-only steps, resets and partial reports', () => {
  const ctx = fixture(),
    a = ctx.state.attempts[0]
  const rows = [
    a,
    a,
    { ...a, id: 'before', at: Date.now() - 86400000 },
    { ...a, id: 'background', proactive: true },
    { ...a, id: 'stopped', status: 'cancelled' },
  ]
  expect(recentWork(rows, Date.now()).map((x) => x.id)).toEqual(['a', 'stopped'])
  expect(
    usagePressure([
      { ...a, usage: { total_tokens: 326748, cached_input_tokens: 270190, output_tokens: 16883 } },
    ]),
  ).toBeUndefined()
  expect(estimate(summarize([{ ...a, usageStatus: 'partial' }]))).toContain('Partial')
  for (const usageStatus of ['reset', 'missing'] as const) {
    const report = summarize([a, { ...a, id: 'bad', usageStatus }])
    expect(report.credits).toBeNull()
    expect(report.measured).toBeCloseTo(71.81996)
  }
  expect(summarize([{ ...a, role: 'coordinator', usage: undefined }]).missing).toBe(0)
})
it('separates assigned project and all-project caps without exposing other run titles or spending tokens', () => {
  const ctx = fixture()
  ctx.state.attempts.push({
    ...ctx.state.attempts[0],
    id: 'other',
    project: 'elsewhere',
    run: 'foreign',
  })
  ctx.state.runs.push({
    ...ctx.state.runs[0],
    id: 'foreign',
    project: 'elsewhere',
    objective: 'private note',
  })
  ctx.project.usagePlan = {
    mode: 'custom',
    assigned: { dailyTokens: 1500000 },
  } as typeof ctx.project.usagePlan
  const ui = render(<BatchUsage ctx={ctx} />)
  expect(ui.container.textContent).toContain('Fixture · ' + (1297576).toLocaleString())
  expect(ui.container.textContent).toContain('All projects · ' + (2595152).toLocaleString())
  expect(screen.getByRole('progressbar').getAttribute('value')).toEqual('1297576')
  expect(ui.container.textContent).not.toContain('private note')
  fireEvent.click(screen.getByText('Worker and run limits'))
  expect(ctx.panel).toHaveBeenCalledWith('settings')
  expect(ctx.act).not.toHaveBeenCalled()
})
it('shows the tighter rolling balance before sending and warns for the whole batch even when this run is small', () => {
  const ctx = fixture(),
    run = ctx.state.runs[0]
  ctx.state.settings[0].usagePlan = {
    mode: 'custom',
    assigned: { dailyTokens: 1500000 },
  } as typeof ctx.project.usagePlan
  ctx.state.attempts[0].run = 'earlier'
  const ui = render(<BudgetNotice ctx={ctx} draft />)
  expect(ui.container.textContent).toContain((202424).toLocaleString() + ' daily tokens left')
  fireEvent.click(screen.getByRole('button'))
  expect(ctx.panel).toHaveBeenCalledWith('usage')
  ui.rerender(<BudgetNotice ctx={ctx} draft={false} run={run} />)
  expect(screen.getByRole('status').textContent).toContain('All projects')
  expect(ctx.act).not.toHaveBeenCalled()
})
it('hides present-day prices in replay and keeps differently assigned retries in one cost group', () => {
  const ctx = fixture(),
    run = ctx.state.runs[0],
    workers = ctx.state.tasks
  const opts = { run, tasks: workers, messages: [], paused: true, cost: () => '≈ 71.82 credits' }
  const ui = render(<SwarmMap {...opts} />)
  expect(screen.getByText(/71.82 credits/)).toBeTruthy()
  ui.rerender(<SwarmMap {...opts} replay />)
  expect(screen.queryByText(/71.82 credits/)).toBeNull()
  ctx.state.attempts[0].ownedPaths = ['early.wav']
  workers[0].patch = { touched: ['clip.wav'] }
  ui.rerender(<UsageSummary state={ctx.state} attempts={ctx.state.attempts} selected="t" />)
  expect(screen.getByText(/Shared across assignments · early.wav, clip.wav/)).toBeTruthy()
  expect(screen.getAllByText(/71.82 credits/)).toHaveLength(1)
})
it('separates a failed workspace check from completed independent review without enabling acceptance', () => {
  const ctx = fixture(),
    run = ctx.state.runs[0]
  const common = {
    run: 'r',
    project: 'p',
    chat: 'c',
    tree: 'v',
    revision: 1,
    fingerprint: 'f',
    environment: 'synthetic',
  }
  ctx.state.tasks[0].worker = 'author'
  ctx.state.evidence = [
    {
      ...common,
      id: 'd',
      kind: 'diff',
      status: 'passed',
      accessible: true,
      observed: 'Git accepted the prepared changes.',
    },
    {
      ...common,
      id: 'w',
      kind: 'workspace',
      status: 'failed',
      observed: 'Combined files failed verification.',
    },
  ]
  ctx.state.reviews = [
    {
      ...common,
      id: 'review',
      status: 'current',
      verdict: 'accept',
      critic: 'critic',
      issues: [],
      checks: ['diff'],
      observations: 'Inspected every change in this fixture.',
    },
  ]
  expect(assessment(ctx.state, run)).toMatchObject({ review: 'Accepted', decision: 'Failed' })
  ctx.state.evidence[0].kind = 'blend-geometry'
  expect(assessment(ctx.state, run).status(ctx.state.evidence[0])).toBe('Blocked')
})
it('targets a single blocked coordinator, explains combined checks and respects held integration receipts', () => {
  const ctx = fixture(),
    run = ctx.state.runs[0],
    t = ctx.state.tasks[0]
  Object.assign(t, { status: 'completed', patch: { touched: ['clip.wav'] } })
  Object.assign(run, {
    status: 'blocked',
    reason: 'Combined working files failed verification. Nothing was installed.',
  })
  ctx.state.tasks.push({
    ...t,
    id: 'delivery',
    role: 'coordinator',
    specialty: '',
    status: 'blocked',
    reason: run.reason,
    paths: [],
  })
  ctx.state.settings[0].runTokens = 100
  const ui = render(<Diagnostics ctx={ctx} run={run} />)
  expect(screen.getByRole('heading', { name: 'Combined project check stopped integration' })).toBeTruthy()
  expect(screen.getByText(/prepared assignments/)).toBeTruthy()
  expect(screen.getByText(/configured Git push/)).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(ctx.act).toHaveBeenCalledWith(
    { kind: 'control', command: 'retry', task: 'delivery', run: 'r' },
    ctx.scope,
  )
  ui.unmount()
  ctx.state.effects.push({ id: 'pending', kind: 'integration', project: 'p', status: 'hold' })
  render(<Controls ctx={ctx} run={run} />)
  expect(screen.getByRole('button', { name: 'Retry' }).hasAttribute('disabled')).toBe(true)
  expect(screen.getByText(/receipt is still pending/)).toBeTruthy()
})
it('requires a second choice for a broad retry, invalidates it on changes and allows only verification to be requeued', () => {
  const ctx = fixture(),
    run = ctx.state.runs[0],
    t = ctx.state.tasks[0]
  run.status = 'blocked'
  t.status = 'cancelled'
  ctx.state.tasks.push({
    ...t,
    id: 'v',
    role: 'verification',
    specialty: '',
    status: 'blocked',
    paths: [],
    reason: 'Missing tool',
  })
  const view = () => <Verification ctx={{ ...ctx, selection: { run: 'r' } }} runs={[run]} />
  const ui = render(view())
  // A legacy snapshot can be inspected, but cannot authorize a retry.
  expect(screen.queryByText('Retry all…')).toBeNull()
  run.permission = ctx.project.permission
  ui.rerender(view())
  fireEvent.click(screen.getByText('Retry all…'))
  expect(ctx.act).not.toHaveBeenCalled()
  expect(screen.getByText(/Confirm retry of all 2/)).toBeTruthy()
  ctx.state.tasks[0].revision = 7
  ui.rerender(view())
  expect(screen.queryByText(/Confirm retry/)).toBeNull()
  fireEvent.click(screen.getByText('Retry all…'))
  ctx.state.chats[0].archived = true
  ui.rerender(view())
  expect(screen.queryByText(/Confirm retry|Retry all…/)).toBeNull()
  ctx.state.chats[0].archived = false
  ui.rerender(view())
  expect(screen.queryByText(/Confirm retry/)).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Verification 1 · blocked'))
  fireEvent.click(screen.getByRole('button', { name: 'Retry Verification 1' }))
  expect(ctx.act).toHaveBeenCalledExactlyOnceWith({ kind: 'control', command: 'retry', task: 'v', run: 'r' }, ctx.scope)
})
it('keeps status and dependency questions local and hides saved side replies on worker permission loss', () => {
  for (const q of [
    'Is it still running?',
    'How long has this been running?',
    'How many tokens have we used?',
    'What is it waiting on?',
  ])
    expect(localQuestion(q)).toBe(true)
  expect(localQuestion('Why is it still running?')).toBe(false)
  const ctx = fixture()
  ctx.sideTarget = { chat: 'child', run: 'r' }
  ctx.state.chats.push({
    ...ctx.state.chats[0],
    id: 'child',
    branch: 'side-child',
    side: { ...ctx.scope, permission: 1, run: 'r' },
  })
  ctx.state.messages.push({
    id: 'saved',
    chat: 'child',
    project: 'p',
    role: 'assistant',
    text: 'Example answer',
    at: 100,
    revision: 1,
    sideSnapshot: { at: 100, revision: 1, seq: 1, workers: ['t'] },
  })
  const ui = render(<SideChat ctx={ctx} />)
  expect(screen.getByText('Example answer')).toBeTruthy()
  ctx.state.tasks[0].denied = ['read']
  ui.rerender(<SideChat ctx={ctx} />)
  expect(screen.queryByText('Example answer')).toBeNull()
  expect(screen.getByRole('alert').textContent).toContain('access')
})

it('counts retries once, keeps local recovery separate, and links to the affected attempt', () => {
  const ctx = fixture()
  const attempt = {
    ...ctx.state.attempts[0],
    thread: 'worker1',
    context: 100,
    window: 5000,
    status: 'blocked',
  }
  const retry = {
    ...attempt,
    id: 'retry',
    at: attempt.at + 50,
    context: 160,
    status: 'completed',
    tools: {
      groups: {},
      recent: [{ tool: 'blender', key: 'x', failed: true, repeated: true, at: attempt.at, ms: 1 }],
    },
  }
  const local = {
    ...attempt,
    id: 'collect',
    at: attempt.at + 75,
    thread: undefined,
    usage: undefined,
    localCollection: true,
    status: 'completed',
  }
  const follow = vi.fn()
  ctx.state.tasks[0].status = 'completed'
  ctx.state.tasks[0].patch = { touched: ['a.wav', 'b.wav'] }
  ctx.state.runs[0].technical = 'verified'
  const ui = render(
    <UsageSummary state={ctx.state} attempts={[retry, attempt, retry, local]} follow={follow} />,
  )
  expect(screen.getByText(/1 additional model attempt · ≈ 71.82 credits/)).toBeTruthy()
  expect(screen.getByText(/Verified output group · 2 files/)).toBeTruthy()
  expect(screen.getByText(/Local collections without a model call · 1/)).toBeTruthy()
  expect(screen.getByText(/same thread \+60 tokens/)).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Inspect activity' }))
  expect(follow).toHaveBeenCalledWith('r', 'diagnostics', { task: 't', attempt: 'retry' })
  ui.rerender(
    <UsageSummary state={ctx.state} attempts={[attempt, { ...retry, thread: 'new', revision: 2 }]} />,
  )
  expect(screen.queryByText(/same thread/)).toBeNull()
  expect(screen.queryByText(/Verified output group/)).toBeNull()
  ui.rerender(<UsageSummary state={ctx.state} attempts={[attempt, local]} />)
  expect(screen.queryByText(/additional model attempt/)).toBeNull()
})
