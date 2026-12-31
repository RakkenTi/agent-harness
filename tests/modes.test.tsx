// @vitest-environment jsdom
import React from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { render, screen, fireEvent, cleanup } from '@testing-library/react'
import { AstraPicker } from '../src/Astra'
import { diffRows } from '../src/Review'
import { commandChoices } from '../src/Commands'
import type { Options } from '../src/model'
afterEach(cleanup)
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async () => ({ resolvedMode: 'persistent', modeReason: 'New art' })),
}))
const defaults: Options = {
  mode: 'auto',
  count: 3,
  effort: 'high',
  access: 'write',
  priority: 'normal',
  route: 'auto',
}
it('hides manual and resolved Persistent reasoning and exposes separate worker overrides', async () => {
  const patch = vi.fn()
  const panel = (config: Partial<Options>) => (
    <AstraPicker text="New art" options={{ ...defaults, ...config }} patch={patch} />
  )
  const view = render(panel({ astra: 'auto' }))
  await screen.findByText(/New art/)
  expect(screen.queryByRole('combobox', { name: 'Reasoning' })).toBeNull()
  view.rerender(panel({ astra: 'persistent' }))
  expect(screen.queryByRole('combobox', { name: 'Reasoning' })).toBeNull()
  view.rerender(panel({ astra: 'standard' }))
  expect(screen.getByRole('combobox', { name: 'Reasoning' })).toBeTruthy()
  view.rerender(panel({ mode: 'swarm', workerModes: { 2: 'standard' } }))
  fireEvent.click(screen.getByText('Per-worker overrides'))
  fireEvent.change(screen.getByRole('combobox', { name: 'Worker 1' }), {
    target: { value: 'persistent' },
  })
  expect(patch).toHaveBeenCalledWith({ workerModes: { 1: 'persistent', 2: 'standard' } })
})
it('maps deleted and inserted lines in both diff views', () => {
  const hunk = '@@ -7,3 +7,4 @@\n old\n-minus\n+plus\n+extra\n after\n'
  const split = diffRows(hunk, true).out
  expect(split.map((parts) => parts.map((p) => p?.number))).toEqual([
    [7, 7],
    [8, 8],
    [undefined, 9],
    [9, 10],
  ])
  expect(diffRows(hunk, false).out.map((v) => v[0]?.text)).toEqual([
    'old',
    'minus',
    'plus',
    'extra',
    'after',
  ])
})
it('gives the active project command precedence and never runs skill text', () => {
  const commands = commandChoices(
    [{ name: 'skill-grid', source: '.agents/skills/grid/SKILL.md', type: 'Skill' }],
    [
      { id: 'global', name: 'build', template: 'Other', project: '' },
      { id: 'local', name: 'build', template: 'Local', project: 'a' },
      { id: 'secret', name: 'hidden', template: 'No', project: 'b' },
    ],
    'a',
  )
  expect(commands).toHaveLength(2)
  expect(commands[0].insert).toEqual('Local')
  expect(commands[1].command).toBe('inspect')
  expect(commands[1].insert).toBeUndefined()
})

it('keeps individual assignments when changing the team default and ignores overrides outside the active count', () => {
  const patch = vi.fn()
  const workerModes = { 1: 'standard' as const, 3: 'persistent' as const }
  const panel = (count: number) => (
    <AstraPicker
      text="Review the map"
      options={{ ...defaults, mode: 'swarm', count, workerModes }}
      patch={patch}
    />
  )
  const app = render(panel(3))
  fireEvent.change(screen.getByRole('combobox', { name: 'Default for workers' }), {
    target: { value: 'persistent' },
  })
  expect(patch).toHaveBeenCalledWith({ astra: 'persistent' })
  expect(screen.queryByRole('combobox', { name: 'Standard reasoning' })).toBeNull()
  app.rerender(panel(2))
  expect(screen.getByRole('combobox', { name: 'Standard reasoning' })).toBeTruthy()
})
