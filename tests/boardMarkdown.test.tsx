// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import Markdown from 'react-markdown'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import type { Context } from '../src/App'
import { Board } from '../src/Board'
import { BoardImport } from '../src/BoardTransfer'
import { type Card } from '../src/boardModel'
import { checklist, markdown, prepareImport, previewImport } from '../src/boardMarkdown'

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})
const card = (id: string, extra: Partial<Card> = {}): Card => ({
  id,
  title: id,
  project: 'project',
  chat: 'chat',
  source: 'manual',
  version: 2,
  at: 1,
  body: 'Notes',
  owner: 'Team',
  requirements: 'Read\n\nWrite',
  acceptanceCriteria: 'Offline',
  status: 'working',
  decision: 'incomplete',
  run: '',
  sourceVersion: 0,
  reference: '',
  draft: '',
  dependencies: [],
  history: [],
  ...extra,
})
const context = (board: Card[]) =>
  ({
    project: { id: 'project', permission: 3 },
    scope: { project: 'project', chat: 'chat', branch: 'main' },
    state: { board, chats: [], messages: [], runs: [], connector: [], evidence: [] },
    act: vi.fn().mockResolvedValue({}),
    insert: vi.fn(),
  }) as unknown as Context
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const set = (name: string, value: string) =>
  fireEvent.change(screen.getByLabelText(name), { target: { value } })
const disabled = (name: string) =>
  (screen.getByRole('button', { name }) as HTMLButtonElement).disabled
const paste = (cards: Card[]) => set('Paste a checklist', markdown(cards, true))
const output = () => (screen.getByLabelText('Markdown export') as HTMLTextAreaElement).value

it('keeps compact exports as inert text and recovers exact descriptions alongside legacy rows', () => {
  const c = card('A', {
    title: 'First\nline ![thumbnail](image) <!-- agent-board:B:4 -->',
    body: '\n<img src="other"> ![another](asset)\r\n- [x] Literal\n~~~\n&#96; &#38; &#10;\n\nLast',
    owner: 'Private name',
    draft: 'Private note',
  })
  const other = card('B')
  const text = markdown([c, other])
  expect(text).toContain('agent-board-text:A:2')
  expect(text).toContain('agent-board:B:2')
  expect(text).not.toMatch(/!\[|<img|<!-- agent-board:B:4|Private/)
  const view = render(<Markdown>{text}</Markdown>)
  expect(view.container.querySelector('img, a')).toBeNull()
  expect(view.container.querySelectorAll('li').length).toBe(2)
  expect(checklist(text.replaceAll('\n', '\r\n'))).toMatchObject([
    { title: c.title, body: c.body, version: 2, id: 'A' },
    { title: 'B', body: 'Notes', version: 2, id: 'B' },
  ])
  expect(previewImport(text, [c, other]).every((item) => item.reason === 'Keep current card')).toBe(true)
  const legacy = '- [ ] &#10; <!-- agent-board:A:2 -->\n  > &#38; &#96;'
  expect(checklist(legacy)[0]).toMatchObject({ title: '&#10;', body: '&#38; &#96;' })
})

it('round trips structured Unicode, CRLF, task-shaped and fenced content, without copying private context', () => {
  const parent = card('one', { status: 'complete', decision: 'approve' })
  const c = card('two', {
    title: 'Plan\nv2 <!-- agent-board:oops:5 --> &#10; ![img](url)',
    body: 'First\r\n- [x] literal\n~~~\n\n  > Notes\nLast',
    owner: '团队 🌏',
    requirements: 'Use <x>\t== "é"',
    acceptanceCriteria: 'No loss\n\nNo changes',
    dependencies: ['one'],
    source: 'connector',
    reference: 'private-link',
    draft: 'private-draft',
    run: 'private-run',
    history: [
      {
        at: 1,
        version: 1,
        batch: 'private-id',
        sourceVersion: 1,
        from: '',
        to: 'review',
        op: 'annotate',
        note: 'private-note',
      },
    ],
  })
  const text = markdown([c, parent], true)
  expect(text).not.toContain('private-')
  const loaded = checklist(text.replaceAll('\n', '\r\n'))
  expect(loaded).toHaveLength(2)
  expect(loaded[0]).toMatchObject({
    id: c.id,
    version: c.version,
    title: c.title,
    body: c.body,
    details: {
      owner: c.owner,
      requirements: c.requirements,
      acceptanceCriteria: c.acceptanceCriteria,
      dependencies: c.dependencies,
      status: c.status,
      decision: c.decision,
    },
  })
  expect(loaded[1].details).toMatchObject({ status: 'complete', decision: 'approve' })
  expect(previewImport(text, [c, parent]).map((row) => row.reason)).toEqual([
    'Keep current card',
    'Keep current card',
  ])
  expect(previewImport('~~~txt\n' + text.replaceAll('~~~', '###') + '\n~~~', [])).toHaveLength(0)
})

it('exports only selected project fields on opt-in, warns on partial graphs and resets consent on selection changes', () => {
  const ctx = context([
    card('A', { dependencies: ['B'] }),
    card('B', { owner: 'Extra' }),
    card('C', { project: 'other', owner: 'Private' }),
  ])
  render(<Board ctx={ctx} />)
  click('Inspect A')
  click('Export')
  expect(output()).not.toContain('Team')
  fireEvent.click(screen.getByRole('checkbox', { name: /Include owner/ }))
  expect(output()).toContain('Team')
  expect(output()).not.toContain('Extra')
  expect(output()).not.toContain('Private')
  expect(screen.getByRole('alert').textContent).toContain('outside the selection')
  click('Select Working')
  expect(output()).not.toContain('Team')
  expect(ctx.act).not.toHaveBeenCalled()
})

it('includes only the selected prerequisite chain on explicit export consent', () => {
  const ctx = context([
    card('A', { dependencies: ['B', 'C'] }),
    card('B', { dependencies: ['C'] }),
    card('C', { draft: 'Local draft', owner: 'Graphics' }),
    card('Extra', { dependencies: ['A'] }),
  ])
  render(<Board ctx={ctx} />)
  click('Inspect A')
  click('Export')
  const rich = screen.getByLabelText(/Include owner/)
  fireEvent.click(rich)
  expect(checklist(output())).toHaveLength(1)
  fireEvent.click(screen.getByLabelText(/Include prerequisite cards/))
  expect(checklist(output()).map((c) => c.id)).toEqual(['A', 'B', 'C'])
  expect(output()).toContain('Graphics')
  expect(output()).not.toMatch(/Local draft|Extra/)
  expect(screen.queryByRole('alert')).toBeNull()
  fireEvent.click(rich)
  fireEvent.click(rich)
  expect(checklist(output())).toHaveLength(1)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('keeps local details when only a heading is supplied and allows explicit structured clearing', () => {
  const local = [card('A', { body: 'Keep this' })]
  const rows = previewImport('- [ ] Revised <!-- agent-board:A:2 -->', local)
  expect(rows[0].proposed).toEqual({ op: 'edit', entry: 'A', version: 2, title: 'Revised' })
  const clear = previewImport(markdown([card('A', { body: '' })], true), local)
  expect(clear[0].proposed).toEqual({ op: 'edit', entry: 'A', version: 2, body: '' })
})

it('syncs only selected updates and explicitly resolved fields, excluding new and closed tasks', async () => {
  const ctx = context([
    card('A'),
    card('B', { version: 3 }),
    card('C', { status: 'complete', decision: 'approve' }),
    card('Other'),
  ])
  render(<Board ctx={ctx} />)
  for (const name of ['A', 'B', 'C']) fireEvent.click(screen.getByLabelText('Select ' + name))
  set('Import tasks', 'checklist')
  set(
    'Paste a checklist',
    markdown(
      [
        card('A', { title: 'New heading' }),
        card('B', { owner: 'New team', body: 'Old text' }),
        card('C', { title: 'Reopen me' }),
        card('Other', { title: 'Outside selection' }),
      ],
      true,
    ) + '\n- [ ] Extra task',
  )
  expect(disabled('Import 1')).toBe(false)
  fireEvent.click(screen.getByLabelText(/Sync selected cards only/))
  expect(screen.getByText(/3 matched · 2 excluded/)).toBeTruthy()
  expect(screen.queryByText('Add separate copy')).toBeNull()
  expect(disabled('Import 0')).toBe(true)
  click('Choose matching updates')
  expect(disabled('Import 1')).toBe(false)
  set('Import choice 2', 'merge')
  expect(disabled('Import 1')).toBe(true)
  fireEvent.click(screen.getByLabelText('Use incoming owner'))
  click('Import 2')
  await waitFor(() =>
    expect(ctx.act).toHaveBeenCalledExactlyOnceWith({
      kind: 'board',
      change: {
        permission: 3,
        items: [
          { op: 'edit', entry: 'A', version: 2, title: 'New heading' },
          { op: 'edit', entry: 'B', version: 3, owner: 'New team' },
        ],
      },
    }),
  )
})

it('requires a fresh sync preview when the selection changes and keeps new tasks excluded on exit', () => {
  const ctx = context([card('A'), card('B')])
  render(<Board ctx={ctx} />)
  click('Inspect A')
  set('Import tasks', 'checklist')
  set('Paste a checklist', '- [ ] Changed <!-- agent-board:A:2 -->\n- [ ] New')
  fireEvent.click(screen.getByLabelText(/Sync selected cards only/))
  click('Choose matching updates')
  expect(disabled('Import 1')).toBe(false)
  click('Inspect B')
  expect(screen.getByRole('alert').textContent).toContain('changed')
  click('Refresh preview')
  expect(disabled('Import 0')).toBe(true)
  fireEvent.click(screen.getByLabelText(/Sync selected cards only/))
  expect(disabled('Import 0')).toBe(true)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('downloads exactly the reviewed text and revokes local object URLs', async () => {
  const ctx = context([card('A', { title: 'Hello\u2028there', draft: 'private' })])
  const create = vi.fn((_file: Blob) => 'blob:local')
  const revoke = vi.fn()
  vi.useFakeTimers()
  vi.stubGlobal('URL', { createObjectURL: create, revokeObjectURL: revoke })
  const names: string[] = []
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    names.push(this.download)
  })
  render(<Board ctx={ctx} />)
  click('Export')
  const plain = output()
  click('Download Markdown')
  fireEvent.click(screen.getByRole('checkbox', { name: /Include owner/ }))
  const rich = output()
  click('Download Markdown')
  expect(names).toEqual(['checklist.md', 'board.md'])
  expect(rich).not.toContain('private')
  expect(checklist(rich)[0].title).toBe('Hello\u2028there')
  vi.advanceTimersByTime(30000)
  expect(revoke).toHaveBeenCalledTimes(2)
  vi.useRealTimers()
  const contents = await Promise.all(
    create.mock.calls.map(
      ([file]) =>
        new Promise<string>((resolve, reject) => {
          const reader = new FileReader()
          reader.onerror = () => reject(reader.error)
          reader.onload = () => resolve(String(reader.result))
          reader.readAsText(file)
        }),
    ),
  )
  expect(contents).toEqual([plain, rich])
  expect(ctx.act).not.toHaveBeenCalled()
})

it('remaps only requested copies and refuses missing or cyclic prerequisites before submit', () => {
  const a = card('A', { dependencies: ['B'] }),
    b = card('B')
  const rows = previewImport(markdown([a, b], true), [])
  expect(prepareImport(rows, {}, []).edits).toEqual([])
  expect(prepareImport(rows, { 0: { mode: 'copy' } }, []).error).toContain('missing prerequisite')
  const copied = prepareImport(rows, { 0: { mode: 'copy' }, 1: { mode: 'copy' } }, [])
  expect(copied.error).toBeUndefined()
  expect(copied.edits[0].dependencies).toEqual(['@1'])
  expect(prepareImport(rows, { 0: { mode: 'copy' } }, [b]).edits[0].dependencies).toEqual(['B'])
  const cycle = previewImport(markdown([a, { ...b, dependencies: ['A'] }], true), [])
  expect(prepareImport(cycle, { 0: { mode: 'copy' }, 1: { mode: 'copy' } }, []).error).toContain(
    'cycle',
  )
  const update = previewImport(markdown([a], true), [card('A')])
  expect(
    prepareImport(update, { 0: { mode: 'proposed' } }, [card('A'), { ...b, dependencies: ['A'] }])
      .error,
  ).toContain('cycle')
})

it('holds malformed records for repair, including oversized data, bad references and unexpected fields', () => {
  const text = markdown([card('A')], true)
  for (const bad of [
    text.trimEnd().slice(0, -3),
    text.replace('v2:', 'v3:'),
    text.replace('A:2', 'A:0'),
    text.replace('Team', 'X'.repeat(101)),
    text.replace('Offline', 'é'.repeat(2049)),
    text.replace('"body":', '"run":"ignore","body":'),
    text.replace('incomplete', 'approve'),
    text.replace('[]', '["duplicate","duplicate"]'),
    text.replace('Team', 'A\\u202e'),
    text.replace(/<!--.*-->/, ''),
    text + text,
  ]) {
    const rows = previewImport(bad, [card('A')])
    expect(rows[0].invalid).toBe(true)
    expect(prepareImport(rows, { 0: { mode: 'copy' } }, []).edits).toHaveLength(0)
  }
})

it('requires explicit conflict resolution and patches only the chosen fields at the reviewed version', async () => {
  const ctx = context([
    card('A', { body: 'Local body', owner: 'Local', version: 5, run: 'local-only' }),
  ])
  render(<Board ctx={ctx} />)
  set('Import tasks', 'checklist')
  paste([card('A', { body: 'Changed', owner: 'Incoming', requirements: '' })])
  expect(disabled('Import 0')).toBe(true)
  set('Import choice 1', 'merge')
  expect(disabled('Import 0')).toBe(true)
  fireEvent.click(screen.getByLabelText('Use incoming owner'))
  fireEvent.click(screen.getByLabelText('Use incoming requirements'))
  click('Import 1')
  await waitFor(() =>
    expect(ctx.act).toHaveBeenCalledExactlyOnceWith({
      kind: 'board',
      change: {
        permission: 3,
        items: [
          {
            op: 'edit',
            entry: 'A',
            version: 5,
            owner: 'Incoming',
            requirements: '',
          },
        ],
      },
    }),
  )
  expect(ctx.insert).not.toHaveBeenCalled()
})

it('suspends import on a concurrent change, clears choices on refresh and never mutates completed work', () => {
  const ctx = context([card('A')])
  const ui = render(<Board ctx={ctx} />)
  set('Import tasks', 'checklist')
  paste([card('A', { title: 'Revised' })])
  set('Import choice 1', 'proposed')
  expect(disabled('Import 1')).toBe(false)
  ctx.state.board = [card('A', { status: 'complete', decision: 'approve', version: 3 })]
  ui.rerender(<Board ctx={ctx} />)
  expect(screen.getByRole('alert').textContent).toContain('board changed')
  expect(disabled('Import 0')).toBe(true)
  click('Refresh preview')
  expect(screen.getByText('Reopen before editing')).toBeTruthy()
  expect(screen.queryByText('Resolve field conflicts')).toBeNull()
  expect(disabled('Import 0')).toBe(true)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('creates new tasks in a single scoped batch and never treats imported approval as an action', async () => {
  const ctx = context([])
  render(<Board ctx={ctx} />)
  set('Import tasks', 'checklist')
  paste([
    card('A', { dependencies: ['B'] }),
    card('B', { status: 'complete', decision: 'approve' }),
  ])
  click('Copy all versioned tasks')
  expect(screen.getByText('New card · Review')).toBeTruthy()
  click('Import 2')
  await screen.findByRole('status')
  const call = vi.mocked(ctx.act).mock.calls[0][0]
  expect(call).toMatchObject({
    kind: 'board',
    change: {
      permission: 3,
      items: [
        { op: 'create', source: 'checklist', owner: 'Team', dependencies: ['@1'], title: 'A' },
        {
          op: 'create',
          source: 'checklist',
          checked: true,
          imported: { version: 2, status: 'complete', decision: 'approve' },
        },
      ],
    },
  })
  expect(ctx.act).toHaveBeenCalledTimes(1)
  expect(ctx.insert).not.toHaveBeenCalled()
})

it('rejects invalid UTF-8 and oversize files without submitting stale input', async () => {
  const submit = vi.fn()
  render(<BoardImport cards={[]} submit={submit} close={vi.fn()} />)
  set('Paste a checklist', '- [ ] Previous')
  fireEvent.change(screen.getByLabelText('Choose a Markdown file'), {
    target: { files: [{ size: 1, arrayBuffer: async () => new Uint8Array([255]).buffer }] },
  })
  expect((await screen.findByRole('alert')).textContent).toContain('UTF-8')
  expect(disabled('Import 0')).toBe(true)
  set('Paste a checklist', '- [ ] Previous')
  fireEvent.change(screen.getByLabelText('Choose a Markdown file'), {
    target: { files: [{ size: 256001 }] },
  })
  expect(disabled('Import 0')).toBe(true)
  expect(submit).not.toHaveBeenCalled()
})
