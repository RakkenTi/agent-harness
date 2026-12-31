// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { StudioFeedback } from '../src/StudioFeedback'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => { cleanup(); vi.unstubAllEnvs(); vi.resetAllMocks() })

it('keeps the universal build independent of offline companion packages', () => {
  vi.stubEnv('VITE_OFFLINE_WORKSPACE', '')
  vi.stubEnv('VITE_DESKTOP_TOOLS', '1')
  render(<StudioFeedback desktop recipient="this draft" onAdd={vi.fn()} />)
  expect(screen.queryByText('Open desktop tools')).toBeNull()
  expect(invoke).not.toHaveBeenCalled()
})

it('only inspects fixed local packages until the specific button is pressed', async () => {
  vi.stubEnv('VITE_OFFLINE_WORKSPACE', '1')
  vi.stubEnv('VITE_DESKTOP_TOOLS', '1')
  const add = vi.fn()
  vi.mocked(invoke).mockResolvedValue(undefined)
  render(<StudioFeedback desktop recipient="private recipient" onAdd={add} />)
  const tools = await screen.findByRole('button', { name: 'Open desktop tools' })
  expect(vi.mocked(invoke).mock.calls).toEqual([
    ['restore_companions', { inspect: true }],
    ['open_workspace', { inspect: true }],
    ['desktop_tools', { inspect: true }],
  ])
  vi.mocked(invoke).mockRejectedValueOnce('Desktop tools launch cancelled.')
  fireEvent.click(tools)
  await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('cancelled'))
  expect(invoke).toHaveBeenLastCalledWith('desktop_tools', { inspect: false })
  fireEvent.click(screen.getByRole('button', { name: 'Open creative workspace' }))
  await waitFor(() => expect(invoke).toHaveBeenLastCalledWith('open_workspace', { inspect: false }))
  expect(invoke).toHaveBeenCalledTimes(5)
  expect(add).not.toHaveBeenCalled()
})

it('opens only the chosen pinned route with no prompt, project, path or recipient', async () => {
  vi.stubEnv('VITE_OFFLINE_WORKSPACE', '1')
  vi.stubEnv('VITE_DESKTOP_TOOLS', '1')
  const add = vi.fn()
  vi.mocked(invoke).mockResolvedValue(undefined)
  render(<StudioFeedback desktop recipient="private recipient" onAdd={add} />)
  await screen.findByRole('button', { name: 'Open desktop tools' })
  fireEvent.click(screen.getByText('Browser shortcuts'))
  fireEvent.click(screen.getByText('Desktop shortcuts'))
  for (const [label, action, target] of [
    ['Game Wiki', 'open_workspace', 'wiki'],
    ['Studio · models and media', 'open_workspace', 'studio'],
    ['Voice casting and takes', 'open_workspace', 'voice'],
    ['3D prototype review', 'open_workspace', 'meshy'],
    ['Voice and sound tool', 'desktop_tools', 'voice'],
    ['Blender add-on setup', 'desktop_tools', 'blender'],
    ['Godot add-on setup', 'desktop_tools', 'godot'],
    ['Meshy generation tool', 'desktop_tools', 'mesh'],
    ['Change handoff', 'desktop_tools', 'changes'],
  ]) {
    fireEvent.click(screen.getByText(label))
    await waitFor(() => expect(invoke).toHaveBeenLastCalledWith(action, { inspect: false, target }))
  }
  expect(invoke).toHaveBeenCalledTimes(12)
  expect(add).not.toHaveBeenCalled()
})
