// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { expect, it, vi, afterEach } from 'vitest'
import { TeamMessage } from '../src/TeamMessage'
import type { Run, Task } from '../src/model'
import type { Context } from '../src/App'

afterEach(cleanup)
const task = (id: string, status = 'working', role = 'implementer', revision = 1) =>
  ({ run: 'run', project: 'p', chat: 'c', role, id, status, revision, objective: id }) as Task
const run = {
  project: 'p',
  chat: 'c',
  id: 'run',
  revision: 4,
  status: 'working',
  editing: true,
} as Run
const current = [
  task('First'),
  task('Second', 'paused'),
  task('Third', 'completed'),
  task('Verify', 'working', 'critic'),
]
it('selects eligible workers only, requires a separate send and retains version binding', async () => {
  const act = vi.fn().mockResolvedValue({})
  const ctx = { project: { id: 'p', permission: 5 }, act } as unknown as Context
  const { rerender } = render(<TeamMessage ctx={ctx} run={run} tasks={current} />)
  fireEvent.click(screen.getByText('Message multiple workers'))
  fireEvent.click(screen.getByText('Select all (2)'))
  expect(screen.getAllByRole('checkbox')).toHaveLength(2)
  fireEvent.change(screen.getByLabelText('Shared instruction'), {
    target: { value: 'Preserve titles' },
  })
  expect(act).not.toHaveBeenCalled()
  rerender(
    <TeamMessage
      ctx={ctx}
      run={run}
      tasks={[task('First', 'working', 'implementer', 2), current[1]]}
    />,
  )
  expect(screen.getByRole('alert').textContent).toContain('assignment changed')
  expect((screen.getByText('Send to 1 worker') as HTMLButtonElement).disabled).toBe(true)
  fireEvent.click(screen.getByText('Clear'))
  fireEvent.click(screen.getByText('Select all (2)'))
  fireEvent.click(screen.getByText('Send to 2 workers'))
  await waitFor(() => expect(screen.getByRole('status').textContent).toContain('queued'))
  expect(act).toHaveBeenCalledWith({
    kind: 'broadcast',
    run: 'run',
    revision: 4,
    permission: 5,
    access: 'write',
    members: [
      { id: 'First', revision: 2 },
      { id: 'Second', revision: 1 },
    ],
    text: 'Preserve titles',
  })
})
it('does not offer a broadcast for a scoped Hub or text-only team', () => {
  const ctx = { project: { id: 'p' } } as unknown as Context
  for (const options of [{ textResearch: true }, { hub: { work: 'job', fence: 3 } }]) {
    const { container } = render(
      <TeamMessage ctx={ctx} run={{ ...run, options } as Run} tasks={current} />,
    )
    expect(container.textContent).toBe('')
  }
})
