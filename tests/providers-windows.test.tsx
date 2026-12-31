// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import type { Context } from '../src/App'
import { emptyDraft, type Task, type Draft, type Attempt, type Run } from '../src/model'
import { draftChoices, messageWorker } from '../src/composerState'
import { Composer } from '../src/Composer'
import { Providers } from '../src/Providers'
import { WorkerMode } from '../src/Astra'
import { SwarmMap } from '../src/SwarmMap'
import { nodeProvider, ProviderEvidence } from '../src/providerEvidence'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
const snapshot = {
  revision: 6,
  policy: {
    enabled: true,
    order: ['native'],
    teams: [{ id: 'creative', name: 'Creative', roles: [], workers: [] }],
    overrides: [],
    allowPrivate: [],
    allowOverage: [],
    jobMicros: 0,
    dayMicros: 0,
    monthMicros: 0,
    preferPrimary: true,
  },
  lanes: [
    {
      id: 'native',
      provider: 'Codex',
      model: 'Configured',
      effort: 'Configured',
      billing: 'subscription',
      available: true,
      reason: '',
    },
    {
      id: 'local-gguf',
      provider: 'Local',
      model: 'Local GGUF',
      effort: 'Default',
      billing: 'local',
      available: false,
      reason: 'No verified local profile',
    },
  ],
  preset: ['native'],
  recent: [],
}
const preview = {
  revision: 6,
  team: 'creative',
  source: 'default',
  order: ['native'],
  checks: [],
  reason: 'No evidence',
}
const task = {
  id: 'task',
  worker: 'agent_2',
  role: 'implementer',
  number: 2,
  status: 'blocked',
  project: 'project',
  run: 'run',
  chat: 'chat',
  branch: 'main',
  revision: 17,
  dependencies: [],
  paths: [],
} as unknown as Task
const run = { id: 'run', project: 'project', status: 'blocked' } as Run
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole('button', { name }))
const edit = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
const get = { request: { op: 'get', project: 'project' } }
const request = { team: 'creative', revision: 6 }
const draft: Draft = {
  ...emptyDraft(),
  text: 'Describe this',
  options: { ...draftChoices(emptyDraft(), false), mode: 'solo', astra: 'standard' },
}
function composer(
  send = vi.fn().mockResolvedValue(undefined),
  onDraft = vi.fn(),
  initial = draft,
  busy = false,
) {
  render(
    <Composer
      projectId="project"
      draft={initial}
      onDraft={onDraft}
      send={send}
      trusted={false}
      busy={busy}
      report={vi.fn()}
      stop={vi.fn()}
      choices={[]}
      command={vi.fn()}
    />,
  )
  return { send, onDraft }
}
it('binds one provider revision atomically to a request, previews its actual scope, and clears after send', async () => {
  ipc.mockImplementation(async (cmd, args) => {
    if (cmd === 'providers')
      return (args as { request: { op: string } }).request.op === 'get' ? snapshot : preview
    return undefined
  })
  const { send, onDraft } = composer()
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  click('Team and fallback')
  await screen.findByLabelText('Team preset')
  expect(ipc).toHaveBeenCalledWith('providers', get)
  edit('Team preset', 'creative')
  expect(onDraft).toHaveBeenCalledTimes(1)
  const saved = onDraft.mock.calls[0][0]
  expect(draftChoices(saved, false).provider).toEqual(request)
  click('Preview order')
  await screen.findByText('No evidence')
  expect(ipc).toHaveBeenCalledWith('providers', {
    request: {
      op: 'preview',
      project: 'project',
      role: 'assistant',
      slot: 1,
      native: { mode: 'standard', effort: 'medium', strategy: 'automatic' },
      capabilities: ['text'],
      private: true,
      expected: 6,
      team: 'creative',
    },
  })
  expect(onDraft).toHaveBeenCalledTimes(1)
  fireEvent.keyDown(screen.getByLabelText('Message'), { key: 'Escape' })
  click('Send')
  await waitFor(() =>
    expect((screen.getByLabelText('Message') as HTMLTextAreaElement).value).toBe(''),
  )
  expect(send.mock.calls[0][1].provider).toEqual(request)
  edit('Message', 'Second request')
  expect(onDraft.mock.calls.at(-1)?.[0].options.provider).toBeUndefined()
})
it('preserves native routing when disabled and never forwards a draft override with a steering message', async () => {
  ipc.mockResolvedValue({ ...snapshot, policy: { ...snapshot.policy, enabled: false } })
  const view = composer()
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  click('Team and fallback')
  expect(((await screen.findByLabelText('Team preset')) as HTMLSelectElement).disabled).toBe(true)
  expect(screen.queryByText('Customize order')).toBeNull()
  expect(view.onDraft).not.toHaveBeenCalled()
  cleanup()
  const initial = messageWorker(
    { ...draft, options: { ...draft.options!, provider: request } },
    false,
    1,
    task.id,
  )
  const { send } = composer(undefined, undefined, initial, true)
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  expect(screen.queryByText('Team and fallback')).toBeNull()
  fireEvent.keyDown(screen.getByLabelText('Message'), { key: 'Escape' })
  click('Send')
  await waitFor(() => expect(send).toHaveBeenCalled())
  expect(send.mock.calls[0][1].provider).toBeUndefined()
})
it('previews only the visible research checkpoint and references it by id for offline continuation', async () => {
  const act = vi.fn().mockResolvedValue({})
  const researcher: Task = {
    ...task, role: 'researcher', attempts: 1, attempt: 'stopped', briefRevision: 17,
    specialty: 'Maintenance', objective: 'Compare two designs.',
  }
  const source = {
    ...task, task: task.id, id: 'stopped', text: 'Design A is fast.', providerLane: 'native',
    researchOutput: true,
  }
  const ctx = {
    act, state: {
      runs: [{...run, revision: 1, mode: 'swarm', options: {textResearch:true, access:'read'}}],
      messages: [], chats: [{ id: 'chat', project: 'project', branch: 'main', revision: 21 }],
      attempts: [source, {...source, id:'other', text:'unrelated result'}],
    },
  } as unknown as Context
  const data = {
    ...snapshot, policy: { ...snapshot.policy, allowPrivate: ['local-gguf'] },
    lanes: snapshot.lanes.map(l=>({...l,available:true,reason:''})),
  }
  ipc.mockResolvedValue(data)
  const view = render(<WorkerMode task={researcher} ctx={ctx} />)
  click('Worker routing')
  fireEvent.click(await screen.findByText('Continue this answer offline'))
  expect(screen.getByText('Design A is fast.')).toBeTruthy()
  expect(screen.getByText('Maintenance')).toBeTruthy()
  expect(screen.queryByText('unrelated result')).toBeNull()
  expect(act).not.toHaveBeenCalled()
  click('Approve offline continuation')
  await waitFor(() => expect(act).toHaveBeenCalledExactlyOnceWith(
    { kind: 'setProvider', task: 'task', revision: 17, provider: { revision: 6, order: ['local-gguf'] }, checkpoint:'stopped' },
    { chat: 'chat', project: 'project', branch: 'main', expected: 21 },
  ))
  view.rerender(<WorkerMode task={{...researcher, usageWait:{kind:'subscription', automatic:true, routed:true, lane:'chatgpt-astra-high',lastProbe:Date.now()-1000,verifiedLane:'chatgpt-astra-high',verifiedUntil:Date.now()-1}}} ctx={ctx} />)
  expect(screen.getByText(/Fresh confirmation required before dispatch/)).toBeTruthy()
  expect(screen.getByText(/Held route · chatgpt-astra-high/)).toBeTruthy()
  expect(screen.getByText(/existing usage hold/)).toBeTruthy()
  expect(screen.queryByText('Approve offline continuation')).toBeNull()
})
it('requires a distinct signed-in route for an interrupted API edit and never resumes from approval', async () => {
  const act = vi.fn().mockResolvedValue({})
  const ctx = {
    act, state: { runs: [run], messages: [], chats: [{ id: 'chat', project: 'project', branch: 'main', revision: 21 }] },
  } as unknown as Context
  const id = 'chatgpt-astra-high'
  ipc.mockResolvedValueOnce({
    ...snapshot,
    policy: { ...snapshot.policy, allowPrivate: [id, 'native', 'local-gguf'] },
    lanes: [...snapshot.lanes, { ...snapshot.lanes[0], id, effort: 'High' },
      { ...snapshot.lanes[0], id: 'chatgpt-astra-ultra', effort: 'Ultra' }],
  })
  render(<WorkerMode task={{ ...task, apiCheckpoint: 'paused-api', provider: request }} ctx={ctx} />)
  click(/Worker routing/)
  const select = await screen.findByLabelText('Signed-in continuation') as HTMLSelectElement
  expect(Array.from(select.options, o => o.value)).toEqual(['', id])
  expect(screen.queryByLabelText('Team preset')).toBeNull()
  expect((screen.getByText('Approve continuation') as HTMLButtonElement).disabled).toBe(true)
  edit('Signed-in continuation', id)
  expect(act).not.toHaveBeenCalled()
  click('Approve continuation')
  await waitFor(() => expect(act).toHaveBeenCalledExactlyOnceWith(
    { kind: 'setProvider', task: 'task', revision: 17, provider: { revision: 6, order: [id], team: undefined } },
    { chat: 'chat', project: 'project', branch: 'main', expected: 21 },
  ))
})
it('uses exact worker identity, native revisions and branch only for an inactive assignment', async () => {
  const act = vi.fn().mockResolvedValue({})
  const ctx = {
    act,
    state: {
      runs: [run],
      messages: [],
      chats: [{ id: 'chat', project: 'project', branch: 'main', revision: 21 }],
    },
  } as unknown as Context
  const view = render(<WorkerMode task={{ ...task, status: 'working' }} ctx={ctx} />)
  expect(screen.queryByText('Worker routing')).toBeNull()
  view.rerender(<WorkerMode task={{ ...task, retryCollection: {} }} ctx={ctx} />)
  expect(screen.queryByText('Worker routing')).toBeNull()
  view.rerender(<WorkerMode task={task} ctx={ctx} />)
  ipc.mockResolvedValueOnce(snapshot).mockResolvedValueOnce(preview)
  click('Worker routing')
  await screen.findByLabelText('Team preset')
  edit('Team preset', 'creative')
  click('Preview order')
  await screen.findByText('No evidence')
  expect(ipc).toHaveBeenLastCalledWith('providers', {
    request: {
      op: 'preview',
      project: 'project',
      role: 'implementer',
      slot: 2,
      worker: 'agent_2',
      job: 'run',
      native: { task: 'task', revision: 17 },
      capabilities: ['tools'],
      expected: 6,
      private: true,
      team: 'creative',
    },
  })
  expect(act).not.toHaveBeenCalled()
  click('Apply to worker')
  await waitFor(() =>
    expect(act).toHaveBeenCalledExactlyOnceWith(
      { kind: 'setProvider', task: 'task', revision: 17, provider: request },
      { chat: 'chat', project: 'project', branch: 'main', expected: 21 },
    ),
  )
})
it('labels the newest attempt and suppresses present-day evidence on a replay', () => {
  const attempt = {
    at: 30,
    role: 'implementer',
    providerLane: 'chatgpt-astra-high',
    model: 'actual',
    effort: 'high',
    runtimeModel: 'actual',
    runtimeSelector: 'high',
    providerReason: 'Confirmed fallback',
  } as Attempt
  const map = new Map([[task.id, [attempt, { ...attempt, providerLane: 'native', at: 1 }]]])
  const opts = {
    tasks: [task],
    run,
    messages: [],
    paused: true,
    provider: (rows: Task[]) => nodeProvider(rows, map),
  }
  const view = render(<SwarmMap {...opts} />)
  expect(screen.getByRole('button', { name: /ChatGPT · high/ })).toBeTruthy()
  view.rerender(<SwarmMap {...opts} replay />)
  expect(screen.queryByText(/ChatGPT/)).toBeNull()
  view.rerender(<ProviderEvidence attempt={attempt} />)
  expect(screen.getByText(/actual · high/)).toBeTruthy()
  expect(screen.getByText('Confirmed fallback')).toBeTruthy()
  view.rerender(<ProviderEvidence attempt={{ ...attempt, providerLane: 'native', resolvedMode: 'persistent' }} />)
  expect(screen.getByText(/Runtime unconfirmed/)).toBeTruthy()
  expect(screen.getByText(/Reported · actual · high/)).toBeTruthy()
  expect(screen.getByText(/Requested · actual · persistent/)).toBeTruthy()
  view.rerender(<ProviderEvidence attempt={{ ...attempt, runtimeModel: 'unexpected' }} />)
  expect(screen.getByText(/Runtime unconfirmed/)).toBeTruthy()
  view.rerender(<ProviderEvidence attempt={{ ...attempt, runtimeSelector: undefined }} />)
  expect(screen.getByText(/Runtime unconfirmed/)).toBeTruthy()
  expect(screen.queryByText(/Runtime confirmed/)).toBeNull()
})
it('previews each manual worker mode with the draft effort and clears results on override', async () => {
  const observations: unknown[] = []
  ipc.mockImplementation(async (cmd, args) => {
    if (cmd !== 'providers') return undefined
    const { request } = args as { request: {op:string; native:{mode:string;effort:string}} }
    if (request.op === 'get') return snapshot
    observations.push(request.native)
    const nativeSelector = request.native.mode === 'persistent' ? 'persistent' : request.native.effort
    return { ...preview, nativeSelector, lane: 'native' }
  })
  composer(undefined, undefined, { ...draft, options: { ...draft.options!, mode: 'swarm', count: 2 } })
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  edit('Standard reasoning', 'xhigh')
  edit('Worker 1', 'persistent')
  edit('Worker 2', 'standard')
  click('Team and fallback')
  await screen.findByLabelText('Team preset')
  click('Preview all workers (3)')
  const rows = await screen.findByLabelText('Worker routes')
  expect(observations).toEqual(['persistent', 'standard', 'auto'].map(mode => ({
    mode, effort: 'xhigh', strategy: 'automatic',
  })))
  expect(within(rows).getByText(/Codex · Configured · persistent/)).toBeTruthy()
  expect(within(rows).getAllByText(/Codex · Configured · xhigh/)).toHaveLength(2)
  edit('Worker 1', 'standard')
  expect(screen.queryByLabelText('Worker routes')).toBeNull()
})
it('checks allowance only by button, refreshes local status and never grants access', async () => {
  ipc
    .mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce({
      checkedAt: 1,
      status: 'Cannot rule out use of extra credits',
      windows: [{ used: 28, reset: 90000 }],
    })
    .mockResolvedValueOnce(snapshot)
  render(<Providers project="project" />)
  await screen.findByText('Check ChatGPT allowance')
  expect(ipc.mock.calls).toEqual([['providers', get]])
  click('Check ChatGPT allowance')
  await screen.findByText(/28% used/)
  expect(screen.getByText(/Cannot rule out/)).toBeTruthy()
  expect(ipc.mock.calls).toEqual([['providers', get], ['provider_check'], ['providers', get]])
  fireEvent.click(screen.getByLabelText('Enable provider fallback'))
  expect((screen.getByText('Check ChatGPT allowance') as HTMLButtonElement).disabled).toBe(true)
})
it('requires a separate offline test consent and never passes the prompt, policy or model output through IPC', async () => {
  const configured = { project: 'project', configured: true, verified: false, allowPrivate: false, model: 'Fixture' }
  ipc.mockResolvedValueOnce(snapshot).mockResolvedValueOnce(configured)
    .mockResolvedValueOnce({...configured,verified:true,probe:{matched:true,checkedAt:1000},text:'private response'})
    .mockResolvedValueOnce({...configured,verified:true,probe:{matched:false,checkedAt:2000}})
  render(<Providers project="project"/>)
  await screen.findByText('Enable provider fallback')
  click('Local GGUF model')
  await screen.findByText('Test offline runtime')
  for (const result of [/returned the expected marker/, /missed the expected marker/]) {
    click('Test offline runtime')
    const button = screen.getByText('Run offline test') as HTMLButtonElement
    expect(button.disabled).toBe(true)
    fireEvent.click(screen.getByLabelText('Approve one offline runtime test'))
    click('Run offline test')
    await screen.findByText(result)
    expect(document.body.textContent).not.toContain('private response')
    expect(ipc).toHaveBeenLastCalledWith('local_model', {request:{op:'probe',project:'project',consent:true}})
  }
  expect(ipc).toHaveBeenCalledTimes(4)
})
it('does not offer a runtime test for a different project', async () => {
  ipc.mockResolvedValueOnce(snapshot).mockResolvedValueOnce({project:'other',configured:true,model:'Fixture'})
  render(<Providers project="project"/>)
  await screen.findByText('Enable provider fallback')
  click('Local GGUF model')
  await screen.findByText('Check configuration')
  expect(screen.queryByText('Test offline runtime')).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(2)
})
it('sets up only the selected local project with native pickers and explicit file verification, no overage grant', async () => {
  const configured = {
    configured: true,
    project: 'project',
    allowPrivate: false,
    verified: false,
    model: 'Sample',
    modelSha256: '0'.repeat(64),
    engineSha256: '1'.repeat(64),
    reason: 'Local profile',
  }
  ipc
    .mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce({ configured: false })
    .mockResolvedValueOnce(configured)
    .mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce({ ...configured, verified: true })
    .mockResolvedValueOnce(snapshot)
    .mockResolvedValueOnce({ configured: false })
    .mockResolvedValueOnce(snapshot)
  render(<Providers project="project" />)
  await screen.findByText('Enable provider fallback')
  expect(screen.getByText('Check ChatGPT allowance')).toBeTruthy()
  click('Permissions')
  const local = within(screen.getByRole('region', { name: /Local GGUF/ }))
  expect(local.getByText('Allow private context')).toBeTruthy()
  expect(local.queryByText(/Allow overage/)).toBeNull()
  click('Local GGUF model')
  await screen.findByText('Set up local model')
  click('Set up local model')
  expect((screen.getByText('Choose files') as HTMLButtonElement).disabled).toBe(true)
  fireEvent.click(screen.getByLabelText('Approve setup for this project'))
  click('Choose files')
  await screen.findByText('Check configuration')
  click('Check configuration')
  fireEvent.click(screen.getByLabelText(/Check files on disk/))
  click('Verify files')
  await screen.findByText(/Configuration verified/)
  click('Disable local model')
  fireEvent.click(screen.getByLabelText(/Forget this device configuration/))
  click('Forget configuration')
  await screen.findByText('Set up local model')
  expect(ipc.mock.calls.filter(([cmd]) => cmd !== 'providers')).toEqual(
    [
      { op: 'local' },
      { op: 'configure', project: 'project', consent: true, allowPrivate: false },
      { op: 'check', consent: true },
      { op: 'disable', consent: true },
    ].map((request) => ['local_model', { request }]),
  )
})

it('previews an unchanged reassigned brief as text, but requires tools after a substantive change', async () => {
  const scope = { state: { messages: [], chats: [], runs: [{
    ...run, mode: 'swarm', revision: 1, objective: 'Note', options: { textResearch: true, access: 'read' },
  }] } } as unknown as Context
  for (const [revision, required] of [[2,'text'],[3,'tools']] as const) {
    ipc.mockResolvedValueOnce(snapshot).mockResolvedValueOnce(preview)
    const view = render(<WorkerMode task={{...task, role: 'researcher', attempts: 0, objective: 'Note', revision, briefRevision: 2}} ctx={scope} />)
    click('Worker routing')
    await screen.findByLabelText('Team preset')
    click('Preview order')
    await screen.findByText('No evidence')
    expect(ipc).toHaveBeenLastCalledWith('providers',{request: expect.objectContaining({role:'researcher', capabilities:[required]})})
    view.unmount()
  }
})
