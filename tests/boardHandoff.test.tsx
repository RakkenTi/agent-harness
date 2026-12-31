// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { Board } from '../src/Board'
import type { Context } from '../src/App'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))

function fixture() {
  const project = { id: 'demo', trusted: true, git: true, permission: 4 }
  const source = { project: project.id, chat: 'source', branch: 'main' }
  const commit = 'a'.repeat(40)
  const tree = 'b'.repeat(40)
  const digest = 'c'.repeat(64)
  const tasks = ['text', 'icon'].map((id, i) => ({
    ...source,
    id,
    worker: id + 'Owner',
    role: 'implementer',
    revision: 5,
    number: i + 1,
    run: 'build',
    specialty: id,
    paths: [id + '.txt'],
    status: 'completed',
    objective: 'Work on ' + id,
    denied: [],
  }))
  const board = tasks.map(({ id }, i) => ({
    id,
    project: project.id,
    chat: 'planning',
    version: 3,
    at: i + 1,
    status: 'backlog',
    decision: 'incomplete',
    run: 'build',
    source: 'manual',
    title: id,
    reference: '',
    dependencies: [],
    body: '',
    draft: '',
    sourceVersion: 2,
    history: [
      {
        op: 'revise',
        at: 10,
        batch: 'batch',
        from: 'review',
        to: 'backlog',
        note: 'feedback for ' + id,
        version: 3,
        sourceVersion: 2,
        sourceRun: 'build',
        checkpoint: { name: 'First ' + id, version: 2 },
      },
    ],
  }))
  return {
    project,
    scope: {
      project: project.id,
      chat: 'planning',
      branch: 'active',
      expected: 1,
    },
    state: {
      board,
      tasks,
      messages: [],
      evidence: [],
      connector: [],
      settings: [],
      receipts: [
        {
          id: 'receipt',
          kind: 'integration',
          project: project.id,
          run: 'build',
          chat: 'source',
          commit,
          tree,
        },
      ],
      chats: [{ id: 'source', branch: 'main', project: project.id, revision: 3 }],
      runs: [
        {
          ...source,
          id: 'build',
          technical: 'verified',
          commit,
          testedTree: tree,
          revision: 2,
          permission: 4,
          editing: true,
          user: 'required',
          status: 'ready_to_test',
          objective: 'Build',
          reviewedAssets: { 'text.txt': digest, 'icon.txt': digest },
        },
      ],
    },
    act: vi.fn().mockResolvedValue({}),
    insert: vi.fn(),
    follow: vi.fn(),
  }
}
afterEach(cleanup)
const open = () => fireEvent.click(screen.getByText('Preview ready draft'))
const target = (name: string) =>
  within(screen.getByText('First ' + name + ' · Revision 2 · aaaaaaaaaa').parentElement!)

it('queues only the selected assignment and feedback for each card after explicit desktop review', async () => {
  const ctx = fixture()
  render(<Board ctx={ctx as unknown as Context} />)
  open()
  const submit = () =>
    screen.getByRole('button', {
      name: /Review \d revision branch/,
    }) as HTMLButtonElement
  expect(submit().disabled).toBe(true)
  fireEvent.click(target('text').getByLabelText('text.txt'))
  expect((target('text').getByLabelText('icon.txt') as HTMLInputElement).disabled).toBe(true)
  fireEvent.click(target('icon').getByLabelText('text.txt'))
  expect(screen.getByText(/same file is selected/)).toBeTruthy()
  expect(submit().disabled).toBe(true)
  fireEvent.click(target('icon').getByLabelText('text.txt'))
  fireEvent.click(target('icon').getByLabelText('icon.txt'))
  expect(ctx.act).not.toHaveBeenCalled()
  fireEvent.click(submit())
  await waitFor(() => expect(screen.getByText(/Revision branches queued/)).toBeTruthy())
  expect(ctx.act).toHaveBeenCalledTimes(1)
  const action = ctx.act.mock.calls[0][0]
  expect(action.kind).toBe('boardRevisions')
  expect(action.change.permission).toBe(4)
  expect(action.change.items).toHaveLength(2)
  for (const row of action.change.items) {
    expect(row.task).toBe(row.entry)
    expect(row.paths).toEqual([row.entry + '.txt'])
    expect(row.text).toContain('feedback for ' + row.entry)
    expect(row.text).not.toContain('feedback for ' + (row.entry === 'text' ? 'icon' : 'text'))
    expect(row.commit).toBe('a'.repeat(40))
  }
  expect(ctx.insert).not.toHaveBeenCalled()
})

it('preserves selections on decline but drops them on assignment changes and denied access', async () => {
  const ctx = fixture()
  ctx.act.mockRejectedValueOnce(new Error('No change was made.'))
  const view = render(<Board ctx={ctx as unknown as Context} />)
  open()
  for (const name of ['icon', 'text']) fireEvent.click(target(name).getByLabelText(name + '.txt'))
  fireEvent.click(screen.getByText('Review 2 revision branches on desktop'))
  await screen.findByText('No change was made.')
  expect((target('text').getByLabelText('text.txt') as HTMLInputElement).checked).toBe(true)
  ctx.state.tasks[0].revision++
  ctx.state.tasks = ctx.state.tasks.slice()
  view.rerender(<Board ctx={ctx as unknown as Context} />)
  expect((target('text').getByLabelText('text.txt') as HTMLInputElement).checked).toBe(false)
  ctx.state.receipts = []
  view.rerender(<Board ctx={ctx as unknown as Context} />)
  expect(screen.queryByText(/Queue selected file revisions/)).toBeNull()
  expect(ctx.act).toHaveBeenCalledTimes(1)
})

it('never offers old feedback to a replacement run or an archived source', () => {
  for (const archived of [false, true]) {
    const ctx = fixture()
    if (archived) Object.assign(ctx.state.chats[0], { archived: true })
    else ctx.state.board[0].history[0].sourceRun = 'different'
    const view = render(<Board ctx={ctx as unknown as Context} />)
    open()
    if (archived) expect(screen.queryByText(/Queue selected file revisions/)).toBeNull()
    else {
      const draft=screen.getByLabelText('Revision draft') as HTMLTextAreaElement
      expect(draft.value).toContain('feedback for icon')
      expect(draft.value).not.toContain('feedback for text')
      expect(screen.queryByText('First text · Revision 2 · aaaaaaaaaa')).toBeNull()
    }
    view.unmount()
  }
})
