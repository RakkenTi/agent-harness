// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { Providers } from '../src/Providers'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
const lane = (id: string, provider: string, billing: string, effort = 'Medium') => ({
  id,
  provider,
  billing,
  effort,
  model: 'Example',
  available: true,
  reason: '',
})
const registry = [
  lane('one', 'Google', 'subscription'),
  lane('two', 'ChatGPT', 'subscription'),
  {
    ...lane('three', 'OpenAI', 'credits'),
    available: false,
    reason: 'Quota unconfirmed',
    resetAt: 123456789,
  },
  lane('four', 'DeepSeek', 'balance'),
  lane('custom', 'Other', 'credits', 'High'),
]
const fixture = (policy: Record<string, unknown> = {}) => ({
  revision: 7,
  policy: {
    enabled: false,
    order: ['one'],
    overrides: [],
    allowPrivate: [],
    allowOverage: [],
    jobMicros: 0,
    dayMicros: 0,
    monthMicros: 0,
    preferPrimary: true,
    ...policy,
  },
  lanes: registry,
  preset: ['one', 'two', 'three', 'four'],
  recent: [],
})
const btn = (name: string | RegExp) => screen.getByRole('button', { name })
const click = (name: string | RegExp) => fireEvent.click(btn(name))
const label = (name: string) => screen.getByLabelText(name) as HTMLInputElement
const edit = (name: string, value: string) => fireEvent.change(label(name), { target: { value } })
const disabled = (name: string) => (btn(name) as HTMLButtonElement).disabled
async function mount(policy: Record<string, unknown> = {}) {
  const initial = fixture(policy)
  ipc.mockResolvedValueOnce(initial)
  render(<Providers project="project-A" />)
  await screen.findByText('Enable provider fallback')
  return initial
}
async function save(policy: Record<string, unknown>) {
  ipc.mockResolvedValueOnce({ ...fixture(policy), revision: 8 })
  click('Save settings')
  await screen.findByText('Provider settings saved.')
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: { op: 'save', expected: 7, policy, project: 'project-A' },
  })
}
it('reads only local settings and applies the live registry preset without enabling spend, overage or private access', async () => {
  const { policy, preset } = await mount()
  expect(ipc).toHaveBeenCalledWith('providers', { request: { op: 'get', project: 'project-A' } })
  expect(disabled('Save settings')).toBe(true)
  expect(label('Enable provider fallback').checked).toBe(false)
  click('Use coding preset')
  expect(ipc).toHaveBeenCalledTimes(1)
  expect(screen.getByText(/Quota unconfirmed/).textContent).toContain('Reset')
  expect(screen.getByText(/A zero limit blocks/)).toBeTruthy()
  const list = screen.getAllByRole('listitem')
  expect(list.map((r) => r.querySelector('strong')?.textContent)).toEqual([
    'Google',
    'ChatGPT',
    'OpenAI',
    'DeepSeek',
    undefined,
  ])
  expect(list.at(-1)?.textContent).toContain('Pause')
  await save({ ...policy, order: preset })
})
it('keeps four recovery choices independent of spend, private access and routing grants', async () => {
  const { policy } = await mount()
  const options = [
    'Resume after a verified subscription reset',
    'Resume after a verified credit refill',
    'Use remaining credits after subscription exhaustion',
    'Return to higher priority after a confirmed reset',
  ]
  expect(options.map((name) => label(name).checked)).toEqual([true, false, false, true])
  for (const name of options) fireEvent.click(label(name))
  await save({
    ...policy,
    resumeAllowance: false,
    resumeCredits: true,
    creditsAfterLimit: true,
    preferPrimary: false,
  })
})
it('checks full ledger holds against saved limits without applying edits or contacting a provider', async () => {
  const rows = [
    { job: 'task-a', project: 'one' },
    { job: 'task-a', project: 'one' },
  ]
  ipc.mockResolvedValueOnce({ ...fixture({ dayMicros: 2000000 }), recent: rows })
  render(<Providers project="project-A" />)
  await screen.findByText('Enable provider fallback')
  edit('Daily', '9')
  expect(screen.getAllByText('Include task task-a · one')).toHaveLength(1)
  const period = {
    capMicros: 2000000,
    recordedMicros: 1,
    heldMicros: 1000000,
    remainingMicros: 999999,
    overMicros: 0,
  }
  const summary = {
    at: 1735689600000,
    openMicros: 250000,
    unresolvedMicros: 750000,
    day: period,
    month: period,
    task: null,
  }
  ipc.mockResolvedValueOnce(summary)
  click('Check shared budget')
  const day = await screen.findByRole('region', { name: 'Today UTC' })
  expect(day.textContent).toContain('$0.999999 left of $2.00')
  expect(screen.getByText(/Shared holds include/).textContent).toContain(
    '$0.75 awaiting cost confirmation',
  )
  expect(ipc).toHaveBeenLastCalledWith('providers', { request: { op: 'budget', expected: 7 } })
  edit('Include recent task in budget check', 'task-a')
  expect(screen.queryByText('Today UTC')).toBeNull()
  ipc.mockResolvedValueOnce({
    ...summary,
    task: { ...period, capMicros: 1, remainingMicros: 0, overMicros: 1000000 },
  })
  click('Check shared budget')
  await screen.findByText('$1.00 above the saved limit')
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: { op: 'budget', expected: 7, job: 'task-a' },
  })
  ipc.mockRejectedValueOnce(new Error('Routing settings changed.'))
  click('Refresh shared budget')
  await screen.findByText('Routing settings changed.')
  expect(screen.queryByText('Today UTC')).toBeNull()
  expect(label('Daily').value).toBe('9')
  expect(ipc.mock.calls.map(([cmd]) => cmd)).toEqual(Array(4).fill('providers'))
})
it('pages older holds and checks tasks beyond recent routing history without changing settings', async () => {
  await mount()
  const period = {
    capMicros: 2000000, recordedMicros: 0, heldMicros: 1000000,
    remainingMicros: 1000000, overMicros: 0,
  }
  const older = {
    job: 'archive', project: 'project-B', role: 'writer', worker: 'writer-4', lane: 'three',
    started: 1735689600000, closed: 1735689670000, reservedMicros: 750000,
    status: 'network', revision: 4,
  }
  const summary = {
    at: 1735690000000, openMicros: 250000, unresolvedMicros: 750000,
    day: period, month: period, task: null, older: 12,
    holds: [{ ...older, job: 'today', closed: null, status: 'reserved', reservedMicros: 250000 }],
  }
  ipc.mockResolvedValueOnce(summary)
  click('Check shared budget')
  await screen.findByText('Open reservation')
  const page = { ...summary, older: null, holds: [older] }
  ipc.mockResolvedValueOnce(page)
  click('Older holds')
  await screen.findByText('Delivery uncertain · cost unconfirmed')
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: { op: 'budget', expected: 7, before: 12 },
  })
  const list = within(screen.getByRole('region', { name: 'Held reservations' }))
  expect(list.getByText(/Worker writer-4/).textContent).toContain('project-B · Task archive')
  expect(list.getByText(/Revision 4/).textContent).toContain('OpenAI')
  expect(list.getByText(/Reserved Wed/).textContent).toContain('00:01:10 GMT')
  expect(list.getByText('$0.75 held')).toBeTruthy()
  expect(btn('Newest holds')).toBeTruthy()
  ipc.mockResolvedValueOnce({ ...page, task: period })
  click('Check task archive')
  await screen.findByText('Holds for selected task')
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: { op: 'budget', expected: 7, job: 'archive' },
  })
  expect(label('Include recent task in budget check').value).toBe('archive')
  expect(screen.queryByText('Newest holds')).toBeNull()
  edit('Include recent task in budget check', '')
  expect(screen.queryByText('Holds for selected task')).toBeNull()
  expect(ipc.mock.calls.map(([cmd]) => cmd)).toEqual(Array(4).fill('providers'))
})
it('adds, reorders and removes arbitrary registered combinations and permits an intentional empty order', async () => {
  const { policy } = await mount()
  edit('Provider option', 'custom')
  click('Add option')
  click(/^Move up Other/)
  expect(screen.getAllByRole('listitem')[0].textContent).toContain('High')
  expect(screen.queryByRole('option', { name: /Other/ })).toBeNull()
  click(/^Move down Other/)
  click(/^Remove Google/)
  click(/^Remove Other/)
  expect(screen.getByText(/Pause this scope/)).toBeTruthy()
  fireEvent.click(label('Return to higher priority after a confirmed reset'))
  await save({ ...policy, order: [], preferPrimary: false })
})
it('clones the matching project order for a project and role override, checks duplicates and keeps unrelated rules intact', async () => {
  const overrides = [
    { project: 'project-A', order: ['four'] },
    { role: 'assistant', order: ['two'] },
  ]
  const { policy } = await mount({ overrides })
  click('Add override')
  expect(label('Project ID').value).toBe('project-A')
  expect(disabled('Create override')).toBe(true)
  edit('Role ID', 'invalid role')
  expect(disabled('Create override')).toBe(true)
  edit('Role ID', 'assistant')
  click('Create override')
  expect(screen.getAllByRole('listitem')[0].textContent).toContain('DeepSeek')
  edit('Provider option', 'three')
  click('Add option')
  await save({
    ...policy,
    overrides: [
      ...overrides,
      { project: 'project-A', role: 'assistant', order: ['four', 'three'] },
    ],
  })
})
it('allows a role-only rule and removing a different rule without altering the universal chain', async () => {
  const { policy } = await mount({ overrides: [{ project: 'another', order: ['custom'] }] })
  click('Add override')
  click('Use all projects')
  edit('Role ID', 'planner')
  click('Create override')
  edit('Routing scope', '0')
  click('Remove override')
  await save({ ...policy, overrides: [{ role: 'planner', order: ['one'] }] })
})
it('keeps offline grants until explicitly changed and separates privacy from billing for each registered option', async () => {
  const { policy } = await mount({ allowPrivate: ['three'] })
  click('Permissions')
  expect(screen.getAllByText(/Credits only/)).toHaveLength(2)
  expect(screen.getByText(/Prepaid balance only/)).toBeTruthy()
  const google = within(screen.getByRole('region', { name: /Google/ }))
  const other = within(screen.getByRole('region', { name: /Other/ }))
  fireEvent.click(google.getByLabelText('Allow overage within spend limits'))
  fireEvent.click(other.getByLabelText('Allow private context'))
  expect(
    (other.getByLabelText('Allow overage within spend limits') as HTMLInputElement).checked,
  ).toBe(false)
  click('Routing')
  click('Use coding preset')
  await save({
    ...policy,
    order: fixture().preset,
    allowPrivate: ['three', 'custom'],
    allowOverage: ['one'],
  })
})
it('uses exact six-decimal dollar amounts and rejects negative, excessive precision, exponential and unsafe values', async () => {
  const { policy } = await mount()
  fireEvent.click(label('Enable provider fallback'))
  for (const v of ['-0.01', '1.0000009', '1e3', '9007199254.740992', '']) {
    edit('Per task', v)
    expect(disabled('Save settings')).toBe(true)
    expect(screen.getByRole('alert')).toBeTruthy()
  }
  edit('Per task', '.000001')
  edit('Daily', '1.004500')
  expect(screen.getByText(/A zero limit blocks/)).toBeTruthy()
  edit('Monthly', '9007199254.740991')
  expect(screen.getByText(/Proposed paid routing/).textContent).toContain('$0.000001')
  await save({
    ...policy,
    enabled: true,
    jobMicros: 1,
    dayMicros: 1004500,
    monthMicros: Number.MAX_SAFE_INTEGER,
  })
  expect(label('Monthly').value).toBe('9007199254.740991')
})
it('waits for a fresh revision before editing another project', async () => {
  ipc
    .mockResolvedValueOnce(fixture())
    .mockResolvedValueOnce({ ...fixture({ jobMicros: 120000 }), revision: 12 })
  const view = render(<Providers project="first" />)
  await screen.findByText(/Revision 7/)
  edit('Per task', '0.07')
  view.rerender(<Providers project="second" />)
  expect(screen.queryByLabelText('Per task')).toBeNull()
  await screen.findByText(/Revision 12/)
  expect(label('Per task').value).toBe('0.12')
  expect(disabled('Save settings')).toBe(true)
  expect(ipc).toHaveBeenCalledTimes(2)
})
it('preserves draft limits after rejection and explicitly refreshes instead of silently resubmitting a stale version', async () => {
  await mount()
  edit('Daily', '0.04')
  ipc.mockRejectedValueOnce('Routing settings changed.')
  click('Save settings')
  await screen.findByRole('alert')
  expect(label('Daily').value).toBe('0.04')
  expect(disabled('Refresh')).toBe(true)
  click('Discard edits')
  ipc.mockResolvedValueOnce({ ...fixture({ dayMicros: 10000 }), revision: 9 })
  click('Refresh')
  await screen.findByText(/Revision 9/)
  expect(label('Daily').value).toBe('0.01')
  expect(ipc).toHaveBeenCalledTimes(3)
})
it('distinguishes unknown costs, reservations and confirmed zero, filtering history without a provider call', async () => {
  const item = {
    lane: 'three',
    at: 12345,
    status: 'pending',
    reservedMicros: 3,
    costMicros: null,
    inputTokens: null,
    outputTokens: 0,
    project: 'p',
    role: 'assistant',
    request: 'r1',
    job: 'job',
    reason: 'Awaiting result',
  }
  ipc.mockResolvedValueOnce({
    ...fixture(),
    recent: [item, { ...item, request: 'r2', lane: 'one', status: 'done', costMicros: 0 }],
  })
  render(<Providers />)
  await screen.findByText('Enable provider fallback')
  click('History')
  expect(screen.getByText(/Cost unconfirmed/)).toBeTruthy()
  expect(screen.getByText(/done · \$0\.00/)).toBeTruthy()
  edit('Filter history', 'three')
  expect(screen.queryByText(/done · \$0\.00/)).toBeNull()
  fireEvent.click(screen.getByText(/Cost unconfirmed/))
  expect(screen.getByText('$0.000003')).toBeTruthy()
  expect(screen.getByText('Input tokens').nextElementSibling?.textContent).toBe('Unknown')
  expect(screen.getByText('Output tokens').nextElementSibling?.textContent).toBe('0')
  expect(screen.getByText('Of which cached').nextElementSibling?.textContent).toBe('Unknown')
  expect(screen.getByText('Of which reasoning').nextElementSibling?.textContent).toBe('Unknown')
  expect(screen.getByText('Awaiting result')).toBeTruthy()
  expect(ipc).toHaveBeenCalledTimes(1)
})
