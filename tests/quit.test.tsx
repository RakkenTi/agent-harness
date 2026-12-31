// @vitest-environment jsdom
import React from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { renderHook, act, waitFor, cleanup, render, screen } from '@testing-library/react'
import { useMaintenance } from '../src/Updates'
import { DraftQueue } from '../src/drafts'
import { emptyDraft, type State } from '../src/model'
import { Dialog, DialogNotice } from '../src/ui'

const ipc = vi.hoisted(() => ({
  listeners: new Map<string, (value: { payload: string }) => Promise<void>>(),
  invoke: vi.fn(async (_name: string, _request?: unknown) => {}),
}))
vi.mock('../src/Layout', () => ({ floating: false }))
vi.mock('@tauri-apps/api/core', () => ({ invoke: ipc.invoke }))
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (name: string, listener: (event: { payload: string }) => Promise<void>) => {
    ipc.listeners.set(name, listener)
    return () => ipc.listeners.delete(name)
  }),
}))
const scope = { chat: 'chat', branch: 'branch', project: 'personal', expected: 0 }
const input = { ...emptyDraft(), stamp: 32, text: 'Last typed words' }
const state = { seq: 7, updates: [] } as unknown as State
afterEach(() => {
  cleanup()
  ipc.listeners.clear()
  ipc.invoke.mockClear()
  document.body.inert = false
  vi.restoreAllMocks()
})

async function mount(write: () => Promise<void>) {
  const report = vi.fn()
  const drafts = new DraftQueue(write, vi.fn(), report)
  const { result } = renderHook(() => useMaintenance(state, drafts, report))
  await waitFor(() => expect(result.current.ready).toBe(true))
  drafts.cache(scope, input)
  const deliver = async (name: string) =>
    act(async () => {
      await ipc.listeners.get(name)!({ payload: 'key' })
    })
  return { drafts, report, deliver, result }
}

it('locates a collapsed edit without copying it and routes Retry through the normal checkpoint', async () => {
  const { deliver, result, report } = await mount(async () => {})
  const form = render(
    <details>
      <summary>Account</summary>
      <input type="password" defaultValue="never-copy-01" />
    </details>,
  )
  const input = form.container.querySelector('input')!
  input.dispatchEvent(new Event('input', { bubbles: true }))
  await deliver('prepare-quit')
  const reminder = render(<>{result.current.quitNotice}</>)
  expect(reminder.container.textContent).not.toContain('never-copy-01')
  expect(JSON.stringify(report.mock.calls)).not.toContain('never-copy-01')
  await act(async () => screen.getByText('Show edit').click())
  expect(document.activeElement).toBe(input)
  expect(form.container.querySelector('details')!.open).toBe(true)
  form.unmount()
  await act(async () => screen.getByText('Show edit').click())
  expect(screen.getByRole('status').textContent).toContain('closed')
  await act(async () => screen.getByText('Retry Quit').click())
  expect(ipc.invoke).toHaveBeenCalledWith('quit')
  expect(ipc.invoke).not.toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: true })
  await deliver('prepare-quit')
  expect(result.current.quitNotice).toBeUndefined()
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: true })
})

it('keeps detached-panel guidance available until the user dismisses it without quitting', async () => {
  const { result } = await mount(async () => {})
  await act(async () =>
    ipc.listeners.get('quit-blocked')!({ payload: 'Close the detached panel.' }),
  )
  render(<>{result.current.quitNotice}</>)
  expect(screen.getByRole('alert').textContent).toContain('detached panel')
  expect(screen.queryByText('Show edit')).toBeNull()
  await act(async () => screen.getByText('Keep open').click())
  expect(result.current.quitNotice).toBeUndefined()
  expect(ipc.invoke).not.toHaveBeenCalledWith('quit')
})

it('acknowledges Quit only after the latest draft reaches the supervisor', async () => {
  let commit!: () => void
  const write = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        commit = resolve
      }),
  )
  const { deliver, drafts } = await mount(write)
  await deliver('maintenance-offer')
  expect(ipc.invoke).toHaveBeenCalledWith('maintenance_reply', { ticket: 'key', ready: false })
  const pending = deliver('prepare-quit')
  expect(write).toHaveBeenCalledWith(scope, input)
  expect(document.body.inert).toBe(true)
  expect(ipc.invoke).not.toHaveBeenCalledWith('quit_reply', expect.anything())
  commit()
  await pending
  expect(drafts.size).toBe(0)
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: true })
})

it('refuses quit on a failed checkpoint, keeps pending data and restores editing', async () => {
  const { drafts, report, deliver } = await mount(async () => {
    throw Error('Disk is full')
  })
  const panel = document.createElement('dialog')
  panel.open = true
  document.body.append(panel)
  try {
    await deliver('prepare-quit')
    expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: false })
    expect(report).toHaveBeenCalledWith(expect.stringContaining('Disk is full'))
    expect(drafts.size).toBe(1)
    expect(document.body.inert).toBe(false)
    expect(panel.inert).toBe(false)
  } finally {
    panel.remove()
  }
})

it('restores editing on a cancelled timeout and ignores the late draft acknowledgement', async () => {
  let release!: () => void
  const { deliver, report } = await mount(
    () =>
      new Promise<void>((resolve) => {
        release = resolve
      }),
  )
  const pending = deliver('prepare-quit')
  expect(document.body.inert).toBe(true)
  await ipc.listeners.get('quit-cancelled')!({ payload: 'older' })
  expect(document.body.inert).toBe(true)
  await ipc.listeners.get('quit-cancelled')!({ payload: 'key' })
  expect(document.body.inert).toBe(false)
  expect(report).toHaveBeenCalledWith(expect.stringContaining('Quit cancelled'))
  release()
  await pending
  expect(ipc.invoke).not.toHaveBeenCalledWith('quit_reply', expect.anything())
})

it('keeps edited forms open on Quit until the user resolves them', async () => {
  const { deliver, report } = await mount(async () => {})
  const input = document.createElement('textarea')
  document.body.append(input)
  try {
    input.dispatchEvent(new Event('input', { bubbles: true }))
    await deliver('prepare-quit')
    expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: false })
    expect(report).toHaveBeenCalledWith(expect.stringContaining('edited form'))
    expect(document.body.inert).toBe(false)
  } finally {
    input.remove()
  }
  await deliver('prepare-quit')
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: true })
})

it('protects hidden task board edits during Quit and restart without retaining cleared inputs', async () => {
  const { deliver, drafts, report } = await mount(async () => {})
  await drafts.flush()
  const view = render(<div data-board-edit><textarea defaultValue="private-task" /></div>)
  view.container.querySelector('textarea')!.dispatchEvent(new Event('input', { bubbles: true }))
  view.rerender(<button data-pending-board>Unsaved board changes</button>)
  await deliver('prepare-quit')
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: false })
  await deliver('maintenance-offer')
  expect(ipc.invoke).toHaveBeenCalledWith('maintenance_reply', { ticket: 'key', ready: false })
  expect(report).toHaveBeenCalledWith(expect.stringContaining('Unsaved board changes'))
  expect(JSON.stringify(report.mock.calls)).not.toContain('private-task')
  view.rerender(<div data-board-edit><textarea /></div>)
  view.container.querySelector('textarea')!.dispatchEvent(new Event('input', { bubbles: true }))
  await deliver('prepare-quit')
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: true })
})

it('blocks Quit and restart for filtered feedback or a selected repair until resolved', async () => {
  const { deliver, drafts, report } = await mount(async () => {})
  await drafts.flush()
  const view = render(<textarea data-review-feedback data-pending-review />)
  view.container.querySelector('textarea')!.dispatchEvent(new Event('input', { bubbles: true }))
  await deliver('prepare-quit')
  expect(report).toHaveBeenCalledWith(expect.stringContaining('Unsent feedback'))
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: false })
  view.rerender(<button data-pending-review>Return to unsent feedback</button>)
  await deliver('maintenance-offer')
  expect(ipc.invoke).toHaveBeenCalledWith('maintenance_reply', { ticket: 'key', ready: false })
  view.rerender(<textarea data-review-feedback />)
  await deliver('prepare-quit')
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: true })
})

it('permits explicit Quit with untouched settings and tool fields, but defers an idle restart', async () => {
  const { deliver, drafts } = await mount(async () => {})
  render(
    <>
      <dialog open>
        <input type="number" defaultValue="5" />
        <input type="password" />
        <details className="app-updates" />
      </dialog>
      <section className="composer">
        <div role="dialog" aria-modal="true">
          <textarea aria-label="Tool input" />
        </div>
      </section>
    </>,
  )
  await drafts.flush()
  await deliver('maintenance-offer')
  expect(ipc.invoke).toHaveBeenCalledWith('maintenance_reply', { ticket: 'key', ready: false })
  await deliver('prepare-quit')
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: true })
})

it.each(['password', 'url', 'number', 'email'])(
  'holds Quit and idle restart for an edited %s field without exposing its value',
  async (type) => {
    const { deliver, drafts, report } = await mount(async () => {})
    await drafts.flush()
    const view = render(<input type={type} defaultValue="81519" />)
    const field = view.container.querySelector('input')!
    field.dispatchEvent(new Event('input', { bubbles: true }))
    await deliver('maintenance-offer')
    await deliver('prepare-quit')
    expect(ipc.invoke).toHaveBeenCalledWith('maintenance_reply', { ticket: 'key', ready: false })
    expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: false })
    expect(report).toHaveBeenCalledWith(expect.stringContaining('Restart deferred'))
    expect(JSON.stringify([report.mock.calls, ipc.invoke.mock.calls])).not.toContain('81519')
    expect(document.body.inert).toBe(false)
    view.unmount()
    await deliver('maintenance-offer')
    expect(ipc.invoke).toHaveBeenCalledWith('maintenance_reply', { ticket: 'key', ready: true })
    await deliver('maintenance-end')
    expect(document.body.inert).toBe(false)
  },
)

it('protects nested tool input but lets queued main and side drafts flush', async () => {
  const { deliver, drafts } = await mount(async () => {})
  const view = render(
    <>
      <section className="composer">
        <textarea aria-label="Message" />
        <div>
          <textarea aria-label="Tool input" />
        </div>
      </section>
      <section className="side-questions">
        <textarea aria-label="Side question" />
      </section>
    </>,
  )
  for (const field of view.container.querySelectorAll('textarea'))
    field.dispatchEvent(new Event('input', { bubbles: true }))
  await deliver('prepare-quit')
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: false })
  await drafts.flush()
  await deliver('maintenance-offer')
  expect(ipc.invoke).toHaveBeenCalledWith('maintenance_reply', { ticket: 'key', ready: false })
  screen.getByLabelText('Tool input').remove()
  await deliver('prepare-quit')
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: true })
})

it('does not treat a second dialog as part of the update settings window', async () => {
  const { deliver, drafts } = await mount(async () => {})
  await drafts.flush()
  render(
    <>
      <dialog open>
        <details className="app-updates" />
      </dialog>
      <dialog open>Separate approval</dialog>
    </>,
  )
  await deliver('maintenance-offer')
  expect(ipc.invoke).toHaveBeenCalledWith('maintenance_reply', { ticket: 'key', ready: false })
  expect(document.querySelectorAll('dialog[open]')).toHaveLength(2)
  expect(document.body.inert).toBe(false)
})

it.each(['busy', 'dialog', 'edit'])(
  'rechecks new activity during a Quit save and restores previously active dialogs (%s)',
  async (cause) => {
    let release!: () => void
    const { deliver, report } = await mount(
      () =>
        new Promise<void>((done) => {
          release = done
        }),
    )
    render(
      <>
        <dialog open>First</dialog>
        <dialog open>Existing lock</dialog>
      </>,
    )
    const [first, locked] = document.querySelectorAll('dialog')
    locked.inert = true
    const pending = deliver('prepare-quit')
    expect(first.inert).toBe(true)
    expect(locked.inert).toBe(true)
    // The draft write holds the current React act() open. Insert the actual
    // DOM change before resolving it instead of scheduling a later render.
    const added = document.createElement(cause === 'dialog' ? 'dialog' : 'textarea')
    first.parentElement!.append(added)
    if (cause === 'busy') added.setAttribute('aria-busy', 'true')
    if (cause === 'dialog') added.setAttribute('open', '')
    if (cause === 'edit') added.dispatchEvent(new Event('input', { bubbles: true }))
    release()
    await pending
    expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: false })
    expect(ipc.invoke).not.toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: true })
    expect(report).toHaveBeenCalledWith(expect.stringContaining('Quit deferred'))
    expect(first.inert).toBe(false)
    expect(locked.inert).toBe(true)
    expect(document.body.inert).toBe(false)
  },
)

it('holds during composition and releases if the composing control closes', async () => {
  const { deliver, drafts } = await mount(async () => {})
  await drafts.flush()
  const view = render(<textarea />)
  view.container
    .querySelector('textarea')!
    .dispatchEvent(new Event('compositionstart', { bubbles: true }))
  await deliver('maintenance-offer')
  expect(ipc.invoke).toHaveBeenCalledWith('maintenance_reply', { ticket: 'key', ready: false })
  view.unmount()
  await deliver('prepare-quit')
  expect(ipc.invoke).toHaveBeenCalledWith('quit_reply', { ticket: 'key', ready: true })
})

it('reports a failed checkpoint inside the active modal', () => {
  // jsdom lacks the native dialog methods. Only visibility is simulated here.
  Object.defineProperties(HTMLDialogElement.prototype, {
    showModal: {
      configurable: true,
      value: function (this: HTMLDialogElement) {
        this.open = true
      },
    },
    close: {
      configurable: true,
      value: function (this: HTMLDialogElement) {
        this.open = false
      },
    },
  })
  render(
    <DialogNotice.Provider value={<div role="alert">Draft unsaved</div>}>
      <Dialog title="Settings" onClose={vi.fn()}>
        Settings content
      </Dialog>
    </DialogNotice.Provider>,
  )
  expect(screen.getByRole('dialog').contains(screen.getByRole('alert'))).toBe(true)
})
