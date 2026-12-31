import { useMemo, useState } from 'react'
import { readScene, sceneChanges, type SceneNode, type Point } from './scene'

type View = 'canvas' | 'top' | 'front' | 'side'
const views: Record<View, string> = {
  canvas: '2D · X / Y',
  top: 'Top · X / Z',
  front: 'Front · X / Y',
  side: 'Side · Z / Y',
}
const color = {
  Moved: '#f0c684',
  Edited: '#9ccaff',
  Added: '#91e7ba',
  Removed: '#f6a8aa',
  Unchanged: '#8c96a4',
}
const nodeName = (n: SceneNode) => (n.path === '.' ? n.name : n.path)
const coords = (n: SceneNode) =>
  n.point
    ?.slice(0, n.dimension)
    .map((n) => Number(n.toFixed(4)))
    .join(', ')
const visible = (view: View, n: SceneNode) => n.point && n.dimension === (view === 'canvas' ? 2 : 3)
function project(view: View, [x, y, z]: Point) {
  if (view === 'canvas') return [x, y]
  if (view === 'top') return [x, z]
  return [view === 'side' ? z : x, -y]
}
function scale(nodes: SceneNode[], view: View) {
  const points = nodes.filter((n) => visible(view, n)).map((n) => project(view, n.point!))
  const xs = points.map((p) => p[0]),
    ys = points.map((p) => p[1])
  const left = Math.min(...xs, 0),
    right = Math.max(...xs, 0)
  const upper = Math.min(...ys, 0),
    lower = Math.max(...ys, 0)
  const zoom = Math.min(270 / Math.max(right - left, 0.0001), 134 / Math.max(lower - upper, 0.0001))
  return (p: Point) => {
    const [x, y] = project(view, p)
    return [156 + (x - (right + left) / 2) * zoom, 89 + (y - (upper + lower) / 2) * zoom]
  }
}

export function SceneComparison({ before, after }: { before?: string; after?: string }) {
  const [index, choose] = useState<number>()
  const [plane, setView] = useState<View>()
  const { rows, all, issue } = useMemo(() => {
    const left = readScene(before),
      right = readScene(after)
    return {
      rows: sceneChanges(left, right),
      all: left.nodes.concat(right.nodes),
      issue: left.issue || right.issue,
    }
  }, [before, after])
  if (issue) return <p className="warning">{issue} Review the source below.</p>
  if (!rows.length) return null
  const options = (Object.keys(views) as View[]).filter((v) => all.some((n) => visible(v, n)))
  const selected =
    index ??
    Math.max(
      0,
      rows.findIndex((row) => row.change !== 'Unchanged'),
    )
  const choice = rows[selected]
  const focus = choice?.after ?? choice?.before
  const view = plane ?? (focus?.dimension === 2 ? 'canvas' : options[0])
  const plot = scale(all, view)
  const [x0, y0] = plot([0, 0, 0])
  const counts = (Object.keys(color) as Array<keyof typeof color>)
    .filter((c) => c !== 'Unchanged')
    .map((c) => ({ count: rows.filter((row) => row.change === c).length, change: c }))
    .filter((v) => v.count)
  const missing = all.filter((n) => n.dimension && !n.point).length
  function layout(side: 'before' | 'after', title: string) {
    const current = choice?.[side]
    const marking = rows.flatMap((row, i) => {
      const node = row[side]
      if (!node || !visible(view, node)) return []
      const [x, y] = plot(node.point!)
      return [{ i, node, x, y, tint: color[row.change], change: row.change }]
    })
    const markers = new Map(marking.map((p) => [p.node.path, p]))
    return (
      <div className="scene-side">
        <h4>{title}</h4>
        {marking.length > 0 && (
          <svg role="img" aria-label={title + ' scene layout'} viewBox="0 0 312 178">
            <path d={'M' + x0 + ' 0V178 M0 ' + y0 + 'H312'} stroke="#555e71" strokeDasharray="3 5" />
            {marking.map((p) => {
              const parent = markers.get(p.node.parent ?? '')
              return (
                parent && (
                  <line key={p.i} x1={p.x} y1={p.y} x2={parent.x} y2={parent.y} stroke="#5d697c" />
                )
              )
            })}
            {marking
              .sort((a, b) => Number(a.i === selected) - Number(b.i === selected))
              .map((p) => (
                <g
                  key={p.i}
                  transform={'translate(' + p.x + ' ' + p.y + ')'}
                  data-selected={p.i === selected}
                >
                  <title>{nodeName(p.node) + ' · ' + p.change + ' · ' + coords(p.node)}</title>
                  {p.i === selected && (
                    <circle r="10" fill="#141a22" stroke={p.tint} strokeWidth="1.75" />
                  )}
                  <circle r={p.i === selected ? 5 : 3.75} fill={p.tint} />
                </g>
              ))}
          </svg>
        )}
        {current ? (
          <>
            <strong>{nodeName(current)}</strong>
            <span>
              {current.type} · line {current.line}
            </span>
            {current.point && <code>{coords(current)}</code>}
          </>
        ) : (
          <span>Absent</span>
        )}
      </div>
    )
  }
  return (
    <section className="scene-map">
      <div className="row">
        <h3>Scene layout</h3>
        {options.length > 1 && (
          <select aria-label="Projection" value={view} onChange={(e) => setView(e.target.value as View)}>
            {options.map((v) => (
              <option key={v} value={v}>
                {views[v]}
              </option>
            ))}
          </select>
        )}
      </div>
      <div className="scene-summary">
        {counts.length
          ? counts.map(({ count, change }) => (
              <span key={change} style={{ color: color[change] }}>
                {count} {change.toLowerCase()}
              </span>
            ))
          : 'No saved node changes'}
      </div>
      <select
        aria-label="Inspect scene node"
        value={selected}
        onChange={(e) => {
          const i = Number(e.target.value)
          choose(i)
          const dim = (rows[i].after ?? rows[i].before)?.dimension
          if (dim === 2) setView('canvas')
          if (dim === 3 && view === 'canvas') setView('top')
        }}
      >
        {rows.map((r, i) => (
          <option key={i} value={i}>
            {r.change} · {nodeName((r.after ?? r.before)!)}
          </option>
        ))}
      </select>
      <div className="scene-pair">
        {layout('before', 'Before')}
        {layout('after', 'After')}
      </div>
      {missing > 0 && (
        <p className="warning">
          {missing} saved {missing === 1 ? 'position' : 'positions'} could not be plotted.
        </p>
      )}
      <small>
        Saved node origins at the same scale. Scripts, meshes and inherited content are omitted. Use a
        capture to compare rendered results.
      </small>
    </section>
  )
}
