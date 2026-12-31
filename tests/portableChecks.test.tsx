// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeAll, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'
import PortableChecks from '../src/PortableChecks'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function () {
    this.open = true
  }
  HTMLDialogElement.prototype.close ??= function () {
    this.open = false
  }
})
afterEach(() => {
  cleanup()
  invoke.mockReset()
})
const scope = { project: 'sample', chat: 'chat' }
const session = {
  id: 'session',
  kind: 'json',
  status: 'issues',
  started: 100,
  ended: 125,
  paths: ['one.json', 'two.json'],
  results: [
    { path: 'one.json', bytes: 4, lines: 1, digest: 'abc', issue: null },
    {
      path: 'two.json',
      bytes: 3,
      lines: 1,
      digest: 'def',
      issue: 'Invalid JSON at line 1, column 2.',
    },
  ],
}
const props = {
  ...scope,
  name: 'Project',
  close: vi.fn(),
  checking: false,
  perform: async (_: string, work: () => Promise<void>) => work(),
}
const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement
const click = (name: string) => fireEvent.click(button(name))
const change = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })

it('opens read-only session history, sends only an explicit predefined check and preserves chat drafts', async () => {
  const view = {
    ...scope,
    projects: [{ id: scope.project, folder: '/sample' }],
    chats: [{ ...scope, id: scope.chat, title: 'Start' }],
    messages: [],
    older: false,
  }
  let done = false
  invoke.mockImplementation(async (cmd: string) => {
    if (cmd === 'portable_snapshot') return view
    if (cmd === 'portable_check_history') return { python: true, sessions: done ? [session] : [] }
    if (cmd === 'portable_check_start') {
      done = true
      return true
    }
    throw Error(cmd)
  })
  render(<Portable />)
  const entry = await screen.findByPlaceholderText(/Write a local note/)
  fireEvent.change(entry, { target: { value: 'Original draft' } })
  click('Project checks')
  await screen.findByText('No checks recorded in this chat.')
  expect(invoke.mock.calls.map(([c]) => c)).toEqual(['portable_snapshot', 'portable_check_history'])
  change('Check', 'json')
  change('Project files', 'one.json\ntwo.json')
  click('Review and run…')
  await screen.findByText('Invalid JSON at line 1, column 2.')
  expect(invoke).toHaveBeenCalledWith('portable_check_start', {
    request: { ...scope, kind: 'json', paths: session.paths },
  })
  expect(screen.getByText('SHA-256 · def')).toBeTruthy()
  expect(invoke.mock.calls.map(([c]) => c)).toEqual([
    'portable_snapshot',
    'portable_check_history',
    'portable_check_start',
    'portable_check_history',
  ])
  click('Close')
  expect(screen.getByDisplayValue('Original draft')).toBeTruthy()
})

it('limits path input, honors system availability and preserves selections after declined approval', async () => {
  invoke.mockResolvedValueOnce({ sessions: [], python: false }).mockResolvedValueOnce(false)
  render(<PortableChecks {...props} />)
  await screen.findByText('No checks recorded in this chat.')
  expect(screen.queryByText('Python syntax')).toBeNull()
  for (const value of [
    '../outside',
    '.env',
    'a\na',
    Array.from({ length: 9 }, (_, i) => String(i)).join('\n'),
  ]) {
    change('Project files', value)
    expect(button('Review and run…').disabled).toBe(true)
  }
  change('Project files', 'guide.md')
  click('Review and run…')
  await screen.findByText('Cancelled. No check started.')
  expect(screen.getByDisplayValue('guide.md')).toBeTruthy()
  expect(invoke).toHaveBeenCalledTimes(2)
})

it('reattaches to a running session and stops only that session, keeping completed diagnostics', async () => {
  const running = {
    ...session,
    status: 'running',
    ended: null,
    results: session.results.slice(0, 1),
  }
  let stopped = false
  invoke.mockImplementation(async (cmd: string) => {
    if (cmd === 'portable_check_stop') {
      stopped = true
      return true
    }
    if (cmd === 'portable_check_history')
      return {
        python: true,
        sessions: [stopped ? { ...running, status: 'stopped', ended: 300 } : running],
      }
    throw Error(cmd)
  })
  render(<PortableChecks {...props} />)
  await screen.findByText('Checking files · 1/2')
  expect(button('Review and run…').disabled).toBe(true)
  click('Stop check')
  await screen.findByText('Stopped · 1/2')
  expect(screen.getByText('Not checked')).toBeTruthy()
  expect(screen.getByText('SHA-256 · abc')).toBeTruthy()
  expect(invoke).toHaveBeenCalledWith('portable_check_stop', { ...scope, session: 'session' })
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'portable_check_start')).toBe(false)
})

it('shows interrupted history without automatic retry and hides it if project scope fails', async () => {
  invoke
    .mockResolvedValueOnce({
      sessions: [{ ...session, status: 'interrupted', ended: null }],
      python: true,
    })
    .mockRejectedValueOnce('Project changed.')
    .mockRejectedValueOnce('Reopen the folder.')
  render(<PortableChecks {...props} />)
  await screen.findByText(/The app closed before/)
  expect(invoke).toHaveBeenCalledTimes(1)
  change('Project files', 'guide.md')
  click('Review and run…')
  await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('Reopen the folder.'))
  expect(screen.queryByText('SHA-256 · abc')).toBeNull()
})
