// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { Providers } from '../src/Providers'
import { ProviderShortcut, googleReading } from '../src/ProviderOverview'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
const settings = {
  revision: 1,
  policy: {
    enabled: false,
    order: [],
    overrides: [],
    allowPrivate: [],
    allowOverage: [],
    jobMicros: 0,
    dayMicros: 0,
    monthMicros: 0,
    preferPrimary: true,
  },
  lanes: [
    { id: 'chatgpt-astra', available: true, reason: 'Available' },
    { id: 'google-neon', available: false, reason: 'Blocked' },
    {
      id: 'deepseek-api',
      available: false,
      reason: 'No reservation',
      directSetup: { status: 'saved', model: 'deepseek-flash' },
    },
    { id: 'openai-astra', available: false, directSetup: { status: 'missing' } },
  ],
  preset: [],
  recent: [],
}
const account = {
  lane: 'deepseek-api',
  model: 'deepseek-flash',
  storage: 'Windows Credential Manager',
  configured: true,
  allowBalance: true,
}
it('checks only by request, keeps connection and routing separate and shares readings with the sidebar', async () => {
  const now = Date.now()
  ipc
    .mockResolvedValueOnce(settings)
    .mockResolvedValueOnce({
      signedIn: true,
      status: 'OK',
      checkedAt: now,
      windows: [{ minutes: 300, used: 28, reset: now + 3600000 }],
    })
    .mockResolvedValueOnce({
      status: 'signedIn',
      report: true,
      limits: [
        { label: 'Gemini · Weekly', fraction: 0.56, reset: new Date(now + 86400000).toISOString() },
      ],
    })
    .mockResolvedValueOnce({ accounts: [account] })
    .mockResolvedValueOnce({
      ...account,
      modelAvailable: true,
      balanceStatus: 'available',
      balances: [{ currency: 'USD', total: '18.42' }],
    })
    .mockResolvedValueOnce(settings)
  const open = vi.fn()
  render(
    <>
      <Providers project="demo" />
      <ProviderShortcut project="demo" open={open} />
    </>,
  )
  fireEvent.click(await screen.findByText('Refresh all'))
  expect(ipc).toHaveBeenCalledTimes(1)
  fireEvent.click(screen.getByText('Run checks'))
  const summary = within(screen.getByLabelText('Provider overview'))
  await summary.findByText('USD 18.42')
  expect(summary.getByText('72% left')).toBeTruthy()
  expect(summary.getByText('56% left')).toBeTruthy()
  expect(summary.getAllByText(/Resets in/)).toHaveLength(2)
  expect(summary.getByText('Ready to use')).toBeTruthy()
  expect(summary.getAllByText('Blocked')).toHaveLength(3)
  expect(ipc.mock.calls.map((c) => c[0])).toEqual([
    'providers',
    'provider_check',
    'google_status',
    'direct_api',
    'direct_api',
    'providers',
  ])
  expect(ipc.mock.calls[4][1]).toEqual({ request: { op: 'check', lane: 'deepseek-api', consent: true } })
  const button = screen.getByRole('button', { name: /Provider usage/ })
  expect(button.textContent).toContain('56%')
  fireEvent.click(button)
  expect(open).toHaveBeenCalledOnce()
})
it('stops before API checks on cancellation', async () => {
  ipc
    .mockResolvedValueOnce(settings)
    .mockRejectedValueOnce(Error('private'))
    .mockResolvedValueOnce({ status: 'cancelled' })
    .mockResolvedValueOnce(settings)
  render(<Providers project="cancel" />)
  fireEvent.click(await screen.findByText('Refresh all'))
  fireEvent.click(screen.getByText('Run checks'))
  await screen.findByText('Checks stopped after cancellation.')
  expect(ipc.mock.calls.map((c) => c[0])).not.toContain('direct_api')
  expect(document.body.textContent).not.toContain('private')
})
it('discards unfamiliar labels and bad quota values; missing resets remain unknown', () => {
  const r = googleReading({
    status: 'signedIn',
    limits: [
      { label: 'private', fraction: 0.7 },
      { label: 'Gemini · 5h', fraction: -1 },
      { label: 'Gemini · Weekly', fraction: 0 },
    ],
  })
  expect(r.limits).toEqual([{ label: 'Gemini · Weekly', left: 0, reset: undefined }])
})
