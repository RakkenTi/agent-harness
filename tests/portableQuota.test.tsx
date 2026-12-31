// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'
import { PortableQuota } from '../src/PortableQuota'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.useRealTimers()
  invoke.mockReset()
})
const scope = { project: 'example', chat: 'thread' }
const quota = {
  lane: 'native',
  kind: 'subscription' as const,
  automatic: true,
  since: 200,
  resetAt: 300,
}
const ready = { ...quota, slot: 1, verified: true, policyChanged: false }
const checkpoint = {
  digest: 'saved',
  parallel: 2,
  assignments: [
    {
      path: 'first.txt',
      before: null,
      baseline: 'a',
      content: 'retained file',
      contains: '',
      retained: true,
      instruction: 'Completed',
    },
    {
      path: 'two.txt',
      before: null,
      baseline: 'b',
      content: null,
      contains: '',
      retained: false,
      instruction: 'Draft',
      hold: 'Plan exhausted',
      quota,
    },
  ],
}
const report = { digest: checkpoint.digest, checkedAt: 400, workers: [ready] }
const view = {
  ...scope,
  projects: [{ id: scope.project, folder: '/sample' }],
  chats: [{ ...scope, id: scope.chat, title: 'Work' }],
  messages: [],
  older: false,
  recovery: checkpoint,
}
const props = {
  ...scope,
  busy: false,
  perform: async (_: string, work: () => Promise<void>) => work(),
  saved: checkpoint,
}

it('shows held slots and retained progress, checks only in Changes and waits for new approval', async () => {
  invoke.mockImplementation(async (cmd) => {
    if (cmd === 'portable_snapshot') return view
    if (cmd === 'portable_quota') return report
    if (cmd === 'portable_stage') return false
    if (cmd === 'portable_providers') return {}
    throw Error(cmd)
  })
  render(<Portable />)
  fireEvent.click(await screen.findByRole('button', { name: 'Review changes' }))
  await screen.findByText(/Coverage verified at last check/)
  expect(screen.getByText(/Worker 2 · two.txt/)).toBeTruthy()
  expect(screen.getByText(/Confirmed reset/)).toBeTruthy()
  expect(screen.getByText(/first.txt · Verified proposal/)).toBeTruthy()
  expect(invoke.mock.calls.map(([c]) => c)).toEqual(['portable_snapshot', 'portable_quota'])
  expect(invoke).toHaveBeenLastCalledWith('portable_quota', {
    ...scope,
    digest: 'saved',
    manual: false,
  })
  fireEvent.click(screen.getByText('Restore assignments'))
  expect(invoke.mock.calls.some(([c]) => c === 'portable_stage')).toBe(false)
  expect(screen.getByDisplayValue('retained file')).toBeTruthy()
  expect(screen.getByDisplayValue('Draft')).toBeTruthy()
  fireEvent.click(screen.getByText('Approve 1 worker request…'))
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith(
      'portable_stage',
      expect.objectContaining({
        chat: 'thread',
        recovery: 'saved',
        parallel: 2,
        tasks: [
          expect.objectContaining({ content: 'retained file', instruction: '' }),
          expect.objectContaining({ content: null, instruction: 'Draft' }),
        ],
      }),
    ),
  )
})

it('leaves credit recovery off by default, never invents a reset and rejects a wrong slot', async () => {
  const credit = {
    ...quota,
    kind: 'credits' as const,
    lane: 'deepseek-api',
    automatic: false,
    resetAt: null,
  }
  const saved = {
    ...checkpoint,
    assignments: checkpoint.assignments.map((x, i) => (i === 1 ? { ...x, quota: credit } : x)),
  }
  const result = { ...report, workers: [{ ...ready, ...credit, verified: false }] }
  invoke
    .mockResolvedValueOnce({ ...report, workers: [{ ...ready, ...credit, slot: 0 }] })
    .mockResolvedValueOnce(result)
  render(<PortableQuota {...props} saved={saved} />)
  expect(screen.getByText(/Credit refill · deepseek-api · Automatic checks off/)).toBeTruthy()
  expect(screen.queryByText(/Confirmed reset/)).toBeNull()
  expect(invoke).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Check coverage now'))
  await screen.findByRole('alert')
  expect(screen.queryByText(/Coverage verified at last check/)).toBeNull()
  fireEvent.click(screen.getByText('Check coverage now'))
  await screen.findByText(/Coverage unconfirmed/)
  expect(invoke).toHaveBeenLastCalledWith('portable_quota', {
    ...scope,
    digest: 'saved',
    manual: true,
  })
  expect(invoke).toHaveBeenCalledTimes(2)
})

it('the reset clock requests metadata only, skips hidden polling and stops on policy changes', async () => {
  vi.useFakeTimers()
  vi.setSystemTime(250)
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false)
  invoke
    .mockResolvedValueOnce({ ...report, workers: [{ ...ready, verified: false }] })
    .mockResolvedValueOnce({
      ...report,
      workers: [{ ...ready, verified: false, policyChanged: true }],
    })
  render(<PortableQuota {...props} />)
  expect(invoke).not.toHaveBeenCalled()
  await act(async () => vi.advanceTimersByTimeAsync(1000))
  expect(screen.getByText(/Coverage unconfirmed/)).toBeTruthy()
  hidden.mockReturnValue(true)
  fireEvent(document, new Event('visibilitychange'))
  await act(async () => vi.advanceTimersByTimeAsync(60_000))
  expect(invoke).toHaveBeenCalledTimes(1)
  hidden.mockReturnValue(false)
  await act(async () => {
    fireEvent(document, new Event('visibilitychange'))
  })
  expect(screen.getByText(/Routing settings changed/)).toBeTruthy()
  await act(async () => vi.advanceTimersByTimeAsync(60_000))
  expect(invoke.mock.calls.map(([c]) => c)).toEqual(['portable_quota', 'portable_quota'])
})
