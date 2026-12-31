// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'
const ipc = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke: ipc }))
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
const view = {
  project: 'work',
  chat: 'demo',
  projects: [{ id: 'work', folder: '/sample' }],
  chats: [{ id: 'demo', project: 'work', title: 'Test' }],
  messages: [],
  older: false,
}
const profiles = ['Studio', 'Review'].map((name) => ({
  id: name.toLowerCase(),
  name,
  roles: [],
  workers: [],
}))
const snapshot = {
  revision: 7,
  policy: {
    enabled: true,
    order: ['native'],
    teams: profiles,
    overrides: [],
    allowPrivate: [],
    allowOverage: [],
    jobMicros: 0,
    dayMicros: 0,
    monthMicros: 0,
    preferPrimary: true,
  },
  lanes: [
    {
      id: 'native',
      provider: 'ChatGPT via Codex',
      model: 'GPT-6.3 Astra',
      effort: 'medium',
      billing: 'subscription',
      available: true,
      reason: '',
    },
  ],
  preset: ['native'],
  recent: [],
}
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const edit = (field: HTMLElement, value: string) => fireEvent.change(field, { target: { value } })
const studio = { revision: 7, team: 'studio' }
const reviewer = { revision: 7, team: 'review' }
async function open() {
  ipc.mockImplementation(async (cmd, args) => {
    if (cmd === 'portable_snapshot') return view
    if (cmd === 'portable_file') return { text: 'old', baseline: args.path }
    if (cmd === 'providers' && args.request.op === 'get') return snapshot
    if (cmd === 'providers' && args.request.op === 'preview')
      return {
        revision: 7,
        source: 'default',
        order: ['native'],
        checks: [],
        reason: 'Held for review',
      }
    if (cmd === 'portable_ask' || cmd === 'portable_stage') return false
    if (cmd === 'portable_note') return true
    throw Error(cmd)
  })
  render(<Portable />)
  await screen.findByText('Changes')
}
it('sends an explicit personal chat choice only to project ask and preserves it after a declined native confirmation', async () => {
  await open()
  expect(ipc.mock.calls).toHaveLength(1)
  edit(screen.getByLabelText('Message'), 'Demo')
  click('Team and fallback')
  edit(await screen.findByLabelText('Team preset'), 'studio')
  expect(screen.getByText(/Check the model and effort for each worker/)).toBeTruthy()
  expect(screen.queryByText(/uses your Astra settings/)).toBeNull()
  click('Preview order')
  await screen.findByText('Held for review')
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: {
      op: 'preview',
      expected: 7,
      team: 'studio',
      project: 'work',
      role: 'assistant',
      private: true,
      slot: 1,
      capabilities: ['tools'],
    },
  })
  click('Ask provider')
  await waitFor(() =>
    expect((screen.getByLabelText('Message') as HTMLTextAreaElement).disabled).toBe(false),
  )
  expect(ipc).toHaveBeenLastCalledWith('portable_ask', {
    chat: 'demo',
    text: 'Demo',
    provider: studio,
  })
  expect((screen.getByLabelText('Team preset') as HTMLSelectElement).value).toBe('studio')
  click('Save note')
  await screen.findByText('Ask Codex')
  expect(ipc).toHaveBeenCalledWith('portable_note', { chat: 'demo', text: 'Demo' })
})
it('keeps a batch choice separate from file overrides and omits routing entirely after returning to manual edits', async () => {
  await open()
  click('Changes')
  for (let n = 1; n <= 2; n++) {
    if (n === 2) click('Add assignment')
    edit(screen.getByLabelText('Project file ' + n), n + '.txt')
    click('Load file')
    await waitFor(() => expect(screen.getAllByLabelText('Method').length).toBe(n))
    edit(screen.getAllByLabelText('Method')[n - 1], 'worker')
    edit(screen.getAllByLabelText('Worker instruction')[n - 1], 'Do ' + n)
  }
  click('Batch routing')
  edit(await screen.findByLabelText('Team preset'), 'studio')
  const second = within(screen.getByRole('group', { name: 'Assignment 2' }))
  fireEvent.click(second.getByRole('button', { name: /Worker 2 routing/ }))
  const team = (await second.findByLabelText('Team preset')) as HTMLSelectElement
  expect(team.value).toBe('studio')
  edit(team, 'review')
  fireEvent.click(second.getByRole('button', { name: 'Preview order' }))
  await second.findByText('Held for review')
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: {
      op: 'preview',
      expected: 7,
      team: 'review',
      project: 'work',
      role: 'implementer',
      private: true,
      slot: 2,
      capabilities: ['text'],
    },
  })
  click('Approve 2 worker requests…')
  await waitFor(() =>
    expect((team.closest('fieldset') as HTMLFieldSetElement).disabled).toBe(false),
  )
  expect(ipc).toHaveBeenLastCalledWith('portable_stage', {
    chat: 'demo',
    provider: studio,
    tasks: [
      { path: '1.txt', baseline: '1.txt', instruction: 'Do 1', content: null, contains: '' },
      {
        path: '2.txt',
        baseline: '2.txt',
        instruction: 'Do 2',
        content: null,
        contains: '',
        provider: reviewer,
      },
    ],
  })
  expect(team.value).toBe('review')
  for (const field of screen.getAllByLabelText('Method')) edit(field, 'local')
  for (const field of screen.getAllByLabelText('Replacement')) edit(field, 'new')
  click('Verify local changes')
  await waitFor(() =>
    expect(ipc).toHaveBeenLastCalledWith('portable_stage', {
      chat: 'demo',
      tasks: ['1.txt', '2.txt'].map((path) => ({
        path,
        baseline: path,
        instruction: '',
        content: 'new',
        contains: '',
      })),
    }),
  )
})
