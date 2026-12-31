// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Context } from '../src/App'
import { Board } from '../src/Board'
import { markdown, type Card } from '../src/boardModel'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))

const commit = 'a'.repeat(40)
const tree = 'c'.repeat(40)
const file = 'src/layout.ts'
const digest = 'd'.repeat(64)
const source = { run: 'build', revision: 4, commit }
const chat = { id: 'original', branch: 'main', revision: 8, project: 'demo' }
const card: Card = {
  id: 'page',
  title: 'Layout',
  project: 'demo',
  run: 'build',
  source: 'manual',
  chat: 'planning',
  sourceVersion: 4,
  reference: '',
  dependencies: [],
  status: 'review',
  version: 2,
  body: '',
  draft: '',
  decision: '',
  at: 1,
  history: [
    {
      op: 'checkpoint',
      version: 2,
      at: 1,
      batch: 'batch',
      from: 'review',
      to: 'review',
      note: '',
      sourceVersion: 4,
      checkpoint: {
        name: 'First layout',
        version: 1,
        versionRef: source,
        snapshot: {
          title: 'Layout',
          body: '',
          owner: '',
          requirements: '',
          acceptanceCriteria: '',
          dependencies: [],
        },
      },
    },
  ],
}
const diff = {
  digest,
  path: file,
  changed: true,
  before: {},
  after: {},
  header: [],
  hunks: ['@@ -1 +1 @@\n-old\n+new', '@@ -20 +20 @@\n-30\n+50'],
  hunkCount: 2,
}
const proposal = { chat: 'fork', branch: 'new', revision: 1 }

function fixture() {
  return {
    project: { id: 'demo', permission: 3, git: true, trusted: true },
    scope: { project: 'demo', chat: 'planning', branch: 'draft', expected: 1 },
    state: {
      board: [card],
      chats: [chat],
      evidence: [],
      messages: [],
      connector: [],
      settings: [],
      runs: [
        {
          id: 'build',
          project: 'demo',
          chat: chat.id,
          branch: chat.branch,
          revision: 4,
          permission: 3,
          status: 'completed',
          commit,
          testedTree: tree,
          objective: 'Layout changes',
        },
      ],
      receipts: [
        {
          kind: 'integration',
          id: 'receipt',
          chat: chat.id,
          project: 'demo',
          run: 'build',
          commit,
          tree,
        },
      ],
    },
    act: vi.fn().mockResolvedValue(proposal),
    navigate: vi.fn(),
    follow: vi.fn(),
  } as unknown as Context
}

beforeEach(() => {
  invoke.mockImplementation(async (name, { request }) => {
    if (name === 'review' && request.op === 'files') return [file]
    if (name === 'review' && request.op === 'inspect') return diff
    throw Error('Unexpected command')
  })
})
afterEach(() => {
  cleanup()
  invoke.mockReset()
})
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const change = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
async function inspect() {
  await screen.findByLabelText('Changed file', {}, { timeout: 5000 })
  change('Changed file', file)
  await screen.findByText(/-old/)
}

it('loads only the requested linked commit and queues one reviewed hunk on the originating branch', async () => {
  const ctx = fixture()
  const view = render(<Board ctx={ctx} />)
  click('Inspect Layout')
  expect(invoke).not.toHaveBeenCalled()
  click('Review files and hunks')
  await inspect()
  expect(invoke.mock.calls).toEqual([
    ['review', { project: 'demo', request: { op: 'files', revision: commit } }],
    [
      'review',
      {
        project: 'demo',
        request: { op: 'inspect', source: 'commit', revision: commit, path: file },
      },
    ],
  ])
  click('Review file revert…')
  change('Review hunk', '1')
  expect(screen.queryByText('Confirm and queue revert')).toBeNull()
  click('Review hunk revert…')
  expect(screen.getByText(/Reverse hunk 2/)).toBeTruthy()
  expect(ctx.act).not.toHaveBeenCalled()
  click('Confirm and queue revert')
  await waitFor(() =>
    expect(ctx.act).toHaveBeenCalledExactlyOnceWith(
      { kind: 'revert', run: 'build', digest, path: file, hunk: 1 },
      { chat: 'original', branch: 'main', expected: 8, project: 'demo' },
    ),
  )
  expect(ctx.navigate).not.toHaveBeenCalled()
  ctx.state.chats.push({
    ...ctx.state.chats[0],
    id: proposal.chat,
    branch: proposal.branch,
    revision: 1,
  })
  view.rerender(<Board ctx={{ ...ctx }} />)
  await waitFor(() =>
    expect(ctx.navigate).toHaveBeenCalledExactlyOnceWith({
      project: 'demo',
      chat: 'fork',
      branch: 'new',
      expected: 1,
    }),
  )
})

it('keeps old checkpoint files available for comparison without restoring stale or detached work', async () => {
  const ctx = fixture()
  ctx.state.runs[0].revision = 5
  ctx.state.runs[0].commit = 'f'.repeat(40)
  render(<Board ctx={ctx} />)
  click('Inspect Layout')
  click('Checkpoints · 1')
  click('Review checkpoint files')
  await inspect()
  expect(invoke.mock.calls[1][1].request.revision).toBe(commit)
  expect(screen.getByText(/comparison only/)).toBeTruthy()
  expect(screen.queryByText(/Review file revert/)).toBeNull()
  expect(markdown([card], true)).not.toContain(commit)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('discards a confirmation when work starts, access changes or the receipt disappears', async () => {
  const ctx = fixture()
  const view = render(<Board ctx={ctx} />)
  click('Inspect Layout')
  click('Review files and hunks')
  await inspect()
  click('Review file revert…')
  const run = ctx.state.runs[0]
  const refresh = () => view.rerender(<Board ctx={{ ...ctx }} />)
  for (const status of ['working', 'paused', 'interrupted']) {
    ctx.state.runs = [run, { ...run, id: 'busy', status }]
    refresh()
    expect(screen.getByText(/stop active work/)).toBeTruthy()
    expect(screen.queryByText('Confirm and queue revert')).toBeNull()
  }
  ctx.state.runs = [run]
  ctx.project.denied = ['isolatedEdit']
  refresh()
  expect(screen.getByText(/editing is restricted/)).toBeTruthy()
  ctx.project.denied = []
  ctx.state.receipts[0].tree = 'different'
  refresh()
  expect(screen.getByText(/verified integration receipt/)).toBeTruthy()
  ctx.state.receipts[0].tree = tree
  ctx.state.board = [
    card,
    { ...card, id: 'approved', title: 'Approved', decision: 'approve', status: 'complete' },
  ]
  refresh()
  expect(screen.getByText(/approved card references/)).toBeTruthy()
  ctx.project.denied = ['read']
  refresh()
  expect(screen.queryByText(/-old/)).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
})

it('leaves the board untouched after native refusal and rejects mismatched comparisons', async () => {
  const ctx = fixture()
  vi.mocked(ctx.act).mockRejectedValueOnce(new Error('Verified inventory unavailable'))
  render(<Board ctx={ctx} />)
  click('Inspect Layout')
  click('Checkpoints · 1')
  click('Review checkpoint files')
  await inspect()
  click('Review file revert…')
  click('Confirm and queue revert')
  await screen.findByText('Verified inventory unavailable')
  expect(ctx.navigate).not.toHaveBeenCalled()
  expect(ctx.act).toHaveBeenCalledTimes(1)
  change('Changed file', '')
  invoke.mockResolvedValueOnce({ ...diff, path: 'elsewhere' })
  change('Changed file', file)
  await screen.findByText(/comparison does not match/)
  expect(screen.queryByText(/Review file revert/)).toBeNull()
})
