// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Context } from '../src/App'
import { Board } from '../src/Board'
import { BoardDrafts } from '../src/BoardDrafts'
import { checklist, markdown, previewImport, revisionText, type Card } from '../src/boardModel'

afterEach(cleanup)
const make = (title: string, props: Partial<Card> = {}): Card => ({
  project: 'p',
  chat: 'c',
  id: title,
  title,
  body: '',
  version: 1,
  status: 'review',
  source: 'manual',
  reference: '',
  sourceVersion: 0,
  run: '',
  draft: '',
  decision: '',
  dependencies: [],
  at: 1,
  history: [],
  ...props,
})
function fixture(board: Card[] = []) {
  return {
    project: { id: 'p' },
    scope: { project: 'p', chat: 'c', branch: 'b' },
    state: { board, chats: [], messages: [], runs: [], connector: [], evidence: [] },
    act: vi.fn().mockResolvedValue({}),
    insert: vi.fn(),
    follow: vi.fn(),
  } as unknown as Context
}
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const set = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
const boardCall = (items: unknown[]) => ({ kind: 'board', change: { items } })
const value = (label: string) => (screen.getByLabelText(label) as HTMLInputElement).value

it('keeps a new task and scoped edits through panel closure without persisting them as decisions', async () => {
  const ctx = fixture([make('Alpha'), make('Beta')])
  const store = ctx.boardDrafts = new BoardDrafts()
  const ui = render(<Board ctx={ctx} />)
  click('Add task')
  set('Task title', 'Private idea')
  set('Acceptance criteria', 'Try again')
  click('Close')
  click('Inspect Alpha')
  click('Edit task')
  set('Details', 'Pending change')
  fireEvent.click(screen.getByText('Prerequisites · 0'))
  fireEvent.click(screen.getByLabelText('Beta'))
  click('Inspect Beta')
  expect(store.pending('p', 'c')).toBe(true)
  expect(ctx.act).not.toHaveBeenCalled()
  ui.unmount()
  render(<Board ctx={ctx} />)
  fireEvent.click(screen.getByText('Unsaved board changes · 2'))
  click('Resume new task')
  expect(value('Task title')).toBe('Private idea')
  expect(value('Acceptance criteria')).toBe('Try again')
  click('Save task')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledWith(boardCall([{
    op: 'create', source: 'manual', title: 'Private idea', body: '', acceptanceCriteria: 'Try again',
  }]))
  click('Resume edit · Alpha v1')
  expect(value('Details')).toBe('Pending change')
  expect((screen.getByLabelText('Beta') as HTMLInputElement).checked).toBe(true)
  click('Save changes')
  await waitFor(() => expect(store.first()).toBeUndefined())
  expect(ctx.act).toHaveBeenLastCalledWith(boardCall([{
    op: 'edit', entry: 'Alpha', version: 1, title: 'Alpha', body: 'Pending change',
    run: '', sourceVersion: 0, dependencies: ['Beta'],
  }]))
})

it('isolates unsaved notes and batch feedback from updated cards, exports and approval', async () => {
  const ctx = fixture([make('Alpha'), make('Beta')])
  const store = ctx.boardDrafts = new BoardDrafts()
  const ui = render(<Board ctx={ctx} />)
  click('Select Review')
  set('Alpha', 'Earlier note')
  set('Shared feedback', 'Earlier group')
  ui.unmount()
  const next = render(<Board ctx={ctx} />)
  fireEvent.click(screen.getByText('Unsaved board changes · 2'))
  click('Resume shared feedback · Alpha v1, Beta v1')
  expect(value('Alpha')).toBe('Earlier note')
  expect(value('Shared feedback')).toBe('Earlier group')
  ctx.state.board = [make('Alpha', { version: 2, draft: 'New feedback' }), make('Beta')]
  next.rerender(<Board ctx={ctx} />)
  click('Use current versions')
  expect(value('Alpha')).toBe('New feedback')
  expect(value('Shared feedback')).toBe('')
  expect(value('Earlier note · Alpha v1')).toBe('Earlier note')
  expect(value('Earlier shared feedback · Alpha v1, Beta v1')).toBe('Earlier group')
  expect(markdown(ctx.state.board)).not.toContain('Earlier')
  click('Approve')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledExactlyOnceWith(boardCall([
    { op: 'approve', entry: 'Alpha', version: 2, note: 'New feedback' },
    { op: 'approve', entry: 'Beta', version: 1, note: '' },
  ]))
  click('Discard note · Alpha v1')
  expect(store.first()).toEqual(ctx.scope)
  click('Discard shared feedback · Alpha v1, Beta v1')
  expect(store.first()).toBeUndefined()
})

it('preserves the selected run revision while inspecting another task and requires a fresh choice', () => {
  const ctx = fixture([make('Alpha'), make('Beta')])
  ctx.state.runs = [{ id: 'r', project: 'p', revision: 2, objective: 'Work', status: 'working' } as Context['state']['runs'][number]]
  const ui = render(<Board ctx={ctx} />)
  click('Inspect Alpha')
  click('Edit task')
  set('Linked run', 'r')
  click('Inspect Beta')
  ctx.state.runs = [{ ...ctx.state.runs[0], revision: 3 }]
  ui.rerender(<Board ctx={ctx} />)
  click('Inspect Alpha')
  const save = () => screen.getByRole('button', { name: 'Save changes' }) as HTMLButtonElement
  expect(save().disabled).toBe(true)
  expect(screen.getByRole('alert').textContent).toContain('selected run changed')
  set('Linked run', '')
  set('Linked run', 'r')
  expect(save().disabled).toBe(false)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('catches cycles before saving and cannot approve or hand off cards with pending edits', () => {
  const ctx = fixture([make('Alpha'), make('Beta', { dependencies: ['Alpha'] })])
  render(<Board ctx={ctx} />)
  click('Inspect Alpha')
  click('Edit task')
  fireEvent.click(screen.getByText('Prerequisites · 0'))
  fireEvent.click(screen.getByLabelText('Beta'))
  const disabled = (name: string) => (screen.getByRole('button', { name }) as HTMLButtonElement).disabled
  expect(screen.getByRole('alert').textContent).toContain('cycle')
  expect(disabled('Save changes')).toBe(true)
  expect(disabled('Prepare revision draft')).toBe(true)
  expect(disabled('Approve')).toBe(true)
  click('Select Review')
  expect(disabled('Approve')).toBe(true)
  expect(screen.queryByRole('button', { name: 'Decide individually' })).toBeNull()
  click('Inspect Alpha')
  click('Cancel edit')
  expect(screen.queryByRole('alert')).toBeNull()
  expect(disabled('Approve')).toBe(false)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('drops pending values on permission loss and never revives a late save after access returns', async () => {
  const ctx = fixture([make('Alpha')])
  ctx.state.projects = [ctx.project]
  const store = ctx.boardDrafts = new BoardDrafts()
  let resolve!: () => void
  vi.mocked(ctx.act).mockImplementationOnce(() => new Promise(done => { resolve = () => done({} as Awaited<ReturnType<Context['act']>>) }))
  const ui = render(<Board ctx={ctx} />)
  click('Inspect Alpha')
  set('Review note', 'For this chat only')
  click('Save drafts')
  ui.unmount()
  const other = { ...ctx, scope: { ...ctx.scope, chat: 'other' } }
  const switched = render(<Board ctx={other} />)
  click('Inspect Alpha')
  expect(value('Review note')).toBe('')
  expect(store.pending('p', 'c')).toBe(true)
  switched.unmount()
  store.reconcile({ ...ctx.state, projects: [{ ...ctx.project, permission: 2 }] })
  expect(store.first()).toBeUndefined()
  render(<Board ctx={ctx} />)
  click('Inspect Alpha')
  expect(value('Review note')).toBe('')
  set('Review note', 'Different draft')
  resolve()
  await vi.mocked(ctx.act).mock.results[0].value
  expect(value('Review note')).toBe('Different draft')
  expect(store.pending('p', 'c')).toBe(true)
})

it('round-trips multiline task text, ignores fenced examples and never auto-accepts stale or foreign edits', () => {
  const c = make('Alpha', { body: 'one\ntwo', draft: 'draft only' })
  const body = markdown([c])
  expect(body).not.toContain('draft only')
  expect(previewImport(body, [c])[0].reason).toBe('Keep current card')
  expect(previewImport(body.replace('Alpha', 'Revised'), [c])[0].proposed).toMatchObject({
    op: 'edit',
    title: 'Revised',
    version: 1,
  })
  expect(previewImport(body, [{ ...c, version: 2 }])[0].proposed).toBeUndefined()
  expect(previewImport(body, [])[0].proposed).toBeUndefined()
  expect(checklist('~~~\n- [ ] example\n~~~\n  1. [x] Actual')).toEqual([
    expect.objectContaining({ title: 'Actual', checked: true }),
  ])
})
it('creates a scoped manual card and keeps validation errors in the editor', async () => {
  const ctx = fixture()
  vi.mocked(ctx.act).mockRejectedValueOnce(new Error('Version mismatch'))
  render(<Board ctx={ctx} />)
  click('Add task')
  set('Task title', 'New task')
  click('Save task')
  expect((await screen.findByRole('alert')).textContent).toContain('Version mismatch')
  expect(ctx.act).toHaveBeenCalledWith(
    boardCall([{ op: 'create', source: 'manual', title: 'New task', body: '' }]),
  )
  expect((screen.getByLabelText('Task title') as HTMLInputElement).value).toBe('New task')
})
it('imports checked Markdown into review and lets a stale import become a separate copy', async () => {
  const ctx = fixture([make('Local', { version: 3 })])
  render(<Board ctx={ctx} />)
  set('Import tasks', 'checklist')
  set('Paste a checklist', '- [x] First\n- [ ] Changed <!-- agent-board:Local:1 -->')
  expect(screen.getByText(/Conflict · local version/)).toBeTruthy()
  set('Import choice 2', 'copy')
  click('Import 2')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledWith(
    boardCall([
      { op: 'create', source: 'checklist', checked: true, title: 'First', body: '' },
      { op: 'create', source: 'checklist', checked: false, title: 'Changed', body: '' },
    ]),
  )
})
it('saves distinct feedback in one batch without losing existing drafts or appending it to unrelated selections', async () => {
  const ctx = fixture([make('Alpha', { draft: 'Saved' }), make('Beta')])
  render(<Board ctx={ctx} />)
  click('Select Review')
  set('Shared feedback', 'Together')
  set('Beta', 'Only B')
  click('Inspect Alpha')
  expect(screen.queryByLabelText('Shared feedback')).toBeNull()
  click('Prepare revision draft')
  const text = (screen.getByLabelText('Revision draft') as HTMLTextAreaElement).value
  expect(text).not.toContain('Together')
  expect(text).not.toContain('Only B')
  click('Select Review')
  click('Save drafts')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledWith(
    boardCall([
      { op: 'draft', entry: 'Alpha', version: 1, note: 'Saved\nTogether' },
      { op: 'draft', entry: 'Beta', version: 1, note: 'Only B\nTogether' },
    ]),
  )
  expect(ctx.insert).not.toHaveBeenCalled()
})
it('previews selected revisions and appends to the composer without dispatching work', () => {
  const ctx = fixture([
    make('Alpha', { draft: 'First note' }),
    make('Beta'),
    make('Other', { project: 'other' }),
  ])
  render(<Board ctx={ctx} />)
  click('Select Review')
  set('Shared feedback', 'Add lighting')
  click('Prepare revision draft')
  expect(ctx.insert).not.toHaveBeenCalled()
  click('Add to composer')
  const text = vi.mocked(ctx.insert).mock.calls[0][0]
  for (const word of ['Alpha', 'Beta', 'Add lighting', 'First note']) expect(text).toContain(word)
  expect(text).not.toContain('Other')
  expect(ctx.act).not.toHaveBeenCalled()
})
it('blocks approval with unmet dependencies and detects concurrent edits', async () => {
  const a = make('Alpha', { dependencies: ['Beta'] })
  const ctx = fixture([a, make('Beta')])
  const ui = render(<Board ctx={ctx} />)
  click('Inspect Alpha')
  expect((screen.getByRole('button', { name: 'Approve' }) as HTMLButtonElement).disabled).toBe(true)
  click('Select Review')
  ctx.state.board = [{ ...a, version: 2 }, make('Beta')]
  ui.rerender(<Board ctx={ctx} />)
  expect(screen.getByRole('alert').textContent).toContain('changed elsewhere')
  click('Use current versions')
  click('Approve')
  await waitFor(() =>
    expect(ctx.act).toHaveBeenCalledWith(
      boardCall([
        { op: 'approve', entry: 'Alpha', version: 2, note: '' },
        { op: 'approve', entry: 'Beta', version: 1, note: '' },
      ]),
    ),
  )
})
it('excludes disabled and cross-project source content and only saves an opaque reference', async () => {
  const ctx = fixture()
  ctx.state.messages = [
    { id: 'm', role: 'user', at: 1, chat: 'c', project: 'p', revision: 3, text: 'My request' },
    {
      id: 'n',
      role: 'user',
      at: 1,
      chat: 'c',
      project: 'other',
      revision: 3,
      text: 'Private request',
    },
  ]
  ctx.state.connector = [{ id: 'foreign', project: 'p', reference: 'Disabled connector' }]
  render(<Board ctx={ctx} />)
  set('Import tasks', 'connector')
  expect(screen.queryByText('Disabled connector')).toBeNull()
  set('Import tasks', 'message')
  expect(screen.queryByText('Private request')).toBeNull()
  fireEvent.click(screen.getByRole('checkbox', { name: /My request/ }))
  click('Import 1')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledWith(
    boardCall([{ op: 'create', source: 'message', reference: 'm', sourceVersion: 3 }]),
  )
  const linked = make('Linked record', { source: 'connector', reference: 'not-for-export' })
  expect(revisionText([linked], {}, '')).not.toContain('not-for-export')
})
it('opens evidence and requires explicit acceptance of a changed source before approving', async () => {
  const ctx = fixture([make('Example', { run: 'run', sourceVersion: 1 })])
  ctx.state.runs = [
    {
      id: 'run',
      project: 'p',
      objective: 'Work',
      status: 'working',
      revision: 2,
    } as Context['state']['runs'][number],
  ]
  ctx.state.evidence = [
    { id: 'check', project: 'p', run: 'run', label: 'Test preview', status: 'passed', revision: 2 },
  ]
  render(<Board ctx={ctx} />)
  click('Inspect Example')
  expect((screen.getByRole('button', { name: 'Approve' }) as HTMLButtonElement).disabled).toBe(true)
  fireEvent.click(screen.getByText('Evidence · 1'))
  click('Test preview · passed')
  expect(ctx.follow).toHaveBeenCalledWith('run', 'check', { evidence: 'check' })
  click('Accept source revision')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledWith(
    boardCall([{ op: 'sync', entry: 'Example', version: 1, sourceVersion: 2 }]),
  )
})

const savedCard = (props: Partial<Card> = {}) =>
  make('Alpha', {
    version: 7,
    owner: 'New team',
    body: 'Current details',
    draft: 'Private feedback',
    history: [1, 3].map((version) => ({
      op: 'checkpoint',
      at: 100,
      batch: 'abc',
      version: version + 1,
      from: 'review',
      to: 'review',
      note: '',
      sourceVersion: 0,
      checkpoint: {
        name: 'Pass ' + version,
        version,
        snapshot: {
          title: 'Alpha',
          owner: 'Team ' + version,
          body: 'Draft ' + version,
          requirements: '',
          acceptanceCriteria: '',
          dependencies: ['Beta'],
        },
      },
    })),
    ...props,
  })

it('saves only a scoped checkpoint name and keeps saved fields out of Markdown and chat drafts', async () => {
  const c = savedCard()
  const ctx = fixture([c, make('Beta')])
  ctx.project.permission = 11
  render(<Board ctx={ctx} />)
  click('Inspect Alpha')
  click('Checkpoints · 2')
  set('Checkpoint name', ' pass 3 ')
  expect((screen.getByText('Save checkpoint') as HTMLButtonElement).disabled).toBe(true)
  set('Checkpoint name', '  Before review  ')
  click('Save checkpoint')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledWith({
    kind: 'board',
    change: {
      permission: 11,
      items: [{ op: 'checkpoint', entry: 'Alpha', version: 7, checkpointName: 'Before review' }],
    },
  })
  for (const text of [markdown([c], true), revisionText([c], {}, '')]) {
    expect(text).not.toContain('Pass 3')
    expect(text).not.toContain('Draft 3')
  }
})

it('compares saved versions, checks cycles and submits only reviewed changed fields', async () => {
  const ctx = fixture([savedCard(), make('Beta', { dependencies: ['Alpha'] })])
  render(<Board ctx={ctx} />)
  click('Inspect Alpha')
  click('Checkpoints · 2')
  set('Compare with', '1')
  expect(screen.getByText('Team 1')).toBeTruthy()
  expect(screen.getByText('Team 3')).toBeTruthy()
  expect(screen.queryByLabelText('Restore owner')).toBeNull()
  set('Compare with', '0')
  fireEvent.click(screen.getByLabelText('Restore prerequisites'))
  expect(screen.getByRole('alert').textContent).toContain('cycle')
  expect((screen.getByText('Review restore') as HTMLButtonElement).disabled).toBe(true)
  fireEvent.click(screen.getByLabelText('Restore prerequisites'))
  fireEvent.click(screen.getByLabelText('Restore owner'))
  click('Review restore')
  expect(ctx.act).not.toHaveBeenCalled()
  click('Confirm restore')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledWith(
    boardCall([
      { op: 'restore', entry: 'Alpha', version: 7, checkpointVersion: 3, restoreFields: ['owner'] },
    ]),
  )
  expect(ctx.insert).not.toHaveBeenCalled()
})

it('branches from a selected approved checkpoint only after naming and reviewing the new item', async () => {
  const ctx = fixture([savedCard({ status: 'complete', decision: 'approve' }), make('Beta')])
  render(<Board ctx={ctx} />)
  click('Inspect Alpha')
  click('Checkpoints · 2')
  set('Saved checkpoint', '1')
  expect(screen.queryByLabelText('Restore owner')).toBeNull()
  click('Branch task')
  expect((screen.getByText('Create branch') as HTMLButtonElement).disabled).toBe(true)
  set('New task title', '  New option  ')
  expect(ctx.act).not.toHaveBeenCalled()
  click('Create branch')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledWith(
    boardCall([
      { op: 'branch', entry: 'Alpha', version: 7, checkpointVersion: 1, title: 'New option' },
    ]),
  )
  expect(ctx.insert).not.toHaveBeenCalled()
})

it('discards a pending checkpoint action when the selected version changes', () => {
  const ctx = fixture([savedCard(), make('Beta')])
  const ui = render(<Board ctx={ctx} />)
  click('Inspect Alpha')
  click('Checkpoints · 2')
  click('Retire checkpoint')
  expect(screen.getByText('Confirm retirement')).toBeTruthy()
  ctx.state.board = [savedCard({ version: 8 }), make('Beta')]
  ui.rerender(<Board ctx={ctx} />)
  expect(screen.queryByText('Confirm retirement')).toBeNull()
  click('Use current versions')
  click('Checkpoints · 2')
  expect(screen.queryByText('Confirm retirement')).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
})
