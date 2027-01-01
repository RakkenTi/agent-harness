// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { Project } from '../src/model'
import type { RobloxCall } from '../src/roblox/api'
import { CreativePanel } from '../src/roblox/CreativePanel'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
const project = {
  id: 'one',
  name: 'Private world',
  kind: 'Roblox',
  trusted: true,
  permission: 1,
  root: 'private',
} as Project
const ready = { tools: 'ready', workspace: 'ready', runtime: true, disabled: false }
const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement
const click = (name: string) =>
  act(async () => {
    fireEvent.click(button(name))
  })
const fill = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
function mount(status: Partial<typeof ready> = {}) {
  invoke.mockResolvedValue({ ...ready, ...status })
  const call = vi.fn().mockResolvedValue({ saved: true })
  const insert = vi.fn()
  const panel = (project: Project) => (
    <CreativePanel project={project} call={call as RobloxCall} insert={insert} />
  )
  const view = render(panel(project))
  return { call, insert, change: (p: Project) => view.rerender(panel(p)) }
}
afterEach(() => {
  cleanup()
  invoke.mockReset()
})

it('opens only the chosen fixed local route and sends no project or draft fields', async () => {
  const { call, insert } = mount()
  await waitFor(() => expect(button('Set up Blender').disabled).toBe(false))
  expect(invoke.mock.calls).toEqual([['manage_companions', { action: 'inspect' }]])
  fill('Asset title', 'Private signal')
  fill('Description', 'A tall marker with a lantern.')
  await click('Set up Blender')
  fireEvent.click(screen.getByText('Prototype or optimize a Meshy model'))
  await click('Plan in Meshy')
  await click('Review Meshy proposal')
  await click('Dialogue & SFX')
  await click('Open Voice Studio')
  await click('Review in ElevenLabs')
  await click('Game Wiki')
  await click('Open Game Wiki')
  await click('Media review')
  await click('Open Game Studio')
  fireEvent.click(screen.getByText('Use a Godot scene as reference'))
  await click('Set up Godot')
  expect(invoke.mock.calls.slice(1)).toEqual([
    ['desktop_tools', { inspect: false, target: 'blender' }],
    ['open_workspace', { inspect: false, target: 'meshy' }],
    ['desktop_tools', { inspect: false, target: 'mesh' }],
    ['open_workspace', { inspect: false, target: 'voice' }],
    ['desktop_tools', { inspect: false, target: 'voice' }],
    ['open_workspace', { inspect: false, target: 'wiki' }],
    ['open_workspace', { inspect: false, target: 'studio' }],
    ['desktop_tools', { inspect: false, target: 'godot' }],
  ])
  expect(call).not.toHaveBeenCalled()
  expect(insert).not.toHaveBeenCalled()
})

it.each([{ disabled: true }, { tools: 'changed' }, { workspace: 'removed' }, { tools: 'missing' }])(
  'keeps inaccessible helpers and browser tools blocked for %o',
  async (state) => {
    mount(state)
    await screen.findByText(/Check or enable Creative tools/)
    expect(button('Set up Blender').disabled).toBe(true)
    await click('Media review')
    expect(button('Open Game Studio').disabled).toBe(true)
    await click('Open Game Studio')
    expect(invoke).toHaveBeenCalledTimes(1)
  },
)

it('keeps browser review when the runtime is unavailable and fails closed on inspection failure', async () => {
  mount({ runtime: false })
  await screen.findByText(/Browser tools are available/)
  expect(button('Set up Blender').disabled).toBe(true)
  await click('Media review')
  expect(button('Open Game Studio').disabled).toBe(false)
  invoke.mockRejectedValueOnce(Error('offline'))
  await click('Check tools')
  expect(button('Open Game Studio').disabled).toBe(true)
})

it('offers a script save and a validated private page without leaking project paths', async () => {
  const { call, insert } = mount()
  call.mockResolvedValueOnce({ saved: false })
  await click('Save Blender script')
  expect(call.mock.calls).toEqual([['saveBlenderPrep']])
  expect(screen.getByRole('status').textContent).toBe('Save cancelled.')
  fill('Asset title', 'Signal lantern')
  fill('Description', 'Marks the dock.')
  fill('Triangles per mesh', '720')
  await click('Add model brief to draft')
  expect(insert).toHaveBeenCalledWith(expect.stringContaining('720 triangles'))
  await click('Game Wiki')
  await click('Save private snapshot')
  expect(screen.getByRole('alert').textContent).toContain('page ID')
  expect(call).toHaveBeenCalledTimes(1)
  fill('Stable page ID', 'signal-lantern')
  await click('Add stat')
  fill('Stat 1', 'Radius studs')
  fill('Value 1', '14.5')
  await click('Save private snapshot')
  expect(screen.getByRole('status').textContent).toContain('Private draft saved')
  expect(call.mock.calls[1]).toEqual([
    'saveCreativeWiki',
    {
      id: 'signal-lantern',
      kind: 'item',
      title: 'Signal lantern',
      text: 'Marks the dock.',
      version: 'v1',
      stats: { 'Target studs': 4, 'Triangle budget': 720, 'Radius studs': 14.5 },
    },
  ])
  expect(invoke).toHaveBeenCalledTimes(1)
})

it('saves ordered dialogue and sound effect cues only, handling a cancelled or failed native action', async () => {
  const { call } = mount()
  await click('Dialogue & SFX')
  fill('Speaker 1', 'Guide')
  fill('Dialogue 1', 'At the dock.')
  await click('Add SFX')
  fill('Effect 2', 'Latch clicks.')
  fill('Seconds 2', '0.46')
  await click('Save cue sheet')
  expect(call).not.toHaveBeenCalled()
  fill('Seconds 2', '1.7')
  call.mockRejectedValueOnce(Error('Permission changed.'))
  await click('Save cue sheet')
  expect(screen.getByRole('alert').textContent).toContain('Permission changed')
  expect(call.mock.calls).toEqual([
    [
      'saveCreativeCues',
      {
        cues: [
          { kind: 'line', speaker: 'Guide', text: 'At the dock.' },
          { kind: 'sfx', tenths: 17, text: 'Latch clicks.' },
        ],
      },
    ],
  ])
  expect(invoke).toHaveBeenCalledTimes(1)
})

it('rejects a malformed Save As receipt and holds duplicate save clicks until the pending response', async () => {
  const { call } = mount()
  let finish!: (value: unknown) => void
  call.mockReturnValueOnce(
    new Promise((resolve) => {
      finish = resolve
    }),
  )
  await click('Save Blender script')
  await click('Save Blender script')
  expect(call).toHaveBeenCalledTimes(1)
  await act(async () => finish(true))
  expect(screen.getByRole('alert').textContent).toContain('Could not confirm')
  await click('Save Blender script')
  expect(screen.getByRole('status').textContent).toContain('Script saved')
})

it('imports a bounded local report, drops stale results and inserts only intentional review notes', async () => {
  const { call, insert } = mount()
  await click('Media review')
  const pick = (data: unknown) => {
    const raw = JSON.stringify(data)
    fireEvent.change(screen.getByLabelText('Blender report'), {
      target: { files: [{ size: raw.length, text: async () => raw }] },
    })
  }
  const info = {
    format: 'roblox-art/1',
    targetStuds: 4,
    budget: 100,
    scale: 0.56,
    triangles: [12],
    bones: 2,
    vertices: 8,
    hasUV: false,
    sha256: { 'asset.fbx': 'a'.repeat(64), 'review.obj': 'b'.repeat(64) },
  }
  pick(info)
  await screen.findByText(/File identity unchecked/)
  fill('Review note', 'Test collision in a private place.')
  await click('Add review to draft')
  expect(insert).toHaveBeenCalledWith(expect.stringContaining('12 triangles · 4 studs · 2 bones'))
  expect(insert.mock.calls[0][0]).not.toContain('Matched local file')
  pick({ ...info, location: 'untested' })
  await screen.findByRole('alert')
  expect(screen.queryByText(/File identity unchecked/)).toBeNull()
  expect(call).not.toHaveBeenCalled()
  expect(invoke).toHaveBeenCalledTimes(1)
})

it('drops prior draft data across project or permission changes and hides untrusted controls', async () => {
  const { change } = mount()
  await waitFor(() => expect(button('Set up Blender').disabled).toBe(false))
  fill('Asset title', 'Secret')
  change({ ...project, permission: 2 })
  expect((screen.getByLabelText('Asset title') as HTMLInputElement).value).toBe('')
  for (const fields of [
    { trusted: false },
    { personal: true },
    { plugins: { roblox: false } },
    { kind: 'Other' },
  ]) {
    change({ ...project, ...fields })
    expect(screen.queryByLabelText('Asset title')).toBeNull()
    expect(screen.queryByText('Save Blender script')).toBeNull()
  }
})
