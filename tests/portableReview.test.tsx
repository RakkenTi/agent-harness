// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'
import { reviewDiff } from '../src/PortableEdits'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
afterEach(() => {
  cleanup()
  invoke.mockReset()
})

const changes = [
  {
    path: 'readme.txt',
    before: { text: 'one\nunchanged\nthree\n' },
    after: { text: 'one\nunchanged\nfour\n' },
  },
  { path: 'new.jsonl', before: { text: null }, after: { text: '1\n2\n' } },
]
const review = { chat: 'edit', digest: 'batch', status: 'ready', changes }
const view = {
  project: 'project',
  chat: 'edit',
  projects: [{ id: 'project', folder: '/project' }],
  chats: [{ id: 'edit', project: 'project', title: 'Review' }],
  messages: [],
  older: false,
}
const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement
function click(name: string) {
  fireEvent.click(button(name))
}
async function open(edits = review) {
  invoke.mockResolvedValueOnce({ ...view, edits })
  render(<Portable />)
  fireEvent.click(await screen.findByRole('button', { name: /^(Review changes|Changes)$/ }))
}
function report(disk: string | null) {
  return {
    ...review,
    checkedAt: 1,
    files: [
      { path: 'readme.txt', disk, conflict: disk ? null : 'The file changed.' },
      { path: 'new.jsonl', disk: 'original', format: 'One JSON value per line' },
    ],
  }
}

it('shows bounded line changes including distant hunks, line endings and explicit removal', () => {
  const middle = 'line\n'.repeat(12)
  const diff = reviewDiff('old\n' + middle + 'end\n', 'new\n' + middle + 'end')
  expect(diff.added).toBe(2)
  expect(diff.removed).toBe(2)
  expect(diff.groups.filter((g) => g.mark === '@')).toHaveLength(2)
  expect(diff.groups.at(-1)?.text).toContain('no final newline')
  expect(reviewDiff('abc\r\n', 'abc\n').groups.find((g) => g.mark === '-')?.text).toContain('␍')
  expect(reviewDiff('abc\n', null)).toMatchObject({ added: 0, removed: 1 })
  expect(reviewDiff('x\n'.repeat(8000), 'y\n'.repeat(8000))).toMatchObject({
    added: 8000,
    removed: 8000,
    coarse: true,
  })
})

it('checks selected files without dispatching work, blocks stale apply, and allows a clean recheck', async () => {
  await open()
  expect(screen.getByText('Proposed diff · +1 −1 lines')).toBeTruthy()
  const lines = screen.getByLabelText('readme.txt line changes').textContent
  expect(lines).toContain('- three')
  expect(lines).toContain('+ four')
  expect(screen.getByText('Batch · 2 files · 1 new')).toBeTruthy()
  invoke.mockResolvedValueOnce(report(null)).mockResolvedValueOnce(report('original'))
  click('Check files now')
  await screen.findByText(/The file changed/)
  expect(screen.getByText(/Proposal check · One JSON value/)).toBeTruthy()
  expect(button('Apply reviewed changes…').disabled).toBe(true)
  expect(button('Discard proposals…').disabled).toBe(false)
  click('Check files now')
  await screen.findByText(/All reviewed file states match/)
  expect(button('Apply reviewed changes…').disabled).toBe(false)
  expect(invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    'portable_snapshot',
    'portable_verify_review',
    'portable_verify_review',
  ])
  expect(invoke).toHaveBeenLastCalledWith('portable_verify_review', {
    chat: 'edit',
    digest: 'batch',
    status: 'ready',
  })
})

it('loads a conflict comparison only on request and leaves apply blocked', async () => {
  await open()
  invoke
    .mockResolvedValueOnce(report(null))
    .mockResolvedValueOnce({ text: 'new disk text\n', baseline: 'changed' })
  click('Check files now')
  await screen.findByText(/The file changed/)
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'portable_file')).toBe(false)
  click('Compare disk contents')
  expect((await screen.findByLabelText('readme.txt external changes')).textContent).toContain(
    '+ new disk text',
  )
  expect(invoke).toHaveBeenLastCalledWith('portable_file', { chat: 'edit', path: 'readme.txt' })
  expect(button('Apply reviewed changes…').disabled).toBe(true)
})

it('preserves existing CRLF and checks actual UTF-8 bytes before staging a local edit', async () => {
  invoke
    .mockResolvedValueOnce(view)
    .mockResolvedValueOnce({ text: 'before\r\n', baseline: 'saved' })
    .mockResolvedValueOnce(false)
  render(<Portable />)
  fireEvent.click(await screen.findByRole('button', { name: 'Changes' }))
  fireEvent.change(screen.getByLabelText('Project file 1'), { target: { value: 'note.txt' } })
  click('Load file')
  const input = await screen.findByLabelText('Replacement')
  fireEvent.change(input, { target: { value: 'é'.repeat(9000) } })
  expect(button('Verify local changes').disabled).toBe(true)
  fireEvent.change(input, { target: { value: 'after\n' } })
  expect(screen.getByText(/7 \/ 16384 bytes · Preserving CRLF/)).toBeTruthy()
  click('Verify local changes')
  await waitFor(() =>
    expect(invoke).toHaveBeenLastCalledWith('portable_stage', {
      chat: 'edit',
      tasks: [expect.objectContaining({ content: 'after\r\n' })],
    }),
  )
})

it('reverses the diff before undo and rejects a stale or mismatched report', async () => {
  await open({ ...review, status: 'applied' })
  expect(screen.getByText('Undo · 2 files · 1 to remove')).toBeTruthy()
  expect(screen.getByText('Undo diff · +0 −2 lines')).toBeTruthy()
  const lines = screen.getByLabelText('readme.txt line changes').textContent
  expect(lines).toContain('+ three')
  expect(lines).toContain('- four')
  invoke.mockResolvedValueOnce(report('original'))
  click('Check files now')
  await screen.findByText(/The review changed/)
  expect(button('Undo latest batch…').disabled).toBe(true)
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'portable_decide')).toBe(false)
})

it('rechecks after a late external edit without replaying consent or showing external file contents', async () => {
  await open()
  invoke
    .mockRejectedValueOnce('External changes detected')
    .mockResolvedValueOnce(report(null))
    .mockResolvedValueOnce({ ...view, edits: review })
  click('Apply reviewed changes…')
  await waitFor(() => expect(button('Apply reviewed changes…').disabled).toBe(true))
  await screen.findByText(/The file changed/)
  expect(invoke.mock.calls.map(([cmd]) => cmd)).toEqual([
    'portable_snapshot',
    'portable_decide',
    'portable_verify_review',
    'portable_snapshot',
  ])
  expect(button('Apply reviewed changes…').disabled).toBe(true)
})
