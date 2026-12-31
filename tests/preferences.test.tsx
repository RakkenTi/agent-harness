// @vitest-environment jsdom
import React from 'react'
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { PreferencesPanel } from '../src/Preferences'
import type { Context } from '../src/App'

afterEach(cleanup)

it('keeps a declined change in its own scope and clears it on retry', async () => {
  const act = vi
    .fn()
    .mockRejectedValueOnce('No change was made.')
    .mockRejectedValueOnce('Project setting changed.')
    .mockResolvedValueOnce({})
  const ctx = {
    act,
    state: { settings: [{ id: 'global', workers: 4, threshold: 0, preferencesRevision: 2 }] },
    project: { name: 'Beacon', preferencesRevision: 7 },
  } as unknown as Context
  render(<PreferencesPanel ctx={ctx} />)
  fireEvent.click(screen.getByText('Workers and context'))
  fireEvent.click(screen.getByText(/Restricted operations/))
  const reading = screen.getByLabelText('Reading') as HTMLInputElement
  fireEvent.click(reading)
  expect((await screen.findByRole('alert')).textContent).toBe('No change was made.')
  expect(reading.checked).toBe(false)
  fireEvent.change(screen.getByLabelText('Apply to'), { target: { value: 'project' } })
  expect(screen.queryByRole('alert')).toBeNull()
  fireEvent.click(reading)
  expect((await screen.findByRole('alert')).textContent).toBe('Project setting changed.')
  fireEvent.click(reading)
  await waitFor(() => expect(reading.disabled).toBe(false))
  expect(screen.queryByRole('alert')).toBeNull()
  expect(act.mock.calls.map(([v]) => [v.target, v.version, v.key, v.value])).toEqual([
    ['global', 2, 'denied', ['read']],
    ['project', 7, 'denied', ['read']],
    ['project', 7, 'denied', ['read']],
  ])
})

it('keeps manual totals, Auto and Off distinct', async () => {
  const act = vi.fn().mockResolvedValue({})
  const ctx = {
    act,
    state: { settings: [{ id: 'global', workerTokens: 300000, workers: 4, threshold: 0 }] },
    project: { name: 'Workspace' },
  } as unknown as Context
  render(<PreferencesPanel ctx={ctx} />)
  fireEvent.click(screen.getByText('Workers and context'))
  fireEvent.click(screen.getByText('Swarm and editing limits'))
  const worker = screen.getByLabelText('Tokens per worker') as HTMLSelectElement
  const run = screen.getByLabelText('Tokens per run') as HTMLSelectElement
  expect(worker.value).toBe('300000')
  expect(run.value).toBe('auto')
  fireEvent.change(worker, { target: { value: 'auto' } })
  await waitFor(() =>
    expect(act).toHaveBeenCalledWith(expect.objectContaining({ key: 'workerTokens', value: null })),
  )
  fireEvent.change(run, { target: { value: '0' } })
  await waitFor(() =>
    expect(act).toHaveBeenCalledWith(expect.objectContaining({ key: 'runTokens', value: 0 })),
  )
})
