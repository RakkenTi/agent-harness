import { invoke } from '@tauri-apps/api/core'
import type { Card } from './boardModel'
import type { ProviderSelection } from './model'

export type BoardSource = {
  id: string
  title: string
  versions: Map<string, number>
}

export type FileDraft = {
  board: BoardSource
  instruction: string
  provider?: ProviderSelection
}

export type DraftTarget = {
  hasDraft: () => boolean
  append: (project: string, chat: string, drafts: FileDraft[]) => void
}

// The board has already checked source availability and approval ancestry.
// Keep only revision numbers, never the contents of prerequisites or linked chats.
export function fileDrafts(
  cards: Card[],
  items: { card: Card; text: string }[],
  team?: ProviderSelection,
): FileDraft[] {
  const byId = new Map(cards.map((card) => [card.id, card]))
  return items.map(({ card, text }) => {
    const versions = new Map<string, number>()
    const queue = [card.id]
    for (const id of queue) {
      if (versions.has(id)) continue
      const entry = byId.get(id)
      if (!entry || entry.project !== card.project)
        throw Error('A prerequisite is unavailable. Reopen the board.')
      versions.set(id, entry.version)
      queue.push(...entry.dependencies)
    }
    return {
      board: { id: card.id, title: card.title, versions },
      instruction: text,
      provider: team?.team ? { team: team.team, revision: team.revision } : undefined,
    }
  })
}

export async function checkBoardSources(project: string, chat: string, sources: BoardSource[]) {
  if (!sources.length) return
  const cards = await invoke<Card[]>('portable_board', { project, chat, change: null })
  const versions = new Map(cards.filter((c) => c.project === project).map((c) => [c.id, c.version]))
  for (const source of sources)
    for (const [id, version] of source.versions)
      if (versions.get(id) !== version)
        throw Error(
          '“' +
            source.title +
            '” or a prerequisite changed. Save your edits, remove this assignment and prepare a new draft from the board.',
        )
}
