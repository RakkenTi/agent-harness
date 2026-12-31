// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeAll, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'
import PortableKnowledge from '../src/PortableKnowledge'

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
  vi.clearAllMocks()
  invoke.mockReset()
})

const scope = { project: 'demo', chat: 'thread' }
const props = { ...scope, name: 'Sample', close: vi.fn() }
const source = {
  id: 'guide',
  digest: 'current',
  kind: 'guide',
  title: 'Architecture',
  body: 'Build from source',
  source: 'docs/architecture.md',
  sourceDigest: 'file hash',
  line: 3,
  at: 1,
  pinned: false,
  revision: 1,
  freshness: 'current',
  edited: false,
}
const guide = {
  items: [source],
  checkedAt: 1,
  tools: { 'Node.js': true, Python: false },
  skills: ['.agents/skills'],
  partial: false,
  history: [
    {
      kind: 'decision',
      id: 'item',
      title: 'Keep existing layout',
      version: 2,
      decision: 'approve',
    },
    { kind: 'failure', id: 46, at: 2 },
  ],
}
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const change = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
const openEntry = async () => fireEvent.click(await screen.findByText('Architecture'))

it('opens the local guide without asking a model and keeps the composer draft intact', async () => {
  const view = {
    ...scope,
    projects: [{ id: scope.project, folder: '/workspace/Sample' }],
    chats: [{ ...scope, id: scope.chat, title: 'Start' }],
    messages: [],
    older: false,
  }
  invoke.mockImplementation(async (cmd: string) =>
    cmd === 'portable_snapshot' ? view : cmd === 'portable_knowledge' ? guide : undefined,
  )
  render(<Portable />)
  await screen.findByText('Read the local project guide')
  const input = screen.getByPlaceholderText(/Write a local note/)
  fireEvent.change(input, { target: { value: 'Draft question' } })
  click('Read the local project guide')
  await openEntry()
  expect(invoke).toHaveBeenCalledWith('portable_knowledge', {
    request: { ...scope, op: 'refresh' },
  })
  expect(screen.getByText('Build from source')).toBeTruthy()
  click('Close')
  expect((input as HTMLTextAreaElement).value).toBe('Draft question')
  expect(
    invoke.mock.calls.find(([cmd]) =>
      ['portable_ask', 'portable_stage', 'portable_note'].includes(cmd),
    ),
  ).toBeUndefined()
})

it('distinguishes detection and confidence, searches by source and compares an edited entry', async () => {
  const changed = { ...source, edited: true, freshness: 'changed', latest: 'Updated guide' }
  invoke
    .mockResolvedValueOnce({ ...guide, partial: true, items: [changed] })
    .mockResolvedValueOnce(guide)
  render(<PortableKnowledge {...props} />)
  await screen.findByText(/Partial results/)
  fireEvent.click(screen.getByText('Tools & skills'))
  expect(screen.getByText('Executable found')).toBeTruthy()
  expect(screen.getByText('No executable detected')).toBeTruthy()
  expect(screen.getByText(/\.agents\/skills/)).toBeTruthy()
  fireEvent.click(screen.getByText('Decisions & stopped requests in this chat'))
  expect(screen.getByText(/Board revision 2/)).toBeTruthy()
  expect(screen.getByText(/Message 46/)).toBeTruthy()
  change('Filter knowledge', 'changed')
  change('Search project knowledge', 'README')
  expect(screen.getByText('No matching entries.')).toBeTruthy()
  change('Search project knowledge', 'Docs/')
  await openEntry()
  fireEvent.click(screen.getByText('Compare current source'))
  expect(screen.getByText('Updated guide')).toBeTruthy()
  fireEvent.click(screen.getByText('Source details'))
  expect(screen.getByText(/Line 3/)).toBeTruthy()
  click('Restore source')
  expect(invoke).toHaveBeenCalledTimes(1)
  click('Replace edits')
  await screen.findByText('No matching entries.')
  expect(invoke).toHaveBeenLastCalledWith('portable_knowledge', {
    request: { ...scope, op: 'restore', id: 'guide', digest: 'current' },
  })
})

it('checks UTF-8 byte lengths, preserves a draft on close and saves only local note fields', async () => {
  const note = {
    ...source,
    id: 'new',
    kind: 'note',
    title: 'Fix',
    body: 'Retry once',
    source: undefined,
    pinned: true,
    freshness: 'manual',
  }
  invoke.mockResolvedValueOnce(guide).mockResolvedValueOnce({ ...guide, items: [note, source] })
  render(<PortableKnowledge {...props} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Add note' }))
  change('Title', 'é'.repeat(51))
  change('Details', 'Retry once')
  expect((screen.getByRole('button', { name: 'Save note' }) as HTMLButtonElement).disabled).toBe(
    true,
  )
  change('Title', 'Fix')
  click('Close')
  expect(props.close).not.toHaveBeenCalled()
  click('Keep editing')
  fireEvent.click(screen.getByLabelText('Pin to top'))
  click('Save note')
  await screen.findByText('Retry once')
  expect(invoke).toHaveBeenLastCalledWith('portable_knowledge', {
    request: { ...scope, op: 'save', title: 'Fix', body: 'Retry once', pinned: true },
  })
})

it('rejects stale saves without losing draft text and blocks resubmission against changed data', async () => {
  invoke
    .mockResolvedValueOnce(guide)
    .mockRejectedValueOnce('Source changed')
    .mockResolvedValueOnce({ ...guide, items: [{ ...source, digest: 'updated' }] })
  render(<PortableKnowledge {...props} />)
  await openEntry()
  click('Edit')
  change('Details', 'My changes')
  click('Save changes')
  await screen.findByRole('alert')
  expect(screen.getByDisplayValue('My changes')).toBeTruthy()
  click('Retry refresh')
  await screen.findByText(/The entry or source changed/)
  expect((screen.getByRole('button', { name: 'Save changes' }) as HTMLButtonElement).disabled).toBe(
    true,
  )
  click('Cancel')
  click('Discard draft')
  expect(screen.getByText('Build from source')).toBeTruthy()
})

it('rechecks revision on pin and removal, and clears cached entries on access failure', async () => {
  invoke
    .mockResolvedValueOnce(guide)
    .mockResolvedValueOnce({ ...guide, items: [{ ...source, pinned: true, digest: 'pinned' }] })
    .mockRejectedValueOnce('Reopen the original folder.')
  render(<PortableKnowledge {...props} />)
  await openEntry()
  click('Pin')
  await screen.findByRole('button', { name: 'Unpin' })
  expect(invoke).toHaveBeenLastCalledWith('portable_knowledge', {
    request: { ...scope, op: 'pin', id: 'guide', digest: 'current', pinned: true },
  })
  click('Remove')
  click('Confirm removal')
  await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('Reopen'))
  expect(invoke).toHaveBeenLastCalledWith('portable_knowledge', {
    request: { ...scope, op: 'remove', id: 'guide', digest: 'pinned' },
  })
  expect(screen.queryByText('Architecture')).toBeNull()
})
