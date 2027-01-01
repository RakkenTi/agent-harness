// @vitest-environment jsdom
import React from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { render, screen, fireEvent, cleanup, waitFor, within, act } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { Composer } from '../src/Composer'
import { consumeCreativeAccount } from '../src/creativeAccountFocus'
import { emptyDraft, type Draft } from '../src/model'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => {
  cleanup()
  consumeCreativeAccount()
  vi.resetAllMocks()
})
const status = {
  installed: 'yes',
  enabled: 'yes',
  configured: 'no',
  connected: 'offline',
  verified: 'unverified',
}

type Input = {
  op: string
  ticket?: string
  plugin?: string
  action?: string
  mode?: string
  packageId?: string
}
const native = (behavior?: (input: Input) => unknown) => {
  let count = 0
  const calls: Input[] = []
  vi.mocked(invoke).mockImplementation(async (name, args: any) => {
    if (name !== 'plugin_setup') return undefined as never
    const input = args.input as Input
    calls.push(input)
    const use = behavior?.(input)
    if (use !== undefined) return (await use) as never
    if (input.op === 'plan') {
      const verify = input.action === 'verify'
      return {
        plugin: input.plugin,
        action: input.action,
        title: input.plugin,
        ticket: 'ticket' + ++count,
        expires: Date.now() + 300000,
        available: true,
        steps: ['Inspect existing settings.'],
        needsChange: !verify,
        requiresApproval: !verify,
        status,
      } as never
    }
    if (input.op === 'apply')
      return { summary: 'Reviewed locally.', status: { ...status, verified: 'checked' } } as never
    if (input.op === 'inventory') return { packages: [{ id: 'bound_1', name: 'Fixture Tools' }] } as never
    return { cancelled: true } as never
  })
  return calls
}
function setup(draft: Draft = emptyDraft()) {
  const send = vi.fn().mockResolvedValue(undefined)
  const report = vi.fn()
  const command = vi.fn()
  const ui = (permission = 3) => (
    <Composer
      trusted
      permission={permission}
      projectId="one"
      chatKey="chat"
      busy={false}
      stop={vi.fn()}
      report={report}
      choices={[]}
      command={command}
      draft={draft}
      send={send}
      onDraft={vi.fn()}
    />
  )
  const result = render(ui())
  return { ...result, send, report, command, ui }
}
function submit(text: string) {
  const box = screen.getByRole('textbox')
  fireEvent.change(box, { target: { value: text } })
  fireEvent.keyDown(box, { key: 'Enter' })
}
const card = () => screen.getByRole('region', { name: 'Local plugin setup' })
async function ready() {
  await waitFor(() => expect(card().getAttribute('aria-busy')).toBe('false'))
}
it('routes three independent account reviews only after a settings click, with no provider action', async () => {
  const destinations: Record<string, string> = { suno: 'suno', voice: 'elevenlabs', mesh: 'meshy' }
  const calls = native((input) => {
    if (input.op !== 'plan' || !input.plugin) return
    return {
      ...input,
      title: input.plugin,
      settings: 'creative-' + destinations[input.plugin],
      steps: ['Review browser sign-in in Creative tools.'],
      ticket: input.plugin,
      expires: Date.now() + 60_000,
      available: true,
      needsChange: false,
      requiresApproval: false,
      status,
    }
  })
  const { command, send } = setup()
  submit('Repair Suno, ElevenLabs and Meshy')
  await ready()
  expect(calls.filter((input) => input.op === 'plan').map((input) => input.plugin)).toEqual([
    'suno', 'voice', 'mesh',
  ])
  expect(calls.some((input) => input.op === 'apply')).toBe(false)
  expect(consumeCreativeAccount()).toBeUndefined()
  expect(command).not.toHaveBeenCalled()
  for (const provider of ['Suno', 'ElevenLabs', 'Meshy']) {
    fireEvent.click(within(card()).getByRole('button', { name: 'Review ' + provider + ' account' }))
    expect(command).toHaveBeenLastCalledWith('plugins')
    expect(consumeCreativeAccount()).toBe(provider.toLowerCase())
    expect(consumeCreativeAccount()).toBeUndefined()
  }
  expect(vi.mocked(invoke).mock.calls.every(([name]) => name === 'plugin_setup')).toBe(true)
  expect(send).not.toHaveBeenCalled()
})
it('routes an explicit key setup to the matching panel without forwarding typed values', async () => {
  native()
  const { command, send } = setup()
  submit('Configure ElevenLabs with API key EXAMPLE_ONLY')
  await ready()
  expect(vi.mocked(invoke).mock.calls).toEqual([])
  expect(send).not.toHaveBeenCalled()
  fireEvent.click(within(card()).getByRole('button', { name: 'Review ElevenLabs account' }))
  expect(command).toHaveBeenCalledWith('plugins')
  expect(consumeCreativeAccount()).toBe('elevenlabs')
  expect(document.body.textContent).not.toContain('EXAMPLE_ONLY')
})
it('proposes local changes without a provider, applies only one ticket, and refreshes remaining approvals', async () => {
  const calls = native()
  const { send, unmount } = setup()
  submit('Set up Godot and Blender for this project.')
  await ready()
  expect(calls).toEqual([
    { op: 'plan', plugin: 'godot', action: 'setup', mode: 'write' },
    { op: 'plan', plugin: 'blender', action: 'setup', mode: 'write' },
  ])
  expect(send).not.toHaveBeenCalled()
  const first = screen.getByRole('article', { name: 'Set up · godot' })
  const button = within(first).getByRole('button', { name: 'Continue to approval' })
  fireEvent.click(button)
  fireEvent.click(button)
  await ready()
  expect(calls.slice(2)).toEqual([
    { op: 'apply', ticket: 'ticket1' },
    { op: 'cancel', ticket: 'ticket2' },
    { op: 'plan', plugin: 'blender', action: 'setup', mode: 'write' },
  ])
  expect(within(first).getByText('checked')).toBeTruthy()
  expect(within(first).queryByText('Continue to approval')).toBeNull()
  expect(JSON.stringify(vi.mocked(invoke).mock.calls)).not.toContain('for this project')
  unmount()
  expect(calls.at(-1)).toEqual({ op: 'cancel', ticket: 'ticket3' })
})
it('limits a read-only request to local metadata and never automatically launches a tool', async () => {
  const calls = native()
  const { send } = setup({
    ...emptyDraft(),
    permission: 3,
    options: { mode: 'solo', priority: 'normal', effort: 'medium', access: 'read', route: 'auto', count: 1 },
  })
  submit('Repair Godot')
  await ready()
  expect(calls).toEqual([
    { op: 'plan', plugin: 'godot', action: 'verify', mode: 'read' },
    { op: 'apply', ticket: 'ticket1' },
  ])
  expect(within(card()).getByText(/Read only. I can check/)).toBeTruthy()
  expect(within(card()).queryByText('Continue to approval')).toBeNull()
  expect(send).not.toHaveBeenCalled()
})
it('requires a separate click for live verification and never sends unknown errors or credentials to chat', async () => {
  const calls = native((input) => {
    if (input.op === 'plan')
      return {
        plugin: 'blender',
        action: 'verify',
        title: 'Blender',
        ticket: 'check',
        expires: Date.now() + 10000,
        available: true,
        steps: ['Use a disposable project.'],
        needsChange: false,
        requiresApproval: true,
        status,
      }
    if (input.op === 'apply') throw Error('DO_NOT_DISPLAY')
  })
  const { send } = setup()
  submit('Verify the Blender plugin')
  await ready()
  expect(calls).toHaveLength(1)
  fireEvent.click(within(card()).getByText('Run verification'))
  await ready()
  expect(calls).toHaveLength(2)
  expect(card().textContent).toContain('No completion confirmed')
  expect(document.body.textContent).not.toContain('DO_NOT_DISPLAY')
  expect(within(card()).queryByText('Run verification')).toBeNull()
  expect(send).not.toHaveBeenCalled()
})
it('routes private setup to existing secure settings without sending the text to any native command', async () => {
  native()
  const { send, command } = setup()
  submit('Configure Open Cloud with API key PRIVATE_EXAMPLE')
  await ready()
  expect(vi.mocked(invoke).mock.calls).toEqual([])
  expect(send).not.toHaveBeenCalled()
  expect((screen.getByRole('textbox') as HTMLTextAreaElement).value).toBe('')
  expect(document.body.textContent).not.toContain('PRIVATE_EXAMPLE')
  fireEvent.click(within(card()).getByRole('button', { name: 'Open Cloud' }))
  expect(command).toHaveBeenCalledWith('roblox-cloud')
})
it('requests a package ID before planning for duplicate installed names', async () => {
  const calls = native((input) =>
    input.op === 'inventory'
      ? {
          packages: [
            { id: 'first', name: 'Fixture Tools' },
            { id: 'second', name: 'Fixture tools' },
          ],
        }
      : undefined,
  )
  const { send } = setup()
  submit('Enable Fixture Tools extension')
  await ready()
  expect(screen.getByText(/Several installed extensions/)).toBeTruthy()
  expect(calls).toEqual([{ op: 'inventory' }])
  expect(send).not.toHaveBeenCalled()
  submit('Enable second extension')
  await ready()
  expect(calls.at(-1)).toEqual({
    op: 'plan',
    plugin: 'mcp',
    action: 'enable',
    mode: 'write',
    packageId: 'second',
  })
})
it('uses inventory ids and preserves ordinary questions', async () => {
  const calls = native()
  const { send } = setup()
  submit('Enable Fixture Tools extension')
  await ready()
  expect(calls).toEqual([
    { op: 'inventory' },
    { op: 'plan', plugin: 'mcp', action: 'enable', mode: 'write', packageId: 'bound_1' },
  ])
  fireEvent.click(screen.getByText('Dismiss'))
  submit('How do I set up Godot?')
  await waitFor(() => expect(send).toHaveBeenCalledOnce())
})
it('rejects stale replies when access changes and discards the unused ticket', async () => {
  let finish!: (p: unknown) => void
  const calls = native((input) =>
    input.op === 'plan'
      ? new Promise((r) => {
          finish = r
        })
      : undefined,
  )
  const { ui, rerender, send } = setup()
  submit('Install Blender')
  expect(calls).toHaveLength(1)
  rerender(ui(4))
  await act(async () => finish({ ticket: 'old' }))
  expect(calls[1]).toEqual({ op: 'cancel', ticket: 'old' })
  expect(screen.queryByRole('region', { name: 'Local plugin setup' })).toBeNull()
  expect(send).not.toHaveBeenCalled()
  expect((screen.getByRole('textbox') as HTMLTextAreaElement).value).toBe('Install Blender')
})
it('a denied or expired plan never applies and stays local', async () => {
  const calls = native((input) =>
    input.op === 'plan'
      ? {
          plugin: input.plugin,
          action: input.action,
          title: input.plugin,
          steps: ['Review access.'],
          expires: Date.now() - 1,
          available: input.plugin === 'blender',
          ticket: input.plugin === 'blender' ? 'expired' : '',
          needsChange: true,
          requiresApproval: true,
          status,
        }
      : undefined,
  )
  const { send } = setup()
  submit('Set up Godot and Blender')
  await ready()
  expect(screen.getAllByText('Continue to approval')).toHaveLength(1)
  fireEvent.click(screen.getByText('Continue to approval'))
  await ready()
  expect(calls.some((c) => c.op === 'apply')).toBe(false)
  expect(card().textContent).toContain('expired')
  expect(send).not.toHaveBeenCalled()
})
