// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { Project } from '../src/model'
import type { RobloxCall } from '../src/roblox/api'
import { RojoPanel } from '../src/roblox/RojoPanel'
import { changedLines, lineEndings, type RojoReport } from '../src/roblox/rojoModel'

const project = {
  id: 'p',
  folderId: 'f',
  permission: 2,
  trusted: true,
  name: 'Practice',
  root: 'fixture',
} as Project
const path = 'src/Score/init.luau'
const manifest = 'default.project.json'
const original = 'return 1\r\n'
const changed = 'return 2\r\n'
const session = { tool: { path: 'Programs/Rojo/rojo.exe', digest: 'digest' }, server: null }
const server = { port: 34872, revision: 'snap', manifest }
const report: RojoReport = {
  session: { tool: null, server: null },
  scripts: [
    {
      path,
      kind: 'ModuleScript',
      instances: [{ instance: 'game/ReplicatedStorage/Score', kind: 'ModuleScript' }],
    },
  ],
  manifests: [manifest],
  selected: manifest,
  places: ['Training.rbxl'],
  models: [],
  partial: false,
  error: '',
  gitAvailable: true,
  plan: {
    name: 'Practice',
    port: 34872,
    revision: 'snap',
    place: true,
    files: 2,
    bytes: 256,
    inputs: [manifest, path],
    warnings: [],
    allowedPlaces: ['10'],
    nodes: [{ instance: 'game/ReplicatedStorage/Score', className: '', source: 'src/Score' }],
  },
  checkpoints: [{ commit: 'checkpoint', path, at: 1 }],
}
const review = {
  ticket: 'preview',
  before: original,
  after: changed,
  beforeHash: 'old',
  afterHash: 'new',
  path,
  rollback: null,
}
const button = (name: string | RegExp) => screen.getByRole('button', { name }) as HTMLButtonElement
const click = (name: string | RegExp) => fireEvent.click(button(name))

function mount(
  extra: Partial<RojoReport> = {},
  answer?: (op: string, input: Record<string, unknown>) => unknown,
) {
  const mock = vi.fn(async (op: string, input: Record<string, unknown> = {}) => {
    if (op === 'rojo.inspect') return { ...report, ...extra }
    if (op === 'rojo.read') return { path, content: original, base: 'original' }
    if (op === 'rojo.preview') return review
    return answer?.(op, input)
  })
  const call = mock as RobloxCall
  const view = render(<RojoPanel project={project} call={call} />)
  return { ...view, call, mock }
}

async function draft() {
  await screen.findByText('ModuleScript · game/ReplicatedStorage/Score')
  click(/ModuleScript/)
  const area = (await screen.findByLabelText(path)) as HTMLTextAreaElement
  fireEvent.change(area, { target: { value: 'return 2\n' } })
  await screen.findByText(/Unsaved draft/)
}

afterEach(() => cleanup())

it('only inspects files on entry and requires explicit selection before build or serve', async () => {
  const { mock } = mount({}, (op) => (op === 'rojo.choose' ? session : { ...session, server }))
  await screen.findByText('ModuleScript · game/ReplicatedStorage/Score')
  expect(mock.mock.calls.map((c) => c[0])).toEqual(['rojo.inspect'])
  expect(button('Build place').disabled).toBe(true)
  expect(button('Serve on localhost').disabled).toBe(true)
  click('Choose rojo.exe')
  await screen.findByText('Trusted CLI for this session')
  click('Serve on localhost')
  await screen.findByText('Serving locally')
  expect(mock).toHaveBeenCalledWith('rojo.serve', { manifest, revision: 'snap' })
  expect(button('Sync changed scripts').disabled).toBe(true)
  expect(screen.getByText(/cannot confirm a Studio connection/)).toBeTruthy()
})

it('uses the selected revision for explicit sync and can stop a stale server', async () => {
  const { mock } = mount({ session: { ...session, server: { ...server, revision: 'previous' } } }, (op) =>
    op === 'rojo.stop' ? session : { ...session, server },
  )
  await screen.findByText(/project differs from the served copy/)
  click('Sync changed scripts')
  await screen.findByText(/last scan matches/)
  expect(mock).toHaveBeenCalledWith('rojo.sync', { manifest, revision: 'snap' })
  click('Stop server')
  await screen.findByText('Server stopped')
  expect(mock).toHaveBeenCalledWith('rojo.stop', {})
})

it('blocks building an invalid mapping while keeping inspection available', async () => {
  const { mock } = mount({ plan: null, error: 'Unsafe mapping', session })
  await screen.findByRole('alert')
  expect(screen.queryByText('Serve on localhost')).toBeNull()
  expect(screen.getByText(/ModuleScript/)).toBeTruthy()
  expect(mock).toHaveBeenCalledTimes(1)
})

it('previews exact bytes and sends only the one-use ticket for apply', async () => {
  const { mock } = mount({}, () => ({ commit: '6babbce9d6' }))
  await draft()
  click('Preview changes')
  await screen.findByText('Review script change')
  expect(mock).toHaveBeenCalledWith('rojo.preview', { path, base: 'original', content: changed })
  expect(mock.mock.calls.some(([op]) => op === 'rojo.apply')).toBe(false)
  click('Apply and checkpoint')
  await screen.findByText(/Saved .* Git checkpoint/)
  expect(mock).toHaveBeenCalledWith('rojo.apply', { ticket: 'preview' })
  expect(mock.mock.calls.filter(([op]) => op === 'rojo.apply')).toHaveLength(1)
})

it('preserves drafts after a conflicting save and refresh, clearing on permission changes', async () => {
  const { rerender, call } = mount({}, () => {
    throw Error('Concurrent save')
  })
  await draft()
  click('Preview changes')
  await screen.findByText('Review script change')
  click('Apply and checkpoint')
  await screen.findByRole('alert')
  expect((screen.getByLabelText(path) as HTMLTextAreaElement).value).toBe('return 2\n')
  click('Refresh files')
  await waitFor(() => expect(button('Refresh files').disabled).toBe(false))
  expect((screen.getByLabelText(path) as HTMLTextAreaElement).value).toBe('return 2\n')
  rerender(<RojoPanel project={{ ...project, permission: 3 }} call={call} />)
  await screen.findByText(/ModuleScript/)
  expect(screen.queryByLabelText(path)).toBeNull()
  rerender(<RojoPanel project={{ ...project, trusted: false }} call={call} />)
  expect(screen.queryByText(/ModuleScript/)).toBeNull()
})

it('previews a selected checkpoint without immediately restoring it', async () => {
  const { mock } = mount({}, () => ({ ...review, rollback: 'checkpoint' }))
  await screen.findByText('Local Git checkpoints (1)')
  fireEvent.click(screen.getByText('Local Git checkpoints (1)'))
  click('Preview rollback')
  await screen.findByText('Restore from checkpoint')
  expect(mock).toHaveBeenCalledWith('rojo.rollback', { commit: 'checkpoint' })
  expect(mock.mock.calls.some(([op]) => op === 'rojo.apply')).toBe(false)
  click('Cancel rollback')
  await waitFor(() => expect(mock).toHaveBeenCalledWith('rojo.discard', { ticket: 'preview' }))
})

it('shows the actual changed lines while preserving Windows and Unix endings', () => {
  expect(lineEndings(original, 'a\nb\n')).toBe('a\r\nb\r\n')
  expect(lineEndings('a\n', 'b\n')).toBe('b\n')
  expect(changedLines('a\nb\nc\n', 'a\nx\nc\n')).toEqual({ line: 2, removed: 'b', added: 'x' })
})

it('keeps script inspection available if checkpoint history needs attention and confirms discards', async () => {
  mount({ historyError: 'Check the local history.' })
  await draft()
  expect(screen.getByText('Check the local history.')).toBeTruthy()
  fireEvent.click(screen.getByText('Studio hierarchy'))
  expect(screen.getByText('Source · src/Score')).toBeTruthy()
  click('Discard draft')
  click('Keep editing')
  expect(screen.getByText(/Unsaved draft/)).toBeTruthy()
  click('Discard draft')
  click('Confirm discard')
  expect(screen.queryByLabelText(path)).toBeNull()
})
