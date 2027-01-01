// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { PluginInstallers } from '../src/PluginInstallers'
import { Plugins } from '../src/Plugins'
import type { Context } from '../src/App'

const bridge = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke: bridge }))

afterEach(() => {
  cleanup()
  vi.unstubAllEnvs()
  bridge.mockReset()
})

function service() {
  const kit = { workspace: 'ready', tools: 'ready', disabled: false, runtime: true }
  bridge.mockImplementation(async (command, { action }) => {
    if (command === 'project_adapter') return null
    if (command === 'restore_companions') kit.workspace = kit.tools = 'ready'
    if (command === 'manage_companions') {
      if (action === 'enable') kit.disabled = false
      if (action === 'disable') kit.disabled = true
      return { ...kit }
    }
  })
  return { kit }
}

const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement
it('keeps one package list when the configured desktop mounts and reopens Plugins', async () => {
  vi.stubEnv('VITE_OFFLINE_WORKSPACE', '1')
  vi.stubEnv('VITE_DESKTOP_TOOLS', '1')
  service()
  const project = { id: 'personal', name: 'Personal', personal: true }
  const ctx = { project, scope: {}, state: { projects: [project], settings: [{ id: 'global' }], tasks: [], runs: [] } } as unknown as Context
  render(<Plugins ctx={ctx} />)
  const toggle = screen.getByText('Plugins · Personal')
  for (let i = 0; i < 2; i++) {
    fireEvent.click(toggle)
    await screen.findByText('Creative tools ready')
    expect(screen.getAllByText('Local packages')).toHaveLength(1)
    expect(screen.getAllByText('Creative tools')).toHaveLength(1)
    fireEvent.click(toggle)
    await waitFor(() => expect(screen.queryByText('Creative tools ready')).toBeNull())
    expect(screen.getAllByText('Local packages')).toHaveLength(1)
  }
})
async function click(name: string) {
  await waitFor(() => expect(button(name).disabled).toBe(false))
  fireEvent.click(button(name))
  await waitFor(() => expect(button('Check installed tools').disabled).toBe(false))
}
it('shows all six tools ready by default and launches only the chosen routes', async () => {
  service()
  render(<PluginInstallers />)
  await screen.findByText('Creative tools ready')
  expect(bridge.mock.calls).toEqual([['manage_companions', { action: 'inspect' }]])
  expect(screen.queryByText('Repair creative tools')).toBeNull()
  const calls = () => bridge.mock.calls.filter(([op]) => ['open_workspace','desktop_tools'].includes(op))
  expect(calls()).toHaveLength(0)
  for (const [name, command, target] of [
    ['Set up Blender','desktop_tools','blender'], ['Set up Godot','desktop_tools','godot'],
    ['Open Studio','open_workspace','studio'], ['Open Game Wiki','open_workspace','wiki'],
    ['Open ElevenLabs','desktop_tools','voice'], ['Open Meshy','desktop_tools','mesh'],
  ]) {
    await click(name)
    expect(calls().at(-1)).toEqual([command, { inspect: false, target }])
  }
  expect(calls()).toHaveLength(6)
})
it('stays off when disabled and shows fresh runtime and folder problems', async () => {
  const { kit } = service()
  kit.disabled = true
  kit.tools = 'missing'
  render(<PluginInstallers />)
  await screen.findByText('Files missing')
  expect(button('Set up Godot').disabled).toBe(true)
  expect(bridge).not.toHaveBeenCalledWith('restore_companions', { inspect: false })
  await click('Repair creative tools')
  expect(bridge).toHaveBeenCalledWith('restore_companions', { inspect: false })
  expect(screen.getByText('Creative tools disabled')).toBeTruthy()
  expect(button('Open Studio').disabled).toBe(true)
  kit.runtime = false
  await click('Enable creative tools')
  expect(button('Open Studio').disabled).toBe(false)
  expect(button('Open ElevenLabs').disabled).toBe(true)
  kit.tools = 'changed'
  await click('Check installed tools')
  expect(button('Open Studio').disabled).toBe(true)
  expect(screen.queryByText('Repair creative tools')).toBeNull()
})
it('leaves a removed kit inactive and offers reinstatement separately', async () => {
  const { kit } = service()
  kit.tools = 'removed'
  kit.disabled = true
  render(<PluginInstallers />)
  await screen.findByText('Removed from use')
  expect(button('Reinstate tools').disabled).toBe(false)
  expect(button('Open Studio').disabled).toBe(true)
  expect(screen.queryByText('Repair creative tools')).toBeNull()
  expect(bridge.mock.calls).toEqual([['manage_companions', { action: 'inspect' }]])
})
it('makes all six tools available on a portable host without requesting the Windows adapter', async () => {
  service()
  render(<PluginInstallers portable />)
  await screen.findByText('Creative tools ready')
  for (const name of ['Set up Blender','Set up Godot','Open Studio','Open Game Wiki','Open ElevenLabs','Open Meshy']) {
    expect(button(name).disabled).toBe(false)
  }
  expect(bridge.mock.calls).toEqual([['manage_companions', { action: 'inspect' }]])
})
it('reports a failed inspection without offering to overwrite unknown files', async () => {
  bridge.mockRejectedValue(new Error('Check package integrity'))
  render(<PluginInstallers />)
  await screen.findByText(/Check package integrity/)
  expect(screen.queryByText('Repair creative tools')).toBeNull()
  expect(button('Check installed tools').disabled).toBe(false)
})
