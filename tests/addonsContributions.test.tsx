// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { ChatTools } from '../src/Addons'
import { checklist } from '../src/boardMarkdown'
import sample from '../src/addons/contributions.example.json'

const ipc = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke: ipc }))
afterEach(() => {
  cleanup()
  ipc.mockReset()
})

const worker = { task: 'chosen', chat: 'c', branch: 'b', write: false }
async function select(id: string) {
  const source = sample.entries.find((row) => row.id === id)!
  const { title, kind } = source
  const selected = kind === 'role'
  const item = {
    ...sample,
    entries: [{ id, title, kind }],
    signer: 'publisher',
    digest: 'revision',
    enabled: true,
    grants: [],
    used: 0,
    limit: 3,
  }
  ipc
    .mockResolvedValueOnce({
      items: [item],
      worker: selected ? { role: 'researcher', number: 2, stamp: 'assigned' } : undefined,
    })
    .mockResolvedValueOnce({ ...source, variables: [id === 'headings' ? 'headings' : 'topic'] })
  const insert = vi.fn()
  render(
    <ChatTools
      project="example"
      permission={3}
      target={{ draftStamp: 1, insert, worker: selected ? worker : undefined }}
    />,
  )
  const picker = (await screen.findByLabelText('Extension drafts')) as HTMLSelectElement
  fireEvent.change(picker, { target: { value: picker.options[1].value } })
  await screen.findByLabelText('Extension draft preview')
  return insert
}

const fill = (name: string, value: string) =>
  fireEvent.change(screen.getByLabelText(name), { target: { value } })
const add = () => screen.getByRole('button', { name: 'Add to draft' }) as HTMLButtonElement
const propose = () =>
  fireEvent.click(screen.getByRole('button', { name: 'Check and preview proposal' }))
const operations = () => ipc.mock.calls.map(([, args]) => args.request.op)

it('reviews a scoped workflow, then adds only an unchecked, editable checklist to the draft', async () => {
  const insert = await select('pass')
  expect(screen.getByText('After terms, headings')).toBeTruthy()
  fill('topic', 'Guide')
  expect(add().disabled).toBe(true)
  const text =
    'Extension workflow · sample/pass · v1.0.0\nTitle · Editorial pass\nUntrusted suggestion for local review\n> Review Guide.\n\n- [ ] terms · Compare terms\n  > Suggested specialty · Terminology specialist (sample/language)\n- [ ] headings · List headings\n- [ ] notes · Combine evidence for review\n  > After terms, headings'
  ipc.mockResolvedValue({ text, checks: [], ready: true })
  propose()
  await waitFor(() => expect(add().disabled).toBe(false))
  expect(screen.getByLabelText('Extension draft preview').textContent).toBe(text)
  expect(insert).not.toHaveBeenCalled()
  fireEvent.click(add())
  await waitFor(() => expect(insert).toHaveBeenCalledWith(text))
  const tasks = checklist(insert.mock.calls[0][0])
  expect(tasks).toHaveLength(3)
  expect(tasks.every((t) => !t.checked && !t.id && !t.error)).toBe(true)
  expect(tasks[2].body).toBe('After terms, headings')
  expect(operations()).toEqual(['list', 'preview', 'propose', 'render'])
})

it('keeps failed recipe fields visible, clears stale checks and blocks credentials and unverified insertion', async () => {
  const insert = await select('headings')
  fill('headings', 'password=example')
  propose()
  expect(operations()).toEqual(['list', 'preview'])
  fill('headings', 'TODO\ntodo')
  const checks = sample.entries[1].contribution.checks!.map(({ title, field }, i) => ({
    title,
    field,
    passed: i === 2,
  }))
  ipc.mockResolvedValueOnce({ ready: false, text: null, checks })
  propose()
  await screen.findByText(/Resolve the flagged inputs/)
  expect(screen.getAllByText(/Needs attention/)).toHaveLength(2)
  expect(add().disabled).toBe(true)
  const good = {
    ready: true,
    text: 'Extension recipe · sample/headings · v1.0.0\n> One\n> Two',
    checks: checks.map((c) => ({ ...c, passed: true })),
  }
  fill('headings', 'One\nTwo')
  expect(screen.queryByText(/Resolve the flagged inputs/)).toBeNull()
  ipc.mockResolvedValueOnce(good)
  propose()
  await waitFor(() => expect(add().disabled).toBe(false))
  fill('headings', 'One\nThree')
  expect(add().disabled).toBe(true)
  expect(screen.queryByText(/Passed/)).toBeNull()
  expect(insert).not.toHaveBeenCalled()
  expect(operations()).toEqual(['list', 'preview', 'propose', 'propose'])
})

it('binds specialty review to the chosen assignment and refuses changed final text', async () => {
  const insert = await select('language')
  await screen.findByText(/For the selected researcher only/)
  fill('topic', 'Guide')
  const verified = {
    text: 'Extension role · sample/language · v1.0.0\nTitle · Terminology specialist · researcher 2\n> Check Guide',
    ready: true,
    checks: [],
  }
  ipc.mockResolvedValueOnce(verified).mockResolvedValueOnce({ ...verified, text: 'Changed' })
  propose()
  await waitFor(() => expect(add().disabled).toBe(false))
  fireEvent.click(add())
  await screen.findByText(/The draft or extension changed/)
  expect(insert).not.toHaveBeenCalled()
  expect(operations()).toEqual(['list', 'preview', 'propose', 'render'])
  for (const [, args] of ipc.mock.calls.slice(1)) {
    expect(args.request.recipient).toEqual({ ...worker, stamp: 'assigned' })
    expect(args.request.digest).toBe('revision')
  }
})
