// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { GoalEditor, Goals, GoalWindow } from '../src/Background'
import type { Context } from '../src/App'
import type { Goal } from '../src/model'

afterEach(cleanup)
function form() {
  const save = vi.fn().mockResolvedValue(true)
  const cancel = vi.fn()
  render(<GoalEditor save={save} cancel={cancel} />)
  const field = (name: string, value: string) =>
    fireEvent.change(screen.getByLabelText(name), { target: { value } })
  field('Objective', 'Check the examples')
  field('Assigned paths', 'docs')
  return {
    field,
    save,
    cancel,
    submit: screen.getByText('Review and authorize') as HTMLButtonElement,
  }
}
it('keeps one-time defaults and sends no recurring grant without a selection', async () => {
  const { save, submit, cancel } = form()
  fireEvent.click(submit)
  expect(save).toHaveBeenCalledWith(expect.objectContaining({ schedule: null }))
  await waitFor(() => expect(cancel).toHaveBeenCalledOnce())
})
it('requires bounded repeats and one explicit review', async () => {
  const { save, field, submit } = form()
  field('Run schedule', 'repeat')
  field('Total runs', '32')
  expect(submit.disabled).toBe(true)
  field('Total runs', '3')
  field('Hours after each success', '0')
  expect(submit.disabled).toBe(true)
  field('Hours after each success', '48')
  field('Start after hours', '3')
  expect(save).not.toHaveBeenCalled()
  fireEvent.click(submit)
  expect(save).toHaveBeenCalledWith(
    expect.objectContaining({
      schedule: { total: 3, afterHours: 3, intervalHours: 48 },
    }),
  )
})
it('drops the hidden repeat interval for a delayed one-time objective', () => {
  const { save, field, submit } = form()
  field('Run schedule', 'repeat')
  field('Total runs', '1')
  expect(submit.disabled).toBe(true)
  field('Start after hours', '4')
  fireEvent.click(submit)
  expect(save).toHaveBeenCalledWith(
    expect.objectContaining({
      schedule: { total: 1, afterHours: 4, intervalHours: 0 },
    }),
  )
})
it('bounds a single immediate overnight run and rejects partial or invalid window input', () => {
  const { save, field, submit } = form()
  field('Run schedule', 'repeat')
  field('Total runs', '1')
  for (const bad of ['0', '1e', '0.5', '721']) {
    field('Work window in hours', bad)
    expect(submit.disabled).toBe(true)
  }
  field('Work window in hours', '8')
  expect(submit.disabled).toBe(false)
  expect(screen.getByText(/closes 8 h after each run/)).toBeTruthy()
  fireEvent.click(submit)
  expect(save).toHaveBeenCalledWith(
    expect.objectContaining({
      schedule: { total: 1, afterHours: 0, intervalHours: 0, windowHours: 8 },
    }),
  )
})
it('explicitly clears the window when switching back to once when eligible', () => {
  const { save, field, submit } = form()
  field('Run schedule', 'repeat')
  field('Work window in hours', '8')
  field('Run schedule', 'once')
  fireEvent.click(submit)
  expect(save).toHaveBeenCalledWith(expect.objectContaining({ schedule: null }))
})
it('confines a bounded one-off to one run despite previously entered repeat settings', () => {
  const { save, field, submit } = form()
  field('Run schedule', 'repeat')
  field('Total runs', '20')
  field('Hours after each success', '12')
  field('Run schedule', 'window')
  expect(submit.disabled).toBe(true)
  expect(screen.queryByLabelText('Total runs')).toBeNull()
  field('Work window in hours', '6')
  field('Start after hours', '2')
  expect(save).not.toHaveBeenCalled()
  fireEvent.click(submit)
  expect(save).toHaveBeenCalledExactlyOnceWith(
    expect.objectContaining({
      schedule: { afterHours: 2, intervalHours: 0, total: 1, windowHours: 6 },
    }),
  )
})
it('preflights native byte and count limits before authorization', () => {
  const { save, field, submit } = form()
  for (const [label, value] of [
    ['Objective', '三'.repeat(2667)],
    ['Assigned paths', '文'.repeat(171)],
    ['Acceptance criteria', 'x\n'.repeat(33)],
    ['Acceptance criteria', '文'.repeat(167)],
  ]) {
    field(label, value)
    expect(submit.disabled).toBe(true)
    field(label, 'short')
  }
  expect(submit.disabled).toBe(false)
  expect(save).not.toHaveBeenCalled()
})

function queue() {
  const current: Goal = {
    id: 'now',
    project: 'p',
    version: 4,
    status: 'assigned',
    run: 'work',
    category: 'tests',
    objective: 'Check fixtures',
    paths: ['docs'],
    checks: ['Verify examples'],
    priority: 'high',
    started: 2,
    schedule: { total: 3, afterHours: 1, intervalHours: 12, windowHours: 4 },
    at: 10,
  }
  const save = vi.fn().mockResolvedValue(true)
  const ctx = {
    project: {
      id: 'p',
      proactive: true,
      trusted: true,
      git: true,
      proactivePolicy: { allowed: ['tests'], within: ['docs'], exclude: [], boundaries: '' },
    },
    state: {
      goals: [
        current,
        {
          ...current,
          id: 'next',
          objective: 'Review glossary',
          run: undefined,
          schedule: null,
          status: 'pending',
          paths: ['README.md'],
        },
        { ...current, id: 'hidden', objective: 'Other folder', project: 'elsewhere' },
      ],
      runs: [{ id: 'work', project: 'p', chat: 'session', branch: 'main', status: 'blocked' }],
      chats: [{ id: 'session', project: 'p', branch: 'main' }],
    },
    follow: vi.fn(),
    navigate: vi.fn(),
  } as unknown as Context
  const refresh = () => <Goals ctx={ctx} save={save} />
  const view = render(refresh())
  return { save, ctx, reload: () => view.rerender(refresh()) }
}
it('filters the queue by project, attention and path, and links to scoped diagnostics without dispatch', () => {
  const { ctx, save, reload } = queue()
  expect(screen.queryByText(/Other folder/)).toBeNull()
  const select = screen.getByLabelText('Objective queue')
  fireEvent.change(select, { target: { value: 'attention' } })
  expect(screen.queryByText(/Review glossary/)).toBeNull()
  fireEvent.click(screen.getByText(/Check fixtures · blocked/))
  fireEvent.click(screen.getByRole('button', { name: 'Inspect blocker' }))
  expect(ctx.follow).toHaveBeenCalledWith('work', 'diagnostics')
  ctx.state.chats[0].project = 'other'
  reload()
  expect(screen.queryByText('Inspect blocker')).toBeNull()
  fireEvent.change(select, { target: { value: 'all' } })
  fireEvent.change(screen.getByLabelText('Search objectives and paths'), {
    target: { value: 'readme' },
  })
  expect(screen.queryByText(/Check fixtures/)).toBeNull()
  expect(screen.getByText(/Review glossary · pending/)).toBeTruthy()
  expect(save).not.toHaveBeenCalled()
})
it('warns before cancelling active work and clears confirmation if the run changes', () => {
  const { ctx, save, reload } = queue()
  fireEvent.change(screen.getByLabelText('Objective queue'), { target: { value: 'scheduled' } })
  fireEvent.click(screen.getByText(/Check fixtures · blocked/))
  fireEvent.click(screen.getByRole('button', { name: 'Pause goal' }))
  expect(screen.getByText(/cancels any active run/)).toBeTruthy()
  expect(save).not.toHaveBeenCalled()
  ctx.state.runs[0].status = 'working'
  reload()
  expect(screen.queryByText('Confirm pause and cancel active run')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Retire' }))
  fireEvent.click(screen.getByRole('button', { name: 'Keep objective' }))
  expect(save).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Pause goal' }))
  fireEvent.click(screen.getByRole('button', { name: 'Confirm pause and cancel active run' }))
  expect(save).toHaveBeenCalledExactlyOnceWith({ op: 'pause', entry: 'now', version: 4 })
})
it('shows reauthorization and policy boundaries for edited schedules without granting access', () => {
  const { ctx, save, reload } = queue()
  ctx.state.goals[0].status = 'paused'
  reload()
  fireEvent.click(screen.getByText(/Check fixtures · paused/))
  fireEvent.click(screen.getByRole('button', { name: 'Review and restart' }))
  expect(screen.getByText(/resets the count/)).toBeTruthy()
  const submit = screen.getByText('Review and authorize') as HTMLButtonElement
  expect(submit.disabled).toBe(false)
  fireEvent.change(screen.getByLabelText('Category'), { target: { value: 'bugs' } })
  expect(submit.disabled).toBe(true)
  ctx.project.proactive = false
  reload()
  expect(screen.getByText(/Scheduled work needs/)).toBeTruthy()
  expect(submit.disabled).toBe(true)
  expect(save).not.toHaveBeenCalled()
})
it('renews only an expired occurrence after its running workers have stopped', () => {
  const save = vi.fn().mockResolvedValue(true)
  const goal = {
    status: 'assigned',
    id: 'goal',
    project: 'project',
    version: 3,
    category: 'tests',
    objective: 'Check examples',
    paths: ['docs'],
    checks: ['Review changes'],
    priority: 'normal',
    at: 1,
    windowUntil: 1000,
    windowExpired: true,
    started: 1,
    schedule: { total: 3, afterHours: 1, intervalHours: 12, windowHours: 4 },
  }
  const { rerender } = render(<GoalWindow goal={goal} status="pausing" save={save} />)
  const button = () => screen.getByRole('button', { name: 'Review and renew for 4 h' })
  fireEvent.click(button())
  expect(save).not.toHaveBeenCalled()
  rerender(<GoalWindow goal={goal} status="paused" save={save} />)
  fireEvent.click(button())
  expect(save).toHaveBeenCalledWith({
    op: 'renew',
    entry: 'goal',
    version: 3,
    schedule: goal.schedule,
    objective: 'Check examples',
    category: 'tests',
    paths: ['docs'],
    checks: ['Review changes'],
  })
  rerender(<GoalWindow goal={{ ...goal, windowExpired: false }} status="paused" save={save} />)
  expect(screen.queryByRole('button')).toBeNull()
})
