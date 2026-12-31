// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import type { Attempt, Run, State, Task } from '../src/model'
import { assignmentRows, comparisons, contextChanges, freshThreadReads } from '../src/usageAttribution'
import { UsageSummary } from '../src/UsageSummary'
import { summarize } from '../src/usage'

afterEach(cleanup)
const scope = { project: 'p', chat: 'c', branch: 'main' }
const path = 'asset.svg'
const digest = 'a'.repeat(64)
function entry(n: number) {
  const run = {
    ...scope,
    id: 'run' + n,
    turn: n,
    revision: 1,
    technical: 'verified',
    status: 'completed',
    mode: 'swarm',
    user: 'accepted',
    testedTree: 'b'.repeat(40),
    commit: 'f'.repeat(40),
    reviewedAssets: { [path]: digest } as Record<string, string>,
  }
  const task = {
    ...scope,
    id: 'task' + n,
    run: run.id,
    worker: 'agent_' + n,
    role: 'implementer',
    revision: 1,
    status: 'completed',
    paths: [path],
    patch: { touched: [path] },
  }
  const a: Attempt = {
    ...scope,
    run: run.id,
    task: task.id,
    id: 'a' + n,
    revision: 1,
    role: task.role,
    at: 10000 * n,
    status: 'completed',
    ownedPaths: [path],
    runtimeModel: 'gpt-6.3-astra',
    model: 'gpt-6.3-astra',
    runtimeSelector: 'medium',
    effort: 'medium',
    resolvedMode: 'standard',
    usage: { input_tokens: 0, cached_input_tokens: 0, output_tokens: 1000, total_tokens: 1000 },
    tools: { groups: { draw: [2, 0, 1, 100] }, recent: [] },
  }
  return { run: run as Run & typeof run, task: task as Task, a }
}
function state(runs: Run[], tasks: Task[]) {
  return { runs, tasks, settings: [], messages: [], attempts: [],
    projects: [{id:'p', permission:runs[0].permission}],
    chats: runs.map(r=>({id:r.chat, project:r.project, branch:r.branch, side:r.side})),
  } as unknown as State
}

it('links repeated read observations only to matching fresh threads in the same authorized checkout', () => {
  const { run, task, a } = entry(1)
  run.permission = 3
  const attempt = (thread: string, at: number): Attempt => ({
    ...a,
    at,
    thread,
    worker: task.worker,
    id: thread + at,
    usagePermission: 3,
    usageBoundary: { thread, roots: ['checkout'], writable: true, startedTurns: 0 },
    tools: {
      groups: { rg: [1, 0, 0, 600] },
      timing: {
        timed: 1, untimed: 1, busyMs: 600, waitMs: 50,
        reportedFrames: 2, reportedMs: 200,
        readBytes: 72, duplicateReads: 1, duplicateBytes: 36,
      },
      recent: [{ tool: 'rg', key: 'a', at, failed: false, repeated: false,
        readTag: 'PRIVATE-TAG', readBytes: 36 }],
    },
  })
  const first = attempt('thread1', 10)
  const next = attempt('thread2', 20)
  const match = (b: Attempt) => assignmentRows([task], [run], [b, first]).flatMap(freshThreadReads)
  expect(match(next)).toEqual([{ attempt: next, calls: 1, bytes: 36 }])
  const afterRetry = (assignment: string) =>
    assignmentRows([task], [run], [
      { ...first, worker: 'retired', mediaSetup: { assignment: 'bound' } },
      { ...next, mediaSetup: { assignment } },
    ]).flatMap(freshThreadReads)
  expect(afterRetry('bound')).toHaveLength(1)
  expect(afterRetry('stale')).toHaveLength(0)
  const movie = { ...next, tools: undefined, mediaSetup: {
    encoder: { probe: 'PNG pixel round trip', reused: true, source: 'PRIVATE-SOURCE' },
  } }
  const setup = render(<UsageSummary state={state([run], [task])} attempts={[movie]} follow={vi.fn()} />)
  expect(setup.container.textContent).toContain('PNG round trip reused from an unchanged setup')
  expect(setup.container.textContent).not.toContain('PRIVATE-SOURCE')
  setup.unmount()
  for (const variant of [
    attempt('thread1', 20),
    { ...next, worker: 'other' },
    { ...next, usagePermission: 4 },
    { ...next, revision: 2 },
    { ...next, branch: 'fork' },
    { ...next, ownedPaths: [] },
    { ...next, usageBoundary: undefined },
    { ...next, usageBoundary: { ...next.usageBoundary, roots: ['new'] } },
    { ...next, usageBoundary: { ...next.usageBoundary, startedTurns: 1 } },
    { ...next, usageBoundary: { ...next.usageBoundary, writable: false } },
  ]) expect(match(variant)).toEqual([])
  const follow = vi.fn()
  const ui = render(<UsageSummary state={state([run], [task])} attempts={[first, next]} follow={follow} />)
  expect(ui.container.textContent).not.toContain('PRIVATE-TAG')
  expect(ui.container.textContent).toContain('600 ms with at least one command running')
  expect(ui.container.textContent).toContain('50 ms included explicit waits')
  expect(ui.container.textContent).toContain('Blender reported 200 ms across 2 saved frames')
  expect(ui.container.textContent).toContain('1 repeated result (36 bytes)')
  fireEvent.click(screen.getByText(/Inspect implementer · 1 matching read · 36 bytes/))
  expect(follow).toHaveBeenCalledWith(run.id, 'activity', { task: task.id, attempt: next.id })
})

it('separates an old permission receipt without losing the current assignment or double counting', () => {
  const { run, task, a } = entry(1)
  run.permission = 4
  const old = { ...a, id: 'old', usagePermission: 3, ownedPaths: ['old-private-file.svg'],
    providerReason: 'old-private-reason', tools: { groups: { oldPrivateTool: [1,0,0,5] }, recent: [] } } as Attempt
  const rows = assignmentRows([task], [run], [a, old, old])
  expect(rows).toHaveLength(2)
  expect(rows.filter(r => r.task).flatMap(r => r.list)).toEqual([a])
  expect(summarize(rows.flatMap(r => r.list)).total).toBe(2000)
  const ui = render(<UsageSummary state={state([run], [task])} attempts={[a, old]} />)
  expect(ui.container.textContent).toContain(path)
  expect(ui.container.textContent).not.toMatch(/old-private|oldPrivateTool/)
})

it('links window measurements across actual resumed turns without exposing native IDs', () => {
  const x = entry(1), y = entry(2)
  x.run.permission = y.run.permission = 2
  const base = { thread: 'native-hidden', usagePermission: 2, window: 8192 }
  const first = { ...x.a, ...base, runtimeTurn: 'prior-hidden', context: 300,
    usageBoundary: { thread: base.thread, startedTurns: 0 } }
  const boundary = { thread: base.thread, runtimeTurn: first.runtimeTurn, startedTurns: 1 }
  const next = { ...y.a, ...base, runtimeTurn: 'current-hidden', context: 725, usageBoundary: boundary }
  const runs = [x.run,y.run], tasks = [x.task,y.task]
  const compare = (...list: Attempt[]) => contextChanges(assignmentRows(tasks,runs,list))
  expect(compare(next,first,next).map(p=>p.delta)).toEqual([425])
  expect(compare(first,{...next,context:100}).map(p=>p.delta)).toEqual([-200])
  expect(compare(first,{...first,id:'ambiguous'},next)).toEqual([])
  for (const change of [
    { usagePermission: 3 }, { usageStatus: 'reset' as const }, { runtimeModel: 'other' },
    { context: -1 }, { context: 8500 }, { window: 65536 }, { thread: 'other' },
    { usageBoundary: { ...boundary, startedTurns: 5 } },
    { usageBoundary: { ...boundary, runtimeTurn: 'wrong' } },
  ]) expect(compare(first,{...next,...change})).toEqual([])
  const follow = vi.fn()
  const ui = render(<UsageSummary state={state(runs,tasks)} attempts={[next,first]} follow={follow} />)
  expect(ui.container.textContent).toContain('+425 tokens')
  expect(ui.container.textContent).toContain('Context change · 425 tokens · Linked transitions 1 across 2 attempts')
  expect(ui.container.textContent).not.toContain('-hidden')
  fireEvent.click(screen.getByText(/Inspect Turn 2/))
  expect(follow).toHaveBeenCalledWith(y.run.id,'activity',{ task:y.task.id, attempt:next.id })
})

it('keeps numeric usage without revealing paths after permission or branch changes', () => {
  for (const reason of ['worker', 'branch', 'project', 'global', 'revision']) {
    const { run, task, a } = entry(1)
    const current = state([run], [task])
    const earlier = {
      ...a,
      id: 'previous',
      at: a.at - 1,
      revision: 0,
      ownedPaths: ['private-input.svg'],
    }
    task.specialty = 'Private assignment'
    if (reason === 'worker') task.denied = ['read']
    if (reason === 'branch') task.branch = 'other'
    if (reason === 'project')
      current.projects = [{ id: 'p', denied: ['read'] }] as State['projects']
    if (reason === 'global')
      current.settings = [{ id: 'global', denied: ['read'] }] as State['settings']
    if (reason === 'revision') {
      run.permission = 1
      current.projects = [{ id: 'p', permission: 2 }] as State['projects']
    }
    const ui = render(<UsageSummary state={current} attempts={[a, earlier]} follow={vi.fn()} />)
    expect(ui.container.textContent).not.toMatch(
      /private-input|asset\.svg|Private assignment|Inspect this attempt/i,
    )
    expect(ui.container.textContent).toContain('2.00 credits')
    ui.unmount()
  }
})

it('keeps a side conversation separate from its source without folding one into the other', () => {
  const { run, task, a } = entry(1)
  run.permission = 2
  const side = { ...run, id: 'aside', chat: 'other', branch: 'side',
    side: { run: run.id, chat: run.chat, branch: run.branch, permission: 2 } }
  const reply = {
    ...a,
    role: 'assistant',
    id: 'reply',
    run: side.id,
    chat: side.chat,
    branch: side.branch,
    task: 'answer',
  }
  const s = state([run, side], [task])
  const ui = render(<UsageSummary state={s} attempts={[a, reply]} />)
  const totals = within(screen.getByText('Effort by run · 2').parentElement!)
  expect(totals.getByText('Turn 1 · completed · ≈ 1.00 credits')).toBeTruthy()
  expect(totals.getByText('Side chat 1 · completed · ≈ 1.00 credits')).toBeTruthy()
  expect(totals.queryByText(/2.00 credits/)).toBeNull()
  s.chats[0].archived = true
  ui.rerender(<UsageSummary state={s} attempts={[a, reply]} />)
  expect(ui.container.textContent).not.toContain('Side chat 1')
  expect(screen.getByText('Assignment details unavailable · ≈ 1.00 credits')).toBeTruthy()
  expect(screen.getByText('Turn 1 · completed · ≈ 1.00 credits')).toBeTruthy()
})

it('counts one shared assignment, one direct output, cancelled work and planner overhead exactly once', () => {
  const { run, task, a } = entry(1)
  run.reviewedAssets['b.svg'] = digest
  run.reviewedAssets['c.svg'] = digest
  const paths = ['b.svg', 'c.svg']
  const second = { ...task, id: 'two', paths, patch: { touched: paths } }
  const shared = { ...a, id: 'shared', task: 'two', ownedPaths: paths }
  const planner = { ...a, id: 'plan', role: 'planner', task: 'plan', ownedPaths: [] }
  const cancelled = { ...a, id: 'stopped', status: 'cancelled', task: 'stopped' }
  const attempts = [a, a, shared, shared, planner, cancelled]
  const tasks = [task, second]
  const follow = vi.fn()
  const rows = assignmentRows(tasks, [run], attempts)
  expect(rows.map((r) => r.direct)).toEqual([true, false, false, false])
  expect(summarize(rows.flatMap((r) => r.list)).credits).toBe(4)
  render(<UsageSummary state={state([run], tasks)} attempts={attempts} follow={follow} />)
  const totals = within(screen.getByText('Effort by run · 1').parentElement!)
  expect(totals.getByText(/completed · ≈ 4.00 credits/)).toBeTruthy()
  expect(totals.getByText('Shared groups · 1 · ≈ 1.00 credits')).toBeTruthy()
  expect(totals.getByText('Other work · 2 · ≈ 2.00 credits')).toBeTruthy()
  const direct = screen.getByText('Direct verified output · asset.svg')
  fireEvent.click(direct)
  fireEvent.click(
    within(direct.parentElement!).getByRole('button', { name: 'Review committed changes' }),
  )
  expect(follow).toHaveBeenCalledWith(run.id, 'review')
  expect(screen.getByText('Shared verified group · 2 outputs')).toBeTruthy()
})

it('links matching removed bytes only within the visible verified patch and never charges both names', () => {
  const { run: base, task, a } = entry(1)
  const run = { ...base, reviewedMoves: { [path]: 'before.svg' } }
  const [split] = assignmentRows([task], [run], [a])
  expect(split.direct).toBe(false)
  expect(split.outputs[0].from).toBeUndefined()
  task.patch!.touched = ['before.svg', path, path]
  const [row] = assignmentRows([task], [run], [a])
  expect(row.outputs).toEqual([{ path, digest, from: 'before.svg' }])
  expect(row.usage.credits).toBe(1)
  const denied = { ...a, usagePermission: 99 }
  expect(assignmentRows([task], [run], [denied])[0].outputs).toEqual([])
  render(<UsageSummary state={state([run], [task])} attempts={[a]} />)
  expect(screen.getByText(/Exact content match · before.svg → asset.svg/)).toBeTruthy()
})

it('uses installed digests, retains earlier names and revisions, and never attributes a removal or ambiguous owner directly', () => {
  const { run, task, a } = entry(1)
  const previous = {
    ...a,
    id: 'old',
    revision: 0,
    ownedPaths: ['before.svg'],
    status: 'failed',
    at: 1,
  }
  task.patch!.touched = ['before.svg', path]
  const [group] = assignmentRows([task], [run], [previous, a])
  expect(group).toMatchObject({
    direct: false,
    reassigned: true,
    outputs: [{ path, digest }],
    usage: { credits: 2 },
  })
  render(<UsageSummary state={state([run], [task])} attempts={[previous, a]} />)
  expect(screen.getByText('Revision 0 · before.svg')).toBeTruthy()
  expect(screen.getByText('Shared across assignments · before.svg, asset.svg')).toBeTruthy()
  expect(screen.getByText(/failed · .*≈ 1.00 credits/)).toBeTruthy()
  expect(assignmentRows([task, { ...task, id: 'other' }], [run], [a])[0].direct).toBe(false)
  expect(assignmentRows([task], [{ ...run, branch: 'other' }], [a])[0].outputs).toEqual([])
  expect(assignmentRows([task], [{ ...run, testedTree: undefined }], [a])[0].outputs).toEqual([])
  task.patch!.touched = ['before.svg']
  expect(assignmentRows([task], [run], [a])[0].outputs).toEqual([])
})

it('separates user outcomes, tools and mode, retains missing coverage and links only observed failures', () => {
  const data = [1, 2, 3, 4, 5].map(entry)
  const runs = data.map((e) => e.run)
  const tasks = data.map((e) => e.task)
  const attempts = data.map((e) => e.a)
  runs[2].user = 'changes_requested'
  runs[3].mode = 'solo'
  attempts[4].tools!.groups = { inspect: [1, 0, 0, 5] }
  attempts[1].usage = undefined
  const failed = {
    ...attempts[0],
    id: 'bad',
    status: 'failed',
    at: 5000,
    tools: {
      groups: attempts[0].tools!.groups,
      recent: [{ at: 5010, tool: 'draw', failed: true, repeated: true, key: 'op' }],
    },
  }
  const local = {
    ...attempts[0],
    localCollection: true,
    usage: undefined,
    at: 11000,
    id: 'local',
    usageRecovery: { since: 9500 },
  }
  attempts.push(failed, local)
  const comparable = comparisons(assignmentRows(tasks, runs, attempts))
  expect(comparable).toHaveLength(1)
  expect(comparable[0][1].items.map((r) => r.task?.id)).toEqual(['task1', 'task2'])
  const follow = vi.fn()
  render(<UsageSummary state={state(runs, tasks)} attempts={attempts} follow={follow} />)
  expect(screen.getByText('Per verified deliverable · 1 of 2 estimates available')).toBeTruthy()
  expect(screen.getByText(/3 recorded repeats/)).toBeTruthy()
  expect(screen.getByText(/Recorded allowance waits · 1 · 1.5 worker-seconds/)).toBeTruthy()
  expect(screen.getByText('Allowance waits · 1 recorded · 1.5 worker-seconds')).toBeTruthy()
  expect(screen.getByText(/Touched paths per assignment · 1–1 · Verified after retry · 1/)).toBeTruthy()
  expect(screen.getByText(/Verified after local collection/)).toBeTruthy()
  expect(screen.getByText(/No savings can be confirmed/)).toBeTruthy()
  fireEvent.click(screen.getByText(/Inspect failed · Repeated failures · draw/))
  expect(follow).toHaveBeenCalledWith('run1', 'diagnostics', { task: 'task1', attempt: 'bad' })
})

it('links measured performance history to the slowest attempt without inventing missing time', () => {
  const {run,task,a} = entry(1)
  const other = entry(2)
  a.ended = a.at + 25000
  a.tools!.timing = { timed: 2, untimed: 1, busyMs: 11000, waitMs: 3000, readBytes: 160,
    duplicateBytes: 80, duplicateReads: 1, reportedFrames: 2, reportedMs: 7000 }
  a.workerMedia = {writeReadback: true, outputFolders: 2, partial: true, readableTools:['Blender','ffprobe']}
  a.promptBytes = 123
  a.usageBoundary = {...a.usageBoundary, promptBytes: 353}
  a.workload = {observed: a.ended, processes: 2, cpuMs: 41000, written: 10, gpu: 55, peakBytes: 1048576}
  const follow = vi.fn()
  const ui=render(<UsageSummary state={state([run,other.run],[task,other.task])} attempts={[a,other.a]} follow={follow}/>)
  expect(ui.container.textContent).toContain('2 existing output folders · Partial coverage')
  expect(ui.container.textContent).toContain('Tool files readable · Blender, ffprobe')
  expect(ui.container.textContent).toContain('353 prompt bytes')
  const details=screen.getByText(/Longest attempt 25s/).parentElement!
  expect(details.textContent).toContain('1 without elapsed time')
  expect(details.textContent).toContain('Explicit waits 3s')
  expect(details.textContent).toContain('2 saved frames in 7s')
  expect(details.textContent).toContain('Peak memory 1 MiB')
  expect(details.textContent).toContain('Review 80 bytes')
  fireEvent.click(within(details).getByText(/Inspect .*completed · 25s/))
  expect(follow).toHaveBeenCalledWith(run.id,'activity',{task:task.id,attempt:a.id})
})

it('reports host-only checks without inventing a failed or verified shell action', () => {
  const {run,task,a} = entry(1)
  a.tools = undefined
  a.workerMedia = {writeReadback:null,status:'unconfirmed'}
  const ui = render(<UsageSummary state={state([run],[task])} attempts={[a]} />)
  expect(ui.container.textContent).toContain('Worker shell writes unconfirmed · Host scratch checked')
  expect(ui.container.textContent).not.toContain('Temporary write and readback confirmed')
})

it('includes typed tool spans and keeps missing outcomes visible', () => {
  const {run,task,a} = entry(1)
  a.tools!.groups = { MCP:[1,0,0,0], 'Dynamic tool':[1,0,0,350] }
  a.tools!.timing = {timed:1,untimed:1,busyMs:350,waitMs:0,readBytes:0,duplicateBytes:0,
    duplicateReads:0,reportedFrames:0,reportedMs:0}
  a.tools!.recent = [{tool:'MCP',key:'opaque',at:50,failed:false,repeated:false,outcomeKnown:false}]
  const ui = render(<UsageSummary state={state([run],[task])} attempts={[a]} />)
  expect(ui.container.textContent).toContain('MCP · 1 call · No measured duration')
  expect(ui.container.textContent).toContain('Outcome unreported for 1 recent tool call')
  expect(ui.container.textContent).toContain('350 ms with at least one tool running')
})

it('distinguishes changed diagnostics from repeated failure causes without losing command counts', () => {
  const {run,task,a} = entry(1)
  const event = {tool:'python',key:'operation',at:1,failed:true,repeated:true,
    repeatedFailure:false,failureCategory:'Script syntax error'}
  a.tools!.recent = [event]
  expect(assignmentRows([task],[run],[a])[0].failedRepeats).toEqual([])
  event.repeatedFailure = true
  const ui = render(<UsageSummary state={state([run],[task])} attempts={[a]} />)
  expect(ui.container.textContent).toContain('Repeated failures · python (Script syntax error)')
  expect(ui.container.textContent).toContain('The avoidable portion could be zero')
})
