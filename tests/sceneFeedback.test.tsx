// @vitest-environment jsdom
import { createHash, webcrypto } from 'node:crypto'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { SceneFeedback } from '../src/SceneFeedback'
import { inspectEditorReport, sceneFeedback } from '../src/creativeFeedback'

beforeEach(() => vi.stubGlobal('crypto', webcrypto))
afterEach(() => { cleanup(); vi.unstubAllGlobals() })
const godot = {
  format: 'agent-scene/1', engine: 'godot', scene: 'res://room.tscn', frame: 124,
  nodes: [{ path: 'Enemy/Hand', type: 'Node2D', scripts: ['private script'] }],
  validation: { ok: true },
  playtest: {
    format: 'agent-playtest/1', status: 'passed', errorCount: 0, frames: 120, p95FrameMs: 16,
    checks: [{ ok: true, detail: 'private check' }], sceneSha256: 'f'.repeat(64),
  },
}
function fixture(data: unknown) {
  const bytes = new TextEncoder().encode(JSON.stringify(data))
  return { size: bytes.length, name: 'private.json', arrayBuffer: async () => bytes.buffer } as File
}
it('keeps playtest details local and stages only one selected node bound to the original report', async () => {
  const stage = vi.fn()
  render(<SceneFeedback full={false} stage={stage} />)
  fireEvent.click(screen.getByText('Blender and Godot reports'))
  fireEvent.change(screen.getByLabelText('Editor report'), { target: { files: [fixture(godot)] } })
  await screen.findByText(/Reported passed.*p95 16 ms/)
  fireEvent.change(screen.getByLabelText('Editor target'), { target: { value: '1' } })
  fireEvent.change(screen.getByLabelText('Editor feedback'), { target: { value: 'Adjust pose' } })
  expect(stage).not.toHaveBeenCalled()
  expect((screen.getByLabelText('Editor target') as HTMLSelectElement).disabled).toBe(true)
  fireEvent.click(screen.getByText('Stage editor note'))
  const note = stage.mock.calls[0][0]
  expect(JSON.parse(note.data)).toEqual({
    scene: 'res://room.tscn', frame: 124, engine: 'godot', target: 'Enemy/Hand',
    text: 'Adjust pose', sceneSha256: 'f'.repeat(64),
    reportSha256: createHash('sha256').update(JSON.stringify(godot)).digest('hex'),
  })
  expect(JSON.stringify(note)).not.toMatch(/private|passed/)
})
it('supports Blender targets and recorded times without claiming render completion', async () => {
  const scene = await inspectEditorReport(fixture({
    format: 'agent-scene/1', engine: 'blender', scene: 'Scene', frame: -1,
    nodes: [{ name: 'Lamp', type: 'LIGHT', ops: ['private'] }],
  }))
  expect(scene.items[1].label).toBe('Lamp · LIGHT')
  const render = await inspectEditorReport(fixture({
    format: 'agent-renders/1',
    jobs: [{ scene: 'Scene', started: '2026-12-31T01:02:03', status: 'cancelled',
      count: 1, frames: [{ frame: 23, seconds: 1.3 }] }],
  }))
  expect(render.items[1].label).toMatch(/cancelled.*Frame 23/)
  const note = sceneFeedback(render.items[1], 'Lighting')
  expect(JSON.parse(note.data)).toMatchObject({ frame: 23, seconds: 1.3, reportSha256: render.digest })
  expect(() => sceneFeedback(render.items[1], 'Bearer synthetic')).toThrow()
})
it('rejects misleading playtest status, duplicate targets, absolute paths and edit requests', async () => {
  for (const value of [
    { playtest: { ...godot.playtest, errorCount: 1 } },
    { nodes: [...godot.nodes, ...godot.nodes] },
    { scene: 'res://../private' },
    { format: 'agent-scene-edit/1' },
  ]) await expect(inspectEditorReport(fixture({ ...godot, ...value }))).rejects.toThrow()
})
