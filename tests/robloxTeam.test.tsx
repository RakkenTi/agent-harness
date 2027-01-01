// @vitest-environment jsdom
import React from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { render, screen, fireEvent, cleanup, waitFor, within } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { Composer } from '../src/Composer'
import { emptyDraft, type Draft, type Project, type Settings } from '../src/model'
import { TeamPanel } from '../src/roblox/TeamPanel'
import { teamAvailable } from '../src/roblox/team'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => {
  cleanup()
  vi.resetAllMocks()
})

const studio = { id: 'beacon', kind: 'Roblox', permission: 3, trusted: true } as Project
const draft: Draft = {
  ...emptyDraft(),
  permission: 3,
  options: {
    mode: 'solo',
    count: 4,
    priority: 'normal',
    route: 'auto',
    access: 'read',
    effort: 'medium',
    strategy: 'economy',
    provider: { team: 'local', revision: 6 },
  },
}
const panel = () => within(screen.getByRole('region', { name: 'Roblox team' }))
const toggle = () => fireEvent.click(panel().getByRole('button'))
const type = (value: string) => fireEvent.change(screen.getByRole('textbox'), { target: { value } })
const submit = () => fireEvent.keyDown(screen.getByRole('textbox'), { key: 'Enter' })

function workspace(initial: Draft = draft, busy = false) {
  vi.mocked(invoke).mockResolvedValue({ count: 8, editing: false, reason: 'Roblox team selected.' })
  const send = vi.fn().mockResolvedValue(undefined)
  const onDraft = vi.fn()
  const report = vi.fn()
  const ui = (project = studio, chat = 'conversation', enabled = true) => (
    <React.StrictMode>
      <Composer
        draft={initial}
        onDraft={onDraft}
        send={send}
        report={report}
        command={vi.fn()}
        choices={[]}
        busy={busy}
        stop={vi.fn()}
        trusted={project.trusted}
        robloxEnabled={enabled && teamAvailable(project)}
        workerLimit={2}
        permission={project.permission}
        projectId={project.id}
        chatKey={chat}
      />
      <TeamPanel project={project} chat={chat} workerLimit={2} />
    </React.StrictMode>
  )
  const view = render(ui())
  return { send, onDraft, report, ui, ...view }
}

it('selects eight real specialties for one explicit send without modifying drafts or starting sessions', async () => {
  const { send, onDraft } = workspace()
  expect(panel().getAllByRole('listitem')).toHaveLength(8)
  for (const role of [
    'Lead',
    'Server',
    'Client',
    'UI',
    'World building',
    'Technical art',
    'QA',
    'Performance',
  ]) {
    expect(panel().getByText(role)).toBeTruthy()
  }
  expect(panel().getByText(/Up to 2 specialists/)).toBeTruthy()
  toggle()
  expect(send).not.toHaveBeenCalled()
  expect(invoke).not.toHaveBeenCalled()
  expect(onDraft).not.toHaveBeenCalled()
  type('Review the server and client.')
  await screen.findByText('Swarm ×8 · Read only')
  expect(vi.mocked(invoke).mock.calls.map(([name]) => name)).toEqual(['preview_route'])
  expect(vi.mocked(invoke).mock.calls[0][1]).toMatchObject({
    options: { robloxTeam: true, mode: 'swarm', count: 8, route: 'queue', access: 'read' },
    limit: 2,
  })
  expect(send).not.toHaveBeenCalled()
  expect(JSON.stringify(onDraft.mock.calls)).not.toContain('robloxTeam')
  expect(onDraft.mock.calls.at(-1)?.[0].options.mode).toBe('solo')
  submit()
  await waitFor(() => expect(send).toHaveBeenCalledOnce())
  expect(send.mock.calls[0][1]).toMatchObject({
    robloxTeam: true,
    mode: 'swarm',
    count: 8,
    route: 'queue',
    access: 'read',
    permission: 3,
    strategy: 'economy',
    provider: { team: 'local', revision: 6 },
  })
  await waitFor(() => expect(panel().getByRole('button').getAttribute('aria-pressed')).toBe('false'))
  type('An ordinary message')
  submit()
  await waitFor(() => expect(send).toHaveBeenCalledTimes(2))
  expect(send.mock.calls[1][1]).toMatchObject({
    mode: 'solo',
    count: 4,
    access: 'read',
    strategy: 'economy',
    route: 'auto',
  })
  expect(send.mock.calls[1][1].robloxTeam).toBeUndefined()
})

it('keeps the unsent selection and draft after a failure and allows manual removal', async () => {
  const { send, report } = workspace()
  send.mockRejectedValueOnce(Error('Permission changed'))
  toggle()
  type('Preserve this request')
  submit()
  await waitFor(() => expect(report).toHaveBeenCalledOnce())
  expect(send).toHaveBeenCalledOnce()
  expect(panel().getByRole('button').getAttribute('aria-pressed')).toBe('true')
  expect((screen.getByRole('textbox') as HTMLTextAreaElement).value).toBe('Preserve this request')
  fireEvent.click(within(screen.getByRole('region', { name: 'Message composer' })).getByText('Remove team'))
  expect(panel().getByRole('button').getAttribute('aria-pressed')).toBe('false')
  expect(send).toHaveBeenCalledOnce()
})

it('clears the profile on permission, chat, project, trust and plugin changes', () => {
  const { ui, rerender, send } = workspace()
  for (const next of [
    ui({ ...studio, permission: 4 }),
    ui(studio, 'other'),
    ui({ ...studio, id: 'other' }),
    ui({ ...studio, trusted: false }),
    ui({ ...studio, plugins: { roblox: false } }),
    ui(studio, 'conversation', false),
  ]) {
    toggle()
    expect(panel().getByRole('button').getAttribute('aria-pressed')).toBe('true')
    rerender(next)
    expect(panel().getByRole('button').getAttribute('aria-pressed')).toBe('false')
    rerender(ui())
    expect(panel().getByRole('button').getAttribute('aria-pressed')).toBe('false')
  }
  expect(send).not.toHaveBeenCalled()
})

it('queues the next request from Work mode without steering or reactivating hidden slot overrides', async () => {
  const { send } = workspace(
    {
      ...draft,
      options: {
        ...draft.options!,
        mode: 'swarm',
        count: 8,
        workerModes: { 1: 'standard', 8: 'persistent' },
      },
    },
    true,
  )
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  const select = screen.getByLabelText('Roblox team · 8 roles')
  fireEvent.click(select)
  expect((screen.getByLabelText('Work mode') as HTMLSelectElement).disabled).toBe(true)
  expect(screen.queryByLabelText('Workers')).toBeNull()
  expect(screen.queryByLabelText('Worker 8')).toBeNull()
  fireEvent.keyDown(select, { key: 'Escape' })
  type('Review the place.')
  submit()
  await waitFor(() => expect(send).toHaveBeenCalledOnce())
  expect(send.mock.calls[0][1]).toMatchObject({ route: 'queue', robloxTeam: true, strategy: 'economy' })
  expect(send.mock.calls[0][1].workerModes).toEqual({ '1': 'standard' })
})

it('never redirects a worker correction or silently consumes compaction', () => {
  const { send, unmount } = workspace(
    { ...draft, options: { ...draft.options!, route: 'steer', target: 'current' } },
    true,
  )
  expect((panel().getByRole('button') as HTMLButtonElement).disabled).toBe(true)
  expect(send).not.toHaveBeenCalled()
  unmount()
  const next = workspace()
  toggle()
  type('/compact')
  submit()
  expect(next.report).toHaveBeenCalledWith(expect.stringContaining('Compaction'))
  expect(next.send).not.toHaveBeenCalled()
})

it('limits availability to an enabled, trusted, non-personal Roblox project', () => {
  expect(teamAvailable(studio)).toBe(true)
  for (const key of ['pluginSafeMode', 'maintenancePending']) {
    expect(teamAvailable(studio, { [key]: true } as unknown as Settings)).toBe(false)
  }
  for (const p of [
    { kind: 'Folder' },
    { trusted: false },
    { personal: true },
    { plugins: { roblox: false } },
  ]) {
    expect(teamAvailable({ ...studio, ...p })).toBe(false)
  }
  render(<TeamPanel project={studio} chat="no-composer" />)
  expect((panel().getByRole('button') as HTMLButtonElement).disabled).toBe(true)
})
