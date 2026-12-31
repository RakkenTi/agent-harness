// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { Providers } from '../src/Providers'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
afterEach(() => {
  cleanup()
  ipc.mockReset()
})
const settings = {
  revision: 3,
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
  lanes: [],
  preset: [],
  recent: [],
}
const sample = 'synthetic_fixture_12345'
const base = {
  configured: false,
  storage: 'Windows Credential Manager',
  allowBalance: false,
  allowPrivate: false,
  available: false,
  hardLimit: false,
  reason: 'Cannot enforce a maximum charge.',
}
const first = { ...base, lane: 'openai-astra', model: 'gpt-6.3-astra' }
const second = { ...base, lane: 'deepseek-api', model: 'deepseek-flash' }
const open = () => fireEvent.click(screen.getByRole('button', { name: 'Direct API accounts' }))
it('requires a separate coding grant per project revision and clears it when private access is revoked', async () => {
  const id = 'deepseek-api'
  const project = 'project-1'
  const model = 'deepseek-flash'
  const lane = {
    id, provider: 'DeepSeek', model: 'DeepSeek', billing: 'balance', effort: 'Non-thinking',
    available: false, reason: 'Requires confirmation', supportsDirect: true,
    localReservationMicros: 320000, directSetup: { status: 'saved', model, private: true },
  }
  const other = { project: 'project-2', permission: 3, lane: id, model, maxFiles: 3 }
  const initial = {
    ...settings, lanes: [lane], codePermission: 4,
    policy: { ...settings.policy, order: [id], jobMicros: 500000, dayMicros: 900000, monthMicros: 1000000,
      allowPrivate: [id], allowOverage: [id], directModels: { [id]: model }, codeGrants: [other] },
  }
  ipc.mockResolvedValueOnce(initial)
  render(<Providers project={project} />)
  await screen.findByText('Enable provider fallback')
  fireEvent.click(screen.getByText('Permissions'))
  const coding = () => screen.getByLabelText(/Allow coding on up to three files/) as HTMLInputElement
  expect(coding().checked).toBe(false)
  fireEvent.click(coding())
  const policy = { ...initial.policy, codeGrants: [other, { project, permission: 4, lane: id, model, maxFiles: 3 }] }
  ipc.mockResolvedValueOnce({ ...initial, policy, revision: 4 })
  fireEvent.click(screen.getByRole('button', {name:'Save settings'}))
  await screen.findByText('Provider settings saved.')
  expect(ipc).toHaveBeenLastCalledWith('providers', { request: { op: 'save', expected: 3, project, policy } })
  expect(coding().checked).toBe(true)
  fireEvent.click(screen.getByLabelText(/Allow private context/))
  expect(coding().checked).toBe(false)
  expect(coding().disabled).toBe(true)
  const revoked = { ...policy, codeGrants: [], directModels: {}, allowPrivate: [] }
  ipc.mockResolvedValueOnce({ ...initial, policy: revoked, revision: 5 })
  fireEvent.click(screen.getByRole('button', {name:'Save settings'}))
  await screen.findByText('Provider settings saved.')
  expect(ipc).toHaveBeenLastCalledWith('providers', { request: { op: 'save', expected: 4, project, policy: revoked } })
})
it('pins a paid request grant to the exact model with private and overage permission, and revokes it with either', async () => {
  const id = 'deepseek-api'
  const lane = {
    id, provider: 'DeepSeek', model: 'DeepSeek', billing: 'balance', effort: 'Non-thinking',
    available: false, reason: 'Requires confirmation', supportsDirect: true,
    localReservationMicros: 320000, directSetup: { status: 'saved', model: 'deepseek-flash', private: true },
  }
  const initial = {
    ...settings, lanes: [lane],
    policy: { ...settings.policy, order: [id], jobMicros: 500000, dayMicros: 900000, monthMicros: 1000000 },
  }
  ipc.mockResolvedValueOnce(initial)
  render(<Providers />)
  await screen.findByText('Enable provider fallback')
  fireEvent.click(screen.getByText('Permissions'))
  const paid = () => screen.getByLabelText(/Allow paid DeepSeek text/) as HTMLInputElement
  const change = (name: RegExp) => fireEvent.click(screen.getByLabelText(name))
  expect(paid().matches(':disabled')).toBe(true)
  change(/Allow private context/)
  expect(paid().matches(':disabled')).toBe(true)
  change(/Allow overage/)
  expect(paid().checked).toBe(false)
  expect(screen.getByText(/reserves USD 0.320000/)).toBeTruthy()
  fireEvent.click(paid())
  expect(paid().checked).toBe(true)
  change(/Allow overage/)
  expect(paid().checked).toBe(false)
  change(/Allow overage/)
  fireEvent.click(paid())
  change(/Allow private context/)
  expect(paid().checked).toBe(false)
  change(/Allow private context/)
  fireEvent.click(paid())
  const policy = {
    ...initial.policy, allowOverage: [id], allowPrivate: [id],
    directModels: { [id]: 'deepseek-flash' },
  }
  ipc.mockResolvedValueOnce({ ...initial, policy, revision: 4 })
  fireEvent.click(screen.getByRole('button', {name:'Save settings'}))
  await screen.findByText('Provider settings saved.')
  expect(ipc.mock.calls).toEqual([
    ['providers', {request:{op:'get'}}],
    ['providers', {request:{op:'save',expected:3,policy}}],
  ])
})
it('shows the saved API model and spending block without attributing it to historical requests', async () => {
  const lane = {
    id: 'deepseek-api',
    provider: 'DeepSeek',
    model: 'DeepSeek',
    billing: 'balance',
    effort: 'Default',
    available: false,
    reason: 'No enforceable request spending bound',
    directSetup: { status: 'saved', model: 'deepseek-v4-pro', private: false },
  }
  ipc.mockResolvedValueOnce({
    ...settings,
    policy: { ...settings.policy, order: [lane.id] },
    lanes: [lane],
    recent: [
      {
        lane: lane.id,
        status: 'skipped',
        request: 'test',
        job: 'demo',
        role: 'assistant',
        at: 1000,
        costMicros: 0,
      },
    ],
  })
  render(<Providers />)
  await screen.findByText(/deepseek-v4-pro · Default/)
  expect(screen.getByText(/Unavailable · No enforceable request spending bound/)).toBeTruthy()
  expect(screen.getByText(/Saved API model · Private text off/)).toBeTruthy()
  fireEvent.click(screen.getByText('History'))
  expect(document.body.textContent).not.toContain('deepseek-v4-pro')
  expect(ipc.mock.calls).toEqual([['providers', { request: { op: 'get' } }]])
})

it('refreshes setup labels on forget without changing routing or reading account health', async () => {
  const lane = {
    id: 'deepseek-api',
    provider: 'DeepSeek',
    model: 'DeepSeek',
    billing: 'balance',
    effort: 'Default',
    available: false,
    reason: 'No enforceable request spending bound',
    directSetup: { status: 'saved', model: 'deepseek-flash', private: false },
  }
  ipc
    .mockResolvedValueOnce({
      ...settings,
      policy: { ...settings.policy, order: [lane.id] },
      lanes: [lane],
    })
    .mockResolvedValueOnce({ accounts: [first, { ...second, configured: true }] })
    .mockResolvedValueOnce({ accounts: [first, second] })
  render(<Providers />)
  await screen.findByText('Enable provider fallback')
  open()
  await screen.findByText('DeepSeek API')
  const { click, consent } = account('DeepSeek')
  click('Forget key')
  consent(/Delete the local key/)
  click('Remove local key')
  await screen.findByText('No API account setup recorded')
  expect(document.body.textContent).not.toContain('deepseek-flash')
  expect(ipc.mock.calls).toEqual([
    ['providers', { request: { op: 'get' } }],
    ['direct_api', { request: { op: 'local' } }],
    ['direct_api', { request: { op: 'forget', lane: 'deepseek-api', consent: true } }],
  ])
})
async function mount(accounts = [first, second]) {
  ipc.mockResolvedValueOnce(settings).mockResolvedValueOnce({ accounts })
  render(<Providers />)
  await screen.findByText('Enable provider fallback')
  expect(ipc.mock.calls).toEqual([['providers', { request: { op: 'get' } }]])
  open()
  await screen.findByText('OpenAI API')
  expect(ipc.mock.calls[1]).toEqual(['direct_api', { request: { op: 'local' } }])
}
function account(name = 'OpenAI') {
  const api = within(screen.getByRole('group', { name: name + ' API account' }))
  const button = (name: string) => api.getByRole('button', { name }) as HTMLButtonElement
  const click = (name: string) => fireEvent.click(button(name))
  const field = (label: string | RegExp) => api.getByLabelText(label) as HTMLInputElement
  const consent = (label: RegExp) => fireEvent.click(field(label))
  return { api, button, click, field, consent }
}
it('only reads metadata on demand and erases a cancelled key when the accordion closes', async () => {
  await mount()
  const { click, field, button } = account()
  click('Add key')
  const input = field('OpenAI API key')
  expect(input.type).toBe('password')
  expect(input.autocomplete).toBe('off')
  fireEvent.input(input, { target: { value: sample } })
  expect(button('Save key').disabled).toBe(true)
  open()
  expect(input.value).toBe('')
  expect(screen.queryByLabelText('OpenAI API key')).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(2)
})
it('requires fresh consent, clears input before a native reply and never displays a rejected credential', async () => {
  await mount()
  const { click, field, button, consent } = account()
  click('Add key')
  const input = field('OpenAI API key')
  consent(/Store this key/)
  fireEvent.input(input, { target: { value: sample } })
  expect(button('Save key').disabled).toBe(true)
  consent(/Store this key/)
  ipc.mockRejectedValueOnce(new Error(sample))
  click('Save key')
  expect(input.value).toBe('')
  await screen.findByRole('alert')
  expect(document.body.textContent).not.toContain(sample)
  expect(ipc).toHaveBeenLastCalledWith('direct_api', {
    request: {
      op: 'save',
      lane: 'openai-astra',
      key: sample,
      model: 'gpt-6.3-astra',
      consent: true,
      allowPrivate: false,
      allowBalance: false,
    },
  })
  expect(button('Save key').disabled).toBe(true)
  expect(screen.queryByText(/Allow balance lookup/)).toBeNull()
})
it('keeps separate private and balance permissions and never grants paid inference after a successful check', async () => {
  await mount()
  const { click, field, button, consent } = account('DeepSeek')
  click('Add key')
  fireEvent.change(field('API model'), { target: { value: 'deepseek-v4-pro' } })
  fireEvent.input(field('DeepSeek API key'), { target: { value: sample } })
  consent(/Allow private text/)
  consent(/Allow balance lookup/)
  consent(/Store this key/)
  const configured = {
    ...second,
    configured: true,
    model: 'deepseek-v4-pro',
    allowPrivate: true,
    allowBalance: true,
  }
  ipc.mockResolvedValueOnce({ accounts: [first, configured] })
  click('Save key')
  await screen.findByText('Saved to protected storage.')
  expect(ipc).toHaveBeenLastCalledWith('direct_api', {
    request: {
      op: 'save',
      lane: 'deepseek-api',
      model: 'deepseek-v4-pro',
      key: sample,
      allowPrivate: true,
      allowBalance: true,
      consent: true,
    },
  })
  click('Check account')
  expect(button('Run account check').disabled).toBe(true)
  expect(ipc).toHaveBeenCalledTimes(3)
  consent(/Read the stored key.*balance/)
  ipc.mockResolvedValueOnce({
    ...configured,
    modelAvailable: true,
    balanceStatus: 'available',
    balanceMicros: null,
    balances: [{ currency: 'CNY', total: '12.5000' }],
    rateContext: 'Rates may change.',
    ignored: sample,
  })
  click('Run account check')
  await screen.findByText('CNY 12.5000')
  expect(ipc).toHaveBeenLastCalledWith('direct_api', {
    request: { op: 'check', lane: 'deepseek-api', consent: true },
  })
  expect(screen.getByText('deepseek-v4-pro · Model listed')).toBeTruthy()
  expect(screen.getByText(/Paid inference stays blocked/)).toBeTruthy()
  expect(document.body.textContent).not.toContain(sample)
  expect(screen.queryByText(/USD 12/)).toBeNull()
  expect(ipc.mock.calls.filter((c) => c[0] === 'providers')).toHaveLength(1)
})
it('forgets only the selected device credential after explicit consent', async () => {
  await mount([{ ...first, configured: true }, second])
  const { click, button, consent } = account()
  click('Forget key')
  expect(button('Remove local key').disabled).toBe(true)
  consent(/Delete the local key/)
  ipc.mockResolvedValueOnce({ accounts: [first, second] })
  click('Remove local key')
  await screen.findByText('Saved key removed from this device.')
  expect(ipc).toHaveBeenLastCalledWith('direct_api', {
    request: { op: 'forget', lane: 'openai-astra', consent: true },
  })
  expect(ipc).toHaveBeenCalledTimes(3)
})
it('suppresses unexpected fields and token-like text in public status, and rejects bad input locally', async () => {
  await mount([{ ...first, reason: sample }, second])
  expect(document.body.textContent).not.toContain(sample)
  const { click, field, consent } = account()
  click('Add key')
  const input = field('OpenAI API key')
  fireEvent.input(input, { target: { value: 'bad value' } })
  consent(/Store this key/)
  click('Save key')
  await screen.findByRole('alert')
  expect(input.value).toBe('')
  expect(ipc).toHaveBeenCalledTimes(2)
})
