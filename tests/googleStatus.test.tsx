// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { GoogleStatus } from '../src/GoogleStatus'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
it('checks only at explicit request and discards account data on close', async () => {
  ipc.mockResolvedValue({
    status: 'signedIn',
    efforts: ['xhigh', 'high', 'medium', 'low', 'private', 'low'],
    report: true,
    account: 'private',
  })
  render(<GoogleStatus />)
  const reveal = screen.getByText('Google subscription')
  fireEvent.click(reveal)
  expect(ipc).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Check Google account'))
  await screen.findByText(/Neon appears.*low, medium, high, xhigh effort/)
  expect(ipc).toHaveBeenCalledWith('google_status')
  expect(document.body.textContent).not.toContain('private')
  expect(screen.getByText(/Dispatch stays blocked/)).toBeTruthy()
  expect(screen.getByText(/Remaining quota and reset time are unconfirmed/)).toBeTruthy()
  fireEvent.click(reveal)
  expect(screen.queryByText(/Neon appears/)).toBeNull()
})
it('keeps failures local and does not infer eligibility', async () => {
  ipc.mockRejectedValue(new Error('private'))
  render(<GoogleStatus />)
  fireEvent.click(screen.getByText('Google subscription'))
  fireEvent.click(screen.getByText('Check Google account'))
  await screen.findByText(/Could not confirm/)
  expect(document.body.textContent).not.toContain('private')
  expect(ipc).toHaveBeenCalledTimes(1)
})

it.each([
  [{ status: 'signedOut' }, 'Run agy login'],
  [{ status: 'missing' }, 'default install folder'],
  [{ status: 'cancelled' }, 'Check cancelled'],
  [{ status: 'busy' }, 'Another check is running'],
  [{ status: 'signedIn', efforts: null }, 'Model list unavailable'],
  [{ status: 'signedIn', efforts: ['private'] }, 'No recognized Neon entries'],
])('keeps dispatch disabled with incomplete metadata %o', async (data, expected) => {
  ipc.mockResolvedValue({
    ...data,
    listed: true,
    eligible: true,
    payer: 'private',
  })
  render(<GoogleStatus />)
  fireEvent.click(screen.getByText('Google subscription'))
  fireEvent.click(screen.getByText('Check your plan and quota in Antigravity'))
  expect(ipc).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Check Google account'))
  await screen.findByText(new RegExp(expected))
  expect(screen.getByText(/Dispatch stays blocked/)).toBeTruthy()
  expect(document.body.textContent).not.toContain('private')
  expect(ipc).toHaveBeenCalledTimes(1)
})

it('ignores a late account response after closing the panel', async () => {
  let finish!: () => void
  const response = new Promise((resolve) => {
    finish = () => resolve({ status: 'signedIn', efforts: ['high'] })
  })
  ipc.mockReturnValue(response)
  render(<GoogleStatus />)
  const reveal = screen.getByText('Google subscription')
  fireEvent.click(reveal)
  fireEvent.click(screen.getByText('Check Google account'))
  fireEvent.click(reveal)
  fireEvent.click(reveal)
  finish()
  await screen.findByText('Check Google account')
  expect(screen.queryByText(/Neon appears/)).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(1)
})
