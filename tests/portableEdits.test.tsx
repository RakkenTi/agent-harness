// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { Portable } from '../src/Portable'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
afterEach(() => {
  cleanup()
  invoke.mockReset()
})

const view = {
  project: 'files',
  chat: 'editing',
  projects: [{ id: 'files', folder: '/sample' }],
  chats: [{ id: 'editing', project: 'files', title: 'Demo' }],
  messages: [],
  older: false,
}
const edits = {
  chat: 'editing',
  digest: 'batch',
  status: 'ready',
  changes: [{ path: 'note.txt', worker: false, before: { text: 'old' }, after: { text: 'new' } }],
}
async function open() {
  render(<Portable />)
  fireEvent.click(await screen.findByRole('button', { name: /^(Review changes|Changes)$/ }))
}
async function load(index: number, path: string) {
  fireEvent.change(screen.getByLabelText('Project file ' + index), { target: { value: path } })
  fireEvent.click(screen.getByText('Load file'))
  await waitFor(() => expect(screen.getAllByLabelText('Method')).toHaveLength(index))
}
it('keeps replacement verification and native approval separate and shows a persistent undo', async () => {
  let status = ''
  invoke.mockImplementation(async (cmd, args) => {
    if (cmd === 'portable_snapshot') return { ...view, edits: status ? { ...edits, status } : null }
    if (cmd === 'portable_file') return { text: 'old', baseline: 'stamp' }
    if (cmd === 'portable_stage') {
      status = 'ready'
      return true
    }
    if (cmd === 'portable_decide') {
      status = args.op === 'apply' ? 'applied' : ''
      return true
    }
    throw Error(cmd)
  })
  await open()
  await load(1, 'note.txt')
  expect((screen.getByText('Verify local changes') as HTMLButtonElement).disabled).toBe(true)
  fireEvent.change(screen.getByLabelText('Replacement'), { target: { value: 'new' } })
  fireEvent.click(screen.getByText('Conversation'))
  fireEvent.click(screen.getByText('Changes'))
  expect(screen.getByDisplayValue('new')).toBeTruthy()
  fireEvent.click(screen.getByText('Verify local changes'))
  await screen.findByText('Verified proposals')
  expect(screen.getByText('old')).toBeTruthy()
  expect(screen.getByText('new')).toBeTruthy()
  expect(invoke).toHaveBeenCalledWith('portable_stage', {
    chat: 'editing',
    tasks: [{ path: 'note.txt', instruction: '', contains: '', content: 'new', baseline: 'stamp' }],
  })
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'portable_decide')).toBe(false)
  fireEvent.click(screen.getByText('Apply reviewed changes…'))
  await screen.findByText('Applied and verified')
  cleanup()
  await open()
  fireEvent.click(screen.getByText('Undo latest batch…'))
  await screen.findByText('Prepare changes')
  expect(invoke).toHaveBeenCalledWith('portable_decide', {
    chat: 'editing',
    op: 'undo',
    status: 'applied',
    digest: 'batch',
  })
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'portable_ask')).toBe(false)
})
it('keeps all assignments after declined consent and defaults to three at a time', async () => {
  invoke.mockImplementation(async (cmd, args) => {
    if (cmd === 'portable_snapshot') return view
    if (cmd === 'portable_file') return { text: null, baseline: args.path }
    if (cmd === 'portable_stage') return false
    throw Error(cmd)
  })
  await open()
  for (let i = 1; i <= 3; i++) {
    if (i > 1) fireEvent.click(screen.getByText('Add assignment'))
    await load(i, i + '.txt')
    fireEvent.change(screen.getAllByLabelText('Method')[i - 1], { target: { value: 'worker' } })
    fireEvent.change(screen.getAllByLabelText('Worker instruction')[i - 1], {
      target: { value: 'Describe ' + i },
    })
  }
  expect((screen.getByLabelText('Max simultaneous workers') as HTMLSelectElement).value).toBe('3')
  expect(screen.getByText('Up to 3 at once · 3 total requests')).toBeTruthy()
  const stage = screen.getByText('Approve 3 worker requests…') as HTMLButtonElement
  fireEvent.click(stage)
  fireEvent.click(stage)
  await waitFor(() => expect(stage.disabled).toBe(false))
  expect(invoke.mock.calls.filter(([cmd]) => cmd === 'portable_stage')).toHaveLength(1)
  expect(screen.getByDisplayValue('Describe 3')).toBeTruthy()
})
it('shows recovery without automatically starting workers or applying bytes', async () => {
  invoke.mockImplementation(async (cmd) => {
    if (cmd === 'portable_snapshot') return { ...view, edits: { ...edits, status: 'applying' } }
    throw Error(cmd)
  })
  await open()
  expect(screen.getByText('Finish applying…')).toBeTruthy()
  expect(screen.getByText('Restore originals…')).toBeTruthy()
  expect(invoke).toHaveBeenCalledTimes(1)
})

it('restores verified results as local text and only proposes the pending assignment again', async () => {
  const recovery = {
    digest: 'partial',
    assignments: [
      {
        path: 'one.txt',
        baseline: 'a',
        instruction: 'Revise',
        before: 'old',
        content: 'retained text',
        retained: true,
        contains: 'text',
      },
      {
        path: 'two.txt',
        baseline: 'b',
        instruction: 'Try again',
        hold: 'Worker 2 held. Check Providers.',
        before: null,
        content: null,
        retained: false,
        contains: '',
      },
    ],
  }
  invoke.mockImplementation(async (cmd) => {
    if (cmd === 'portable_snapshot') return { ...view, recovery }
    if (cmd === 'portable_stage') return false
    if (cmd === 'portable_providers') return {}
    throw Error(cmd)
  })
  await open()
  expect(screen.getByText(/one.txt · Verified proposal/)).toBeTruthy()
  expect(screen.getByText(/two.txt · Worker 2 held/)).toBeTruthy()
  expect(screen.queryByText('Approve 2 worker requests…')).toBeNull()
  fireEvent.click(screen.getByText('Restore assignments'))
  expect(screen.getByDisplayValue('retained text')).toBeTruthy()
  expect(screen.getByDisplayValue('Try again')).toBeTruthy()
  expect(invoke.mock.calls.some(([cmd]) => cmd === 'portable_stage')).toBe(false)
  fireEvent.click(screen.getByText('Approve 1 worker request…'))
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('portable_stage', {
      chat: 'editing',
      recovery: 'partial',
      tasks: [
        {
          path: 'one.txt',
          baseline: 'a',
          instruction: '',
          contains: 'text',
          content: 'retained text',
        },
        { path: 'two.txt', baseline: 'b', instruction: 'Try again', contains: '', content: null },
      ],
    }),
  )
})
it('rechecks the saved checkpoint when clearing a failed stage and never resends', async () => {
  let failed = false
  invoke.mockImplementation(async (cmd) => {
    if (cmd === 'portable_snapshot')
      return failed
        ? {
            ...view,
            recovery: { digest: 'saved', assignments: [{ path: 'a.txt', content: null }] },
          }
        : view
    if (cmd === 'portable_file') return { text: null, baseline: 'a' }
    if (cmd === 'portable_stage') {
      failed = true
      throw Error('Synthetic hold')
    }
    if (cmd === 'portable_clear_assignments') {
      failed = false
      return true
    }
    throw Error(cmd)
  })
  await open()
  await load(1, 'a.txt')
  fireEvent.change(screen.getByLabelText('Method'), { target: { value: 'worker' } })
  fireEvent.change(screen.getByLabelText('Worker instruction'), { target: { value: 'one' } })
  fireEvent.click(screen.getByText('Approve 1 worker request…'))
  fireEvent.click(await screen.findByText('Discard saved assignments…'))
  await screen.findByText('Prepare changes')
  expect(invoke).toHaveBeenCalledWith('portable_clear_assignments', {
    chat: 'editing',
    digest: 'saved',
  })
  expect(invoke.mock.calls.filter(([cmd]) => cmd === 'portable_stage')).toHaveLength(1)
})

it('queues eight proposals under the selected limit without creating extra workers', async () => {
  invoke.mockImplementation(async (cmd, args) => {
    if (cmd === 'portable_snapshot') return view
    if (cmd === 'portable_file') return { text: null, baseline: args.path }
    if (cmd === 'portable_stage') return false
    throw Error(cmd)
  })
  await open()
  for (let i = 1; i <= 8; i++) {
    if (i > 1) fireEvent.click(screen.getByText('Add assignment'))
    await load(i, 'draft' + i + '.txt')
    fireEvent.change(screen.getAllByLabelText('Method')[i - 1], { target: { value: 'worker' } })
    fireEvent.change(screen.getAllByLabelText('Worker instruction')[i - 1], {
      target: { value: 'Draft ' + i },
    })
  }
  expect(screen.queryByText('Add assignment')).toBeNull()
  fireEvent.change(screen.getByLabelText('Max simultaneous workers'), { target: { value: '2' } })
  expect(screen.getByText('Up to 2 at once · 8 total requests')).toBeTruthy()
  fireEvent.click(screen.getByText('Approve 8 worker requests…'))
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith('portable_stage', expect.objectContaining({ parallel: 2 })),
  )
  expect(invoke.mock.calls.find(([cmd]) => cmd === 'portable_stage')?.[1].tasks).toHaveLength(8)
}, 12000)
