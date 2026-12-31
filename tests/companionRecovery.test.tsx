// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { CompanionRecovery } from '../src/CompanionRecovery'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
afterEach(() => { cleanup(); invoke.mockReset() })

test('only writes on request, offers retry and refreshes checks on success', async () => {
  const restored = vi.fn()
  invoke.mockResolvedValueOnce(true).mockRejectedValueOnce('Check space').mockResolvedValueOnce(true)
  render(<CompanionRecovery restored={restored} />)
  const button = await screen.findByRole('button')
  expect(invoke.mock.calls).toEqual([['restore_companions', { inspect: true }]])
  fireEvent.click(button)
  expect((await screen.findByRole('alert')).textContent).toBe('Check space')
  expect(restored).not.toHaveBeenCalled()
  fireEvent.click(button)
  await waitFor(() => expect(restored).toHaveBeenCalledTimes(1))
  expect(invoke).toHaveBeenLastCalledWith('restore_companions', { inspect: false })
})
test('no recovery action without a verified missing folder', async () => {
  invoke.mockResolvedValueOnce(false)
  render(<CompanionRecovery restored={vi.fn()} />)
  await waitFor(() => expect(invoke).toHaveBeenCalledTimes(1))
  expect(screen.queryByRole('button')).toBeNull()
})
