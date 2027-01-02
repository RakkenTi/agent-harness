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
  expect(summary.getAllByText('Connected')).toHaveLength(3)
  expect(summary.queryByText('Blocked')).toBeNull()
  expect(summary.getByText(/Usage only/)).toBeTruthy()
  expect(ipc.mock.calls.map((c) => c[0])).toEqual([
    'providers',
    'provider_check',
    'google_status',
    'direct_api',
    'direct_api',
    'providers',
  ])
  expect(ipc.mock.calls[4][1]).toEqual({
    request: { op: 'check', lane: 'deepseek-api', consent: true },
  })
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

it('connects a subscription, surfaces billing restrictions and confirms disconnect through native IPC', async () => {
  ipc
    .mockResolvedValueOnce({
      ...settings,
      lanes: settings.lanes.map((l) => ({ ...l, available: false, reason: 'Task access unknown' })),
    })
    .mockResolvedValueOnce({ status: 'done' })
    .mockResolvedValueOnce({
      signedIn: true,
      checkedAt: Date.now() - 90000,
      windows: [],
      status: 'Cannot rule out use of extra credits',
    })
    .mockResolvedValueOnce({
      ...settings,
      lanes: settings.lanes.map((l) => ({ ...l, available: false, reason: 'Task access unknown' })),
    })
    .mockResolvedValueOnce({ status: 'cancelled' })
    .mockResolvedValueOnce({ status: 'done' })
  render(<Providers project="login" />)
  const row = within(await screen.findByLabelText('OpenAI ChatGPT subscription'))
  fireEvent.click(row.getByText('Connect'))
  await row.findByText('Connected')
  expect(row.queryByText('Task access unknown')).toBeNull()
  expect(row.getByText(/Extra charges are possible/)).toBeTruthy()
  expect(ipc.mock.calls[1]).toEqual([
    'provider_auth',
    { provider: 'chatgpt-astra', action: 'connect' },
  ])
  fireEvent.click(row.getByText('Disconnect'))
  await row.findByText(/Account unchanged/)
  fireEvent.click(row.getByText('Disconnect'))
  await row.findByText('Not connected')
  expect(row.queryByText('Connected')).toBeNull()
})
it('offers installation help for a missing Google CLI without starting tasks', async () => {
  ipc
    .mockResolvedValueOnce(settings)
    .mockResolvedValueOnce({ status: 'missing' })
    .mockResolvedValueOnce({ status: 'opened' })
  render(<Providers project="install" />)
  const row = within(await screen.findByLabelText('Antigravity Google subscription'))
  fireEvent.click(row.getByText('Connect'))
  fireEvent.click(await row.findByText(/Install CLI/))
  await row.findByText(/Finish installing/)
  expect(ipc.mock.calls[2]).toEqual([
    'provider_auth',
    { provider: 'google-neon', action: 'install' },
  ])
  expect(row.getByText(/Install the CLI/)).toBeTruthy()
})
it('opens a scoped inline key form and requires consent for storage', async () => {
  const blank = { ...account, configured: false, model: '', allowBalance: false }
  ipc
    .mockResolvedValueOnce({
      ...settings,
      lanes: settings.lanes.map((l) =>
        l.id === account.lane ? { ...l, directSetup: { status: 'missing' } } : l,
      ),
    })
    .mockResolvedValueOnce({ accounts: [blank] })
    .mockResolvedValueOnce({ accounts: [account] })
    .mockResolvedValueOnce({ accounts: [account] })
  render(<Providers project="keys" />)
  const row = within(await screen.findByLabelText('DeepSeek API credits'))
  fireEvent.click(row.getByText('Connect'))
  const key = await row.findByLabelText('DeepSeek API key')
  fireEvent.input(key, { target: { value: 'test-only-123456789' } })
  fireEvent.click(row.getByLabelText(/Allow balance lookup/))
  expect((row.getByText('Save key') as HTMLButtonElement).disabled).toBe(true)
  fireEvent.click(row.getByLabelText(/Store this key/))
  fireEvent.click(row.getByText('Save key'))
  await row.findByText(/Check needed/)
  expect((key as HTMLInputElement).value).toBe('')
  fireEvent.click(row.getByText('Disconnect'))
  await row.findByText('Remove local key')
  expect(ipc.mock.calls.map((c) => c[0])).toEqual([
    'providers',
    'direct_api',
    'direct_api',
    'direct_api',
  ])
})

it('shows previous sign-in after restart without a request or task permission', async () => {
  localStorage.clear()
  const { publishReading } = await import('../src/ProviderOverview')
  publishReading('before-restart', 'chatgpt-astra', {
    at: Date.now(),
    verified: true,
    connection: 'Signed in',
    note: 'private',
    balance: 'USD 19',
  })
  ipc.mockResolvedValueOnce(settings)
  render(<Providers project="after-restart" />)
  const row = within(await screen.findByLabelText('OpenAI ChatGPT subscription'))
  expect(row.getByText(/Previously connected/)).toBeTruthy()
  expect(row.queryByText('Ready to use')).toBeNull()
  expect(JSON.stringify(localStorage)).not.toMatch(/private|USD 19|before-restart/)
  expect(ipc).toHaveBeenCalledTimes(1)
  localStorage.clear()
})
it('hides a prior missing CLI warning while retrying and offers a way out', async () => {
  ipc
    .mockResolvedValueOnce(settings)
    .mockResolvedValueOnce({ status: 'missing' })
    .mockReturnValueOnce(new Promise(() => {}))
  render(<Providers project="retry-connection" />)
  const row = within(await screen.findByLabelText('Antigravity Google subscription'))
  fireEvent.click(row.getByText('Connect'))
  await row.findByText('CLI missing')
  fireEvent.click(row.getByText('Connect'))
  expect(row.queryByText('CLI missing')).toBeNull()
  fireEvent.click(row.getByText('Stop waiting'))
  expect((row.getByText('Refresh') as HTMLButtonElement).disabled).toBe(false)
})

it('sends a sample only on its own button, without any user prompt, and shows a concise reply', async () => {
  ipc
    .mockResolvedValueOnce({
      ...settings,
      lanes: settings.lanes.map((l) => ({ ...l, supportsDirect: true })),
    })
    .mockResolvedValueOnce({ result: 'reply' })
  render(<Providers project="sample" />)
  const row = within(await screen.findByLabelText('DeepSeek API credits'))
  expect(ipc).toHaveBeenCalledTimes(1)
  fireEvent.click(row.getByText(/Test message/))
  await row.findByText('Test passed. The model replied.')
  expect(ipc.mock.calls[1]).toEqual([
    'direct_api',
    { request: { op: 'testMessage', lane: 'deepseek-api', consent: true } },
  ])
  expect(row.getByText('Connected')).toBeTruthy()
  expect(document.querySelector('.po-advanced')?.hasAttribute('open')).toBe(false)
})
