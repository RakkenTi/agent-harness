// @vitest-environment jsdom
import React from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { render, screen, fireEvent, cleanup, waitFor } from '@testing-library/react'
import { Composer } from '../src/Composer'
import { messageWorker } from '../src/composerState'
import { emptyDraft } from '../src/model'
afterEach(cleanup)

it('selects a suggestion before submit and keeps failed drafts', async () => {
  const send = vi.fn().mockRejectedValue(new Error('Offline'))
  const report = vi.fn()
  render(
    <Composer
      draft={emptyDraft()}
      onDraft={vi.fn()}
      send={send}
      report={report}
      command={vi.fn()}
      choices={[]}
      busy={false}
      stop={vi.fn()}
      trusted={false}
    />,
  )
  const input = screen.getByRole('textbox') as HTMLTextAreaElement
  fireEvent.change(input, { target: { value: '/com' } })
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(send).not.toHaveBeenCalled()
  fireEvent.change(input, { target: { value: 'Hello\nworld' } })
  fireEvent.keyDown(input, { key: 'Enter', shiftKey: true })
  expect(send).not.toHaveBeenCalled()
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() => expect(report).toHaveBeenCalled())
  expect(input.value).toBe('Hello\nworld')
})

it('keeps linked scheduling on a draft, rejects a stale revision and clears after one send', async () => {
  const send = vi.fn().mockResolvedValue(undefined),
    report = vi.fn()
  const key = { project: 'upstream', run: 'task', permission: 3, revision: 1 }
  const draft = { ...emptyDraft(), text: 'Check compatibility' }
  const renderComposer = (revision: number) => (
    <Composer
      chatKey="chat-key"
      draft={draft}
      onDraft={vi.fn()}
      send={send}
      report={report}
      command={vi.fn()}
      choices={[]}
      busy
      stop={vi.fn()}
      trusted={false}
      linked={[{ key: { ...key, revision }, label: 'Engine r' + revision }]}
    />
  )
  render(renderComposer(1))
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  fireEvent.change(screen.getByLabelText('Start after'), {
    target: { value: 'task' },
  })
  expect(screen.getByTitle('Remove linked prerequisite').textContent).toContain('Engine r1')
  cleanup()
  render(renderComposer(2))
  fireEvent.keyDown(screen.getByRole('textbox'), { key: 'Enter' })
  expect(send).not.toHaveBeenCalled()
  expect(report).toHaveBeenCalledWith(expect.stringContaining('linked revision'))
  fireEvent.change(screen.getByLabelText('Start after'), {
    target: { value: 'task' },
  })
  fireEvent.keyDown(screen.getByRole('textbox'), { key: 'Enter' })
  await waitFor(() =>
    expect(send).toHaveBeenCalledWith(
      expect.anything(),
      expect.objectContaining({
        route: 'queue',
        after: { ...key, revision: 2 },
        access: 'read',
      }),
    ),
  )
  await waitFor(() => expect(screen.queryByTitle('Remove linked prerequisite')).toBeNull())
})

it('never promotes an older draft to writable when trust is granted', async () => {
  const send = vi.fn().mockResolvedValue(undefined)
  const draft = {
    ...emptyDraft(),
    text: 'Review this proposal',
    selection: [5, 5] as [number, number],
  }
  const view = (trusted: boolean) => (
    <Composer
      draft={draft}
      onDraft={vi.fn()}
      send={send}
      report={vi.fn()}
      command={vi.fn()}
      choices={[]}
      busy={false}
      stop={vi.fn()}
      trusted={trusted}
    />
  )
  const app = render(view(false))
  app.rerender(view(true))
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  const files = screen.getByLabelText('Project files') as HTMLSelectElement
  expect(files.value).toBe('read')
  app.rerender(view(false))
  expect(screen.queryByLabelText('Project files')).toBeNull()
  const input = screen.getByRole('textbox') as HTMLTextAreaElement
  expect(input.value).toBe(draft.text)
  fireEvent.keyDown(input, { key: 'Escape' })
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() =>
    expect(send).toHaveBeenCalledWith(
      expect.objectContaining({ text: draft.text }),
      expect.objectContaining({ access: 'read' }),
    ),
  )
})

it('keeps the highlighted file stable during indexing and chooses a valid replacement after it disappears', async () => {
  const draft = emptyDraft()
  const onDraft = vi.fn()
  const send = vi.fn()
  const view = (files: string[]) => (
    <Composer
      draft={draft}
      onDraft={onDraft}
      send={send}
      report={vi.fn()}
      command={vi.fn()}
      choices={files.map((name) => ({
        label: name,
        chip: { type: 'file' as const, id: name, project: 'demo', label: name },
      }))}
      busy={false}
      stop={vi.fn()}
      trusted
    />
  )
  const { rerender } = render(view(['alpha.md', 'beta.md']))
  const input = screen.getByRole('textbox')
  fireEvent.change(input, { target: { value: 'Check @' } })
  fireEvent.keyDown(input, { key: 'ArrowDown' })
  expect(screen.getByRole('option', { selected: true }).textContent).toContain('beta.md')
  rerender(view(['00-new.md', 'alpha.md', 'beta.md']))
  expect(screen.getByRole('option', { selected: true }).textContent).toContain('beta.md')
  rerender(view(['gamma.md']))
  const only = screen.getByRole('option', { selected: true })
  expect(only.textContent).toContain('gamma.md')
  expect(input.getAttribute('aria-activedescendant')).toBe(only.id)
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(send).not.toHaveBeenCalled()
  expect(onDraft.mock.lastCall?.[0]).toMatchObject({
    text: 'Check ',
    attachments: [{ id: 'gamma.md' }],
  })
})

it('does not move the caret back to a slash command after new input arrives', () => {
  let nextFrame: FrameRequestCallback | undefined
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    nextFrame = callback
    return 1
  })
  try {
    render(
      <Composer
        canCompact
        draft={emptyDraft()}
        onDraft={vi.fn()}
        send={vi.fn()}
        report={vi.fn()}
        command={vi.fn()}
        choices={[]}
        busy={false}
        stop={vi.fn()}
        trusted={false}
      />,
    )
    const input = screen.getByRole('textbox') as HTMLTextAreaElement
    fireEvent.change(input, { target: { value: '/compac' } })
    fireEvent.keyDown(input, { key: 'Enter' })
    expect(input.value.trim()).toBe('/compact')
    expect(nextFrame).toBeDefined()
    fireEvent.change(input, {
      target: { value: 'New input with a selection' },
    })
    input.setSelectionRange(11, 18)
    fireEvent.select(input)
    nextFrame!(0)
    expect([input.selectionStart, input.selectionEnd]).toEqual([11, 18])
  } finally {
    vi.unstubAllGlobals()
  }
})

it('keeps keyboard navigation inside the open composer menu until dismissal', () => {
  const draft = {
    ...emptyDraft(),
    text: 'Review a task',
    attachments: [{ type: 'file' as const, id: 'a', label: 'a' }],
  }
  render(
    <Composer
      draft={draft}
      onDraft={vi.fn()}
      send={vi.fn()}
      report={vi.fn()}
      command={vi.fn()}
      choices={[]}
      busy={false}
      stop={vi.fn()}
      trusted
      attach={vi.fn()}
    />,
  )
  const message = screen.getByLabelText('Message')
  for (const name of ['Work mode and priority', 'Attach or reference']) {
    const trigger = screen.getByTitle(name)
    trigger.focus()
    fireEvent.click(trigger)
    const menu = screen.getByRole('dialog', { name })
    const controls = menu.querySelectorAll<HTMLElement>('button,input,select,summary')
    const first = controls[0]
    const last = controls[controls.length - 1]
    expect(document.activeElement).toBe(first)
    expect(trigger.getAttribute('aria-expanded')).toBe('true')
    fireEvent.keyDown(first, { key: 'Tab', shiftKey: true })
    expect(document.activeElement).toBe(last)
    fireEvent.keyDown(last, { key: 'Tab' })
    expect(document.activeElement).toBe(first)
    fireEvent.keyDown(first, { key: 'Escape' })
    expect(document.activeElement).toBe(message)
    expect(trigger.getAttribute('aria-expanded')).toBe('false')
    expect(screen.queryByRole('dialog')).toBeNull()
    expect((message as HTMLTextAreaElement).value).toBe(draft.text)
  }
})

it('retains read-only access and worker choices on remount and trust changes', async () => {
  let draft = emptyDraft()
  const send = vi.fn().mockResolvedValue(undefined)
  const view = (trusted: boolean, permission: number) => (
    <Composer
      draft={draft}
      onDraft={(d) => {
        draft = d
      }}
      send={send}
      report={vi.fn()}
      command={vi.fn()}
      choices={[]}
      busy
      stop={vi.fn()}
      trusted={trusted}
      permission={permission}
    />
  )
  const input = () => screen.getByRole('textbox')
  const choose = (field: string, value: string) =>
    fireEvent.change(screen.getByLabelText(field), { target: { value } })
  const open = () => fireEvent.click(screen.getByTitle('Work mode and priority'))
  const app = render(view(true, 5))
  open()
  choose('Project files', 'read')
  choose('Work mode', 'swarm')
  choose('Standard reasoning', 'high')
  choose('Worker 1', 'persistent')
  choose('Worker 2', 'standard')
  expect(screen.queryByLabelText('Standard reasoning')).toBeNull()
  choose('Priority', 'high')
  choose('During work', 'queue')
  fireEvent.keyDown(input(), { key: 'Escape' })
  fireEvent.change(input(), { target: { value: 'Review the draft only' } })
  app.unmount()
  draft = JSON.parse(JSON.stringify(draft))
  const restored = render(view(true, 5))
  open()
  expect((screen.getByLabelText('Project files') as HTMLSelectElement).value).toBe('read')
  restored.rerender(view(false, 6))
  restored.rerender(view(true, 7))
  fireEvent.keyDown(input(), { key: 'Escape' })
  fireEvent.keyDown(input(), { key: 'Enter' })
  await waitFor(() =>
    expect(send).toHaveBeenCalledWith(
      expect.anything(),
      expect.objectContaining({
        access: 'read',
        mode: 'swarm',
        count: 3,
        effort: 'high',
        priority: 'high',
        route: 'queue',
        workerModes: { 1: 'persistent', 2: 'standard' },
      }),
    ),
  )
})

it('rechecks a saved write choice against the project permission revision', async () => {
  let draft = emptyDraft()
  const send = vi.fn().mockResolvedValue(undefined)
  const view = (permission: number) => (
    <Composer
      draft={draft}
      onDraft={(d) => {
        draft = d
      }}
      send={send}
      report={vi.fn()}
      command={vi.fn()}
      choices={[]}
      busy={false}
      stop={vi.fn()}
      trusted
      permission={permission}
    />
  )
  const app = render(view(2))
  fireEvent.change(screen.getByRole('textbox'), {
    target: { value: 'Review my changes' },
  })
  app.unmount()
  render(view(4))
  fireEvent.keyDown(screen.getByRole('textbox'), { key: 'Enter' })
  await waitFor(() =>
    expect(send).toHaveBeenCalledWith(
      expect.anything(),
      expect.objectContaining({ access: 'read' }),
    ),
  )
})

it('offers manual compaction only when this branch has a main thread', () => {
  const send = vi.fn(),
    report = vi.fn()
  const view = (canCompact: boolean) => (
    <Composer
      draft={emptyDraft()}
      onDraft={vi.fn()}
      send={send}
      report={report}
      command={vi.fn()}
      choices={[]}
      busy={false}
      stop={vi.fn()}
      trusted={false}
      canCompact={canCompact}
    />
  )
  const app = render(view(false))
  const input = screen.getByRole('textbox')
  fireEvent.change(input, { target: { value: '/compact' } })
  expect(screen.queryByRole('option', { name: /Compact this chat/ })).toBeNull()
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(send).not.toHaveBeenCalled()
  expect(report).toHaveBeenCalledOnce()
  app.rerender(view(true))
  fireEvent.change(input, { target: { value: '/compac' } })
  expect(screen.getByRole('option', { name: /Compact this chat/ })).toBeDefined()
})

it('keeps direct messages out of Queue across a restart and lets the user change back', async () => {
  const send = vi.fn().mockResolvedValue(undefined)
  const report = vi.fn()
  let draft = { ...emptyDraft(), text: 'Change only the second file', stamp: 1 }
  const view = (busy = true) => (
    <Composer
      draft={draft}
      onDraft={(value) => {
        draft = value
      }}
      send={send}
      report={report}
      command={vi.fn()}
      choices={[]}
      busy={busy}
      trusted
      permission={2}
      stop={vi.fn()}
    />
  )
  const key = () => fireEvent.keyDown(screen.getByRole('textbox'), { key: 'Enter' })
  const options = () => fireEvent.click(screen.getByTitle('Work mode and priority'))
  const route = () => screen.getByLabelText('During work') as HTMLSelectElement
  const app = render(view())
  options()
  fireEvent.change(route(), { target: { value: 'queue' } })
  fireEvent.keyDown(screen.getByRole('textbox'), { key: 'Escape' })
  draft = messageWorker(draft, true, 2, 'worker-2')
  app.rerender(view())
  expect(screen.getByText(/Direct to worker/)).toBeTruthy()
  expect(draft.options?.route).toBe('steer')
  const saved = JSON.stringify(draft)
  key()
  await waitFor(() =>
    expect(send).toHaveBeenCalledWith(
      expect.anything(),
      expect.objectContaining({ target: 'worker-2', route: 'steer', astra: undefined, workerModes: {}, effort: '' }),
    ),
  )
  app.unmount()
  send.mockClear()
  draft = JSON.parse(saved)
  const restart = render(view())
  expect(screen.getByText(/Direct to worker/)).toBeTruthy()
  options()
  expect(screen.queryByRole('combobox', { name: /Astra mode|Default for workers|Reasoning/ })).toBeNull()
  expect(screen.getByText(/change the worker’s mode in Activity/i)).toBeTruthy()
  fireEvent.change(route(), { target: { value: 'queue' } })
  expect(screen.queryByText(/Direct to worker/)).toBeNull()
  expect(draft.options?.target).toBeUndefined()
  expect(screen.getByRole('combobox', { name: /Astra mode|Default for workers/ })).toBeTruthy()
  fireEvent.keyDown(screen.getByRole('textbox'), { key: 'Escape' })
  key()
  await waitFor(() =>
    expect(send).toHaveBeenCalledWith(
      expect.anything(),
      expect.objectContaining({ route: 'queue' }),
    ),
  )
  expect(send.mock.calls[0][1].target).toBeUndefined()
  restart.unmount()
  send.mockClear()
  draft = JSON.parse(saved)
  render(view(false))
  key()
  expect(send).not.toHaveBeenCalled()
  expect((screen.getByRole('textbox') as HTMLTextAreaElement).value).toBe(
    'Change only the second file',
  )
  expect(route().value).toBe('steer')
  fireEvent.change(route(), { target: { value: 'auto' } })
  expect(screen.queryByText(/Direct to worker/)).toBeNull()
  expect(draft.options?.route).toBe('auto')
})

it('offers a way out of a saved steer route after the worker finishes', () => {
  const draft = {
    ...emptyDraft(),
    text: 'Keep my message',
    stamp: 2,
    options: {
      route: 'steer',
      mode: 'auto' as const,
      priority: 'normal',
      access: 'read' as const,
      effort: 'medium',
      count: 3,
    },
  }
  const edit = vi.fn()
  render(
    <Composer
      draft={draft}
      onDraft={edit}
      send={vi.fn()}
      report={vi.fn()}
      command={vi.fn()}
      choices={[]}
      trusted={false}
      busy={false}
      stop={vi.fn()}
    />,
  )
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  fireEvent.change(screen.getByLabelText('During work'), { target: { value: 'queue' } })
  expect(edit.mock.calls.at(-1)?.[0]).toMatchObject({
    text: draft.text,
    options: { route: 'queue' },
  })
})
