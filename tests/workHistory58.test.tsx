// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { invoke } from '@tauri-apps/api/core'
import type { Context } from '../src/App'
import { WorkHistory } from '../src/WorkHistory'
import { CommitPreview } from '../src/CommitPreview'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => {
  cleanup()
  localStorage.clear()
  vi.resetAllMocks()
})

function fixture() {
  const at = new Date(2026, 5, 16, 14, 5).getTime()
  const project = { id: 'p', name: 'Workshop', trusted: true, git: true, permission: 4 }
  const chat = { id: 'c', project: 'p', branch: 'one', title: 'Summer work' }
  const base = {
    id: 'ink',
    project: 'p',
    chat: 'c',
    branch: 'one',
    objective: 'Draw an icon',
    at,
    revision: 2,
    turn: 2,
    commit: 'c'.repeat(40),
    reason: 'Saved icon',
    status: 'completed',
    editing: true,
    technical: 'verified',
    permission: 4,
  }
  const task = {
    id: 't',
    project: 'p',
    chat: 'c',
    branch: 'one',
    run: 'ink',
    role: 'implementer',
    worker: 'artist',
    status: 'completed',
    paths: ['art/dawn.png'],
    dependencies: [],
    objective: 'Make the sunrise legible',
    patch: { touched: ['art/dawn.png'] },
  }
  const attempt = {
    ...task,
    id: 'try',
    task: 't',
    model: 'gpt-6.3-astra',
    at,
    usage: { input_tokens: 110, cached_input_tokens: 90, output_tokens: 6, total_tokens: 116 },
  }
  const ctx = {
    project,
    scope: { project: 'p', chat: 'c', branch: 'one' },
    act: vi.fn(),
    follow: vi.fn(),
    state: {
      projects: [project, { ...project, id: 'p2', name: 'Library' }],
      chats: [chat, { ...chat, id: 'c2', project: 'p2' }, { ...chat, id: 'c3', title: 'Scene' }],
      settings: [{ id: 'global' }],
      evidence: [],
      reviews: [],
      artifacts: [],
      messages: [
        { ...base, run: 'ink', role: 'assistant', text: 'Finished sunrise artwork' },
        {
          ...base,
          run: 'ink',
          branch: 'retired',
          role: 'assistant',
          text: 'Unrelated secret answer',
        },
      ],
      runs: [
        base,
        {
          ...base,
          id: 'sculpt',
          at: at + 86400000,
          objective: 'Sculpt a tower',
          status: 'blocked',
          reason: 'Review missing',
          technical: 'pending',
          chat: 'c3',
          commit: undefined,
        },
        { ...base, id: 'other', project: 'p2', chat: 'c2', objective: 'Read the collection' },
        { ...base, id: 'old', branch: 'retired', objective: 'Obsolete branch' },
        { ...base, id: 'revoked', permission: 2, objective: 'Permission revoked' },
        { ...base, id: 'mismatch', chat: 'c2', objective: 'Wrong chat' },
        { ...base, id: 'denied', objective: 'Restricted task' },
      ],
      tasks: [
        task,
        { ...task, id: 'denial', run: 'denied', denied: ['read'] },
        { ...task, id: 'foreign', project: 'p2', paths: ['hidden-path.txt'] },
        {
          ...task,
          id: 'blocker',
          run: 'sculpt',
          chat: 'c3',
          status: 'blocked',
          reason: 'Geometry unavailable',
          paths: [],
          patch: undefined,
        },
      ],
      attempts: [
        attempt,
        attempt,
        { ...attempt, id: 'wrong', branch: 'retired', reason: 'Hidden attempt' },
        { ...attempt, id: 'wrong2', task: 'foreign' },
      ],
    },
  } as unknown as Context
  return ctx
}
const button = (name: RegExp | string) => screen.getByRole('button', { name })

it('preserves measured API totals when the provider omitted cache and invoice details', () => {
  const ctx = fixture()
  const a = ctx.state.attempts[0]
  a.providerLane = 'openai-astra'
  a.directReservation = 125001
  a.directSent = a.at + 1
  a.directChargeMicros = null
  a.usageStatus = 'partial'
  a.usage = { input_tokens: 110, output_tokens: 6, total_tokens: 116 }
  render(<WorkHistory ctx={ctx} />)
  fireEvent.click(screen.getByText('Draw an icon'))
  expect(screen.getByText(/Usage · 116 reported tokens · Estimate unavailable/)).toBeTruthy()
  expect(screen.getAllByText(/110 input · Fresh and cached split unavailable · 6 output/).length).toBeGreaterThan(0)
  expect(screen.queryByText(/0 fresh input|0 cached input|0 reasoning/)).toBeNull()
  expect(screen.getByText('Local reservation $0.125001 · Send initiated · API charge unconfirmed')).toBeTruthy()
  expect(invoke).not.toHaveBeenCalled()
})

it('groups requests by local date and narrows by project, current chat, outcome and file', () => {
  const ctx = fixture()
  render(<WorkHistory ctx={ctx} />)
  expect(screen.getAllByRole('heading')).toHaveLength(2)
  expect(screen.getByRole('status').textContent).toBe('2 requests')
  expect(screen.queryByText('Read the collection')).toBeNull()
  fireEvent.click(button('This chat'))
  expect(screen.queryByText('Sculpt a tower')).toBeNull()
  fireEvent.click(button('Reset filters'))
  fireEvent.change(screen.getByLabelText('Request date'), { target: { value: '2026-06-16' } })
  expect(screen.queryByText('Sculpt a tower')).toBeNull()
  fireEvent.click(button('Reset filters'))
  fireEvent.change(screen.getByLabelText('Outcome'), { target: { value: 'attention' } })
  expect(screen.queryByText('Draw an icon')).toBeNull()
  fireEvent.click(screen.getByText('Sculpt a tower'))
  fireEvent.click(button('Inspect blocker'))
  expect(ctx.follow).toHaveBeenCalledWith('sculpt', 'diagnostics', { task: 'blocker' })
  fireEvent.click(button('Reset filters'))
  fireEvent.change(screen.getByLabelText('History project'), { target: { value: '' } })
  fireEvent.click(screen.getByText('Read the collection'))
  expect(screen.queryByRole('region', { name: 'Request roadmap' })).toBeNull()
  fireEvent.change(screen.getByLabelText('Search history'), { target: { value: 'DAWN.PNG' } })
  expect(screen.getByRole('status').textContent).toBe('1 request')
  expect(screen.getByText('Draw an icon')).toBeTruthy()
  expect(ctx.act).not.toHaveBeenCalled()
  expect(invoke).not.toHaveBeenCalled()
})

it('excludes other branches, older permissions and inaccessible workers from search and usage', () => {
  const ctx = fixture()
  const page = render(<WorkHistory ctx={ctx} />)
  for (const value of [
    'hidden-path',
    'Hidden attempt',
    'Permission revoked',
    'Obsolete branch',
    'Wrong chat',
    'Restricted task',
  ]) {
    fireEvent.change(screen.getByLabelText('Search history'), { target: { value } })
    expect(screen.getByRole('status').textContent).toBe('0 requests')
  }
  fireEvent.click(button('Reset filters'))
  fireEvent.click(screen.getByText('Draw an icon'))
  expect(screen.getByText(/Usage · 116 reported tokens/)).toBeTruthy()
  expect(screen.getByText('Finished sunrise artwork')).toBeTruthy()
  expect(screen.queryByText('Unrelated secret answer')).toBeNull()
  expect(screen.getByText(/20 fresh input · 90 cached input · 6 output/)).toBeTruthy()
  expect(screen.getByRole('region', { name: 'Request roadmap' })).toBeTruthy()
  expect(screen.getByText(/Verification ·/)).toBeTruthy()
  const state = { ...ctx.state, settings: [{ ...ctx.state.settings[0], denied: ['read'] }] }
  page.rerender(<WorkHistory ctx={{ ...ctx, state }} />)
  expect(screen.queryByText(/Draw an icon/)).toBeNull()
  expect(screen.queryByRole('region', { name: 'Request roadmap' })).toBeNull()
  expect(screen.getByText(/read restrictions/)).toBeTruthy()
})

it('supports keyboard opening and keeps pin order separate from local favorites across remounts', async () => {
  const user = userEvent.setup()
  const ctx = fixture()
  const page = render(<WorkHistory ctx={ctx} />)
  button(/Completed.*Draw an icon/).focus()
  await user.keyboard('{Enter}')
  expect(screen.getByRole('region', { name: 'Request roadmap' })).toBeTruthy()
  await user.keyboard(' ')
  expect(screen.queryByRole('region', { name: 'Request roadmap' })).toBeNull()
  await user.click(button(/Pin request · Draw an icon/))
  await user.click(button(/Add to favorites · Sculpt a tower/))
  expect(localStorage.getItem('agent.v1.history.marks.v1')).not.toMatch(
    /Draw an icon|Sculpt a tower|dawn.png/,
  )
  page.unmount()
  render(<WorkHistory ctx={ctx} />)
  expect(screen.getAllByRole('article')[0].textContent).toContain('Draw an icon')
  fireEvent.click(button('Favorites'))
  expect(screen.queryByText('Draw an icon')).toBeNull()
  fireEvent.click(button('Pinned'))
  expect(screen.queryByText('Sculpt a tower')).toBeNull()
  fireEvent.click(button(/Unpin request/))
  expect(screen.getByRole('status').textContent).toBe('0 requests')
  expect(ctx.act).not.toHaveBeenCalled()
  expect(invoke).not.toHaveBeenCalled()
})

it('reads committed changes and before/after media only on request, without editing operations', async () => {
  const ctx = fixture(),
    run = ctx.state.runs[0]
  const mock = vi.mocked(invoke)
  mock
    .mockResolvedValueOnce(['note.txt', 'icon.png'])
    .mockResolvedValueOnce({
      path: 'note.txt',
      hunks: ['@@ -1 +1 @@\n-old words\n+new words'],
      hunkCount: 1,
    })
    .mockResolvedValueOnce({
      path: 'icon.png',
      hunks: [],
      hunkCount: 0,
      before: null,
      after: { type: 'image/png', url: 'data:image/png;base64,AA==', digest: 'asset', size: 1 },
    })
  render(<CommitPreview ctx={ctx} run={run} />)
  expect(invoke).not.toHaveBeenCalled()
  fireEvent.click(button(/Inspect commit/))
  const select = await screen.findByLabelText('Changed file')
  expect(mock).toHaveBeenNthCalledWith(1, 'review', {
    project: 'p',
    request: { op: 'files', revision: run.commit },
  })
  fireEvent.change(select, { target: { value: 'note.txt' } })
  expect(await screen.findByText('+new words')).toBeTruthy()
  expect(mock).toHaveBeenNthCalledWith(2, 'review', {
    project: 'p',
    request: { op: 'inspect', revision: run.commit, source: 'commit', path: 'note.txt' },
  })
  fireEvent.change(select, { target: { value: 'icon.png' } })
  expect(await screen.findByAltText('After')).toBeTruthy()
  expect(screen.queryByText('+new words')).toBeNull()
  expect(mock).toHaveBeenCalledTimes(3)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('drops a late read after permissions change and refuses foreign project or branch previews', async () => {
  const ctx = fixture(),
    run = ctx.state.runs[0]
  let finish!: (files: string[]) => void
  vi.mocked(invoke).mockReturnValueOnce(
    new Promise<string[]>((resolve) => {
      finish = resolve
    }),
  )
  const page = render(<CommitPreview ctx={ctx} run={run} />)
  fireEvent.click(button(/Inspect commit/))
  page.rerender(<CommitPreview ctx={{ ...ctx, project: { ...ctx.project, permission: 7 } }} run={run} />)
  await act(async () => finish(['never-display.txt']))
  expect(screen.queryByText('never-display.txt')).toBeNull()
  for (const row of [ctx.state.runs[2], { ...run, branch: 'retired' }, { ...run, commit: 'unknown' }]) {
    page.rerender(<CommitPreview ctx={ctx} run={row} />)
    expect(screen.queryByRole('button', { name: /Inspect commit/ })).toBeNull()
  }
  expect(invoke).toHaveBeenCalledTimes(1)
})

it('removes saved side replies from expanded history and search when worker or snapshot access changes', () => {
  const ctx = fixture()
  const base = ctx.state.runs[0]
  const side = { chat: 'c', branch: 'one', run: 'ink', permission: 4, task: 't', attempt: 'try' }
  const chat = { ...ctx.state.chats[0], id: 'q', branch: 'side-q', side, title: 'Side discussion' }
  const run = {
    ...base,
    id: 'q-run',
    chat: 'q',
    branch: 'side-q',
    editing: false,
    objective: 'Inspect the result',
    reason: '',
    commit: undefined,
  }
  const note = {
    id: 'snapshot',
    at: 10,
    chat: 'q',
    project: 'p',
    branch: 'side-q',
    role: 'user' as const,
    revision: 2,
    text: 'Inspect',
    sideSnapshot: { at: 10, revision: 2, seq: 3, workers: ['t'] },
  }
  const reply = {
    ...note,
    id: 'saved',
    role: 'assistant' as const,
    run: run.id,
    sideSnapshot: undefined,
    text: 'Saved marker sunflower',
  }
  const state = {
    ...ctx.state,
    runs: [...ctx.state.runs, run],
    chats: [...ctx.state.chats, chat],
    messages: [...ctx.state.messages, note, reply],
  }
  const ui = render(<WorkHistory ctx={{ ...ctx, state }} />)
  fireEvent.change(screen.getByLabelText('Search history'), { target: { value: 'sunflower' } })
  fireEvent.click(screen.getByText('Inspect the result'))
  expect(screen.getByText('Saved marker sunflower', { selector: 'p' })).toBeTruthy()
  const denied = {
    ...state,
    tasks: state.tasks.map((t) => (t.id === 't' ? { ...t, denied: ['read'] } : t)),
  }
  ui.rerender(<WorkHistory ctx={{ ...ctx, state: denied }} />)
  expect(screen.getByRole('status').textContent).toBe('0 requests')
  expect(ui.container.textContent).not.toContain('Saved marker sunflower')
  ui.rerender(<WorkHistory ctx={{ ...ctx, state }} />)
  expect(screen.getByRole('status').textContent).toBe('1 request')
  const revoked = { ...note, sideSnapshot: { ...note.sideSnapshot, workers: ['t', 'removed-worker'] } }
  for (const unavailable of [
    { ...state, messages: [...state.messages, revoked] },
    { ...state, attempts: [] },
    { ...state, runs: [run] },
    { ...state, chats: [...ctx.state.chats, { ...chat, side: { ...side, task: 'missing' } }] },
  ]) {
    ui.rerender(<WorkHistory ctx={{ ...ctx, state: unavailable }} />)
    expect(screen.getByRole('status').textContent).toBe('0 requests')
  }
})
