// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeAll, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'
import { PortableBoard } from '../src/PortableBoard'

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

const scope = { project: 'local', chat: 'notes' }
const messages = [
  { id: 4, role: 'note', text: 'Local feedback', at: 1 },
  { id: 5, role: 'user', text: 'User request', at: 2 },
  { id: 6, role: 'assistant', text: 'Generated answer', at: 3 },
]
const props = {
  ...scope,
  chats: [{ id: 'notes', project: 'local' }],
  messages,
  draft: '',
  append: vi.fn(),
  openChat: vi.fn(),
}
const card = {
  ...scope,
  id: 'abc',
  title: 'Test lighting',
  version: 2,
  body: '',
  dependencies: [] as string[],
  history: [],
  source: 'manual',
  status: 'review',
  run: '',
  draft: '',
  decision: '',
  reference: '',
}
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const change = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })

it('inspects only the linked authored message and blocks approval until it is verified', async () => {
  const old = {
    ...scope,
    messages: [
      { id: 1, role: 'note', text: 'Earlier note' },
      { id: 2, role: 'user', text: 'Other text' },
    ],
  }
  invoke
    .mockResolvedValueOnce([{ ...card, source: 'message', reference: '1', sourceVersion: 1 }])
    .mockResolvedValueOnce({ ...old, project: 'unrelated' })
    .mockResolvedValueOnce(old)
  render(<PortableBoard {...props} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Inspect Test lighting' }))
  const approve = screen.getByRole('button', { name: 'Approve' }) as HTMLButtonElement
  expect(approve.disabled).toBe(true)
  click('Load linked message')
  await screen.findByRole('alert')
  expect(screen.queryByText('Earlier note')).toBeNull()
  expect(approve.disabled).toBe(true)
  click('Load linked message')
  await screen.findByText('Earlier note')
  expect(screen.queryByText('Other text')).toBeNull()
  expect(approve.disabled).toBe(false)
  expect(invoke).toHaveBeenLastCalledWith('portable_snapshot', { chat: 'notes', before: 2 })
})

it('opens the notebook board on demand and appends a revision to the existing draft without sending', async () => {
  invoke.mockImplementation(async (command) => {
    if (command === 'portable_snapshot')
      return {
        ...scope,
        messages,
        older: false,
        projects: [{ id: 'local', folder: '' }],
        chats: [{ id: 'notes', project: 'local', title: 'Notebook' }],
      }
    if (command === 'portable_board') return [card]
    throw new Error(command)
  })
  render(<Portable />)
  await screen.findByLabelText('Message')
  change('Message', 'Keep my draft')
  expect(invoke).toHaveBeenCalledTimes(1)
  click('Board')
  fireEvent.click(await screen.findByRole('button', { name: 'Inspect Test lighting' }))
  click('Prepare revision draft')
  click('Add to composer')
  const draft = (screen.getByLabelText('Message') as HTMLTextAreaElement).value
  expect(draft.startsWith('Keep my draft\n\n')).toBe(true)
  expect(draft).toContain('Test lighting')
  expect(screen.queryByRole('dialog')).toBeNull()
  expect(invoke.mock.calls.map(([cmd]) => cmd)).toEqual(['portable_snapshot', 'portable_board'])
})

it('offers only supported sources and imports notes and requests by reference, without model answers', async () => {
  invoke.mockResolvedValue([])
  render(<PortableBoard {...props} />)
  await screen.findByLabelText('Import tasks')
  expect(screen.queryByText('Unfinished runs')).toBeNull()
  expect(screen.queryByText('Linked records')).toBeNull()
  change('Import tasks', 'message')
  expect(screen.queryByText('Generated answer')).toBeNull()
  fireEvent.click(screen.getByLabelText(/Local feedback/))
  fireEvent.click(screen.getByLabelText(/User request/))
  click('Import 2')
  await screen.findByRole('status')
  expect(invoke).toHaveBeenLastCalledWith('portable_board', {
    ...scope,
    change: {
      items: [5, 4].map((id) => ({
        op: 'create',
        source: 'message',
        reference: String(id),
        sourceVersion: id,
      })),
    },
  })
  expect(invoke).toHaveBeenCalledTimes(2)
})

it('keeps checkpoint names on failure, reloads saved state and exports only the local card', async () => {
  invoke
    .mockRejectedValueOnce(new Error('Reopen the folder.'))
    .mockResolvedValueOnce([card])
    .mockRejectedValueOnce(new Error('Storage unavailable'))
    .mockResolvedValueOnce([{ ...card, version: 3, draft: 'Private feedback' }])
  render(<PortableBoard {...props} />)
  await screen.findByText('Reopen the folder.')
  click('Try again')
  fireEvent.click(await screen.findByRole('button', { name: 'Inspect Test lighting' }))
  click('Checkpoints · 0')
  change('Checkpoint name', 'Clean')
  click('Save checkpoint')
  await screen.findByText('Storage unavailable')
  expect((screen.getByLabelText('Checkpoint name') as HTMLInputElement).value).toBe('Clean')
  click('Save checkpoint')
  await screen.findByText('Checkpoint saved.')
  expect(invoke).toHaveBeenLastCalledWith('portable_board', {
    ...scope,
    change: { items: [{ op: 'checkpoint', entry: 'abc', version: 2, checkpointName: 'Clean' }] },
  })
  click('Export')
  const text = (screen.getByLabelText('Markdown export') as HTMLTextAreaElement).value
  expect(text).toContain('agent-board:abc:3')
  expect(text).not.toContain('Private feedback')
  expect(text).not.toContain('Local feedback')
  expect(invoke).toHaveBeenCalledTimes(4)
})

it('reloads a mixed review and appends only ready requests with their saved notes', async () => {
  const append = vi.fn()
  const approved = { ...card, title: 'Background', id: 'keep' }
  const pending = { ...card, title: 'Final pass', id: 'later', dependencies: [card.id] }
  const earlier = [card, approved, pending]
  const updated = earlier.map((c, i) => {
    const complete = i === 1
    const status = complete ? 'complete' : 'backlog'
    return {
      ...c,
      status,
      version: 3,
      decision: complete ? 'approve' : 'incomplete',
      history: [
        {
          at: 1,
          batch: 'same',
          version: 3,
          from: 'review',
          to: status,
          op: complete ? 'approve' : 'revise',
          note: ['Soften highlights', 'Keep existing look', 'Check final pass'][i],
        },
      ],
    }
  })
  invoke
    .mockResolvedValueOnce(earlier)
    .mockResolvedValueOnce(updated)
    .mockResolvedValueOnce(updated)
  const first = render(<PortableBoard {...props} append={append} />)
  await screen.findByRole('button', { name: 'Select Review' })
  click('Select Review')
  click('Decide individually')
  change('Decision for Background', 'approve')
  change('Feedback for Background', 'Keep existing look')
  change('Decision for Test lighting', 'revise')
  change('Feedback for Test lighting', 'Soften highlights')
  change('Decision for Final pass', 'revise')
  change('Feedback for Final pass', 'Check final pass')
  click('Save decisions · 3')
  await screen.findByText('Revision requests · 2')
  expect(invoke).toHaveBeenLastCalledWith('portable_board', {
    ...scope,
    change: {
      items: [
        { op: 'revise', entry: card.id, version: 2, note: 'Soften highlights' },
        { op: 'approve', entry: approved.id, version: 2, note: 'Keep existing look' },
        { op: 'revise', entry: pending.id, version: 2, note: 'Check final pass' },
      ],
    },
  })
  expect(append).not.toHaveBeenCalled()
  first.unmount()
  render(<PortableBoard {...props} draft="Existing draft" append={append} />)
  fireEvent.click(await screen.findByText('Revision requests · 2'))
  click('Select ready revisions · 1')
  click('Prepare revision draft')
  click('Add to composer')
  const text = append.mock.calls[0][0]
  expect(text.startsWith('Existing draft\n\n')).toBe(true)
  expect(text).toContain('Soften highlights')
  expect(text).not.toMatch(/Final pass|Check final pass|Background|Keep existing look/)
  expect(invoke.mock.calls.map(([command]) => command)).toEqual(Array(3).fill('portable_board'))
})

it('rejects oversized UTF-8 draft appends and uses the shared Markdown review import', async () => {
  invoke.mockResolvedValue([card])
  render(<PortableBoard {...props} draft={'三'.repeat(5450)} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Inspect Test lighting' }))
  click('Prepare revision draft')
  expect((screen.getByText('Add to composer') as HTMLButtonElement).disabled).toBe(true)
  change('Import tasks', 'checklist')
  change('Paste a checklist', '- [x] Follow up')
  click('Import 1')
  await waitFor(() =>
    expect(invoke).toHaveBeenLastCalledWith('portable_board', {
      ...scope,
      change: {
        items: [{ op: 'create', source: 'checklist', checked: true, title: 'Follow up', body: '' }],
      },
    }),
  )
})

const folder = { project: 'editor', chat: 'one' }
const work = { ...card, ...folder, draft: 'Keep the contrast', at: 2 }
const second = { ...work, id: 'def', title: 'Update notes', draft: 'Use concise copy', at: 1 }
function workspace(cards: (typeof work)[], view = {}) {
  invoke.mockImplementation(async (command, args) => {
    if (command === 'portable_snapshot')
      return {
        ...folder,
        messages,
        older: false,
        projects: [{ id: 'editor', folder: '/example' }],
        chats: [{ id: 'one', project: 'editor', title: 'Example' }],
        ...view,
      }
    if (command === 'portable_board' && args.change === null) return cards
    if (command === 'portable_file') return { text: 'Original', baseline: args.path }
    if (command === 'providers' && args.request.op === 'get')
      return {
        revision: 4,
        policy: {
          enabled: true,
          teams: [{ id: 'docs', name: 'Docs', roles: [], workers: [] }],
          order: [],
          overrides: [],
        },
        preset: [],
        lanes: [],
        recent: [],
      }
    if (command === 'portable_stage') return false
    throw Error(command)
  })
  render(<Portable />)
}
async function draftSelection() {
  fireEvent.click(await screen.findByRole('button', { name: 'Board' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Select Review' }))
  click('Prepare revision draft')
}
it('keeps chat text and current assignments, separates review notes and explicitly reuses the selected team without running', async () => {
  workspace([work, second])
  await screen.findByLabelText('Message')
  change('Message', 'Original unsent request')
  click('Team and fallback')
  await screen.findByLabelText('Team preset')
  change('Team preset', 'docs')
  click('Changes')
  change('Project file 1', 'pending.txt')
  await draftSelection()
  fireEvent.click(screen.getByLabelText(/Reuse this chat/))
  click('Prepare file assignments')
  expect((screen.getByLabelText('Project file 1') as HTMLInputElement).value).toBe('pending.txt')
  const [a, b] = screen.getAllByLabelText('Worker instruction') as HTMLTextAreaElement[]
  expect(a.value).toContain(work.draft)
  expect(a.value).not.toContain(second.draft)
  expect(b.value).toContain(second.draft)
  expect(b.value).not.toContain(work.draft)
  expect(screen.getByRole('button', { name: 'Worker 2 routing · Team' })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Worker 3 routing · Team' })).toBeTruthy()
  expect(invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    'portable_snapshot',
    'providers',
    'portable_board',
  ])
  click('Conversation')
  expect((screen.getByLabelText('Message') as HTMLTextAreaElement).value).toBe(
    'Original unsent request',
  )
  await draftSelection()
  click('Prepare file assignments')
  expect(await screen.findByText(/already has an assignment/)).toBeTruthy()
})
it('keeps edited feedback across file changes, rechecks ancestors and excludes local board metadata from the approval request', async () => {
  const prerequisite = { ...second, status: 'complete', decision: 'approve' }
  const cards = [{ ...work, dependencies: [second.id] }, prerequisite]
  workspace(cards)
  await draftSelection()
  click('Prepare file assignments')
  change('Worker instruction', 'Edited')
  change('Project file 1', 'a.md')
  click('Load file')
  await screen.findByLabelText('Method')
  click('Reset file')
  change('Project file 1', 'b.md')
  click('Load file')
  await screen.findByLabelText('Method')
  click('Approve 1 worker request…')
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('portable_stage', {
      chat: 'one',
      tasks: [
        { path: 'b.md', baseline: 'b.md', content: null, instruction: 'Edited', contains: '' },
      ],
    }),
  )
  prerequisite.version++
  click('Approve 1 worker request…')
  await screen.findByText(/or a prerequisite changed/)
  expect(invoke.mock.calls.filter(([cmd]) => cmd === 'portable_stage')).toHaveLength(1)
  expect((screen.getByLabelText('Worker instruction') as HTMLTextAreaElement).value).toBe('Edited')
  click('Remove assignment 1')
  expect(screen.queryByLabelText('Worker instruction')).toBeNull()
})
it('blocks oversized instructions and leaves saved recovery work alone', async () => {
  workspace([{ ...work, draft: '三'.repeat(1400) }])
  await draftSelection()
  expect((screen.getByText('Prepare file assignments') as HTMLButtonElement).disabled).toBe(true)
  cleanup()
  workspace([work], { recovery: { digest: 'kept', assignments: [] } })
  await draftSelection()
  expect(screen.queryByText('Prepare file assignments')).toBeNull()
  expect(invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    'portable_snapshot',
    'portable_board',
    'portable_snapshot',
    'portable_board',
  ])
})
