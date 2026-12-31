// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { webcrypto, createHash } from 'node:crypto'
import { File } from 'node:buffer'
import { crc32, deflateSync } from 'node:zlib'
import { StudioFeedback } from '../src/StudioFeedback'
import { PortableExtras } from '../src/PortableExtras'
import { Composer } from '../src/Composer'
import { emptyDraft } from '../src/model'
import { messageWorker } from '../src/composerState'
import { readLocalAsset } from '../src/LocalAssetReview'
import { invoke } from '@tauri-apps/api/core'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
beforeEach(() => {
  vi.stubGlobal('crypto', webcrypto)
  vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {})
})
afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  vi.unstubAllEnvs()
  vi.clearAllMocks()
})

const hash = (bytes: Buffer) => createHash('sha256').update(bytes).digest('hex')
function png(red: number) {
  function chunk(name: string, data: Buffer) {
    const body = Buffer.concat([Buffer.from(name), data])
    const out = Buffer.alloc(body.length + 8)
    out.writeUInt32BE(data.length)
    body.copy(out, 4)
    out.writeUInt32BE(crc32(body), out.length - 4)
    return out
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(1, 0)
  header.writeUInt32BE(1, 4)
  header.set([8, 2], 8)
  return Buffer.concat([
    Buffer.from('89504e470d0a1a0a', 'hex'),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(Buffer.from([0, red, 10, 20]))),
    chunk('IEND', Buffer.alloc(0)),
  ])
}
function wav(seconds: number) {
  const n = 8000 * seconds
  const b = Buffer.alloc(44 + n, 128)
  b.write('RIFF')
  b.writeUInt32LE(b.length - 8, 4)
  b.write('WAVEfmt ', 8)
  b.writeUInt32LE(16, 16)
  b.writeUInt16LE(1, 20)
  b.writeUInt16LE(1, 22)
  b.writeUInt32LE(8000, 24)
  b.writeUInt32LE(8000, 28)
  b.writeUInt16LE(1, 32)
  b.writeUInt16LE(8, 34)
  b.write('data', 36)
  b.writeUInt32LE(n, 40)
  return b
}
function file(bytes: Buffer, name: string, type = '') {
  return new File([bytes], name, { type }) as unknown as globalThis.File
}
function pick(...files: globalThis.File[]) {
  fireEvent.change(screen.getByLabelText('Local media for review'), { target: { files } })
}
async function importNotes(notes: object[]) {
  const data = Buffer.from(JSON.stringify({ format: 'agent-feedback/1', notes }))
  fireEvent.change(screen.getByLabelText('Studio export'), {
    target: { files: [file(data, 'review.json')] },
  })
  await screen.findByText('Add to draft (0)')
}

it('matches imported markers only by digest, wipes between two local files and stages selected references without bytes', async () => {
  const insert = vi.fn()
  render(<StudioFeedback recipient="the draft" onAdd={insert} />)
  const a = png(30),
    b = png(90)
  await importNotes([
    { name: 'renamed.png', sha256: hash(a), x: 0.2, y: 0.4, text: 'Old point' },
    { name: 'same.png', sha256: 'a'.repeat(64), text: 'Wrong hash' },
  ])
  fireEvent.click(screen.getByText('Preview or compare local media'))
  pick(file(a, 'same.png'), file(b, 'same.png'))
  const panel = await screen.findByRole('region', { name: 'Local media review' })
  expect(within(panel).queryByText('Wrong hash')).toBeNull()
  fireEvent.click(within(panel).getByText('Old point'))
  expect(panel.querySelector<HTMLElement>('.asset-marker')?.style.left).toBe('20%')
  fireEvent.click(screen.getByText('Compare with slider'))
  fireEvent.change(screen.getByLabelText('Image split'), { target: { value: '30' } })
  expect(screen.getByAltText('A overlay').style.clipPath).toContain('70%')
  fireEvent.click(screen.getAllByText('Mark point')[1])
  fireEvent.change(screen.getByLabelText('X %'), { target: { value: '65' } })
  fireEvent.change(screen.getByRole('textbox', { name: 'Note for B · same.png' }), {
    target: { value: 'Compare edge' },
  })
  expect((screen.getByText('Close media') as HTMLButtonElement).disabled).toBe(true)
  fireEvent.click(screen.getByText('Stage note'))
  await screen.findByText('Select visible (3)')
  expect(insert).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Close media'))
  fireEvent.click(screen.getByText('Compare edge'))
  fireEvent.click(screen.getByText('Add to draft (1)'))
  const body = insert.mock.calls[0][0]
  expect(body).toContain(hash(b))
  expect(body).toContain('"x":0.65')
  expect(body).not.toContain(hash(a))
  expect(body).not.toMatch(/base64|data:image|Old point|Wrong hash/)
  expect(invoke).not.toHaveBeenCalled()
})

it('links explicit seeks, clamps the shorter clip, preserves draft timestamps, and supports retargeting', async () => {
  const add = vi.fn()
  render(<StudioFeedback recipient="this draft" onAdd={add} />)
  const a = wav(3),
    b = wav(1)
  await importNotes([{ name: 'x.wav', sha256: hash(a), time: 1.25, text: 'Start' }])
  fireEvent.click(screen.getByText('Preview or compare local media'))
  pick(file(a, 'a.wav'), file(b, 'b.wav'))
  const panel = await screen.findByRole('region', { name: 'Local media review' })
  const [left, right] = Array.from(panel.querySelectorAll('audio'))
  for (const [el, duration] of [
    [left, 3],
    [right, 1],
  ] as const) {
    Object.defineProperty(el, 'duration', { value: duration })
    fireEvent.loadedMetadata(el)
  }
  await waitFor(() => expect(screen.getAllByText(/Waveform unavailable/)).toHaveLength(2))
  fireEvent.click(within(panel).getByText('Start'))
  expect(left.currentTime).toBe(1.25)
  expect(right.currentTime).toBe(1)
  fireEvent.click(screen.getByText('Note at 0:01.250'))
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'First mark' } })
  fireEvent.change(screen.getByLabelText('Seek B · b.wav'), { target: { value: '.4' } })
  expect(left.currentTime).toBe(0.4)
  fireEvent.click(screen.getByText('Return to note'))
  expect(left.currentTime).toBe(1.25)
  fireEvent.change(screen.getByLabelText('Seek B · b.wav'), { target: { value: '.5' } })
  fireEvent.click(screen.getByText('Stage note'))
  await screen.findByText('Select visible (2)')
  fireEvent.click(screen.getByLabelText(/Link timeline/))
  fireEvent.click(screen.getAllByText('Note at 0:00.500')[0])
  fireEvent.change(screen.getByLabelText('Seek A · a.wav'), { target: { value: '2.45' } })
  expect(right.currentTime).toBe(0.5)
  fireEvent.click(screen.getByText('Use current time'))
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'New time' } })
  fireEvent.click(screen.getByText('Stage note'))
  await screen.findByText('Select visible (3)')
  fireEvent.click(screen.getByText('Close media'))
  fireEvent.click(screen.getByText('First mark'))
  fireEvent.click(screen.getByText('New time'))
  fireEvent.click(screen.getByText('Add to draft (2)'))
  const rows = add.mock.calls[0][0]
    .split('\n')
    .slice(1)
    .map((line: string) => JSON.parse(line))
  expect(rows.map((r: { time: number }) => r.time)).toEqual([1.25, 2.45])
  expect(invoke).not.toHaveBeenCalled()
})

it('provides unsent local review directly in the portable composer', async () => {
  HTMLDialogElement.prototype.showModal = function () {
    this.open = true
  }
  HTMLDialogElement.prototype.close = function () {
    this.open = false
  }
  const append = vi.fn()
  render(<PortableExtras draft="Existing request" append={append} />)
  fireEvent.click(screen.getByRole('button', { name: 'Local tools and feedback' }))
  fireEvent.click(screen.getByText('Preview or compare local media'))
  pick(file(png(1), 'draft.png'))
  fireEvent.click(await screen.findByText('Add note'))
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'Try brighter' } })
  fireEvent.click(screen.getByText('Stage note'))
  fireEvent.click(await screen.findByText('Select visible (1)'))
  fireEvent.click(screen.getByText('Add to draft (1)'))
  expect(append.mock.calls[0][0]).toMatch(/^Existing request[\s\S]+Try brighter/)
  expect(invoke).not.toHaveBeenCalled()
})

it('leaves only the selected local note in the Windows worker draft, without attaching the source', async () => {
  vi.stubEnv('VITE_OFFLINE_WORKSPACE', '')
  const send = vi.fn(),
    attach = vi.fn(),
    onDraft = vi.fn()
  const draft = messageWorker({ ...emptyDraft(), text: 'Revise' }, true, 3, 'abcdef01234')
  render(
    <Composer
      draft={draft}
      send={send}
      onDraft={onDraft}
      attach={attach}
      command={vi.fn()}
      report={vi.fn()}
      choices={[]}
      busy
      trusted
      stop={vi.fn()}
    />,
  )
  fireEvent.click(screen.getByRole('button', { name: 'Attach or reference' }))
  fireEvent.click(screen.getByText('Review Studio feedback'))
  fireEvent.click(screen.getByText('Preview or compare local media'))
  const image = png(23)
  pick(file(image, 'draft.png'))
  fireEvent.click(await screen.findByText('Add note'))
  fireEvent.change(screen.getByLabelText('Note for Selected · draft.png'), {
    target: { value: 'Improve contrast' },
  })
  fireEvent.click(screen.getByText('Stage note'))
  fireEvent.click(await screen.findByText('Select visible (1)'))
  fireEvent.click(screen.getByText('Add to draft (1)'))
  await waitFor(() => expect(onDraft.mock.calls.at(-1)?.[0].text).toContain('Improve contrast'))
  const result = onDraft.mock.calls.at(-1)![0]
  expect(result.options.target).toBe('abcdef01234')
  expect(result.text).toContain(hash(image))
  expect(result.text).not.toContain('base64')
  expect(attach).not.toHaveBeenCalled()
  expect(send).not.toHaveBeenCalled()
  expect(invoke).not.toHaveBeenCalled()
})

it('rejects SVG, incorrect media headers, oversized pictures and excessive input before reading', async () => {
  const image = png(90)
  const huge = Buffer.from(image)
  huge.writeUInt32BE(8193, 16)
  for (const invalid of [
    file(image, 'x.svg'),
    file(image, 'x.png', 'text/html'),
    file(huge, 'x.png'),
    file(Buffer.alloc(48), 'x.webm'),
    file(Buffer.from('<svg></svg>'.repeat(8)), 'test.png'),
  ])
    await expect(readLocalAsset(invalid)).rejects.toThrow()
  const arrayBuffer = vi.fn()
  await expect(
    readLocalAsset({
      name: 'x.png',
      size: 12 * 1024 * 1024 + 1,
      arrayBuffer,
    } as unknown as globalThis.File),
  ).rejects.toThrow()
  expect(arrayBuffer).not.toHaveBeenCalled()
})
