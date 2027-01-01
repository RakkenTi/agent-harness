// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { beforeAll, afterEach, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'
import '../src/PluginInstallers'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function () {
    this.open = true
  }
  HTMLDialogElement.prototype.close ??= function () {
    this.open = false
  }
})
afterEach(() => {
  cleanup()
  invoke.mockReset()
})
const local = {
  project: 'local',
  chat: 'notes',
  messages: [],
  older: false,
  projects: [
    { id: 'local', folder: '' },
    { id: 'project', folder: '/tmp/disposable' },
  ],
  chats: [
    { id: 'notes', project: 'local', title: 'Notebook' },
    { id: 'editor', project: 'project', title: 'Project chat' },
  ],
}
const project = { ...local, project: 'project', chat: 'editor' }
const status = {
  installed: 'Local files verified',
  enabled: 'Enabled',
  configured: 'Not checked',
  connected: 'No account contacted',
  verified: 'Package only',
}
const labels: Record<string, string> = {
  godot: 'Godot',
  blender: 'Blender',
  studio: 'Studio',
  wiki: 'Game Wiki',
  voice: 'ElevenLabs',
  mesh: 'Meshy',
  suno: 'Suno',
  roblox: 'Roblox',
}
const inputs = () => invoke.mock.calls.filter(([cmd]) => cmd === 'plugin_setup').map(([, arg]) => arg.input)
const modelRequests = () => invoke.mock.calls.filter(([cmd]) => cmd === 'portable_ask')
const review = async (message: string) => {
  const draft = (await screen.findByLabelText('Message')) as HTMLTextAreaElement
  fireEvent.change(draft, { target: { value: message } })
  expect(screen.queryByText('Ask Codex')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Review plugin setup' }))
  const region = await screen.findByRole('region', { name: 'Local plugin setup' })
  await waitFor(() => expect(region.getAttribute('aria-busy')).toBe('false'))
  return { draft, region }
}
function installMocks(notebook = false) {
  let sequence = 0
  invoke.mockImplementation(async (cmd: string, args) => {
    if (cmd === 'portable_snapshot')
      return args.chat === 'notes' || (notebook && !args.chat) ? local : project
    if (cmd === 'creative_account' && args.request.action === 'status')
      return { provider: args.request.provider, state: 'disconnected', session: 0, message: '' }
    if (cmd === 'manage_companions')
      return {
        workspace: 'ready',
        tools: 'ready',
        disabled: false,
        runtime: true,
        disabledRoutes: ['mesh'],
      }
    if (cmd !== 'plugin_setup') throw Error(cmd)
    const { input } = args
    if (input.op === 'inventory') return { packages: [{ id: 'test.pack', name: 'Paper Trail' }] }
    if (input.op === 'cancel') return { cancelled: true }
    if (input.op === 'apply') return { status, summary: 'Reviewed ' + input.ticket }
    const { plugin, action } = input
    const account = ['suno','voice','mesh'].includes(plugin)
    const unavailable = plugin === 'roblox' || plugin === 'mesh'
    const verify = action === 'verify'
    const ticket = unavailable ? '' : plugin + '-' + ++sequence
    return {
      plugin,
      action,
      title: labels[plugin] ?? 'Offline tool',
      status,
      ticket,
      expires: Date.now() + 60_000,
      available: !unavailable,
      needsChange: !unavailable && !verify && !account,
      requiresApproval: !unavailable && !verify && !account,
      settings: account && !unavailable ? 'creative-' + labels[plugin].toLowerCase() : 'plugins',
      steps: [plugin === 'mesh' ? 'Launches disabled.' : unavailable ? 'Windows integration unavailable here.' : 'Review local ' + plugin],
    }
  })
}

it('stages both named editors and rechecks pending approvals after a change, without sending the draft', async () => {
  installMocks()
  render(<Portable />)
  const message =
    'Set up Godot and Blender for this project, repair any broken integrations and verify they work.'
  const { draft, region } = await review(message)
  const plans = inputs()
  expect(plans).toContainEqual({ op: 'plan', plugin: 'godot', action: 'setup', mode: 'write' })
  expect(plans).toContainEqual({ op: 'plan', plugin: 'blender', action: 'setup', mode: 'write' })
  expect(plans.every((entry) => entry.op === 'plan')).toBe(true)
  expect(
    invoke.mock.calls
      .filter(([cmd]) => cmd === 'plugin_setup')
      .every(([, arg]) => arg.project === 'project' && arg.permission === 0),
  ).toBe(true)
  const godot = within(region).getByRole('article', { name: /Godot/ })
  fireEvent.click(within(godot).getByRole('button', { name: 'Approve set up' }))
  await screen.findByText('Reviewed godot-1')
  await waitFor(() =>
    expect(inputs().filter((x) => x.op === 'plan' && x.plugin === 'blender')).toHaveLength(2),
  )
  expect(inputs()).toContainEqual({ op: 'cancel', ticket: 'blender-2' })
  expect(inputs().filter((x) => x.op === 'apply')).toEqual([{ op: 'apply', ticket: 'godot-1' }])
  expect(draft.value).toBe(message)
  expect(JSON.stringify(invoke.mock.calls)).not.toContain(message)
  expect(modelRequests()).toEqual([])
})

it('runs only local checks when the user requests read-only review', async () => {
  installMocks()
  render(<Portable />)
  await review('Check Blender and Godot, read only')
  const plans = inputs().filter((x) => x.op === 'plan')
  expect(plans).toHaveLength(2)
  expect(plans.every((x) => x.mode === 'read' && x.action === 'verify')).toBe(true)
  expect(inputs().filter((x) => x.op === 'apply')).toHaveLength(2)
  expect(modelRequests()).toEqual([])
})
it('cancels unapplied tickets on a chat switch', async () => {
  installMocks()
  render(<Portable />)
  await review('Disable Studio and Game Wiki')
  fireEvent.click(screen.getByRole('button', { name: 'Notebook' }))
  await waitFor(() => expect(inputs().filter((x) => x.op === 'cancel')).toHaveLength(2))
  expect(screen.queryByRole('region', { name: 'Local plugin setup' })).toBeNull()
  expect(inputs().some((x) => x.op === 'apply')).toBe(false)
  expect(modelRequests()).toEqual([])
})
it('handles an unsupported platform locally and respects route-level opt-outs in Settings', async () => {
  installMocks(true)
  render(<Portable />)
  const { region } = await review('Set up Roblox')
  expect(within(region).getByText('Windows integration unavailable here.')).toBeTruthy()
  expect(inputs().some((x) => x.op === 'apply')).toBe(false)
  fireEvent.click(within(region).getByRole('button', { name: 'Plugin settings' }))
  const dialog = await screen.findByRole('dialog', { name: 'Plugins' })
  const mesh = (await within(dialog).findByRole('button', { name: 'Open Meshy' })) as HTMLButtonElement
  expect(mesh.disabled).toBe(true)
  expect(
    (within(dialog).getByRole('button', { name: 'Open ElevenLabs' }) as HTMLButtonElement).disabled,
  ).toBe(false)
  expect(within(dialog).getByText(/Ask to enable Meshy/)).toBeTruthy()
  expect(modelRequests()).toEqual([])
})
it('keeps a sensitive setup draft out of model, plugin and notebook requests', async () => {
  installMocks(true)
  render(<Portable />)
  const draft = await screen.findByLabelText('Message')
  const text = 'Configure ElevenLabs with API key example-only'
  fireEvent.change(draft, { target: { value: text } })
  expect((screen.getByRole('button', { name: 'Save note' }) as HTMLButtonElement).disabled).toBe(true)
  fireEvent.keyDown(draft, { key: 'Enter', ctrlKey: true })
  const { region } = await review(text)
  expect((draft as HTMLTextAreaElement).value).toBe('')
  expect(within(region).getByText(/Keep credentials out of chat/)).toBeTruthy()
  expect(inputs()).toEqual([])
  expect(JSON.stringify(invoke.mock.calls)).not.toContain('example-only')
  expect(modelRequests()).toEqual([])
})
it('opens the selected browser account only after review and never starts sign-in', async () => {
  installMocks(true)
  render(<Portable />)
  const { region } = await review('Configure ElevenLabs, Meshy and Suno')
  expect(inputs().filter((x) => x.op === 'plan')).toEqual([
    { op: 'plan', plugin: 'voice', action: 'configure', mode: 'write' },
    { op: 'plan', plugin: 'mesh', action: 'configure', mode: 'write' },
    { op: 'plan', plugin: 'suno', action: 'configure', mode: 'write' },
  ])
  expect(within(region).queryByRole('button', { name: 'Review Meshy account' })).toBeNull()
  expect(within(region).getByRole('button', { name: 'Review ElevenLabs account' })).toBeTruthy()
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'creative_account')).toBe(false)
  fireEvent.click(within(region).getByRole('button', { name: 'Review Suno account' }))
  const dialog = await screen.findByRole('dialog', { name: 'Plugins' })
  await within(dialog).findByRole('button', { name: 'Sign in with browser' })
  expect(within(dialog).getByRole('button', { name: 'Suno' }).getAttribute('aria-expanded')).toBe('true')
  expect(invoke.mock.calls.filter(([cmd]) => cmd === 'creative_account')).toEqual([
    ['creative_account', { request: { provider: 'suno', action: 'status' } }],
  ])
  expect(inputs().filter((x) => x.op === 'cancel')).toHaveLength(2)
  expect(inputs().some((x) => x.op === 'apply')).toBe(false)
  expect(modelRequests()).toEqual([])
})
it('offers a project file picker for a signed extension only after review', async () => {
  installMocks()
  render(<Portable />)
  const { region } = await review('Install an MCP extension')
  expect(inputs()).toEqual([{ op: 'plan', plugin: 'mcp', action: 'setup', mode: 'write' }])
  fireEvent.click(within(region).getByRole('button', { name: 'Approve set up' }))
  await screen.findByText('Reviewed mcp-1')
  expect(inputs()[1]).toEqual({ op: 'apply', ticket: 'mcp-1' })
  expect(modelRequests()).toEqual([])
})
it('looks up a named signed extension locally and sends only its package identifier', async () => {
  installMocks()
  render(<Portable />)
  await review('Verify the Paper Trail extension')
  expect(inputs()[0]).toEqual({ op: 'inventory' })
  expect(inputs()[1]).toEqual({
    op: 'plan',
    plugin: 'mcp',
    action: 'verify',
    mode: 'write',
    packageId: 'test.pack',
  })
  expect(modelRequests()).toEqual([])
})
