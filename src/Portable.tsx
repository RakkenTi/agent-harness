import { invoke } from '@tauri-apps/api/core'
import { Dialog } from './ui'
import { PortableExtras } from './PortableExtras'
import { PortableNotices } from './PortableNotices'
import { lazy, Suspense } from 'react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import {
  ArrowUp,
  BookOpen,
  ClipboardCheck,
  Boxes,
  ChevronUp,
  Folder,
  FolderPlus,
  LoaderCircle,
  LockKeyhole,
  MessageSquare,
  NotebookPen,
  PanelLeft,
  Plus,
  Puzzle,
  Square,
  X,
} from 'lucide-react'
import './Portable.css'
import { PortableEdits, PortableRouting, type EditReview, type PendingAssignments } from './PortableEdits'
import type { ProviderSelection } from './model'
import type { DraftTarget } from './PortableBoardAssignments'
import { BoardDrafts, portableScope } from './BoardDrafts'
import { usePortableClose } from './PortableClose'
import { usePluginSetup } from './PluginSetup'
import { safeSetupLine } from './pluginSetupIntent'

const Addons = lazy(() => import('./Addons').then((m) => ({ default: m.Addons })))
const PluginInstallers = lazy(() => import('./PluginInstallers').then((m) => ({ default: m.PluginInstallers })))
const PortableBoard = lazy(() => import('./PortableBoard').then((m) => ({ default: m.PortableBoard })))
const PortableKnowledge = lazy(() => import('./PortableKnowledge'))
const PortableChecks = lazy(() => import('./PortableChecks'))
const Providers = lazy(() => import('./Providers').then((m) => ({ default: m.Providers })))
import { useHubLink } from './HubLink'
const Hub = lazy(() => import('./Hub').then((m) => ({ default: m.Hub })))
type Role = 'note' | 'assistant' | 'user' | 'pending' | 'error' | 'plugins'
type Message = { id: number; at: number; role: Role; text: string }
type View = {
  project: string
  chat: string
  projects: { id: string; folder: string }[]
  chats: { id: string; project: string; title: string }[]
  messages: Message[]
  older: boolean
  running?: string
  checking?: boolean
  staging?: boolean
  edits?: EditReview | null
  recovery?: PendingAssignments | null
}
const title: Record<Role, string> = {
  note: 'Local note',
  plugins: 'Local plugin status',
  user: 'You',
  assistant: 'Assistant',
  pending: 'Assistant',
  error: 'Request stopped',
}
const snapshot = (chat?: string, before?: number) =>
  invoke<View>('portable_snapshot', { chat: chat ?? null, before: before ?? null })
const folderName = (path: string) => path.split('/').pop() || 'On this device'
const time = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })

export function Portable({ native = false }: { native?: boolean } = {}) {
  const [toolsOpen, showTools] = useState(false)
  const [pluginsOpen, showPlugins] = useState(false)
  const [boardOpen, showBoard] = useState(false)
  const [knowledgeOpen, showKnowledge] = useState(false)
  const [checksOpen, showChecks] = useState(false)
  const [providerOpen, showProviders] = useState(false)
  const [hubOpen, showHub] = useState(false)
  const [view, show] = useState<View>()
  const hub = useHubLink(view?.project ?? '', view?.chat ?? '')
  const [drafts, edit] = useState<Record<string, string>>({})
  const [routes, route] = useState<Record<string, ProviderSelection | undefined>>({})
  const [adding, add] = useState<string>()
  const [name, rename] = useState('')
  const [leaving, confirmLeave] = useState<() => void>()
  const [error, alert] = useState('')
  const [busy, setBusy] = useState('')
  const [editing, editFiles] = useState(false)
  const setup = usePluginSetup({
    project: view?.project ?? '',
    chat: view?.chat ?? '',
    permission: 0,
    portable: true,
    disabled: !view || !!busy || !!view.running || !!view.checking || editing || !!hub.badge || hub.blocked,
    onOpen: (name) => {
      const folder = view?.projects.find((p) => p.id === view.project)?.folder
      if (name === 'tools' && folder) showTools(true)
      else showPlugins(true)
    },
  })
  const [open, toggle] = useState(() => window.innerWidth > 760)
  const thread = useRef<HTMLDivElement>(null)
  const reviewingSetup = useRef(false)
  const scroll = useRef<number | undefined>(undefined)
  const pending = useRef(false)
  const assignmentDrafts = useRef<DraftTarget>(null)
  const [boards] = useState(() => new BoardDrafts())
  const closeGuard = usePortableClose(native, () =>
    !!boards.first() || Object.values(drafts).some(Boolean) ||
    !!assignmentDrafts.current?.hasDraft() || !!(adding && name),
  )
  useLayoutEffect(() => {
    if (!view) return
    const folders = new Map(view.projects.map((p) => [p.id, p.folder]))
    const scopes = new Set(view.chats.filter((c) => folders.has(c.project))
      .map((c) => portableScope(c.project, c.id, folders.get(c.project)!)))
    boards.retain(scopes)
    edit((old) => Object.keys(old).every((key) => scopes.has(key)) ? old :
      Object.fromEntries(Object.entries(old).filter(([key]) => scopes.has(key))))
  }, [view, boards])
  const first = view?.messages[0]?.id
  const last = view?.messages.at(-1)?.id

  useLayoutEffect(() => {
    if (!thread.current) return
    if (setup.card) {
      if (!reviewingSetup.current && !setup.busy) {
        thread.current.querySelector('.setup-chat')?.scrollIntoView?.({ block: 'start' })
        reviewingSetup.current = true
      }
      return
    }
    reviewingSetup.current = false
    thread.current.scrollTop = thread.current.scrollHeight - (scroll.current ?? 0)
    scroll.current = undefined
  }, [first, last, view?.chat, busy === 'ask', setup.busy, !!setup.card])

  const perform = async (kind: string, work: () => Promise<void>) => {
    if (pending.current) return
    pending.current = true
    setBusy(kind)
    alert('')
    try {
      await work()
    } catch (e) {
      alert(String(e))
    } finally {
      pending.current = false
      setBusy('')
    }
  }
  const select = async (chat?: string) => {
    show(await snapshot(chat))
    add(undefined)
    if (window.innerWidth <= 760) toggle(false)
  }
  useEffect(() => {
    void perform('load', () => select())
  }, [])
  useEffect(() => {
    if (view?.staging && view.running === view.chat) editFiles(true)
  }, [view?.staging, view?.running, view?.chat])
  // Reattach to a running native request after a webview reload.
  useEffect(() => {
    if ((!view?.running && !view?.checking) || busy) return
    let current = true
    const timer = window.setTimeout(() => {
      void snapshot(view.chat)
        .then((next) => {
          if (current) show(next)
        })
        .catch((e) => alert(String(e)))
    }, 2000)
    return () => {
      current = false
      window.clearTimeout(timer)
    }
  }, [view, busy])
  if (!closeGuard.ready) return closeGuard.loading
  if (!view)
    return (
      <div className="portable-loading" role="status">
        {error || 'Opening your workspace…'}
        {error && (
          <button className="primary" onClick={() => perform('load', () => select())}>
            Try again
          </button>
        )}
      </div>
    )
  const { chat, project, messages, projects, chats } = view
  const folder = projects.find((p) => p.id === project)?.folder ?? ''
  const scope = portableScope(project, chat, folder)
  const draft = drafts[scope] ?? ''
  const pluginAction = !!draft.trim() && setup.intent(draft)
  const sensitiveSetup = pluginAction && !safeSetupLine(draft)
  // A notebook has no project or provider. Offer the local check explicitly,
  // while keeping Save note and its keyboard shortcut unchanged.
  const notebookPlugins = !folder && draft.length <= 200 &&
    /\b(plug-?ins?|tools|integrations|blender|godot|studio|wiki|meshy|eleven ?labs|suno)\b/i.test(draft)
  const provider = routes[chat]
  const choose = (p?: ProviderSelection) => route((old) => ({ ...old, [chat]: p }))
  const running = busy === 'ask' || busy === 'stage' ? chat : view.running
  const edits = !!folder && editing && !hub.badge
  const checking = busy === 'checks' || !!view.checking
  const locked = !!busy || !!running || checking || setup.busy
  const setDraft = (text: string) => edit((d) => ({ ...d, [scope]: text }))
  const send = (ask: boolean) => {
    if (sensitiveSetup || (ask && pluginAction)) return
    if (locked || !draft.trim() || (ask && ((!folder && !notebookPlugins) || hub.blocked))) return
    void perform(ask ? (notebookPlugins ? 'plugins' : 'ask') : 'note', async () => {
      if (ask) {
        if (
          !(await invoke<boolean>('portable_ask', {
            chat,
            text: draft,
            ...(notebookPlugins ? { pluginsOnly: true } : {}),
            ...(provider ? { provider } : {}),
            ...(hub.link ? { hub: hub.link } : {}),
          }))
        )
          return
        if (hub.link) hub.clear()
      } else {
        await invoke('portable_note', { chat, text: draft })
      }
      setDraft('')
      choose(undefined)
      show(await snapshot(chat))
    })
  }
  // Changes can be hidden while an unsubmitted file assignment still belongs
  // to the mounted chat. Ask before a chat switch, folder picker or creation.
  const navigate = (action: () => void) => {
    if (assignmentDrafts.current?.hasDraft()) confirmLeave(() => action)
    else action()
  }
  const visit = (id: string) => {
    const open = () => void perform('select', () => select(id))
    if (id === chat) open()
    else navigate(open)
  }
  const pick = () => navigate(() =>
    perform('folder', async () => {
      const id = await invoke<string | null>('portable_folder')
      if (id) await select(id)
    }),
  )
  const older = () =>
    perform('older', async () => {
      const page = await snapshot(chat, first)
      const list = thread.current
      if (list) scroll.current = list.scrollHeight - list.scrollTop
      show({ ...view, messages: [...page.messages, ...messages], older: page.older })
    })
  const create = () => navigate(() =>
    perform('create', async () => {
      const id = await invoke<string>('portable_create', { project: adding, title: name })
      await select(id)
    }),
  )
  return (
    <div className="portable" data-open={open}>
      {open && (
        <aside>
          <div className="pt-brand">
            <Boxes size={22} />
            Agent Harness
            <button className="icon" aria-label="Hide sidebar" onClick={() => toggle(false)}>
              <PanelLeft />
            </button>
          </div>
          <button className="pt-add" disabled={locked} onClick={pick}>
            <FolderPlus />
            Open folder
          </button>
          <nav aria-label="Projects and chats">
            {projects.map((p) => (
              <section key={p.id}>
                <div className="pt-project" title={p.folder}>
                  {p.folder ? <Folder size={16} /> : <NotebookPen size={16} />}
                  <span className="ellipsis">{folderName(p.folder)}</span>
                  <button
                    className="icon"
                    disabled={locked}
                    aria-label={'New chat in ' + folderName(p.folder)}
                    onClick={() => {
                      add(p.id)
                      rename('')
                    }}
                  >
                    <Plus />
                  </button>
                </div>
                {adding === p.id && (
                  <form
                    onSubmit={(e) => {
                      e.preventDefault()
                      if (name.trim()) void create()
                    }}
                  >
                    <input
                      autoFocus
                      aria-label="New chat name"
                      value={name}
                      placeholder="Chat name"
                      maxLength={60}
                      onKeyDown={(e) => {
                        if (e.key === 'Escape') add(undefined)
                      }}
                      onChange={(e) => rename(e.target.value)}
                    />
                    <button
                      className="icon"
                      disabled={locked || !name.trim()}
                      aria-label="Create chat"
                    >
                      <ArrowUp />
                    </button>
                    <button
                      className="icon"
                      type="button"
                      aria-label="Cancel"
                      onClick={() => add(undefined)}
                    >
                      <X />
                    </button>
                  </form>
                )}
                {chats
                  .filter((c) => c.project === p.id)
                  .map((c) => (
                    <button
                      disabled={locked}
                      className="pt-chat"
                      key={c.id}
                      aria-current={chat === c.id ? 'page' : undefined}
                      onClick={() => visit(c.id)}
                    >
                      <MessageSquare />
                      <span className="ellipsis">{c.title}</span>
                    </button>
                  ))}
              </section>
            ))}
          </nav>
          {folder && (
            <button className="pt-add" aria-haspopup="dialog" disabled={locked} onClick={() => showKnowledge(true)}>
              <BookOpen />
              Project knowledge
            </button>
          )}
          {folder && (
            <button className="pt-add" aria-haspopup="dialog" disabled={locked && !checking} onClick={() => showChecks(true)}>
              <ClipboardCheck />
              {checking ? 'View running check' : 'Project checks'}
            </button>
          )}
          <details className="pt-settings">
            <summary>Settings</summary>
            <button className="pt-chat" aria-haspopup="dialog" onClick={() => showPlugins(true)}>
              <Puzzle /> Plugins
            </button>
          </details>
          <details>
            <summary>Desktop capabilities</summary>
            <p>
              Notes, chats and project boards are saved on this device. Recognized credentials are redacted. For
              project questions, install Codex CLI, put it on PATH and sign in.
            </p>
            <p>
              Use Settings → Plugins for creative tools. Ask “What plugins are installed?” for a local
              check or “Set up Godot and Blender” to review each action separately.
              Changes supports local edits and up to eight text assignments.
              Terminal access and the built-in updater require the Windows host.
            </p>
          </details>
        </aside>
      )}
      <div className="pt-work">
        <header>
          {!open && (
            <button className="icon" aria-label="Show sidebar" onClick={() => toggle(true)}>
              <PanelLeft />
            </button>
          )}
          <div className="grow ellipsis">
            <strong>{chats.find((c) => c.id === chat)?.title}</strong>
            <div className="ellipsis" title={folder}>
              {folder || 'On this device'}
            </div>
          </div>
          <PortableNotices view={view} locked={locked || !folder || !!hub.badge} inspect={() => editFiles(true)} />
          <button disabled={locked} onClick={() => showBoard(true)} aria-haspopup="dialog">
            Board
          </button>
          {folder && <button onClick={() => showTools(true)} aria-haspopup="dialog">Tools</button>}
          {toolsOpen && folder && <Dialog wide title="Signed offline tools" onClose={() => showTools(false)}>
            <Suspense fallback={<p>Opening tools…</p>}>
              <Addons key={project} project={project} />
            </Suspense>
          </Dialog>}
          <button onClick={() => showProviders(true)} aria-haspopup="dialog">
            Providers
          </button>
          {providerOpen && (
            <Dialog wide title="Model providers" onClose={() => showProviders(false)}>
              <Suspense fallback={<p>Opening providers…</p>}>
                <Providers project={view.project} />
              </Suspense>
            </Dialog>
          )}
          <button onClick={() => showHub(true)} aria-haspopup="dialog">
            Hub
          </button>
          {hubOpen && (
            <Dialog wide title="Harness Hub" onClose={() => showHub(false)}>
              <Suspense fallback={<p>Opening Hub…</p>}>
                <Hub scope={folder ? { project, chat } : undefined} />
              </Suspense>
            </Dialog>
          )}
          {!!folder && (
            <button aria-pressed={edits} disabled={locked || !!hub.badge} onClick={() => editFiles(!editing)}>
              {edits
                ? 'Conversation'
                : view.recovery || (view.edits && view.edits.status !== 'applied')
                  ? 'Review changes'
                  : 'Changes'}
            </button>
          )}
          <span>
            <LockKeyhole size={14} />
            {edits ? 'Approval required' : pluginAction || setup.card ? 'Local review' : folder ? 'Read-only' : 'Local'}
          </span>
        </header>
        {pluginsOpen && (
          <Dialog wide title="Plugins" onClose={() => showPlugins(false)}>
            <Suspense fallback={<p role="status">Opening plugin settings…</p>}>
              <PluginInstallers portable />
            </Suspense>
          </Dialog>
        )}
        {knowledgeOpen && folder && (
          <Suspense fallback={<p role="status">Opening project knowledge…</p>}>
            <PortableKnowledge
              key={JSON.stringify([project, chat])}
              {...{ project, chat }}
              name={folderName(folder)}
              close={() => showKnowledge(false)}
            />
          </Suspense>
        )}
        {checksOpen && folder && (
          <Suspense fallback={<p role="status">Opening project checks…</p>}>
            <PortableChecks
              key={JSON.stringify([project, chat])}
              {...{ project, chat, checking, perform }}
              name={folderName(folder)}
              close={() => showChecks(false)}
            />
          </Suspense>
        )}
        {leaving && (
          <Dialog title="Leave this chat?" onClose={() => confirmLeave(undefined)}>
            <p>Switching chats will discard the unsubmitted file assignments in Changes.</p>
            <div className="board-row">
              <button className="primary" onClick={() => confirmLeave(undefined)}>Stay here</button>
              <button onClick={() => { confirmLeave(undefined); leaving() }}>
                Discard assignments and continue
              </button>
            </div>
          </Dialog>
        )}
        {closeGuard.dialog}
        {boardOpen && (
          <Dialog wide title={'Board · ' + folderName(folder)} onClose={() => showBoard(false)}>
            <Suspense fallback={<p>Opening board…</p>}>
              <PortableBoard
                key={scope}
                windowDrafts={{ store: boards, folder }}
                {...{ project, chat, chats, messages, draft }}
                chatTeam={provider}
                editFiles={
                  folder && !hub.badge && !hub.blocked && !locked && !view.recovery &&
                  (!view.edits || view.edits.status === 'applied')
                    ? (items) => {
                        if (!assignmentDrafts.current) throw Error('Reopen Changes and try again.')
                        assignmentDrafts.current.append(project, chat, items)
                        editFiles(true)
                        showBoard(false)
                      }
                    : undefined
                }
                append={(text) => {
                  setDraft(text)
                  editFiles(false)
                  showBoard(false)
                }}
                openChat={(id) => {
                  showBoard(false)
                  editFiles(false)
                  if (id !== chat && chats.some((c) => c.id === id && c.project === project))
                    visit(id)
                }}
              />
            </Suspense>
          </Dialog>
        )}
        {!!folder && (
          <div className="pt-scroll" hidden={!edits}>
            <PortableEdits
              key={scope}
              draftTarget={assignmentDrafts}
              visible={edits}
              project={project}
              chat={chat}
              review={view.edits}
              recovery={view.recovery}
              busy={locked}
              running={edits ? running : undefined}
              openChat={visit}
              perform={perform}
              refresh={async () => show(await snapshot(chat))}
              report={alert}
            />
          </div>
        )}
        {!edits && (
          <div className="pt-scroll" ref={thread} role="log" aria-label="Conversation">
            <div className="pt-inner">
              {view.older && (
                <button className="pt-older" onClick={older} disabled={locked}>
                  <ChevronUp />
                  Earlier messages
                </button>
              )}
              {!messages.length && !running && !setup.card && (
                <div className="pt-empty">
                  {folder ? <Folder /> : <NotebookPen />}
                  <h1>{folder ? 'Explore ' + folderName(folder) : 'Start with a note'}</h1>
                  {folder && (
                    <button disabled={locked} aria-haspopup="dialog" onClick={() => showKnowledge(true)}>
                      <BookOpen />
                      Read the local project guide
                    </button>
                  )}
                  <p>
                    {folder
                      ? 'Ask Codex to inspect a trusted project with read-only access. You approve each request before it runs.'
                      : 'Capture ideas here or open a project folder to ask Codex about your files.'}
                  </p>
                  {folder ? (
                    <button
                      disabled={locked}
                      onClick={() =>
                        setDraft(
                          'Summarize the main parts of this project and where to start reading.',
                        )
                      }
                    >
                      Draft a project overview request
                    </button>
                  ) : (
                    <button disabled={locked} onClick={pick}>
                      <FolderPlus />
                      Open a project folder
                    </button>
                  )}
                </div>
              )}
              {messages.map((m) => (
                <article key={m.id} data-role={m.role}>
                  <div>
                    <strong>{title[m.role]}</strong>
                    <small>{time.format(m.at)}</small>
                  </div>
                  <p>{m.text}</p>
                </article>
              ))}
              {setup.card}
              {running && (
                <div className="pt-running" role="status">
                  <LoaderCircle size={17} className="spin" />
                  Waiting for a reply · 3-minute limit
                  <button
                    onClick={() =>
                      void invoke('portable_stop', { chat: running }).catch((e) => alert(String(e)))
                    }
                  >
                    <Square /> Stop
                  </button>
                </div>
              )}
            </div>
          </div>
        )}
        <div className="pt-bottom">
          {error && (
            <div role="alert">
              {error}
              <button aria-label="Dismiss error" onClick={() => alert('')}>
                <X />
              </button>
            </div>
          )}
          {!edits && (
            <>
              {folder && (
                <PortableRouting
                  key={chat}
                  project={project}
                  kind="chat"
                  slot={1}
                  disabled={locked}
                  choice={provider}
                  change={choose}
                />
              )}
              {hub.badge}
              <div className="pt-composer">
                <textarea
                  aria-label="Message"
                  value={draft}
                  disabled={locked}
                  maxLength={16384}
                  onChange={(e) => setDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if (
                      e.key === 'Enter' &&
                      (e.metaKey || e.ctrlKey) &&
                      !e.nativeEvent.isComposing
                    ) {
                      e.preventDefault()
                      send(false)
                    }
                  }}
                  placeholder={
                    folder ? 'Write a local note or ask about this project…' : 'Write a note or ask which plugins are installed…'
                  }
                />
                <div>
                  {!locked && !hub.badge && !hub.blocked && <PortableExtras
                    key={JSON.stringify([project, chat])}
                    project={folder ? project : undefined}
                    chat={chat}
                    draft={draft}
                    append={setDraft}
                  />}
                  <button
                    className={folder ? '' : 'primary'}
                    disabled={locked || !draft.trim() || sensitiveSetup}
                    onClick={() => send(false)}
                    title="Ctrl or Cmd + Enter"
                  >
                    <NotebookPen /> Save note
                  </button>
                  {pluginAction && (
                    <button
                      className="primary"
                      disabled={locked || !!hub.badge || hub.blocked}
                      onClick={() => {
                        void setup.review(draft, 'write')
                        if (sensitiveSetup) setDraft('')
                      }}
                    >
                      <Puzzle /> Review plugin setup
                    </button>
                  )}
                  {!pluginAction && notebookPlugins && (
                    <button disabled={locked || hub.blocked} onClick={() => send(true)}>
                      Check plugins
                    </button>
                  )}
                  {!pluginAction && folder && (
                    <button
                      className="primary"
                      disabled={locked || hub.blocked || !draft.trim()}
                      onClick={() => send(true)}
                    >
                      {provider ? 'Ask provider' : 'Ask Codex'} <ArrowUp />
                    </button>
                  )}
                </div>
              </div>
              <small>
                {pluginAction
                  ? hub.badge || hub.blocked
                    ? 'Review plugin setup outside an active Hub assignment.'
                    : 'Local review only. No message goes to a provider. Keep credentials out of chat.'
                  : folder
                    ? 'Read-only requests can use up to four prior exchanges. Local notes are excluded from the prompt.'
                    : 'Saved on this device. No model required.'}
              </small>
            </>
          )}
        </div>
      </div>
    </div>
  )
}
