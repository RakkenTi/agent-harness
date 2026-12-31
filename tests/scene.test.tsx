// @vitest-environment jsdom
import { afterEach, expect, it } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { readScene, sceneChanges } from '../src/scene'
import { SceneComparison } from '../src/SceneComparison'

afterEach(cleanup)

const tower = [
  '[gd_scene format=3]',
  '[node name="Harbor" type="Node3D" unique_id=1]',
  '[node name="Tower" type="Node3D" parent="." unique_id=2]',
  'transform = Transform3D(0,0,1, 0,1,0, -1,0,0, 12, 1, -4)',
  '[node name="Lens" type="Marker3D" parent="Tower" unique_id=3]',
  'position = Vector3(2, 4, 1)',
  '[node name="Buoy" type="Node3D" parent="."]',
  'position = Vector3(-6, 0, 2)',
].join('\n')
const moved = tower.replace('12, 1, -4', '10, 2, -2').replace('Lens', 'Lamp').replace('Buoy', 'Bell')

it('reads the saved row-major Transform3D and composes the child origin', () => {
  const graph = readScene(tower)
  expect(graph.nodes.map((n) => n.path)).toEqual(['.', 'Tower', 'Tower/Lens', 'Buoy'])
  expect(graph.nodes[2].point).toEqual([13, 5, -6])
  const rows = sceneChanges(graph, readScene(moved))
  expect(rows.find((x) => x.before?.name === 'Lens')).toMatchObject({
    change: 'Moved',
    after: { name: 'Lamp', point: [11, 6, -4] },
  })
  expect(rows.filter((x) => x.change === 'Added').map((x) => x.after?.name)).toEqual(['Bell'])
  expect(rows.filter((x) => x.change === 'Removed').map((x) => x.before?.name)).toEqual(['Buoy'])
})
it('uses columns for Transform2D, accounts for top_level and distinguishes content edits', () => {
  const source = [
    '[gd_scene format=3]',
    '[node name="Base" type="Node2D"]',
    'transform = Transform2D(0, 3, -2, 0, 10, 20)',
    '[node name="Child" type="Sprite2D" parent="."]',
    'position = Vector2(1, 2)',
    '[node name="Independent" type="Sprite2D" parent="."]',
    'top_level = true',
    'position = Vector2(0, -2e1)',
  ].join('\n')
  const graph = readScene(source)
  expect(graph.nodes[1].point).toEqual([6, 23, 0])
  expect(graph.nodes[2].point).toEqual([0, -20, 0])
  expect(
    sceneChanges(graph, readScene(source + '\nvisible = false')).find(
      (row) => row.before?.name === 'Independent',
    )?.change,
  ).toBe('Edited')
})
it('treats arbitrary source as data and indicates incomplete or missing coordinates', () => {
  const bad = tower.replace('Vector3(2, 4, 1)', 'Vector3(NaN, 0, 1)').replace('Buoy', '<img src=x>')
  expect(readScene(bad).nodes[2].point).toBeUndefined()
  expect(readScene(tower.replace('parent="Tower"', 'parent="Missing"')).nodes[2].point).toBeUndefined()
  render(<SceneComparison before={tower} after={bad} />)
  expect(document.querySelector('img')).toBeNull()
  expect(screen.getByText(/could not be plotted/)).toBeTruthy()
})
it('compares both revisions on the same scale and exposes changed nodes to the keyboard', () => {
  render(<SceneComparison before={tower} after={moved} />)
  expect(screen.getByRole('img', { name: 'Before scene layout' })).toBeTruthy()
  expect(screen.getByRole('img', { name: 'After scene layout' })).toBeTruthy()
  const select = screen.getByRole('combobox', { name: 'Inspect scene node' })
  const option = screen.getByRole('option', { name: /Tower\/Lamp/ }) as HTMLOptionElement
  fireEvent.change(select, { target: { value: option.value } })
  expect(screen.getByText('Tower/Lens')).toBeTruthy()
  expect(screen.getByText('11, 6, -4')).toBeTruthy()
  const view = screen.getByRole('combobox', { name: 'Projection' })
  fireEvent.change(view, { target: { value: 'front' } })
  expect(document.querySelectorAll('svg [data-selected="true"]')).toHaveLength(2)
})
it('handles one-sided scenes and limits diagnostics on oversized or malformed content', () => {
  render(<SceneComparison after={tower} />)
  expect(screen.getByText(/4 added/)).toBeTruthy()
  expect(screen.queryByRole('img', { name: 'Before scene layout' })).toBeNull()
  expect(readScene('x'.repeat(530000)).issue).toBeTruthy()
  expect(readScene('[node name="Test" parent="No root"]').issue).toBeTruthy()
})
