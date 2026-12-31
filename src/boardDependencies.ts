import { isChanged, sourceKey, type Card, type Link } from './boardModel'

// Only a current approval with a fully approved ancestry resolves a dependency.
// Simulated approval is confined to the separate human approval button.
export function dependencyGraph(cards: Card[], links: Map<string, Link>) {
  const byId = new Map(cards.map((c) => [c.id, c]))
  const next = new Map<string, Card[]>()
  const changed = new Set<string>()
  const outdated = new Set<string>()
  for (const card of cards) {
    if (isChanged(card, links.get(sourceKey(card)))) changed.add(card.id)
    for (const id of card.dependencies) {
      if (
        card.decision === 'approve' &&
        (card.prerequisiteApprovals?.[id] ?? '') !== (byId.get(id)?.approvalBatch ?? '')
      )
        outdated.add(card.id)
      const list = next.get(id) ?? []
      list.push(card)
      next.set(id, list)
    }
  }
  // Unmatched prerequisites and cycles never enter the resolved set.
  function resolvedAfter(approving?: Set<string>) {
    const remaining = new Map(cards.map((c) => [c.id, c.dependencies.length]))
    const queue = cards.filter((c) => !c.dependencies.length)
    const result = new Set<string>()
    for (const c of queue) {
      if (
        changed.has(c.id) ||
        !(
          (c.status === 'complete' &&
            c.decision === 'approve' &&
            !outdated.has(c.id) &&
            !c.dependencies.some((id) => approving?.has(id))) ||
          (c.status === 'review' && approving?.has(c.id))
        )
      )
        continue
      result.add(c.id)
      for (const child of next.get(c.id) ?? []) {
        const count = remaining.get(child.id)! - 1
        remaining.set(child.id, count)
        if (!count) queue.push(child)
      }
    }
    return result
  }
  const resolved = resolvedAfter()
  const missing = (c: Card) => c.dependencies.filter((id) => !byId.has(id))
  const waiting = (c: Card) => c.dependencies.filter((id) => !resolved.has(id))
  function why(c: Card) {
    if (outdated.has(c.id)) return 'A prerequisite was approved again. Reopen this task for review.'
    if (c.status === 'complete' || c.decision === 'approve')
      return 'Reopen this completed task first.'
    if (changed.has(c.id)) return 'Review the changed or unavailable source first.'
    if (missing(c).length) return 'A prerequisite is unavailable.'
    if (waiting(c).length) return 'Waiting for approved prerequisites.'
    return ''
  }
  const ready = new Set(cards.filter((c) => !why(c)).map((c) => c.id))
  const blockers = new Set(
    cards.filter((c) => next.has(c.id) && !resolved.has(c.id)).map((c) => c.id),
  )
  function upstream(card: Card) {
    const found = new Set([card.id])
    const queue = [card]
    for (const c of queue)
      for (const id of waiting(c)) {
        const p = byId.get(id)
        if (p && !found.has(id)) {
          found.add(id)
          queue.push(p)
        }
      }
    return queue.slice(1)
  }
  function canApprove(items: Card[]) {
    const done = resolvedAfter(new Set(items.map((c) => c.id)))
    return items.length > 0 && items.every((c) => c.status === 'review' && done.has(c.id))
  }
  return {
    byId,
    next,
    changed,
    outdated,
    ready,
    blockers,
    waiting,
    why,
    upstream,
    canApprove,
    resolved,
  }
}
export type Graph = ReturnType<typeof dependencyGraph>
