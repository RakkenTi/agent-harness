// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { Context } from '../src/App'
import RobloxPanel from '../src/roblox/RobloxPanel'
import { forSelection, type Session } from '../src/roblox/session'

type Call = { op: string; project: string; permission: number; input: Record<string, unknown> }
const { send } = vi.hoisted(() => ({ send: vi.fn<(op: string, call: Call) => Promise<unknown>>() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke: send }))

const project = { id: 'sample', name: 'Fixture', trusted: true, kind: 'Roblox', permission: 2 }
const windowA = {
  id: 'first',
  name: 'BeaconWalk.rbxlx',
  placeId: '0',
  mode: 'Edit',
  selectable: true,
  cloud: false,
}
const live: Session = {
  installed: true,
  running: true,
  connected: true,
  selected: windowA,
  studios: [windowA],
  tools: ['execute_luau'],
  token: 'selected-window',
  history: [],
}
const script = {
  class: 'ModuleScript',
  path: ['ReplicatedStorage', 'Trail'],
  children: 0,
  script: true,
  properties: [],
}
const change = {
  ticket: 'read-once',
  path: script.path,
  undo: false,
  change: { label: 'Edit script', before: 'return 1', after: 'return 2', reversible: true },
}
function renderPanel(overrides = {}, settings = {}, initial: 'explorer' | 'session' = 'session') {
  const ctx = {
    project: { ...project, ...overrides },
    scope: { chat: 'chat' },
    state: { settings: [{ id: 'global', ...settings }] },
    panel: vi.fn(),
  } as unknown as Context
  const dirty = vi.fn()
  render(<RobloxPanel ctx={ctx} initial={initial} onDirty={dirty} />)
  return dirty
}
const ops = () => send.mock.calls.map(([, call]) => call.op)
async function openDraft(refresh: () => unknown = () => live) {
  send.mockImplementation(async (_, { op }) => {
    switch (op) {
      case 'studio.status':
        return live
      case 'studio.browse':
        return { items: [script] }
      case 'studio.inspect':
        return script
      case 'studio.source':
        return { source: 'return 1' }
      case 'studio.preview':
        return change
      case 'studio.apply':
        throw Error('The original script changed. Refresh Explorer.')
      case 'studio.refresh':
        return refresh()
      default:
        throw Error('Unexpected operation')
    }
  })
  const dirty = renderPanel({}, {}, 'explorer')
  fireEvent.click(await screen.findByRole('button', { name: /Trail.*ModuleScript/ }))
  fireEvent.click(await screen.findByRole('button', { name: 'Read Luau' }))
  fireEvent.change(await screen.findByLabelText('Luau script'), { target: { value: 'return 2' } })
  expect(dirty).toHaveBeenLastCalledWith(true)
  return dirty
}
afterEach(() => {
  cleanup()
  send.mockReset()
  vi.restoreAllMocks()
})

it.each([
  { trusted: false },
  { plugins: { roblox: false } },
  { personal: true },
  { kind: 'Other' },
  { denied: ['read'] },
])('does not inspect a paused or inapplicable project %j', (overrides) => {
  renderPanel(overrides)
  expect(screen.getByText('Studio access is paused')).toBeTruthy()
  expect(send).not.toHaveBeenCalled()
})
it('respects global safe mode even for an enabled project', () => {
  renderPanel({}, { pluginSafeMode: true })
  expect(send).not.toHaveBeenCalled()
})
it('detects a local installation without selecting a place until the owner chooses', async () => {
  const unselected = { ...live, connected: false, token: 'listing', selected: undefined }
  send
    .mockResolvedValueOnce({ ...unselected, running: false, studios: [] })
    .mockResolvedValueOnce(unselected)
    .mockResolvedValueOnce(live)
  renderPanel()
  const connect = await screen.findByRole('button', { name: 'Connect Studio' })
  await waitFor(() => expect((connect as HTMLButtonElement).disabled).toBe(false))
  fireEvent.click(connect)
  fireEvent.click(await screen.findByRole('button', { name: 'Select place' }))
  await screen.findByRole('button', { name: 'Open Explorer' })
  expect(ops()).toEqual(['studio.status', 'studio.connect', 'studio.select'])
  expect(send).toHaveBeenLastCalledWith('roblox', {
    project: 'sample',
    permission: 2,
    op: 'studio.select',
    input: { token: 'listing', id: 'first' },
  })
})
it('refreshes expired evidence only for the existing selection', async () => {
  send.mockResolvedValueOnce({ ...live, connected: false }).mockResolvedValueOnce(live)
  renderPanel()
  await screen.findByRole('button', { name: 'Open Explorer' })
  expect(ops()).toEqual(['studio.status', 'studio.refresh'])
  expect(send.mock.calls[1][1].input).toEqual({ token: live.token })
})
it('discards a proposal without applying and keeps the draft after a stale apply', async () => {
  await openDraft()
  fireEvent.click(screen.getByText('Review script'))
  fireEvent.click(await screen.findByText('Cancel review'))
  expect(ops()).not.toContain('studio.apply')
  fireEvent.click(screen.getByText('Review script'))
  fireEvent.click(await screen.findByText('Confirm in Studio…'))
  await screen.findByText(/original script changed/)
  expect((screen.getByLabelText('Luau script') as HTMLTextAreaElement).value).toBe('return 2')
  expect(send.mock.calls.at(-1)?.[1].input).toEqual({ token: live.token, ticket: change.ticket })
  expect(screen.queryByText('Confirm in Studio…')).toBeNull()
})
it.each(['offline', 'retargeted', 'playing'])(
  'retains an unsaved script without replay if the selection is %s',
  async (kind) => {
    const dirty = await openDraft(() => {
      if (kind === 'offline') throw Error('Connection unavailable.')
      if (kind === 'playing') return { ...live, selected: { ...windowA, mode: 'Play' } }
      return { ...live, token: 'second', selected: { ...windowA, id: 'second' } }
    })
    fireEvent.click(screen.getByLabelText('Refresh Studio connection'))
    const draft = (await screen.findByLabelText('Recovered Luau draft')) as HTMLTextAreaElement
    expect(draft.value).toBe('return 2')
    expect(draft.readOnly).toBe(true)
    expect(document.querySelector('[data-pending-script]')).toBeTruthy()
    expect(ops().at(-1)).toBe('studio.refresh')
    vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true)
    fireEvent.click(screen.getByText('Discard draft'))
    expect(dirty).toHaveBeenLastCalledWith(true)
    fireEvent.click(screen.getByText('Discard draft'))
    expect(dirty).toHaveBeenLastCalledWith(false)
    expect(ops()).not.toContain('studio.apply')
  },
)
it('binds all calls to a single selection and rejects missing or unrelated targets', async () => {
  const local = vi.fn().mockResolvedValue({})
  await expect(forSelection(local)('studio.inspect')).rejects.toThrow()
  await expect(forSelection(local, 'selected')('cloud.upload')).rejects.toThrow()
  await forSelection(local, 'selected')('studio.inspect', { token: 'stale' })
  expect(local.mock.calls).toEqual([['studio.inspect', { token: 'selected' }]])
})
