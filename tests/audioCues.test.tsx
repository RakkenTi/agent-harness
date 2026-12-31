// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { AudioCues } from '../src/AudioCues'
import { readVoiceSnapshot } from '../src/creativeFeedback'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.resetAllMocks()
})

it('sends one explicit cue and stages only the selected feedback, without dialogue or audio', async () => {
  const stage = vi.fn()
  const revoke = vi.fn()
  vi.stubGlobal('URL', { createObjectURL: () => 'blob:local', revokeObjectURL: revoke })
  vi.mocked(invoke).mockResolvedValueOnce({
    status: 'saved',
    audio: btoa('ID3 fixture'),
    sha256: 'b'.repeat(64),
    reported: 0,
  })
  const view = render(<AudioCues full={false} stage={stage} />)
  fireEvent.click(screen.getByText('Voice and sound effects'))
  fireEvent.change(screen.getByLabelText('Audio cue'), { target: { value: 'Door closes' } })
  fireEvent.change(screen.getByLabelText('Seconds'), { target: { value: '1.5' } })
  expect(screen.getByText(/Estimated 60 credits/)).toBeDefined()
  expect(invoke).not.toHaveBeenCalled()
  const go = screen.getByText('Prepare and review cue')
  fireEvent.click(go)
  fireEvent.click(go)
  await screen.findByText('Estimated 60 · Reported 0 credits')
  expect(invoke).toHaveBeenCalledExactlyOnceWith('audio_take', {
    cue: { text: 'Door closes', voice: null, seconds: 1.5 },
  })
  expect(stage).not.toHaveBeenCalled()
  fireEvent.change(screen.getByLabelText('Audio feedback'), { target: { value: 'Less echo' } })
  fireEvent.click(screen.getByText('Request changes'))
  expect(stage.mock.calls[0][0].data).toContain('Less echo')
  expect(stage.mock.calls[0][0].data).not.toContain('Door closes')
  view.unmount()
  expect(revoke).toHaveBeenCalledWith('blob:local')
})

it('checks voice and duration locally and never retries after a cancelled or uncertain result', async () => {
  vi.mocked(invoke)
    .mockResolvedValueOnce({ status: 'cancelled' })
    .mockRejectedValueOnce('Check provider history')
  render(<AudioCues full={false} stage={vi.fn()} />)
  fireEvent.click(screen.getByText('Voice and sound effects'))
  fireEvent.change(screen.getByLabelText('Audio type'), { target: { value: 'voice' } })
  fireEvent.change(screen.getByLabelText('Audio cue'), { target: { value: 'Hello!' } })
  const go = screen.getByText('Prepare and review cue') as HTMLButtonElement
  expect(go.disabled).toBe(true)
  fireEvent.change(screen.getByLabelText('Voice ID'), { target: { value: 'test' } })
  expect(screen.getByText(/Estimated 6 credits/)).toBeDefined()
  fireEvent.click(go)
  await screen.findByText(/Cancelled before/)
  expect(invoke).toHaveBeenCalledTimes(1)
  fireEvent.click(go)
  await waitFor(() => expect(screen.getByText('Check provider history')).toBeDefined())
  expect(invoke).toHaveBeenCalledTimes(2)
  expect(invoke).toHaveBeenLastCalledWith('audio_take', {
    cue: { voice: 'test', seconds: null, text: 'Hello!' },
  })
})

it('loads a cast offline and passes only a deliberately selected voice and newly written cue', async () => {
  const session = {
    format: 'voice-studio/1',
    voices: [{ id: 'test123', name: 'Alex' }],
    cast: [{ role: 'Captain', voice: 'test123' }],
    cues: [{ text: 'secret dialogue' }],
  }
  const raw = new TextEncoder().encode(JSON.stringify(session))
  const file = { size: raw.length, arrayBuffer: async () => raw.buffer }
  render(<AudioCues full={false} stage={vi.fn()} />)
  fireEvent.click(screen.getByText('Voice and sound effects'))
  fireEvent.change(screen.getByLabelText('Voice or balance snapshot'), { target: { files: [file] } })
  await screen.findByText('Captain · Alex')
  expect(screen.queryByText('secret dialogue')).toBeNull()
  expect((screen.getByLabelText('Voice ID') as HTMLInputElement).value).toBe('')
  expect(invoke).not.toHaveBeenCalled()
  fireEvent.change(screen.getByLabelText('Character or voice'), { target: { value: 'test123' } })
  fireEvent.change(screen.getByLabelText('Audio cue'), { target: { value: 'New line' } })
  vi.mocked(invoke).mockResolvedValueOnce({ status: 'cancelled' })
  fireEvent.click(screen.getByText('Prepare and review cue'))
  await screen.findByText(/Cancelled before/)
  expect(invoke).toHaveBeenCalledExactlyOnceWith('audio_take', {
    cue: { voice: 'test123', seconds: null, text: 'New line' },
  })
  for (const cast of [[...session.cast, ...session.cast], [{ role: 'Test', voice: 'unknown' }]])
    expect(() => readVoiceSnapshot(JSON.stringify({ ...session, cast }))).toThrow()
  expect(() => readVoiceSnapshot('{"character_limit":5,"character_limit":10,"character_count":2}')).toThrow()
  expect(readVoiceSnapshot('{"character_limit":5,"character_count":2}')).toBe(3)
})

it('keeps separate take drafts and time pins, pauses hidden playback and filters private comments', async () => {
  const stage = vi.fn()
  let serial = 0
  vi.stubGlobal('URL', { createObjectURL: () => 'blob:' + ++serial, revokeObjectURL: vi.fn() })
  for (const id of ['b', 'c']) vi.mocked(invoke).mockResolvedValueOnce({
    status: 'saved', audio: btoa('ID3 fixture'), sha256: id.repeat(64), reported: 23,
  })
  render(<AudioCues full={false} stage={stage} />)
  fireEvent.click(screen.getByText('Voice and sound effects'))
  fireEvent.change(screen.getByLabelText('Audio cue'), { target: { value: 'Crowd' } })
  fireEvent.click(screen.getByText('Prepare and review cue'))
  const player = await screen.findByLabelText('Review take') as HTMLAudioElement
  player.currentTime = 1.202
  Object.defineProperty(player, 'paused', { value: false })
  player.pause = vi.fn()
  fireEvent(window, new Event('pagehide'))
  expect(player.pause).toHaveBeenCalledOnce()
  fireEvent.click(screen.getByText('Pin feedback at playhead'))
  fireEvent.change(screen.getByLabelText('Audio feedback'), { target: { value: 'Too loud' } })
  fireEvent.click(screen.getByText('Review another take'))
  await screen.findByText(/cccccccc/)
  expect((screen.getByLabelText('Audio feedback') as HTMLInputElement).value).toBe('')
  fireEvent.change(screen.getByLabelText('Audio feedback'), { target: { value: 'authorization: synthetic' } })
  fireEvent.click(screen.getByText('Request changes'))
  expect(stage).not.toHaveBeenCalled()
  fireEvent.change(screen.getByLabelText('Recent audio takes'), { target: { value: '1' } })
  expect((screen.getByLabelText('Audio feedback') as HTMLInputElement).value).toBe('Too loud')
  expect(screen.getByText('Remove pin at 1.202 s')).toBeDefined()
  fireEvent.click(screen.getByText('Request changes'))
  expect(JSON.parse(stage.mock.calls[0][0].data)).toEqual({
    kind: 'audio review', sha256: 'b'.repeat(64), decision: 'Request changes', note: 'Too loud', atMs: 1202,
  })
  expect(invoke).toHaveBeenCalledTimes(2)
})
