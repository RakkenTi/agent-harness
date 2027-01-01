// @vitest-environment jsdom
import { StrictMode } from 'react'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { ProjectAdapterInstaller } from '../src/ProjectAdapterInstaller'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const native = vi.mocked(invoke)
const empty = { installed: false, enabled: false, running: false }
const installed = {
  installed: true,
  enabled: false,
  running: false,
  name: 'Editorial tools',
  connector: 'Editorial archive',
  version: '1.0.0',
  digest: 'b'.repeat(64),
  capabilities: 'project guidance, connector with Python helper',
}
const install = 'Install project adapter'
const enable = 'Enable on next launch'
const disable = 'Disable on next launch'
const check = 'Check installed adapter'
const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement
const click = (name: string) => fireEvent.click(button(name))
const calls = (...actions: string[]) => actions.map((action) => ['project_adapter', { action }])

afterEach(() => {
  cleanup()
  vi.resetAllMocks()
})

it('only inspects on opening, then separates file review, installation and activation', async () => {
  native
    .mockResolvedValueOnce(empty)
    .mockResolvedValueOnce(installed)
    .mockResolvedValueOnce({ ...installed, enabled: true })
    .mockResolvedValueOnce(installed)
  render(
    <StrictMode>
      <ProjectAdapterInstaller />
    </StrictMode>,
  )
  await screen.findByText('Not installed')
  expect(screen.getByRole('region', { name: 'Local project adapter' })).toBeTruthy()
  expect(screen.getByText(/separate local API 1 JSON/)).toBeTruthy()
  expect(document.querySelector('input')).toBeNull()
  expect(native.mock.calls).toEqual(calls('inspect'))
  click(install)
  await screen.findByText('Installed · disabled')
  expect(screen.getByText('Editorial tools · Editorial archive')).toBeTruthy()
  expect(screen.queryByText(install)).toBeNull()
  expect(native.mock.calls).toEqual(calls('inspect', 'install'))
  fireEvent.click(screen.getByText('Review package identity'))
  expect(screen.getByText('SHA-256 ' + installed.digest)).toBeTruthy()
  expect(screen.getByText(installed.capabilities)).toBeTruthy()
  click(enable)
  await screen.findByText(/Activation is pending/)
  expect(screen.getByText(/choose Quit/)).toBeTruthy()
  click(disable)
  await screen.findByText('Installed · disabled')
  expect(screen.queryByText(/Activation is pending/)).toBeNull()
  expect(native.mock.calls).toEqual(calls('inspect', 'install', 'enable', 'disable'))
})

it('manages an earlier account installation without a second file selection', async () => {
  native
    .mockResolvedValueOnce({ ...installed, enabled: true, running: true, connector: null })
    .mockResolvedValueOnce({ ...installed, running: true, connector: null })
    .mockResolvedValueOnce({ ...installed, connector: null })
  render(<ProjectAdapterInstaller />)
  await screen.findByText('Installed · enabled')
  expect(screen.queryByText(install)).toBeNull()
  click(disable)
  await screen.findByText(/Still active in this session/)
  fireEvent.focus(window)
  await waitFor(() => expect(screen.queryByText(/Still active in this session/)).toBeNull())
  expect(button(enable).disabled).toBe(false)
  expect(native.mock.calls).toEqual(calls('inspect', 'disable', 'inspect'))
})

it('does not reopen the picker or inspect while a native confirmation is pending', async () => {
  let release!: (answer: unknown) => void
  native.mockResolvedValueOnce(empty).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        release = resolve
      }),
  )
  render(<ProjectAdapterInstaller />)
  await screen.findByText('Not installed')
  click(install)
  fireEvent.focus(window)
  click(install)
  expect(button(install).disabled).toBe(true)
  expect(button(check).disabled).toBe(true)
  expect(native.mock.calls).toEqual(calls('inspect', 'install'))
  await act(async () => release({ ...empty, cancelled: true }))
  expect(screen.getByText(/No changes were made/)).toBeTruthy()
  expect(button(install).disabled).toBe(false)
  expect(native.mock.calls).toEqual(calls('inspect', 'install'))
})

it('requires fresh readback after a lost response without replaying an installation', async () => {
  native
    .mockResolvedValueOnce(empty)
    .mockRejectedValueOnce(new Error('local file details'))
    .mockResolvedValueOnce(installed)
  render(<ProjectAdapterInstaller />)
  await screen.findByText('Not installed')
  click(install)
  await screen.findByRole('alert')
  expect(screen.queryByText(install)).toBeNull()
  expect(screen.queryByText(/local file details/)).toBeNull()
  click(check)
  await screen.findByText('Installed · disabled')
  expect(screen.queryByRole('alert')).toBeNull()
  expect(native.mock.calls).toEqual(calls('inspect', 'install', 'inspect'))
})

it.each([null, { ...installed, digest: 'invalid' }, { ...empty, running: true }])(
  'keeps mutations out of reach on an unverifiable registration %#',
  async (result) => {
    native.mockResolvedValueOnce(result)
    render(<ProjectAdapterInstaller />)
    await screen.findByRole('alert')
    expect(screen.queryByText(install)).toBeNull()
    expect(screen.queryByText(enable)).toBeNull()
    expect(screen.queryByText(disable)).toBeNull()
    expect(button(check).disabled).toBe(false)
    expect(native.mock.calls).toEqual(calls('inspect'))
  },
)
