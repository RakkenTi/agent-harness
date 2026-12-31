// @vitest-environment jsdom
import React from 'react'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { it, afterEach, expect, vi } from 'vitest'
import type { Context } from '../src/App'
import Machine from '../src/Machine'

const ipc = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke: ipc }))
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
const panel = (id: string, denied = false) => (
  <Machine
    ctx={
      {
        project: {
          id,
          root: 'ExampleRoot',
          folderId: '3'.repeat(64),
          permission: 2,
          denied: denied ? ['installMachine'] : [],
        },
        state: { settings: [], activity: [], approvals: [] },
      } as unknown as Context
    }
  />
)
const open = () => fireEvent.click(screen.getByText(/Restricted Windows helper/))
it('opening settings and rechecking an unsigned installation never starts setup', async () => {
  ipc.mockResolvedValue({ reason: 'Signing root missing', available: false, package: false })
  render(panel('garden'))
  open()
  await screen.findByText('Signing root missing')
  expect(screen.queryByText('Choose signed grant…')).toBeNull()
  fireEvent.click(screen.getByText('Recheck'))
  await waitFor(() => expect(ipc).toHaveBeenCalledTimes(2))
  expect(ipc.mock.calls.map((call) => call[0])).toEqual(['helper_status', 'helper_status'])
})
it('a declined policy selection is scoped, one-shot and distinct from service activation', async () => {
  ipc.mockImplementation(async (name) =>
    name === 'setup_machine' ? 'Setup declined.' : { available: false, package: true },
  )
  render(panel('garden'))
  open()
  fireEvent.click(await screen.findByText('Project details for the policy issuer'))
  expect(screen.getByText('3'.repeat(64))).toBeTruthy()
  expect(screen.getByText('ExampleRoot')).toBeTruthy()
  fireEvent.click(screen.getByText('Choose signed grant…'))
  await screen.findByText('Setup declined.')
  expect(ipc).toHaveBeenCalledWith('setup_machine', { project: 'garden' })
  expect(ipc.mock.calls.map((call) => call[0])).toEqual([
    'helper_status',
    'setup_machine',
    'helper_status',
  ])
  expect(screen.queryByText('Install helper…')).toBeNull()
})
it('a project permission change clears stale controls while keeping revocation available', async () => {
  ipc.mockResolvedValue({
    package: true,
    available: true,
    status: 'running',
    runtimeAllowed: true,
    uac: true,
    enabled: true,
  })
  const view = render(panel('garden'))
  open()
  await screen.findByText('Request runtime…')
  let resolve!: (value: unknown) => void
  ipc.mockImplementationOnce(
    () =>
      new Promise((r) => {
        resolve = r
      }),
  )
  view.rerender(panel('reef', true))
  expect(screen.queryByText('Request runtime…')).toBeNull()
  expect(screen.queryByText('Disable…')).toBeNull()
  open()
  resolve({
    package: true,
    available: true,
    status: 'running',
    runtimeAllowed: true,
    uac: true,
    enabled: true,
  })
  await screen.findByText('Disable…')
  for (const control of ['Choose signed grant…', 'Request runtime…', 'Request with UAC…'])
    expect(screen.queryByText(control)).toBeNull()
  expect(screen.getByText('Uninstall…')).toBeTruthy()
})
it('interactive-only grants cannot enable unattended runtime setup', async () => {
  ipc.mockResolvedValue({
    available: true,
    package: true,
    status: 'missing',
    runtimeAllowed: false,
    serviceAllowed: false,
    uac: true,
  })
  render(panel('garden'))
  open()
  await screen.findByText('Request with UAC…')
  expect(screen.queryByText('Install helper…')).toBeNull()
  expect(screen.queryByText('Request runtime…')).toBeNull()
})
