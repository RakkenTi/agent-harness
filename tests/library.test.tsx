// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { Context } from '../src/App'
import { Library } from '../src/Library'
import { inclusions, preview, promptFields, type Item } from '../src/libraryModel'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
afterEach(() => {
  cleanup()
  invoke.mockReset()
})
const scope = { project: 'p', chat: 'chat', branch: 'main', expected: 7 }
const prompt: Item = {
  id: 'sample',
  digest: 'a'.repeat(64),
  kind: 'prompt',
  title: 'Summarize',
  body: 'Explain {{topic}} twice. {{topic}}',
  scope: 'project',
  variables: ['topic'],
  revision: 1,
}
const skill: Item = {
  id: 'skill',
  digest: 'b'.repeat(64),
  kind: 'skill',
  title: 'Naming',
  body: 'Keep public identifiers stable.',
  scope: 'chat',
  variables: [],
  revision: 2,
}
const catalog = {
  items: [prompt, skill],
  canShare: true,
  canScope: true,
  skipped: false,
}
const file: Item = {
  id: 'file-naming',
  title: 'naming',
  kind: 'skill',
  scope: 'project',
  source: '.agents/skills/naming/SKILL.md',
  body: 'Prefer descriptive names.',
  digest: 'c'.repeat(64),
  variables: [],
}
function fixture() {
  return {
    scope,
    project: { id: 'p', name: 'Test', permission: 5, trusted: true },
    draftStamp: 1,
    state: { chats: [], runs: [], attempts: [], settings: [], tasks: [] },
    insert: vi.fn(),
    act: vi.fn(),
  } as unknown as Context
}

it('fills a draft only after variable validation and explicit native revalidation', async () => {
  const ctx = fixture()
  invoke.mockResolvedValueOnce(catalog).mockResolvedValueOnce({ text: 'Reviewed draft' })
  render(<Library ctx={ctx} />)
  fireEvent.click(await screen.findByText('Summarize'))
  const add = screen.getByRole('button', {
    name: 'Add to draft',
  }) as HTMLButtonElement
  expect(add.disabled).toBe(true)
  fireEvent.change(screen.getByLabelText('topic'), {
    target: { value: '{{other}}' },
  })
  expect(screen.getByLabelText('Draft preview').textContent).toBe(
    'Explain {{other}} twice. {{other}}',
  )
  expect(ctx.insert).not.toHaveBeenCalled()
  fireEvent.click(add)
  await waitFor(() => expect(ctx.insert).toHaveBeenCalledWith('Reviewed draft'))
  expect(invoke).toHaveBeenLastCalledWith('library', {
    request: {
      ...scope,
      op: 'render',
      permission: 5,
      id: 'sample',
      digest: prompt.digest,
      values: { topic: '{{other}}' },
    },
  })
  expect(ctx.act).not.toHaveBeenCalled()
  expect(preview({ ...skill, body: '{{topic}}' }, { topic: 'x' })).toBe('{{topic}}')
})

it('validates variables before saving and preserves local test values during parent updates', async () => {
  const ctx = fixture()
  invoke.mockResolvedValueOnce(catalog).mockResolvedValueOnce(prompt)
  const ui = render(<Library ctx={ctx} />)
  fireEvent.click(await screen.findByText('New prompt'))
  fireEvent.change(screen.getByLabelText('Name'), {
    target: { value: prompt.title },
  })
  const input = screen.getByLabelText('Template')
  fireEvent.change(input, { target: { value: '{{prototype}}' } })
  fireEvent.click(screen.getByText('Save prompt'))
  expect(screen.getByRole('alert').textContent).toContain('Avoid constructor')
  expect(invoke).toHaveBeenCalledTimes(1)
  fireEvent.change(input, { target: { value: prompt.body } })
  fireEvent.click(screen.getByText(/Try variables/))
  fireEvent.change(screen.getByLabelText('Sample topic'), {
    target: { value: '{{local}}' },
  })
  ui.rerender(<Library ctx={{ ...ctx, scope: { ...scope, expected: 8 } }} />)
  expect(screen.getByLabelText('Sample prompt').textContent).toBe(
    'Explain {{local}} twice. {{local}}',
  )
  fireEvent.click(screen.getByText('Save prompt'))
  await screen.findByLabelText('Draft preview')
  expect(invoke).toHaveBeenLastCalledWith('library', {
    request: {
      ...scope,
      expected: 8,
      permission: 5,
      op: 'save',
      kind: 'prompt',
      scope: 'project',
      title: prompt.title,
      body: prompt.body,
    },
  })
  expect(ctx.insert).not.toHaveBeenCalled()
  for (const body of [
    '}}',
    '{{x',
    '{{0}}',
    '{{bad name}}',
    '{{constructor}}',
    '{{x}}}}',
    Array.from({ length: 13 }, (_, i) => '{{a' + i + '}}').join(' '),
  ])
    expect(typeof promptFields(body)).toBe('string')
  expect(promptFields('{{topic}} {{topic}} {{toString}}')).toEqual(['topic', 'toString'])
})

it('duplicates a shared skill without its identity or worker grant', async () => {
  invoke
    .mockResolvedValueOnce({ ...catalog, items: [{ ...skill, shared: 5 }] })
    .mockResolvedValueOnce({ ...skill, id: 'copy' })
  render(<Library ctx={fixture()} />)
  fireEvent.click(await screen.findByText('Naming'))
  fireEvent.click(screen.getByText('Duplicate'))
  fireEvent.click(screen.getByText('Save skill'))
  await screen.findByText('Draft only.')
  expect(invoke).toHaveBeenLastCalledWith('library', {
    request: {
      ...scope,
      permission: 5,
      op: 'save',
      kind: 'skill',
      scope: 'chat',
      title: 'Naming copy',
      body: skill.body,
    },
  })
})

it('drops late render results after a conversation change or a draft edit', async () => {
  for (const changed of [{ draftStamp: 2 }, { scope: { ...scope, chat: 'other' } }]) {
    let resolve!: (v: unknown) => void
    const ctx = fixture()
    invoke.mockImplementation((_cmd, args) =>
      args.request.op === 'render'
        ? new Promise((r) => {
            resolve = r
          })
        : Promise.resolve(catalog),
    )
    const view = render(<Library ctx={ctx} />)
    fireEvent.click(await screen.findByText('Naming'))
    fireEvent.click(screen.getByText('Add to draft'))
    view.rerender(<Library ctx={{ ...ctx, ...changed }} />)
    await act(async () => {
      resolve({ text: 'late' })
    })
    expect(ctx.insert).not.toHaveBeenCalled()
    view.unmount()
  }
})

it('creates a scoped entry without sharing and sends its exact digest when enabling', async () => {
  const ctx = fixture()
  invoke
    .mockResolvedValueOnce({ ...catalog, items: [] })
    .mockResolvedValueOnce(skill)
    .mockResolvedValueOnce({ ...skill, shared: 5 })
  render(<Library ctx={ctx} />)
  fireEvent.click(await screen.findByText('New skill'))
  fireEvent.change(screen.getByLabelText('Name'), {
    target: { value: skill.title },
  })
  fireEvent.change(screen.getByLabelText('Available in'), {
    target: { value: 'chat' },
  })
  fireEvent.change(screen.getByLabelText('Skill instructions'), {
    target: { value: skill.body },
  })
  fireEvent.click(screen.getByText('Save skill'))
  await screen.findByText('Draft only.')
  expect(invoke).toHaveBeenLastCalledWith('library', {
    request: {
      ...scope,
      permission: 5,
      op: 'save',
      kind: 'skill',
      title: skill.title,
      scope: 'chat',
      body: skill.body,
    },
  })
  fireEvent.click(screen.getByText('Share with editing workers'))
  await screen.findByText('Stop sharing')
  expect(invoke).toHaveBeenLastCalledWith('library', {
    request: {
      ...scope,
      permission: 5,
      op: 'enable',
      id: skill.id,
      digest: skill.digest,
    },
  })
  expect(screen.getByText('No worker prompt records available.')).toBeTruthy()
})

it('requires a real worker thread and a scoped receipt before displaying access', () => {
  const ctx = fixture()
  const attempt = {
    ...scope,
    run: 'r',
    task: 't',
    role: 'implementer',
    thread: 'native',
    at: 1,
    id: 'a',
    librarySkills: [{ id: skill.id, digest: skill.digest, revision: 2 }],
  }
  Object.assign(ctx.state, {
    runs: [{ ...scope, id: 'r', editing: true, permission: 5 }],
    tasks: [{ ...scope, id: 't', run: 'r', role: 'implementer', number: 3 }],
    attempts: [
      attempt,
      { ...attempt, thread: null },
      { ...attempt, chat: 'other' },
      { ...attempt, librarySkills: [] },
      {
        ...attempt,
        librarySkills: [{ id: skill.id, digest: 'd'.repeat(64), revision: 2 }],
      },
      {
        ...attempt,
        librarySkills: [{ id: skill.id, digest: skill.digest, revision: 3 }],
      },
      { ...attempt, localCollection: true },
    ],
  })
  expect(inclusions(ctx, skill)).toEqual([{ id: 'a', worker: 3, revision: 2, at: 1 }])
  ctx.state.runs[0].side = {}
  expect(inclusions(ctx, skill)).toEqual([])
  ctx.state.runs[0].side = undefined
  ctx.state.tasks[0].denied = ['read']
  expect(inclusions(ctx, skill)).toEqual([])
})

it('filters project files and pins the inspected revision when copying to a conversation', async () => {
  const ctx = fixture()
  invoke
    .mockResolvedValueOnce({ ...catalog, items: [...catalog.items, file] })
    .mockResolvedValueOnce({
      ...skill,
      title: file.title,
      body: file.body,
      origin: { source: file.source, digest: file.digest },
    })
  render(<Library ctx={ctx} />)
  fireEvent.change(await screen.findByLabelText('Filter library'), {
    target: { value: 'files' },
  })
  expect(screen.queryByText('Summarize')).toBeNull()
  fireEvent.click(screen.getByText('naming'))
  expect(screen.queryByText('Share with editing workers')).toBeNull()
  fireEvent.click(screen.getByText('Edit a local copy'))
  fireEvent.change(screen.getByLabelText('Available in'), {
    target: { value: 'chat' },
  })
  fireEvent.click(screen.getByText('Save skill'))
  await screen.findByText('Instructions matched the file at last refresh.')
  expect(invoke).toHaveBeenLastCalledWith('library', {
    request: {
      ...scope,
      permission: 5,
      op: 'save',
      kind: 'skill',
      title: file.title,
      body: file.body,
      scope: 'chat',
      origin: { id: file.id, digest: file.digest },
    },
  })
  expect(screen.getByText('Draft only.')).toBeTruthy()
  expect(ctx.act).not.toHaveBeenCalled()
  expect(ctx.insert).not.toHaveBeenCalled()
})

it('compares source changes and requires a new grant after saving an update', async () => {
  const ctx = fixture()
  const saved = {
    ...skill,
    shared: 5,
    origin: { source: file.source, digest: 'old' },
  }
  invoke.mockResolvedValueOnce({ ...catalog, items: [saved, file] }).mockResolvedValueOnce({
    ...skill,
    revision: 3,
    body: file.body,
    origin: { source: file.source, digest: file.digest },
  })
  render(<Library ctx={ctx} />)
  fireEvent.change(await screen.findByLabelText('Filter library'), {
    target: { value: 'shared' },
  })
  expect(screen.queryByText('naming')).toBeNull()
  fireEvent.click(screen.getByText('Naming'))
  fireEvent.click(screen.getByText(/Source changed/))
  expect(screen.getByLabelText('Draft preview').textContent).toBe(skill.body)
  expect(screen.getByLabelText('Current file instructions').textContent).toBe(file.body)
  fireEvent.click(screen.getByText('Review update'))
  expect((screen.getByLabelText('Skill instructions') as HTMLTextAreaElement).value).toBe(file.body)
  expect(invoke).toHaveBeenCalledTimes(1)
  fireEvent.click(screen.getByText('Save skill'))
  await screen.findByText('Draft only.')
  expect(invoke).toHaveBeenLastCalledWith('library', {
    request: {
      ...scope,
      permission: 5,
      op: 'save',
      kind: 'skill',
      id: skill.id,
      digest: skill.digest,
      title: skill.title,
      scope: 'chat',
      body: file.body,
      origin: { id: file.id, digest: file.digest },
    },
  })
  expect(screen.queryByText('Stop sharing')).toBeNull()
})

it('lets a reader clear an inactive grant without permission to share again', async () => {
  const ctx = fixture()
  ctx.project.trusted = false
  invoke
    .mockResolvedValueOnce({
      ...catalog,
      canShare: false,
      items: [prompt, { ...skill, shared: 4 }],
    })
    .mockResolvedValueOnce(skill)
  render(<Library ctx={ctx} />)
  fireEvent.change(await screen.findByLabelText('Filter library'), {
    target: { value: 'inactive' },
  })
  expect(screen.queryByText('Summarize')).toBeNull()
  fireEvent.click(screen.getByText('Naming'))
  expect(screen.queryByText('Share with editing workers')).toBeNull()
  fireEvent.click(screen.getByText('Clear inactive sharing'))
  await screen.findByText('Draft only.')
  expect(invoke).toHaveBeenLastCalledWith('library', {
    request: {
      ...scope,
      permission: 5,
      op: 'disable',
      id: skill.id,
      digest: skill.digest,
    },
  })
})

it('blocks a denied scope before discovery', () => {
  const ctx = fixture()
  ctx.project.denied = ['read']
  render(<Library ctx={ctx} />)
  expect(invoke).not.toHaveBeenCalled()
})

it('copies only the current saved Windows draft text into an unsaved prompt on request', async () => {
  const ctx = fixture()
  invoke.mockResolvedValue(catalog)
  const saved = {
    ...scope,
    text: 'Review {{topic}}',
    stamp: 1,
    permission: 5,
    attachments: [{ preview: 'private attachment' }],
  }
  ctx.state.drafts = [
    { ...saved, stamp: 2 },
    { ...saved, branch: 'other' },
    { ...saved, permission: 4 },
  ] as unknown as Context['state']['drafts']
  const view = render(<Library ctx={ctx} />)
  fireEvent.click(await screen.findByText('New prompt'))
  expect(screen.queryByText(/Copy current draft/)).toBeNull()
  ctx.state.drafts.push(saved as unknown as Context['state']['drafts'][number])
  view.rerender(<Library ctx={ctx} />)
  const template = screen.getByLabelText('Template') as HTMLTextAreaElement
  expect(template.value).toBe('')
  fireEvent.click(screen.getByText(/Copy current draft/))
  expect(template.value).toBe(saved.text)
  expect(invoke).toHaveBeenCalledTimes(1)
  expect(ctx.insert).not.toHaveBeenCalled()
  expect(ctx.act).not.toHaveBeenCalled()
})
