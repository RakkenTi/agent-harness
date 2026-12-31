// @vitest-environment jsdom
import { afterEach, it, expect, vi } from 'vitest'
import { cleanup, render, screen, fireEvent, waitFor } from '@testing-library/react'
import { Verification } from '../src/Verification'
import { useReviewInbox } from '../src/reviewDrafts'
import type { Context } from '../src/App'
vi.mock('../src/Layout', () => ({ floating: '' }))
afterEach(cleanup)

function fixture() {
  const scope = { project: 'project', chat: 'chat', branch: 'work', permission: 5 }
  const current = { ...scope, run: 'run', revision: 3, tree: 'candidate' }
  const run = {
    ...current,
    id: 'run',
    status: 'ready_to_test',
    user: 'required',
    technical: 'verified',
    editing: true,
    objective: 'Check the parser',
    testedTree: 'candidate',
    commit: 'a'.repeat(40),
    at: 100,
  }
  return {
    project: { id: 'project', permission: 5, kind: 'Code' },
    act: vi.fn().mockResolvedValue({ revision: 4 }),
    panel: vi.fn(),
    follow: vi.fn(),
    navigate: vi.fn(),
    selection: { run: 'run' },
    state: {
      runs: [run],
      chats: [{ ...scope, id: 'chat', title: 'Parser', revision: 4 }],
      tasks: [
        {
          ...current,
          id: 'owner',
          role: 'implementer',
          status: 'completed',
          paths: ['lib/parser.py'],
          worker: 'creator',
        },
        {
          ...current,
          id: 'tests',
          role: 'verification',
          status: 'completed',
          paths: [],
          criteria: ['runtime-python'],
        },
      ],
      reviews: [
        {
          ...current,
          id: 'review',
          status: 'current',
          critic: 'reader',
          verdict: 'accept',
          issues: [],
          checks: ['runtime-python'],
          observations: 'Observed all requested cases in isolation.',
        },
      ],
      evidence: [
        {
          ...current,
          id: 'test',
          status: 'passed',
          accessible: true,
          fingerprint: 'binding',
          kind: 'runtime-python',
          observed: 'Tested lib/parser.py in isolation.',
          environment: 'fixture',
          at: 150,
        },
      ],
      approvals: [],
      effects: [],
      artifacts: [],
    },
  } as unknown as Context
}
const show = (ctx: Context) => <Verification ctx={ctx} runs={ctx.state.runs} />

function Inbox({ ctx, open }: { ctx: Context; open: boolean }) {
  const { store, first } = useReviewInbox({ ...ctx.state, projects: [ctx.project] })
  return <>
    {first && <button data-pending-review>Resume {first}</button>}
    {open && show({ ...ctx, reviewDrafts: store })}
  </>
}

it('recovers notes on panel reopen, then forgets revoked or replaced content even while closed', () => {
  const ctx = fixture()
  const view = (open: boolean) => <Inbox ctx={ctx} open={open} />
  const ui = render(view(true))
  const field = () => screen.getByLabelText('Result feedback') as HTMLTextAreaElement
  const write = () => fireEvent.change(field(), { target: { value: 'Private note' } })
  write()
  fireEvent.click(screen.getByLabelText('lib/parser.py'))
  ui.rerender(view(false))
  expect(ui.container.querySelector('[data-pending-review]')?.textContent).toBe('Resume run')
  expect(ui.container.textContent).not.toContain('Private note')
  ui.rerender(view(true))
  expect(field().value).toBe('Private note')
  expect((screen.getByLabelText('lib/parser.py') as HTMLInputElement).checked).toBe(true)
  ui.rerender(view(false))
  ctx.project.permission++
  ui.rerender(view(false))
  expect(ui.container.querySelector('[data-pending-review]')).toBeNull()
  ctx.project.permission--
  ui.rerender(view(true))
  expect(field().value).toBe('')
  write()
  ui.rerender(view(false))
  ctx.state.runs[0].commit = 'b'.repeat(40)
  ui.rerender(view(true))
  expect(field().value).toBe('')
  expect(ctx.act).not.toHaveBeenCalled()
})

it('keeps review submission single across remount and ignores late failure after permission loss', async () => {
  const ctx = fixture()
  let fail!: (e: Error) => void
  vi.mocked(ctx.act).mockImplementationOnce(() => new Promise((_, reject) => { fail = reject }))
  const view = (open: boolean) => <Inbox ctx={ctx} open={open} />
  const ui = render(view(true))
  fireEvent.change(screen.getByLabelText('Result feedback'), { target: { value: 'Review' } })
  fireEvent.click(screen.getByText('Request changes'))
  ui.rerender(view(false))
  ui.rerender(view(true))
  expect((screen.getByText('Request changes') as HTMLButtonElement).disabled).toBe(true)
  ctx.project.permission++
  ui.rerender(view(false))
  fail(new Error('Old permission failure'))
  await Promise.resolve()
  ctx.project.permission--
  ui.rerender(view(true))
  expect((screen.getByLabelText('Result feedback') as HTMLTextAreaElement).value).toBe('')
  expect(screen.queryByText(/Old permission failure/)).toBeNull()
  expect(ctx.act).toHaveBeenCalledTimes(1)
})
const chooseRevision = (value: string) =>
  fireEvent.change(screen.getByLabelText('Verification revision'), { target: { value } })

it('links quoted child paths to folder evidence without exposing sibling paths or broadening repair scope', () => {
  const ctx = fixture()
  Object.assign(ctx.state.runs[0], {reviewedAssets: {
    'src/my file.py':'a'.repeat(64),'src-copy/private.py':'b'.repeat(64),
  }})
  const owner=ctx.state.tasks[0]
  owner.paths=['src', 'file.py']
  owner.patch={touched:['src/my file.py', 'src-copy/private.py','src/../private.py']}
  ctx.state.evidence[0].observed='Tests passed for "src/my file.py" on this build.'
  const {container}=render(show(ctx))
  expect(screen.getByText('Assigned folder')).toBeTruthy()
  expect(screen.getByText('Verified at integration')).toBeTruthy()
  expect(screen.getByText('Mentioned in Python tests · Passed')).toBeTruthy()
  expect(container.textContent).not.toContain('private.py')
  expect(screen.queryByLabelText('src/my file.py')).toBeNull()
  expect(screen.getByLabelText('src')).toBeTruthy()
})

it('distinguishes installed paths from proposals and links only exact report references', () => {
  const ctx = fixture()
  const run = ctx.state.runs[0]
  Object.assign(run, { reviewedAssets: { 'lib/parser.py': 'a'.repeat(64), 'parser.py':'invalid' } })
  ctx.state.tasks[0].paths.push('parser.py')
  const view = render(show(ctx))
  expect(screen.getByText('Verified at integration')).toBeTruthy()
  expect(screen.getByText('No confirmed file receipt')).toBeTruthy()
  expect(screen.getByText(/SHA-256 ·/).closest('details')?.open).toBe(false)
  fireEvent.click(screen.getByText('Mentioned in Python tests · Passed'))
  expect(ctx.follow).toHaveBeenCalledWith('run', 'check', {task:'owner',evidence:'test'})
  ctx.project.permission++
  view.rerender(show(ctx))
  expect(screen.queryByText(/SHA-256 ·/)).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
})

it('separates voluntary results and links only the exact scoped measurement attempt', () => {
  const ctx=fixture()
  const row=ctx.state.evidence[0]
  Object.assign(row,{task:'tests',attempt:'measurement',reuseReason:'Tools rechecked for this checkout.'})
  ctx.state.attempts=[{...row,id:'measurement'} as unknown as Context['state']['attempts'][number]]
  ctx.state.evidence.push({...row,id:'extra',kind:'lint',status:'failed',optional:true},
    {...row,id:'unrelated',branch:'elsewhere',observed:'Private output'})
  render(show(ctx))
  expect(screen.getByText(/1 required checks · 0 unresolved · 1 optional/)).toBeTruthy()
  expect(screen.getByText('Accept result')).toBeTruthy()
  expect(screen.queryByText(/Private output/)).toBeNull()
  fireEvent.click(screen.getAllByText('Inspect check attempt')[0])
  expect(ctx.follow).toHaveBeenCalledWith('run','activity',{task:'tests',attempt:'measurement'})
  fireEvent.click(screen.getAllByText('Check in Diagnostics')[0])
  expect(ctx.follow).toHaveBeenCalledWith('run','diagnostics',{task:'tests',attempt:'measurement',evidence:'test'})
  expect(ctx.act).not.toHaveBeenCalled()
})

it('returns to the reuse attempt without attributing the original measurement to it', () => {
  const ctx = fixture()
  const row = ctx.state.evidence[0]
  Object.assign(row, { task: 'tests', attempt: 'first', lastReuseAttempt: 'second', lastReuseAt: 180 })
  ctx.selection = { run: 'run', task: 'tests', attempt: 'second', evidence: 'test' }
  ctx.askSide = vi.fn()
  ctx.state.attempts = ['first', 'second'].map(id =>
    ({ ...row, id }) as unknown as Context['state']['attempts'][number])
  const view = render(show(ctx))
  const reused = { task: 'tests', attempt: 'second' }
  const original = { task: 'tests', attempt: 'first', evidence: 'test' }
  fireEvent.click(screen.getByText('Inspect reuse attempt'))
  expect(ctx.follow).toHaveBeenLastCalledWith('run', 'activity', reused)
  fireEvent.click(screen.getByText('Reuse in Diagnostics'))
  expect(ctx.follow).toHaveBeenLastCalledWith('run', 'diagnostics', reused)
  fireEvent.click(screen.getByText('Ask about reuse'))
  expect(ctx.askSide).toHaveBeenLastCalledWith('run', 'tests', undefined, { attempt: 'second' })
  fireEvent.click(screen.getByText('Check in Diagnostics'))
  expect(ctx.follow).toHaveBeenLastCalledWith('run', 'diagnostics', original)
  fireEvent.click(screen.getByText('Ask about this check'))
  expect(ctx.askSide).toHaveBeenLastCalledWith('run', 'tests', undefined, {
    attempt: 'first', evidence: 'test',
  })
  for (const replacement of [{ branch: 'elsewhere' }, { task: 'owner' }]) {
    Object.assign(ctx.state.attempts[1], { branch: 'work' }, replacement)
    view.rerender(show(ctx))
    expect(screen.queryByText('Inspect reuse attempt')).toBeNull()
    expect(screen.queryByText('Reuse in Diagnostics')).toBeNull()
    expect(screen.queryByText('Ask about reuse')).toBeNull()
  }
  expect(ctx.act).not.toHaveBeenCalled()
})

it('withholds verdict controls when a stale deep link is opened until choosing the current revision', () => {
  const ctx=fixture()
  ctx.state.evidence.push({...ctx.state.evidence[0],id:'old',status:'stale',revision:2})
  ctx.selection={run:'run', evidence:'old'}
  render(show(ctx))
  expect(screen.queryByText('Accept result')).toBeNull()
  expect(screen.getByText(/linked evidence is missing or out of date/i)).toBeTruthy()
  chooseRevision('3')
  expect(screen.getByText('Accept result')).toBeTruthy()
})

it('keeps project controls out of a read-only question and routes publishing separately', () => {
  const ctx = fixture()
  const run = ctx.state.runs[0]
  run.writing = 'pending'
  run.publication = 'pending'
  const view = render(show(ctx))
  expect(screen.queryByText('Review writing')).toBeNull()
  expect(screen.queryByText('Run Godot scene')).toBeNull()
  fireEvent.click(screen.getByText('Review publishing separately'))
  expect(ctx.panel).toHaveBeenCalledWith('publish')
  expect(ctx.act).not.toHaveBeenCalled()
  ctx.project.kind = 'Godot'
  Object.assign(run, {
    editing: false,
    status: 'completed',
    commit: undefined,
    technical: 'pending',
  })
  ctx.state.evidence = []
  ctx.state.reviews = []
  ctx.state.tasks = []
  view.rerender(show(ctx))
  expect(screen.getByText('No files were changed. No checks were required.')).toBeTruthy()
  expect(screen.queryByText('Run Godot scene')).toBeNull()
  expect(screen.queryByText('Review publishing separately')).toBeNull()
})

it('filters older evidence by scope, keeps it read-only and retains current feedback separately', () => {
  const ctx = fixture()
  ctx.project.kind = 'Godot'
  const older = {
    ...ctx.state.evidence[0],
    id: 'earlier',
    revision: 2,
    status: 'stale',
    observed: 'Earlier outcome.',
  }
  ctx.state.evidence.push(older, {
    ...older,
    id: 'unrelated',
    revision: 1,
    project: 'other',
    observed: 'Other project',
  })
  ctx.state.reviews.push({
    ...ctx.state.reviews[0],
    id: 'record',
    revision: 2,
    observations: 'Prior inspection.',
  })
  render(show(ctx))
  expect(screen.queryByText('Revision 1')).toBeNull()
  expect(screen.getByText('Run Godot scene')).toBeTruthy()
  fireEvent.change(screen.getByLabelText('Result feedback'), { target: { value: 'My notes' } })
  chooseRevision('2')
  expect(screen.getByText('Revision 2 · Out of date')).toBeTruthy()
  expect(screen.getByText('Observed · Earlier outcome.')).toBeTruthy()
  expect(screen.getByText(/Prior inspection/)).toBeTruthy()
  expect(screen.queryByText('Accept result')).toBeNull()
  expect(screen.queryByText('Run Godot scene')).toBeNull()
  expect(screen.queryByText('Other project')).toBeNull()
  chooseRevision('3')
  expect(screen.queryByText('Observed · Earlier outcome.')).toBeNull()
  expect((screen.getByLabelText('Result feedback') as HTMLTextAreaElement).value).toBe('My notes')
  expect(ctx.act).not.toHaveBeenCalled()
})

it('retains a filtered repair only for the same candidate and clears it on discard or replacement', () => {
  const ctx = fixture()
  const run = ctx.state.runs[0]
  run.status = 'completed'
  run.user = 'accepted'
  const ui = render(show(ctx))
  const field = () => screen.getByLabelText('Regression report') as HTMLTextAreaElement
  fireEvent.change(field(), { target: { value: 'Keep my reproduction steps' } })
  fireEvent.click(screen.getByLabelText('lib/parser.py'))
  fireEvent.click(screen.getByLabelText('Unresolved only'))
  expect(screen.queryByLabelText('Regression report')).toBeNull()
  const resume = screen.getByText(/Return to unsent feedback/)
  expect(resume.hasAttribute('data-pending-review')).toBe(true)
  expect(ui.container.textContent).not.toContain('Keep my reproduction steps')
  fireEvent.click(resume)
  expect(field().value).toBe('Keep my reproduction steps')
  expect((screen.getByLabelText('lib/parser.py') as HTMLInputElement).checked).toBe(true)
  fireEvent.click(screen.getByText('Discard unsent feedback'))
  expect(field().value).toBe('')
  expect(ui.container.querySelector('[data-pending-review]')).toBeNull()
  fireEvent.click(screen.getByLabelText('lib/parser.py'))
  expect(field().hasAttribute('data-pending-review')).toBe(true)
  fireEvent.change(field(), { target: { value: 'Earlier commit' } })
  run.commit = 'b'.repeat(40)
  ui.rerender(show(ctx))
  expect(field().value).toBe('')
  expect((screen.getByLabelText('lib/parser.py') as HTMLInputElement).checked).toBe(false)
  expect(ctx.act).not.toHaveBeenCalled()
})

it('distinguishes a missing runtime, a failed test and a missing artifact without enabling feedback', () => {
  const ctx = fixture(),
    e = ctx.state.evidence[0]
  Object.assign(e, {
    status: 'missing',
    observed: 'Python was unavailable.\npassword=synthetic-example',
  })
  const view = render(show(ctx))
  expect(screen.getByText(/Python tests · Blocked/)).toBeTruthy()
  expect(screen.getByText('Observed · Python was unavailable.')).toBeTruthy()
  expect(screen.queryByText(/synthetic-example/)).toBeNull()
  expect(screen.queryByText('Accept result')).toBeNull()
  Object.assign(e, { status: 'failed', observed: 'An assertion failed.' })
  view.rerender(show(ctx))
  expect(screen.getByText(/Python tests · Failed/)).toBeTruthy()
  Object.assign(e, { status: 'passed', observed: 'Tests report success.', artifacts: ['expired'] })
  view.rerender(show(ctx))
  expect(screen.getByText(/required attachment is missing or expired/)).toBeTruthy()
  expect(screen.queryByText('Request changes')).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
})

it('withholds decisions when permissions, applied commit or required review state change', () => {
  const ctx = fixture(),
    run = ctx.state.runs[0]
  const view = render(show(ctx))
  expect(screen.getByText('Accept result')).toBeTruthy()
  ctx.project.permission++
  view.rerender(show(ctx))
  expect(screen.queryByText('Accept result')).toBeNull()
  ctx.project.permission--
  run.commit = undefined
  view.rerender(show(ctx))
  expect(screen.queryByText('Request changes')).toBeNull()
  run.commit = 'a'.repeat(40)
  run.user = 'accepted'
  view.rerender(show(ctx))
  expect(screen.queryByText('Accept result')).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
})

it('guards feedback size and records only the current acceptance after explicit review', async () => {
  const ctx = fixture()
  render(show(ctx))
  const input = screen.getByLabelText('Result feedback')
  fireEvent.change(input, { target: { value: '三'.repeat(3334) } })
  expect(screen.getByRole('alert').textContent).toContain('10,000')
  expect((screen.getByText('Request changes') as HTMLButtonElement).disabled).toBe(true)
  expect((screen.getByText('Repair, then revert if needed') as HTMLButtonElement).disabled).toBe(
    true,
  )
  expect(ctx.act).not.toHaveBeenCalled()
  fireEvent.change(input, { target: { value: 'Looks correct' } })
  fireEvent.click(screen.getByText('Accept result'))
  await waitFor(() => expect(ctx.act).toHaveBeenCalledTimes(1))
  expect(ctx.act).toHaveBeenCalledWith(
    {
      kind: 'feedback',
      run: 'run',
      revision: 3,
      verdict: 'accept',
      paths: [],
      text: 'Looks correct',
    },
    { project: 'project', branch: 'work', expected: 4, chat: 'chat' },
  )
  expect(ctx.panel).not.toHaveBeenCalled()
  expect(ctx.navigate).not.toHaveBeenCalled()
})

it('separates scoped repairs from whole-result acceptance and keeps ordinary feedback generic', () => {
  const ctx=fixture()
  ctx.state.tasks[0].paths.push('lib/other.py')
  ctx.state.approvals.push({id:'decision', run:'run', operation:'playtest',source:'user',status:'requested'})
  render(show(ctx))
  expect(screen.queryByText(/playtest/i)).toBeNull()
  fireEvent.click(screen.getByLabelText('lib/parser.py'))
  expect(screen.getByText(/Repair only · 1 of 2/)).toBeTruthy()
  const accept=screen.getByRole('button',{name:'Accept result'}) as HTMLButtonElement
  expect(accept.disabled).toBe(true)
  fireEvent.click(screen.getByText('Clear repair selection'))
  expect(accept.disabled).toBe(false)
  expect(ctx.act).not.toHaveBeenCalled()
})
