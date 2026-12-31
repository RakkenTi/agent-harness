// @vitest-environment jsdom
import { afterEach, it, expect, vi } from 'vitest'
import { cleanup, render, screen, fireEvent } from '@testing-library/react'
import { Diagnostics, incidents, sanitized } from '../src/Diagnostics'
import { SideChat } from '../src/SideChat'
import { retryHold } from '../src/Timeline'
import { assessment } from '../src/verificationState'
import { Verification } from '../src/Verification'
import { emptyDraft } from '../src/model'
import type { Context } from '../src/App'
vi.mock('../src/Layout', () => ({ floating: '' }))
afterEach(() => {
  cleanup()
  localStorage.clear()
})
function fixture() {
  const scope = { project: 'p', chat: 'c', branch: 'b', expected: 1 }
  const project = { id: 'p', permission: 1, name: 'Fixture' }
  const run = {
    ...scope,
    id: 'r',
    objective: 'Make a clip',
    revision: 3,
    status: 'blocked',
    technical: 'pending',
    at: 1000,
    permission: 1,
    editing: true,
  }
  const task = {
    ...scope,
    id: 't',
    run: 'r',
    number: 2,
    role: 'implementer',
    worker: 'creator',
    status: 'blocked',
    paths: ['clip.wav'],
    reason: 'Worker token budget reached',
    dependencies: [],
  }
  const attempts = [
    { id: 'old', reason: 'Blender timed out' },
    { id: 'new', reason: task.reason },
  ].map((a, i) => ({
    ...scope,
    ...a,
    at: 1000 + i * 100,
    status: 'blocked',
    run: 'r',
    task: 't',
    usage: { total_tokens: 120 },
    tools: { recent: [{ at: 1001 + i * 100, tool: 'blender', failed: true }] },
  }))
  const state = {
    settings: [{ id: 'global' }],
    projects: [project],
    tasks: [task],
    attempts,
    runs: [run],
    evidence: [],
    reviews: [],
    chats: [{ ...scope, id: 'c', title: 'Source' }],
    messages: [],
    activity: [],
    effects: [],
    approvals: [],
    artifacts: [],
  }
  return {
    state,
    scope,
    project,
    sideDraft: emptyDraft,
    insert: vi.fn(),
    act: vi.fn(),
    follow: vi.fn(),
    askSide: vi.fn(),
  } as unknown as Context
}
it('isolates the current budget stop, keeps the previous failure and blocks only exhausted explicit caps', () => {
  const ctx = fixture(),
    run = ctx.state.runs[0]
  expect(incidents(ctx.state, run).map((i) => [i.name, i.level])).toEqual([
    ['Usage limit reached', 'Needs attention'],
    ['Worker stopped reporting', 'Warnings'],
  ])
  expect(retryHold(ctx, run, 't')).toBe('')
  ctx.state.settings[0].workerTokens = 220
  expect(retryHold(ctx, run, 't')).toContain('cap')
  ctx.state.settings[0].workerTokens = 0
  expect(retryHold(ctx, run, 't')).toBe('')
})
it('opens an exact attempt and filters tool results while bounding a long live timeline', () => {
  const ctx = fixture(),
    run = ctx.state.runs[0]
  ctx.state.activity = Array.from({ length: 600 }, (_, i) => ({
    ...ctx.scope,
    id: 'e' + i,
    run: 'r',
    task: 't',
    attempt: 'old',
    at: 1010 + i,
    label: 'Record ' + i,
    text: 'private_key=discard',
  }))
  const ui = render(<Diagnostics ctx={ctx} run={run} initial={{ task: 't', attempt: 'old' }} />)
  expect(ui.container.querySelectorAll('article').length).toBeLessThan(60)
  expect(ui.container.textContent).not.toContain('discard')
  fireEvent.click(screen.getByText('Ask in side chat'))
  expect(ctx.askSide).toHaveBeenCalledWith('r', 't', undefined, {
    attempt: 'old',
    evidence: undefined,
  })
  fireEvent.change(screen.getByLabelText('Filter tool'), { target: { value: 'blender' } })
  expect(screen.getByText(/Attempt 1 · blender · failed/)).toBeTruthy()
  expect(screen.queryByText(/Attempt 2 · blender/)).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
  expect(sanitized('C:\\Users\\someone\\Desktop\\private.txt')).not.toContain('someone')
})
it('rejects missing artifacts, a mismatched tree, or a creator verdict and distinguishes missing checks from failures', () => {
  const ctx = fixture(),
    state = ctx.state,
    run = state.runs[0]
  Object.assign(run, { status: 'ready_to_test', technical: 'verified', testedTree: 'tree' })
  const shared = { run: 'r', project: 'p', revision: 3, tree: 'tree' }
  state.evidence = [
    {
      ...shared,
      id: 'check',
      kind: 'audio',
      task: 'v',
      status: 'passed',
      accessible: true,
      artifacts: ['clip'],
      fingerprint: 'fp',
      environment: 'fixture',
      observed: 'Decoded the clip and measured playback.',
    },
  ]
  state.reviews = [
    {
      ...shared,
      id: 'rev',
      status: 'current',
      critic: 'reader',
      observations: 'Listened to the supplied evidence.',
      issues: [],
      checks: ['audio'],
      verdict: 'accept',
    },
  ]
  const status = () => assessment(state, run)
  expect(status().decision).toBe('Blocked')
  state.artifacts = [{ id: 'clip', project: 'p' }]
  expect(status().review).toBe('Accepted')
  state.reviews[0].critic = 'creator'
  expect(status().decision).toBe('Blocked')
  state.reviews[0].critic = 'reader'
  state.evidence[0].tree = 'unrelated'
  expect(status().status(state.evidence[0])).toBe('Out of date')
  expect(status().decision).toBe('Blocked')
  Object.assign(state.evidence[0], { tree: 'tree', status: 'missing' })
  expect(status().decision).toBe('Blocked')
  state.evidence[0].status = 'failed'
  expect(status().decision).toBe('Failed')
  render(<Verification ctx={{ ...ctx, selection: { run: 'r', evidence: 'check' } }} runs={[run]} />)
  expect(screen.queryByText('Accept result')).toBeNull()
  fireEvent.click(screen.getByText('Check in Diagnostics'))
  expect(ctx.follow).toHaveBeenCalledWith('r', 'diagnostics', { task: 'v', evidence: 'check' })
})
it('shows no required checks for a completed read-only question', () => {
  const ctx = fixture()
  ctx.state.tasks = []
  const run = { ...ctx.state.runs[0], editing: undefined, status: 'completed' }
  render(<Verification ctx={ctx} runs={[run]} />)
  expect(screen.getByText('No files were changed. No checks were required.')).toBeTruthy()
  expect(screen.queryByText('Run Godot scene')).toBeNull()
})
it('invalidates a handoff if a draft changed and stops showing replies after permission loss', () => {
  const ctx = fixture()
  ctx.sideTarget = { chat: 'child', run: 'r' }
  ctx.state.chats.push({
    ...ctx.state.chats[0],
    id: 'child',
    branch: 'side-child',
    side: { ...ctx.scope, permission: 1, run: 'r' },
  })
  ctx.state.messages = [
    {
      id: 'm',
      chat: 'child',
      project: 'p',
      role: 'assistant',
      text: 'Saved answer',
      revision: 1,
      at: 100,
    },
  ]
  const view = render(<SideChat ctx={ctx} />)
  fireEvent.click(screen.getByText(/Send to main thread/))
  view.rerender(<SideChat ctx={{ ...ctx, draftStamp: 4 }} />)
  fireEvent.click(screen.getByText('Append to draft'))
  expect(ctx.insert).not.toHaveBeenCalled()
  expect(screen.getByRole('alert').textContent).toContain('changed')
  view.rerender(<SideChat ctx={{ ...ctx, project: { ...ctx.project, permission: 2 } }} />)
  expect(screen.queryByText('Saved answer')).toBeNull()
  expect(screen.queryByLabelText('Side question')).toBeNull()
})
