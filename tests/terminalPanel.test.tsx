// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import TerminalPanel from '../src/Terminal'
import type { Context } from '../src/App'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    parser = { registerOscHandler: vi.fn() }
    loadAddon() {}
    open() {}
    onData() {}
    onResize() {}
    clear() {}
    focus() {}
    dispose() {}
  },
}))
vi.mock('@xterm/addon-fit', () => ({
  FitAddon: class {
    fit() {}
  },
}))
const ipc = vi.mocked(invoke)
afterEach(() => {
  cleanup()
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  ipc.mockReset()
})

function fixture() {
  return {
    scope: { project: 'p' },
    project: { id: 'p', permission: 1, trusted: true, name: 'Project' },
    state: {
      settings: [],
      tasks: [
        {
          id: 'old',
          project: 'p',
          tree: 'dir',
          objective: 'hidden',
          denied: ['terminal'],
        },
      ],
    },
  } as unknown as Context
}

it('does not substitute a project shell for a lost worker folder', async () => {
  localStorage.setItem('agent.v1.terminal.p.directory', '"old"')
  ipc.mockResolvedValue([{ id: 'closed', task: 'old', directory: 'hidden' }])
  render(<TerminalPanel ctx={fixture()} />)
  await screen.findByText(/Saved worktree unavailable/)
  fireEvent.click(screen.getByText('New terminal'))
  fireEvent.click(screen.getByText('External'))
  expect(document.body.textContent).not.toContain('hidden')
  expect(ipc).toHaveBeenCalledTimes(1)
  fireEvent.change(screen.getByLabelText('Working directory'), {
    target: { value: '' },
  })
  fireEvent.click(screen.getByText('External'))
  expect(ipc).toHaveBeenLastCalledWith(
    'open_external',
    expect.objectContaining({ task: '', project: 'p' }),
  )
})

it('does not enumerate tabs under revoked read or terminal access', () => {
  const ctx = fixture()
  ctx.project.denied = ['terminal']
  const ui = render(<TerminalPanel ctx={ctx} />)
  ctx.project.denied = ['read']
  ui.rerender(<TerminalPanel ctx={ctx} />)
  expect(screen.queryByText('New terminal')).toBeNull()
  expect(ipc).not.toHaveBeenCalled()
})

it('interrupts only the selected shell, without closing it or writing on clear', async () => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  const ctx = fixture()
  ipc
    .mockResolvedValueOnce([
      { id: 'a', pid: 1, at: 1, directory: 'a' },
      { id: 'b', pid: 2, at: 2, directory: 'b' },
    ])
    .mockResolvedValue({ text: '', cursor: 0 })
  render(<TerminalPanel ctx={ctx} />)
  fireEvent.click(await screen.findByText('PowerShell 2'))
  fireEvent.click(screen.getByText('Clear view'))
  await act(async () => {
    fireEvent.click(screen.getByText(/Interrupt · Ctrl/))
  })
  const commands = ipc.mock.calls.filter(([, args]) =>
    ['write', 'close'].includes((args as { request: { op: string } }).request.op),
  )
  expect(commands).toEqual([
    ['terminal', { project: 'p', request: { op: 'write', tab: 'b', text: '\x03' } }],
  ])
})

it('drops the display and interrupt control when the next native read fails', async () => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  ipc
    .mockResolvedValueOnce([{ id: 'a', pid: 1, at: 1, directory: 'secret' }])
    .mockRejectedValueOnce('Permission changed')
  render(<TerminalPanel ctx={fixture()} />)
  await screen.findByText(/Terminal disconnected/)
  expect(screen.queryByLabelText('Interactive terminal')).toBeNull()
  expect(screen.queryByText(/Interrupt · Ctrl/)).toBeNull()
  expect(document.body.textContent).not.toContain('secret')
})

it('suspends hidden output and discards the terminal as soon as the grant changes', async () => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
  const ctx = fixture()
  ipc
    .mockResolvedValueOnce([{ id: 'shell', pid: 2, directory: 'dir' }])
    .mockResolvedValue({ text: '', cursor: 0 })
  const ui = render(<TerminalPanel ctx={ctx} />)
  await screen.findByLabelText('Interactive terminal')
  expect(ipc).toHaveBeenCalledTimes(1)
  hidden.mockReturnValue(false)
  await act(async () => {
    fireEvent(document, new Event('visibilitychange'))
  })
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith(
      'terminal',
      expect.objectContaining({
        request: { op: 'read', tab: 'shell', cursor: 0 },
      }),
    ),
  )
  ctx.project.trusted = false
  ui.rerender(<TerminalPanel ctx={ctx} />)
  expect(screen.queryByLabelText('Interactive terminal')).toBeNull()
})
