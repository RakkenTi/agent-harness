// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { SideChat } from '../src/SideChat'
import { readableRuns } from '../src/historyAccess'
import { emptyDraft } from '../src/model'
import type { Context } from '../src/App'

vi.mock('../src/Layout', () => ({ floating: '' }))
afterEach(() => {
  cleanup()
  localStorage.clear()
})

function fixture() {
  const scope = { chat: 'main', project: 'p', branch: 'branch', expected: 2 }
  const project = { id: 'p', permission: 1 }
  const side = { ...scope, permission: 1, run: 'source' }
  const child = {
    id: 'child',
    project: 'p',
    side,
    branch: 'side-child',
    revision: 2,
    title: 'Private label',
  }
  const owner = { ...scope, run: 'source', task: 'worker' }
  const source = {
    ...scope,
    id: 'source',
    permission: 1,
    revision: 2,
    status: 'working',
    objective: 'Private objective',
    sessionReads: [{ project: 'other', from: 'p', chat: 'quote', permission: 5 }],
  }
  return {
    scope,
    project,
    act: vi.fn().mockResolvedValue({}),
    flushSide: vi.fn(),
    sideDraft: emptyDraft,
    follow: vi.fn(),
    insert: vi.fn(),
    sideTarget: { chat: 'child', run: 'source' },
    state: {
      settings: [],
      projects: [project, { id: 'other', permission: 5 }],
      links: [{ project: 'p', target: 'other' }],
      chats: [{ id: 'main', ...scope, title: 'Parent' }, { id: 'quote', project: 'other' }, child],
      runs: [
        source,
        {
          id: 'reply',
          project: 'p',
          chat: 'child',
          branch: child.branch,
          status: 'completed',
          side: {},
        },
      ],
      tasks: [{ ...owner, id: 'worker', number: 4 }],
      attempts: [
        {
          ...owner,
          id: 'a',
          at: 100,
          updated: 200,
          status: 'working',
          compactions: 2,
        },
        { ...owner, id: 'hidden', at: 500, status: 'foreign', branch: 'other' },
      ],
      messages: [
        {
          chat: 'child',
          project: 'p',
          id: 'm',
          at: 10,
          role: 'assistant',
          text: 'Private answer',
          sideSnapshot: { seq: 9, at: 10, revision: 1, workers: ['worker'] },
        },
      ],
    },
  } as unknown as Context
}

it.each(['unlink', 'regrant', 'delete', 'deny'])('rechecks a referenced chat on %s', (reason) => {
  const ctx = fixture()
  const view = render(<SideChat ctx={ctx} />)
  expect(screen.getByText('Private answer')).toBeTruthy()
  expect(readableRuns(ctx.state).some((r) => r.id === 'reply')).toBe(true)
  if (reason === 'unlink') ctx.state.links = []
  if (reason === 'regrant') ctx.state.projects[1].permission++
  if (reason === 'deny') ctx.state.projects[1].denied = ['read']
  if (reason === 'delete') ctx.state.chats.splice(1, 1)
  view.rerender(<SideChat ctx={ctx} />)
  expect(document.body.textContent).not.toContain('Private')
  expect(screen.queryByLabelText('Side question')).toBeNull()
  expect(readableRuns(ctx.state).some((r) => r.id === 'reply')).toBe(false)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('marks a reassigned worker snapshot out of date even at the same parent revision', () => {
  const ctx = fixture()
  const task = ctx.state.tasks[0]
  task.worker = 'first'
  task.revision = 3
  ctx.state.messages[0].sideSnapshot = {at:10,seq:9,revision:2,workers:['worker'],assignments:[['worker','first',3]]}
  const view = render(<SideChat ctx={ctx} />)
  expect(screen.queryByText(/Event 9.*Out of date/)).toBeNull()
  task.worker = 'next'
  view.rerender(<SideChat ctx={ctx} />)
  expect(screen.getByText(/Event 9.*Out of date/)).toBeTruthy()
  expect(ctx.act).not.toHaveBeenCalled()
})

it('shows scoped compactions without refreshing an older answer or invoking a model', () => {
  const ctx = fixture()
  render(<SideChat ctx={ctx} />)
  expect(screen.getByText(/Event 9.*Out of date/)).toBeTruthy()
  fireEvent.click(screen.getByText(/Latest worker reports/))
  expect(screen.getByText(/Worker 4.*2 compactions/)).toBeTruthy()
  expect(document.body.textContent).not.toContain('foreign')
  fireEvent.click(screen.getByText('View attempt'))
  expect(ctx.follow).toHaveBeenCalledWith('source', 'activity', {
    task: 'worker',
    attempt: 'a',
  })
  expect(ctx.act).not.toHaveBeenCalled()
})

it('updates scoped checks and frame counters while preserving the original answer', () => {
  const ctx = fixture()
  const record = {
    id: 'check',
    task: 'worker',
    project: 'p',
    chat: 'main',
    run: 'source',
    revision: 2,
    at: 200,
    kind: 'Viewport',
    status: 'failed',
    accessible: false,
    observed: 'Private command output',
  }
  ctx.state.evidence = [
    record,
    { ...record, id: 'old', revision: 1, kind: 'Old' },
    { ...record, id: 'unrelated', task: 'other', kind: 'Unrelated' },
    { ...record, id: 'stale', status: 'stale', kind: 'Stale' },
    {
      ...record,
      id: 'origin',
      sessionOrigins: [{ project: 'other', chat: 'x', from: 'p' }],
      kind: 'Unlinked',
    },
  ]
  const view = render(<SideChat ctx={ctx} />)
  fireEvent.click(screen.getByText(/Verification · Revision 2/))
  expect(screen.getByText(/Viewport · failed/)).toBeTruthy()
  expect(screen.getAllByText('Inspect check')).toHaveLength(1)
  expect(document.body.textContent).not.toMatch(
    /Unlinked|Old|Stale|Unrelated|Private command output/,
  )
  fireEvent.click(screen.getByText('Inspect check'))
  expect(ctx.follow).toHaveBeenCalledWith('source', 'check', {
    task: 'worker',
    evidence: 'check',
  })
  ctx.state.attempts[0].workload = {
    frame: 3,
    frames: 10,
    cpuMs: 0,
    processes: 1,
    written: 0,
    observed: 250,
  }
  record.status = 'passed'
  view.rerender(<SideChat ctx={ctx} />)
  expect(screen.getByText(/Viewport · passed/)).toBeTruthy()
  expect(screen.getByText(/Frame 3 of 10/)).toBeTruthy()
  expect(screen.getByText(/Event 9.*Out of date/)).toBeTruthy()
  expect(ctx.act).not.toHaveBeenCalled()
})

it('closes and reopens the selected child only, preserving the main conversation', async () => {
  const ctx = fixture()
  const view = render(<SideChat ctx={ctx} />)
  const child = {
    project: 'p',
    chat: 'child',
    branch: 'side-child',
    expected: 2,
  }
  fireEvent.click(screen.getByText('Close side chat'))
  await waitFor(() =>
    expect(ctx.act).toHaveBeenCalledWith({ kind: 'archive', archived: true }, child),
  )
  ctx.state.chats[2].archived = true
  view.rerender(<SideChat ctx={ctx} />)
  expect(screen.queryByText('Private answer')).toBeNull()
  fireEvent.click(screen.getByText('Closed side chats'))
  fireEvent.click(screen.getByText('Reopen Private label'))
  await waitFor(() =>
    expect(ctx.act).toHaveBeenCalledWith({ kind: 'archive', archived: false }, child),
  )
  ctx.state.chats[2].archived = false
  view.rerender(<SideChat ctx={ctx} />)
  expect(screen.getByText('Private answer')).toBeTruthy()
  expect(ctx.insert).not.toHaveBeenCalled()
  expect(ctx.follow).not.toHaveBeenCalled()
})

it('does not close a side draft or send it to the parent', async () => {
  const ctx = fixture()
  ctx.sideDraft = () => ({ ...emptyDraft(), text: 'not sent' })
  render(<SideChat ctx={ctx} />)
  fireEvent.click(screen.getByText('Close side chat'))
  await screen.findByText(/Send or clear/)
  expect(ctx.act).not.toHaveBeenCalled()
  expect(ctx.insert).not.toHaveBeenCalled()
})

it('keeps two side panels independent through focus, local status, cancellation and remount', async () => {
  const ctx = fixture()
  const other = {
    ...ctx.state.chats[2],
    id: 'second',
    branch: 'side-second',
    title: 'Second panel',
  }
  ctx.state.chats.push(other)
  ctx.state.runs[1].status = 'working'
  ctx.state.runs.push({
    ...ctx.state.runs[1],
    id: 'waiting',
    chat: other.id,
    branch: other.branch,
    status: 'queued',
  })
  ctx.acknowledgeSide = vi.fn()
  ctx.sideDraft = (id) => ({ ...emptyDraft(), text: id + ' draft' })
  const original = JSON.stringify(ctx.state)
  const main = render(<SideChat ctx={ctx} />)
  const second = render(
    <SideChat ctx={{ ...ctx, sideTarget: { chat: other.id, run: 'source' } }} />,
  )
  const firstPanel = within(main.container)
  const secondPanel = within(second.container)
  for (let i = 0; i < 3; i++) {
    firstPanel.getByDisplayValue('child draft').focus()
    secondPanel.getByDisplayValue('second draft').focus()
  }
  fireEvent.click(secondPanel.getByText(/Check status, usage and dependencies/))
  await waitFor(() =>
    expect(ctx.act).toHaveBeenCalledWith({
      kind: 'askSide',
      question: expect.objectContaining({ chat: 'second', run: 'source', model: false }),
    }),
  )
  fireEvent.click(firstPanel.getByText('Stop side reply'))
  expect(ctx.act).toHaveBeenLastCalledWith(
    { kind: 'control', command: 'cancel', run: 'reply' },
    { project: 'p', chat: 'child', branch: 'side-child', expected: 2 },
  )
  expect(ctx.acknowledgeSide).not.toHaveBeenCalled()
  expect(ctx.insert).not.toHaveBeenCalled()
  expect(ctx.act).toHaveBeenCalledTimes(2)
  expect(JSON.stringify(ctx.state)).toBe(original)
  main.unmount()
  second.unmount()
  render(<SideChat ctx={ctx} />)
  expect(screen.getByDisplayValue('second draft')).toBeTruthy()
  expect(screen.getByText('queued')).toBeTruthy()
  expect(screen.queryByText('Private answer')).toBeNull()
})

it('rechecks the original side answer even when only its text changed', () => {
  const ctx = fixture()
  const view = render(<SideChat ctx={ctx} />)
  fireEvent.click(screen.getByText(/Send to main thread/))
  ctx.state.messages[0].text = 'Updated answer'
  view.rerender(<SideChat ctx={ctx} />)
  fireEvent.click(screen.getByText('Append to draft'))
  expect(screen.getByRole('alert').textContent).toContain('changed')
  expect(ctx.insert).not.toHaveBeenCalled()
  expect(ctx.act).not.toHaveBeenCalled()
})
