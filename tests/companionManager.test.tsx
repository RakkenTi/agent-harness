// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { StudioFeedback } from '../src/StudioFeedback'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => {
  cleanup()
  vi.unstubAllEnvs()
  vi.resetAllMocks()
})

const ready = { workspace: 'ready', tools: 'ready', disabled: false, runtime: true }
const manager = 'Manage bundled tools'
const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement
const management = () => vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'manage_companions')

function setup(replies: unknown[], missing = false) {
  vi.stubEnv('VITE_OFFLINE_WORKSPACE', '1')
  vi.stubEnv('VITE_DESKTOP_TOOLS', '1')
  const add = vi.fn()
  vi.mocked(invoke).mockImplementation(async (cmd) => {
    if (cmd === 'restore_companions') return missing
    if (cmd !== 'manage_companions') return
    const next = replies.shift()
    if (next instanceof Error) throw next
    return next
  })
  render(<StudioFeedback desktop recipient="private draft" onAdd={add} />)
  return add
}

it('manages only on disclosure, stops launches, preserves edits and separates reinstatement from enable', async () => {
  const off = { ...ready, disabled: true }
  const add = setup([ready, off, { ...off, workspace: 'removed', tools: 'removed' }, off, ready])
  await screen.findByText('Open desktop tools')
  expect(management()).toEqual([])
  fireEvent.click(screen.getByText('Voice and sound effects'))
  const cue = screen.getByLabelText('Audio cue') as HTMLTextAreaElement
  fireEvent.change(cue, { target: { value: 'Local test' } })
  fireEvent.click(screen.getByText(manager))
  await screen.findByText(/Python runtime verified/)
  fireEvent.click(button('Disable both'))
  await screen.findByText('Enable both')
  fireEvent.click(screen.getByText('Browser shortcuts'))
  fireEvent.click(screen.getByText('Desktop shortcuts'))
  for (const name of [
    'Open creative workspace',
    'Open desktop tools',
    'Game Wiki',
    'Godot add-on setup',
    'Prepare and review cue',
  ]) {
    expect(button(name).disabled).toBe(true)
    fireEvent.click(button(name))
  }
  fireEvent.change(cue, { target: { value: 'Revised locally' } })
  fireEvent.click(button('Remove both…'))
  await screen.findByText('Reinstate removed tools')
  expect(screen.queryByText('Restore bundled tools')).toBeNull()
  expect(screen.queryByText('Enable both')).toBeNull()
  fireEvent.click(button('Reinstate removed tools'))
  await screen.findByText('Enable both')
  expect(button('Open desktop tools').disabled).toBe(true)
  fireEvent.click(button('Enable both'))
  await waitFor(() => expect(button('Open desktop tools').disabled).toBe(false))
  expect(button('Prepare and review cue').disabled).toBe(false)
  expect((screen.getByLabelText('Audio cue') as HTMLTextAreaElement).value).toBe('Revised locally')
  expect(management()).toEqual(
    ['inspect', 'disable', 'remove', 'reinstate', 'enable'].map((action) => [
      'manage_companions',
      { action },
    ]),
  )
  expect(
    vi
      .mocked(invoke)
      .mock.calls.every(
        ([cmd, args]) => cmd === 'manage_companions' || (args as { inspect?: boolean })?.inspect === true,
      ),
  ).toBe(true)
  expect(add).not.toHaveBeenCalled()
})

it('keeps legacy restore away from an intentional removal and repairs a missing folder only on request', async () => {
  const off = { ...ready, disabled: true }
  const add = setup(
    [{ ...off, workspace: 'missing', tools: 'removed' }, { ...off, workspace: 'missing' }, off],
    true,
  )
  await screen.findByText('Restore bundled tools')
  fireEvent.click(screen.getByText(manager))
  await screen.findByText('Reinstate removed tools')
  expect(screen.queryByText('Restore bundled tools')).toBeNull()
  fireEvent.click(button('Reinstate removed tools'))
  await screen.findByText('Restore bundled tools')
  expect(screen.queryByText('Remove both…')).toBeNull()
  expect(invoke).not.toHaveBeenCalledWith('restore_companions', { inspect: false })
  fireEvent.click(button('Restore bundled tools'))
  await screen.findByText('Remove both…')
  expect(invoke).toHaveBeenCalledWith('restore_companions', { inspect: false })
  expect(button('Open desktop tools').disabled).toBe(true)
  expect(add).not.toHaveBeenCalled()
})

it('retries failed inspections without guessing and never offers overwrites or conflicting changes', async () => {
  setup([
    Error('Inspection unavailable'),
    { ...ready, runtime: false },
    { ...ready, disabled: true, tools: 'changed' },
    { ...ready, disabled: true, tools: 'conflict', workspace: 'removed' },
  ])
  fireEvent.click(screen.getByText(manager))
  await screen.findByText(/Inspection unavailable/)
  expect(screen.queryByText('Disable both')).toBeNull()
  fireEvent.click(button('Retry inspection'))
  await screen.findByText(/Python runtime unavailable/)
  expect(screen.getByText(/Restoring tool folders won’t replace Python/)).toBeTruthy()
  expect(button('Open creative workspace').disabled).toBe(false)
  expect(button('Open desktop tools').disabled).toBe(true)
  for (const state of ['changed', 'conflict']) {
    fireEvent.click(button('Check again'))
    await screen.findByText(new RegExp('Desktop tools ' + state))
    expect(screen.getByText(/Back up any changed folders/)).toBeTruthy()
    for (const name of ['Reinstate removed tools', 'Enable both', 'Restore bundled tools', 'Remove both…'])
      expect(screen.queryByText(name)).toBeNull()
  }
  expect(management()).toEqual(Array(4).fill(['manage_companions', { action: 'inspect' }]))
})

it('never exposes management in a browser-only build', async () => {
  vi.stubEnv('VITE_OFFLINE_WORKSPACE', '1')
  vi.stubEnv('VITE_DESKTOP_TOOLS', '')
  vi.mocked(invoke).mockResolvedValue(false)
  render(<StudioFeedback desktop recipient="draft" onAdd={vi.fn()} />)
  await screen.findByText('Open creative workspace')
  expect(screen.queryByText(manager)).toBeNull()
  expect(management()).toEqual([])
})

it('supports keyboard actions and retries only the inspection after a cancelled removal', async () => {
  const user = userEvent.setup()
  setup([ready, Error('Removal cancelled'), ready])
  await screen.findByText('Open desktop tools')
  // jsdom lacks the native summary keyboard activation behavior.
  const summary = screen.getByText(manager)
  summary.focus()
  expect(document.activeElement).toBe(summary)
  await user.click(summary)
  const remove = await screen.findByText('Remove both…')
  remove.focus()
  await user.keyboard('{Enter}')
  await screen.findByText(/Removal cancelled/)
  expect(screen.getByText(/Last known state · Enabled/)).toBeTruthy()
  expect(button('Open creative workspace').disabled).toBe(false)
  expect(button('Open desktop tools').disabled).toBe(false)
  expect(screen.queryByText('Reinstate removed tools')).toBeNull()
  button('Retry inspection').focus()
  await user.keyboard('{Enter}')
  await screen.findByText('Remove both…')
  expect(management()).toEqual(
    ['inspect', 'remove', 'inspect'].map((action) => ['manage_companions', { action }]),
  )
})

it('restoring a missing folder with management closed never clears a disabled preference', async () => {
  setup([{ ...ready, disabled: true, tools: 'missing' }])
  fireEvent.click(screen.getByText(manager))
  await screen.findByText('Restore bundled tools')
  fireEvent.click(screen.getByText(manager))
  fireEvent.click(button('Restore bundled tools'))
  await waitFor(() => expect(screen.queryByText('Restore bundled tools')).toBeNull())
  expect(button('Open creative workspace').disabled).toBe(true)
  expect(button('Open desktop tools').disabled).toBe(true)
  expect(management()).toEqual([['manage_companions', { action: 'inspect' }]])
})
