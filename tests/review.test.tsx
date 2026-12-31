// @vitest-environment jsdom
import React from 'react'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import type { Context } from '../src/App'
import ReviewPanel from '../src/Review'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))

afterEach(() => {
  cleanup()
  vi.resetAllMocks()
})

function context(id: string) {
  return {
    project: { id, trusted: true, git: true, name: 'Project' },
    state: { tasks: [], runs: [] },
  } as unknown as Context
}
const summary = { head: 'abc', branch: 'main', commits: [], files: [] }
const point = { token: 'point', path: 'art/hero.txt', status: 'saved' }

it('recovers Undo without a selected diff and clears it after completion', async () => {
  const mock = vi.mocked(invoke)
  mock
    .mockResolvedValueOnce({ ...summary, restores: [point] })
    .mockResolvedValueOnce({ status: 'restored' })
    .mockResolvedValueOnce(summary)
  render(<ReviewPanel ctx={context('one')} />)
  fireEvent.click(await screen.findByRole('button', { name: 'Undo restore' }))
  expect(mock).toHaveBeenCalledWith('review', {
    project: 'one',
    request: expect.objectContaining({
      op: 'undoRestore',
      path: point.path,
      token: point.token,
      task: '',
    }),
  })
  await waitFor(() => expect(screen.queryByText('Undo restore')).toBeNull())
})

it('scopes an interrupted restore to the active project and protects a later save', async () => {
  const mock = vi.mocked(invoke)
  let resolve!: (v: unknown) => void
  const later = new Promise((done) => {
    resolve = done
  })
  mock
    .mockResolvedValueOnce({
      ...summary,
      restores: [{ ...point, status: 'restoring' }],
    })
    .mockImplementationOnce(() => later as Promise<never>)
  const view = render(<ReviewPanel ctx={context('one')} />)
  await screen.findByRole('button', { name: 'Retry recovery' })
  view.rerender(<ReviewPanel ctx={context('two')} />)
  expect(screen.queryByText('Retry recovery')).toBeNull()
  await act(async () => resolve({ ...summary, restores: [{ ...point, status: 'preserved' }] }))
  await screen.findByText(/Kept your newer changes/)
  expect(screen.queryByText('Undo restore')).toBeNull()
  expect(screen.queryByText('Retry recovery')).toBeNull()
})
