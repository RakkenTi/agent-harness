// A static map of saved origins. Scene scripts, resources and inherited scenes
// are never imported in the review UI. Git remains the only data source.
export type Point = [number, number, number]
type Frame = { origin: Point; axes: Point[] }
type Dimension = 2 | 3
export type SceneNode = {
  name: string
  path: string
  parent?: string
  type: string
  uid?: string
  dimension?: Dimension
  point?: Point
  content: string
  line: number
}
export type SceneGraph = { nodes: SceneNode[]; issue?: string }
type Row = {
  before?: SceneNode
  after?: SceneNode
  change: 'Added' | 'Removed' | 'Moved' | 'Edited' | 'Unchanged'
}

const unit: Frame = {
  origin: [0, 0, 0],
  axes: [
    [1, 0, 0],
    [0, 1, 0],
    [0, 0, 1],
  ],
}
const vector = (axes: Point[], v: Point): Point =>
  axes.map((a) => a[0] * v[0] + a[1] * v[1] + a[2] * v[2]) as Point
function compose(parent: Frame, local: Frame): Frame {
  const shift = vector(parent.axes, local.origin)
  return {
    origin: parent.origin.map((v, i) => v + shift[i]) as Point,
    axes: parent.axes.map(
      (row) =>
        [0, 1, 2].map(
          (i) => row[0] * local.axes[0][i] + row[1] * local.axes[1][i] + row[2] * local.axes[2][i],
        ) as Point,
    ),
  }
}

function numbers(field: string, kind: string, count: number) {
  if (!field.startsWith(kind + '(') || !field.endsWith(')')) return
  const v = field
    .slice(kind.length + 1, -1)
    .split(',')
    .map((x) => x.trim())
  if (
    v.length !== count ||
    v.some(
      (n) => !/^[-+]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i.test(n) || !Number.isFinite(Number(n)),
    )
  )
    return
  return v.map(Number)
}

function readFrame(dimension: Dimension, props: Map<string, string>): Frame | undefined {
  const raw = props.get('transform')
  if (raw !== undefined) {
    // Variant text serializes 2D by column, 3D basis by row and then origin.
    if (dimension === 2) {
      const a = numbers(raw, 'Transform2D', 6)
      if (a)
        return {
          axes: [
            [a[0], a[2], 0],
            [a[1], a[3], 0],
            [0, 0, 1],
          ],
          origin: [a[4], a[5], 0],
        }
    } else {
      const a = numbers(raw, 'Transform3D', 12)
      if (a)
        return {
          axes: [
            [a[0], a[1], a[2]],
            [a[3], a[4], a[5]],
            [a[6], a[7], a[8]],
          ],
          origin: [a[9], a[10], a[11]],
        }
    }
    return
  }
  if (props.has('quaternion') || props.has('rotation_degrees') || props.has('basis')) return
  const value = (name: string, fallback: number[]) =>
    props.has(name) ? numbers(props.get(name)!, 'Vector' + dimension, dimension) : fallback
  const translation = value('position', [0, 0, 0])
  const scale = value('scale', [1, 1, 1])
  if (!translation || !scale) return
  const origin: Point = [translation[0], translation[1], translation[2] ?? 0]
  const [sx, sy, sz] = scale
  if (dimension === 2) {
    const a = Number(props.get('rotation') ?? '0')
    const b = a + Number(props.get('skew') ?? '0')
    return {
      origin,
      axes: [
        [Math.cos(a) * sx, -Math.sin(b) * sy, 0],
        [Math.sin(a) * sx, Math.cos(b) * sy, 0],
        [0, 0, 1],
      ],
    }
  }
  const angles = value('rotation', [0, 0, 0])
  if (!angles) return
  const order = ['xyz', 'xzy', 'yxz', 'yzx', 'zxy', 'zyx'][Number(props.get('rotation_order') ?? 2)]
  if (!order) return
  let result: Frame = { origin, axes: unit.axes }
  for (const axis of order) {
    const angle = angles['xyz'.indexOf(axis)]
    const c = Math.cos(angle),
      s = Math.sin(angle)
    const axes: Point[] =
      axis === 'x'
        ? [
            [1, 0, 0],
            [0, c, -s],
            [0, s, c],
          ]
        : axis === 'y'
          ? [
              [c, 0, s],
              [0, 1, 0],
              [-s, 0, c],
            ]
          : [
              [c, -s, 0],
              [s, c, 0],
              [0, 0, 1],
            ]
    result = compose(result, { origin: [0, 0, 0], axes })
  }
  return compose(result, {
    origin: [0, 0, 0],
    axes: [
      [sx, 0, 0],
      [0, sy, 0],
      [0, 0, sz],
    ],
  })
}

const invalid = (issue: string): SceneGraph => ({ issue, nodes: [] })
export function readScene(text?: string): SceneGraph {
  if (text === undefined) return { nodes: [] }
  if (text.length > 512 * 1024) return invalid('Scene is too large for a layout preview.')
  if (!/^\s*\[gd_scene\b/.test(text)) return invalid('Expected a Godot text scene.')
  const nodes: SceneNode[] = []
  const origins = new Map<string, { dimension?: Dimension; frame?: Frame }>()
  const lines = text.split(/\r?\n/)
  for (let i = 0; i < lines.length; i++) {
    const header = lines[i].trim()
    if (!header.startsWith('[node ')) continue
    if (nodes.length >= 1800) return invalid('This scene exceeds the 1,800 node preview limit.')
    const attrs = new Map<string, string>()
    for (const match of header.matchAll(/\s(\w+)="((?:[^"\\]|\\.)*)"/g))
      attrs.set(match[1], match[2].replace(/\\(["\\])/g, '$1'))
    const parent = attrs.get('parent'),
      name = attrs.get('name')
    if (!name || (parent === undefined) !== (nodes.length === 0))
      return invalid('The scene root or a saved node name is missing.')
    const path = parent === undefined ? '.' : parent === '.' ? name : parent + '/' + name
    if (origins.has(path)) return invalid('Repeated node paths prevent an unambiguous comparison.')
    const uid = header.match(/\bunique_id=(\d+)(?:\s|\])/)?.[1]
    const type = attrs.get('type') ?? 'Instance'
    const first = i
    const props = new Map<string, string>()
    while (i + 1 < lines.length && !/^\s*\[/.test(lines[i + 1])) {
      const line = lines[++i].trim()
      const sep = line.indexOf('=')
      if (sep > 0) props.set(line.slice(0, sep).trim(), line.slice(sep + 1).trim())
    }
    const space = type + ' ' + (props.get('transform') ?? '') + ' ' + (props.get('position') ?? '')
    const dimension: Dimension | undefined = /3D\b|Vector3\(/.test(space)
      ? 3
      : /2D\b|Vector2\(|^(TileMap|TileMapLayer|PathFollow2D)\b/.test(space)
        ? 2
        : undefined
    const node: SceneNode = {
      name,
      path,
      parent,
      type,
      uid,
      dimension,
      content: lines
        .slice(first, i + 1)
        .join('\n')
        .trim(),
      line: first + 1,
    }
    let frame: Frame | undefined
    if (dimension) {
      const prior = parent === undefined ? undefined : origins.get(parent)
      const base =
        parent === undefined || props.get('top_level') === 'true'
          ? unit
          : prior?.dimension === dimension
            ? prior.frame
            : prior && !prior.dimension
              ? unit
              : undefined
      const local = readFrame(dimension, props)
      if (base && local) {
        const world = compose(base, local)
        if (
          [...world.origin, ...world.axes.flat()].every((n) => Number.isFinite(n) && Math.abs(n) <= 1e15)
        ) {
          frame = world
          node.point = world.origin
        }
      }
    }
    origins.set(path, { dimension, frame })
    nodes.push(node)
  }
  return nodes.length ? { nodes } : invalid('No saved nodes were found.')
}

export function sceneChanges(before: SceneGraph, after: SceneGraph): Row[] {
  // Reserve exact UID matches first so swapping names cannot steal a sibling.
  const ids = (graph: SceneGraph) => {
    const seen = new Map<string, SceneNode | undefined>()
    for (const n of graph.nodes) if (n.uid) seen.set(n.uid, seen.has(n.uid) ? undefined : n)
    return seen
  }
  const oldIds = ids(before),
    newIds = ids(after)
  const oldPaths = new Map(before.nodes.map((n) => [n.path, n]))
  const paired = new Set<SceneNode>()
  const exact = new Map<SceneNode, SceneNode>()
  for (const [id, node] of newIds) {
    const old = oldIds.get(id)
    if (node && old) {
      exact.set(node, old)
      paired.add(old)
    }
  }
  const rows: Row[] = after.nodes.map((node) => {
    let old = exact.get(node)
    if (!old) {
      const found = oldPaths.get(node.path)
      if (found && !paired.has(found) && (!found.uid || !node.uid)) old = found
    }
    if (!old) return { after: node, change: 'Added' }
    paired.add(old)
    const moved =
      old.path !== node.path ||
      (old.point && node.point && old.point.some((x, i) => Math.abs(x - node.point![i]) > 1e-7))
    const edited = old.content !== node.content || !!old.point !== !!node.point
    return { before: old, after: node, change: moved ? 'Moved' : edited ? 'Edited' : 'Unchanged' }
  })
  for (const node of before.nodes) if (!paired.has(node)) rows.push({ before: node, change: 'Removed' })
  return rows
}
