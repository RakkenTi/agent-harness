// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { Addons, ChatTools } from '../src/Addons'
import { Composer } from '../src/Composer'
import { PortableExtras } from '../src/PortableExtras'
import { emptyDraft } from '../src/model'
import { messageWorker } from '../src/composerState'
import type { Run } from '../src/model'

const ipc = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke: ipc }))
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
HTMLDialogElement.prototype.showModal = function () {
  this.open = true
}
HTMLDialogElement.prototype.close = function () {
  this.open = false
}
const scope = { project: 'example', permission: 3 }
const addon = {
  id: 'notes',
  name: 'Writing guide',
  version: '1.0.0',
  description: 'Outline and edit',
  digest: 'rev',
  signer: 'publisher',
  enabled: true,
  tools: [],
  grants: [],
  skill: '',
  limit: 10,
  used: 0,
  entries: [
    {
      id: 'outline',
      kind: 'prompt',
      title: 'Outline',
      body: 'Outline {{topic}}',
      variables: ['topic'],
    },
    { id: 'style', kind: 'skill', title: 'Style', body: '/clear', variables: [] },
  ],
}
const list = { items: [addon, { ...addon, id: 'disabled', enabled: false }] }
const headers = () => ({
  items: [{ ...addon, entries: addon.entries.map(({ id, title, kind }) => ({ id, title, kind })) }],
})
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
async function choose(index: number) {
  const el = (await screen.findByLabelText('Extension skills and prompts')) as HTMLSelectElement
  expect(el.options.length).toBe(3)
  fireEvent.change(el, { target: { value: el.options[index].value } })
  await screen.findByLabelText('Extension draft preview')
}
const topic = (value: string) =>
  fireEvent.change(screen.getByLabelText('topic'), { target: { value } })
const blocked = () =>
  (screen.getByRole('button', { name: 'Add to draft' }) as HTMLButtonElement).disabled

it('lists bundled text apart from executable tools without starting a server', async () => {
  ipc.mockResolvedValueOnce({ items: [addon] })
  render(<Addons {...scope} />)
  click('Offline MCP extensions')
  await screen.findByText('Skills and prompts · 2')
  expect(screen.getByText('Outline {{topic}}')).toBeTruthy()
  expect(screen.queryByText('Check tools')).toBeNull()
  expect(screen.queryByLabelText('Daily call limit')).toBeNull()
  expect(ipc.mock.calls).toEqual([['addons', { request: { ...scope, op: 'list' } }]])
})

it('saves only explicit project defaults, allows one-off edits and clears choices on request', async () => {
  const entry = { ...addon.entries[0], choices: { topic: ['Design', 'Testing'] } }
  const base = { ...addon, entries: [entry, addon.entries[1]] }
  const saved = {
    ...base,
    digest: 'next',
    entries: [{ ...entry, defaults: { topic: 'Testing' } }, addon.entries[1]],
  }
  ipc
    .mockResolvedValueOnce({ items: [base] })
    .mockResolvedValueOnce({ items: [saved] })
    .mockResolvedValueOnce({ items: [saved] })
    .mockResolvedValueOnce(saved.entries[0])
    .mockResolvedValueOnce({ items: [base] })
  const settings = render(<Addons {...scope} />)
  click('Offline MCP extensions')
  fireEvent.click(await screen.findByText('Skills and prompts · 2'))
  const field = () => screen.getByLabelText('Default topic') as HTMLSelectElement
  fireEvent.change(field(), { target: { value: 'Testing' } })
  expect(ipc).toHaveBeenCalledTimes(1)
  click('Save defaults')
  await waitFor(() =>
    expect(
      (screen.getByRole('button', { name: 'Save defaults' }) as HTMLButtonElement).disabled,
    ).toBe(true),
  )
  expect(ipc.mock.calls[1]).toEqual([
    'addons',
    {
      request: {
        ...scope,
        op: 'defaults',
        id: base.id,
        digest: 'rev',
        entry: 'outline',
        values: { topic: 'Testing' },
      },
    },
  ])
  const insert = vi.fn()
  const chat = render(<ChatTools {...scope} target={{ draftStamp: 1, insert }} />)
  await choose(1)
  expect((screen.getByLabelText('topic') as HTMLInputElement).value).toBe('Testing')
  topic('A different answer')
  expect(screen.getByLabelText('Extension draft preview').textContent).toContain(
    'A different answer',
  )
  expect(insert).not.toHaveBeenCalled()
  chat.unmount()
  expect(field().value).toBe('Testing')
  click('Clear selections')
  expect(ipc).toHaveBeenCalledTimes(4)
  click('Save defaults')
  await waitFor(() => expect(field().value).toBe(''))
  expect(ipc.mock.calls[4]).toEqual([
    'addons',
    {
      request: {
        ...scope,
        op: 'defaults',
        id: base.id,
        digest: 'next',
        entry: 'outline',
        values: {},
      },
    },
  ])
  settings.unmount()
})

it('previews literal fields locally and adds only verified text to the unsent desktop draft', async () => {
  const send = vi.fn(),
    command = vi.fn(),
    onDraft = vi.fn()
  const value = '<a>{{topic}}</a> /clear'
  ipc.mockImplementation(async (name, { request }) => {
    if (name === 'addons')
      return request.op === 'list'
        ? headers()
        : request.op === 'preview'
          ? addon.entries[0]
          : { text: 'Outline ' + value }
  })
  const ui = render(
    <Composer
      draft={{ ...emptyDraft(), text: 'Keep this' }}
      send={send}
      onDraft={onDraft}
      command={command}
      report={vi.fn()}
      choices={[]}
      busy={false}
      trusted
      stop={vi.fn()}
      attach={vi.fn()}
      projectId={scope.project}
      permission={scope.permission}
      chatKey="first"
    />,
  )
  click('Attach or reference')
  click('Local tools')
  await choose(1)
  expect(blocked()).toBe(true)
  topic('é'.repeat(513))
  expect(blocked()).toBe(true)
  topic('password=example')
  expect(blocked()).toBe(true)
  topic(value)
  const preview = screen.getByLabelText('Extension draft preview').textContent
  expect(preview).toBe('Extension prompt · notes/outline\nOutline ' + value)
  expect(ui.container.querySelector('.ah-addons a')).toBeNull()
  expect(ipc.mock.calls.filter(([name]) => name === 'addons')).toHaveLength(2)
  click('Add to draft')
  await waitFor(() => expect(onDraft.mock.calls.at(-1)?.[0].text).toBe('Keep this\n\n' + preview))
  expect(screen.queryByRole('listbox')).toBeNull()
  expect(ipc.mock.calls.filter(([name]) => name === 'addons')).toEqual([
    ['addons', { request: { ...scope, op: 'list', composer: true } }],
    [
      'addons',
      { request: { ...scope, op: 'preview', id: 'notes', digest: 'rev', entry: 'outline' } },
    ],
    [
      'addons',
      {
        request: {
          ...scope,
          op: 'render',
          id: 'notes',
          digest: 'rev',
          entry: 'outline',
          values: { topic: value },
        },
      },
    ],
  ])
  expect(send).not.toHaveBeenCalled()
  expect(command).not.toHaveBeenCalled()
})

it('adds a signed skill as labeled text in the portable draft without invoking slash commands', async () => {
  const append = vi.fn()
  ipc
    .mockResolvedValueOnce(headers())
    .mockResolvedValueOnce(addon.entries[1])
    .mockResolvedValueOnce({ text: '/clear' })
  render(<PortableExtras project="sample" chat="first" draft="" append={append} />)
  click('Local tools and feedback')
  click('Granted tools')
  await choose(2)
  click('Add to draft')
  await waitFor(() => expect(append).toHaveBeenCalledWith('Extension skill · notes/style\n/clear'))
  expect(ipc.mock.calls).toEqual([
    ['addons', { request: { project: 'sample', op: 'list', composer: true } }],
    [
      'addons',
      { request: { project: 'sample', op: 'preview', id: 'notes', digest: 'rev', entry: 'style' } },
    ],
    [
      'addons',
      {
        request: {
          project: 'sample',
          op: 'render',
          id: 'notes',
          digest: 'rev',
          entry: 'style',
          values: {},
        },
      },
    ],
  ])
})

it('rejects mismatched output, draft edits and late responses after leaving the conversation', async () => {
  const insert = vi.fn()
  let done!: (result: unknown) => void
  const defer = () =>
    new Promise((resolve) => {
      done = resolve
    })
  ipc
    .mockResolvedValueOnce(list)
    .mockResolvedValueOnce(addon.entries[1])
    .mockResolvedValueOnce({ text: 'Changed' })
    .mockImplementation(defer)
  const panel = (draftStamp: number) => <ChatTools {...scope} target={{ draftStamp, insert }} />
  const ui = render(panel(1))
  await choose(2)
  click('Add to draft')
  await screen.findByRole('alert')
  click('Add to draft')
  ui.rerender(panel(2))
  await act(async () => done({ text: '/clear' }))
  expect(screen.getByRole('alert').textContent).toContain('changed')
  click('Add to draft')
  ui.unmount()
  await act(async () => done({ text: '/clear' }))
  expect(insert).not.toHaveBeenCalled()
  expect(ipc).toHaveBeenCalledTimes(5)
})

it('filters draft headers locally and binds preview and insertion to the selected worker without sending its context', async () => {
  const send = vi.fn(),
    onDraft = vi.fn()
  const recipient = { task: 'chosen', chat: 'source', branch: 'main', write: true }
  const target = { ...recipient, stamp: 'assignment' }
  const run = {
    id: 'run',
    project: scope.project,
    chat: 'source',
    branch: 'main',
    status: 'working',
    objective: 'Hidden assignment text',
    permission: 3,
    editing: true,
  } as Run
  const catalog = { ...headers(), worker: { number: 2, role: 'implementer', stamp: 'assignment' } }
  ipc.mockImplementation(async (name, { request }) => {
    if (name !== 'addons') return
    if (request.op === 'list') return catalog
    if (request.op === 'preview') return addon.entries[1]
    throw 'The draft target changed.'
  })
  render(
    <Composer
      draft={messageWorker(emptyDraft(), true, scope.permission, 'chosen')}
      onDraft={onDraft}
      send={send}
      report={vi.fn()}
      choices={[]}
      command={vi.fn()}
      busy
      trusted
      stop={vi.fn()}
      attach={vi.fn()}
      projectId={scope.project}
      permission={scope.permission}
      chatKey="source"
      currentRun={run}
    />,
  )
  click('Attach or reference')
  click('Local tools')
  await screen.findByText(/Draft target · Worker 2 · implementer/)
  const calls = () => ipc.mock.calls.filter(([name]) => name === 'addons')
  const filter = screen.getByLabelText('Filter extension drafts')
  fireEvent.change(filter, { target: { value: 'unlisted' } })
  expect(screen.getByText(/No matching extension drafts/)).toBeTruthy()
  fireEvent.change(filter, { target: { value: 'skill style' } })
  const picker = screen.getByLabelText('Extension skills and prompts') as HTMLSelectElement
  expect(picker.options.length).toBe(2)
  expect(calls()).toEqual([
    ['addons', { request: { ...scope, op: 'list', composer: true, recipient } }],
  ])
  fireEvent.change(picker, { target: { value: picker.options[1].value } })
  await screen.findByLabelText('Extension draft preview')
  expect(screen.getByText(/bytes in draft/)).toBeTruthy()
  expect(screen.getByText('publisher')).toBeTruthy()
  click('Add to draft')
  await screen.findByText('The draft target changed.')
  const selected = { ...scope, id: 'notes', digest: 'rev', entry: 'style', recipient: target }
  expect(calls().slice(1)).toEqual([
    ['addons', { request: { ...selected, op: 'preview' } }],
    ['addons', { request: { ...selected, op: 'render', values: {} } }],
  ])
  expect(send).not.toHaveBeenCalled()
  expect(onDraft.mock.calls.some(([d]) => d.text.includes('/clear'))).toBe(false)
})

it('refuses a missing recipient record or mismatched preview and never sends a worker target with a local tool call', async () => {
  const insert = vi.fn()
  const worker = { task: 'chosen', chat: 'c', branch: 'b', write: true }
  const active = {
    ...headers().items[0],
    tools: [{ id: 'check', name: 'Check' }],
    grants: ['check'],
  }
  const catalog = { items: [active], worker: { role: 'assistant', number: 1, stamp: 'revision' } }
  ipc
    .mockResolvedValueOnce(headers())
    .mockResolvedValueOnce(catalog)
    .mockResolvedValueOnce(addon.entries[1])
    .mockResolvedValueOnce({ ...catalog, text: 'result' })
  render(<ChatTools {...scope} target={{ worker, insert, draftStamp: 1 }} />)
  await screen.findByText(/Recheck the selected worker/)
  expect(screen.queryByLabelText('Extension skills and prompts')).toBeNull()
  click('Refresh tools')
  const picker = (await screen.findByLabelText('Extension skills and prompts')) as HTMLSelectElement
  fireEvent.change(picker, { target: { value: picker.options[1].value } })
  await screen.findByText(/selected entry changed/)
  expect(screen.queryByLabelText('Extension draft preview')).toBeNull()
  const tools = screen.getByLabelText('Project tool') as HTMLSelectElement
  fireEvent.change(tools, { target: { value: tools.options[1].value } })
  fireEvent.change(screen.getByLabelText('Tool input'), { target: { value: 'Fixture' } })
  click('Review tool call')
  await screen.findByText('result')
  expect(ipc.mock.calls.at(-1)).toEqual([
    'addons',
    {
      request: {
        ...scope,
        id: 'notes',
        digest: 'rev',
        composer: true,
        op: 'call',
        operation: expect.any(String),
        tool: 'check',
        text: 'Fixture',
      },
    },
  ])
  expect(insert).not.toHaveBeenCalled()
})
