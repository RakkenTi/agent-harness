// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
afterEach(() => {
  cleanup()
  invoke.mockReset()
})

const local = {
  project: 'local',
  chat: 'notes',
  projects: [
    { id: 'local', folder: '' },
    { id: 'files', folder: '/example/folder' },
  ],
  chats: [
    { id: 'notes', project: 'local', title: 'Notebook' },
    { id: 'review', project: 'files', title: 'Project chat' },
  ],
  messages: [],
  older: false,
}
const review = { ...local, project: 'files', chat: 'review' }

it('saves local notes without calling a model and keeps drafts separate across folders', async () => {
  invoke.mockImplementation(async (cmd, args) => {
    if (cmd === 'portable_snapshot') return args.chat === 'review' ? review : local
    if (cmd === 'portable_folder') return 'review'
    if (cmd !== 'portable_note') throw new Error(cmd)
  })
  render(<Portable />)
  const input = (await screen.findByLabelText('Message')) as HTMLTextAreaElement
  expect(screen.queryByText('Ask Codex')).toBeNull()
  fireEvent.change(input, { target: { value: 'first draft' } })
  fireEvent.click(screen.getByText('Open folder'))
  await screen.findByText('Ask Codex')
  expect(input.value).toBe('')
  fireEvent.change(input, { target: { value: 'project note' } })
  fireEvent.keyDown(input, { key: 'Enter', metaKey: true })
  await waitFor(() => expect(input.value).toBe(''))
  expect(invoke).toHaveBeenCalledWith('portable_note', { chat: 'review', text: 'project note' })
  fireEvent.click(screen.getByRole('button', { name: 'Notebook' }))
  await waitFor(() => expect(input.value).toBe('first draft'))
  expect(invoke.mock.calls.some(([key]) => key === 'portable_ask')).toBe(false)
})

it('preserves declined prompts, prevents duplicate sends and stops only the current request', async () => {
  let finish: ((ok: boolean) => void) | undefined
  invoke.mockImplementation(async (cmd) => {
    if (cmd === 'portable_snapshot') return review
    if (cmd === 'portable_ask')
      return new Promise<boolean>((resolve) => {
        finish = resolve
      })
    if (cmd === 'portable_stop') {
      finish?.(false)
      return true
    }
    throw new Error(cmd)
  })
  render(<Portable />)
  const input = (await screen.findByLabelText('Message')) as HTMLTextAreaElement
  fireEvent.change(input, { target: { value: 'inspect layout' } })
  const ask = screen.getByText('Ask Codex')
  fireEvent.click(ask)
  fireEvent.click(ask)
  fireEvent.click(await screen.findByText('Stop'))
  await waitFor(() => expect(input.disabled).toBe(false))
  expect(invoke.mock.calls.filter(([cmd]) => cmd === 'portable_ask')).toEqual([
    ['portable_ask', { chat: 'review', text: 'inspect layout' }],
  ])
  expect(invoke).toHaveBeenCalledWith('portable_stop', { chat: 'review' })
  expect(input.value).toBe('inspect layout')
})
