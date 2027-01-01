// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeAll, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'
import '../src/PluginInstallers'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))

beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function () { this.open = true }
  HTMLDialogElement.prototype.close ??= function () { this.open = false }
})
afterEach(() => {
  cleanup()
  invoke.mockReset()
})

const notebook = {
  project: 'local',
  chat: 'notes',
  projects: [{ id: 'local', folder: '' }],
  chats: [{ id: 'notes', project: 'local', title: 'Notebook' }],
  messages: [],
  older: false,
}

async function enterSettings() {
  render(<Portable />)
  const input = await screen.findByLabelText('Message') as HTMLTextAreaElement
  fireEvent.change(input, { target: { value: 'Draft remains in this chat' } })
  fireEvent.click(screen.getByText('Settings'))
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'manage_companions')).toBe(false)
  fireEvent.click(screen.getByRole('button', { name: 'Plugins' }))
  await screen.findByRole('dialog', { name: 'Plugins' })
  return input
}

it('installs all six from Settings without a project, adapter or implicit launch', async () => {
  let installed = false
  invoke.mockImplementation(async (cmd, args) => {
    if (cmd === 'portable_snapshot') return notebook
    if (cmd === 'manage_companions' && args.action === 'inspect') {
      const state = installed ? 'ready' : 'missing'
      return { workspace: state, tools: state, disabled: false, runtime: true }
    }
    if (cmd === 'restore_companions' && args.inspect === false) {
      installed = true
      return true
    }
    if (cmd === 'desktop_tools' || cmd === 'open_workspace') return
    throw Error(cmd)
  })
  const draft = await enterSettings()
  fireEvent.click(await screen.findByRole('button', { name: 'Install creative tools' }))
  await screen.findByText('Creative tools installed')
  expect(invoke.mock.calls.some(([cmd]) => ['desktop_tools', 'open_workspace', 'project_adapter'].includes(cmd))).toBe(false)
  const routes = [
    ['Set up Blender', 'desktop_tools', 'blender'],
    ['Set up Godot', 'desktop_tools', 'godot'],
    ['Open Studio', 'open_workspace', 'studio'],
    ['Open Game Wiki', 'open_workspace', 'wiki'],
    ['Open ElevenLabs', 'desktop_tools', 'voice'],
    ['Open Meshy', 'desktop_tools', 'mesh'],
  ]
  for (const [title, command, target] of routes) {
    const button = screen.getByRole('button', { name: title }) as HTMLButtonElement
    await waitFor(() => expect(button.disabled).toBe(false))
    fireEvent.click(button)
    await waitFor(() => expect(invoke).toHaveBeenCalledWith(command, { inspect: false, target }))
  }
  expect(invoke.mock.calls.filter(([cmd]) => ['desktop_tools', 'open_workspace'].includes(cmd))).toHaveLength(6)
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'project_adapter')).toBe(false)
  fireEvent.click(screen.getByRole('button', { name: 'Close' }))
  expect(draft.value).toBe('Draft remains in this chat')
})

it('keeps browser pages available when the Unix desktop runtime is missing', async () => {
  invoke.mockImplementation(async (cmd) => {
    if (cmd === 'portable_snapshot') return notebook
    if (cmd === 'manage_companions') return { workspace: 'ready', tools: 'ready', disabled: false, runtime: false }
    throw Error(cmd)
  })
  await enterSettings()
  await screen.findByText(/system Python and Tk/)
  expect((screen.getByText('Open Studio') as HTMLButtonElement).disabled).toBe(false)
  expect((screen.getByText('Open Meshy') as HTMLButtonElement).disabled).toBe(true)
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'project_adapter')).toBe(false)
})

it('answers a notebook plugin question only through the local request flag', async () => {
  let answered = false
  invoke.mockImplementation(async (cmd) => {
    if (cmd === 'portable_snapshot')
      return answered ? { ...notebook, messages: [{ id: 1, role: 'plugins', at: 1, text: 'Blender — installed' }] } : notebook
    if (cmd === 'portable_ask') { answered = true; return true }
    throw Error(cmd)
  })
  render(<Portable />)
  const input = await screen.findByLabelText('Message') as HTMLTextAreaElement
  expect(screen.queryByText('Check plugins')).toBeNull()
  fireEvent.change(input, { target: { value: 'Is Blender installed?' } })
  fireEvent.click(screen.getByRole('button', { name: 'Check plugins' }))
  await screen.findByText('Local plugin status')
  expect(invoke).toHaveBeenCalledWith('portable_ask', { chat: 'notes', text: 'Is Blender installed?', pluginsOnly: true })
  expect(input.value).toBe('')
  expect(screen.queryByText('Ask Codex')).toBeNull()
})
