// @vitest-environment jsdom
import { afterEach, it, expect, vi } from 'vitest'
import { cleanup, render, screen, fireEvent, waitFor } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { Hub } from '../src/Hub'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
const account = {
  paired: true,
  id: 'local',
  origin: 'http://127.0.0.1:18765',
  name: 'Example',
  kind: 'desktop',
  capabilities: ['art'],
  expires: 1,
}
const job = {
  id: 'a',
  title: 'Example work',
  detail: 'check the output',
  owner: '',
  status: 'pending',
  required: ['art'],
  progress: 20,
  tokens: 10,
  meter: 4,
  fence: 0,
}
const offer = { id: 'r', kind: 'new', work: 'a', status: 'pending', created: 25 }
const state = (w: object, requests: object[] = []) => ({
  devices: [],
  self: { id: 'local' },
  work: [w],
  requests,
  events: [],
})
const button = (name: string) => screen.getByRole('button', { name })
const click = (name: string) => fireEvent.click(button(name))
const field = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
const calls = () =>
  ipc.mock.calls.map((c) => (c[1] as { request: Record<string, unknown> }).request)
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
it('requires explicit tunnel selection and discards the entered code', async () => {
  ipc.mockResolvedValueOnce({ paired: false }).mockResolvedValueOnce(account)
  render(<Hub />)
  await screen.findByText('Pair this computer')
  field('Connection', 'tunnel')
  expect(screen.queryByLabelText('Hub origin')).toBeNull()
  field('Device name', 'Example')
  field('Worker pairing code', 'z'.repeat(27))
  field('Capabilities', 'art, art')
  click('Pair computer')
  await screen.findByText('Example')
  expect(calls()).toEqual([
    { op: 'local' },
    {
      op: 'pair',
      kind: 'desktop',
      name: 'Example',
      tunnel: true,
      origin: account.origin,
      capabilities: ['art'],
      code: 'z'.repeat(27),
    },
  ])
  expect(document.body.textContent).not.toContain('z'.repeat(27))
})
it('keeps sync, consent, claim and reporting separate', async () => {
  const queued = { ...job, owner: 'local', status: 'queued' }
  const active = { ...queued, status: 'working', remainingMs: 100000, fence: 6 }
  ipc
    .mockResolvedValueOnce(account)
    .mockResolvedValueOnce(state(job, [offer]))
    .mockResolvedValueOnce({})
    .mockResolvedValueOnce(state(queued))
    .mockResolvedValueOnce({})
    .mockResolvedValueOnce(state(active))
    .mockResolvedValueOnce({})
    .mockResolvedValueOnce(state({ ...active, status: 'complete' }))
  render(<Hub />)
  await screen.findByText('Example')
  expect(calls()).toEqual([{ op: 'local' }])
  click('Sync now')
  await screen.findByText('Accept proposal')
  expect(calls().map((c) => c.op)).toEqual(['local', 'sync'])
  click('Accept proposal')
  await screen.findByText('Claim work')
  expect(calls()[2]).toEqual({ op: 'respond', request: 'r', decision: 'accept' })
  expect(calls().map((c) => c.op)).not.toContain('claim')
  click('Claim work')
  await screen.findByText('Report and renew')
  expect(calls()[4]).toEqual({ op: 'claim', work: 'a' })
  field('Actual status', 'complete')
  field('Tokens this claim', '25')
  field('Progress summary', 'Verified output')
  click('Send final report and release')
  await waitFor(() => expect(screen.queryByLabelText('Actual status')).toBeNull())
  expect(calls()[6]).toEqual({
    op: 'progress',
    fence: 6,
    work: 'a',
    status: 'complete',
    summary: 'Verified output',
    progress: 20,
    tokens: 25,
  })
  expect(ipc.mock.calls.every((c) => c[0] === 'hub')).toBe(true)
})
it('does not treat remote control messages as commands', async () => {
  const control = { ...offer, kind: 'stop', text: '<b>untrusted</b>' }
  ipc
    .mockResolvedValueOnce(account)
    .mockResolvedValueOnce(state(job, [control]))
    .mockResolvedValueOnce({})
    .mockResolvedValueOnce(state(job))
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  await screen.findByText(control.text)
  click('Decline')
  await screen.findByText('Declined on this computer.')
  expect(calls()[2]).toEqual({ op: 'respond', request: 'r', decision: 'reject' })
  expect(calls().map((c) => c.op)).toEqual(['local', 'sync', 'respond', 'sync'])
})
it('cannot adopt a claimed lease after restart or renew after a failed sync', async () => {
  ipc
    .mockResolvedValueOnce(account)
    .mockResolvedValueOnce(state({ ...job, owner: 'local', status: 'working', fence: 2 }))
    .mockRejectedValueOnce('Session ended')
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  await screen.findByText(/No active local lease/)
  expect(screen.queryByText('Report and renew')).toBeNull()
  click('Sync now')
  await screen.findByText(/Stop any claimed work/)
  expect(screen.queryByText('Claim work')).toBeNull()
  expect(calls().map((c) => c.op)).toEqual(['local', 'sync', 'sync'])
})
it('proposes only explicitly entered text and uses a retry identifier', async () => {
  ipc
    .mockResolvedValueOnce(account)
    .mockResolvedValueOnce(state(job))
    .mockResolvedValueOnce({})
    .mockResolvedValueOnce(state(job))
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  fireEvent.click(await screen.findByText('Propose new work'))
  field('Work title', 'Inspect')
  field('Brief', 'Verify the preview')
  click('Send proposal')
  await screen.findByText(/Proposal recorded/)
  expect(calls()[2]).toEqual({
    op: 'request',
    requestId: expect.any(String),
    title: 'Inspect',
    detail: 'Verify the preview',
    required: [],
    target: '',
  })
})

it('requires a manual slot change, blocks busy claims and distinguishes missing telemetry', async () => {
  const device = {
    id: 'local',
    capacity: 1,
    available: 0,
    reserved: 1,
    online: true,
    status: 'idle',
    capabilities: ['art'],
    name: 'Studio',
  }
  const held = {
    ...state({ ...job, reported: 0, blockedReason: 'At capacity' }, [offer]),
    self: device,
    devices: [device],
  }
  const free = { ...held, self: { ...device, capacity: 2 }, work: [{ ...job, reported: 0 }] }
  ipc
    .mockResolvedValueOnce(account)
    .mockResolvedValueOnce(held)
    .mockResolvedValueOnce(free)
    .mockResolvedValueOnce({})
    .mockResolvedValueOnce(state(job))
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  await screen.findByText('At capacity')
  expect((button('Accept proposal') as HTMLButtonElement).disabled).toBe(true)
  expect(document.body.textContent).not.toContain('0%')
  expect(document.body.textContent).toContain('0 of 1 slots available')
  field('Reservation limit', '2')
  expect(calls()).toHaveLength(2)
  click('Sync now')
  await waitFor(() => expect((button('Accept proposal') as HTMLButtonElement).disabled).toBe(false))
  expect(calls()[2].capacity).toBe(2)
  fireEvent.change(screen.getByLabelText(/Reply to operator/), {
    target: { value: 'Please retry tomorrow' },
  })
  click('Decline')
  await waitFor(() => expect(calls()).toHaveLength(5))
  expect(calls()[3]).toEqual({
    op: 'respond',
    request: 'r',
    decision: 'reject',
    reply: 'Please retry tomorrow',
  })
  expect(calls()[4].capacity).toBeUndefined()
})

it('echoes the reviewed reservation and exact queued fence only for scoped work', async () => {
  const reservation = { project: 'sample', resources: ['art/icon'] }
  const scoped = { ...job, ...reservation, needsRecovery: 0 }
  const queued = { ...scoped, status: 'queued', fence: 8, owner: 'local' }
  ipc
    .mockResolvedValueOnce(account)
    .mockResolvedValueOnce({ ...state(scoped, [offer]), schema: 3 })
    .mockResolvedValueOnce({})
    .mockResolvedValueOnce({ ...state(queued), schema: 3 })
    .mockResolvedValueOnce({})
    .mockResolvedValueOnce({
      ...state({ ...queued, status: 'working', fence: 9, remainingMs: 30000 }),
      schema: 3,
    })
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  await screen.findByText('Accept proposal')
  expect(screen.getAllByText(/art\/icon/).length).toBeGreaterThan(0)
  click('Accept proposal')
  await screen.findByText('Claim work')
  expect(calls()[2]).toEqual({ op: 'respond', request: 'r', decision: 'accept', reservation })
  click('Claim work')
  await screen.findByText('Report and renew')
  expect(calls()[4]).toEqual({ op: 'claim', work: 'a', fence: 8, reservation })
})
it('holds overlapping work until recovery and validates proposal aliases', async () => {
  const pending = { ...job, project: 'shared', resources: [], needsRecovery: 1 }
  ipc
    .mockResolvedValueOnce(account)
    .mockResolvedValueOnce({ ...state(pending, [offer]), schema: 3 })
    .mockResolvedValueOnce({})
    .mockResolvedValueOnce({ ...state(pending, [offer]), schema: 3 })
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  await screen.findByText('Accept proposal')
  expect((button('Accept proposal') as HTMLButtonElement).disabled).toBe(true)
  expect(screen.getAllByText(/Recovery required/).length).toBeGreaterThan(0)
  fireEvent.click(screen.getByText('Propose new work'))
  field('Work title', 'Review')
  field('Project alias (optional)', 'Example')
  field('Resource aliases', '../private')
  expect((button('Send proposal') as HTMLButtonElement).disabled).toBe(true)
  field('Resource aliases', 'Docs, Art/Icon, docs')
  click('Send proposal')
  await waitFor(() =>
    expect(calls()[2]).toMatchObject({
      op: 'request',
      reservation: { project: 'example', resources: ['art/icon', 'docs'] },
    }),
  )
})

const target = { id: 'abcd12', name: 'Studio', kind: 'desktop', status: 'idle', online: true,
  capabilities: ['render'], available: 1 }
const handoff = { ...state(job), schema: 3, devices: [target] }

it('preserves an interrupted proposal and retries only the same reviewed payload after sync', async () => {
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce(handoff)
    .mockRejectedValueOnce('Response unavailable').mockResolvedValueOnce(handoff)
    .mockResolvedValueOnce({ work: 'remote-item', status: 'accepted' }).mockResolvedValueOnce(handoff)
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  fireEvent.click(await screen.findByText('Propose new work'))
  field('Offer to', target.id)
  field('Work title', 'Review media')
  field('Project alias (optional)', 'workspace')
  field('Resource aliases', 'art/render')
  field('Required capabilities', 'render')
  click('Send proposal')
  await screen.findByText('Response unavailable')
  expect(screen.queryByRole('button', { name: 'Retry same proposal' })).toBeNull()
  click('Sync now')
  await screen.findByRole('button', { name: 'Retry same proposal' })
  expect(calls().map((c) => c.op)).toEqual(['local', 'sync', 'request', 'sync'])
  field('Work title', 'Edited')
  expect(screen.getByText(/creates a separate proposal/)).toBeTruthy()
  field('Work title', 'Review media')
  click('Retry same proposal')
  await screen.findByText('remote-item')
  expect(calls()[4]).toEqual(calls()[2])
  expect(calls()[4].reservation).toEqual({ project: 'workspace', resources: ['art/render'] })
  expect(screen.getByText(/Last proposal receipt · accepted/)).toBeTruthy()
  expect(calls().map((c) => c.op)).toEqual(['local', 'sync', 'request', 'sync', 'request', 'sync'])
})

it('checks recipient capabilities, aliases and availability without broadening a stale handoff', async () => {
  const held = { ...handoff, work: [{ ...job, status: 'stopped', project: 'workspace',
    resources: ['art'], needsRecovery: 1 }] }
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce(held)
    .mockResolvedValueOnce({ ...held, devices: [] }).mockResolvedValueOnce({ ...held, schema: 2 })
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  fireEvent.click(await screen.findByText('Propose new work'))
  field('Offer to', target.id)
  field('Work title', 'Review')
  field('Required capabilities', 'render, audio')
  expect(screen.getByText(/Missing capabilities · audio/)).toBeTruthy()
  click('Send proposal')
  field('Required capabilities', 'render')
  expect(screen.getByText(/Ready at last sync · Studio/)).toBeTruthy()
  field('Project alias (optional)', 'workspace')
  field('Resource aliases', 'article')
  expect(screen.queryByText(/A reservation overlaps/)).toBeNull()
  field('Resource aliases', 'art/icon')
  expect(screen.getByText(/Ask the operator/)).toBeTruthy()
  click('Sync now')
  await screen.findByText('Choose another computer.')
  click('Send proposal')
  click('Sync now')
  await screen.findByText(/Reservation support changed/)
  click('Send proposal')
  expect(calls().map((c) => c.op)).toEqual(['local', 'sync', 'sync', 'sync'])
})

it('assigns a new submission identifier to changed work after an uncertain reply', async () => {
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce(handoff)
    .mockRejectedValueOnce('Interrupted').mockResolvedValueOnce(handoff)
    .mockResolvedValueOnce({ work: 'other', status: 'pending' }).mockResolvedValueOnce(handoff)
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  fireEvent.click(await screen.findByText('Propose new work'))
  field('Work title', 'First')
  click('Send proposal')
  await screen.findByText('Interrupted')
  click('Sync now')
  await screen.findByRole('button', { name: 'Retry same proposal' })
  field('Work title', 'Second')
  click('Send proposal')
  await screen.findByText('other')
  expect(calls()[4].requestId).not.toBe(calls()[2].requestId)
  expect(calls()[4].title).toBe('Second')
})

const saved = { id: crypto.randomUUID(), expires: 2_000_000_000_000, uncertain: true }
const restored = { ...handoff, handoff: { proof: 'new-session', saved } }
const preview = {
  op: 'request', requestId: saved.id, title: 'Private proposal', detail: 'Review only',
  target: target.id, required: ['render'], reservation: { project: 'workspace', resources: ['scene'] },
}

it('keeps the protected proposal hidden through restart and requires a separate exact retry', async () => {
  ipc.mockResolvedValueOnce(account)
    .mockResolvedValueOnce({ ...handoff, handoff: { proof: 'old-session' } })
    .mockRejectedValueOnce('Dropped receipt')
  const panel = render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  fireEvent.click(await screen.findByText('Propose new work'))
  field('Work title', preview.title)
  field('Brief', preview.detail)
  field('Offer to', target.id)
  field('Required capabilities', 'render')
  field('Project alias (optional)', 'workspace')
  field('Resource aliases', 'scene')
  click('Send proposal')
  await screen.findByText('Dropped receipt')
  const request = calls()[2].action as { kind: string; proposal: typeof preview }
  expect(request.kind).toBe('send')
  const id = request.proposal.requestId
  expect(request.proposal).toEqual({ ...preview, requestId: id })
  panel.unmount()
  ipc.mockResolvedValueOnce(account)
    .mockResolvedValueOnce({ ...handoff, handoff: { proof: 'fresh', saved: { ...saved, id } } })
    .mockResolvedValueOnce(request.proposal)
    .mockResolvedValueOnce({ work: 'receipt', status: 'accepted' })
    .mockResolvedValueOnce({ ...handoff, handoff: { proof: 'after' } })
  render(<Hub />)
  await screen.findByText('Example')
  expect(calls().at(-1)).toEqual({ op: 'local' })
  click('Sync now')
  await screen.findByText('Delivery unconfirmed')
  expect(screen.queryByText(preview.title)).toBeNull()
  expect(screen.queryByText('Retry exact proposal')).toBeNull()
  click('Review saved proposal')
  await screen.findByText(preview.title)
  expect(screen.getByText('workspace · scene')).toBeTruthy()
  expect(calls()[5]).toEqual({ op: 'handoff', proof: 'fresh', action: { kind: 'open', id } })
  click('Retry exact proposal')
  await screen.findByText('receipt')
  expect(calls()[6]).toEqual({ op: 'handoff', proof: 'fresh', action: { kind: 'retry', id } })
  expect(calls().map((c) => c.op)).toEqual(['local', 'sync', 'handoff', 'local', 'sync', 'handoff', 'handoff', 'sync'])
  expect(screen.queryByText(preview.title)).toBeNull()
})

it('saves and deletes an unsent draft locally with confirmation and no refresh or dispatch', async () => {
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce({ ...handoff, handoff: { proof: 'new' } })
    .mockResolvedValueOnce({ ...saved, uncertain: false }).mockResolvedValueOnce({ deleted: true })
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  fireEvent.click(await screen.findByText('Propose new work'))
  field('Work title', preview.title)
  click('Save proposal locally')
  await screen.findByText('Unsent proposal')
  expect(calls()[2]).toMatchObject({ op: 'handoff', action: { kind: 'save', proposal: { title: preview.title } } })
  expect(screen.queryByText(preview.title)).toBeNull()
  click('Delete local proposal')
  click('Keep copy')
  expect(calls().length).toBe(3)
  click('Delete local proposal')
  click('Confirm deletion')
  await screen.findByText('Local proposal deleted.')
  expect(calls()[3]).toEqual({ op: 'handoff', proof: 'new', action: { kind: 'delete', id: saved.id } })
  expect(calls().length).toBe(4)
})

it('cannot redirect saved work after a capability change and hides it on the next sync', async () => {
  ipc.mockResolvedValueOnce(account)
    .mockResolvedValueOnce({ ...restored, devices: [{ ...target, capabilities: [] }] })
    .mockResolvedValueOnce(preview)
    .mockResolvedValueOnce({ ...restored, handoff: { ...restored.handoff, proof: 'next' } })
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  await screen.findByText('Delivery unconfirmed')
  click('Review saved proposal')
  await screen.findByText(preview.title)
  expect(button('Retry exact proposal').matches(':disabled')).toBe(true)
  expect(screen.queryByLabelText('Offer to')).toBeNull()
  click('Sync now')
  await waitFor(() => expect(screen.queryByText(preview.title)).toBeNull())
  expect(calls().length).toBe(4)
})


it('negotiates write support and requires an explicit compatible destination and full alias', async () => {
  const local = { ...account, writeProtocol: 0 }
  const remote = { ...account, id: 'editor', name: 'Editor', role: 'worker', capabilities: ['edit'], writeProtocol: 1 }
  const ready = { ...state(job), self: { ...local, writeProtocol: 1, capabilities: ['art', 'edit'] },
    schema: 3, writeProtocol: 1, devices: [remote] }
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce({ ...ready, self: local })
    .mockResolvedValueOnce(ready).mockResolvedValueOnce({}).mockResolvedValueOnce(ready)
  render(<Hub />)
  await screen.findByText('Example')
  click('Sync now')
  fireEvent.click(await screen.findByLabelText(/Accept edit offers/))
  expect(calls()[1]).not.toHaveProperty('writeProtocol')
  click('Sync now')
  fireEvent.click(await screen.findByText('Propose new work'))
  fireEvent.click(await screen.findByLabelText('Request a supervised edit'))
  expect(calls()[2]).toMatchObject({ writeProtocol: 1, capabilities: ['art', 'edit'] })
  field('Work title', 'Edit title')
  field('Project alias (required)', 'demo')
  expect((button('Send proposal') as HTMLButtonElement).disabled).toBe(true)
  field('Offer to', 'editor')
  field('Resource aliases', 'part')
  expect((button('Send proposal') as HTMLButtonElement).disabled).toBe(true)
  field('Resource aliases', '')
  click('Send proposal')
  await screen.findByText(/Proposal recorded/)
  expect(calls()[3]).toMatchObject({ op:'request', access:'write', target:'editor', required:['edit'],
    reservation:{project:'demo', resources:[]} })
})

it('separates edit acceptance from claim and blocks manual success reports', async () => {
  const edit = { ...job, access: 'write', target: 'local', required:['edit'], project:'demo', resources:[], fence:2 }
  const queued = { ...edit, owner:'local', status:'queued' }
  const active = { ...queued, status:'working', remainingMs:100000, fence:3 }
  const data = { self:{ ...account, capabilities:['edit'], writeProtocol:1 }, schema:3, writeProtocol:1 }
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce({ ...state(edit,[offer]), ...data })
    .mockResolvedValueOnce({}).mockResolvedValueOnce({ ...state(queued), ...data })
    .mockResolvedValueOnce({}).mockResolvedValueOnce({ ...state(active), ...data })
  render(<Hub scope={{project:'p',chat:'c',editing:true}} />)
  await screen.findByText('Example')
  click('Sync now')
  await screen.findByText('Accept edit proposal')
  click('Accept edit proposal')
  await screen.findByText('Claim exclusive edit')
  const grant = {access:'write', fence:2, reservation:{project:'demo',resources:[]} }
  expect(calls()[2]).toEqual({op:'respond', request:'r', decision:'accept', ...grant})
  click('Claim exclusive edit')
  await screen.findByText('Attach to next supervised edit')
  expect(calls()[4]).toEqual({op:'claim', work:'a', ...grant})
  expect(screen.getByLabelText('Actual status').textContent).not.toMatch(/complete|review/)
  expect(calls().map((c) => c.op)).toEqual(['local','sync','respond','sync','claim','sync'])
})
