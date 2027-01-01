// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { StrictMode } from 'react'
import { PluginInstallers } from '../src/PluginInstallers'
import { CreativeAccounts } from '../src/CreativeAccounts'
import { Plugins } from '../src/Plugins'
import type { Context } from '../src/App'
import { consumeCreativeAccount, requestCreativeAccount } from '../src/creativeAccountFocus'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  consumeCreativeAccount()
  vi.unstubAllEnvs()
  invoke.mockReset()
})
type Request = { provider: string; action: string; session?: number }
const connected = {
  state: 'connected',
  session: 11,
  price: 10,
  message: '',
  capabilities: { balance: true, library: true, create: true, items: true, tools: [] },
}
const disconnected = { state: 'disconnected', session: 0, message: '' }
const kits = { workspace: 'ready', tools: 'ready', disabled: false, runtime: true }
const response = (onRequest: (request: Request) => unknown = () => disconnected, kit: object = kits) => {
  const calls: Request[] = []
  invoke.mockImplementation(async (command, args) => {
    if (command === 'manage_companions') return kit
    if (command !== 'creative_account') return null
    const request = args.request
    calls.push(request)
    const answer = await onRequest(request)
    return { provider: request.provider, ...(answer as object) }
  })
  return calls
}
const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement
const click = (name: string) => fireEvent.click(button(name))
async function select(name: string, state = 'Connected') {
  click(name)
  await screen.findByText(state)
}
function account(enabled = true) {
  return <CreativeAccounts enabled={enabled} helpersReady openHelper={vi.fn()} />
}
function pending<T>() {
  let resolve!: (value: T) => void
  const task = new Promise<T>((r) => {
    resolve = r
  })
  return { task, resolve }
}

it('keeps six packages, no unsolicited account checks, and one offline status on selection', async () => {
  const calls = response()
  render(
    <StrictMode>
      <PluginInstallers />
    </StrictMode>,
  )
  await screen.findByText('Creative tools ready')
  expect(screen.getAllByRole('listitem')).toHaveLength(6)
  expect(calls).toEqual([])
  await select('Suno', 'Signed out')
  expect(calls).toEqual([{ provider: 'suno', action: 'status' }])
  expect(screen.queryByRole('textbox')).toBeNull()
  expect(screen.queryByText(/key helper/)).toBeNull()
  fireEvent.focus(window)
  expect(calls).toHaveLength(1)
})
it('focuses an account after lazy mount and restores a hidden Creative tools subtab without connecting', async () => {
  vi.stubEnv('VITE_OFFLINE_WORKSPACE', '1')
  vi.stubEnv('VITE_DESKTOP_TOOLS', '1')
  const calls = response()
  const project = { id: 'example', name: 'Example', personal: true }
  const ctx = {
    project,
    scope: {},
    state: { projects: [project], settings: [{ id: 'global' }], tasks: [], runs: [] },
  } as unknown as Context
  requestCreativeAccount('suno')
  render(<Plugins ctx={ctx} page />)
  await screen.findByText('Signed out')
  expect(button('Suno').getAttribute('aria-expanded')).toBe('true')
  click('Install packages')
  expect(screen.queryByRole('button', { name: 'Suno' })).toBeNull()
  act(() => requestCreativeAccount('meshy'))
  await screen.findByText('Signed out')
  expect(button('Meshy').getAttribute('aria-expanded')).toBe('true')
  expect(calls).toEqual([
    { provider: 'suno', action: 'status' },
    { provider: 'meshy', action: 'status' },
  ])
  expect(consumeCreativeAccount()).toBeUndefined()
})
it.each([false, true])('asks for Suno creation permission only on explicit opt-in (%s)', async (create) => {
  const calls = response(({ action }) => (action === 'connect' ? connected : disconnected))
  render(account())
  await select('Suno', 'Signed out')
  const check = screen.getByRole('checkbox', { name: /Also request music creation/ }) as HTMLInputElement
  expect(check.checked).toBe(false)
  if (create) fireEvent.click(check)
  click('Sign in with browser')
  await screen.findByText('Connected')
  expect(calls).toEqual([
    { provider: 'suno', action: 'status' },
    { provider: 'suno', action: 'connect', create },
  ])
  expect(screen.queryByText('Sign in with browser')).toBeNull()
})
it('waits for native cancellation to settle before confirming the local result', async () => {
  const browser = pending<object>()
  const calls = response(({ action }) =>
    action === 'connect'
      ? browser.task
      : action === 'cancel'
        ? { ...disconnected, state: 'connecting', session: 1 }
        : disconnected,
  )
  render(account())
  await select('Meshy', 'Signed out')
  click('Sign in with browser')
  click('Cancel sign-in')
  await screen.findByText('Cancelling sign-in')
  expect(calls.map((v) => v.action)).toEqual(['status', 'connect', 'cancel'])
  await act(async () => browser.resolve({ ...disconnected, session: 1 }))
  await screen.findByText('Signed out')
  expect(calls.map((v) => v.action)).toEqual(['status', 'connect', 'cancel', 'status'])
  expect(screen.queryByText('Cancel sign-in')).toBeNull()
})
it('cancels a pending connect exactly once, discarding a late approval', async () => {
  const approval = pending<object>()
  const calls = response(({ action }) => (action === 'connect' ? approval.task : disconnected))
  render(account())
  await select('ElevenLabs', 'Signed out')
  click('Sign in with browser')
  expect(button('Meshy').disabled).toBe(true)
  const cancel = button('Cancel sign-in')
  fireEvent.click(cancel)
  fireEvent.click(cancel)
  await screen.findByText('Signed out')
  await act(async () => approval.resolve(connected))
  expect(calls).toEqual([
    { provider: 'elevenlabs', action: 'status' },
    { provider: 'elevenlabs', action: 'connect', create: false },
    { provider: 'elevenlabs', action: 'cancel' },
  ])
  expect(screen.queryByText('Connected')).toBeNull()
  expect(button('Meshy').disabled).toBe(false)
})
it('does not expose raw IPC errors, invalid identities or secret-looking display data', async () => {
  let count = 0
  const calls = response(() => {
    count++
    if (count === 1) throw Error('DO_NOT_DISPLAY fixture')
    if (count === 2) return { ...connected, provider: 'meshy', message: 'DO_NOT_DISPLAY' }
    return { ...connected, message: 'token=DO_NOT_DISPLAY' }
  })
  render(account())
  await select('Suno', 'Status unknown')
  expect(screen.getByRole('alert').textContent).not.toContain('DO_NOT_DISPLAY')
  click('Check status')
  await screen.findByText('Status unknown')
  click('Check status')
  await screen.findByText('Connected')
  expect(document.body.textContent).not.toContain('DO_NOT_DISPLAY')
  expect(calls.map((v) => v.action)).toEqual(['status', 'status', 'status'])
})
it('drops a late status when the user changes providers', async () => {
  const old = pending<object>()
  response(({ provider }) => (provider === 'meshy' ? old.task : disconnected))
  render(account())
  click('Meshy')
  await waitFor(() => expect(invoke).toHaveBeenCalledOnce())
  await select('ElevenLabs', 'Signed out')
  await act(async () => old.resolve({ ...connected, message: 'Late reply' }))
  expect(screen.queryByText('Late reply')).toBeNull()
  expect(screen.getByText('Signed out')).toBeTruthy()
})
it('shows read-only service lists only on request and hides caches on a changed or expired session', async () => {
  const calls = response(({ action }) =>
    action === 'verify'
      ? { ...connected, state: 'expired', session: 12 }
      : { ...connected, items: [{ label: 'Example voice', status: 'ready' }] },
  )
  render(account())
  await select('ElevenLabs')
  expect(screen.queryByText('Example voice')).toBeNull()
  expect(screen.queryByText('Show songs')).toBeNull()
  expect(screen.queryByText('Review Suno request')).toBeNull()
  click('Show voices')
  await screen.findByText('Example voice')
  click('Verify access')
  await screen.findByText('Session expired')
  expect(screen.queryByText('Example voice')).toBeNull()
  expect(calls.at(-1)).toEqual({ provider: 'elevenlabs', action: 'verify', session: 11 })
  expect(calls[1]).toEqual({ provider: 'elevenlabs', action: 'items', session: 11 })
})
it('reveals songs only after a request, opens a single ID and clears data on disconnect', async () => {
  const song = { id: 'opaque-1', title: 'Forest walk', status: 'Ready' }
  const calls = response(({ action }) =>
    action === 'disconnect'
      ? disconnected
      : { ...connected, songs: [song], balance: { remaining: 40, unit: 'credits' } },
  )
  render(account())
  await select('Suno')
  expect(screen.queryByText('Forest walk')).toBeNull()
  expect(screen.queryByText('40')).toBeNull()
  click('Show songs')
  await screen.findByText('Forest walk')
  expect(document.body.textContent).not.toContain('opaque-1')
  click('Open Forest walk in browser')
  await screen.findByText('Connected')
  expect(calls.at(-1)).toEqual({ provider: 'suno', action: 'preview', id: 'opaque-1', session: 11 })
  click('Check balance')
  await screen.findByText('40')
  click('Disconnect')
  await screen.findByText('Signed out')
  expect(calls.at(-1)).toEqual({ provider: 'suno', action: 'disconnect', session: 11 })
  expect(screen.queryByText('Forest walk')).toBeNull()
  expect(screen.queryByText('40')).toBeNull()
})

it('refreshes expiring local status only while visible and never requests a provider check on focus', async () => {
  vi.useFakeTimers()
  let status = 0
  const calls = response(() => {
    status++
    return status === 3 ? { ...connected, state: 'expired' } : { ...connected, expiresAt: Date.now() + 1000 }
  })
  const view = render(account())
  await act(async () => {
    click('Suno')
  })
  expect(screen.getByText('Connected')).toBeTruthy()
  await act(async () => {
    await vi.advanceTimersByTimeAsync(1001)
  })
  expect(calls).toHaveLength(2)
  view.container.hidden = true
  await act(async () => {
    fireEvent.focus(window)
    await vi.advanceTimersByTimeAsync(1001)
  })
  expect(calls).toHaveLength(2)
  view.container.hidden = false
  await act(async () => {
    fireEvent.focus(window)
  })
  expect(screen.getByText('Session expired')).toBeTruthy()
  expect(calls.map((v) => v.action)).toEqual(['status', 'status', 'status'])
})
it('expires the spending gate after five minutes even while the same session remains verified', async () => {
  vi.useFakeTimers()
  const calls = response(() => ({
    ...connected,
    balance: { remaining: 15, unit: 'song credits' },
    expiresAt: Date.now() + 300000,
  }))
  render(account())
  await act(async () => {
    click('Suno')
  })
  await act(async () => {
    click('Check balance')
  })
  fireEvent.change(screen.getByLabelText('Describe the music'), { target: { value: 'A bright piano waltz' } })
  expect(button('Review Suno request').disabled).toBe(false)
  await act(async () => {
    await vi.advanceTimersByTimeAsync(300001)
  })
  expect(screen.getByText('Connected')).toBeTruthy()
  expect(button('Review Suno request').disabled).toBe(true)
  expect(screen.queryByText('15')).toBeNull()
  expect(calls.map((v) => v.action)).toEqual(['status', 'balance', 'status'])
})
it('restricts an unverified account to status, verification and disconnection', async () => {
  const calls = response(() => ({ ...connected, state: 'unverified' }))
  render(account())
  await select('Suno', 'Access unverified')
  const panel = within(screen.getByRole('group', { name: 'Suno account' }))
  expect(panel.getAllByRole('button').map((v) => v.textContent)).toEqual([
    'Verify access',
    'Disconnect',
    'Check status',
  ])
  expect(document.body.textContent).not.toContain('10 credits')
  expect(calls).toHaveLength(1)
})
it('clears private results when an account changes or a late reply outlives its permission', async () => {
  const task = pending<object>()
  let session = 11
  response(({ action }) =>
    action === 'library' ? task.task : { ...connected, session, balance: { remaining: 22, unit: 'credits' } },
  )
  const view = render(account())
  await select('Suno')
  click('Show songs')
  view.rerender(account(false))
  await act(async () =>
    task.resolve({ ...connected, songs: [{ id: 'private', title: 'Private song', status: 'ready' }] }),
  )
  view.rerender(account())
  expect(screen.queryByText('Private song')).toBeNull()
  click('Check balance')
  await screen.findByText('22')
  fireEvent.change(screen.getByLabelText('Describe the music'), { target: { value: 'A forest walk' } })
  session = 12
  click('Check status')
  await screen.findByText('Connected')
  expect(screen.queryByText('22')).toBeNull()
  expect(screen.queryByDisplayValue('A forest walk')).toBeNull()
})

describe('browser generation', () => {
  const accountAccess = {
    ...connected,
    region: 'eu',
    capabilities: { balance: false, library: false, create: false, generate: true, items: true, tools: [] },
  }
  const voiceList = [
    { label: 'Unavailable voice', status: 'unavailable' },
    { label: 'First voice', status: 'ready', choice: 'opaque-first' },
    { label: 'Other voice', status: 'ready', choice: 'opaque-second' },
  ]
  const quoted = (credits = 5, until = Date.now() + 120000) => ({
    ...accountAccess,
    estimate: { credits, ticket: 'opaque-estimate', expiresAt: until },
  })
  const fill = (label: string, value: string) =>
    fireEvent.change(screen.getByLabelText(label), { target: { value } })
  const budget = (value = '25') => fill('Credit limit for this request', value)
  const actions = (request: Request) => {
    if (request.action === 'items') return { ...accountAccess, items: voiceList }
    if (request.action === 'estimate') return quoted()
    if (request.action === 'generate')
      return {
        ...accountAccess,
        receipt: { kind: request.provider === 'elevenlabs' ? 'speech' : 'model', id: 'fixture_012345' },
      }
    return accountAccess
  }
  it.each(['global', 'eu', 'in', 'sg'])(
    'uses only the explicitly chosen ElevenLabs workspace (%s)',
    async (region) => {
      const calls = response(({ action }) =>
        action === 'connect' ? { ...accountAccess, region } : disconnected,
      )
      render(account())
      await select('ElevenLabs', 'Signed out')
      const picker = screen.getByRole('combobox', { name: 'Workspace region' }) as HTMLSelectElement
      expect(picker.value).toBe('global')
      fireEvent.change(picker, { target: { value: region } })
      fireEvent.click(screen.getByRole('checkbox', { name: /request speech generation/ }))
      click('Sign in with browser')
      await screen.findByText('Connected')
      expect(calls).toEqual([
        { provider: 'elevenlabs', action: 'status' },
        {
          provider: 'elevenlabs',
          action: 'connect',
          create: true,
          ...(region === 'global' ? {} : { region }),
        },
      ])
      expect(screen.queryByRole('combobox', { name: 'Workspace region' })).toBeNull()
      expect(screen.getByText(/Workspace region ·/)).toBeTruthy()
    },
  )
  it('keeps region and creation separate, with no implicit Meshy permission', async () => {
    const calls = response(({ action }) => (action === 'connect' ? accountAccess : disconnected))
    render(account())
    await select('Meshy', 'Signed out')
    expect(screen.queryByRole('combobox')).toBeNull()
    const creation = screen.getByRole('checkbox', { name: /request 3D model generation/ }) as HTMLInputElement
    expect(creation.checked).toBe(false)
    fireEvent.click(creation)
    click('Sign in with browser')
    await screen.findByText('Connected')
    expect(calls.at(-1)).toEqual({ provider: 'meshy', action: 'connect', create: true })
  })
  it('requires a verified voice, sends only the chosen text for estimation and never reuses a changed voice quote', async () => {
    const calls = response(actions)
    render(account())
    await select('ElevenLabs')
    expect(screen.queryByRole('textbox')).toBeNull()
    click('Show voices')
    await screen.findByText('One speech take')
    await screen.findByLabelText('Speech text')
    expect(screen.queryByRole('option', { name: 'Unavailable voice' })).toBeNull()
    expect(screen.getByText(/Getting an estimate sends your speech text/)).toBeTruthy()
    fill('Speech text', '  A quiet walk  ')
    budget()
    expect(button('Get ElevenLabs estimate').disabled).toBe(true)
    const picker = screen.getByRole('combobox')
    fireEvent.change(picker, { target: { value: '0' } })
    click('Get ElevenLabs estimate')
    await screen.findByText('Review ElevenLabs request')
    expect(calls.at(-1)).toEqual({
      provider: 'elevenlabs',
      action: 'estimate',
      choice: 'opaque-first',
      description: 'A quiet walk',
      credits: 25,
      session: 11,
    })
    expect(document.body.innerHTML).not.toContain('opaque-first')
    expect(document.body.innerHTML).not.toContain('opaque-estimate')
    fireEvent.change(picker, { target: { value: '1' } })
    expect(screen.queryByText('Review ElevenLabs request')).toBeNull()
    click('Get ElevenLabs estimate')
    await screen.findByText('Review ElevenLabs request')
    expect(calls.at(-1)).toMatchObject({ choice: 'opaque-second' })
    click('Review ElevenLabs request')
    await screen.findByText('fixture_012345')
    expect(calls.at(-1)).toEqual({
      provider: 'elevenlabs',
      action: 'generate',
      ticket: 'opaque-estimate',
      session: 11,
    })
    expect(screen.queryByText('Review ElevenLabs request')).toBeNull()
    expect(screen.queryByDisplayValue('A quiet walk')).toBeNull()
  })
  it('invalidates Meshy estimates on text or limit changes, consumes once and clears the draft', async () => {
    const result = pending<object>()
    const calls = response((req) => (req.action === 'generate' ? result.task : actions(req)))
    render(account())
    await select('Meshy')
    fill('Prototype description', 'A weathered wooden crate')
    for (const invalid of ['0', '-1', '100001', '1.25']) {
      budget(invalid)
      expect(button('Get Meshy estimate').disabled).toBe(true)
    }
    budget()
    click('Get Meshy estimate')
    await screen.findByText('Review Meshy request')
    expect(calls.at(-1)).toEqual({
      action: 'estimate',
      provider: 'meshy',
      description: 'A weathered wooden crate',
      credits: 25,
      session: 11,
    })
    fill('Prototype description', 'A small wooden crate')
    expect(screen.queryByText('Review Meshy request')).toBeNull()
    click('Get Meshy estimate')
    await screen.findByText('Review Meshy request')
    budget('10')
    expect(screen.queryByText('Review Meshy request')).toBeNull()
    click('Get Meshy estimate')
    await screen.findByText('Review Meshy request')
    const review = button('Review Meshy request')
    fireEvent.click(review)
    fireEvent.click(review)
    expect(calls.filter((v) => v.action === 'generate')).toEqual([
      { provider: 'meshy', action: 'generate', session: 11, ticket: 'opaque-estimate' },
    ])
    await act(async () => result.resolve(actions({ provider: 'meshy', action: 'generate' })))
    expect(screen.getByText('fixture_012345')).toBeTruthy()
    expect(screen.queryByDisplayValue('A small wooden crate')).toBeNull()
    expect(screen.queryByText('Review Meshy request')).toBeNull()
  })
  it.each([0, -1, 26, 0.5, 100001])(
    'rejects unusable estimates and costs above the chosen limit (%s)',
    async (price) => {
      const calls = response((req) => (req.action === 'estimate' ? quoted(price) : accountAccess))
      render(account())
      await select('Meshy')
      fill('Prototype description', 'A sturdy fence')
      budget()
      click('Get Meshy estimate')
      await screen.findByRole('alert')
      expect(screen.queryByText('Review Meshy request')).toBeNull()
      expect(calls.map((v) => v.action)).toEqual(['status', 'estimate'])
    },
  )
  it('invalidates an estimate on a new provider read, preserving the typed draft', async () => {
    const calls = response((req) => ({
      ...actions(req),
      capabilities: { ...accountAccess.capabilities, balance: true },
    }))
    render(account())
    await select('Meshy')
    fill('Prototype description', 'A garden gate')
    budget('100000')
    click('Get Meshy estimate')
    await screen.findByText('Review Meshy request')
    click('Check balance')
    await screen.findByText('Connected')
    expect(screen.queryByText('Review Meshy request')).toBeNull()
    expect(screen.getByDisplayValue('A garden gate')).toBeTruthy()
    expect(button('Get Meshy estimate').disabled).toBe(false)
    expect(calls.map((v) => v.action)).toEqual(['status', 'estimate', 'balance'])
  })
  it('discards an estimate returned for a different account and never echoes its ticket', async () => {
    const calls = response((req) =>
      req.action === 'estimate' ? { ...quoted(), session: 22 } : accountAccess,
    )
    render(account())
    await select('Meshy')
    fill('Prototype description', 'A wooden box')
    budget('25')
    click('Get Meshy estimate')
    await screen.findByText('Status unknown')
    expect(document.body.innerHTML).not.toContain('opaque-estimate')
    expect(screen.queryByDisplayValue('A wooden box')).toBeNull()
    expect(calls.map((v) => v.action)).toEqual(['status', 'estimate'])
  })
  it('expires a quote after two minutes even when a server expiry is longer', async () => {
    vi.useFakeTimers()
    const calls = response((req) =>
      req.action === 'estimate' ? quoted(5, Date.now() + 300000) : accountAccess,
    )
    render(account())
    await act(async () => {
      click('Meshy')
    })
    fill('Prototype description', 'A garden lantern')
    budget()
    await act(async () => {
      click('Get Meshy estimate')
    })
    expect(button('Review Meshy request').disabled).toBe(false)
    await act(async () => {
      await vi.advanceTimersByTimeAsync(120001)
    })
    expect(screen.getByText(/This estimate expired/)).toBeTruthy()
    expect(screen.queryByText('Review Meshy request')).toBeNull()
    expect(calls.map((v) => v.action)).toEqual(['status', 'estimate'])
  })
  it('does not expose malformed generation receipts or automatically request a second job', async () => {
    const calls = response((req) =>
      req.action === 'generate'
        ? { ...accountAccess, receipt: { id: 'https://fixture.invalid/private', kind: 'model' } }
        : actions(req),
    )
    render(account())
    await select('Meshy')
    fill('Prototype description', 'A green table')
    budget()
    click('Get Meshy estimate')
    await screen.findByText('Review Meshy request')
    click('Review Meshy request')
    await screen.findByText(/No usable receipt was returned/)
    expect(document.body.textContent).not.toContain('fixture.invalid')
    expect(calls.map((v) => v.action)).toEqual(['status', 'estimate', 'generate'])
  })
})

describe('one reviewed creation request', () => {
  it('requires the Suno song credit unit and clears prior approvals after re-verification', async () => {
    let unit = 'other credits'
    response(() => ({ ...connected, balance: { remaining: 40, unit } }))
    render(account())
    await select('Suno')
    click('Check balance')
    await screen.findByText('40')
    edit()
    expect(button('Review Suno request').disabled).toBe(true)
    unit = 'song credits'
    click('Check balance')
    await screen.findByText('40')
    expect(button('Review Suno request').disabled).toBe(false)
    click('Verify access')
    await screen.findByText('Connected')
    expect(button('Review Suno request').disabled).toBe(true)
    expect(screen.queryByText('40')).toBeNull()
  })
  const text = 'Gentle woodwinds for a garden walk'
  const edit = (value = text) =>
    fireEvent.change(screen.getByLabelText('Describe the music'), { target: { value } })
  it.each([
    { price: undefined, remaining: 50 },
    { price: 10, remaining: undefined },
    { price: 10, remaining: 9 },
  ])('requires a verified estimate and available credits %#', async ({ price, remaining }) => {
    const calls = response(() => ({ ...connected, price, balance: { remaining, unit: 'song credits' } }))
    render(account())
    await select('Suno')
    edit()
    expect(button('Review Suno request').disabled).toBe(true)
    click('Check balance')
    await screen.findByText('Connected')
    expect(button('Review Suno request').disabled).toBe(true)
    if (!price) expect(screen.queryByText('10 credits')).toBeNull()
    expect(calls.map((x) => x.action)).toEqual(['status', 'balance'])
  })
  it('allows one reviewed request and requires a fresh balance even when a successful reply includes one', async () => {
    const result = pending<object>()
    const responseData = { ...connected, balance: { remaining: 25, unit: 'song credits' } }
    const calls = response(({ action }) => (action === 'create' ? result.task : responseData))
    render(account())
    await select('Suno')
    click('Check balance')
    await screen.findByText('25')
    for (const invalid of ['   ', 'private\ntitle', 'token=PRIVATE', 'x'.repeat(501)]) {
      edit(invalid)
      expect(button('Review Suno request').disabled).toBe(true)
    }
    edit(' ' + text + ' ')
    expect(screen.getByText(/Actual charges may vary/)).toBeTruthy()
    fireEvent.click(screen.getByRole('checkbox', { name: 'Instrumental' }))
    const submit = button('Review Suno request')
    expect(submit.disabled).toBe(false)
    fireEvent.click(submit)
    fireEvent.click(submit)
    expect(calls.filter((v) => v.action === 'create')).toEqual([
      {
        provider: 'suno',
        action: 'create',
        session: 11,
        credits: 10,
        description: text,
        instrumental: false,
      },
    ])
    expect(screen.queryByDisplayValue(text)).toBeNull()
    await act(async () => result.resolve(responseData))
    edit()
    expect(button('Review Suno request').disabled).toBe(true)
    expect(screen.queryByText('25')).toBeNull()
    expect(calls).toHaveLength(3)
  })
  it('never retries an uncertain spend or restores a draft after a failed confirmation', async () => {
    const calls = response(({ action }) => {
      if (action === 'create') throw Error('PRIVATE_REPLY')
      return { ...connected, balance: { remaining: 30, unit: 'song credits' } }
    })
    render(account())
    await select('Suno')
    click('Check balance')
    await screen.findByText('30')
    edit()
    click('Review Suno request')
    await screen.findByText(/Creation was not confirmed/)
    expect(document.body.textContent).not.toContain('PRIVATE_REPLY')
    click('Check status')
    await screen.findByText('Connected')
    expect(calls.filter((v) => v.action === 'create')).toHaveLength(1)
    expect(screen.queryByDisplayValue(text)).toBeNull()
    expect(button('Review Suno request').disabled).toBe(true)
  })
})
it.each([true, false])(
  'uses the existing approved helper as an explicit alternate route only (portable %s)',
  async (portable) => {
    const calls = response()
    render(<PluginInstallers portable={portable} />)
    await screen.findByText('Creative tools ready')
    for (const [label, target] of [
      ['ElevenLabs', 'voice'],
      ['Meshy', 'mesh'],
    ]) {
      await select(label, 'Signed out')
      const pane = within(screen.getByRole('group', { name: label + ' account' }))
      fireEvent.click(pane.getByText(/Use an API key/))
      expect(pane.queryByRole('textbox')).toBeNull()
      expect(invoke).not.toHaveBeenCalledWith('desktop_tools', { target, inspect: false })
      click('Open ' + label + ' key helper')
      await waitFor(() => expect(invoke).toHaveBeenCalledWith('desktop_tools', { target, inspect: false }))
      await waitFor(() => expect(button('Check installed tools').disabled).toBe(false))
    }
    expect(calls.map((v) => v.action)).toEqual(['status', 'status'])
  },
)
it.each([{ disabled: true }, { tools: 'removed' }, { disabledRoutes: ['mesh'] }])(
  'keeps revoke available when launches are paused %#',
  async (kit) => {
    const calls = response(({ action }) => (action === 'disconnect' ? disconnected : connected), {
      ...kits,
      ...kit,
    })
    render(<PluginInstallers portable />)
    await select('Meshy')
    expect(screen.getByText(/Account access is paused/)).toBeTruthy()
    expect(screen.queryByText('Check balance')).toBeNull()
    fireEvent.click(screen.getByText(/Use an API key/))
    expect(button('Open Meshy key helper').disabled).toBe(true)
    click('Disconnect')
    await screen.findByText('Signed out')
    expect(screen.queryByText('Sign in with browser')).toBeNull()
    expect(calls.map((v) => v.action)).toEqual(['status', 'disconnect'])
  },
)
it('does not require the Python runtime for browser diagnostics', async () => {
  const calls = response(
    () => ({
      ...connected,
      capabilities: { balance: false, library: false, items: true, create: false, tools: [] },
    }),
    { ...kits, runtime: false },
  )
  render(<PluginInstallers portable />)
  await select('Meshy')
  expect(button('Show recent tasks').disabled).toBe(false)
  expect(screen.queryByText('Check balance')).toBeNull()
  fireEvent.click(screen.getByText(/Use an API key/))
  expect(button('Open Meshy key helper').disabled).toBe(true)
  expect(calls).toEqual([{ provider: 'meshy', action: 'status' }])
})
