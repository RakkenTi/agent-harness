// @vitest-environment jsdom
import { afterEach, it, expect, vi } from 'vitest'
import { render, cleanup, fireEvent, screen } from '@testing-library/react'
import { PortableExtras } from '../src/PortableExtras'
const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
afterEach(() => {
  cleanup()
  invoke.mockReset()
})
HTMLDialogElement.prototype.showModal = function () {
  this.open = true
}
HTMLDialogElement.prototype.close = function () {
  this.open = false
}
it('appends only reviewed notes, preserves the draft and does not open tools without a project', async () => {
  const append = vi.fn()
  render(<PortableExtras draft="In progress" append={append} />)
  fireEvent.click(screen.getByRole('button', { name: 'Local tools and feedback' }))
  expect(screen.queryByText('Granted tools')).toBeNull()
  const data = JSON.stringify({
    format: 'agent-feedback/1',
    notes: [{ name: 'take', time: 1.24, text: 'Reduce echo' }],
  })
  fireEvent.change(screen.getByLabelText('Studio export'), {
    target: { files: [{ name: 'test.json', size: data.length, text: async () => data }] },
  })
  fireEvent.click(await screen.findByText('Select visible (1)'))
  fireEvent.click(screen.getByText('Add to draft (1)'))
  expect(append.mock.calls[0][0]).toMatch(/^In progress[\s\S]*Reduce echo/)
  expect(invoke).not.toHaveBeenCalled()
})
it('only discovers local tools when the user requests them', async () => {
  invoke.mockResolvedValue({ items: [] })
  render(<PortableExtras project="p" draft="" append={vi.fn()} />)
  fireEvent.click(screen.getByRole('button', { name: 'Local tools and feedback' }))
  expect(invoke).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Granted tools'))
  await screen.findByText(/No granted tools/)
  expect(invoke).toHaveBeenCalledExactlyOnceWith('addons', {
    request: { project: 'p', op: 'list', permission: undefined, composer: true },
  })
})

it('loads only the requested project library and inserts an unsent prompt', async () => {
  const append = vi.fn()
  const item = {
    id: 'x',
    title: 'Summarize',
    digest: 'v',
    kind: 'prompt',
    variables: ['topic'],
    body: 'Summarize {{topic}}',
    scope: 'project',
  }
  invoke
    .mockResolvedValueOnce({ items: [item], canShare: true, canScope: true })
    .mockResolvedValueOnce({ text: 'Summarize filing' })
  render(<PortableExtras project="p" chat="c" draft="Before" append={append} />)
  fireEvent.click(screen.getByRole('button', { name: 'Local tools and feedback' }))
  expect(invoke).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Skills and prompts'))
  fireEvent.click(await screen.findByText('Summarize'))
  fireEvent.change(screen.getByLabelText(/topic/), { target: { value: 'filing' } })
  fireEvent.click(screen.getByText('Add to draft'))
  await vi.waitFor(() => expect(append).toHaveBeenCalledWith('Before\n\nSummarize filing'))
  expect(invoke.mock.calls).toEqual([
    ['portable_library', { request: { op: 'list', project: 'p', chat: 'c' } }],
    [
      'portable_library',
      {
        request: {
          op: 'render',
          project: 'p',
          chat: 'c',
          id: 'x',
          digest: 'v',
          values: { topic: 'filing' },
        },
      },
    ],
  ])
})
it('shows confirmed worker inclusions separately from an enabled skill', async () => {
  const item = {
    id: 'x',
    title: 'Naming',
    digest: 'v',
    kind: 'skill',
    variables: [],
    body: 'Name files clearly.',
    scope: 'chat',
    shared: 1,
  }
  invoke.mockResolvedValueOnce({
    items: [item],
    canShare: true,
    canScope: true,
    receipts: [
      { id: 'r1', worker: 2, at: 123, entries: [{ id: 'x', digest: 'previous', revision: 3 }] },
      { id: 'r2', worker: 3, at: 321, entries: [{ id: 'y', digest: 'v', revision: 5 }] },
    ],
  })
  render(<PortableExtras project="p" chat="c" draft="" append={vi.fn()} />)
  fireEvent.click(screen.getByRole('button', { name: 'Local tools and feedback' }))
  fireEvent.click(screen.getByText('Skills and prompts'))
  fireEvent.click(await screen.findByText('Naming'))
  expect(screen.getByText('Stop sharing')).toBeTruthy()
  expect(screen.getByText(/Worker 2 · Revision 3/)).toBeTruthy()
  expect(screen.queryByText(/Worker 3/)).toBeNull()
})

it('copies the draft on request, saves a scoped template and requires confirmation before removing its edited revision', async () => {
  const append = vi.fn()
  const draft = 'Review {{topic}}'
  const fields = { title: 'Review', kind: 'prompt', scope: 'chat', body: draft }
  const saved = { ...fields, id: 'local', digest: 'one', variables: ['topic'] }
  const revised = { ...saved, body: 'Improve {{topic}}', digest: 'two' }
  invoke
    .mockResolvedValueOnce({ items: [], canShare: true, canScope: true })
    .mockResolvedValueOnce(saved)
    .mockResolvedValueOnce(revised)
    .mockResolvedValueOnce(null)
  render(<PortableExtras project="folder" chat="this" draft={draft} append={append} />)
  const click = async (name: string) => fireEvent.click(await screen.findByRole('button', { name }))
  await click('Local tools and feedback')
  await click('Skills and prompts')
  await click('New prompt')
  expect((screen.getByLabelText('Template') as HTMLTextAreaElement).value).toBe('')
  await click('Copy current draft into template')
  expect((screen.getByLabelText('Template') as HTMLTextAreaElement).value).toBe(draft)
  expect(screen.queryByText('Copy current draft into template')).toBeNull()
  fireEvent.change(screen.getByLabelText('Name'), { target: { value: fields.title } })
  fireEvent.change(screen.getByLabelText('Available in'), { target: { value: fields.scope } })
  await click('Save prompt')
  await click('Edit')
  fireEvent.change(screen.getByLabelText('Template'), { target: { value: revised.body } })
  await click('Save prompt')
  await click('Remove')
  expect(invoke).toHaveBeenCalledTimes(3)
  await click('Remove from library')
  await screen.findByText('New prompt')
  expect(invoke.mock.calls).toEqual(
    [
      { op: 'list' },
      { op: 'save', ...fields },
      { op: 'save', ...fields, id: 'local', digest: 'one', body: revised.body },
      { op: 'remove', id: 'local', digest: 'two' },
    ].map((request) => [
      'portable_library',
      { request: { project: 'folder', chat: 'this', ...request } },
    ]),
  )
  expect(append).not.toHaveBeenCalled()
})

it('counts UTF-8 and separator bytes before insertion and blocks a late render after a draft change', async () => {
  const item = {
    id: 'p',
    digest: 'v',
    title: 'Title',
    body: 'Test',
    kind: 'prompt',
    variables: [],
    scope: 'project',
  }
  let finish!: (data: { text: string }) => void
  invoke
    .mockResolvedValueOnce({ items: [item], canShare: true, canScope: true })
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve
        }),
    )
  const append = vi.fn()
  const view = (draft: string) => (
    <PortableExtras project="folder" chat="this" draft={draft} append={append} />
  )
  const { rerender } = render(view('三'.repeat(5460)))
  fireEvent.click(screen.getByRole('button', { name: 'Local tools and feedback' }))
  fireEvent.click(screen.getByText('Skills and prompts'))
  fireEvent.click(await screen.findByText('Title'))
  expect(screen.getByText(/Only 2 bytes remain/)).toBeTruthy()
  expect((screen.getByText('Add to draft') as HTMLButtonElement).disabled).toBe(true)
  rerender(view('Updated'))
  fireEvent.click(screen.getByText('Add to draft'))
  rerender(view('Newer changes'))
  finish({ text: 'Test' })
  await screen.findByText(/draft changed/)
  expect(append).not.toHaveBeenCalled()
  expect(invoke).toHaveBeenCalledTimes(2)
})
