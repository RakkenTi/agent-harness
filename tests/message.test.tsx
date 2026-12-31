// @vitest-environment jsdom
import React from 'react'
import { useBranchNavigation } from '../src/useBranchNavigation'
import { act, cleanup, fireEvent, render, renderHook, screen } from '@testing-library/react'
import { it, afterEach, expect, vi } from 'vitest'
import type { Context } from '../src/App'
import type { Run } from '../src/model'
import { MessageContext } from '../src/MessageContext'

afterEach(cleanup)
function context() {
  const scope = { chat: 'story', branch: 'draft', project: 'bridge', expected: 2 }
  const run = { ...scope, id: 'turn', commit: 'a'.repeat(40) } as unknown as Run
  const cp = {
    ...scope,
    id: 'point',
    run: 'turn',
    at: 1,
    task: 'worker',
    reason: 'Before dispatch',
    revision: 4,
  }
  const ctx = {
    scope,
    follow: vi.fn(),
    panel: vi.fn(),
    state: {
      checkpoints: [
        cp,
        { ...cp, id: 'earlier', run: 'other', reason: 'Other objective' },
        { ...cp, id: 'outside', project: 'unrelated', reason: 'Different permission' },
      ],
      plans: [
        {
          ...scope,
          id: 'plan',
          at: 2,
          run: 'turn',
          revision: 4,
          objective: 'Repair the pier',
          tasks: [{}],
        },
      ],
      tasks: [{ id: 'worker', run: 'turn', role: 'implementer', number: 2 }],
    },
  } as unknown as Context
  return { run, ctx }
}
it('opens the exact turn and offers only its own project and worker checkpoints', () => {
  const { run, ctx } = context()
  const close = vi.fn()
  render(<MessageContext run={run} ctx={ctx} close={close} />)
  fireEvent.click(screen.getByText('Checkpoints · 2'))
  expect(screen.getByText('Repair the pier')).toBeTruthy()
  expect(screen.getByText('implementer 2')).toBeTruthy()
  expect(screen.queryByText('Other objective')).toBeNull()
  expect(screen.queryByText('Different permission')).toBeNull()
  for (const [label, action] of [
    ['Workers', 'activity'],
    ['Usage', 'usage'],
    ['Changes', 'review'],
    ['Review revert…', 'revert'],
  ]) {
    fireEvent.click(screen.getByText(label))
    expect(ctx.follow).toHaveBeenLastCalledWith('turn', action)
  }
  expect(close).toHaveBeenCalledTimes(4)
})
it('copied and stale turns cannot open checks or a revert for a different branch', () => {
  const { run, ctx } = context()
  const view = render(<MessageContext ctx={ctx} close={vi.fn()} />)
  for (const candidate of [
    undefined,
    { ...run, branch: 'foreign' },
    { ...run, project: 'reef' },
    { ...run, chat: 'other' },
    { ...run, commit: undefined },
  ]) {
    view.rerender(<MessageContext ctx={ctx} run={candidate} close={vi.fn()} />)
    expect(screen.queryByText('Review revert…')).toBeNull()
    expect(screen.getByText('Project changes')).toBeTruthy()
    if (candidate?.commit || !candidate) expect(screen.queryByText(/Checkpoints/)).toBeNull()
  }
})

it('waits for the atomic branch replay and never navigates away from newer work', () => {
  const { ctx } = context()
  const receipt = { chat: 'copy', branch: 'copy-branch', revision: 2, operation: 'fresh' }
  const next = {
    ...ctx.scope,
    id: receipt.chat,
    branch: receipt.branch,
    title: 'Branch',
    revision: 2,
    archived: false,
    at: 5,
  }
  const navigate = vi.fn()
  const pending = { ...ctx, navigate, state: { ...ctx.state, chats: [] } } as Context
  const ready = { ...pending, state: { ...pending.state, chats: [next] } }
  const { result, rerender } = renderHook((props: Context) => useBranchNavigation(props), {
    initialProps: pending,
  })
  act(() => result.current.open(receipt))
  expect(result.current.opening).toBe(true)
  expect(navigate).not.toHaveBeenCalled()
  rerender({ ...ready, state: { ...ready.state, chats: [{ ...next, revision: 1 }] } })
  expect(navigate).not.toHaveBeenCalled()
  rerender(ready)
  expect(navigate).toHaveBeenCalledExactlyOnceWith({
    chat: 'copy',
    branch: 'copy-branch',
    project: 'bridge',
    expected: 2,
  })
  expect(result.current.opening).toBe(false)
  rerender(pending)
  act(() => result.current.open(receipt))
  rerender({ ...ready, scope: { ...ctx.scope, chat: 'another' } })
  expect(navigate).toHaveBeenCalledTimes(1)
  expect(result.current.opening).toBe(false)
})
