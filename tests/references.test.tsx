// @vitest-environment jsdom
import React from 'react'
import type { Context } from '../src/App'
import { act, cleanup, render, renderHook, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { Preview, useFileChoices } from '../src/References'
import { emptyDraft, type Chip, type Project } from '../src/model'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => {
  cleanup()
  vi.resetAllMocks()
})

function deferredHits() {
  let resolve!: (hits: Chip[]) => void
  const promise = new Promise<Chip[]>((done) => {
    resolve = done
  })
  return { resolve, promise }
}

const match = (id: string, indexed: number, term: string) =>
  useFileChoices({ id, indexed } as Project, {
    ...emptyDraft(),
    text: term,
    selection: [term.length, term.length],
  })
const file = (id: string): Chip => ({ type: 'file', id, label: id })

it('rechecks after indexing, ignores a delayed reply and immediately drops the previous project', async () => {
  const first = deferredHits()
  const second = deferredHits()
  vi.mocked(invoke)
    .mockReturnValueOnce(first.promise)
    .mockResolvedValueOnce([file('alpha.rs')])
    .mockReturnValueOnce(second.promise)
  const view = renderHook(({ id, index }) => match(id, index, '@alpha:2-3'), {
    initialProps: { id: 'one', index: 1 },
  })
  view.rerender({ id: 'one', index: 2 })
  await waitFor(() => expect(view.result.current[0]?.chip?.range).toBe('2-3'))
  await act(async () => first.resolve([file('old.rs')]))
  expect(view.result.current[0]?.chip?.id).toBe('alpha.rs')
  view.rerender({ id: 'two', index: 2 })
  expect(view.result.current).toEqual([])
  await act(async () => second.resolve([file('alpha.py')]))
  expect(view.result.current[0]?.chip?.id).toBe('alpha.py')
  expect(invoke).toHaveBeenLastCalledWith('search_files', {
    project: 'two',
    query: 'alpha',
    limit: 70,
  })
})

it('never shows file matches with an earlier line range while the new search loads', async () => {
  const retry = deferredHits()
  vi.mocked(invoke)
    .mockResolvedValueOnce([file('notes.md')])
    .mockReturnValueOnce(retry.promise)
  const view = renderHook((at) => match('same', 1, at), { initialProps: '@notes:3' })
  await waitFor(() => expect(view.result.current[0]?.chip?.range).toBe('3'))
  view.rerender('@notes:31')
  expect(view.result.current).toEqual([])
  await act(async () => retry.resolve([file('notes.md')]))
  expect(view.result.current[0]?.chip?.range).toBe('31')
  view.rerender('done')
  expect(view.result.current).toEqual([])
})

it('drops suggestions when Reading changes even while the new lookup is pending', async () => {
  const retry = deferredHits()
  vi.mocked(invoke)
    .mockResolvedValueOnce([file('notes.md')])
    .mockReturnValueOnce(retry.promise)
  const view = renderHook(
    (permission) =>
      useFileChoices({ id: 'same', indexed: 4, permission } as Project, {
        ...emptyDraft(),
        text: '@note',
        selection: [5, 5],
      }),
    { initialProps: 2 },
  )
  await waitFor(() => expect(view.result.current[0]?.chip?.id).toBe('notes.md'))
  view.rerender(3)
  expect(view.result.current).toEqual([])
  await act(async () => retry.resolve([]))
  expect(invoke).toHaveBeenCalledTimes(2)
})

it('drops the displayed historical image when permissions change and ignores a late result', async () => {
  Object.defineProperties(HTMLDialogElement.prototype, {
    showModal: {
      configurable: true,
      value: function (this: HTMLDialogElement) {
        this.open = true
      },
    },
    close: {
      configurable: true,
      value: function (this: HTMLDialogElement) {
        this.open = false
      },
    },
  })
  const chip: Chip = {
    ...file('mark.png'),
    project: 'one',
    mime: 'image/png',
    snapshot: 'previous',
    digest: 'image-id',
  }
  let finish!: (url: string) => void
  const pending = new Promise<string>((resolve) => {
    finish = resolve
  })
  vi.mocked(invoke)
    .mockResolvedValueOnce('data:image/png;base64,AA==')
    .mockReturnValueOnce(pending)
    .mockRejectedValueOnce(Error('Read is prohibited by your restrictions.'))
  const dialog = (permission: number) => (
    <Preview
      chip={chip}
      draft={emptyDraft()}
      close={vi.fn()}
      replace={vi.fn()}
      ctx={
        {
          scope: { project: 'one' },
          project: { id: 'one', permission },
        } as Context
      }
    />
  )
  const view = render(dialog(1))
  await waitFor(() => expect(view.container.querySelector('img')).toBeTruthy())
  view.rerender(dialog(2))
  expect(view.container.querySelector('img')).toBeNull()
  await waitFor(() => expect(invoke).toHaveBeenCalledTimes(2))
  view.rerender(dialog(3))
  await view.findByText(/Read is prohibited/)
  await act(async () => finish('data:image/png;base64,AQ=='))
  expect(view.container.querySelector('img')).toBeNull()
})
