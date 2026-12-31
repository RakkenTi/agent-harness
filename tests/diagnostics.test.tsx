// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { Context } from '../src/App'
import { Diagnostics, incidents, sanitized } from '../src/Diagnostics'

vi.mock('../src/Layout', () => ({ floating: '' }))
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  localStorage.clear()
})

function fixture() {
  const scope = { project: 'p', chat: 'c', branch: 'b', expected: 7 }
  const project = { id: 'p', trusted: true }
  const run = {
    ...scope,
    id: 'r',
    revision: 5,
    status: 'blocked',
    editing: true,
    at: 1,
    objective: 'Private prompt',
    testedTree: 'current',
  }
  const task = {
    ...scope,
    id: 't',
    run: 'r',
    number: 1,
    role: 'implementer',
    status: 'blocked',
    paths: ['local-file.js'],
    dependencies: [],
    revision: 2,
    specialty: 'Drawing',
    reason: 'Worker token budget reached',
    at: 1,
  }
  const attempt = {
    ...scope,
    run: 'r',
    task: 't',
    id: 'a',
    status: 'blocked',
    reason: task.reason,
    at: 10,
    ended: 20,
    model: 'fixture',
    pid: 319,
    exitCode: 8,
    revision: 1,
    usage: { input_tokens: 311, cached_input_tokens: 0, total_tokens: 379 },
  }
  return {
    scope,
    project,
    state: {
      projects: [project],
      chats: [{ ...scope, id: 'c', revision: 7 }],
      runs: [run],
      tasks: [task],
      attempts: [attempt],
      settings: [{ id: 'global' }],
      evidence: [],
      effects: [],
      activity: [],
    },
    panel: vi.fn(),
    act: vi.fn().mockResolvedValue(undefined),
    askSide: vi.fn(),
    report: vi.fn(),
    follow: vi.fn(),
  } as unknown as Context
}

it('counts each attempt once, keeps incidental warnings separate and scopes a retry to the latest attempt even when times tie', () => {
  const ctx = fixture(),
    { state } = ctx,
    run = state.runs[0],
    a = state.attempts[0]
  state.attempts.push({ ...a, id: 'b' })
  const row = {
    ...ctx.scope,
    run: 'r',
    task: 't',
    at: 20,
    label: 'Warning',
    text: 'Sample skipped',
  }
  state.activity = [
    { ...row, id: '1', label: 'Failed', severity: 'error', text: a.reason!, attempt: 'a' },
    { ...row, id: '2', label: 'Failed', severity: 'error', text: a.reason! },
    { ...row, id: '3', attempt: 'a' },
    { ...row, id: '4', attempt: 'b' },
  ]
  render(<Diagnostics ctx={ctx} run={run} />)
  expect(screen.getByText('One issue needs attention')).toBeTruthy()
  expect(screen.getAllByText('Recorded reports · 2')).toHaveLength(2)
  expect(screen.getByText('Warnings · 1')).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Retry' }).hasAttribute('disabled')).toBe(false)
  fireEvent.change(screen.getByLabelText('Filter attempt'), { target: { value: 'a' } })
  expect(screen.getAllByText(/Previous attempt/)).toHaveLength(2)
  expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull()
  expect(screen.getByText(/Failed · Drawing/)).toBeTruthy()
  fireEvent.change(screen.getByLabelText('Filter attempt'), { target: { value: 'b' } })
  fireEvent.click(screen.getByRole('button', { name: 'Retry' }))
  expect(ctx.act).toHaveBeenCalledWith(
    { kind: 'control', run: 'r', command: 'retry', task: 't' },
    ctx.scope,
  )
})

it('distinguishes a downstream dependency from another worker with its own cause', () => {
  const ctx = fixture(),
    { state } = ctx,
    run = state.runs[0],
    t = state.tasks[0]
  state.tasks.push(
    {
      ...t,
      id: 'dependent',
      dependencies: ['t'],
      reason: 'Waiting for worker Drawing',
      specialty: 'Layout',
    },
    {
      ...t,
      id: 'other',
      dependencies: ['t'],
      reason: 'Waiting for a render slot',
      specialty: 'Render',
    },
  )
  expect(incidents(state, run).map((i) => [i.task?.id, i.level])).toEqual([
    ['t', 'Needs attention'],
    ['other', 'Needs attention'],
    ['dependent', 'Warnings'],
  ])
  render(<Diagnostics ctx={ctx} run={run} initial={{ task: 'dependent' }} />)
  expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: /Inspect dependency/ }))
  expect(ctx.follow).toHaveBeenCalledWith('r', 'diagnostics', { task: 't' })
  expect(ctx.act).not.toHaveBeenCalled()
})

it('links the exact revision and worker check, keeps its fingerprint local and ignores stale or unrelated rows', () => {
  const ctx = fixture(),
    { state } = ctx,
    run = state.runs[0]
  Object.assign(state.tasks[0], { role: 'verification', reason: 'Verification failed' })
  const check = {
    ...ctx.scope,
    run: 'r',
    task: 't',
    status: 'missing',
    revision: 5,
    tree: 'current',
    observed: 'Missing image',
    kind: 'visual',
    fingerprint: 'real-fingerprint',
  }
  state.evidence = [
    { ...check, id: 'old', revision: 4 },
    { ...check, id: 'wrong-tree', tree: 'old' },
    { ...check, id: 'bad', branch: 'elsewhere', observed: 'foreign-record' },
    { ...check, id: 'foreign', project: 'other', observed: 'foreign-record' },
    { ...check, id: 'match' },
  ]
  const ui = render(<Diagnostics ctx={ctx} run={run} initial={{ task: 't', evidence: 'match' }} />)
  expect(screen.getByText('One issue needs attention')).toBeTruthy()
  expect(screen.getByText('real-fingerprint').closest('details')?.open).toBe(false)
  expect(ui.container.textContent).not.toContain('foreign-record')
  fireEvent.click(screen.getByRole('button', { name: 'View failed check' }))
  expect(ctx.follow).toHaveBeenCalledWith('r', 'check', { task: 't', evidence: 'match' })
  ui.unmount()
  state.evidence.push({ ...check, id: 'other', kind: 'runtime' })
  render(<Diagnostics ctx={ctx} run={run} />)
  const buttons = screen.getAllByRole('button', { name: 'View failed check' })
  expect(buttons.length).toBe(2)
  buttons.forEach((b) => fireEvent.click(b))
  expect(ctx.follow).toHaveBeenCalledWith('r', 'check', { task: 't', evidence: 'other' })
  expect(ctx.act).not.toHaveBeenCalled()
})

it('holds editing for untrusted projects and withholds controls on archived or superseded history', () => {
  const ctx = fixture(),
    { state } = ctx,
    run = state.runs[0]
  Object.assign(ctx.project, { trusted: false })
  const ui = render(<Diagnostics ctx={ctx} run={run} />)
  expect(screen.getByRole('button', { name: 'Retry' }).hasAttribute('disabled')).toBe(true)
  fireEvent.click(screen.getByRole('button', { name: 'Projects and trust' }))
  expect(ctx.panel).toHaveBeenCalledWith('projects')
  Object.assign(state.chats[0], { archived: true })
  ui.rerender(<Diagnostics ctx={ctx} run={run} />)
  expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull()
  expect(screen.queryByRole('button', { name: 'Ask in side chat' })).toBeNull()
  Object.assign(state.chats[0], { archived: false })
  ui.rerender(<Diagnostics ctx={ctx} run={{ ...run, technical: 'superseded' }} />)
  expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
})

it('only holds a native contributor denial while the required operation remains denied', () => {
  const ctx = fixture(),
    { state } = ctx,
    run = state.runs[0]
  const author = state.tasks[0]
  author.status = 'completed'
  author.denied = ['gameTest']
  state.tasks.push({
    ...author,
    id: 'checks',
    number: 2,
    status: 'blocked',
    role: 'verification',
    denied: [],
    reason: 'Contributor 1 must allow GameTest. GameTest is prohibited by your restrictions.',
  })
  const ui = render(<Diagnostics ctx={ctx} run={run} />)
  const retry = () => screen.getByRole('button', { name: 'Retry' })
  expect(retry().hasAttribute('disabled')).toBe(true)
  expect(ui.container.textContent).toContain('A contributor still denies')
  author.denied = ['push']
  ui.rerender(<Diagnostics ctx={ctx} run={run} />)
  expect(retry().hasAttribute('disabled')).toBe(false)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('previews the same fixed-vocabulary text it copies and keeps technical details local', async () => {
  const ctx = fixture(),
    { state } = ctx,
    run = state.runs[0],
    a = state.attempts[0]
  const writeText = vi.fn().mockResolvedValue(undefined)
  vi.stubGlobal('navigator', { clipboard: { writeText } })
  Object.assign(a, {
    text: 'unshared code\nAPI_KEY="abc\ndef"\n/home/person/file',
    runtimeSandbox: 'read-only',
  })
  const ui = render(<Diagnostics ctx={ctx} run={run} />)
  expect(screen.getByText('Model unconfirmed · Mode unconfirmed')).toBeTruthy()
  expect(screen.getByText('read-only').closest('details')?.open).toBe(false)
  for (const value of ['319', '311', '0', '8', '379']) expect(screen.getByText(value)).toBeTruthy()
  expect(ui.container.textContent).not.toMatch(/abc|def"|person/)
  const preview = screen.getByText('Preview safe summary').closest('details')!
  fireEvent.click(screen.getByText('Preview safe summary'))
  const copy = preview.querySelector('pre')!.textContent!
  expect(copy).not.toMatch(/Private prompt|Drawing|local-file|unshared code|read-only|319|fixture/)
  expect(copy).toContain('Usage limit reached')
  fireEvent.click(screen.getByRole('button', { name: 'Copy safe summary' }))
  expect(writeText).toHaveBeenCalledWith(copy)
  expect(ctx.act).not.toHaveBeenCalled()
  expect(sanitized('token="one\ntwo"\n-----BEGIN PRIVATE KEY-----\nthree')).not.toMatch(
    /one|two|three/,
  )
  expect(sanitized('x'.repeat(5000)).length).toBeLessThanOrEqual(1600)
})
