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
  const kit = { workspace: 'missing', tools: 'missing', disabled: false, runtime: true }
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
    await screen.findByText('Install creative tools')
    expect(screen.getAllByText('Local packages')).toHaveLength(1)
    expect(screen.getAllByText('Creative tools')).toHaveLength(1)
    fireEvent.click(toggle)
    await waitFor(() => expect(screen.queryByText('Install creative tools')).toBeNull())
    expect(screen.getAllByText('Local packages')).toHaveLength(1)
  }
})
async function click(name: string) {
  await waitFor(() => expect(button(name).disabled).toBe(false))
  fireEvent.click(button(name))
  await waitFor(() => expect(button('Check installed tools').disabled).toBe(false))
}
it('does not launch tools on install, and dispatches only the six chosen routes', async () => {
  service()
  render(<PluginInstallers />)
  await screen.findByText('Install creative tools')
  expect(button('Set up Godot').disabled).toBe(true)
  await click('Install creative tools')
  expect(screen.getByText('Creative tools installed')).toBeTruthy()
  expect(bridge).toHaveBeenCalledWith('restore_companions', { inspect: false })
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
  render(<PluginInstallers />)
  await click('Install creative tools')
  expect(button('Open Studio').disabled).toBe(true)
  kit.runtime = false
  await click('Enable creative tools')
  expect(button('Open Studio').disabled).toBe(false)
  expect(button('Open ElevenLabs').disabled).toBe(true)
  kit.tools = 'changed'
  await click('Check installed tools')
  expect(button('Open Studio').disabled).toBe(true)
  expect(screen.queryByText('Install creative tools')).toBeNull()
})
it('makes all six tools available on a portable host without requesting the Windows adapter', async () => {
  service()
  render(<PluginInstallers portable />)
  await click('Install creative tools')
  for (const name of ['Set up Blender','Set up Godot','Open Studio','Open Game Wiki','Open ElevenLabs','Open Meshy']) {
    expect(button(name).disabled).toBe(false)
  }
  expect(bridge.mock.calls.every(([command]) => ['restore_companions','manage_companions'].includes(command))).toBe(true)
})
it('reports a failed inspection without offering to overwrite unknown files', async () => {
  bridge.mockRejectedValue(new Error('Check package integrity'))
  render(<PluginInstallers />)
  await screen.findByText(/Check package integrity/)
  expect(screen.queryByText('Install creative tools')).toBeNull()
  expect(button('Check installed tools').disabled).toBe(false)
})
