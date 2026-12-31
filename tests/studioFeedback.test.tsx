// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, render, fireEvent, screen, waitFor } from '@testing-library/react'
import { readFeedback } from '../src/StudioFeedback'
import { Composer } from '../src/Composer'
import { emptyDraft } from '../src/model'
import { messageWorker } from '../src/composerState'
afterEach(() => { cleanup(); vi.unstubAllEnvs() })
const first = {
  scene: 'Gallery',
  target: 'Left',
  frame: 4,
  text: 'Fix highlight',
  sha256: 'f'.repeat(64),
  command: '/revoke',
  grant: true,
}
const encoded = (notes: unknown[]) => JSON.stringify({ format: 'agent-feedback/1', notes })
it('keeps only supported references, rejects incomplete coordinates and bad hashes', () => {
  const view = { yaw: -0.2, pitch: 0.1, zoom: 1, edges: false, light: 0.3 }
  const note = readFeedback(encoded([{ ...first, view }]))[0]
  expect(JSON.parse(note.data)).toEqual({
    scene: first.scene,
    target: first.target,
    frame: 4,
    text: first.text,
    sha256: first.sha256,
    view,
  })
  for (const change of [
    { x: 0.3 },
    { sha256: 'bad' },
    { frame: 2.3 },
    { time: -1 },
    { x: 1.1, y: 0.2 },
    { text: '\u202eincorrect' },
    { text: '' },
  ]) {
    expect(() => readFeedback(encoded([{ ...first, ...change }]))).toThrow()
  }
  expect(() => readFeedback(encoded(Array(301).fill(first)))).toThrow()
})
it('adds only selected notes to the unsent draft, retaining the recipient and no model calls', async () => {
  vi.stubEnv('VITE_OFFLINE_WORKSPACE', '')
  const send = vi.fn(),
    onDraft = vi.fn(),
    attach = vi.fn()
  const draft = messageWorker({ ...emptyDraft(), text: 'Review only' }, true, 3, 'abcdef01234')
  render(
    <Composer
      draft={draft}
      send={send}
      onDraft={onDraft}
      command={vi.fn()}
      report={vi.fn()}
      choices={[]}
      busy
      trusted
      stop={vi.fn()}
      attach={attach}
    />,
  )
  fireEvent.click(screen.getByRole('button', { name: 'Attach or reference' }))
  fireEvent.click(screen.getByText('Review Studio feedback'))
  const source = encoded([first, { name: 'Private', text: 'Unrelated correction' }])
  fireEvent.change(screen.getByLabelText('Studio export'), {
    target: { files: [{ name: 'feedback.json', size: source.length, text: async () => source }] },
  })
  await screen.findByText('Add to draft (0)')
  fireEvent.change(screen.getByLabelText('Search assets and notes'), {
    target: { value: 'Gallery' },
  })
  fireEvent.click(screen.getByText('Select visible (1)'))
  fireEvent.click(screen.getByText('Add to draft (1)'))
  await waitFor(() =>
    expect((screen.getByLabelText('Message') as HTMLTextAreaElement).value).toContain(
      'Fix highlight',
    ),
  )
  const d = onDraft.mock.calls.at(-1)![0]
  expect(d.text.startsWith('Review only')).toBe(true)
  expect(d.text).not.toMatch(/Unrelated|revoke/)
  expect(d.options.target).toBe('abcdef01234')
  expect(send).not.toHaveBeenCalled()
  expect(attach).not.toHaveBeenCalled()
})
