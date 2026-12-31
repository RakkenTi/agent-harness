// @vitest-environment jsdom
import React, { Suspense, lazy } from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { render, screen, fireEvent, cleanup, act, waitFor } from '@testing-library/react'
import { ScheduledUpdate, Updates } from '../src/Updates'
import type { Context } from '../src/App'
const invoke = vi.hoisted(() => vi.fn(async () => {}))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('../src/Layout', () => ({ floating: false }))
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})
const ctx = {
  act: vi.fn(),
  state: {
    settings: [{ id: 'global', updates: 'notify' }],
    version: '1.0.0',
    updates: [{ pending: { version: '1.1.0', notes: 'Reviewed notes' } }],
  },
} as unknown as Context

it('waits for Settings to mount before acknowledging a release notification', async () => {
  const opened = vi.fn()
  type Module = { default: () => React.ReactNode }
  let publish!: (module: Module) => void
  const gate = new Promise<Module>((resolve) => {
    publish = resolve
  })
  const Delayed = lazy(() => gate)
  const ready = () => (
    <Suspense fallback={<p>Still loading</p>}>
      <Updates ctx={ctx} onNotesOpened={opened} />
      <Delayed />
    </Suspense>
  )
  const view = render(ready())
  expect(screen.getByText('Still loading')).toBeTruthy()
  expect(opened).not.toHaveBeenCalled()
  await act(async () => publish({ default: () => null }))
  await waitFor(() => expect(opened).toHaveBeenCalledTimes(1))
  const section = screen.getByText('Reviewed notes').closest('details')!
  expect(section.open).toBe(true)
  expect(document.activeElement).toBe(section.querySelector('summary'))
  expect(ctx.act).not.toHaveBeenCalled()
  fireEvent.click(section.querySelector('summary')!)
  view.rerender(ready())
  expect(section.open).toBe(false)
  expect(opened).toHaveBeenCalledTimes(1)
})
it('keeps the section closed on an ordinary Settings visit', () => {
  render(<Updates ctx={ctx} />)
  expect(screen.getByText('Reviewed notes').closest('details')!.open).toBe(false)
})

it('starts on Stable, requires channel opt-in and pins an after-run request to the exact revision and release', async () => {
  const run = {
    id: 'r',
    project: 'p',
    chat: 'c',
    branch: 'b',
    status: 'working',
    revision: 7,
    permission: 1,
    objective: 'Draw',
  }
  const row = {
    pending: { version: '2.0.0', notes: 'notes', artifact: { sha256: 'hash' } },
  }
  const data = {
    ...ctx,
    scope: run,
    project: { id: 'p', permission: 1 },
    state: { ...ctx.state, runs: [run], updates: [row] },
  } as unknown as Context
  const view = render(<Updates ctx={data} />)
  const channel = screen.getByLabelText('Release channel') as HTMLSelectElement
  expect(channel.value).toBe('stable')
  fireEvent.change(channel, { target: { value: 'experimental' } })
  await waitFor(() => expect(channel.disabled).toBe(false))
  expect(invoke).toHaveBeenCalledWith('update_app', {
    action: expect.objectContaining({ op: 'channel', channel: 'experimental' }),
  })
  const after = { run: 'r', project: 'p', chat: 'c', branch: 'b', revision: 7, permission: 1 }
  fireEvent.click(screen.getByText('Install after this run succeeds'))
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('update_app', {
      action: expect.objectContaining({
        op: 'install',
        channel: 'stable',
        digest: 'hash',
        version: '2.0.0',
        after,
      }),
    }),
  )
  const next = {
    ...data,
    state: {
      ...data.state,
      updates: [{ ...row, id: 'app', after, approved: '2.0.0' }],
    },
  }
  view.rerender(<Updates ctx={next} />)
  expect(screen.getByText(/Waiting for successful completion/).textContent).toContain('Draw')
  view.rerender(<Updates ctx={{ ...next, project: { ...next.project, permission: 2 } }} />)
  expect(screen.getByText(/Waiting for successful completion/).textContent).not.toContain('Draw')
  expect(screen.queryByText('Install after this run succeeds')).toBeNull()
  view.rerender(
    <Updates
      ctx={
        {
          ...next,
          state: { ...next.state, runs: [{ ...run, branch: 'other' }] },
        } as unknown as Context
      }
    />,
  )
  expect(screen.getByText(/Waiting for successful completion/).textContent).not.toContain('Draw')
  expect(channel.disabled).toBe(true)
  fireEvent.click(screen.getByText('Cancel installation'))
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('update_app', {
      action: expect.objectContaining({ op: 'cancel' }),
    }),
  )
})

it('explains series changes and requires a separate choice even on automatic', async () => {
  const pending = {
    version: '1.0.0',
    notes: 'New series',
    transition: { series: 1 },
    artifact: { sha256: 'new' },
  }
  const data = {
    ...ctx,
    state: {
      ...ctx.state,
      version: '1.0.8',
      settings: [{ id: 'global', updates: 'auto' }],
      updates: [{ pending, quarantined: ['1.0.0'] }],
    },
  } as unknown as Context
  render(<Updates ctx={data} />)
  expect(screen.getByText(/switches to release series 1/)).toBeTruthy()
  expect(screen.queryByText('Cancel installation')).toBeNull()
  fireEvent.click(screen.getByText('Switch series when idle'))
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('update_app', {
      action: expect.objectContaining({
        op: 'install',
        version: '1.0.0',
        switchSeries: 1,
        digest: 'new',
        after: null,
      }),
    }),
  )
})

it('links a scheduled update across conversations without showing project text or inventing a schedule', () => {
  const open = vi.fn()
  const { rerender } = render(<ScheduledUpdate state={ctx.state} open={open} />)
  expect(screen.queryByRole('button')).toBeNull()
  const state = {
    ...ctx.state,
    updates: [
      {
        ...ctx.state.updates[0],
        id: 'app',
        approved: '1.1.0',
        after: { project: 'secret-project', chat: 'c', branch: 'b', run: 'r', revision: 3 },
        waiting: 'Waiting for active work.',
      },
    ],
  }
  rerender(<ScheduledUpdate state={state} open={open} />)
  const button = screen.getByRole('button', {
    name: /Update 1.1.0 after a successful run.*Review or cancel/,
  })
  expect(button.outerHTML).not.toContain('secret-project')
  fireEvent.click(button)
  expect(open).toHaveBeenCalledTimes(1)
  rerender(<ScheduledUpdate state={ctx.state} open={open} />)
  expect(screen.queryByRole('button')).toBeNull()
})

it('offers the verified local rollback even with an unavailable update source', () => {
  const row = { previous: { version: '1.0.8', ticket: 'receipt' }, sourceError: 'No feed' }
  render(
    <Updates ctx={{ ...ctx, state: { ...ctx.state, updates: [row] } } as unknown as Context} />,
  )
  fireEvent.click(screen.getByText(/Roll back to 1.0.8/))
  expect(screen.getByText('Confirm rollback')).toBeTruthy()
})

it('pins rollback consent to a single receipt and protects it against unrelated update controls', async () => {
  const view = (ticket: string, scheduled = false) => {
    const row = {
      ...ctx.state.updates![0],
      previous: { version: '1.0.8', ticket },
      rollback: scheduled ? ticket : undefined,
    }
    return <Updates ctx={{ ...ctx, state: { ...ctx.state, updates: [row] } }} />
  }
  const { rerender, container } = render(view('first-receipt'))
  fireEvent.click(screen.getByText(/Roll back to 1.0.8/))
  expect(screen.getByText('Confirm rollback')).toBeTruthy()
  rerender(view('next-receipt'))
  expect(screen.queryByText('Confirm rollback')).toBeNull()
  fireEvent.click(screen.getByText(/Roll back to 1.0.8/))
  fireEvent.click(screen.getByText('Confirm rollback'))
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('update_app', {
      action: expect.objectContaining({
        op: 'rollback',
        version: '1.0.8',
        rollbackTicket: 'next-receipt',
      }),
    }),
  )
  rerender(view('next-receipt', true))
  expect(screen.getByText('Returning to 1.0.8')).toBeTruthy()
  expect((screen.getByText('Check now') as HTMLButtonElement).disabled).toBe(true)
  expect(screen.queryByText('Defer 24 hours')).toBeNull()
  expect(screen.queryByText('Install when idle')).toBeNull()
  expect(screen.getByText('Cancel rollback')).toBeTruthy()
  expect(container.innerHTML).not.toContain('next-receipt')
})

it('pins rollback consent to a single receipt and protects it against unrelated update controls', async () => {
  const view = (ticket: string, scheduled = false) => {
    const row = {
      ...ctx.state.updates![0],
      previous: { version: '1.0.8', ticket },
      rollback: scheduled ? ticket : undefined,
    }
    return <Updates ctx={{ ...ctx, state: { ...ctx.state, updates: [row] } }} />
  }
  const { rerender, container } = render(view('first-receipt'))
  fireEvent.click(screen.getByText(/Roll back to 1.0.8/))
  expect(screen.getByText('Confirm rollback')).toBeTruthy()
  rerender(view('next-receipt'))
  expect(screen.queryByText('Confirm rollback')).toBeNull()
  fireEvent.click(screen.getByText(/Roll back to 1.0.8/))
  fireEvent.click(screen.getByText('Confirm rollback'))
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('update_app', {
      action: expect.objectContaining({
        op: 'rollback',
        version: '1.0.8',
        rollbackTicket: 'next-receipt',
      }),
    }),
  )
  rerender(view('next-receipt', true))
  expect(screen.getByText('Returning to 1.0.8')).toBeTruthy()
  expect((screen.getByText('Check now') as HTMLButtonElement).disabled).toBe(true)
  expect(screen.queryByText('Defer 24 hours')).toBeNull()
  expect(screen.queryByText('Install when idle')).toBeNull()
  expect(screen.getByText('Cancel rollback')).toBeTruthy()
  expect(container.innerHTML).not.toContain('next-receipt')
})
