// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { act, cleanup, render, fireEvent, screen, waitFor } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { ComposerUtilities } from '../src/ComposerUtilities'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  ipc.mockReset()
})

it('opens a page only on request and resets local script permission on edits', async () => {
  ipc.mockResolvedValue(undefined)
  render(<ComposerUtilities insert={vi.fn()} />)
  const address = screen.getByLabelText('Page address')
  expect(ipc).not.toHaveBeenCalled()
  fireEvent.change(address, { target: { value: 'http://localhost:4100/' } })
  fireEvent.click(screen.getByRole('checkbox'))
  fireEvent.change(screen.getByLabelText('Preview width'), {
    target: { value: '390' },
  })
  fireEvent.click(screen.getByText('Open preview'))
  await screen.findByText(/Preview opened/)
  expect(ipc).toHaveBeenCalledWith('open_browser', {
    address: 'http://localhost:4100/',
    width: 390,
    active: true,
  })
  fireEvent.change(address, {
    target: { value: 'https://docs.example.org/guide' },
  })
  expect(screen.queryByRole('checkbox')).toBeNull()
  fireEvent.click(screen.getByText('Open preview'))
  await waitFor(() =>
    expect(ipc).toHaveBeenLastCalledWith('open_browser', {
      address: 'https://docs.example.org/guide',
      width: 390,
      active: false,
    }),
  )
})
class Api {
  static available = vi.fn(async (_: unknown) => 'available')
  static instance: Api
  start = vi.fn()
  abort = vi.fn()
  local = false
  lang = ''
  get processLocally() {
    return this.local
  }
  set processLocally(v: boolean) {
    this.local = v
  }
  onresult = (_event: unknown) => {}
  constructor() {
    Api.instance = this
  }
}
it('manages the same Windows preview across viewport tests without page content or navigation', async () => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Windows NT 10.0')
  const page = {
    session: 'first',
    origin: 'http://localhost:4100',
    active: true,
    width: 1120,
    height: 750,
  }
  ipc.mockResolvedValueOnce(undefined).mockResolvedValueOnce(page)
  const insert = vi.fn()
  render(<ComposerUtilities insert={insert} />)
  fireEvent.change(screen.getByLabelText('Page address'), {
    target: { value: 'http://localhost:4100/work' },
  })
  fireEvent.click(screen.getByRole('checkbox'))
  fireEvent.click(screen.getByText('Open preview'))
  await screen.findByText(/1120 × 750 logical px/)
  expect(ipc).toHaveBeenLastCalledWith('browser_control', {
    action: 'attach',
    session: null,
    width: null,
  })
  fireEvent.change(screen.getByLabelText('Preview width'), {
    target: { value: '390' },
  })
  ipc.mockResolvedValueOnce({ ...page, width: 389 })
  fireEvent.click(screen.getByText('Apply width'))
  await screen.findByText(/389 × 750 logical px/)
  expect(ipc).toHaveBeenLastCalledWith('browser_control', {
    action: 'resize',
    session: 'first',
    width: 390,
  })
  for (const [label, action] of [
    ['Measure', 'measure'],
    ['Show preview', 'focus'],
    ['Reload', 'reload'],
    ['Close preview', 'close'],
  ]) {
    ipc.mockResolvedValueOnce(action === 'close' ? null : page)
    await act(async () => {
      fireEvent.click(screen.getByText(label))
    })
    expect(ipc).toHaveBeenLastCalledWith('browser_control', {
      action,
      session: 'first',
      width: null,
    })
  }
  expect(screen.queryByText('Reload')).toBeNull()
  expect((screen.getByRole('checkbox') as HTMLInputElement).checked).toBe(false)
  expect(insert).not.toHaveBeenCalled()
})

it('discards a stale preview handle and requires explicit reattachment', async () => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Windows NT 10.0')
  const page = {
    session: 'first',
    origin: 'https://docs.example.org',
    active: false,
    width: 390,
    height: 600,
  }
  ipc.mockResolvedValueOnce(page).mockRejectedValueOnce('private error')
  render(<ComposerUtilities insert={vi.fn()} />)
  expect(ipc).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Reconnect to preview'))
  fireEvent.click(await screen.findByText('Reload'))
  await screen.findByText(/Reconnect before/)
  expect(screen.queryByText('Reload')).toBeNull()
  expect(screen.queryByText(/private error/)).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(2)
})
it('keeps private, reserved and redirected addresses out of the native preview prompt', () => {
  render(<ComposerUtilities insert={vi.fn()} />)
  for (const value of [
    'http://localhost:18765/',
    'http://localhost:1010/',
    'http://localhost:8888/../x',
    'http://127.1:3000',
    'https://ipc.localhost',
    'https://user@example.com',
    'https://example.com/?q=test',
    'https://127.0.0.1',
    'file:///test',
  ]) {
    fireEvent.change(screen.getByLabelText('Page address'), {
      target: { value },
    })
    expect(screen.queryByRole('checkbox')).toBeNull()
    fireEvent.click(screen.getByText('Open preview'))
  }
  expect(ipc).not.toHaveBeenCalled()
})
it('checks only the chosen local language and stops on hide without inserting speech', async () => {
  vi.stubGlobal('SpeechRecognition', Api)
  const insert = vi.fn()
  render(<ComposerUtilities insert={insert} />)
  fireEvent.click(screen.getByText('Voice input'))
  const input = screen.getByLabelText('Installed speech language')
  fireEvent.change(input, { target: { value: 'not_a_locale' } })
  fireEvent.click(screen.getByText('Start dictation'))
  await screen.findByText(/Enter a language code/)
  fireEvent.change(input, { target: { value: 'fr-ca' } })
  fireEvent.click(screen.getByText('Start dictation'))
  await screen.findByText(/Listening on this device/)
  expect(Api.available).toHaveBeenLastCalledWith({
    langs: ['fr-CA'],
    processLocally: true,
  })
  expect(Api.instance.lang).toBe('fr-CA')
  vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
  fireEvent(document, new Event('visibilitychange'))
  expect(Api.instance.abort).toHaveBeenCalledOnce()
  act(() =>
    Api.instance.onresult({
      results: [{ isFinal: true, 0: { transcript: 'late' } }],
    }),
  )
  expect((screen.getByLabelText('Review transcript') as HTMLTextAreaElement).value).toBe('')
  expect(insert).not.toHaveBeenCalled()
  expect(ipc).not.toHaveBeenCalled()
})
it('never initiates remote transcription when local recognition is missing', async () => {
  const remote = vi.fn()
  vi.stubGlobal('SpeechRecognition', remote)
  render(<ComposerUtilities insert={vi.fn()} />)
  fireEvent.click(screen.getByText('Voice input'))
  expect(screen.getByText(/speech is unavailable/)).toBeTruthy()
  expect(remote).not.toHaveBeenCalled()
  expect(ipc).not.toHaveBeenCalled()
})
it('does not download a language pack or start an unavailable engine', async () => {
  vi.stubGlobal('SpeechRecognition', Api)
  Api.available.mockResolvedValueOnce('downloadable')
  render(<ComposerUtilities insert={vi.fn()} />)
  fireEvent.click(screen.getByText('Voice input'))
  fireEvent.click(screen.getByText('Start dictation'))
  await screen.findByText(/speech is unavailable/)
  expect(Api.available).toHaveBeenCalledWith({
    langs: [navigator.language],
    processLocally: true,
  })
  expect(ipc).not.toHaveBeenCalled()
})
it('requires reviewing the transcript and ignores late results after close', async () => {
  vi.stubGlobal('SpeechRecognition', Api)
  const insert = vi.fn()
  const view = render(<ComposerUtilities insert={insert} />)
  fireEvent.click(screen.getByText('Voice input'))
  fireEvent.click(screen.getByText('Start dictation'))
  await screen.findByText(/Listening on this device/)
  expect(Api.instance.processLocally).toBe(true)
  const result = { results: [{ isFinal: true, 0: { transcript: 'sample' } }] }
  act(() => Api.instance.onresult(result))
  expect(insert).not.toHaveBeenCalled()
  fireEvent.change(screen.getByLabelText('Review transcript'), {
    target: { value: 'reviewed' },
  })
  fireEvent.click(screen.getByText('Add to draft'))
  expect(insert).toHaveBeenCalledWith('reviewed')
  fireEvent.click(screen.getByText('Start dictation'))
  await screen.findByText(/Listening on this device/)
  view.unmount()
  expect(Api.instance.abort).toHaveBeenCalled()
  act(() => Api.instance.onresult(result))
  expect(insert).toHaveBeenCalledTimes(1)
  expect(ipc).not.toHaveBeenCalled()
})

it('offers installed speech options without disclosing unrelated system errors or starting a second capture', async () => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Windows NT 10.0')
  const message = 'Choose an installed Windows speech language. Available options include en-GB, en-US.'
  ipc.mockRejectedValueOnce(message).mockRejectedValueOnce('Private path C:\\local\\private')
  const insert = vi.fn()
  render(<ComposerUtilities insert={insert} />)
  fireEvent.click(screen.getByText('Voice input'))
  fireEvent.click(screen.getByText('Start Windows dictation'))
  await screen.findByText(message)
  expect(ipc).toHaveBeenCalledTimes(1)
  fireEvent.change(screen.getByLabelText('Installed speech language'), {target:{value:'en-GB'}})
  fireEvent.click(screen.getByText('Start Windows dictation'))
  await screen.findByText(/Check the installed Microsoft desktop speech language/)
  expect(screen.queryByText(/Private path/)).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(2)
  expect(insert).not.toHaveBeenCalled()
})

it('uses Windows speech only on request and requires a separate reviewed draft action', async () => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Windows NT 10.0')
  ipc.mockResolvedValueOnce(null).mockResolvedValueOnce('  Local phrase  ')
  const insert = vi.fn()
  render(<ComposerUtilities insert={insert} />)
  fireEvent.click(screen.getByText('Voice input'))
  expect(ipc).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Start Windows dictation'))
  await screen.findByText(/Stopped without/)
  expect(ipc).toHaveBeenCalledWith('windows_dictation', {
    language: navigator.language,
    session: expect.stringMatching(/^[a-f\d-]{36}$/),
  })
  expect(insert).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Start Windows dictation'))
  await screen.findByDisplayValue('Local phrase')
  expect(insert).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Add to draft'))
  expect(insert).toHaveBeenCalledExactlyOnceWith('Local phrase')
  expect(ipc).toHaveBeenCalledTimes(2)
})

it.each(['stop', 'hide', 'unmount'])(
  'cancels only the active Windows session on %s',
  async (action) => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Windows NT 10.0')
    let finish!: (text: string) => void
    const pending = new Promise<string>((resolve) => {
      finish = resolve
    })
    ipc.mockReturnValueOnce(pending).mockResolvedValue(undefined)
    const insert = vi.fn()
    const view = render(<ComposerUtilities insert={insert} />)
    fireEvent.click(screen.getByText('Voice input'))
    fireEvent.click(screen.getByText('Start Windows dictation'))
    const args = ipc.mock.calls[0][1] as { session: string }
    if (action === 'stop') fireEvent.click(screen.getByText('Stop listening'))
    else if (action === 'unmount') view.unmount()
    else {
      vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
      fireEvent(document, new Event('visibilitychange'))
    }
    expect(ipc).toHaveBeenLastCalledWith('stop_dictation', {
      session: args.session,
    })
    await act(async () => {
      finish('late response')
      await pending
    })
    expect(insert).not.toHaveBeenCalled()
    expect(screen.queryByDisplayValue('late response')).toBeNull()
    expect(ipc).toHaveBeenCalledTimes(2)
  },
)
