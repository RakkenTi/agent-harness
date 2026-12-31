// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import type { Context } from '../src/App'
import { Knowledge } from '../src/Knowledge'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
afterEach(() => {
  cleanup()
  ipc.mockReset()
})

const scope = { project: 'sample', chat: 'conversation', branch: 'main', expected: 3 }
const base = { ...scope, permission: 2 }
const ctx = () =>
  ({
    scope,
    project: {
      id: scope.project,
      name: 'Example',
      permission: base.permission,
      trusted: false,
      files: 10,
      git: true,
    },
    state: {
      chats: [{ id: scope.chat, project: scope.project, revision: 3, branch: scope.branch }],
      settings: [{ id: 'global' }],
      runs: [
        { id: 'visible', project: scope.project, branch: scope.branch, chat: scope.chat },
        { id: 'hidden', project: 'elsewhere', branch: 'other', chat: 'private' },
      ],
      attempts: [
        {
          id: 'attempt',
          project: scope.project,
          chat: scope.chat,
          branch: scope.branch,
          run: 'visible',
          task: 'worker',
        },
      ],
    },
    cap: { inventory: { node: { owner: 'missing' }, git: { owner: 'external', version: '2.5' } } },
    panel: vi.fn(),
    follow: vi.fn(),
    inspect: vi.fn(),
    act: vi.fn(),
    insert: vi.fn(),
    probe: vi.fn(),
  }) as unknown as Context
const entry = {
  id: 'arch',
  digest: 'observed',
  revision: 2,
  at: 100,
  pinned: false,
  edited: false,
  title: 'Project architecture',
  body: 'Packages depend on core.',
  kind: 'onboarding',
  origin: 'file',
  source: 'docs/architecture.md',
  line: 4,
  sourceDigest: 'original',
  freshness: 'current',
}
const note = {
  id: 'tips',
  digest: 'typed',
  revision: 1,
  at: 200,
  pinned: true,
  edited: true,
  title: 'Testing guide',
  body: 'Use local fixtures.',
  kind: 'note',
  origin: 'manual',
  freshness: 'manual',
}
const issue = {
  id: 'issue',
  digest: 'failed',
  revision: 1,
  at: 100,
  pinned: false,
  edited: false,
  title: 'Build blocked',
  body: 'Read the attempt history.',
  kind: 'failure',
  origin: 'failure',
  record: 'attempt',
  run: 'visible',
  freshness: 'current',
}
function catalog(...items: object[]) {
  return { items, partial: false, refreshedAt: 100, canScan: true }
}
const button = (name: RegExp | string) => screen.getByRole('button', { name })
const click = (name: RegExp | string) => fireEvent.click(button(name))
const fill = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
const message = (op: string, args: object = {}) => [
  'knowledge',
  { request: { ...base, op, ...args } },
]
async function mount(...items: object[]) {
  const context = ctx()
  ipc.mockResolvedValueOnce(catalog(...items))
  render(<Knowledge ctx={context} />)
  await screen.findByText('Refresh sources')
  return context
}
it('loads a scoped local list only and checks new sources on deliberate refresh', async () => {
  const context = ctx()
  ipc
    .mockResolvedValueOnce({ ...catalog(), refreshedAt: null })
    .mockResolvedValueOnce({ ...catalog(entry), partial: true })
  render(<Knowledge ctx={context} />)
  await screen.findByText('Start your project guide')
  expect(ipc.mock.calls).toEqual([message('list')])
  click('Refresh sources')
  await screen.findByText(/Partial results/)
  click(/^Project architecture/)
  expect(screen.getByText('Packages depend on core.')).toBeTruthy()
  expect(screen.getAllByText(/docs\/architecture.md · Line 4/).length).toBeGreaterThan(0)
  expect(screen.getByText('original')).toBeTruthy()
  click('Preview current file')
  expect(context.inspect).toHaveBeenCalledExactlyOnceWith({
    type: 'file',
    id: entry.source,
    label: entry.source,
    project: scope.project,
  })
  expect(context.insert).not.toHaveBeenCalled()
  expect(ipc.mock.calls).toEqual([message('list'), message('refresh')])
})
it('separates detected engines and tool requirements from installation status and plugin consent', async () => {
  const context = await mount(
    { ...entry, id: 'tool', kind: 'tool', source: 'package.json', title: 'JavaScript package' },
    { ...entry, id: 'engine', kind: 'engine', source: 'project.godot', title: 'Game engine' },
    {
      ...entry,
      id: 'removed',
      kind: 'tool',
      source: 'Cargo.toml',
      freshness: 'missing',
      title: 'Old manifest',
    },
  )
  fireEvent.click(screen.getByText('Tools & extensions'))
  expect(screen.getByText('Node.js')).toBeTruthy()
  expect(screen.getByText('Missing')).toBeTruthy()
  expect(screen.getByText('2.5')).toBeTruthy()
  expect(screen.getByText('Unchecked')).toBeTruthy()
  expect(screen.getByText('Off')).toBeTruthy()
  expect(screen.queryByText('Rust and Cargo')).toBeNull()
  click('Manage tools and plugins')
  expect(context.panel).toHaveBeenCalledWith('settings')
  expect(context.probe).not.toHaveBeenCalled()
  expect(context.act).not.toHaveBeenCalled()
  expect(ipc).toHaveBeenCalledTimes(1)
})
it('shows first-open setup hints and missing inventory without probing or reading sources', async () => {
  const context = ctx()
  context.project.kind = 'Node'
  ipc.mockResolvedValueOnce({ ...catalog(), refreshedAt: null })
  render(<Knowledge ctx={context} />)
  fireEvent.click(await screen.findByText('Tools & extensions'))
  expect(screen.getByText(/Node.js was suggested when the folder was added/)).toBeTruthy()
  expect(screen.getByText(/Check Node.js in tool settings/)).toBeTruthy()
  expect(ipc.mock.calls).toEqual([message('list')])
  expect(context.probe).not.toHaveBeenCalled()
})
it('links engine versions and C# requirements only to current project sources', async () => {
  const context = ctx()
  context.project.kind = 'Godot'
  const godot = {
    ...entry,
    id: 'engine',
    kind: 'engine',
    title: 'Project engine',
    source: 'project.godot',
    line: 8,
    signals: { version: '4.6', dotnet: true },
  }
  ipc
    .mockResolvedValueOnce(catalog(godot))
    .mockResolvedValueOnce(catalog({ ...godot, freshness: 'missing' }))
  render(<Knowledge ctx={context} />)
  fireEvent.click(await screen.findByText('Tools & extensions'))
  expect(screen.getByText(/project.godot · Line 8 · Version reference 4.6/)).toBeTruthy()
  expect(screen.getByText('.NET')).toBeTruthy()
  click('Refresh sources')
  await screen.findByText('Source check complete.')
  expect(screen.queryByText(/Version reference 4\.6/)).toBeNull()
  expect(screen.queryByText('.NET')).toBeNull()
  expect(screen.queryByText('Godot')).toBeNull()
  expect(context.probe).not.toHaveBeenCalled()
})
it('distinguishes metadata-only Blender evidence from a whole file digest', async () => {
  await mount({
    ...entry,
    source: 'scene.blend',
    metadataOnly: true,
    title: 'Blender file',
    kind: 'tool',
  })
  fireEvent.click(screen.getByText('Tools & extensions'))
  expect(screen.getAllByText('Blender').length).toBeGreaterThan(0)
  click(/^Blender file/)
  expect(screen.getByText(/Only the file signature/)).toBeTruthy()
  expect(screen.getByText('Header and metadata digest')).toBeTruthy()
  expect(screen.queryByText('Source digest')).toBeNull()
})
it('discovers skills only on request, scopes sharing and keeps instruction bodies out of onboarding', async () => {
  const context = ctx()
  context.project.trusted = true
  ipc.mockResolvedValueOnce(catalog()).mockResolvedValueOnce({
    canShare: true,
    skipped: true,
    items: [
      {
        id: 'saved',
        kind: 'skill',
        scope: 'chat',
        shared: 2,
        title: 'Naming',
        body: 'Sensitive instructions',
      },
      { id: 'old', kind: 'skill', shared: 1, title: 'Testing', body: 'Other instructions' },
      {
        id: 'file',
        kind: 'skill',
        shared: 2,
        title: 'Guide',
        source: '.agents/skills/example/SKILL.md',
      },
      { id: 'prompt', kind: 'prompt', title: 'A prompt' },
    ],
  })
  render(<Knowledge ctx={context} />)
  fireEvent.click(await screen.findByText('Tools & extensions'))
  expect(ipc).toHaveBeenCalledTimes(1)
  click('Find skills')
  await screen.findByText(/3 found · 1 shared at last check/)
  expect(screen.getByText(/Some files were skipped/)).toBeTruthy()
  expect(screen.getByText(/SKILL.md/)).toBeTruthy()
  expect(screen.queryByText('A prompt')).toBeNull()
  expect(screen.queryByText('Sensitive instructions')).toBeNull()
  expect(ipc.mock.calls).toEqual([
    message('list'),
    ['library', { request: { ...base, op: 'list' } }],
  ])
  click('Open skills and prompts')
  expect(context.panel).toHaveBeenCalledWith('library')
  expect(context.act).not.toHaveBeenCalled()
  expect(context.insert).not.toHaveBeenCalled()
})
it('requires confirmation and the exact observed digest to replace a decision note', async () => {
  const row = {
    ...entry,
    title: 'Decision note',
    source: undefined,
    origin: 'decision',
    kind: 'decision',
    edited: true,
    freshness: 'stale',
    comparison: { title: 'New decision', body: 'Updated requirement', digest: 'next' },
  }
  await mount(row)
  click(/^Decision note/)
  fireEvent.click(screen.getByText('Compare with current source'))
  expect(screen.getByText('New decision')).toBeTruthy()
  click('Replace local note…')
  click('Keep editing')
  expect(ipc).toHaveBeenCalledTimes(1)
  click('Replace local note…')
  ipc.mockResolvedValueOnce(
    catalog({
      ...row,
      title: 'New decision',
      body: 'Updated requirement',
      edited: false,
      freshness: 'current',
    }),
  )
  click('Discard note and use source')
  await screen.findByText('Updated this entry from its source.')
  expect(ipc.mock.calls[1]).toEqual(message('useSource', { id: row.id, digest: row.digest }))
})
it('shows confidence and reconciles a changed reference only after explicit comparison', async () => {
  const edited = { ...entry, edited: true }
  const stale = {
    ...edited,
    freshness: 'stale',
    comparison: { source: entry.source, line: 8, body: 'Updated extract', digest: 'new' },
  }
  const context = await mount(stale)
  ipc.mockResolvedValueOnce(catalog({ ...edited, digest: 'updated', line: 8, sourceDigest: 'new' }))
  click(/1 changed or missing/)
  click(/^Project architecture/)
  expect(screen.getByText(/Review needed/)).toBeTruthy()
  fireEvent.click(screen.getByText('Compare with current source'))
  expect(screen.getByText('Updated extract')).toBeTruthy()
  expect(ipc).toHaveBeenCalledTimes(1)
  click('Keep note and mark source reviewed')
  await screen.findByText(/Source reference updated/)
  expect(screen.getByText(entry.body)).toBeTruthy()
  expect(screen.getByText(/Owner note/)).toBeTruthy()
  expect(screen.queryByText('Updated extract')).toBeNull()
  expect(ipc.mock.calls).toEqual([
    message('list'),
    message('reviewSource', { id: entry.id, digest: entry.digest }),
  ])
  expect(context.act).not.toHaveBeenCalled()
})
it('shows stale and missing sources, narrows by path, and avoids previewing missing files', async () => {
  await mount(
    { ...entry, freshness: 'stale', edited: true },
    { ...entry, id: 'missing', title: 'Vanished', freshness: 'missing', source: 'lost.md' },
    note,
  )
  click(/2 changed or missing/)
  expect(screen.queryByText(note.title)).toBeNull()
  fill('Search project knowledge', 'lost.md')
  click(/^Vanished/)
  expect(screen.queryByText('Preview current file')).toBeNull()
  click('Clear filters')
  fill('Knowledge category', 'guide')
  click(/^Project architecture/)
  expect(screen.getByText(/Review the original source/)).toBeTruthy()
  expect(screen.getByText(/Source changed · Edited locally/)).toBeTruthy()
})
it('adds a pinned note, preserves indentation, and enforces byte limits for multibyte content', async () => {
  ipc
    .mockResolvedValueOnce({ ...catalog(), canScan: false })
    .mockResolvedValueOnce({ ...catalog(note), canScan: false })
  render(<Knowledge ctx={ctx()} />)
  await screen.findByText('Refresh history')
  click('Add note')
  fill('Title', 'é'.repeat(51))
  fill('Details', 'ok')
  expect((button('Save note') as HTMLButtonElement).disabled).toBe(true)
  fill('Title', '  Testing guide  ')
  fill('Details', 'é'.repeat(2049))
  expect((button('Save note') as HTMLButtonElement).disabled).toBe(true)
  fill('Details', '  Use local fixtures.')
  fireEvent.click(screen.getByLabelText('Pin to top'))
  click('Save note')
  await screen.findByText('Saved in project knowledge.')
  expect(ipc.mock.calls).toEqual([
    message('list'),
    message('save', { title: note.title, body: '  Use local fixtures.', pinned: true }),
  ])
  expect(button(/Unpin Testing guide/)).toBeTruthy()
})
it('preserves user input on conflict and never submits a stale edit over a replacement', async () => {
  await mount(entry)
  click(/^Project architecture/)
  click('Edit entry')
  fill('Details', 'My updated text')
  ipc
    .mockRejectedValueOnce('Source changed since opening.')
    .mockResolvedValueOnce(catalog({ ...entry, digest: 'new' }))
  click('Save changes')
  await screen.findByText(/Source changed since opening/)
  expect(screen.getByDisplayValue('My updated text')).toBeTruthy()
  click('Reload entries')
  await screen.findByText(/Cancel to review/)
  expect((button('Save changes') as HTMLButtonElement).disabled).toBe(true)
  click('Cancel')
  expect(ipc.mock.calls).toEqual([
    message('list'),
    message('save', {
      id: entry.id,
      digest: entry.digest,
      title: entry.title,
      body: 'My updated text',
      pinned: false,
    }),
    message('list'),
  ])
})
it('sends only the matching revision digest for pin and confirmed removal', async () => {
  await mount(entry)
  ipc
    .mockResolvedValueOnce(catalog({ ...entry, pinned: true, digest: 'pinned' }))
    .mockResolvedValueOnce(catalog())
  click(/Pin Project architecture/)
  await screen.findByText('Pinned locally.')
  click(/^Project architecture/)
  click('Remove')
  expect(screen.getByText(/original source stays intact/)).toBeTruthy()
  click('Cancel')
  expect(ipc).toHaveBeenCalledTimes(2)
  click('Remove')
  click('Confirm removal')
  await screen.findByText('Entry removed.')
  expect(ipc.mock.calls).toEqual([
    message('list'),
    message('pin', { id: entry.id, digest: entry.digest, pinned: true }),
    message('remove', { id: entry.id, digest: 'pinned' }),
  ])
})
it('limits diagnosis to the current run scope and lets the user record a solution', async () => {
  const decision = {
    ...issue,
    kind: 'decision',
    origin: 'decision',
    title: 'Choose local storage',
    run: 'hidden',
    id: 'different',
    record: 'other',
  }
  const context = await mount(issue, decision)
  click(/^Choose local storage/)
  expect(screen.queryByText('Open related work')).toBeNull()
  click('Design decisions')
  expect(context.panel).toHaveBeenCalledWith('decisions')
  fill('Knowledge category', 'failure')
  click(/^Build blocked/)
  click('Diagnose attempt')
  expect(context.follow).toHaveBeenCalledWith('visible', 'diagnostics', {
    task: 'worker',
    attempt: 'attempt',
  })
  click('Edit issue or add solution')
  fill('Details', 'Resolved by updating a fixture.')
  ipc.mockResolvedValueOnce(
    catalog({ ...issue, body: 'Resolved by updating a fixture.', edited: true }),
  )
  click('Save changes')
  await screen.findByText('Resolved by updating a fixture.')
  expect(ipc.mock.calls.at(-1)).toEqual(
    message('save', {
      id: issue.id,
      digest: issue.digest,
      title: issue.title,
      body: 'Resolved by updating a fixture.',
      pinned: false,
    }),
  )
})
it('drops delayed responses when permissions change and hides knowledge without read access', async () => {
  let finish!: (v: unknown) => void
  ipc
    .mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve
      }),
    )
    .mockResolvedValueOnce(catalog(note))
  const context = ctx()
  const ui = render(<Knowledge ctx={context} />)
  ui.rerender(<Knowledge ctx={{ ...context, project: { ...context.project, permission: 4 } }} />)
  await screen.findByText(note.title)
  await act(async () => finish(catalog(entry)))
  expect(screen.queryByText(entry.title)).toBeNull()
  ui.rerender(<Knowledge ctx={{ ...context, project: { ...context.project, denied: ['read'] } }} />)
  expect(screen.queryByText(note.title)).toBeNull()
  expect(screen.getByText(/with read access/)).toBeTruthy()
  expect(ipc).toHaveBeenCalledTimes(2)
})

function recovered() {
  const context = ctx()
  const run = context.state.runs[0]
  Object.assign(run, {
    permission: 2,
    status: 'completed',
    technical: 'verified',
    revision: 3,
    commit: 'a'.repeat(40),
    testedTree: 'b'.repeat(40),
  })
  const row = { project: scope.project, chat: scope.chat, run: run.id, branch: scope.branch }
  const first = context.state.attempts[0]
  first.revision = 1
  context.state.attempts.push({ ...first, id: 'later', status: 'completed', at: 20 })
  context.state.tasks = [
    {
      ...row,
      id: 'worker',
      role: 'implementer',
      revision: 1,
      status: 'completed',
    } as Context['state']['tasks'][number],
  ]
  context.state.receipts = [
    {
      ...row,
      id: 'receipt',
      kind: 'integration',
      workspace: 'candidate',
      commit: run.commit,
      tree: run.testedTree,
    },
  ]
  context.state.evidence = [
    {
      ...row,
      id: 'proof',
      kind: 'workspace',
      revision: 3,
      workspace: 'candidate',
      tree: run.testedTree,
      accessible: true,
      status: 'passed',
    },
  ]
  const outcome = {
    status: 'verified',
    attempt: 'later',
    at: 20,
    revision: 3,
    receipt: 'receipt',
    evidence: 'proof',
    commit: run.commit,
    local: true,
  }
  const item = {
    ...issue,
    history: { count: 2, last: 'attempt', task: 'worker', revision: 1, outcome },
  }
  return { context, item }
}
it('groups failed attempts, searches the verified commit and links only to scoped local evidence', async () => {
  const { context, item } = recovered()
  ipc.mockResolvedValueOnce(catalog(item, note))
  render(<Knowledge ctx={context} />)
  await screen.findByText('2 failed attempts · Verified recovery')
  fill('Knowledge category', 'recovered')
  expect(screen.queryByText(note.title)).toBeNull()
  fill('Search project knowledge', 'aaaaaaaa')
  click(/^Build blocked/)
  expect(screen.getByText('Local file collection completed')).toBeTruthy()
  click('Diagnose attempt')
  click('Inspect completed retry')
  click('Inspect workspace check')
  expect(context.follow).toHaveBeenNthCalledWith(1, 'visible', 'diagnostics', {
    task: 'worker',
    attempt: 'attempt',
  })
  expect(context.follow).toHaveBeenNthCalledWith(2, 'visible', 'activity', {
    task: 'worker',
    attempt: 'later',
  })
  expect(context.follow).toHaveBeenNthCalledWith(3, 'visible', 'check', { evidence: 'proof' })
  expect(ipc.mock.calls).toEqual([message('list')])
  expect(context.insert).not.toHaveBeenCalled()
  expect(context.act).not.toHaveBeenCalled()
})
it('withdraws the verified label and related links as local records become stale or out of scope', async () => {
  const { context, item } = recovered()
  ipc.mockResolvedValueOnce(catalog(item))
  const ui = render(<Knowledge ctx={context} />)
  await screen.findByText('2 failed attempts · Verified recovery')
  click(/^Build blocked/)
  const state = context.state
  const stale = { ...state, evidence: [{ ...state.evidence[0], status: 'stale' }] }
  ui.rerender(<Knowledge ctx={{ ...context, state: stale }} />)
  expect(screen.queryByText('Inspect workspace check')).toBeNull()
  expect(screen.getByText(/No matching verified integration/)).toBeTruthy()
  ui.rerender(
    <Knowledge
      ctx={{
        ...context,
        state: { ...state, attempts: state.attempts.map((a) => ({ ...a, branch: 'other' })) },
      }}
    />,
  )
  expect(screen.queryByText('Inspect completed retry')).toBeNull()
  expect(screen.queryByText('Diagnose attempt')).toBeNull()
  expect(screen.getByText(/No confirmed recovery/)).toBeTruthy()
  expect(ipc.mock.calls).toEqual([message('list')])
})
