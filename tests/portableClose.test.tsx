// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'
// Preload the lazy panel so this test measures dismissal and recovery only.
import '../src/PortableBoard'

const { invoke, listen } = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({ listen }))
beforeAll(() => {
  HTMLDialogElement.prototype.showModal ??= function () { this.open = true }
  HTMLDialogElement.prototype.close ??= function () { this.open = false }
})
const notebook = {
  project: 'local',
  chat: 'notes',
  projects: [{ id: 'local', folder: '' }, { id: 'files', folder: '/one' }],
  chats: [
    { id: 'notes', project: 'local', title: 'Notebook' },
    { id: 'review', project: 'files', title: 'Review chat' },
  ],
  messages: [],
  older: false,
}
let request: (event: { payload: string }) => void
beforeEach(() => {
  listen.mockImplementation(async (name, fn) => {
    if (name === 'portable-close-requested') request = fn
    return () => {}
  })
  invoke.mockImplementation(async (cmd, args) => {
    if (cmd === 'portable_snapshot')
      return args.chat === 'review' ? { ...notebook, project: 'files', chat: 'review' } : notebook
    if (cmd === 'portable_board') return []
    if (cmd === 'portable_close') return
    throw new Error(cmd)
  })
})
afterEach(() => {
  cleanup()
  invoke.mockReset()
  listen.mockReset()
})

const close = async (payload: string) => act(async () => { request({ payload }) })
const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }))
const change = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
const dismiss = () => fireEvent(screen.getByRole('dialog'), new Event('cancel', { cancelable: true }))
const answers = () => invoke.mock.calls.filter(([cmd]) => cmd === 'portable_close').map(([, arg]) => arg)

it('keeps a dismissed board draft in its own chat and checks it even from another project', async () => {
  render(<Portable native />)
  await screen.findByLabelText('Message')
  click('Board')
  fireEvent.click(await screen.findByRole('button', { name: 'Add task' }))
  change('Task title', 'Keep inside notes')
  dismiss()
  click('Review chat')
  await screen.findByText('Ask Codex')
  click('Board')
  fireEvent.click(await screen.findByRole('button', { name: 'Add task' }))
  expect((screen.getByLabelText('Task title') as HTMLInputElement).value).toBe('')
  dismiss()
  await close('first')
  click('Keep editing')
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  click('Notebook')
  await waitFor(() => expect(screen.queryByText('Ask Codex')).toBeNull())
  click('Board')
  fireEvent.click(await screen.findByText('Unsaved board changes · 1'))
  click('Resume new task')
  expect((screen.getByLabelText('Task title') as HTMLInputElement).value).toBe('Keep inside notes')
  click('Discard new task')
  dismiss()
  await close('clean')
  expect(answers()).toEqual([
    { action: 'ready', ticket: null },
    { action: 'keep', ticket: 'first' },
    { action: 'quit', ticket: 'clean' },
  ])
  expect(JSON.stringify(invoke.mock.calls)).not.toContain('Keep inside notes')
})

it('requires confirmation for a hidden composer draft and keeps text out of the close handshake', async () => {
  render(<Portable native />)
  await screen.findByLabelText('Message')
  change('Message', 'Unsent work')
  click('Review chat')
  await screen.findByText('Ask Codex')
  await close('one')
  await close('one')
  dismiss()
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  click('Notebook')
  await screen.findByDisplayValue('Unsent work')
  await close('two')
  click('Discard drafts and quit')
  expect(document.body.inert).toBe(true)
  expect(answers()).toEqual([
    { action: 'ready', ticket: null },
    { action: 'keep', ticket: 'one' },
    { action: 'quit', ticket: 'two' },
  ])
  expect(JSON.stringify(invoke.mock.calls)).not.toContain('Unsent work')
})

it('waits to enable editing until the close listener is armed and lets startup retry', async () => {
  listen.mockRejectedValueOnce(new Error('unavailable'))
  render(<Portable native />)
  await screen.findByRole('button', { name: 'Try again' })
  expect(screen.queryByLabelText('Message')).toBeNull()
  expect(answers()).toEqual([])
  click('Try again')
  await screen.findByLabelText('Message')
  expect(answers()).toEqual([{ action: 'ready', ticket: null }])
})

it('lets the user return to editing if a close ticket has expired', async () => {
  render(<Portable native />)
  await screen.findByLabelText('Message')
  change('Message', 'Keep my notes')
  await close('expired')
  invoke.mockRejectedValueOnce(new Error('expired'))
  click('Discard drafts and quit')
  await screen.findByText(/Could not confirm the close request/)
  expect(document.body.inert).toBe(false)
  invoke.mockRejectedValueOnce(new Error('expired'))
  click('Keep editing')
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  expect(screen.getByDisplayValue('Keep my notes')).toBeTruthy()
  await close('new')
  expect(screen.getByRole('button', { name: 'Keep editing' })).toBeTruthy()
})

it('keeps hidden file assignments until the user chooses to discard them on navigation', async () => {
  render(<Portable native />)
  await screen.findByLabelText('Message')
  click('Review chat')
  await screen.findByText('Ask Codex')
  click('Changes')
  change('Project file 1', 'notes.txt')
  click('Conversation')
  click('Notebook')
  click('Stay here')
  click('Changes')
  expect((screen.getByLabelText('Project file 1') as HTMLInputElement).value).toBe('notes.txt')
  click('Conversation')
  await close('hidden')
  click('Keep editing')
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  click('Open folder')
  dismiss()
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'portable_folder')).toBe(false)
  click('Notebook')
  click('Discard assignments and continue')
  await waitFor(() => expect(screen.queryByText('Ask Codex')).toBeNull())
  await close('done')
  expect(answers()).toEqual([
    { action: 'ready', ticket: null },
    { action: 'keep', ticket: 'hidden' },
    { action: 'quit', ticket: 'done' },
  ])
})
