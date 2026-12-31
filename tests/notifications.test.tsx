// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { Context } from '../src/App'
import { Notifications } from '../src/Notifications'
import { Operating, type Load } from '../src/Operating'
import { noticeSummary } from '../src/notice'

HTMLDialogElement.prototype.showModal ??= function () {
  this.open = true
}
HTMLDialogElement.prototype.close ??= function () {
  this.open = false
}
afterEach(cleanup)

function fixture() {
  const scope = { project: 'target', chat: 'chat', branch: 'main' }
  const row = {
    ...scope,
    batch: 'batch',
    status: 'grouped',
    run: 'r',
    revision: 1,
    groupedAt: 1000,
  }
  const worker = { ...scope, run: 'r', attempts: 2, revision: 3, reason: 'private error' }
  const interrupted = { ...worker, id: 'i', status: 'interrupted', number: 2 }
  const hold = {
    ...worker,
    id: 'h',
    status: 'queued',
    number: 1,
    usageWait: { kind: 'credits', since: 42 },
  }
  return {
    follow: vi.fn(),
    act: vi.fn(),
    panel: vi.fn(),
    project: { id: 'elsewhere' },
    state: {
      notifications: [
        { ...row, id: 'hold', kind: 'limit', task: 'h', taskRevision: 3, attempts: 2, since: 42 },
        {
          ...row,
          id: 'interrupted',
          kind: 'decision',
          task: 'i',
          taskRevision: 3,
          attempts: 2,
          since: null,
        },
        { ...row, id: 'review', batch: 'other', kind: 'ready', run: 'ready' },
      ],
      projects: [{ id: 'target', permission: 1, name: 'Fixture' }],
      chats: [{ ...scope, id: 'chat', title: 'private title' }],
      tasks: [hold, interrupted],
      settings: [{ id: 'global' }],
      runs: [
        {
          ...scope,
          id: 'r',
          turn: 2,
          revision: 1,
          permission: 1,
          status: 'working',
          objective: 'private objective',
        },
        { ...scope, id: 'ready', turn: 1, revision: 1, permission: 1, status: 'ready_to_test' },
      ],
    },
  } as unknown as Context
}

it('renders only count-based tray previews including malicious or unrecognized input', () => {
  expect(noticeSummary({ ready: 1, limit: 2 })).toBe('1 ready to test · 2 usage holds')
  expect(noticeSummary({ ready: 1, limit: 1, decision: 2 })).toBe('4 work updates')
  expect(noticeSummary({ appUpdate: 1 })).toBe('Verified update available')
  expect(noticeSummary({ decision: 1, blocked: 'private', problem: 'private' } as never)).toBe(
    '1 needs a decision',
  )
})

it('opens route review for a current plan without authorizing it and hides resolved reviews', () => {
  const ctx = fixture()
  const run = ctx.state.runs[0]
  Object.assign(run, { editing: true, options: { reviewRoutes: true } })
  const task = ctx.state.tasks[0]
  Object.assign(task, { routeReview: true, status: 'paused', attempts: 0, usageWait: null })
  ctx.state.notifications = [{ ...ctx.state.notifications[0], kind: 'routes', task: null }]
  expect(noticeSummary({ routes: 1 })).toBe('1 plan awaiting route review')
  const view = render(<Notifications ctx={ctx} batch="batch" />)
  fireEvent.click(screen.getByText('Review routes'))
  expect(ctx.follow).toHaveBeenCalledWith('r', 'activity', undefined)
  expect(ctx.act).not.toHaveBeenCalled()
  task.routeReview = false
  view.rerender(<Notifications ctx={ctx} batch="batch" />)
  expect(screen.queryByText('Review routes')).toBeNull()
})

it('inspects the exact batch and worker across projects without accepting anything', () => {
  const ctx = fixture()
  render(<Notifications ctx={ctx} batch="batch" />)
  expect(document.body.textContent).not.toContain('private')
  expect(screen.queryByText('Review checks')).toBeNull()
  fireEvent.click(screen.getByText('Inspect recovery'))
  expect(ctx.follow).toHaveBeenCalledWith('r', 'diagnostics', { task: 'i' })
  fireEvent.click(screen.getByText('Check hold'))
  expect(ctx.follow).toHaveBeenCalledWith('r', 'activity', { task: 'h' })
  fireEvent.click(screen.getByText('View usage'))
  expect(ctx.follow).toHaveBeenCalledWith('r', 'usage')
  fireEvent.click(screen.getByText('All current notifications'))
  fireEvent.click(screen.getByText('Review checks'))
  expect(ctx.follow).toHaveBeenCalledWith('ready', 'check', undefined)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('drops a changed branch and a revoked source instead of reopening their targets', () => {
  const ctx = fixture()
  ctx.state.notifications[0].branch = 'other'
  const view = render(<Notifications ctx={ctx} batch="batch" />)
  expect(screen.queryByText('Check hold')).toBeNull()
  expect(screen.getByText('Inspect recovery')).toBeTruthy()
  Object.assign(ctx.state.runs[0], {
    sessionReads: [{ from: 'target', project: 'unlinked', chat: 'closed', permission: 2 }],
  })
  view.rerender(<Notifications ctx={ctx} batch="batch" />)
  expect(screen.queryByText('Inspect recovery')).toBeNull()
  expect(ctx.follow).not.toHaveBeenCalled()
})

it('drops stale and resolved alerts and rechecks permissions on every update', () => {
  const ctx = fixture()
  const view = render(<Notifications ctx={ctx} batch="" />)
  ctx.state.tasks[0].status = 'working'
  ctx.state.tasks[1].revision++
  ctx.state.runs[1].status = 'completed'
  view.rerender(<Notifications ctx={ctx} batch="" />)
  expect(screen.getByRole('status').textContent).toContain('No current items')
  for (const revoke of [
    (c: Context) => {
      c.state.projects[0].permission++
    },
    (c: Context) => {
      c.state.tasks[0].denied = ['read']
    },
    (c: Context) => {
      c.state.chats[0].archived = true
    },
    (c: Context) => {
      c.state.settings[0].denied = ['read']
    },
    (c: Context) => {
      c.state.notifications[0].since = 43
      c.state.notifications[1].chat = 'unrelated'
    },
  ]) {
    const next = fixture()
    revoke(next)
    view.rerender(<Notifications ctx={next} batch="batch" />)
    expect(screen.getByRole('status').textContent).toContain('No current items')
  }
})

it('opts into worker alerts on explicit save while retaining existing quiet hours and categories', () => {
  const change = vi.fn()
  const initial = {
    profile: 'balanced',
    alternate: 'maximum',
    customWorkers: 2,
    cpu: 80,
    gpu: 80,
    memoryMib: 1000,
    foreground: [],
    awake: [],
    alerts: ['blocked'],
    quiet: true,
    start: 1270,
    end: 410,
    suppressFullscreen: true,
  }
  render(
    <Operating
      initial={initial}
      change={change}
      data={{ sample: {} } as Load}
      notify={null}
      power={null}
    />,
  )
  fireEvent.click(screen.getByLabelText('Interrupted workers needing a decision'))
  fireEvent.click(screen.getByLabelText('Subscription and credit holds'))
  fireEvent.click(screen.getByLabelText('Plans awaiting worker route review'))
  expect(change).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Save device preferences'))
  expect(change).toHaveBeenCalledWith('environment', {
    ...initial,
    alerts: ['blocked', 'decision', 'limit', 'routes'],
  })
})
