// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { act, cleanup, render, screen, fireEvent } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { Hub, type Snapshot } from '../src/Hub'
import { rankDevices } from '../src/HubPlacement'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
const account = {
  id: 'desktop',
  name: 'Fixture desktop',
  kind: 'desktop',
  placementProtocol: 1,
  paired: true,
  origin: 'https://hub.invalid',
  expires: 100000,
  capabilities: ['original'],
}
const self = {
  id: account.id,
  name: account.name,
  kind: 'desktop',
  role: 'worker',
  writeProtocol: 1,
  status: 'paused',
  online: true,
  capacity: 4,
  available: 0,
  reserved: 0,
  capabilities: ['code', 'edit', 'asset-batch-v1'],
}
const peer = {
  ...self,
  id: 'laptop',
  name: 'Fixture laptop',
  kind: 'laptop',
  capabilities: ['code'],
  capacity: 1,
  status: 'idle',
  available: 1,
}
const state: Snapshot = {
  writeProtocol: 1,
  transferProtocol: 1,
  bundleProtocol: 1,
  schema: 3,
  self,
  devices: [self, peer],
  work: [],
  events: [],
  requests: [],
  placement: { active: 2, slots: 3, available: 1, renderHold: false },
}
const request = (index: number) =>
  (ipc.mock.calls[index][1] as { request: Record<string, unknown> }).request
const job = {
  id: 'job',
  title: 'Private heading',
  detail: 'Sensitive details',
  project: 'studio',
  resources: [],
  status: 'pending',
  required: ['code'],
  target: '',
  owner: '',
  progress: 0,
  reported: 0,
  summary: '',
  tokens: 0,
  meter: 0,
  fence: 6,
}
const offer = {
  id: 'offer',
  kind: 'new',
  work: job.id,
  text: '',
  outcome: '',
  created: 1,
  status: 'pending',
}
const snapshot = { ...state, work: [job], requests: [offer] }
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole('button', { name }))
const toggle = (name: RegExp) => fireEvent.click(screen.getByRole('checkbox', { name }))
const change = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
async function open(data = state) {
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce(data)
  render(<Hub />)
  await screen.findByText(account.name)
  click('Sync now')
  await screen.findByText('Local scheduler at last check')
}
const tick = async (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })
afterEach(() => {
  vi.useRealTimers()
  cleanup()
  ipc.mockReset()
})
it('reads first, retains paused status and labels, and publishes only reviewed choices for this device', async () => {
  await open()
  expect(request(1)).toEqual({ op: 'inspect', device: 'desktop' })
  expect((screen.getByLabelText('Report device status') as HTMLSelectElement).value).toBe('paused')
  expect((screen.getByLabelText('Shared capability labels') as HTMLInputElement).value).toBe('code')
  click('Lower reservation limit to 1')
  change('Shared capability labels', 'code, edit')
  expect((screen.getByRole('button', { name: 'Sync now' }) as HTMLButtonElement).disabled).toBe(
    true,
  )
  change('Shared capability labels', 'code, render, render')
  expect(ipc).toHaveBeenCalledTimes(2)
  ipc.mockResolvedValueOnce(state)
  await act(async () => {
    click('Sync now')
  })
  expect(request(2)).toEqual({
    op: 'inspect',
    device: 'desktop',
    update: {
      status: 'paused',
      capacity: 1,
      writeProtocol: 1,
      capabilities: ['code', 'render', 'edit', 'asset-batch-v1'],
    },
  })
})
it('never shares unsaved controls when recording a decision, including the transfer refresh path', async () => {
  await open(snapshot)
  change('Shared capability labels', 'unpublished')
  change('Report device status', 'offline')
  ipc.mockResolvedValueOnce({}).mockResolvedValueOnce(state)
  await act(async () => {
    click('Decline')
  })
  expect(request(2)).toEqual({ op: 'respond', request: 'offer', decision: 'reject' })
  expect(request(3)).toEqual({ op: 'inspect', device: 'desktop' })
  expect((screen.getByLabelText('Shared capability labels') as HTMLInputElement).value).toBe(
    'unpublished',
  )
  expect((screen.getByLabelText('Report device status') as HTMLSelectElement).value).toBe('offline')
})
it('ranks eligible computers using real availability, render hold, load and edit eligibility without auto-selection', async () => {
  const full = { ...peer, id: 'full', available: 0 }
  const renderer = { ...peer, id: 'renderer', capabilities: ['code', 'edit', 'render'] }
  const local = { ...renderer, id: account.id }
  const busy = { ...peer, id: 'busy', reserved: 2, capacity: 4, available: 2 }
  const all = {
    ...state,
    devices: [busy, local, full, renderer, peer, { ...peer, id: 'absent', online: false }],
    placement: { ...state.placement, renderHold: true },
  }
  expect(rankDevices(all, ['render'], false).map((d) => d.id)).toEqual(['renderer'])
  expect(rankDevices(all, ['code', 'edit'], true).map((d) => d.id)).toEqual(['renderer'])
  expect(rankDevices(all, ['code'], false).map((d) => d.id)).toEqual([
    'laptop',
    'desktop',
    'renderer',
    'busy',
  ])
  await open()
  fireEvent.click(screen.getByText('Propose new work'))
  change('Required capabilities', 'code')
  const target = screen.getByLabelText('Offer to') as HTMLSelectElement
  expect(target.value).toBe('')
  click(/Choose Fixture laptop/)
  expect(target.value).toBe(peer.id)
  expect(ipc).toHaveBeenCalledTimes(2)
})
it('only retries opted-in read failures with backoff, stops at authentication errors and never adopts earlier work', async () => {
  await open()
  vi.useFakeTimers()
  toggle(/Live refresh/)
  toggle(/Retry interrupted live/)
  ipc
    .mockRejectedValueOnce('Hub connection failed.')
    .mockRejectedValueOnce('Hub deadline exceeded.')
    .mockResolvedValueOnce({ ...state, work: [{ ...job, owner: account.id, status: 'working' }] })
    .mockRejectedValueOnce('Hub session ended.')
  await tick(15000)
  expect(screen.getByText(/Checking again in 30 seconds/)).toBeTruthy()
  await tick(29999)
  expect(ipc).toHaveBeenCalledTimes(3)
  await tick(1)
  expect(screen.getByText(/Checking again in 60 seconds/)).toBeTruthy()
  await tick(60000)
  expect(screen.getByText(/No active local lease/)).toBeTruthy()
  expect(screen.getByText(/Reconnected/)).toBeTruthy()
  await tick(15000)
  expect(screen.getByText(/Live refresh stopped/)).toBeTruthy()
  await tick(240000)
  expect(ipc.mock.calls.slice(2).map((_, i) => request(i + 2))).toEqual(
    ['refresh', 'inspect', 'inspect', 'refresh'].map((op) => ({ op, device: account.id })),
  )
})
it('announces only new item counts with explicit consent and links to held work without duplicate alerts', async () => {
  await open(snapshot)
  vi.useFakeTimers()
  toggle(/Announce new decisions/)
  toggle(/Live refresh/)
  const hold = {
    ...state,
    work: [{ ...job, needsRecovery: 1, localRecovery: true, status: 'stopped' }],
  }
  ipc.mockResolvedValueOnce(snapshot).mockResolvedValueOnce(hold).mockResolvedValueOnce(hold)
  await tick(15000)
  expect(screen.queryByText(/Review new items/)).toBeNull()
  await tick(15000)
  const alert = screen.getByRole('button', { name: /Review new items · 1/ })
  expect(alert.parentElement?.textContent).not.toMatch(/Private|Sensitive|studio/)
  fireEvent.click(alert)
  expect(document.activeElement?.getAttribute('data-hub-attention')).toBe('recovery:job:6')
  expect(screen.getByText(/Only a Hub operator can release/)).toBeTruthy()
  await tick(15000)
  expect(screen.queryByText(/Review new items/)).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(5)
})

it('only enables excerpt requests explicitly and requires an exact local review before sharing once', async () => {
  const data = { ...state, previewProtocol: 1 }
  const scope = { project: 'synthetic', chat: 'thread' }
  const consent = {
    ...snapshot,
    previewProtocol: 1,
    self: { ...self, capabilities: [...self.capabilities, 'phone-preview-v1'] },
    requests: [
      { ...offer, kind: 'preview', recipientLabel: 'Review phone', outcome: 'conversation' },
    ],
  }
  const review = {
    text: 'Reviewed text <b>only</b>',
    proof: 'bound',
    mode: 'conversation',
    recipient: 'Review phone',
  }
  ipc
    .mockResolvedValueOnce(account)
    .mockResolvedValueOnce(data)
    .mockResolvedValueOnce(consent)
    .mockResolvedValueOnce(review)
    .mockResolvedValueOnce(review)
    .mockResolvedValueOnce({ shared: true })
    .mockResolvedValueOnce({ ...consent, requests: [] })
  render(<Hub scope={scope} />)
  await screen.findByText(account.name)
  click('Sync now')
  await screen.findByText('Local scheduler at last check')
  const enabled = screen.getByRole('checkbox', { name: /Allow phone preview/ }) as HTMLInputElement
  expect(enabled.checked).toBe(false)
  fireEvent.click(enabled)
  click('Sync now')
  await screen.findByText('Review locally')
  expect(request(2).update).toMatchObject({ capabilities: consent.self.capabilities })
  expect(screen.queryByText('Accept preview')).toBeNull()
  expect(screen.queryByLabelText('Reply to operator (optional)')).toBeNull()
  click('Review locally')
  const content = await screen.findByLabelText('Exact text for phone')
  expect(content.textContent).toBe(review.text)
  expect(content.querySelector('b')).toBeNull()
  const action = { ...scope, request: 'offer', device: account.id }
  expect(request(3)).toEqual({ op: 'excerpt', action })
  click('Discard preview')
  expect(ipc).toHaveBeenCalledTimes(4)
  expect(screen.queryByLabelText('Exact text for phone')).toBeNull()
  click('Review locally')
  await screen.findByText('Share this text once')
  click('Share this text once')
  await screen.findByText('Shared the reviewed phone preview.')
  expect(request(5)).toEqual({ op: 'excerpt', action: { ...action, proof: 'bound' } })
  expect(request(6)).toEqual({ op: 'inspect', device: 'desktop' })
  expect(JSON.stringify(ipc.mock.calls)).not.toContain(review.text)
})
it('stops bounded recovery after three failed checks without posting device changes', async () => {
  await open()
  vi.useFakeTimers()
  toggle(/Live refresh/)
  toggle(/Retry interrupted live/)
  ipc.mockRejectedValue('Hub connection failed.')
  for (const ms of [15000, 30000, 60000, 120000, 240000]) await tick(ms)
  expect(screen.getByText(/Live refresh stopped/)).toBeTruthy()
  expect(ipc.mock.calls.slice(2).map((_, i) => request(i + 2))).toEqual(
    ['refresh', 'inspect', 'inspect', 'inspect'].map((op) => ({ op, device: account.id })),
  )
})
