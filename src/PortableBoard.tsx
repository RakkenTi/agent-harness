import { invoke } from '@tauri-apps/api/core'
import { useEffect, useMemo, useState } from 'react'
import { ProjectBoard } from './Board'
import type { BoardDrafts } from './BoardDrafts'
import type { Card, Edit, Link } from './boardModel'
import { errorText, type ProviderSelection } from './model'
import { fileDrafts, type FileDraft } from './PortableBoardAssignments'
import { bytes } from './libraryModel'

type Props = {
  windowDrafts?: { store: BoardDrafts; folder: string }
  project: string
  chat: string
  chats: { id: string; project: string }[]
  messages: { id: number; role: string; text: string }[]
  draft: string
  append: (draft: string) => void
  openChat: (id: string) => void
  editFiles?: (drafts: FileDraft[]) => void
  chatTeam?: ProviderSelection
}

function board(project: string, chat: string, items?: Edit[]) {
  return invoke<Card[]>('portable_board', { project, chat, change: items ? { items } : null })
}

function InspectMessage({ card, onLoad }: { card: Card; onLoad: (link: Link) => void }) {
  const [busy, wait] = useState(false)
  const [error, report] = useState('')
  async function inspect() {
    wait(true)
    report('')
    try {
      // Request one existing transcript page. Retain only the exact authored
      // message for this dialog, without navigating or changing chat history.
      const page = await invoke<Pick<Props, 'project' | 'chat' | 'messages'>>('portable_snapshot', {
        chat: card.chat,
        before: card.sourceVersion + 1,
      })
      const m = page.messages.find((m) => String(m.id) === card.reference)
      if (
        page.project !== card.project ||
        page.chat !== card.chat ||
        !m ||
        m.id !== card.sourceVersion ||
        !['note', 'user'].includes(m.role)
      )
        throw new Error('This source is unavailable. Open the original conversation to check it.')
      onLoad({
        source: 'message',
        id: card.reference,
        version: m.id,
        label: m.text,
        status: m.role === 'note' ? 'Local note' : 'Linked request',
        available: true,
      })
    } catch (error) {
      report(errorText(error))
    } finally {
      wait(false)
    }
  }
  return (
    <>
      <button disabled={busy} onClick={inspect}>
        Load linked message
      </button>
      {error && <small role="alert">{error}</small>}
    </>
  )
}

function DraftFiles({
  items,
  cards,
  editFiles,
  chatTeam,
}: {
  items: { card: Card; text: string }[]
  cards: Card[]
  editFiles: (drafts: FileDraft[]) => void
  chatTeam?: ProviderSelection
}) {
  const [reuse, choose] = useState(false)
  const [error, fail] = useState('')
  const oversized = items.find((item) => bytes(item.text) > 4096)
  function prepare() {
    try {
      editFiles(fileDrafts(cards, items, reuse ? chatTeam : undefined))
    } catch (e) {
      fail(errorText(e))
    }
  }
  return (
    <>
      <small>
        Prepare one unsent file assignment per card. Each implementer gets its own card and shared
        feedback. Choose files and review saved team routing in Changes. Owner names are context
        only.
      </small>
      {chatTeam?.team && (
        <label>
          <input type="checkbox" checked={reuse} onChange={(e) => choose(e.target.checked)} />
          Reuse this chat’s team for these assignments only
        </label>
      )}
      <button disabled={!!oversized || items.length > 8} onClick={prepare}>
        Prepare file assignments
      </button>
      {items.length > 8 && <small>Choose up to eight cards for file assignments.</small>}
      {oversized && (
        <small>
          Shorten “{oversized.card.title}” to 4096 instruction bytes or use the composer.
        </small>
      )}
      {error && <small role="alert">{error}</small>}
    </>
  )
}

export function PortableBoard({
  windowDrafts,
  project,
  chat,
  chats,
  messages,
  draft,
  append,
  openChat,
  editFiles,
  chatTeam,
}: Props) {
  const [cards, show] = useState<Card[]>()
  const [inspected, keep] = useState(new Map<string, Link>())
  const [error, report] = useState('')
  const [attempt, retry] = useState(0)
  useEffect(() => {
    let active = true
    report('')
    void board(project, chat).then(
      (rows) => {
        if (active) show(rows)
      },
      (e) => {
        if (active) report(errorText(e))
      },
    )
    return () => {
      active = false
    }
  }, [project, chat, attempt])
  const links = useMemo(() => {
    const sources = new Map(inspected)
    for (const m of messages) {
      if (m.role !== 'note' && m.role !== 'user') continue
      sources.set('message/' + m.id, {
        source: 'message',
        id: String(m.id),
        version: m.id,
        label: m.text,
        status: m.role === 'note' ? 'Local note' : 'Current chat',
        available: true,
      })
    }
    return sources
  }, [messages, inspected])
  if (error)
    return (
      <>
        <p role="alert">{error}</p>
        <button onClick={() => retry(attempt + 1)}>Try again</button>
      </>
    )
  if (!cards) return <p role="status">Opening board…</p>
  const compose = (text: string) => [draft, text].filter(Boolean).join('\n\n')
  return (
    <ProjectBoard
      windowDrafts={windowDrafts && { ...windowDrafts, project, chat }}
      cards={cards}
      links={links}
      save={async (items) => show(await board(project, chat, items))}
      fits={(text) => new TextEncoder().encode(compose(text)).length <= 16384}
      insert={(text) => append(compose(text))}
      draftActions={
        editFiles && project !== 'local'
          ? (items) => (
              <DraftFiles
                key={JSON.stringify(items.map(({ card }) => [card.id, card.version]))}
                {...{ items, cards, editFiles, chatTeam }}
              />
            )
          : undefined
      }
      messageActions={(card) =>
        card.project === project &&
        chats.some((c) => c.id === card.chat && c.project === project) && (
          <div className="board-row">
            <InspectMessage
              card={card}
              onLoad={(link) => keep((old) => new Map(old).set('message/' + link.id, link))}
            />
            {card.chat !== chat && (
              <button onClick={() => openChat(card.chat)}>Open source chat</button>
            )}
          </div>
        )
      }
    />
  )
}
