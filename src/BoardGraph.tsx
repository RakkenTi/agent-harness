import { useId, useRef, useState, type KeyboardEvent } from 'react'
import { ArrowRight, ArrowLeft, Network } from 'lucide-react'
import type { Graph } from './boardDependencies'
import { lanes, actions, type Card } from './boardModel'

type Props = {
  cards: Card[]
  visible: Card[]
  chosen: Card[]
  graph: Graph
  names: Map<string, string>
  select: (cards: Card[]) => void
}
export function BoardGraph(props: Props) {
  const { visible, graph, chosen, select } = props
  const [expanded, show] = useState(false)
  const id = useId()
  const ready = visible.filter((c) => graph.ready.has(c.id))
  const blockers = visible.filter((c) => graph.blockers.has(c.id))
  function batch(label: string, rows: Card[]) {
    return (
      <button type="button" disabled={!rows.length} onClick={() => select(rows.slice(0, 100))}>
        {label} · {rows.length > 100 ? 'First 100 of ' : ''}
        {rows.length}
      </button>
    )
  }
  return (
    <div className="board-map">
      <div className="board-row">
        <button
          type="button"
          aria-controls={id}
          aria-expanded={expanded}
          onClick={() => show(!expanded)}
        >
          <Network />
          Dependencies
        </button>
        {batch('Select ready', ready)}
        {batch('Select blockers', blockers)}
      </div>
      <small>
        Ready means open with current sources and approved prerequisites. Blockers are unresolved
        prerequisites. Selection uses visible cards only.
      </small>
      <div id={id} hidden={!expanded}>
        {expanded && <Traversal {...props} key={chosen.length === 1 ? chosen[0].id : ''} />}
      </div>
    </div>
  )
}

function Traversal({ cards, chosen, graph, names, select }: Props) {
  const initial = chosen[0] ?? cards.find((c) => c.dependencies.length > 0) ?? cards[0]
  const [trail, set] = useState([initial.id])
  const card = graph.byId.get(trail.at(-1)!) ?? initial
  const center = useRef<HTMLButtonElement>(null)
  const menu = useRef<HTMLDivElement>(null)
  const needed = card.dependencies.map((id) => graph.byId.get(id))
  const unlocks = graph.next.get(card.id) ?? []
  const upstream = graph.upstream(card)
  const describe = (c: Card) => {
    const state = actions[c.decision] || lanes[c.status]
    const status = graph.changed.has(c.id)
      ? 'Source needs review'
      : graph.outdated.has(c.id)
        ? 'Prerequisite approved again'
        : graph.waiting(c).length
          ? 'Waiting on ' + graph.waiting(c).length
          : graph.ready.has(c.id)
            ? 'Ready'
            : graph.resolved.has(c.id)
              ? 'Resolved'
              : 'Unresolved'
    return state + ' · ' + status
  }
  function move(path: string[]) {
    set(path.slice(-100))
    center.current?.focus()
  }
  function keys(e: KeyboardEvent<HTMLDivElement>) {
    const source = e.target as HTMLElement
    const col = source.dataset.column
    if (!col || e.altKey || e.ctrlKey || e.metaKey) return
    const columns = ['needs', 'focus', 'unlocks']
    const nodes = (key: string) =>
      Array.from(
        menu.current?.querySelectorAll<HTMLButtonElement>('[data-column="' + key + '"]') ?? [],
      )
    const group = nodes(col)
    const index = group.indexOf(source as HTMLButtonElement)
    let target: HTMLButtonElement | undefined
    switch (e.key) {
      case 'ArrowLeft':
        target = nodes(columns[columns.indexOf(col) - 1])[0]
        break
      case 'ArrowRight':
        target = nodes(columns[columns.indexOf(col) + 1])[0]
        break
      case 'ArrowUp':
        target = group[index - 1]
        break
      case 'ArrowDown':
        target = group[index + 1]
        break
      case 'Home':
        target = group[0]
        break
      case 'End':
        target = group.at(-1)
        break
      default:
        return
    }
    if (target) {
      e.preventDefault()
      target.focus()
    }
  }
  function side(label: string, group: (Card | undefined)[], col: string) {
    return (
      <section aria-label={label}>
        <strong>
          {label} · {group.length}
        </strong>
        {!group.length && <small>None</small>}
        {group.map((c, i) =>
          c ? (
            <button
              key={c.id}
              type="button"
              data-column={col}
              aria-label={'Follow ' + label.toLowerCase() + ' ' + names.get(c.id)}
              onClick={() => move([...trail, c.id])}
            >
              <span>{names.get(c.id)}</span>
              <small>{describe(c)}</small>
            </button>
          ) : (
            <small key={i} className="warning">
              Missing prerequisite
            </small>
          ),
        )}
      </section>
    )
  }
  return (
    <section className="board-box" aria-label="Dependency graph">
      <div className="board-row">
        <button type="button" disabled={trail.length < 2} onClick={() => move(trail.slice(0, -1))}>
          <ArrowLeft />
          Back
        </button>
        <select aria-label="Focus task" value={card.id} onChange={(e) => set([e.target.value])}>
          {cards.map((c) => (
            <option value={c.id} key={c.id}>
              {names.get(c.id)}
            </option>
          ))}
        </select>
      </div>
      <small>
        Explore all project tasks. Use arrows to move between nodes and Enter to follow a link.
        Exploring keeps the review selection unchanged.
      </small>
      <div className="board-graph" onKeyDown={keys} ref={menu}>
        {side('Prerequisites', needed, 'needs')}
        <ArrowRight aria-hidden="true" />
        <section aria-label="Focused task" aria-live="polite">
          <strong>Focus</strong>
          <button ref={center} type="button" data-column="focus" onClick={() => select([card])}>
            <span>{names.get(card.id)}</span>
            <small>{describe(card)}</small>
            <span>Inspect this task</span>
          </button>
        </section>
        <ArrowRight aria-hidden="true" />
        {side('Dependents', unlocks, 'unlocks')}
      </div>
      {upstream.length > 0 && (
        <button type="button" onClick={() => select(upstream.slice(0, 100))}>
          Select upstream blockers · {upstream.length > 100 ? 'First 100 of ' : ''}
          {upstream.length}
        </button>
      )}
    </section>
  )
}
