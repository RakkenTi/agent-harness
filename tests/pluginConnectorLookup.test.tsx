// @vitest-environment jsdom
import { afterEach, it, expect, vi } from 'vitest'
import { render, screen, fireEvent, cleanup, waitFor } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { Connector } from '../src/Connector'
import { LocalReply, Timeline } from '../src/Timeline'
import { available } from '../src/Plugins'
import { pluginSetupIntent } from '../src/pluginSetupIntent'
import type { Context } from '../src/App'
import type { Project, Message } from '../src/model'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => {
  cleanup()
  vi.resetAllMocks()
})

function fixture(changes: Partial<Project> = {}) {
  const project: Project = {
    id: 'p',
    name: 'Example',
    root: 'fixture',
    permission: 5,
    trusted: true,
    extensionMatch: true,
    extensionDigest: 'reviewed',
    plugins: { extension: true, connector: true },
    provider: { name: 'Fixture', digest: 'reviewed', connector: { name: 'Workshop', origin: 'fixture' } },
    ...changes,
  }
  return {
    project,
    panel: vi.fn(),
    state: { connector: [], writing: [], effects: [], runs: [] },
  } as unknown as Context
}
const receipt: Message = {
  id: 'answer',
  project: 'p',
  chat: 'c',
  role: 'assistant',
  revision: 1,
  at: 20,
  local: true,
  pluginStatus: true,
  connectorLookup: true,
  blocked: true,
  blockedKind: 'authentication',
  text: 'Review sign-in.',
}

it('keeps task access separate from full connector permissions', async () => {
  const ctx = fixture()
  vi.mocked(invoke).mockResolvedValue({ enabled: true })
  render(<Connector ctx={ctx} />)
  const button = screen.getByRole('button', { name: 'Review read-only task access' })
  expect(invoke).not.toHaveBeenCalled()
  fireEvent.click(button)
  fireEvent.click(button)
  await waitFor(() => expect(invoke).toHaveBeenCalledOnce())
  expect(invoke).toHaveBeenCalledWith('plugin_setup', {
    project: 'p',
    permission: 5,
    input: { op: 'taskAccess', enabled: true },
  })
  expect(screen.getByText('Full connection · Off')).toBeTruthy()
})

it('shows when a grant is already on without requesting another approval', () => {
  render(<Connector ctx={fixture({ connectorTaskAccess: true })} />)
  expect(screen.getByText(/^Task list access is on for this project\./)).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Revoke task list access' })).toBeTruthy()
  expect(screen.queryByText('Review read-only task access')).toBeNull()
  expect(invoke).not.toHaveBeenCalled()
})

it('always permits revocation of a stored grant even with the plugin paused or trust revoked', async () => {
  const ctx = fixture({ trusted: false, connectorTaskAccess: true, plugins: {} })
  expect(available(ctx.project, 'connector')).toBe(true)
  vi.mocked(invoke).mockResolvedValue({ enabled: false })
  render(<Connector ctx={ctx} />)
  fireEvent.click(screen.getByRole('button', { name: 'Revoke task list access' }))
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('plugin_setup', {
      project: 'p',
      permission: 5,
      input: { op: 'taskAccess', enabled: false },
    }),
  )
  expect(screen.queryByText('Review read-only task access')).toBeNull()
})

it('offers no redundant grant under an existing full connection', () => {
  render(<Connector ctx={fixture({ connector: true })} />)
  expect(screen.queryByText('Review read-only task access')).toBeNull()
  expect(invoke).not.toHaveBeenCalled()
})
it('shows blocked lookup evidence and links to the correct local settings only', () => {
  const ctx = fixture()
  const view = render(<LocalReply ctx={ctx} message={receipt} />)
  expect(screen.getByText('Blocked · Connector lookup · No model used')).toBeTruthy()
  fireEvent.click(screen.getByText('Review connector'))
  expect(ctx.panel).toHaveBeenCalledWith('connector')
  const untrusted = fixture({ trusted: false })
  view.rerender(<LocalReply ctx={untrusted} message={receipt} />)
  fireEvent.click(screen.getByText('Projects and trust'))
  expect(untrusted.panel).toHaveBeenCalledWith('projects')
  const disabled = fixture({ plugins: {} })
  view.rerender(<LocalReply ctx={disabled} message={receipt} />)
  fireEvent.click(screen.getByText('Plugin settings'))
  expect(disabled.panel).toHaveBeenCalledWith('plugins')
  view.rerender(<LocalReply ctx={ctx} message={{ ...receipt, blocked: false }} />)
  expect(screen.getByText('Connector lookup · No model used')).toBeTruthy()
  expect(screen.queryByRole('button')).toBeNull()
  view.rerender(<LocalReply ctx={ctx} message={{ ...receipt, local: false }} />)
  expect(view.container.textContent).toBe('')
  expect(invoke).not.toHaveBeenCalled()
})
it('keeps direct questions on the native lookup path', () => {
  for (const question of [
    'Show my connector tasks',
    'Get my assigned tasks',
    'List my tasks in Workshop.',
    'Check the connector for open tasks.',
    'Verify the connector task list.',
  ]) {
    expect(pluginSetupIntent(question, fixture().project)).toBeUndefined()
  }
})

it('keeps local task results out of composer shortcuts and removes model retry', () => {
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true
  }
  HTMLDialogElement.prototype.close = function () {
    this.open = false
  }
  const ctx = fixture()
  Object.assign(ctx, { scope: { project: 'p', chat: 'c' }, insert: vi.fn() })
  Object.assign(ctx.state, { attempts: [] })
  render(<Timeline ctx={ctx} messages={[{ ...receipt, blocked: false }]} runs={[]} jumpSlot={null} />)
  expect(screen.queryByRole('button', { name: 'Quote' })).toBeNull()
  expect(screen.getByRole('button', { name: 'Copy' })).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Message details' }))
  expect(screen.getByRole('button', { name: 'Rewind' })).toBeTruthy()
  expect(screen.queryByText('Retry in a new branch')).toBeNull()
  expect(ctx.insert).not.toHaveBeenCalled()
  expect(invoke).not.toHaveBeenCalled()
})
