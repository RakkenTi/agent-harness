// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within, act } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import Activity from '../src/Activity'
import { Diagnostics, incidents } from '../src/Diagnostics'
import { type Context } from '../src/App'
import type { Step } from '../src/swarm'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => {
  cleanup()
  localStorage.clear()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  vi.useRealTimers()
  vi.mocked(invoke).mockReset()
})
const scope = { project: 'project', chat: 'chat', branch: 'branch', expected: 3 }
function fixture() {
  const project = { id: 'project', name: 'Studio', permission: 1, root: 'C:/outputs' }
  const run = {
    ...scope,
    id: 'run',
    objective: 'Prepare the outputs',
    at: 1,
    turn: 1,
    editing: true,
    revision: 2,
    mode: 'swarm',
    status: 'working',
    permission: 1,
  }
  const tasks = ['Model', 'Animation'].map((specialty, i) => ({
    ...scope,
    id: 't' + i,
    worker: 'worker' + i,
    run: 'run',
    at: 10,
    status: i ? 'queued' : 'working',
    priority: 'normal',
    paths: [i ? 'export.mp4' : 'object.blend'],
    role: 'implementer',
    number: i + 1,
    dependencies: i ? ['t0'] : [],
    specialty,
    objective: 'Inspect ' + 'unbroken'.repeat(60) + ' all the way to the end.',
    revision: 1,
  }))
  const attempts = [
    {
      ...scope,
      id: 'a',
      task: 't0',
      run: 'run',
      at: 100,
      status: 'working',
      role: 'implementer',
      thread: 'example-thread',
      runtimeModel: 'gpt-6.3-astra',
      runtimeSelector: 'medium',
      usage: { total_tokens: 130, input_tokens: 110, output_tokens: 20, cached_input_tokens: 50 },
      workload: { observed: 123, progress: 'File writes', written: 123, processes: 1, cpuMs: 100 },
    },
  ]
  const state = {
    seq: 1,
    projects: [project],
    chats: [{ ...scope, id: 'chat', title: 'Studio', revision: 3 }],
    runs: [run],
    tasks,
    attempts,
    settings: [{ id: 'global' }],
    effects: [],
    messages: [],
    activity: [],
    evidence: [],
    inbox: [],
  }
  return {
    scope,
    project,
    state,
    act: vi.fn(),
    follow: vi.fn(),
    panel: vi.fn(),
  } as unknown as Context
}
const button = (name: string) => screen.getByRole('button', { name })
const tab = (name: string) => screen.getByRole('tab', { name })
it('switches keyboard focus between the selected worker and inspector without changing the view', () => {
  const ctx = fixture()
  render(<Activity ctx={ctx} />)
  const worker = button('Model · working')
  fireEvent.click(worker)
  fireEvent.click(tab('Files'))
  worker.focus()
  fireEvent.keyDown(worker, { key: 'F6' })
  expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Model' }))
  fireEvent.keyDown(document.activeElement!, { key: 'F6', shiftKey: true })
  expect(document.activeElement).toBe(worker)
  expect(tab('Files').getAttribute('aria-selected')).toBe('true')
  expect(ctx.act).not.toHaveBeenCalled()
})
it('keeps archived activity read only and never substitutes an active run when a link becomes unreadable', () => {
  const ctx = fixture()
  ctx.state.chats[0].archived=true
  ctx.state.tasks[0].status='blocked'
  ctx.state.tasks[0].tree='private'
  ctx.state.attempts[0].text='Recorded response'
  const view=render(<Activity ctx={ctx} initial="run" />)
  expect(screen.getByText(/Archived snapshot/)).toBeTruthy()
  expect(screen.getByText('Recorded response')).toBeTruthy()
  fireEvent.click(button('Diagnostics'))
  expect(screen.queryByText('Retry')).toBeNull()
  expect(screen.queryByText('Working files')).toBeNull()
  expect(screen.queryByText('Message worker')).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
  expect(invoke).not.toHaveBeenCalled()
  view.rerender(<Activity ctx={{...ctx,state:{...ctx.state,runs:[{...ctx.state.runs[0],id:'other'}]}}} initial="run" />)
  expect(screen.getByText(/This run is unavailable/)).toBeTruthy()
  expect(screen.queryByText('Recorded response')).toBeNull()
})
it('shows observed frame counts and pending dependencies without inventing completion', () => {
  const ctx=fixture()
  Object.assign(ctx.state.attempts[0].workload!,{frame:18,frames:48})
  const view=render(<Activity ctx={ctx}/>)
  expect(screen.getByText('18/48 frame files')).toBeTruthy()
  expect(screen.getByText('Waiting on Model')).toBeTruthy()
  expect(screen.queryByText(/37.5%/)).toBeNull()
  ctx.state.tasks[0].status='paused'
  view.rerender(<Activity ctx={ctx}/>)
  expect(screen.queryByText('18/48 frame files')).toBeNull()
})
it('deep-links to an earlier attempt, its measured check and the exact side question', () => {
  const ctx = fixture()
  ctx.askSide = vi.fn()
  ctx.state.attempts.unshift({...ctx.state.attempts[0], id:'earlier', at:30, status:'blocked'})
  ctx.state.evidence = [{...scope, id:'e', run:'run', task:'t0', attempt:'earlier',kind:'motion'},
    {...scope, id:'other', branch:'other', run:'run', task:'t0', attempt:'earlier',kind:'audio'}]
  ctx.selection = { run:'run', task:'t0', attempt:'earlier' }
  const view = render(<Activity ctx={ctx} initial="run" />)
  expect(tab('Technical details').getAttribute('aria-selected')).toBe('true')
  const detail = screen.getByText(/Earlier attempt ·/).closest('details')!
  expect(detail.open).toBe(true)
  fireEvent.click(within(detail).getByText('Check · Motion'))
  expect(ctx.follow).toHaveBeenCalledWith('run','check',{task:'t0',attempt:'earlier',evidence:'e'})
  expect(screen.queryByText('Check · Audio')).toBeNull()
  fireEvent.click(within(detail).getByText('Ask about this attempt'))
  expect(ctx.askSide).toHaveBeenCalledWith('run','t0',undefined,{attempt:'earlier'})
  ctx.selection = {...ctx.selection, attempt:'missing'}
  view.rerender(<Activity ctx={ctx} initial="run" />)
  expect(screen.getByText(/Linked attempt unavailable/)).toBeTruthy()
  expect(ctx.act).not.toHaveBeenCalled()
})
it('brings a narrow dock selection into view once and lets the user return to that worker', () => {
  const ctx = fixture()
  const ui = render(<Activity ctx={ctx} />)
  const holder = ui.container.querySelector<HTMLElement>('.sw-holder')!
  holder.scrollIntoView = vi.fn()
  Object.defineProperty(ui.container.querySelector('.sw-work'), 'clientWidth', { value: 400 })
  const worker = button('Model · working')
  fireEvent.click(worker)
  expect(holder.scrollIntoView).toHaveBeenCalledOnce()
  expect(document.activeElement?.textContent).toBe('Model')
  ui.rerender(<Activity ctx={{ ...ctx, state: { ...ctx.state, seq: 2 } }} />)
  expect(holder.scrollIntoView).toHaveBeenCalledOnce()
  fireEvent.click(button('Back to workers'))
  expect(document.activeElement).toBe(worker)
})
it('keeps the selected worker, reveals complete descriptions and recalls scroll and display settings', () => {
  const ctx = fixture()
  const ui = render(<Activity ctx={ctx} />)
  fireEvent.click(button('Model · working'))
  expect(screen.queryByText(/all the way to the end/)).toBeNull()
  fireEvent.click(button('Expand assignment'))
  expect(screen.getByText(/all the way to the end/)).toBeTruthy()
  fireEvent.click(button('Inspector display'))
  fireEvent.change(screen.getByLabelText('Inspector text'), { target: { value: '125' } })
  fireEvent.click(screen.getByLabelText('Compact spacing'))
  const divider = screen.getByRole('separator', { name: 'Resize inspector' })
  fireEvent.keyDown(divider, { key: 'ArrowLeft' })
  expect(divider.getAttribute('aria-valuenow')).toBe('41')
  const body = screen.getByRole('tabpanel')
  body.scrollTop = 137
  fireEvent.scroll(body)
  fireEvent.keyDown(tab('Overview'), { key: 'End' })
  expect(document.activeElement).toBe(tab('Technical details'))
  expect(screen.getByText(/Thread · example-thread/)).toBeTruthy()
  expect(body.scrollTop).toBe(0)
  fireEvent.keyDown(tab('Technical details'), { key: 'ArrowRight' })
  expect(body.scrollTop).toBe(137)
  ui.unmount()
  render(<Activity ctx={ctx} />)
  expect(screen.getByRole('separator').getAttribute('aria-valuenow')).toBe('41')
  const panel = screen.getByRole('region', { name: 'Selection details' })
  expect(panel.classList.contains('compact')).toBe(true)
  expect(panel.style.getPropertyValue('--reading')).toBe('1.25rem')
  expect(ctx.act).not.toHaveBeenCalled()
})
it('compares one pinned worker with current measurements and removes comparison on a run change', () => {
  const ctx = fixture()
  ctx.state.runs.push({ ...ctx.state.runs[0], id: 'r2', status: 'completed' })
  render(<Activity ctx={ctx} />)
  fireEvent.click(button('Model · working'))
  fireEvent.click(button('Pin worker for comparison'))
  fireEvent.click(button('Animation · queued'))
  const panel = screen.getByRole('region', { name: 'Worker comparison' })
  expect(panel.textContent).toContain('Model')
  expect(panel.textContent).toContain('Waiting on Model')
  expect(panel.textContent).toContain('130 reported tokens')
  expect(panel.textContent).toContain('File writes')
  fireEvent.change(screen.getByLabelText('Select run'), { target: { value: 'r2' } })
  expect(screen.queryByRole('region', { name: 'Worker comparison' })).toBeNull()
  expect(ctx.act).not.toHaveBeenCalled()
})
it('moves a single inspector to full screen and back without losing an expanded assignment or selection', () => {
  const ctx = fixture()
  render(<Activity ctx={ctx} />)
  fireEvent.click(button('Model · working'))
  fireEvent.click(button('Expand assignment'))
  const modal = document.querySelector('dialog.sw-full') as HTMLDialogElement
  modal.showModal = vi.fn(() => {
    modal.open = true
  })
  modal.close = vi.fn(() => {
    modal.open = false
  })
  fireEvent.click(button('Full screen inspector'))
  expect(modal.showModal).toHaveBeenCalledOnce()
  expect(within(modal).getByText(/all the way to the end/)).toBeTruthy()
  expect(document.querySelector('.sw-field.still')).toBeTruthy()
  fireEvent(modal, new Event('cancel', { cancelable: true }))
  expect(modal.open).toBe(false)
  expect(screen.getByText(/all the way to the end/)).toBeTruthy()
  expect(document.activeElement).toBe(button('Full screen inspector'))
  expect(ctx.act).not.toHaveBeenCalled()
})
it('scopes Files, Usage and the recorded Timeline to the selected worker without a worker dispatch', async () => {
  const ctx = fixture()
  render(<Activity ctx={ctx} />)
  fireEvent.click(button('Model · working'))
  fireEvent.click(tab('Files'))
  expect(screen.getByText('object.blend')).toBeTruthy()
  expect(screen.queryByText('export.mp4')).toBeNull()
  fireEvent.click(tab('Usage'))
  expect(screen.getByText(/130 reported tokens/)).toBeTruthy()
  expect(invoke).not.toHaveBeenCalled()
  vi.mocked(invoke).mockResolvedValueOnce({
    ...scope,
    run: 'run',
    before: null,
    events: [
      {
        seq: 10,
        task: 't0',
        at: 12,
        label: 'Measured activity',
        status: 'working',
        kind: 'status',
      },
    ],
  })
  fireEvent.click(tab('Timeline'))
  expect(await screen.findByText('Measured activity')).toBeTruthy()
  expect(invoke).toHaveBeenCalledWith(
    'event_history',
    expect.objectContaining({ project: 'project', run: 'run', task: 't0' }),
  )
  expect(ctx.act).not.toHaveBeenCalled()
})
it('starts paused for reduced motion, supports manual replay speeds, and suspends transitions while hidden', async () => {
  vi.useFakeTimers()
  vi.stubGlobal('matchMedia', () => ({
    matches: true,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false)
  const ctx = fixture()
  ctx.state.runs[0].status = 'completed'
  const steps: Step[] = ['working', 'verifying', 'completed'].map((status, at) => ({
    kind: 'tasks',
    id: 't0',
    status,
    at,
  }))
  vi.mocked(invoke).mockResolvedValueOnce(steps)
  render(<Activity ctx={ctx} />)
  await act(async () => {
    fireEvent.click(button('Replay'))
  })
  expect(button('Play transitions')).toBeTruthy()
  expect(screen.queryByRole('tab', { name: 'Usage' })).toBeNull()
  const slider = screen.getByRole('slider', { name: 'Playback position' }) as HTMLInputElement
  fireEvent.change(screen.getByLabelText('Playback speed'), { target: { value: '0.5' } })
  fireEvent.click(button('Play transitions'))
  hidden.mockReturnValue(true)
  fireEvent(document, new Event('visibilitychange'))
  act(() => vi.advanceTimersByTime(5000))
  expect(slider.value).toBe('0')
  hidden.mockReturnValue(false)
  fireEvent(document, new Event('visibilitychange'))
  act(() => vi.advanceTimersByTime(2000))
  expect(slider.value).toBe('1')
  expect(ctx.act).not.toHaveBeenCalled()
})
it('groups repeated failures, explains downstream impact and keeps resolved issues out of the active list', () => {
  const ctx = fixture(),
    state = ctx.state,
    run = state.runs[0]
  run.status = 'blocked'
  const reason = 'Tool access denied. password=do-not-copy'
  Object.assign(state.tasks[0], {
    status: 'blocked',
    reason: 'Tool access denied',
    tree: 'isolated',
  })
  const attempt = { ...state.attempts[0], status: 'blocked', reason: 'Tool access denied' }
  state.attempts = [attempt, { ...attempt, id: 'a2', at: 123 }]
  state.tasks.push({
    ...state.tasks[0],
    id: 'restored',
    status: 'completed',
    specialty: 'Recovered',
  })
  state.attempts.push({
    ...attempt,
    task: 'restored',
    reason: 'Worker token budget reached',
    id: 'a3',
  })
  state.activity.push({ ...scope, id: 'e', at: 1, run: run.id, text: reason, label: 'Warning' })
  expect(incidents(state, run)).toMatchObject([
    { level: 'Needs attention', count: 2 },
    { level: 'Resolved', count: 1 },
  ])
  const ui = render(<Diagnostics ctx={ctx} run={run} />)
  expect(screen.getByText(/Waiting on this worker · Animation/)).toBeTruthy()
  expect(screen.getByText(/An isolated working folder is recorded/)).toBeTruthy()
  expect(screen.getByText('Next step')).toBeTruthy()
  expect(screen.queryByRole('heading', { name: 'Usage limit reached' })).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: /^Resolved ·/ }))
  expect(screen.getByRole('heading', { name: 'Usage limit reached' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull()
  expect(ui.container.textContent).not.toContain('do-not-copy')
  expect(ctx.act).not.toHaveBeenCalled()
})

it('shows observed frame files while tolerating missing workload fields', () => {
  const ctx = fixture()
  const a = ctx.state.attempts[0]
  a.workload = {observed: 2, frame: 2, frames: 7, progress: 'Assigned output grew'} as typeof a.workload
  const ui = render(<Activity ctx={ctx}/>)
  fireEvent.click(button('Model · working'))
  expect(screen.getByText(/2 of 7 assigned frame files present/)).toBeTruthy()
  expect(ui.container.textContent).toContain('Write count unavailable')
  fireEvent.click(screen.getByRole('tab',{name:'Usage'}))
  expect(ui.container.textContent).not.toContain('NaN')
})
