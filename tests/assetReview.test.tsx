// @vitest-environment jsdom
import React from 'react'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import type { Context } from '../src/App'
import { AssetReview } from '../src/AssetReview'
import { annotation, clock, peaks, readNote, waveform } from '../src/assetReviewData'
import type { RecordRow } from '../src/model'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => {
  cleanup()
  localStorage.clear()
  vi.resetAllMocks()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const source = {
  name: 'frames/demo.png',
  origin: 'File frames/demo.png',
  digest: 'a'.repeat(64),
  url: 'data:image/png;base64,AA==',
}
const before = {
  ...source,
  origin: 'Earlier version',
  digest: 'b'.repeat(64),
  url: 'data:image/png;base64,AQ==',
}
function context(comments: RecordRow[] = [], artifacts: RecordRow[] = []) {
  return {
    project: { id: 'project', permission: 3 },
    scope: { project: 'project', chat: 'chat' },
    state: { comments, artifacts },
    insert: vi.fn(),
    act: vi.fn(async (command) => ({ comment: { ...command, project: 'project', id: 'saved' } })),
  } as unknown as Context
}

it('persists point annotations through the redacted journal and prepares only selected notes in a draft', async () => {
  const comments = [
    {
      ...annotation(before.digest, { point: { x: 20, y: 10 } }, 'Old highlight'),
      project: 'project',
      id: 'prior',
    },
  ]
  const ctx = context(comments)
  const view = render(<AssetReview source={source} before={before} ctx={ctx} />)
  expect(screen.getAllByRole('img')).toHaveLength(2)
  fireEvent.click(screen.getAllByRole('button', { name: 'Mark point' })[1])
  fireEvent.change(screen.getByLabelText('X %'), { target: { value: '75' } })
  fireEvent.change(screen.getByLabelText('Y %'), { target: { value: '5' } })
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'Soften this corner' } })
  fireEvent.click(screen.getByText('Save note'))
  await screen.findByText('Soften this corner')
  const note = vi.mocked(ctx.act).mock.calls[0][0]
  expect(note).toEqual(annotation(source.digest, { point: { x: 75, y: 5 } }, 'Soften this corner'))
  view.unmount()
  const reopened = context([...comments, { ...note, project: 'project', id: 'saved' }])
  const second = render(<AssetReview source={source} before={before} ctx={reopened} />)
  fireEvent.click(screen.getByText('Soften this corner'))
  expect(document.querySelector<HTMLElement>('.asset-marker')?.style.left).toBe('75%')
  fireEvent.click(screen.getByText('Prepare feedback · 2'))
  expect(screen.getByText(/Feedback on/, { selector: 'pre' }).textContent).toContain('Old highlight')
  fireEvent.click(screen.getByLabelText('Include Old highlight'))
  expect(reopened.insert).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Add to chat draft'))
  const draft = vi.mocked(reopened.insert).mock.calls[0][0]
  expect(draft).toContain(source.digest)
  expect(draft).toContain('X 75% · Y 5% — Soften this corner')
  expect(draft).not.toContain('Old highlight')
  expect(reopened.act).not.toHaveBeenCalled()
  expect(invoke).not.toHaveBeenCalled()
  second.unmount()
  render(<AssetReview source={source} before={before} ctx={reopened} />)
  expect((screen.getByLabelText('Include Old highlight') as HTMLInputElement).checked).toBe(false)
  expect(screen.getByText('Prepare feedback · 1')).toBeTruthy()
  expect(JSON.stringify(localStorage)).not.toContain('Old highlight')
})

it('requests only selected same-project media, drops stale replies and rejects external URLs', async () => {
  const other = {
    project: 'project',
    id: 'available',
    mime: 'image/png',
    label: 'prev.png',
    digest: before.digest,
  }
  const ctx = context(
    [],
    [
      other,
      { ...other, id: 'private', project: 'other' },
      { ...other, id: 'expired', expired: true },
      { ...other, id: 'same', digest: source.digest },
    ],
  )
  let complete!: (value: string) => void
  vi.mocked(invoke)
    .mockReturnValueOnce(
      new Promise<string>((resolve) => {
        complete = resolve
      }),
    )
    .mockResolvedValueOnce('https://example.invalid/forbidden.png')
    .mockResolvedValueOnce(before.url)
  const view = render(<AssetReview source={source} ctx={ctx} />)
  expect(screen.getAllByRole('option')).toHaveLength(2)
  const select = screen.getByRole('combobox')
  fireEvent.change(select, { target: { value: 'available' } })
  expect(invoke).toHaveBeenCalledWith('media', {
    project: 'project',
    chip: expect.objectContaining({ digest: before.digest, id: 'available', type: 'attachment' }),
  })
  fireEvent.change(select, { target: { value: '' } })
  await act(async () => complete(before.url))
  expect(screen.getAllByRole('img')).toHaveLength(1)
  fireEvent.change(select, { target: { value: 'available' } })
  await screen.findByRole('alert')
  expect(document.querySelector('img[src^=https]')).toBeNull()
  fireEvent.change(select, { target: { value: '' } })
  fireEvent.change(select, { target: { value: 'available' } })
  await waitFor(() => expect(screen.getAllByRole('img')).toHaveLength(2))
  view.rerender(<AssetReview ctx={context()} source={{ ...source, url: 'file:///not-a-preview' }} />)
  expect(screen.queryByRole('img')).toBeNull()
})

it.each(['audio/wav', 'video/mp4'])(
  'seeks decoded %s, stores exact time and pauses hidden playback',
  async (mime) => {
    const mockPause = vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {})
    const values = new Float32Array([0, 0.5, -1, 0.25])
    vi.stubGlobal(
      'OfflineAudioContext',
      class {
        decodeAudioData = async () => ({ length: 4, numberOfChannels: 1, getChannelData: () => values })
      },
    )
    const ctx = context()
    const view = render(
      <details open>
        <summary>Files</summary>
        <AssetReview ctx={ctx} source={{ ...source, url: 'data:' + mime + ';base64,AA==' }} />
      </details>,
    )
    const el = view.container.querySelector<HTMLMediaElement>('audio,video')!
    Object.defineProperties(el, { duration: { value: 3 }, paused: { value: false } })
    fireEvent.loadedMetadata(el)
    await screen.findByRole('img', { name: 'Audio waveform' })
    fireEvent.change(screen.getByRole('slider'), { target: { value: '1.245' } })
    expect(el.currentTime).toBe(1.245)
    fireEvent.click(screen.getByText('Note at 0:01.245'))
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'Check transition' } })
    fireEvent.click(screen.getByText('Save note'))
    await screen.findByText('Check transition')
    expect(ctx.act).toHaveBeenCalledWith(annotation(source.digest, { time: 1.245 }, 'Check transition'))
    mockPause.mockClear()
    const details = view.container.querySelector('details')!
    details.open = false
    fireEvent(details, new Event('toggle'))
    expect(mockPause).toHaveBeenCalled()
    mockPause.mockClear()
    view.unmount()
    expect(mockPause).toHaveBeenCalled()
  },
)

it('preserves a failed note for retry and never dispatches worker feedback', async () => {
  const ctx = context()
  vi.mocked(ctx.act).mockRejectedValueOnce(new Error('Permission changed'))
  render(<AssetReview ctx={ctx} source={source} />)
  fireEvent.click(screen.getByText('Add note'))
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'Adjust lighting' } })
  fireEvent.click(screen.getByText('Save note'))
  expect((await screen.findByRole('alert')).textContent).toContain('Permission changed')
  expect((screen.getByRole('textbox') as HTMLTextAreaElement).value).toBe('Adjust lighting')
  expect(ctx.insert).not.toHaveBeenCalled()
  expect(screen.queryByText(/Prepare feedback/)).toBeNull()
})

it('uses both channels, keeps silence silent, and ignores malformed or foreign notes', async () => {
  expect(
    peaks(
      {
        length: 4,
        numberOfChannels: 2,
        getChannelData: (i) => new Float32Array([0, 0, i ? -0.75 : 0.5, 0]),
      },
      2,
    ),
  ).toEqual([0, 0.75])
  expect(clock(59.9999)).toEqual('1:00.000')
  await expect(waveform(source.url, 301)).rejects.toThrow()
  const row = { ...annotation(source.digest, { time: 20 }, 'hello'), id: 'a', project: 'other' }
  expect(readNote(row, 'project', source.digest)).toEqual([])
  expect(
    readNote({ ...row, project: 'project', revision: 'asset-v1:{"time":-1}' }, 'project', source.digest),
  ).toEqual([])
})
