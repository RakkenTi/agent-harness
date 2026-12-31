// @vitest-environment jsdom
import { act, cleanup, render, screen, fireEvent } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { PortableProgress } from '../src/PortableProgress'
import { Portable } from '../src/Portable'
const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.useRealTimers()
  invoke.mockReset()
})

it('shows scoped status, suspends hidden refreshes and drops stale results on exit', async () => {
  vi.useFakeTimers()
  let hidden = false
  vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden)
  invoke
    .mockResolvedValueOnce([
      { path: 'first.txt', phase: 'working', selected: 'Example model' },
      { path: 'second.txt', phase: 'held', hold: 'Routing paused' },
    ])
    .mockResolvedValueOnce([
      { path: 'first.txt', phase: 'saved', selected: 'Example model' },
      { path: 'second.txt', phase: 'held', hold: 'Routing paused' },
    ])
  const { unmount } = render(<PortableProgress project="work" chat="test" />)
  await act(() => vi.advanceTimersByTimeAsync(500))
  expect(invoke).toHaveBeenCalledWith('portable_progress', { project: 'work', chat: 'test' })
  expect(screen.getByText('Working')).toBeTruthy()
  expect(screen.getByText('Routing paused')).toBeTruthy()
  expect(screen.getByText(/Runtime identity unconfirmed/)).toBeTruthy()
  hidden = true
  fireEvent(document, new Event('visibilitychange'))
  await act(() => vi.advanceTimersByTimeAsync(20000))
  expect(invoke).toHaveBeenCalledTimes(1)
  hidden = false
  await act(async () => {
    fireEvent(document, new Event('visibilitychange'))
  })
  expect(screen.getByText('Saved for review')).toBeTruthy()
  expect(screen.getByText(/1 of 2 verified/)).toBeTruthy()
  unmount()
  await act(() => vi.advanceTimersByTimeAsync(20000))
  expect(invoke).toHaveBeenCalledTimes(2)
})
it('reattaches to a live batch on reload without offering partial restore or dispatch', async () => {
  invoke.mockImplementation(async (cmd) => {
    if (cmd === 'portable_snapshot')
      return {
        project: 'p',
        chat: 'c',
        projects: [{ id: 'p', folder: '/sample' }],
        chats: [{ id: 'c', project: 'p', title: 'Work' }],
        running: 'c',
        staging: true,
        messages: [],
        recovery: { digest: 'pending', assignments: [] },
      }
    if (cmd === 'portable_progress')
      return [{ path: 'one', phase: 'checking', selected: 'Example' }]
    throw Error(cmd)
  })
  render(<Portable />)
  await screen.findByText('Checking', {}, { timeout: 3000 })
  expect(screen.queryByText('Restore assignments')).toBeNull()
  expect(screen.getByText('Stop')).toBeTruthy()
  expect(
    invoke.mock.calls.every(([cmd]) => ['portable_snapshot', 'portable_progress'].includes(cmd)),
  ).toBe(true)
})
