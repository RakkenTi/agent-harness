// @vitest-environment jsdom
import { useState } from 'react'
import { afterEach, expect, it, vi } from 'vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import {
  Providers,
  ComposerProviders,
  WorkerProviderSelector,
  TeamPresetSelector,
  FallbackOrderSelector,
} from '../src/Providers'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
const policy = {
  enabled: true,
  order: ['one', 'two'],
  overrides: [],
  allowPrivate: ['one'],
  allowOverage: [],
  jobMicros: 0,
  dayMicros: 0,
  monthMicros: 0,
  preferPrimary: true,
  defaultTeam: 'studio',
  teams: [
    { id: 'studio', name: 'Studio', roles: [{ role: 'reviewer', order: ['two'] }], workers: [] },
  ],
}
const snapshot = {
  revision: 13,
  policy,
  lanes: [
    {
      id: 'one',
      provider: 'First',
      billing: 'subscription',
      model: 'Model',
      effort: 'Medium',
      available: false,
      reason: 'Missing evidence',
    },
    {
      id: 'two',
      provider: 'Second',
      billing: 'subscription',
      model: 'Model',
      effort: 'High',
      available: true,
      reason: '',
    },
  ],
  preset: ['two', 'one'],
  recent: [],
}
const scope = { project: 'example', role: 'reviewer' }
const preview = {
  revision: 13,
  team: 'studio',
  source: 'team-role',
  order: ['two'],
  lane: 'two',
  checks: [{ lane: 'two', status: 'ready', reason: 'Verified' }],
}
const btn = (name: string | RegExp) => screen.getByRole('button', { name })
const click = (name: string | RegExp) => fireEvent.click(btn(name))
const label = (name: string) => screen.getByLabelText(name) as HTMLInputElement
const edit = (name: string, value: string) => fireEvent.change(label(name), { target: { value } })
const disabled = (name: string) => (btn(name) as HTMLButtonElement).disabled
async function mount() {
  ipc.mockResolvedValueOnce(snapshot)
  render(<Providers />)
  await screen.findByText('Enable provider fallback')
  click('Teams')
}
async function save(next: unknown) {
  ipc.mockResolvedValueOnce({ ...snapshot, revision: 14, policy: next })
  click('Save settings')
  await screen.findByText('Provider settings saved.')
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: { op: 'save', expected: 13, policy: next },
  })
}

it('creates, copies and edits precise role and worker orders without granting permissions', async () => {
  await mount()
  click('New team')
  const id = label('Choose a team').value
  expect(id).toMatch(/^[a-zA-Z0-9_-]{1,100}$/)
  edit('Team name', '  Creative  ')
  fireEvent.click(label('Use as default team'))
  edit('Role ID', 'asset design')
  expect(disabled('Create order')).toBe(true)
  edit('Role ID', 'artist')
  click('Create order')
  click(/^Move up Second/)
  click('Duplicate order')
  edit('Role ID', 'artist')
  expect(disabled('Copy order')).toBe(true)
  edit('Applies to', 'worker')
  edit('Worker ID', 'worker_2')
  click('Copy order')
  click(/^Remove Second/)
  expect(ipc).toHaveBeenCalledTimes(1)
  await save({
    ...policy,
    defaultTeam: id,
    teams: [
      ...policy.teams,
      {
        id,
        name: 'Creative',
        roles: [{ role: 'artist', order: ['two', 'one'] }],
        workers: [{ worker: 'worker_2', order: ['one'] }],
      },
    ],
  })
})
it('duplicates a team, rejects matching names and removes a deleted default without changing the copy', async () => {
  await mount()
  click('Duplicate team')
  const id = label('Choose a team').value
  edit('Team name', ' sTuDio ')
  expect(disabled('Save settings')).toBe(true)
  expect(screen.getByRole('alert').textContent).toContain('unique')
  edit('Team name', 'Second team')
  click('Rename target')
  edit('Role ID', 'proofreader')
  click('Rename target')
  edit('Choose a team', 'studio')
  expect(label('Team order').value).toBe('role/reviewer')
  click('Remove team')
  const { defaultTeam, ...rest } = policy
  expect(defaultTeam).toBe('studio')
  await save({
    ...rest,
    teams: [
      { id, name: 'Second team', roles: [{ role: 'proofreader', order: ['two'] }], workers: [] },
    ],
  })
})

it('only binds composer revision on edits and explains unverified and unevaluated destinations on explicit preview', async () => {
  const revision = vi.fn()
  function Draft() {
    const [team, onTeam] = useState<string>()
    const [order, onOrder] = useState<string[]>()
    return (
      <ComposerProviders {...scope} {...{ order, team, onOrder, onTeam }} onRevision={revision} />
    )
  }
  ipc.mockResolvedValueOnce(snapshot)
  render(<Draft />)
  expect(ipc).not.toHaveBeenCalled()
  click('Team and fallback')
  await screen.findByLabelText('Team preset')
  expect(revision).not.toHaveBeenCalled()
  edit('Team preset', 'studio')
  expect(revision).toHaveBeenCalledExactlyOnceWith(13)
  ipc.mockResolvedValueOnce(preview)
  click('Customize order')
  await screen.findByText('Custom order')
  expect(revision).toHaveBeenCalledTimes(2)
  click('Use coding preset')
  ipc.mockResolvedValueOnce({
    ...preview,
    source: 'worker',
    order: ['two', 'one'],
    checks: [{ lane: 'two', status: 'paused', reason: 'Missing private consent' }],
    lane: undefined,
    reason: 'Paused.',
  })
  click('Preview order')
  await screen.findByText(/Availability unverified/)
  expect(screen.getByText(/Missing private consent/)).toBeTruthy()
  expect(screen.getByText(/Permissions and spending limits stay local/)).toBeTruthy()
  expect(revision).toHaveBeenCalledTimes(3)
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: {
      op: 'preview',
      expected: 13,
      ...scope,
      private: true,
      capabilities: [],
      team: 'studio',
      order: ['two', 'one'],
    },
  })
  click('Use inherited order')
  expect(screen.queryByText('Custom order')).toBeNull()
  expect(revision).toHaveBeenCalledTimes(4)
})
it('stages worker changes through preview and only applies once with the explicit empty pause order', async () => {
  const onApply = vi.fn()
  const direct = vi.fn()
  const worker = { ...scope, worker: 'person_1', job: 'job_3', capabilities: ['files'] }
  ipc.mockResolvedValueOnce(snapshot)
  render(
    <WorkerProviderSelector
      {...worker}
      onApply={onApply}
      onOrder={direct}
      onTeam={direct}
      onRevision={direct}
    />,
  )
  click('Worker routing')
  await screen.findByLabelText('Team preset')
  expect(disabled('Apply to worker')).toBe(true)
  edit('Team preset', 'studio')
  ipc.mockResolvedValueOnce(preview)
  click('Customize order')
  await screen.findByText('Custom order')
  click(/^Remove Second/)
  ipc.mockResolvedValueOnce({
    revision: 13,
    order: [],
    source: 'worker',
    checks: [],
    reason: 'No providers remain.',
  })
  click('Preview order')
  await screen.findByText('No providers remain.')
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: { op: 'preview', expected: 13, ...worker, private: true, team: 'studio', order: [] },
  })
  expect(onApply).not.toHaveBeenCalled()
  click('Apply to worker')
  await waitFor(() => expect(disabled('Apply to worker')).toBe(true))
  expect(onApply).toHaveBeenCalledExactlyOnceWith({ team: 'studio', order: [], revision: 13 })
  expect(direct).not.toHaveBeenCalled()
})
it('rejects stale preview copies and makes missing teams replaceable through independent selectors', async () => {
  const change = vi.fn()
  ipc.mockResolvedValueOnce(snapshot)
  const { unmount } = render(<TeamPresetSelector {...scope} team="gone" onTeam={change} />)
  await screen.findByText(/Replace the missing team/)
  edit('Team preset', 'studio')
  expect(change).toHaveBeenCalledExactlyOnceWith('studio')
  unmount()
  ipc.mockResolvedValueOnce(snapshot).mockResolvedValueOnce({ ...preview, revision: 14 })
  render(<FallbackOrderSelector {...scope} onOrder={change} />)
  await screen.findByText('Customize order')
  click('Customize order')
  await screen.findByText(/Settings changed/)
  expect(change).toHaveBeenCalledTimes(1)
})

it('refreshes an outdated composer policy without rebinding a draft until explicitly accepted', async () => {
  const onRevision = vi.fn()
  ipc
    .mockResolvedValueOnce(snapshot)
    .mockRejectedValueOnce('Settings changed')
    .mockResolvedValueOnce({ ...snapshot, revision: 14 })
    .mockResolvedValueOnce({ ...preview, revision: 14 })
  render(<ComposerProviders {...scope} revision={13} team="studio" onRevision={onRevision} />)
  click(/Team and fallback/)
  await screen.findByText('Preview order')
  click('Preview order')
  await screen.findByText('Refresh provider settings')
  click('Refresh provider settings')
  await screen.findByText(/another policy revision/)
  click('Preview order')
  await screen.findByText('Use previewed revision')
  expect(screen.getByText(/Private work blocked by policy/)).toBeTruthy()
  expect(onRevision).not.toHaveBeenCalled()
  click('Use previewed revision')
  expect(onRevision).toHaveBeenCalledExactlyOnceWith(14)
})

const research = {
  project: 'example',
  role: 'researcher',
  slot: 1,
  previewCount: 5,
  team: 'studio',
}

it('previews each research slot, numbered team leads and the final lead without running or saving', async () => {
  const onSelect = vi.fn()
  const onRevision = vi.fn()
  ipc
    .mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce({
      ...preview,
      source: 'team-worker',
      order: ['one', 'two'],
      checks: [
        { lane: 'one', status: 'skipped', reason: 'Allowance exhausted' },
        ...preview.checks,
      ],
    })
    .mockResolvedValueOnce({
      ...preview,
      lane: undefined,
      reason: 'Needs private permission',
      checks: [{ lane: 'two', status: 'paused', reason: 'Needs private permission' }],
    })
    .mockResolvedValue(preview)
  render(
    <ComposerProviders
      {...research}
      textResearch
      revision={12}
      onSelect={onSelect}
      onRevision={onRevision}
    />,
  )
  click(/Team and fallback/)
  await screen.findByText('Preview all workers (8)')
  expect(ipc).toHaveBeenCalledExactlyOnceWith('providers', {
    request: { op: 'get', project: 'example' },
  })
  click('Preview all workers (8)')
  expect(disabled('Preview order')).toBe(true)
  const rows = within(await screen.findByRole('list', { name: 'Worker routes' })).getAllByRole(
    'listitem',
  )
  expect(rows).toHaveLength(8)
  expect(rows[0].textContent).toContain('Fallback · Second · Model · High · Subscription')
  expect(rows[0].textContent).toContain('Skipped First · Allowance exhausted')
  expect(rows[1].textContent).toContain('On hold')
  expect(rows[1].textContent).toContain('Needs private permission')
  expect(rows[5].textContent).toContain('Team lead 1')
  expect(rows[7].textContent).toContain('Final lead')
  expect(screen.getByText(/Unconfirmed until execution/)).toBeTruthy()
  expect(screen.getByText(/7 eligible · 1 on hold/)).toBeTruthy()
  expect(ipc.mock.calls.slice(1)).toEqual(
    [
      ...[1, 2, 3, 4, 5].map((slot) => ({ role: 'researcher', slot, capabilities: ['text'] })),
      ...[1, 2].map((slot) => ({ role: 'teamLead', slot, capabilities: ['tools'] })),
      { role: 'lead', capabilities: ['tools'] },
    ].map((target) => [
      'providers',
      {
        request: {
          op: 'preview',
          project: 'example',
          expected: 13,
          private: true,
          team: 'studio',
          ...target,
        },
      },
    ]),
  )
  expect(onSelect).not.toHaveBeenCalled()
  expect(onRevision).not.toHaveBeenCalled()
  click('Use previewed revision')
  expect(onRevision).toHaveBeenCalledExactlyOnceWith(13)
})

it('preserves an explicit pause order and limits four researchers to one final lead', async () => {
  ipc.mockResolvedValueOnce(snapshot).mockResolvedValue({
    ...preview,
    order: [],
    checks: [],
    lane: undefined,
    reason: 'No eligible provider remains. Work paused.',
  })
  render(
    <ComposerProviders
      {...research}
      previewCount={4}
      order={[]}
      privateContext={false}
      job="job1"
      capabilities={['text']}
    />,
  )
  click(/Team and fallback/)
  await screen.findByText('Preview all workers (5)')
  click('Preview all workers (5)')
  await screen.findByText(/0 eligible · 5 on hold/)
  expect(ipc.mock.calls.slice(1)).toEqual(
    [1, 2, 3, 4, 0].map((slot) => [
      'providers',
      {
        request: {
          op: 'preview',
          expected: 13,
          team: 'studio',
          order: [],
          private: false,
          project: 'example',
          job: 'job1',
          ...(slot ? { role: 'researcher', slot } : { role: 'lead' }),
          capabilities: ['tools'],
        },
      },
    ]),
  )
})

it('discards superseded in-flight previews, stops on changed policy and publishes no partial routes', async () => {
  let release!: (value: typeof preview) => void
  ipc
    .mockResolvedValueOnce(snapshot)
    .mockReturnValueOnce(
      new Promise<typeof preview>((resolve) => {
        release = resolve
      }),
    )
    .mockResolvedValueOnce(preview)
    .mockResolvedValueOnce({ ...preview, revision: 14 })
  const { rerender } = render(<ComposerProviders {...research} />)
  click(/Team and fallback/)
  await screen.findByText('Preview all workers (8)')
  click('Preview all workers (8)')
  rerender(<ComposerProviders {...research} textResearch />)
  await act(async () => release(preview))
  expect(ipc).toHaveBeenCalledTimes(2)
  expect(screen.queryByLabelText('Worker routes')).toBeNull()
  click('Preview all workers (8)')
  await screen.findByText(/Settings changed/)
  expect(ipc).toHaveBeenCalledTimes(4)
  expect(screen.queryByLabelText('Worker routes')).toBeNull()
  rerender(<ComposerProviders {...research} role="planner" />)
  expect(screen.queryByText(/Preview all workers/)).toBeNull()
  expect(btn('Preview order')).toBeTruthy()
})
