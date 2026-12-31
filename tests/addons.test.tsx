// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { Addons, ChatTools } from '../src/Addons'
import { toolTable } from '../src/addons/ToolReport'
import { previewDocument } from '../src/addons/InlinePreview'
import { connectReview } from '../src/addons/reviewBridge'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
const pkg = {
  id: 'sample',
  name: 'Sample formatter',
  version: '1.2.0',
  digest: 'rev1',
  signer: 'publisher-id',
  description: 'Formats a paragraph.',
  skill: '<em>Untrusted instructions</em>',
  tools: [
    { id: 'format', name: 'Format' },
    { id: 'count', name: 'Count' },
  ],
  enabled: false,
  grants: [] as string[],
  limit: 3,
  used: 1,
  previous: '1.1.0',
}
const active = { ...pkg, enabled: true, grants: ['format'] }
const typed = {
  ...active,
  tools: [
    {
      id: 'format',
      name: 'Format',
      description: 'Prepare title cards',
      fieldCount: 4,
      reviewApp: true,
    },
  ],
}
const typedForm = {
  tool: 'format',
  digest: 'rev1',
  defaults: { style: 'Brief' },
  inputs: [
    { id: 'title', label: 'Title', control: { kind: 'text', bytes: 10 } },
    { id: 'style', label: 'Style', control: { kind: 'choice', options: ['Long', 'Brief'] } },
    { id: 'copies', label: 'Copies', control: { kind: 'integer', minimum: 1, maximum: 3 } },
    { id: 'numbered', label: 'Numbered', control: { kind: 'boolean' } },
  ],
}
const scope = { project: 'demo', permission: 4 }
const list = ['addons', { request: { ...scope, op: 'list' } }]
const compactList = ['addons', { request: { ...scope, op: 'list', composer: true } }]
const request = (op: string, digest = 'rev1', extra: object = {}) => [
  'addons',
  {
    request: {
      ...scope,
      op,
      id: 'sample',
      digest,
      ...(['check', 'call'].includes(op) ? { operation: expect.any(String) } : {}),
      ...extra,
    },
  },
]
const btn = (name: string | RegExp) => screen.getByRole('button', { name })
const click = (name: string | RegExp) => fireEvent.click(btn(name))
const disabled = (name: string) => (btn(name) as HTMLButtonElement).disabled
const fill = (name: string, value: string) =>
  fireEvent.change(screen.getByLabelText(name), { target: { value } })
async function mount(item = pkg) {
  ipc.mockResolvedValueOnce({ items: [item] })
  const ui = render(<Addons {...scope} />)
  expect(ipc).not.toHaveBeenCalled()
  click('Offline MCP extensions')
  await screen.findByText('Sample formatter')
  expect(ipc.mock.calls).toEqual([list])
  return ui
}
it('fetches signed fields only on selection and sends typed values on an explicit chat call', async () => {
  ipc
    .mockResolvedValueOnce({ items: [typed] })
    .mockResolvedValueOnce(typedForm)
    .mockResolvedValueOnce({
      items: [{ ...typed, digest: 'after', used: 2 }],
      text: 'Form output',
      reviewApp: { digest: 'after', tool: 'format' },
    })
  render(<ChatTools {...scope} />)
  const picker = (await screen.findByLabelText('Project tool')) as HTMLSelectElement
  fill('Filter tools', 'title cards')
  expect(picker.options.length).toBe(2)
  expect(ipc.mock.calls).toEqual([compactList])
  fill('Project tool', picker.options[1].value)
  expect(((await screen.findByLabelText('Style')) as HTMLSelectElement).value).toBe('Brief')
  expect(screen.queryByText('Save selected choices')).toBeNull()
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  fill('Title', 'A')
  fill('Copies', '2')
  expect(disabled('Review tool call')).toBe(true)
  fill('Numbered', 'false')
  expect(disabled('Review tool call')).toBe(false)
  fill('Copies', '4')
  expect(disabled('Review tool call')).toBe(true)
  fill('Copies', '2')
  fill('Title', 'é'.repeat(6))
  expect(disabled('Review tool call')).toBe(true)
  fill('Title', 'secret=x')
  expect(disabled('Review tool call')).toBe(true)
  fill('Title', 'Example')
  fireEvent.click(screen.getByRole('checkbox', { name: /Request the local review app/ }))
  click('Review tool call')
  await screen.findByText('Form output')
  expect(screen.getByText('Open review app')).toBeTruthy()
  expect(ipc.mock.calls).toEqual([
    compactList,
    request('toolForm', 'rev1', { tool: 'format' }),
    request('call', 'rev1', {
      composer: true,
      tool: 'format',
      reviewApp: true,
      arguments: { title: 'Example', style: 'Brief', copies: 2, numbered: false },
    }),
  ])
})
it('saves only signed choices in project settings without persisting freeform fields or spending calls', async () => {
  ipc
    .mockResolvedValueOnce({ items: [typed] })
    .mockResolvedValueOnce(typedForm)
    .mockResolvedValueOnce({ items: [{ ...typed, digest: 'saved' }] })
    .mockResolvedValueOnce({ ...typedForm, digest: 'saved', defaults: { style: 'Long' } })
    .mockResolvedValueOnce({ items: [{ ...typed, digest: 'cleared' }] })
    .mockResolvedValueOnce({ ...typedForm, digest: 'cleared', defaults: null })
  render(<Addons {...scope} />)
  click('Offline MCP extensions')
  await screen.findByLabelText('Title')
  fill('Title', 'One-off')
  fill('Style', 'Long')
  fill('Numbered', 'false')
  fill('Copies', '2')
  click('Save selected choices')
  await waitFor(() =>
    expect((screen.getByLabelText('Title') as HTMLTextAreaElement).value).toBe(''),
  )
  expect((screen.getByLabelText('Style') as HTMLSelectElement).value).toBe('Long')
  click('Clear saved choices')
  await waitFor(() => expect((screen.getByLabelText('Style') as HTMLSelectElement).value).toBe(''))
  expect(ipc.mock.calls).toEqual([
    list,
    request('toolForm', 'rev1', { tool: 'format' }),
    request('toolDefaults', 'rev1', { tool: 'format', values: { style: 'Long' } }),
    request('toolForm', 'saved', { tool: 'format' }),
    request('toolDefaults', 'saved', { tool: 'format', values: {} }),
    request('toolForm', 'cleared', { tool: 'format' }),
  ])
})
it('rejects a stale signed form and never falls back to raw text', async () => {
  ipc
    .mockResolvedValueOnce({ items: [typed] })
    .mockResolvedValueOnce({ ...typedForm, digest: 'stale' })
  render(<Addons {...scope} />)
  click('Offline MCP extensions')
  await screen.findByText(/Could not verify this input form/)
  expect(screen.queryByLabelText('Title')).toBeNull()
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  expect(screen.queryByText('Review tool call')).toBeNull()
  expect(ipc.mock.calls).toEqual([list, request('toolForm', 'rev1', { tool: 'format' })])
})
it('uses the native signed package picker only on request and omits Windows permissions on portable', async () => {
  ipc.mockResolvedValueOnce({ items: [] }).mockResolvedValueOnce({ items: [pkg] })
  render(<Addons project="portable" />)
  click('Offline MCP extensions')
  await screen.findByText(/No extensions installed/)
  click('Install or update')
  await screen.findByText(pkg.name)
  expect(screen.getByText(pkg.signer)).toBeTruthy()
  expect(screen.getByText(pkg.skill)).toBeTruthy()
  expect(document.querySelector('.ah-addons em')).toBeNull()
  expect(disabled('Check tools')).toBe(true)
  expect(disabled('Grant tool access')).toBe(true)
  expect(ipc.mock.calls).toEqual(
    ['list', 'install'].map((op) => ['addons', { request: { project: 'portable', op } }]),
  )
})
it('explains permission revocation and requires separate tool grants after enabling again', async () => {
  const revoked = { ...pkg, revoked: true }
  await mount(revoked)
  expect(screen.getByRole('status').textContent).toContain('grants were cleared')
  expect(disabled('Grant tool access')).toBe(true)
  ipc.mockResolvedValueOnce({ items: [{ ...pkg, digest: 'rev2', enabled: true }] })
  click('Enable for this project')
  await screen.findByText('Disable and clear grants')
  expect(screen.queryByText(/grants were cleared/)).toBeNull()
  expect(disabled('Grant tool access')).toBe(false)
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  expect(ipc.mock.calls).toEqual([list, request('enable')])
})
const review = {
  id: active.id,
  digest: active.digest,
  name: active.name,
  from: active.version,
  to: '2.0.0',
  pinned: active.signer,
  signer: active.signer,
  before: 'any',
  platform: 'windows-x86_64',
  api: 1,
  executableChanged: true,
  added: ['new_tool'],
  toolsChanged: ['format'],
  toolDefaultsCleared: ['format'],
  removed: ['count'],
  tools: [
    { id: 'new_tool', name: '<b>New</b>' },
    { ...typed.tools[0], inputs: typedForm.inputs },
  ],
  entriesChanged: ['intro'],
  entriesRemoved: ['check'],
  defaultsCleared: ['intro'],
  grantsCleared: ['format'],
  blockers: [],
  ticket: 'single-use',
}
it('compares a selected update without changing access and submits only the bound review ticket for approval', async () => {
  const ui = await mount(active)
  ipc.mockResolvedValueOnce({ items: [active], review }).mockResolvedValueOnce({
    items: [{ ...pkg, version: '2.0.0', previous: pkg.version, digest: 'new' }],
  })
  click('Check local update')
  await screen.findByText(/Update available/)
  expect(screen.getByText('Added tools')).toBeTruthy()
  expect(screen.getByText('Changed tools')).toBeTruthy()
  expect(screen.getByText('Saved tool choices cleared')).toBeTruthy()
  expect(screen.getByText(/Style \(choice\), Copies \(integer\)/)).toBeTruthy()
  expect(screen.getByText('Removed tools')).toBeTruthy()
  expect(screen.getByText('Grants cleared')).toBeTruthy()
  expect(screen.getByText('Draft defaults cleared')).toBeTruthy()
  expect(screen.getByText(/publisher matches/)).toBeTruthy()
  expect(ui.container.querySelector('.ah-update b')).toBeNull()
  expect(ipc.mock.calls).toEqual([list, request('compare')])
  click('Review update approval')
  await screen.findByText('v2.0.0 · Disabled')
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  expect(ipc.mock.calls).toEqual([
    list,
    request('compare'),
    request('update', 'rev1', { ticket: 'single-use' }),
  ])
})
it('prevents mismatched publisher updates from the install path and discards eligible reviews without losing input', async () => {
  await mount(active)
  fill('Tool input', 'Unsaved input')
  ipc
    .mockResolvedValueOnce({
      items: [active],
      review: { ...review, ticket: undefined, signer: 'different', blockers: ['Wrong publisher.'] },
    })
    .mockResolvedValueOnce({ items: [active], review })
    .mockResolvedValueOnce({ items: [active] })
  click('Install or update')
  await screen.findByText('Wrong publisher.')
  expect(screen.queryByRole('button', { name: 'Review update approval' })).toBeNull()
  click('Dismiss review')
  click('Check local update')
  await screen.findByText(/Update available/)
  click('Dismiss review')
  await screen.findByText('Disable and clear grants')
  expect((screen.getByLabelText('Tool input') as HTMLTextAreaElement).value).toBe('Unsaved input')
  expect(ipc.mock.calls).toEqual([
    list,
    ['addons', { request: { ...scope, op: 'install' } }],
    request('compare'),
    request('discard', 'rev1', { ticket: 'single-use' }),
  ])
})
it('refuses stale reviews and never repeats a declined native update', async () => {
  await mount(active)
  ipc
    .mockResolvedValueOnce({ items: [active], review: { ...review, digest: 'wrong' } })
    .mockResolvedValueOnce({ items: [active], review })
    .mockRejectedValueOnce('Extension operation cancelled.')
  click('Check local update')
  await screen.findByText(/This extension changed/)
  expect(screen.queryByText('Review update approval')).toBeNull()
  click('Check local update')
  await screen.findByText(/Update available/)
  click('Review update approval')
  await screen.findByText('Extension operation cancelled.')
  expect(screen.queryByText('Review update approval')).toBeNull()
  expect(screen.getByLabelText('Tool input')).toBeTruthy()
  expect(ipc).toHaveBeenCalledTimes(4)
})
it('binds checks, grants and revocation to the current revision and exact tool without running one automatically', async () => {
  await mount()
  const enabled = { ...pkg, enabled: true, digest: 'rev2' }
  const granted = { ...enabled, grants: ['count'], digest: 'rev3' }
  ipc
    .mockResolvedValueOnce({ items: [enabled] })
    .mockResolvedValueOnce({ items: [enabled], message: 'Tools verified.' })
    .mockResolvedValueOnce({ items: [granted] })
    .mockResolvedValueOnce({ items: [{ ...enabled, digest: 'rev4' }] })
    .mockResolvedValueOnce({ items: [pkg] })
  click('Enable for this project')
  await screen.findByText('Disable and clear grants')
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  click('Check tools')
  await screen.findByText('Tools verified.')
  fill('Declared tool', 'count')
  click('Grant tool access')
  await screen.findByLabelText('Tool input')
  click('Revoke tool access')
  await screen.findByText('Grant tool access')
  click('Disable and clear grants')
  await screen.findByText('Enable for this project')
  expect(ipc.mock.calls).toEqual([
    list,
    request('enable'),
    request('check', 'rev2'),
    request('grant', 'rev2', { tool: 'count' }),
    request('revoke', 'rev3', { tool: 'count' }),
    request('disable', 'rev4'),
  ])
})
it('shows the actual last connection check only for its verified settings revision', async () => {
  await mount(active)
  const check = { verified: true, count: 2, elapsedMs: 43, protocol: '2025-11-25', digest: 'rev1' }
  ipc
    .mockResolvedValueOnce({ items: [active], check })
    .mockResolvedValueOnce({ items: [{ ...active, digest: 'rev2' }] })
    .mockRejectedValueOnce('The server did not negotiate a supported version.')
    .mockResolvedValueOnce({ items: [{ ...active, digest: 'rev2' }] })
  click('Check tools')
  await screen.findByText(/MCP 2025-11-25 · 2 verified tools · 43 ms/)
  click('Refresh list')
  await waitFor(() => expect(screen.queryByText(/verified tools/)).toBeNull())
  click('Check tools')
  expect((await screen.findByRole('alert')).textContent).toContain('negotiate')
  expect(ipc.mock.calls).toEqual([list, request('check'), list, request('check', 'rev2'), list])
})
it('shows project quarantine and requires recovery and separate enablement without replay', async () => {
  const quarantined = {
    ...pkg,
    quarantined: true,
    runtime: { failures: 3, quarantines: 1, lastFailure: 1000 },
  }
  await mount(quarantined)
  expect(screen.getByText(/This project · 1 installed · 1 with failures/)).toBeTruthy()
  expect(disabled('Enable for this project')).toBe(true)
  expect(screen.queryByText('Check tools')).toBeNull()
  ipc.mockResolvedValueOnce({
    items: [
      { ...pkg, digest: 'recovered', runtime: { failures: 0, quarantines: 1, lastFailure: 1000 } },
    ],
  })
  click('Verify and clear quarantine')
  await screen.findByText(/0 consecutive failures · 1 quarantines/)
  expect(disabled('Enable for this project')).toBe(false)
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  expect(ipc.mock.calls).toEqual([list, request('recover')])
})
it('suspends project execution without touching other scopes or granting tools', async () => {
  await mount(active)
  ipc
    .mockResolvedValueOnce({ items: [{ ...active, digest: 'paused' }], safeMode: true })
    .mockResolvedValueOnce({ items: [{ ...active, digest: 'resumed' }] })
  click('Enter project safe mode')
  await screen.findByText('Leave project safe mode')
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  expect(disabled('Check local update')).toBe(true)
  expect(disabled('Disable and clear grants')).toBe(false)
  click('Leave project safe mode')
  await screen.findByLabelText('Tool input')
  expect(ipc.mock.calls).toEqual([
    list,
    ...['pause', 'resume'].map((op) => ['addons', { request: { ...scope, op } }]),
  ])
})
it('distinguishes global safe mode while leaving signed access revocation available', async () => {
  ipc.mockResolvedValueOnce({ items: [active] })
  render(<Addons {...scope} globalSafe />)
  click('Offline MCP extensions')
  await screen.findByText(/Global safe mode is on/)
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  expect(screen.queryByText('Leave project safe mode')).toBeNull()
  expect(disabled('Install or update')).toBe(true)
  expect(disabled('Check package health')).toBe(true)
  expect(disabled('Disable and clear grants')).toBe(false)
  expect(ipc.mock.calls).toEqual([list])
})
it('can stop the exact pending session then refreshes usage without replaying its input', async () => {
  await mount(active)
  let stop!: (error: string) => void
  ipc
    .mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          stop = reject
        }),
    )
    .mockResolvedValueOnce({ stopping: true })
    .mockResolvedValueOnce({ items: [{ ...active, digest: 'stopped', used: 2 }] })
  fill('Tool input', 'Stop me')
  click('Review tool call')
  const operation = (ipc.mock.calls[1][1] as { request: { operation: string } }).request.operation
  click('Stop extension operation')
  await act(async () => stop('Extension operation stopped.'))
  expect((await screen.findByRole('alert')).textContent).toContain('stopped')
  expect(screen.queryByText('Stop extension operation')).toBeNull()
  expect(ipc.mock.calls).toEqual([
    list,
    request('call', 'rev1', { tool: 'format', text: 'Stop me' }),
    ['addons', { request: { ...scope, id: 'sample', op: 'cancel', operation } }],
    list,
  ])
})
const health = {
  id: pkg.id,
  digest: pkg.digest,
  current: 'verified',
  rollback: 'verified',
  api: 1,
  platform: 'any',
}
it('checks disabled text packages without starting a server and expires the result after a revision change', async () => {
  const text = { ...pkg, tools: [] }
  await mount(text)
  ipc
    .mockResolvedValueOnce({ items: [text], health })
    .mockResolvedValueOnce({ items: [{ ...text, digest: 'changed' }] })
  click('Check package health')
  await screen.findByText(/Installed package verified · API 1 · any/)
  expect(screen.getByText(/Package verified · Backup verified/)).toBeTruthy()
  expect(screen.getByText('Rollback copy verified · 1.1.0')).toBeTruthy()
  expect(screen.queryByText('Check tools')).toBeNull()
  click('Refresh list')
  await waitFor(() => expect(screen.queryByText(/Installed package verified/)).toBeNull())
  expect(screen.getByText(/Package not checked · Backup not checked/)).toBeTruthy()
  expect(ipc.mock.calls).toEqual([list, request('health'), list])
})
it('keeps cleanup available when the package is damaged and distinguishes a lost rollback copy', async () => {
  await mount()
  ipc
    .mockResolvedValueOnce({ items: [pkg], health: { ...health, rollback: 'missing' } })
    .mockResolvedValueOnce({ items: [pkg], health: { ...health, current: 'invalid' } })
  click('Check package health')
  await screen.findByText(/Rollback copy missing/)
  expect(disabled('Roll back')).toBe(true)
  expect(disabled('Enable for this project')).toBe(false)
  click('Check package health')
  await screen.findByText(/could not be verified/)
  expect(disabled('Roll back')).toBe(true)
  expect(disabled('Enable for this project')).toBe(true)
  expect(disabled('Remove')).toBe(false)
  expect(screen.queryByText('Grant tool access')).toBeNull()
  expect(ipc.mock.calls).toEqual([list, request('health'), request('health')])
})
it('requires explicit project reset confirmation and preserves the daily allowance and rollback', async () => {
  await mount(active)
  click('Reset access and defaults')
  click('Cancel')
  expect(ipc.mock.calls).toEqual([list])
  ipc.mockResolvedValueOnce({ items: [{ ...pkg, digest: 'changed' }] })
  click('Reset access and defaults')
  expect(screen.getByText(/daily limits and recorded usage will stay/)).toBeTruthy()
  click('Confirm reset')
  await screen.findByText('Enable for this project')
  expect(screen.getByText(/1 of 3 calls used today/)).toBeTruthy()
  expect(disabled('Roll back')).toBe(false)
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  expect(ipc.mock.calls).toEqual([list, request('reset')])
})
it('requires per-call approval and an exact response revision for the interactive review app', async () => {
  const declared = { ...active, tools: [{ ...active.tools[0], reviewApp: true }] }
  await mount(declared)
  const ask = () =>
    screen.getByRole('checkbox', { name: /Request the local review app/ }) as HTMLInputElement
  const result = {
    items: [{ ...declared, used: 2, digest: 'next' }],
    text: 'Report',
    reviewApp: { digest: 'next', tool: 'format' },
  }
  expect(ask().checked).toBe(false)
  ipc
    .mockResolvedValueOnce(result)
    .mockResolvedValueOnce({ items: [{ ...declared, digest: 'fresh' }] })
    .mockResolvedValueOnce({
      ...result,
      text: 'Fallback',
      reviewApp: { digest: 'stale', tool: 'format' },
    })
  fireEvent.click(ask())
  fill('Tool input', 'Approved text')
  click('Review tool call')
  await screen.findByText('Report')
  expect(ask().checked).toBe(false)
  expect(document.querySelector('iframe')).toBeNull()
  click('Open review app')
  expect(screen.getByTitle('Isolated MCP review app').getAttribute('sandbox')).toBe('allow-scripts')
  expect(ipc.mock.calls).toEqual([
    list,
    request('call', 'rev1', { tool: 'format', text: 'Approved text', reviewApp: true }),
  ])
  click('Refresh list')
  await screen.findByText(/Review app unavailable/)
  expect(document.querySelector('iframe')).toBeNull()
  fireEvent.click(ask())
  fill('Tool input', 'New input')
  click('Review tool call')
  await screen.findByText('Fallback')
  expect(screen.queryByText('Open review app')).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(4)
})
it('binds an interactive panel to the approved tool, visible layout and exact result fields', async () => {
  const panel = {
    title: 'Compare items',
    version: 1,
    columns: ['Title', 'Count'],
    views: [{ kind: 'compare', label: 'Compare', heading: 'Title', fields: ['Count'] }],
  }
  const declared = {
    ...active,
    tools: [{ ...active.tools[0], reviewApp: true, panelTitle: panel.title }],
  }
  await mount(declared)
  const call = (next: string, columns: string[]) => {
    ipc.mockResolvedValueOnce({
      items: [{ ...declared, used: 2, digest: next }],
      text: next,
      table: {
        columns,
        rows: [
          ['One', 1],
          ['Two', 2],
        ],
      },
      reviewApp: { digest: next, tool: 'format', panel },
    })
    fireEvent.click(screen.getByRole('checkbox', { name: /Request the local review app/ }))
    fill('Tool input', 'Approved text')
    click('Review tool call')
  }
  expect(screen.getByText(/Signed layout · Compare items/)).toBeTruthy()
  call('Wrong fields', ['Title', 'Other'])
  await screen.findByText(/Review app unavailable/)
  expect(screen.queryByText('Open review app')).toBeNull()
  call('Correct fields', panel.columns)
  await screen.findByRole('button', { name: 'Open review app' })
  click('Open review app')
  expect(screen.getByTitle('Isolated MCP review app').getAttribute('sandbox')).toBe('allow-scripts')
  click('Dismiss output')
  expect(document.querySelector('iframe')).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(3)
})
it('accepts a single ordered handshake from the exact opaque proxy and ignores ungranted RPC', () => {
  const frame = document.createElement('iframe')
  document.body.append(frame)
  const ready = vi.fn()
  const session = connectReview(frame, { text: 'Output', input: 'Input' }, ready, vi.fn())
  const target = frame.contentWindow!
  const post = vi.spyOn(target, 'postMessage').mockImplementation(() => {})
  const message = (
    method: string,
    extra: object = {},
    origin = 'null',
    source: Window = target,
  ) => {
    window.dispatchEvent(
      new MessageEvent('message', { origin, source, data: { jsonrpc: '2.0', method, ...extra } }),
    )
  }
  try {
    const init = {
      id: 1,
      params: { protocolVersion: '2026-01-26', appInfo: { name: 'offline-review' } },
    }
    const proxy = 'ui/notifications/sandbox-proxy-ready'
    message(proxy, {}, 'null', window)
    message(proxy, {}, 'https://invalid.example')
    message('ui/initialize', init)
    message('ui/notifications/initialized')
    expect(post).not.toHaveBeenCalled()
    message(proxy)
    message('ui/initialize', init)
    message('ui/notifications/initialized')
    message('ui/notifications/initialized')
    for (const method of [
      'tools/call',
      'resources/read',
      'ui/open-link',
      'ui/message',
      'ui/update-model-context',
      'sampling/createMessage',
    ])
      message(method, { id: 5 })
    expect(post.mock.calls.map(([m]) => m.method || m.id)).toEqual([
      'ui/notifications/sandbox-resource-ready',
      1,
      'ui/notifications/tool-input',
      'ui/notifications/tool-result',
    ])
    expect(post.mock.calls[1][0].result.hostCapabilities.serverTools).toBeUndefined()
    expect(post.mock.calls[2][0].params.arguments.text).toBe('Input')
    expect(post.mock.calls[3][0].params.content[0].text).toBe('Output')
    message('ui/notifications/size-changed', { params: { height: 50000 } })
    expect(frame.style.height).toBe('440px')
    expect(ready).toHaveBeenCalledTimes(1)
    expect(ipc).not.toHaveBeenCalled()
    const done = vi.fn()
    session.close(done)
    message('', { id: 2, result: {} })
    expect(done).toHaveBeenCalledTimes(1)
    message(proxy)
    expect(post).toHaveBeenCalledTimes(5)
  } finally {
    session.dispose()
    post.mockRestore()
    frame.remove()
  }
})
it('opens approved static resources only on request and removes the isolated frame on dismissal', async () => {
  await mount(active)
  const inline = {
    blocks: [
      ['h1', 'Summary'],
      ['p', '<button>Action</button> & text'],
      ['pre', 'Detailed output'],
    ],
  }
  ipc.mockResolvedValueOnce({
    items: [{ ...active, digest: 'next', used: 2 }],
    text: 'Plain fallback',
    inline,
  })
  fill('Tool input', 'Fixture')
  click('Review tool call')
  await screen.findByText('Plain fallback')
  expect(document.querySelector('iframe')).toBeNull()
  click('Open isolated preview')
  const frame = screen.getByTitle('Isolated extension preview') as HTMLIFrameElement
  expect(frame.getAttribute('sandbox')).toBe('')
  expect(frame.getAttribute('referrerpolicy')).toBe('no-referrer')
  expect(frame.hasAttribute('src')).toBe(false)
  expect(frame.srcdoc).toContain("default-src 'none'")
  expect(frame.srcdoc).toContain("script-src 'none'")
  expect(frame.srcdoc).toContain("connect-src 'none'")
  expect(frame.srcdoc).toContain("form-action 'none'")
  expect(frame.srcdoc).toContain('<h1>Summary</h1>')
  expect(frame.srcdoc).toContain('&lt;button&gt;Action&lt;/button&gt; &amp; text')
  expect(frame.srcdoc).not.toMatch(/<button|<script|<a |<form|<iframe|ipc:|https?:/i)
  click('Close isolated preview')
  expect(document.querySelector('iframe')).toBeNull()
  click('Open isolated preview')
  click('Dismiss output')
  expect(document.querySelector('iframe')).toBeNull()
  expect(ipc.mock.calls).toEqual([
    list,
    request('call', 'rev1', { tool: 'format', text: 'Fixture' }),
  ])
})
it('keeps plain text when an inline view cannot be displayed, without fetching anything', async () => {
  const identity = (s: string) => s
  for (const blocks of [
    [],
    [['form', 'input']],
    [['p', 'text', 'attr']],
    [['p', 'é'.repeat(1025)]],
    Array(41).fill(['p', 'hello']),
    Array(20).fill(['p', 'x'.repeat(1024)]),
    [['p', { url: 'remote' }]],
  ])
    expect(previewDocument({ blocks }, identity)).toBeUndefined()
  expect(previewDocument({ blocks: [['p', 'text']], action: 'request' }, identity)).toBeUndefined()
  expect(previewDocument({ blocks: [['p', 'secret']] }, () => '[redacted]')).toBeUndefined()
  await mount(active)
  ipc.mockResolvedValueOnce({
    items: [active],
    text: 'Fallback available',
    inline: { unsupported: true },
  })
  fill('Tool input', 'Fixture')
  click('Review tool call')
  await screen.findByText('Fallback available')
  expect(screen.getByText(/Embedded view unavailable/)).toBeTruthy()
  expect(screen.queryByText('Open isolated preview')).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(2)
})
it('keeps approved numeric results local across filters, chart values and table switching', async () => {
  await mount(active)
  const table = {
    columns: ['Location', 'Change', 'Count'],
    rows: [
      ['<iframe src="ignored"/>', -2, 0],
      ['Alpha', 6, 0],
      ['Delta', 0, 0],
    ],
  }
  ipc.mockResolvedValueOnce({
    items: [{ ...active, used: 2, digest: 'next' }],
    text: 'Three rows',
    table,
  })
  fill('Tool input', 'Fixture')
  click('Review tool call')
  await screen.findByText('Three rows')
  expect(screen.getAllByRole('row')).toHaveLength(4)
  click('Chart')
  expect(document.querySelector('.ah-report iframe')).toBeNull()
  expect(screen.getByText('<iframe src="ignored"/>')).toBeTruthy()
  const bars = () =>
    Array.from(document.querySelectorAll<HTMLElement>('.ah-report .ah-bar')).map((bar) => [
      bar.style.left,
      bar.style.width,
    ])
  expect(bars()).toEqual([
    ['0%', '25%'],
    ['25%', '75%'],
    ['25%', '0%'],
  ])
  fill('Find in tool results', 'alpha')
  expect(bars()).toEqual([['25%', '75%']])
  fill('Chart value', '1')
  expect(screen.getByText('All values are zero')).toBeTruthy()
  expect(bars()).toEqual([['0%', '0%']])
  fill('Find in tool results', 'unmatched')
  expect(screen.getByText('No matching rows')).toBeTruthy()
  click('Table')
  fill('Find in tool results', 'delta')
  expect(screen.getAllByRole('row')).toHaveLength(2)
  click('Dismiss output')
  expect(screen.queryByRole('table')).toBeNull()
  expect(ipc.mock.calls).toEqual([
    list,
    request('call', 'rev1', { tool: 'format', text: 'Fixture' }),
  ])
})
it('declines unsupported structured data and never charts ambiguous labels or numeric-looking strings', async () => {
  for (const data of [
    { columns: ['Name'], rows: Array(101).fill(['item']) },
    { columns: ['Name'], rows: [['é'.repeat(257)]] },
    { columns: ['Name'], rows: [['a']], action: 'approve' },
    { columns: ['Count'], rows: [[Number.MAX_SAFE_INTEGER + 1]] },
    { columns: ['Count'], rows: [[{ command: 'run' }]] },
    { columns: ['Count'], rows: [[2.5]] },
    { columns: ['Name', 'name'], rows: [['a', 'b']] },
    { columns: ['Name'], rows: Array(70).fill(['x'.repeat(500)]) },
  ])
    expect(toolTable(data, (s) => s)).toBeUndefined()
  await mount(active)
  ipc
    .mockResolvedValueOnce({
      items: [active],
      text: 'Summary',
      table: {
        columns: ['Name', 'Count'],
        rows: [
          ['Same', 1],
          ['Same', 2],
        ],
      },
    })
    .mockResolvedValueOnce({
      items: [active],
      text: 'Text values',
      table: {
        columns: ['Name', 'Count'],
        rows: [
          ['First', '1'],
          ['Second', '2'],
        ],
      },
    })
  for (const text of ['Summary', 'Text values']) {
    fill('Tool input', 'Test')
    click('Review tool call')
    await screen.findByText(text)
    expect(screen.queryByRole('button', { name: 'Chart' })).toBeNull()
    expect(screen.getByRole('table')).toBeTruthy()
  }
})
it('blocks empty, unsafe or oversized input, suppresses double submits and treats changed-revision output as inert text', async () => {
  const ui = await mount(active)
  expect(disabled('Review tool call')).toBe(true)
  fill('Tool input', 'é'.repeat(4097))
  expect(disabled('Review tool call')).toBe(true)
  fill('Tool input', 'password=example')
  expect(screen.getByRole('alert').textContent).toContain('credentials')
  expect(disabled('Review tool call')).toBe(true)
  fill('Tool input', 'Sample paragraph.')
  expect(ipc).toHaveBeenCalledTimes(1)
  let done!: (reply: unknown) => void
  ipc.mockReturnValueOnce(
    new Promise((resolve) => {
      done = resolve
    }),
  )
  click('Review tool call')
  click('Review tool call')
  const result = '<a href="invalid">Do not follow</a>'
  await act(async () => done({ items: [{ ...active, digest: 'rev2', used: 2 }], text: result }))
  expect(screen.getByText('Untrusted tool output')).toBeTruthy()
  expect(screen.getByText(result)).toBeTruthy()
  expect(ui.container.querySelector('a')).toBeNull()
  expect(screen.getByText(/2 of 3 calls/)).toBeTruthy()
  expect((screen.getByLabelText('Tool input') as HTMLTextAreaElement).value).toBe('')
  expect(ipc.mock.calls).toEqual([
    list,
    request('call', 'rev1', { tool: 'format', text: 'Sample paragraph.' }),
  ])
  fill('Declared tool', 'count')
  expect(screen.queryByText(result)).toBeNull()
  expect(screen.queryByLabelText('Tool input')).toBeNull()
})
it('enforces daily call limits and only unlocks after a returned limit change', async () => {
  await mount({ ...active, used: 3 })
  expect(screen.getByText('Daily limit reached.')).toBeTruthy()
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  for (const bad of ['0', '3.5', '101']) {
    fill('Daily call limit', bad)
    expect(disabled('Save limit')).toBe(true)
  }
  ipc.mockResolvedValueOnce({ items: [{ ...active, used: 3, limit: 100, digest: 'rev2' }] })
  fill('Daily call limit', '100')
  click('Save limit')
  await screen.findByLabelText('Tool input')
  expect(ipc.mock.calls).toEqual([list, request('limit', 'rev1', { limit: 100 })])
})
const scopedTools = {
  ...active,
  grants: ['format', 'count'],
  tools: [
    { ...active.tools[0], usage: { used: 1, limit: 1, remaining: 0 } },
    { ...active.tools[1], usage: { used: 0, limit: null, remaining: 2 } },
  ],
}
it('changes only the selected tool budget after approval and never resets shared usage or grants', async () => {
  await mount(scopedTools)
  expect(screen.getByText(/This tool reached its daily limit/)).toBeTruthy()
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  fireEvent.click(screen.getByText('Set a separate limit for Format'))
  for (const value of ['', '0', '1', '2.5', '101']) {
    fill('Daily tool limit', value)
    expect(disabled('Save tool limit')).toBe(true)
  }
  const updated = {
    ...scopedTools,
    digest: 'rev2',
    tools: [
      { ...active.tools[0], usage: { used: 1, limit: 5, remaining: 2 } },
      scopedTools.tools[1],
    ],
  }
  const shared = {
    ...updated,
    digest: 'rev3',
    tools: [
      { ...active.tools[0], usage: { used: 1, limit: null, remaining: 2 } },
      scopedTools.tools[1],
    ],
  }
  ipc
    .mockRejectedValueOnce('Extension operation cancelled.')
    .mockResolvedValueOnce({ items: [updated] })
    .mockResolvedValueOnce({ items: [shared] })
  fill('Daily tool limit', '5')
  click('Save tool limit')
  await screen.findByRole('alert')
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  click('Save tool limit')
  await screen.findByLabelText('Tool input')
  expect(screen.getByText(/1 recorded today · Tool limit 5 · 2 remaining/)).toBeTruthy()
  fill('Tool input', 'Unsaved text')
  click('Use shared limit only')
  await screen.findByText(/1 recorded today · Shared limit only · 2 remaining/)
  expect((screen.getByLabelText('Tool input') as HTMLTextAreaElement).value).toBe('Unsaved text')
  expect(screen.getByText(/1 of 3 calls used today/)).toBeTruthy()
  expect(ipc.mock.calls).toEqual([
    list,
    request('toolLimit', 'rev1', { tool: 'format', limit: 5 }),
    request('toolLimit', 'rev1', { tool: 'format', limit: 5 }),
    request('clearToolLimit', 'rev2', { tool: 'format' }),
  ])
})
it('blocks only the exhausted tool in chat and shows remaining calls after an approved call', async () => {
  const counted = {
    ...scopedTools,
    digest: 'rev2',
    used: 2,
    tools: [
      scopedTools.tools[0],
      { ...active.tools[1], usage: { used: 1, limit: null, remaining: 1 } },
    ],
  }
  ipc
    .mockResolvedValueOnce({ items: [scopedTools] })
    .mockResolvedValueOnce({ items: [counted], text: 'Answer' })
  render(<ChatTools {...scope} />)
  const picker = (await screen.findByLabelText('Project tool')) as HTMLSelectElement
  expect(picker.options[1].textContent).toContain('Daily limit reached')
  fill('Project tool', picker.options[1].value)
  expect(screen.getByText(/This tool reached its daily limit/)).toBeTruthy()
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  expect(screen.queryByLabelText('Daily tool limit')).toBeNull()
  fill('Project tool', picker.options[2].value)
  fill('Tool input', 'Synthetic fixture')
  click('Review tool call')
  await screen.findByText('Answer')
  expect(screen.getByText(/1 recorded today · Shared limit only · 1 remaining/)).toBeTruthy()
  expect(ipc.mock.calls).toEqual([
    compactList,
    request('call', 'rev1', { composer: true, tool: 'count', text: 'Synthetic fixture' }),
  ])
})
it('explains inherited legacy charges and reloads both limits after a failure without retrying', async () => {
  const prior = {
    ...scopedTools,
    unassigned: 1,
    tools: [{ ...active.tools[0], usage: { used: 0, limit: 2, remaining: 1 } }],
  }
  await mount(prior)
  expect(screen.getByText(/Earlier calls without tool records \(1\)/)).toBeTruthy()
  ipc.mockRejectedValueOnce('Tool failed.').mockResolvedValueOnce({
    items: [
      {
        ...prior,
        used: 2,
        digest: 'rev2',
        tools: [{ ...active.tools[0], usage: { used: 1, limit: 2, remaining: 0 } }],
      },
    ],
  })
  fill('Tool input', 'Fixture')
  click('Review tool call')
  await screen.findByRole('alert')
  expect(screen.getByText(/1 recorded today · Tool limit 2 · 0 remaining/)).toBeTruthy()
  expect(screen.queryByLabelText('Tool input')).toBeNull()
  expect(ipc.mock.calls).toEqual([
    list,
    request('call', 'rev1', { tool: 'format', text: 'Fixture' }),
    list,
  ])
})
it('requires explicit confirmation and refreshes identity on rollback or removal', async () => {
  await mount(active)
  click('Roll back')
  click('Cancel')
  expect(ipc).toHaveBeenCalledTimes(1)
  ipc
    .mockResolvedValueOnce({
      items: [{ ...pkg, version: '1.1.0', digest: 'rev2', previous: undefined }],
    })
    .mockResolvedValueOnce({ items: [] })
  click('Roll back')
  click('Confirm rollback')
  await screen.findByText('Enable for this project')
  expect(screen.queryByText('Roll back')).toBeNull()
  click('Remove')
  expect(screen.getByText(/Reinstalling today keeps recorded calls/)).toBeTruthy()
  click('Confirm removal')
  await screen.findByText(/No extensions installed/)
  expect(ipc.mock.calls).toEqual([list, request('rollback'), request('remove', 'rev2')])
})
it('does not retry failed calls and keeps old output out of a new permission scope', async () => {
  const ui = await mount(active)
  ipc
    .mockRejectedValueOnce('Tool failed.')
    .mockResolvedValueOnce({ items: [{ ...active, digest: 'rev2', used: 2 }] })
  fill('Tool input', 'Test text')
  click('Review tool call')
  await screen.findByRole('alert')
  await screen.findByText(/2 of 3 calls/)
  expect(ipc.mock.calls).toEqual([
    list,
    request('call', 'rev1', { tool: 'format', text: 'Test text' }),
    list,
  ])
  let done!: (reply: unknown) => void
  ipc.mockReturnValueOnce(
    new Promise((resolve) => {
      done = resolve
    }),
  )
  click('Review tool call')
  ui.rerender(<Addons project={scope.project} permission={5} />)
  await act(async () => done({ items: [active], text: 'Prior result' }))
  expect(screen.queryByText('Prior result')).toBeNull()
  expect(screen.queryByText(pkg.name)).toBeNull()
  await waitFor(() => expect(ipc).toHaveBeenCalledTimes(4))
})

it('shows only explicitly granted project tools and inert filterable data without invoking any model', async () => {
  const listed = { ...active, name: 'Offline checker' }
  const result = {
    items: [{ ...listed, used: 2, digest: 'rev4' }],
    text: 'Found two rows.',
    table: {
      columns: ['Metric', 'Count'],
      rows: [
        ['<a href="file">mark</a>', 1],
        ['Available', 2],
      ],
    },
  }
  ipc.mockResolvedValueOnce({ items: [pkg, listed] }).mockResolvedValueOnce(result)
  const ui = render(<ChatTools {...scope} />)
  const tool = (await screen.findByLabelText('Project tool')) as HTMLSelectElement
  expect(tool.options.length).toBe(2)
  fill('Filter tools', 'sample count')
  expect(tool.options.length).toBe(1)
  expect(screen.getByText(/No matching granted tools/)).toBeTruthy()
  fill('Filter tools', 'format sample')
  expect(tool.options.length).toBe(2)
  expect(screen.queryByText('Grant tool access')).toBeNull()
  expect(screen.queryByText('Install or update')).toBeNull()
  expect(ipc.mock.calls).toEqual([compactList])
  fireEvent.change(tool, { target: { value: tool.options[1].value } })
  fill('Tool input', 'Synthetic example')
  click('Review tool call')
  await screen.findByText('Found two rows.')
  expect(screen.getAllByRole('row')).toHaveLength(3)
  expect(ui.container.querySelector('a')).toBeNull()
  fill('Find in tool results', 'avail')
  expect(screen.getAllByRole('row')).toHaveLength(2)
  expect(ipc.mock.calls).toEqual([
    compactList,
    request('call', 'rev1', { composer: true, tool: 'format', text: 'Synthetic example' }),
  ])
  ui.rerender(<ChatTools key="other" project="elsewhere" permission={1} />)
  expect(screen.queryByText('Found two rows.')).toBeNull()
})
