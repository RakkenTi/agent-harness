// @vitest-environment jsdom
import React from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { render, screen, fireEvent, cleanup, waitFor } from '@testing-library/react'
import { Verification } from '../src/Verification'
import type { Run } from '../src/model'
import type { Context } from '../src/App'
afterEach(cleanup)
function show(status = 'completed', technical = 'verified') {
  const act = vi.fn().mockResolvedValue({ revision: 11 }),
    navigate = vi.fn()
  const chat = { id: 'chat', project: 'p', branch: 'topic', revision: 10 }
  const run = {
    id: 'r',
    chat: 'chat',
    branch: 'topic',
    project: 'p',
    commit: 'a'.repeat(40),
    objective: 'Fix start time',
    technical,
    status,
    revision: 7,
    at: 100,
    user: status === 'completed' ? 'accepted' : 'required',
    writing: 'pending',
    publication: 'none',
  } as Run
  const ctx = {
    act,
    navigate,
    state: {
      chats: [chat],
      tasks: [{ run: 'r', role: 'implementer', paths: ['time.gd', 'sky.gd'] }],
      approvals: [],
      evidence: [],
      reviews: [],
      effects: [],
    },
  } as unknown as Context
  render(<Verification ctx={ctx} runs={[run]} />)
  fireEvent.click(screen.getByText('Fix start time'))
  expect(screen.queryByText('Run Godot scene')).toBeNull()
  expect(screen.getByText('How verification works')).toBeTruthy()
  return { act, navigate }
}
it('queues scoped regression repair without accepting a release', async () => {
  const { act, navigate } = show()
  fireEvent.click(screen.getByText(/Repair a regression in/))
  const button = screen.getByRole('button', {
    name: 'Repair, then revert if needed',
  }) as HTMLButtonElement
  expect(button.disabled).toBe(true)
  fireEvent.change(screen.getByLabelText('Regression report'), {
    target: { value: 'Noon fires twice.' },
  })
  fireEvent.click(screen.getByText(/Affected files/))
  fireEvent.click(screen.getByLabelText('time.gd'))
  fireEvent.click(button)
  await waitFor(() => expect(navigate).toHaveBeenCalled())
  expect(act).toHaveBeenCalledTimes(1)
  expect(act.mock.calls[0]).toEqual([
    {
      kind: 'feedback',
      run: 'r',
      revision: 7,
      verdict: 'regression',
      text: 'Noon fires twice.',
      paths: ['time.gd'],
    },
    { chat: 'chat', branch: 'topic', project: 'p', expected: 10 },
  ])
})
it('keeps a normal request for polish separate from regression recovery', async () => {
  const { act } = show('ready_to_test')
  fireEvent.change(screen.getByLabelText('Result feedback'), {
    target: { value: 'Consider a warmer color.' },
  })
  fireEvent.click(screen.getByRole('button', { name: 'Request changes' }))
  await waitFor(() => expect(act).toHaveBeenCalledTimes(1))
  expect(act.mock.calls[0][0].verdict).toBe('changes')
})
it('withholds regression controls on superseded work', () => {
  show('reopened', 'superseded')
  expect(screen.queryByText(/Repair a regression in/)).toBeNull()
})
