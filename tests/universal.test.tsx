// @vitest-environment jsdom
import React from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { render, screen, cleanup, fireEvent, waitFor } from '@testing-library/react'
import { ContextMeter } from '../src/ContextMeter'
import { SideChat, localQuestion } from '../src/SideChat'
import { available, enabled } from '../src/Plugins'
import { incidents } from '../src/Diagnostics'
import { emptyDraft, type Attempt, type Project, type Run, type State } from '../src/model'
import type { Context } from '../src/App'
vi.mock('../src/Layout', () => ({ floating: '' }))
it('routes simple status questions to records without turning a request for analysis into a status check', () => {
  expect(localQuestion("What's the status?")).toBe(true)
  expect(localQuestion('What is the token usage?')).toBe(true)
  expect(localQuestion('Check my usage and reduce it')).toBe(false)
  expect(localQuestion('Show me current progress, dependencies and usage')).toBe(true)
  expect(localQuestion('Why did the worker use so many tokens?')).toBe(false)
})
it('keeps parent and unfinished side drafts separate when changing side conversations', () => {
  const scope = { chat: 'c', branch: 'b', project: 'p', expected: 2 }
  const sideDraft = (id: string) => ({
    ...emptyDraft(),
    text: id === 'unsent' ? 'Unsent question' : '',
  })
  localStorage.setItem(
    'agent.v1.question.p.c.b.unsent',
    JSON.stringify([{ chat: 'unsent', run: 'r' }]),
  )
  const ctx = {
    scope,
    sideDraft,
    sideTarget: { chat: 'new', run: 'r' },
    state: {
      chats: [{ id: 'c', title: 'Main', ...scope }],
      messages: [],
      tasks: [],
      runs: [{ id: 'r', turn: 1, revision: 1, objective: 'Work', ...scope }],
      attempts: [],
    },
  } as unknown as Context
  render(<SideChat ctx={ctx} />)
  fireEvent.change(screen.getByLabelText('Side conversations'), { target: { value: 'unsent' } })
  expect((screen.getByLabelText('Side question') as HTMLTextAreaElement).value).toEqual(
    'Unsent question',
  )
})
afterEach(() => {
  cleanup()
  localStorage.clear()
})
it('exposes current occupancy on hover and focus without summing siblings', () => {
  const open = vi.fn()
  render(
    <ContextMeter
      owner="Animator"
      a={{ window: 272000, context: 84312, compactions: 1, at: 0 } as Attempt}
      open={open}
    />,
  )
  const button = screen.getByRole('button')
  fireEvent.focus(button)
  expect(screen.getByRole('tooltip').textContent).toContain('84,312 / 272,000 tokens')
  expect(screen.getByRole('tooltip').textContent).toContain('31% used · 187,688 remaining')
  fireEvent.keyDown(button, { key: 'Escape' })
  expect(screen.queryByRole('tooltip')).toBeNull()
  fireEvent.mouseEnter(button)
  fireEvent.click(button)
  expect(open).toHaveBeenCalledOnce()
})
it('isolates private plugins from unrelated Godot projects', () => {
  const p = { kind: 'Godot' } as Project
  expect(available(p, 'game')).toBe(true)
  expect(enabled(p, 'extension')).toBe(false)
  expect(available(p, 'connector')).toBe(false)
  expect(available({ ...p, plugins: { godot: false } }, 'game')).toBe(false)
  expect(available({ ...p, connector: true }, 'connector')).toBe(true)
})
it('reports a repeated fault once and marks fixed attempts as resolved', () => {
  const run = { id: 'r', status: 'completed' } as Run
  const state = {
    tasks: [{ run: 'r', id: 't', status: 'completed' }],
    attempts: [1, 2].map((at) => ({
      at,
      status: 'blocked',
      task: 't',
      run: 'r',
      reason: 'Tool access denied',
    })),
  } as unknown as State
  expect(incidents(state, run)).toMatchObject([{ level: 'Resolved', count: 2, first: 1, last: 2 }])
})
it('requests a local snapshot without submitting, cancelling or editing the main draft', async () => {
  const scope = { chat: 'c', branch: 'b', project: 'p', expected: 4 }
  const act = vi.fn().mockResolvedValue({}),
    insert = vi.fn()
  const ctx = {
    scope,
    act,
    insert,
    flushSide: vi.fn(),
    sideDraft: () => emptyDraft(),
    sideTarget: { chat: 's', run: 'r' },
    state: {
      chats: [
        { id: 'c', title: 'Source', ...scope },
        { id: 's', project: 'p', side: { ...scope, run: 'r' } },
      ],
      messages: [{ chat: 's', project: 'p', id: 'm', role: 'assistant', text: 'My answer', at: 2 }],
      tasks: [],
      runs: [{ ...scope, id: 'r', turn: 1, revision: 3, objective: 'Move a box' }],
      attempts: [],
    },
  } as unknown as Context
  render(<SideChat ctx={ctx} />)
  fireEvent.click(screen.getByText(/Check status/))
  await waitFor(() =>
    expect(act).toHaveBeenCalledWith(
      expect.objectContaining({
        kind: 'askSide',
        question: expect.objectContaining({ chat: 's', model: false, run: 'r' }),
      }),
    ),
  )
  fireEvent.click(screen.getByText(/Send to main thread/))
  expect(insert).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Append to draft'))
  expect(insert).toHaveBeenCalledWith('My answer')
  expect(act).toHaveBeenCalledOnce()
})

it('protects unselected titles and names the selected chat without asking a worker', async () => {
  const scope = { chat: 'main', branch: 'branch', project: 'p', expected: 2 }
  const act = vi.fn().mockResolvedValue({})
  const ctx = {
    scope,
    act,
    sideTarget: { chat: 'one', run: 'r' },
    sideDraft: () => emptyDraft(),
    state: {
      chats: [
        { id: 'main', ...scope, title: 'Main' },
        {
          id: 'one',
          project: 'p',
          branch: 'side-one',
          side: { ...scope, run: 'r' },
          revision: 2,
          nameVersion: 1,
          title: 'Open chat',
        },
        {
          id: 'two',
          project: 'p',
          branch: 'side-two',
          side: { ...scope, run: 'r' },
          title: 'Private title',
        },
      ],
      messages: [{ chat: 'two', project: 'p', sideSnapshot: { workers: ['revoked'] } }],
      tasks: [],
      runs: [{ id: 'r', ...scope, turn: 1, revision: 2, objective: 'Work' }],
      attempts: [],
    },
  } as unknown as Context
  render(<SideChat ctx={ctx} />)
  expect(screen.queryByText(/Private title/)).toBeNull()
  expect(screen.getByText('Source access changed')).toBeTruthy()
  fireEvent.click(screen.getByText('Rename side chat'))
  fireEvent.change(screen.getByLabelText('Side chat name'), { target: { value: 'Timing' } })
  fireEvent.click(screen.getByText('Save name'))
  await waitFor(() => expect(screen.queryByText('Save name')).toBeNull())
  expect(act).toHaveBeenCalledExactlyOnceWith({
    kind: 'renameSide',
    chat: 'one',
    expected: 2,
    nameVersion: 1,
    title: 'Timing',
  })
})

it('consumes the selected draft once without issuing a second write or consuming shortcut input', async () => {
  const scope = { chat: 'm', branch: 'b', project: 'p', expected: 1 }
  const act = vi.fn().mockResolvedValue({})
  const saveSide = vi.fn(),
    acknowledgeSide = vi.fn()
  const draft = { ...emptyDraft(), text: 'Show current status, usage and dependencies', stamp: 3 }
  const ctx = {
    scope,
    act,
    saveSide,
    acknowledgeSide,
    flushSide: async () => {},
    sideDraft: () => draft,
    sideTarget: { chat: 'child', run: 'r' },
    state: {
      chats: [{ id: 'm', ...scope, title: 'Main' }],
      messages: [],
      tasks: [],
      attempts: [],
      runs: [{ id: 'r', ...scope, turn: 1, revision: 2, objective: 'Work' }],
    },
  } as unknown as Context
  render(<SideChat ctx={ctx} />)
  fireEvent.click(screen.getByText(/Check status/))
  await waitFor(() => expect(act).toHaveBeenCalledOnce())
  expect(act.mock.calls[0][0].question.draftStamp).toBeUndefined()
  expect(acknowledgeSide).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Answer locally'))
  await waitFor(() => expect(acknowledgeSide).toHaveBeenCalledExactlyOnceWith('child', draft))
  expect(act.mock.calls[1][0].question.draftStamp).toBe(3)
  expect(saveSide).not.toHaveBeenCalled()
})

it('keeps a newer side draft received during the send', async () => {
  const scope = { chat: 'm', branch: 'b', project: 'p', expected: 1 }
  let resolve!: () => void
  const act = vi.fn(
    () =>
      new Promise<void>((done) => {
        resolve = done
      }),
  )
  const saveSide = vi.fn()
  const acknowledgeSide = vi.fn()
  const context = (text: string, stamp: number) =>
    ({
      scope,
      act,
      saveSide,
      acknowledgeSide,
      flushSide: async () => {},
      sideDraft: () => ({ ...emptyDraft(), text, stamp }),
      sideTarget: { chat: 'child', run: 'r' },
      state: {
        chats: [{ id: 'm', ...scope, title: 'Main' }],
        messages: [],
        tasks: [],
        attempts: [],
        runs: [{ id: 'r', ...scope, turn: 1, revision: 2, objective: 'Work' }],
      },
    }) as unknown as Context
  const view = render(<SideChat ctx={context('What does this mean?', 1)} />)
  fireEvent.click(screen.getByText('Ask Astra'))
  await waitFor(() => expect(act).toHaveBeenCalledOnce())
  view.rerender(<SideChat ctx={context('Updated in another panel', 2)} />)
  resolve()
  await waitFor(() =>
    expect((screen.getByLabelText('Side question') as HTMLTextAreaElement).disabled).toBe(false),
  )
  expect(saveSide).not.toHaveBeenCalled()
  expect(acknowledgeSide).not.toHaveBeenCalled()
  expect(act).toHaveBeenCalledWith(
    expect.objectContaining({ question: expect.objectContaining({ draftStamp: 1 }) }),
  )
})
