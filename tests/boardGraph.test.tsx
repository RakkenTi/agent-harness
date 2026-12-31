// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import type { Context } from '../src/App'
import { Board } from '../src/Board'
import { dependencyGraph } from '../src/boardDependencies'
import { revisionText, type Card } from '../src/boardModel'

afterEach(cleanup)
const card = (id: string, extra: Partial<Card> = {}): Card => ({
  id,
  title: id,
  body: '',
  at: 1,
  version: 2,
  status: 'review',
  source: 'manual',
  reference: '',
  sourceVersion: 0,
  run: '',
  project: 'demo',
  chat: 'chat',
  draft: '',
  decision: '',
  history: [],
  dependencies: [],
  ...extra,
})
const approved = (id: string, dependencies: string[] = []) =>
  card(id, { status: 'complete', decision: 'approve', dependencies })
const metadata = {
  owner: 'Studio',
  requirements: 'Static export',
  acceptanceCriteria: 'Opens offline',
}
const context = (board: Card[]) =>
  ({
    project: { id: 'demo', permission: 4 },
    scope: { project: 'demo', chat: 'chat', branch: 'main' },
    state: { board, chats: [], messages: [], runs: [], connector: [], evidence: [] },
    act: vi.fn().mockResolvedValue({}),
    insert: vi.fn(),
  }) as unknown as Context
const btn = (name: string | RegExp) => screen.getByRole('button', { name })
const click = (name: string | RegExp) => fireEvent.click(btn(name))
const disabled = (name: string) => (btn(name) as HTMLButtonElement).disabled
const edit = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
const value = (label: string) => (screen.getByLabelText(label) as HTMLTextAreaElement).value
const command = (item: unknown) => ({ kind: 'board', change: { permission: 4, items: [item] } })

it('restores mixed proposals across restart without granting approval or ignoring new blockers', async () => {
  const ctx = context([card('A'), card('B')])
  const before = render(<Board ctx={ctx} />)
  click('Select Review')
  click('Decide individually')
  edit('Decision for A', 'approve')
  edit('Decision for B', 'revise')
  edit('Feedback for B', 'More contrast')
  click('Save review for later')
  await screen.findByText('Review saved for later. No decisions applied.')
  expect(ctx.act).toHaveBeenCalledWith({ kind:'board', change: { permission:4, items:[
    {entry:'A',version:2,op:'draft',draftDecision:'approve',note:''},
    {entry:'B',version:2,op:'draft',draftDecision:'revise',note:'More contrast'},
  ]}})
  before.unmount()
  const group = { version:3, count:2, batch:'saved' }
  const resumed = context([
    card('A', {version:3, draftReview:{...group,decision:'approve'},dependencies:['P']}),
    card('B', {version:3, draftReview:{...group,decision:'revise'},draft:'More contrast'}),
    card('P'),
  ])
  render(<Board ctx={resumed} />)
  click('Resume review · 2')
  expect(value('Decision for A')).toBe('approve')
  expect(value('Feedback for B')).toBe('More contrast')
  expect(disabled('Save decisions · 2')).toBe(true)
  expect(resumed.act).not.toHaveBeenCalled()
  edit('Decision for A','')
  click('Save decisions · 1')
  await waitFor(() => expect(resumed.act).toHaveBeenCalledWith(command({
    entry:'B',version:3,op:'revise',note:'More contrast',
  })))
})

it('records mixed decisions atomically while leaving approvals and skipped drafts untouched', async () => {
  const ctx = context([
    approved('Keep'),
    card('Accept', { draft: 'Great' }),
    card('Improve', { status: 'complete', decision: 'reject' }),
    card('Drop'),
    card('Later', { draft: 'Hold for later' }),
  ])
  vi.mocked(ctx.act).mockRejectedValueOnce(new Error('Refresh necessary'))
  render(<Board ctx={ctx} />)
  click('Select Review')
  fireEvent.click(screen.getByLabelText('Select Keep'))
  fireEvent.click(screen.getByLabelText('Select Improve'))
  edit('Shared feedback', 'Keep separate')
  click('Decide individually')
  expect(screen.queryByLabelText('Decision for Keep')).toBeNull()
  edit('Decision for Accept', 'approve')
  edit('Decision for Improve', 'revise')
  edit('Decision for Drop', 'reject')
  expect(disabled('Save decisions · 3')).toBe(true)
  edit('Feedback for Improve', 'é'.repeat(2001))
  expect(disabled('Save decisions · 3')).toBe(true)
  edit('Feedback for Improve', 'Fix layout')
  click('Save decisions · 3')
  await screen.findByText('Refresh necessary')
  expect(value('Feedback for Improve')).toBe('Fix layout')
  click('Save decisions · 3')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenLastCalledWith({
    kind: 'board',
    change: {
      permission: 4,
      items: [
        { entry: 'Accept', op: 'approve', version: 2, note: 'Great' },
        { entry: 'Improve', op: 'revise', version: 2, note: 'Fix layout' },
        { entry: 'Drop', op: 'reject', version: 2, note: '' },
      ],
    },
  })
  expect(ctx.insert).not.toHaveBeenCalled()
})

it('checks the proposed approval subset and discards decisions after concurrent edits', () => {
  const ctx = context([card('Page', { dependencies: ['Layout'] }), card('Layout')])
  const view = render(<Board ctx={ctx} />)
  click('Select Review')
  click('Decide individually')
  edit('Decision for Page', 'approve')
  edit('Decision for Layout', 'revise')
  edit('Feedback for Layout', 'Check dimensions')
  expect(disabled('Save decisions · 2')).toBe(true)
  edit('Decision for Layout', 'approve')
  expect(disabled('Save decisions · 2')).toBe(false)
  ctx.state.board = [card('Page', { dependencies: ['Layout'] }), card('Layout', { version: 4 })]
  view.rerender(<Board ctx={ctx} />)
  expect(screen.queryByText(/Save decisions/)).toBeNull()
  click('Use current versions')
  click('Decide individually')
  expect(value('Decision for Page')).toBe('')
  expect(ctx.act).not.toHaveBeenCalled()
})

it('rechecks ancestor approvals across reopens while allowing unrelated notes', () => {
  const base = { ...approved('Base'), approvalBatch: 'first' }
  const middle = { ...approved('Middle', ['Base']), prerequisiteApprovals: { Base: 'first' } }
  const last = card('End', { dependencies: ['Middle'] })
  const graph = (b: Card) => dependencyGraph([b, middle, last], new Map())
  expect(graph({ ...base, version: 8 }).ready.has(last.id)).toBe(true)
  const opened = { ...card('Base'), approvalBatch: 'first' }
  expect(graph(opened).canApprove([opened, last])).toBe(false)
  const next = graph({ ...base, approvalBatch: 'second' })
  expect(next.canApprove([last])).toBe(false)
  expect(next.ready.has(last.id)).toBe(false)
  expect(next.why(middle)).toContain('Reopen')
})

it('recovers revision groups and drafts only ready work from the chosen batch', () => {
  const requested = (id: string, batch: string, dependencies: string[] = []) =>
    card(id, {
      decision: 'incomplete',
      status: 'backlog',
      dependencies,
      history: [
        {
          from: 'review',
          to: 'backlog',
          batch,
          op: 'revise',
          note: 'Fix ' + id,
          version: 2,
          sourceVersion: 0,
          at: 100,
        },
      ],
    })
  const ready = requested('Header', 'first')
  const pending = requested('Page', 'first', ['Header'])
  const other = requested('Footer', 'second')
  const ctx = context([ready, pending, other, approved('Finished')])
  const view = render(<Board ctx={ctx} />)
  fireEvent.click(screen.getByText('Revision requests · 3'))
  fireEvent.click(screen.getAllByRole('button', { name: 'Select ready revisions · 1' })[0])
  click('Prepare revision draft')
  expect(value('Revision draft')).toContain('Fix Header')
  expect(value('Revision draft')).not.toMatch(/Page|Footer|Finished/)
  ctx.state.board = [approved('Header'), pending, other]
  view.rerender(<Board ctx={ctx} />)
  expect(screen.queryByText('Add to composer')).toBeNull()
  const group = screen.getByText(/Batch first/).closest('section')!
  fireEvent.click(within(group).getByRole('button', { name: 'Select ready revisions · 1' }))
  click('Prepare revision draft')
  expect(value('Revision draft')).toContain('Fix Page')
  expect(value('Revision draft')).not.toMatch(/Header|Footer/)
  expect(ctx.act).not.toHaveBeenCalled()
  expect(ctx.insert).not.toHaveBeenCalled()
})
it('evaluates deep and shared prerequisites, missing cards, rejected cards and cyclic input without recursion', () => {
  const chain = Array.from({ length: 2000 }, (_, n) =>
    approved('task' + n, n ? ['task' + (n - 1)] : []),
  )
  const leaf = card('Leaf', { dependencies: ['task1999', 'task900'] })
  const graph = dependencyGraph([...chain, leaf], new Map())
  expect(graph.ready.has('Leaf')).toBe(true)
  expect(graph.canApprove([leaf])).toBe(true)
  const a = approved('A', ['B']),
    b = approved('B', ['A']),
    root = card('root', { dependencies: ['A', 'gone'] })
  const broken = dependencyGraph(
    [a, b, root, card('rejected', { status: 'complete', decision: 'reject' })],
    new Map(),
  )
  expect(broken.ready.size).toBe(0)
  expect(broken.canApprove([root])).toBe(false)
  expect(broken.upstream(root).map((c) => c.id)).toEqual(['A', 'B'])
  expect(revisionText([approved('Done')], {}, '')).toBe('')
  expect(revisionText([root], {}, '')).toBe('')
})
it('follows prerequisite and dependent links by keyboard without changing review selection', () => {
  const ctx = context([
    card('Finish', { dependencies: ['A', 'B'] }),
    card('A', { dependencies: ['Base'] }),
    card('B'),
    card('Base'),
  ])
  render(<Board ctx={ctx} />)
  click('Inspect Finish')
  click('Dependencies')
  const center = btn(/Inspect this task/)
  center.focus()
  fireEvent.keyDown(center, { key: 'ArrowLeft' })
  expect(document.activeElement).toBe(btn('Follow prerequisites A'))
  fireEvent.keyDown(document.activeElement!, { key: 'End' })
  expect(document.activeElement).toBe(btn('Follow prerequisites B'))
  fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp' })
  expect(document.activeElement).toBe(btn('Follow prerequisites A'))
  click('Follow prerequisites A')
  expect(document.activeElement).toBe(btn(/Inspect this task/))
  expect(value('Focus task')).toBe('A')
  fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight' })
  expect(document.activeElement).toBe(btn('Follow dependents Finish'))
  expect((screen.getByLabelText('Select Finish') as HTMLInputElement).checked).toBe(true)
  click('Back')
  expect(value('Focus task')).toBe('Finish')
  click(/Select upstream blockers/)
  expect(screen.getByText('3 selected')).toBeTruthy()
  expect(ctx.act).not.toHaveBeenCalled()
  expect(ctx.insert).not.toHaveBeenCalled()
})
it('selects visible ready cards independently from blockers and never approves a selection', () => {
  const ctx = context([
    card('Ship', { dependencies: ['Build'] }),
    card('Build', { dependencies: ['Plan'] }),
    card('Plan'),
    card('Extra', { owner: 'Other' }),
    card('Foreign', { project: 'other' }),
  ])
  render(<Board ctx={ctx} />)
  click(/Select blockers/)
  expect((screen.getByLabelText('Select Plan') as HTMLInputElement).checked).toBe(true)
  expect((screen.getByLabelText('Select Build') as HTMLInputElement).checked).toBe(true)
  expect(disabled('Prepare revision draft')).toBe(true)
  expect(disabled('Approve')).toBe(false)
  click(/Select ready/)
  expect((screen.getByLabelText('Select Build') as HTMLInputElement).checked).toBe(false)
  expect((screen.getByLabelText('Select Extra') as HTMLInputElement).checked).toBe(true)
  edit('Search tasks', 'Other')
  click(/Select ready/)
  expect(screen.getByText('1 selected')).toBeTruthy()
  expect(ctx.act).not.toHaveBeenCalled()
  expect(ctx.insert).not.toHaveBeenCalled()
})
it('prevents silent draft inclusion of completed work, even with shared feedback and a selected but unresolved dependency', () => {
  const ctx = context([
    approved('Closed'),
    card('Needed'),
    card('Dependent', { dependencies: ['Needed'] }),
  ])
  render(<Board ctx={ctx} />)
  click('Select Review')
  fireEvent.click(screen.getByLabelText('Select Closed'))
  edit('Shared feedback', 'Comments on all three')
  expect(disabled('Prepare revision draft')).toBe(true)
  expect(screen.getByText(/Reopen this completed/)).toBeTruthy()
  expect(screen.getByText(/Waiting for approved/)).toBeTruthy()
  click(/Keep eligible only/)
  click('Prepare revision draft')
  expect(value('Revision draft')).toContain('Needed')
  for (const s of ['Dependent', 'Closed', 'Comments on all three'])
    expect(value('Revision draft')).not.toContain(s)
  expect(ctx.act).not.toHaveBeenCalled()
  expect(ctx.insert).not.toHaveBeenCalled()
})
it('locks a prepared draft and approval if an indirect approved source becomes unavailable', () => {
  const leaf = card('Leaf', { dependencies: ['Middle'] })
  const base = { ...approved('Base'), run: 'r', sourceVersion: 2 }
  const ctx = context([leaf, approved('Middle', ['Base']), base])
  ctx.state.runs = [
    {
      id: 'r',
      revision: 2,
      status: 'completed',
      project: 'demo',
      objective: 'Test',
    } as Context['state']['runs'][number],
  ]
  const view = render(<Board ctx={ctx} />)
  click('Inspect Leaf')
  click('Prepare revision draft')
  expect(disabled('Add to composer')).toBe(false)
  const next = { ...ctx, state: { ...ctx.state, runs: [] } }
  view.rerender(<Board ctx={next} />)
  expect(screen.queryByText('Add to composer')).toBeNull()
  expect(disabled('Approve')).toBe(true)
  expect(disabled('Prepare revision draft')).toBe(true)
  expect(ctx.insert).not.toHaveBeenCalled()
})
it('validates UTF-8 field sizes on create and only sends human-entered metadata', async () => {
  const ctx = context([])
  render(<Board ctx={ctx} />)
  click('Add task')
  edit('Task title', 'Plan')
  edit('Owner', metadata.owner)
  edit('Requirements', 'é'.repeat(2049))
  edit('Acceptance criteria', metadata.acceptanceCriteria)
  expect(disabled('Save task')).toBe(true)
  edit('Requirements', metadata.requirements)
  click('Save task')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledExactlyOnceWith(
    command({ op: 'create', source: 'manual', title: 'Plan', body: '', ...metadata }),
  )
})
it('shows fields in a preview, allows explicit clearing and retains approved dependencies', async () => {
  const ctx = context([card('Test', { ...metadata, dependencies: ['Done'] }), approved('Done')])
  render(<Board ctx={ctx} />)
  click('Inspect Test')
  click('Prepare revision draft')
  for (const s of Object.values(metadata)) expect(value('Revision draft')).toContain(s)
  click('Edit task')
  edit('Owner', '')
  edit('Acceptance criteria', 'Verified by hand')
  click('Save changes')
  await waitFor(() =>
    expect(ctx.act).toHaveBeenCalledExactlyOnceWith(
      command({
        op: 'edit',
        version: 2,
        entry: 'Test',
        title: 'Test',
        body: '',
        owner: '',
        acceptanceCriteria: 'Verified by hand',
        run: '',
        sourceVersion: 0,
        dependencies: ['Done'],
      }),
    ),
  )
  expect(ctx.insert).not.toHaveBeenCalled()
})
it('restores prior text into a local draft only, leaving current links and version intact until Save', async () => {
  const previous = {
    version: 1,
    title: 'Prior',
    body: 'Text',
    dependencies: ['old'],
    run: 'other',
    sourceVersion: 7,
    ...metadata,
  }
  const ctx = context([
    card('Now', {
      dependencies: ['Done'],
      history: [
        {
          version: 2,
          op: 'edit',
          from: 'review',
          to: 'review',
          note: '',
          at: 1,
          sourceVersion: 0,
          batch: 'batch',
          previous,
        },
      ],
    }),
    approved('Done'),
  ])
  render(<Board ctx={ctx} />)
  click('Inspect Now')
  fireEvent.click(screen.getByText('History · 1'))
  fireEvent.click(screen.getByText('Previous text · v1'))
  click('Restore text as draft')
  expect(ctx.act).not.toHaveBeenCalled()
  expect(value('Task title')).toBe('Prior')
  expect(value('Owner')).toBe('Studio')
  expect(value('Linked run')).toBe('')
  expect(
    within(screen.getByRole('region', { name: 'Review selection' })).getByText('Prerequisites · 1'),
  ).toBeTruthy()
  click('Save changes')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledExactlyOnceWith(
    command({
      op: 'edit',
      entry: 'Now',
      title: 'Prior',
      body: 'Text',
      version: 2,
      ...metadata,
      dependencies: ['Done'],
      run: '',
      sourceVersion: 0,
    }),
  )
})

const revisionWithCheckpoint = (id: string): Card =>
  card(id, {
    status: 'backlog',
    decision: 'incomplete',
    version: 6,
    owner: 'Editor',
    draft: 'Current draft',
    history: [
      {
        op: 'revise',
        version: 3,
        batch: 'review',
        at: 100,
        from: 'review',
        to: 'backlog',
        note: 'Fix the heading',
        sourceVersion: 0,
        checkpoint: {
          name: 'Before review',
          version: 2,
          snapshot: {
            title: id,
            owner: 'Original owner',
            body: '',
            requirements: '',
            acceptanceCriteria: '',
            dependencies: [],
          },
        },
      },
      ...['Old note', 'Use compact spacing', 'Keep private'].map((note, i) => ({
        op: 'annotate',
        version: i === 0 ? 2 : i + 3,
        batch: 'comment',
        at: 110 + i,
        from: 'backlog' as const,
        to: 'backlog' as const,
        note,
        sourceVersion: 0,
      })),
    ],
  })

it('saves named snapshots only on the revision subset and checks names across all cards', async () => {
  const ctx = context([
    { ...revisionWithCheckpoint('Heading'), status: 'review' },
    card('Body', { draft: 'Check size' }),
    card('Ready'),
    approved('Accepted'),
  ])
  render(<Board ctx={ctx} />)
  click('Select Review')
  fireEvent.click(screen.getByLabelText('Select Accepted'))
  click('Decide individually')
  edit('Decision for Heading', 'revise')
  edit('Decision for Body', 'revise')
  edit('Decision for Ready', 'approve')
  fireEvent.click(screen.getByLabelText('Save a checkpoint on each revision request · 2'))
  expect(disabled('Save decisions · 3')).toBe(true)
  edit('Revision checkpoint name', 'BEFORE REVIEW')
  expect(disabled('Save decisions · 3')).toBe(true)
  expect(screen.getByText('A checkpoint already uses this name.')).toBeTruthy()
  edit('Revision checkpoint name', '  Second pass  ')
  click('Save decisions · 3')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledExactlyOnceWith({
    kind: 'board',
    change: {
      permission: 4,
      items: [
        {
          entry: 'Heading',
          version: 6,
          op: 'revise',
          note: 'Current draft',
          checkpointName: 'Second pass',
        },
        {
          entry: 'Body',
          version: 2,
          op: 'revise',
          note: 'Check size',
          checkpointName: 'Second pass',
        },
        { entry: 'Ready', version: 2, op: 'approve', note: '' },
      ],
    },
  })
  expect(ctx.insert).not.toHaveBeenCalled()
})

it('restores only selected fields from a checkpoint saved with a revision', async () => {
  const ctx = context([revisionWithCheckpoint('Heading')])
  render(<Board ctx={ctx} />)
  click('Inspect Heading')
  click('Checkpoints · 1')
  fireEvent.click(screen.getByLabelText('Restore owner'))
  click('Review restore')
  click('Confirm restore')
  await screen.findByRole('status')
  expect(ctx.act).toHaveBeenCalledExactlyOnceWith(
    command({
      op: 'restore',
      entry: 'Heading',
      version: 6,
      checkpointVersion: 2,
      restoreFields: ['owner'],
    }),
  )
})

it('previews only eligible revisions with explicit, scoped follow-up notes and resets on close', () => {
  const ready = revisionWithCheckpoint('Heading')
  const blocked = { ...revisionWithCheckpoint('Locked'), dependencies: ['Heading'] }
  const ctx = context([ready, blocked, approved('Complete')])
  const view = render(<Board ctx={ctx} />)
  fireEvent.click(screen.getByText('Revision requests · 2'))
  click('Preview ready draft')
  expect(value('Revision draft')).toContain('Fix the heading')
  expect(value('Revision draft')).not.toMatch(
    /Locked|Complete|Original owner|Old note|Keep private|Use compact spacing/,
  )
  fireEvent.click(screen.getByText('Include follow-up notes · 0 of 2'))
  fireEvent.click(screen.getByLabelText('Heading · Use compact spacing'))
  expect(value('Revision draft')).toContain('Fix the heading\nUse compact spacing\nCurrent draft')
  click('Hide revision draft')
  click('Prepare revision draft')
  expect(value('Revision draft')).not.toContain('Use compact spacing')
  fireEvent.click(screen.getByText('Include follow-up notes · 0 of 2'))
  fireEvent.click(screen.getByLabelText('Heading · Use compact spacing'))
  const text = value('Revision draft')
  click('Add to composer')
  expect(ctx.insert).toHaveBeenCalledExactlyOnceWith(text)
  expect(text).not.toMatch(/Locked|Original owner|Keep private/)
  expect(ctx.act).not.toHaveBeenCalled()
  ctx.state.board = [{ ...ready, version: 7 }, blocked]
  view.rerender(<Board ctx={ctx} />)
  expect(screen.queryByText('Add to composer')).toBeNull()
})
