// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { PortableNotices } from '../src/PortableNotices'
import { PortableQuota } from '../src/PortableQuota'
import type { EditReview } from '../src/PortableEdits'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
HTMLDialogElement.prototype.showModal ??= function () {
  this.open = true
}
HTMLDialogElement.prototype.close ??= function () {
  this.open = false
}
afterEach(() => {
  cleanup()
  invoke.mockReset()
})
const scope = { project: 'private-project', chat: 'private-chat' }
const quota = {
  kind: 'subscription' as const,
  lane: 'private-lane',
  automatic: false,
  since: 1,
  resetAt: null,
}
const common = {
  path: 'private-file',
  before: null,
  baseline: 'private-base',
  contains: '',
  instruction: 'private-request',
}
const saved = {
  digest: 'private-digest',
  assignments: [
    { ...common, retained: true, content: 'private-code' },
    { ...common, retained: false, content: null, quota },
  ],
}
const held = { ...scope, recovery: saved }
const edits = {
  chat: scope.chat,
  digest: 'private-next',
  status: 'ready',
  changes: [
    { worker: true, path: 'private-file' },
    { worker: false, path: 'private-file' },
  ],
} as EditReview
const ready = { ...scope, edits }
const inspect = vi.fn()
const component = (view: React.ComponentProps<typeof PortableNotices>['view'], locked = false) => (
  <PortableNotices view={view} locked={locked} inspect={inspect} />
)
const open = () => fireEvent.click(screen.getByRole('button', { name: 'Work notifications' }))
const toggle = () => fireEvent.click(screen.getByLabelText('Desktop alerts for this session'))
async function enable() {
  inspect.mockClear()
  open()
  toggle()
  await waitFor(() => expect((screen.getByRole('checkbox') as HTMLInputElement).checked).toBe(true))
  fireEvent.click(screen.getByRole('button', { name: 'Close' }))
}

it('does not replay saved work and emits only counts as holds and verified proposals arrive', async () => {
  invoke.mockResolvedValue(false)
  const view = render(component(scope))
  view.rerender(component(held))
  expect(invoke).not.toHaveBeenCalled()
  await enable()
  view.rerender(component({ ...held }))
  expect(invoke).toHaveBeenCalledTimes(1)
  view.rerender(component(ready))
  expect(invoke).toHaveBeenLastCalledWith('portable_notice', {
    request: {
      op: 'show',
      held: 0,
      proposals: 1,
      review: 2,
      verified: 0,
    },
  })
  view.rerender(component(held))
  expect(invoke).toHaveBeenLastCalledWith('portable_notice', {
    request: {
      op: 'show',
      held: 1,
      proposals: 1,
      review: 0,
      verified: 0,
    },
  })
  view.rerender(component({ ...held, chat: 'different' }))
  expect(invoke).toHaveBeenCalledTimes(3)
  expect(JSON.stringify(invoke.mock.calls)).not.toContain('private')
  expect(inspect).not.toHaveBeenCalled()
})

it('notification action inspects the current changes only and cannot dispatch a worker', async () => {
  let answer: (v: boolean) => void = () => {}
  invoke
    .mockResolvedValueOnce(false)
    .mockImplementationOnce(() => new Promise((resolve) => (answer = resolve)))
    .mockResolvedValue(true)
  const view = render(component(scope))
  await enable()
  view.rerender(component(ready))
  view.rerender(component({ ...scope, chat: 'other' }))
  await act(async () => answer(true))
  expect(inspect).not.toHaveBeenCalled()
  view.rerender(component(scope))
  view.rerender(component(held))
  await waitFor(() => expect(inspect).toHaveBeenCalledTimes(1))
  view.rerender(component(ready, true))
  await act(async () => {})
  expect(inspect).toHaveBeenCalledTimes(1)
  expect(invoke.mock.calls.every(([op]) => op === 'portable_notice')).toBe(true)
})

it('verified allowance notices require a matching check, suppress unchanged reports and respect opt-out', async () => {
  const report = {
    digest: saved.digest,
    checkedAt: 100,
    workers: [{ ...quota, slot: 1, policyChanged: false, verified: true }],
  }
  invoke.mockImplementation(async (op) =>
    op === 'portable_quota' ? structuredClone(report) : false,
  )
  render(
    <>
      {component(held)}
      <PortableQuota {...scope} saved={saved} busy={false} perform={async (_, task) => task()} />
    </>,
  )
  await enable()
  const check = () =>
    act(async () => {
      fireEvent.click(screen.getByText('Check coverage now'))
    })
  report.workers[0].policyChanged = true
  await check()
  report.workers[0].policyChanged = false
  report.workers[0].verified = false
  await check()
  const alerts = () =>
    invoke.mock.calls.filter(
      ([cmd, { request }]) => cmd === 'portable_notice' && request.op === 'show',
    )
  expect(alerts()).toHaveLength(0)
  report.workers[0].verified = true
  await check()
  await check()
  expect(alerts()).toEqual([
    ['portable_notice', { request: { op: 'show', held: 0, proposals: 0, review: 0, verified: 1 } }],
  ])
  open()
  toggle()
  await waitFor(() =>
    expect(invoke).toHaveBeenLastCalledWith('portable_notice', { request: { op: 'disable' } }),
  )
  report.workers[0].verified = false
  await check()
  report.workers[0].verified = true
  await check()
  expect(alerts()).toHaveLength(1)
})

it('reports missing support and leaves the in-app entry actionable without a system notification', async () => {
  inspect.mockClear()
  invoke.mockRejectedValue(Error('private message'))
  render(component(ready))
  open()
  toggle()
  const error = await screen.findByRole('alert')
  expect(error.textContent).toContain('Desktop alerts unavailable')
  expect(error.textContent).not.toContain('private')
  expect((screen.getByRole('checkbox') as HTMLInputElement).checked).toBe(false)
  fireEvent.click(screen.getByText('Inspect changes'))
  expect(inspect).toHaveBeenCalledTimes(1)
  expect(invoke).toHaveBeenCalledTimes(1)
})
