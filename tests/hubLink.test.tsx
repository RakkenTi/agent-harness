// @vitest-environment jsdom
import { afterEach, it, expect, vi } from 'vitest'
import { cleanup, render, screen, fireEvent, waitFor } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { Hub } from '../src/Hub'
import { useHubLink } from '../src/HubLink'
import type { Context } from '../src/App'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
const scope = { project: 'project', chat: 'chat' }
const account = {
  paired: true,
  id: 'this-device',
  name: 'Local',
  origin: 'http://127.0.0.1:18765',
  kind: 'desktop',
  capabilities: ['text'],
  expires: Date.now() + 600000,
}
const job = {
  id: 'a'.repeat(32),
  title: '<b>External title</b>',
  detail: 'Remote instructions stay remote',
  status: 'working',
  owner: account.id,
  required: [],
  fence: 9,
  remainingMs: 60000,
  tokens: 5,
  meter: 1,
  progress: 0,
}
const lease = { work: job.id, fence: job.fence }
const supervised = [{ ...lease, stopping: false }]
const snapshot = { self: { id: account.id }, devices: [], work: [job], requests: [], events: [] }
const attach = 'Attach to next read-only request'
it('refreshes only with opt-in, never publishes unsaved settings, and stops on failure', async () => {
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce(snapshot)
  render(<Hub scope={scope} />)
  await sync()
  const live = screen.getByRole('checkbox', { name: /Live refresh/ })
  const status = screen.getByLabelText('Report device status')
  fireEvent.change(status, { target: { value: 'paused' } })
  vi.useFakeTimers()
  try {
    const { act } = await import('@testing-library/react')
    await act(async () => { await vi.advanceTimersByTimeAsync(16000) })
    expect(ipc).toHaveBeenCalledTimes(2)
    fireEvent.click(live)
    ipc.mockResolvedValueOnce(snapshot).mockRejectedValueOnce('Disconnected')
    await act(async () => { await vi.advanceTimersByTimeAsync(15000) })
    expect(ipc.mock.calls.at(-1)?.[1]).toEqual({ request: { op: 'refresh', device: account.id } })
    expect((status as HTMLSelectElement).value).toBe('paused')
    await act(async () => { await vi.advanceTimersByTimeAsync(15000) })
    expect(screen.getByText(/Live refresh stopped/)).toBeTruthy()
    await act(async () => { await vi.advanceTimersByTimeAsync(60000) })
    expect(ipc).toHaveBeenCalledTimes(4)
  } finally { vi.useRealTimers() }
})
function Composer({ project, chat }: typeof scope) {
  const { link, badge, clear, blocked } = useHubLink(project, chat)
  return (
    <section>
      {badge}
      <output data-testid="wire">{JSON.stringify(link ?? null)}</output>
      <button disabled={blocked || !link} onClick={clear}>
        Consume once
      </button>
    </section>
  )
}
const button = (name: string) => screen.getByRole('button', { name })
const click = (name: string) => fireEvent.click(button(name))
const wire = () => screen.getByTestId('wire').textContent
const requests = () => ipc.mock.calls.map(([_, body]) => (body as { request: unknown }).request)
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  render(<Composer {...scope} />)
  const detach = screen.queryByRole('button', { name: 'Detach Hub assignment' })
  if (detach) fireEvent.click(detach)
  cleanup()
  ipc.mockReset()
})
async function sync() {
  await screen.findByText('Sync now')
  click('Sync now')
  await screen.findByText('Updated from the Hub.')
}
async function start() {
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce(snapshot)
  render(
    <>
      <Hub scope={scope} />
      <Composer {...scope} />
    </>,
  )
  await sync()
  click(attach)
}
it('binds only identifiers to one chat and keeps the title inert and out of request data across panel unmount', async () => {
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce(snapshot)
  const panel = render(<Hub scope={scope} />)
  await sync()
  expect(screen.getByText(/The Hub receives no reply/)).toBeTruthy()
  click(attach)
  panel.unmount()
  const consumer = render(<Composer {...scope} />)
  expect(wire()).toBe(JSON.stringify(lease))
  expect(screen.getByText(job.title)).toBeTruthy()
  expect(consumer.container.querySelector('b')).toBeNull()
  expect(document.body.textContent).not.toContain(job.detail)
  consumer.rerender(<Composer {...scope} chat="other" />)
  expect(wire()).toBe('null')
  expect(screen.queryByText(job.title)).toBeNull()
  consumer.rerender(<Composer {...scope} project="other" />)
  expect(wire()).toBe('null')
  consumer.rerender(<Composer {...scope} />)
  expect(wire()).toBe(JSON.stringify(lease))
  click('Consume once')
  expect(wire()).toBe('null')
  expect(screen.queryByText(job.title)).toBeNull()
  expect(requests()).toEqual([
    { op: 'local' },
    { op: 'sync', status: 'idle', capabilities: ['text'] },
  ])
})
it('supports the Windows scope, allows explicit detach, and does not attach a second claim automatically', async () => {
  const ctx = {
    project: { id: scope.project, permission: 4 },
    scope: { ...scope, branch: 'main' },
    state: { chats: [] },
  } as unknown as Context
  ipc
    .mockResolvedValueOnce(account)
    .mockResolvedValueOnce({
      ...snapshot,
      work: [job, { ...job, id: 'b'.repeat(32), title: 'Other' }],
    })
  render(
    <>
      <Hub ctx={ctx} />
      <Composer {...scope} />
    </>,
  )
  await sync()
  const choices = screen.getAllByRole('button', { name: attach })
  expect(choices.length).toBe(2)
  fireEvent.click(choices[0])
  expect(screen.queryByText(attach)).toBeNull()
  expect(wire()).toBe(JSON.stringify(lease))
  click('Detach Hub assignment')
  expect(wire()).toBe('null')
  expect(screen.getAllByText(attach).length).toBe(2)
  expect(ipc).toHaveBeenCalledTimes(2)
})
it('offers no linking for missing scope or for unowned, paused, queued, invalid or expired claims', async () => {
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce(snapshot)
  const panel = render(<Hub />)
  await sync()
  expect(screen.queryByText(attach)).toBeNull()
  panel.unmount()
  const variants = [
    { owner: 'elsewhere' },
    { status: 'paused' },
    { status: 'queued' },
    { fence: 0 },
    { remainingMs: 0 },
    { remainingMs: undefined },
  ]
  ipc
    .mockResolvedValueOnce(account)
    .mockResolvedValueOnce({
      ...snapshot,
      work: variants.map((v, i) => ({ ...job, ...v, id: String(i).repeat(32) })),
    })
  render(<Hub scope={scope} />)
  await sync()
  expect(screen.queryByText(attach)).toBeNull()
})
it('blocks an expired link on return to the window until the user detaches it', async () => {
  await start()
  const clock = vi.spyOn(Date, 'now').mockReturnValue(Date.now() + 65000)
  fireEvent.focus(window)
  expect(wire()).toBe('null')
  expect((button('Consume once') as HTMLButtonElement).disabled).toBe(true)
  expect(screen.getByText(/Lease expired/)).toBeTruthy()
  clock.mockRestore()
  click('Detach Hub assignment')
  expect(screen.queryByText(/Lease expired/)).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(2)
})
it('blocks a stale fence or failed sync, never revives an old attachment on its own, and allows explicit replacement', async () => {
  await start()
  const next = { ...snapshot, work: [{ ...job, fence: 10 }] }
  ipc
    .mockResolvedValueOnce(next)
    .mockRejectedValueOnce('Lost connection')
    .mockResolvedValueOnce(next)
  await sync()
  expect(wire()).toBe('null')
  expect(screen.getByText(/Claim no longer active/)).toBeTruthy()
  click('Replace blocked attachment')
  expect(wire()).toBe(JSON.stringify({ ...lease, fence: 10 }))
  click('Sync now')
  await screen.findByText('Lost connection')
  expect(wire()).toBe('null')
  await sync()
  expect(wire()).toBe('null')
  expect(screen.getByText(/Hub connection or claim lost/)).toBeTruthy()
})
it('gets local supervisor state before sync, suppresses manual reports and cancels only through the local command', async () => {
  ipc
    .mockResolvedValueOnce({ ...account, supervised })
    .mockResolvedValueOnce({ ...snapshot, supervised })
    .mockResolvedValueOnce({ supervised: [{ ...lease, stopping: true }] })
  render(<Hub scope={scope} />)
  await screen.findByText('Cancel local request')
  expect(requests()).toEqual([{ op: 'local' }])
  await sync()
  expect(screen.queryByText(attach)).toBeNull()
  expect(screen.queryByLabelText('Actual status')).toBeNull()
  expect(screen.queryByText('Disconnect device')).toBeNull()
  click('Cancel local request')
  await waitFor(() => expect(screen.getByText(/Cancellation requested/)).toBeTruthy())
  expect(screen.queryByText('Cancel local request')).toBeNull()
  expect(requests()).toEqual([
    { op: 'local' },
    { op: 'sync', status: 'idle', capabilities: ['text'] },
    { op: 'cancel', ...lease },
  ])
})

it('allows a local stop while sync is blocked and ignores a late snapshot for that fence', async () => {
  let release!: (response: unknown) => void
  const pending = new Promise((resolve) => { release = resolve })
  ipc
    .mockResolvedValueOnce({ ...account, supervised })
    .mockReturnValueOnce(pending)
    .mockResolvedValueOnce({ supervised: [{ ...lease, stopping: true }] })
    .mockResolvedValueOnce({
      ...snapshot,
      work: [{ ...job, fence: 10 }],
      supervised: [{ ...lease, fence: 10, stopping: false }],
    })
  render(<Hub scope={scope} />)
  await screen.findByText('Cancel local request')
  click('Sync now')
  expect(button('Sync now').matches(':disabled')).toBe(true)
  expect(button('Cancel local request').matches(':disabled')).toBe(false)
  click('Cancel local request')
  await screen.findByText(/Cancellation requested/)
  expect(button('Sync now').matches(':disabled')).toBe(true)
  expect(requests()).toEqual([
    { op: 'local' },
    { op: 'sync', status: 'idle', capabilities: ['text'] },
    { op: 'cancel', ...lease },
  ])
  release({ ...snapshot, supervised })
  await screen.findByText('Updated from the Hub.')
  expect(screen.queryByText('Cancel local request')).toBeNull()
  expect(screen.queryByLabelText('Actual status')).toBeNull()
  await sync()
  expect(screen.getByText('Cancel local request')).toBeTruthy()
  expect(screen.queryByText(/Cancellation requested/)).toBeNull()
})

it('keeps a failed local stop retryable without invalidating unrelated sessions', async () => {
  ipc
    .mockResolvedValueOnce({ ...account, supervised })
    .mockRejectedValueOnce('Local stop failed')
    .mockResolvedValueOnce({ supervised: [{ ...lease, stopping: true }] })
  render(<Hub scope={scope} />)
  await screen.findByText('Cancel local request')
  click('Cancel local request')
  await screen.findByText('Local stop failed')
  expect(screen.queryByText(/Cancellation requested|failed request invalidates/)).toBeNull()
  click('Cancel local request')
  await screen.findByText(/Cancellation requested/)
  expect(screen.queryByText('Local stop failed')).toBeNull()
  expect(requests()).toEqual([{ op: 'local' }, { op: 'cancel', ...lease }, { op: 'cancel', ...lease }])
})

import { Composer as DesktopComposer } from '../src/Composer'
import { Portable } from '../src/Portable'
import { emptyDraft } from '../src/model'

async function attachClaim() {
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce(snapshot)
  const panel = render(<Hub scope={scope} />)
  await sync()
  click(attach)
  panel.unmount()
}

it('sends one desktop read-only request and retains the attachment on rejection', async () => {
  await attachClaim()
  const send = vi.fn().mockRejectedValueOnce(new Error('Cancelled')).mockResolvedValue(undefined)
  const report = vi.fn()
  render(<DesktopComposer draft={emptyDraft()} onDraft={vi.fn()} send={send} report={report}
    command={vi.fn()} choices={[]} busy={false} stop={vi.fn()} trusted={true}
    projectId={scope.project} chatKey={scope.chat} permission={7} />)
  const box = screen.getByRole('textbox')
  fireEvent.change(box, {target:{value:'Explain the module'}})
  fireEvent.keyDown(box,{key:'Enter'})
  await waitFor(() => expect(report).toHaveBeenCalled())
  expect(send.mock.calls[0][1]).toMatchObject({hub:lease,mode:'solo',access:'read',route:'queue',permission:7})
  expect(JSON.stringify(send.mock.calls)).not.toContain(job.detail)
  expect(JSON.stringify(send.mock.calls)).not.toContain(job.title)
  expect(screen.getByText(job.title)).toBeTruthy()
  fireEvent.keyDown(box,{key:'Enter'})
  await waitFor(()=>expect(screen.queryByText(job.title)).toBeNull())
  expect(send).toHaveBeenCalledTimes(2)
})

it('attaches only the claim to an explicit portable question and clears on success', async () => {
  await attachClaim()
  const data={...scope, projects:[{id:scope.project,folder:'/example'}], chats:[{id:scope.chat,project:scope.project,title:'Example'}],messages:[],older:false}
  ipc.mockImplementation(async(cmd)=>cmd==='portable_snapshot'?data:cmd==='portable_ask')
  render(<Portable />)
  const box=await screen.findByLabelText('Message')
  fireEvent.change(box,{target:{value:'Check the module'}})
  click('Ask Codex')
  await waitFor(()=>expect(ipc).toHaveBeenCalledWith('portable_ask',{chat:scope.chat,text:'Check the module',hub:lease}))
  await waitFor(()=>expect(screen.queryByText(job.title)).toBeNull())
})


it('keeps selected edit paths local and blocks a changed reservation', async () => {
  const edit = { ...job, access:'write', target:account.id, project:'draft', resources:[] }
  const state = { ...snapshot, schema:3, writeProtocol:1,
    self:{...account, writeProtocol:1, capabilities:['edit']}, work:[edit] }
  ipc.mockResolvedValueOnce(account).mockResolvedValueOnce(state)
    .mockResolvedValueOnce({ ...state, work:[{...edit,project:'other'}] })
  render(<><Hub scope={{ ...scope, editing:true }} /><Composer {...scope} /></>)
  await sync()
  const select = (value:string) => fireEvent.change(screen.getByLabelText(/Exact files/),{ target:{value} })
  const name = 'Attach to next supervised edit'
  select('../outside')
  expect((button(name) as HTMLButtonElement).disabled).toBe(true)
  select('src/a.ts\nsrc/b.ts')
  click(name)
  expect(JSON.parse(wire()!)).toEqual({...lease,
    edit:{project:scope.project, alias:'draft', paths:['src/a.ts','src/b.ts']}})
  click('Sync now')
  await waitFor(() => expect(wire()).toBe('null'))
  expect(JSON.stringify(requests())).not.toContain('src/a.ts')
})
