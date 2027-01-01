import { ComposerUtilities } from './ComposerUtilities'
import { ChatTools } from './Addons'
import { StudioFeedback } from './StudioFeedback'
import { draftChoices } from './composerState'
import { useComposerMenu } from './useComposerMenu'
import {
  useRef,
  useState,
  useLayoutEffect,
  useEffect,
  type KeyboardEvent,
  type ClipboardEvent,
} from 'react'
import {
  ArrowUp,
  Paperclip,
  AtSign,
  ChevronDown,
  X,
  Square,
  UsersRound,
  WandSparkles,
  File,
  MessageSquare,
  Folder,
  SlidersHorizontal,
  CornerDownLeft,
  Plus,
  Terminal,
  Images,
  Globe,
} from 'lucide-react'
import { useHubLink } from './HubLink'
import { type Chip, type Draft, type Options, emptyDraft, remember, keep, errorText } from './model'
import { type LinkedChoice, usePrerequisite } from './Linked'
import { AstraPicker, activeWorkerModes } from './Astra'
import { ComposerProviders } from './Providers'
import { StrategyPicker } from './StrategyPicker'
import { Tool } from './ui'
import { RouteStatus, useRoutePreview } from './RouteStatus'
import { teamSize, useComposerTeam } from './roblox/team'
import { usePluginSetup } from './PluginSetup'
import { pluginSetupIntent } from './pluginSetupIntent'
import type { Project, Run } from './model'

export type Choice = {
  label: string
  hint?: string
  chip?: Chip
  command?: string
  insert?: string
}
const basic: [string, string][] = [
  ['background', 'Manage objectives and usage'],
  ['publish', 'Review one release'],
  ['commands', 'Manage commands and workflows'],
  ['layout', 'Manage panel layouts'],
  ['terminal', 'Open a terminal'],
  ['new', 'Start a new conversation'],
  ['compact', 'Compact this chat'],
  ['clear', 'Clear input'],
  ['review', 'Review changes'],
  ['undo', 'Rewind to a message'],
  ['git', 'Inspect Git changes'],
  ['test', 'Test the current changes'],
  ['memory', 'Open memory'],
  ['swarm', 'Work as a team'],
  ['files', 'Browse project files'],
  ['activity', 'Inspect workers'],
  ['check', 'Open verification'],
  ['history', 'Find past work and replay a request'],
  ['providers', 'Configure model routing and spending limits'],
  ['hub', 'Connect devices and review shared requests'],
  ['board', 'Organize and review project tasks'],
  ['library', 'Browse skills and reusable prompts'],
  ['knowledge', 'Inspect project tools, instructions and decisions'],
  ['settings', 'Open settings'],
]
const commands = basic.map(([command, hint]) => ({
  label: '/' + command,
  command,
  hint,
}))
export function fuzzy(query: string, label: string) {
  const q = query.toLowerCase(),
    v = label.toLowerCase()
  if (!q) return 0
  if (v.startsWith(q)) return 500 - q.length
  if (v.includes(q)) return 300 - v.indexOf(q)
  let at = -1,
    score = 0
  for (const c of q) {
    const i = v.indexOf(c, at + 1)
    if (i < 0) return -Infinity
    score += i === at + 1 ? 4 : -(i - at)
    at = i
  }
  return score
}
function choiceKey(item: Choice) {
  const { chip } = item
  return chip
    ? JSON.stringify([chip.type, chip.project, chip.id, chip.range])
    : JSON.stringify([item.command, item.label, item.insert])
}

type Props = {
  draft: Draft
  onDraft: (d: Draft) => void
  send: (draft: Draft, options: Options) => Promise<void>
  report: (e: string) => void
  choices: Choice[]
  command: (name: string) => void
  busy: boolean
  stop: () => void
  trusted: boolean
  robloxEnabled?: boolean
  projectRoot?: string
  projectId?: string
  pluginProject?: Project
  projectName?: string
  openProjects?: () => void
  currentRun?: Run
  workerLimit?: number
  ultra?: boolean
  permission?: number
  canCompact?: boolean
  attach?: (source: 'file' | 'folder' | File[]) => Promise<void>
  inspect?: (chip: Chip) => void
  linked?: LinkedChoice[]
  chatKey?: string
  context?: React.ReactNode
}
export function Composer({
  linked,
  chatKey,
  draft,
  onDraft,
  send,
  report,
  choices,
  command,
  busy,
  stop,
  trusted,
  robloxEnabled = false,
  projectRoot,
  projectId,
  pluginProject,
  projectName,
  openProjects,
  currentRun,
  workerLimit = 4,
  ultra,
  permission,
  canCompact = false,
  attach,
  inspect,
  context,
}: Props) {
  const hub = useHubLink(projectId ?? '', chatKey ?? '')
  const prerequisite = usePrerequisite(chatKey, linked)
  const [d, set] = useState(draft)
  const input = useRef<HTMLTextAreaElement>(null)
  const options = draftChoices(d, trusted, permission)
  const target = options.target
  const directing = !prerequisite.after && (options.route === 'steer' || Boolean(target))
  // Selection listeners installed at mount must capture the latest choices.
  const selections = useRef({ options, permission })
  selections.current = { options, permission }
  useLayoutEffect(() => {
    if (d.options?.access === 'write' && options.access === 'read') {
      patch({ access: 'read' })
    }
  }, [d.options?.access, options.access, permission])
  const availableCommands =
    canCompact && !busy ? commands : commands.filter((c) => c.command !== 'compact')
  const [highlight, select] = useState('')
  const [panel, setPanel] = useState('')
  const [hidden, hide] = useState(false)
  const [sending, setSending] = useState(false)
  const [allowText, allowTextWorkers] = useState(false)
  const [reviewRoutes, setReviewRoutes] = useState(false)
  useLayoutEffect(() => setReviewRoutes(false), [projectId, chatKey])
  const [picking, setPicking] = useState(false)
  const team = useComposerTeam(
    robloxEnabled && trusted, projectId, chatKey, permission, sending || picking,
    hub.link || hub.badge || hub.blocked
      ? 'Detach the Hub assignment before selecting the Roblox team.'
      : target || directing || prerequisite.after || prerequisite.stale
        ? 'Clear the worker target, steering and linked prerequisite to use the Roblox team.'
        : allowText
          ? 'Clear text-only research to use the Roblox team.'
          : d.text.trim() === '/compact'
            ? 'Compaction uses a solo worker. Clear the Roblox team or change the message.'
            : '',
  )
  // Keep the one-shot profile out of the saved draft and its ordinary defaults.
  // The Lead is the unnumbered planner or synthesis worker.
  const slots: Options = team.active ? {
    ...options, mode: 'swarm', count: teamSize - 1, route: 'queue',
    workerModes: team.overrides ?? activeWorkerModes(options),
  } : options
  const request: Options = team.active ? {
    ...slots, robloxTeam: true, count: teamSize, workerModes: activeWorkerModes(slots),
  } : options
  const localRequest = projectId && chatKey ? pluginSetupIntent(d.text, pluginProject) : undefined
  const setupBlocked = !!(hub.link || hub.badge || hub.blocked || target || directing ||
    prerequisite.after || prerequisite.stale || allowText || reviewRoutes || team.active || d.attachments.length)
  const setup = usePluginSetup({
    project: projectId ?? '', chat: chatKey ?? '', permission: permission ?? 0, profile: pluginProject,
    access: options.access, disabled: setupBlocked,
    onOpen: (name) => command(name === 'tools' ? 'tool-setup' : name),
  })
  const popup = useComposerMenu(panel, setPanel)
  const live = useRef(d)
  const save = useRef(onDraft)
  save.current = onDraft
  const list = useRef<HTMLDivElement>(null)
  const hubAccess = hub.link?.edit ? 'write' : 'read'
  const mode = hub.link ? 'solo' : request.mode
  const match = d.text.slice(0, d.selection[0]).match(/(?:^|\s)([@/])([^\s@]*)$/)
  const slash = match?.[1] === '/'
  const recent = remember<string[]>('commands', [])
  const items: Choice[] =
    match && !hidden && !panel
      ? (slash
          ? [...availableCommands, ...choices.filter((x) => x.command || x.insert)]
          : choices.filter((x) => x.chip && !x.command)
        )
          .map((v) => ({
            v,
            score:
              fuzzy(match[2], v.label.replace(/^[/@]/, '')) + (recent.includes(v.label) ? 10 : 0),
          }))
          .filter((row) => Number.isFinite(row.score))
          .sort((a, b) => b.score - a.score)
          .slice(0, 12)
          .map((r) => r.v)
      : []
  // A reindex can change the order while the user is choosing a reference.
  const cursor = Math.max(
    0,
    items.findIndex((item) => choiceKey(item) === highlight),
  )
  useLayoutEffect(() => {
    if (globalThis.CSS?.supports?.('field-sizing', 'content')) return
    const el = input.current!
    let width = 0
    const resize = () => {
      width = el.clientWidth
      el.style.height = '56px'
      el.style.height =
        Math.max(56, Math.min(el.scrollHeight, 220, window.innerHeight * 0.32)) + 'px'
    }
    resize()
    const observer =
      typeof ResizeObserver === 'undefined'
        ? null
        : new ResizeObserver(() => {
            if (el.clientWidth !== width) resize()
          })
    observer?.observe(el)
    window.addEventListener('resize', resize)
    return () => {
      observer?.disconnect()
      window.removeEventListener('resize', resize)
    }
  }, [d.text])
  useLayoutEffect(() => {
    const el = input.current!
    el.setSelectionRange(...draft.selection)
    el.focus({ preventScroll: true })
    function preserveSelection() {
      const current = live.current
      if (!el.isConnected || el.value !== current.text || el.readOnly) return
      const { selectionStart: start, selectionEnd: end } = el
      if (start === current.selection[0] && end === current.selection[1]) return
      change(current.text, start, end)
    }
    el.addEventListener('select', preserveSelection)
    el.addEventListener('selectionchange', preserveSelection)
    el.addEventListener('blur', preserveSelection)
    return () => {
      el.removeEventListener('select', preserveSelection)
      el.removeEventListener('selectionchange', preserveSelection)
      el.removeEventListener('blur', preserveSelection)
    }
  }, [])
  useLayoutEffect(() => {
    if (draft.stamp > live.current.stamp) {
      set(draft)
      live.current = draft
      requestAnimationFrame(() => {
        const el = input.current
        if (!el || live.current.stamp !== draft.stamp) return
        if (document.activeElement === document.body) el.focus({ preventScroll: true })
        el.setSelectionRange(...draft.selection)
      })
    }
  }, [draft.stamp])
  useLayoutEffect(() => {
    if (!panel && !items.length) return
    const close = (e: globalThis.KeyboardEvent) => {
      if (e.key === 'Escape') {
        setPanel('')
        hide(true)
        input.current?.focus({ preventScroll: true })
      }
    }
    const resize = () => {
      const anchor = input.current?.closest('section')?.getBoundingClientRect()
      const box = popup.current ?? list.current
      if (!box || !anchor) return
      box.style.maxHeight = Math.max(90, Math.min(430, anchor.top - 90)) + 'px'
    }
    resize()
    window.addEventListener('keydown', close)
    window.addEventListener('resize', resize)
    return () => {
      window.removeEventListener('keydown', close)
      window.removeEventListener('resize', resize)
    }
  }, [panel, items.length, d.text])
  useEffect(() => {
    list.current?.children[cursor]?.scrollIntoView?.({ block: 'nearest' })
  }, [cursor, items.length])
  function change(
    text: string,
    start = text.length,
    end = start,
    attachments = live.current.attachments,
  ) {
    const next: Draft = {
      ...selections.current,
      text,
      selection: [start, end],
      attachments,
      stamp: Math.max(Date.now(), live.current.stamp + 1),
    }
    set(next)
    live.current = next
    save.current(next)
    hide(false)
    select('')
  }
  function clear() {
    change('', 0, 0, [])
  }
  function focus(pos?: number) {
    const expected = live.current
    requestAnimationFrame(() => {
      const el = input.current
      if (!el || live.current !== expected || el.closest('[inert]')) return
      const active = document.activeElement
      if (popup.current?.contains(active)) return
      if (active !== document.body && !el.closest('.composer')?.contains(active)) return
      el.focus({ preventScroll: true })
      if (pos !== undefined) el.setSelectionRange(pos, pos)
    })
  }
  function replace(text: string, chip?: Chip) {
    const from = d.selection[0] - (match ? 1 + match[2].length : 0)
    const pos = from + text.length
    change(
      d.text.slice(0, from) + text + d.text.slice(d.selection[1]),
      pos,
      pos,
      chip ? [...d.attachments, chip] : d.attachments,
    )
    focus(pos)
  }
  function choose(item: Choice) {
    if (item.chip && item.command === 'inspect') {
      replace('')
      inspect?.(item.chip)
    } else if (item.chip) replace('', item.chip)
    else {
      keep('commands', [item.label, ...recent.filter((v) => v !== item.label)].slice(0, 6))
      if (item.insert) replace(item.insert)
      else if (item.command === 'clear') clear()
      else if (item.command === 'swarm') {
        replace('')
        patch({ mode: 'swarm' })
        setPanel('options')
      } else if (item.command === 'test')
        replace('Run the relevant tests for the current changes and report any failures.')
      else if (item.command === 'compact') replace('/compact ')
      else if (item.command) {
        replace('')
        command(item.command)
      }
    }
  }
  async function submit() {
    if (!d.text.trim() || sending || picking || setup.busy) return
    if (localRequest) {
      if (setupBlocked) {
        report('Keep plugin setup separate. Clear attachments, assignments, teams and worker targets first.')
        return
      }
      setPanel('')
      await setup.review(d.text, options.access)
      const reviewOnly = options.access === 'read' && localRequest.jobs.some(job => job.action !== 'verify')
      if (input.current?.isConnected && selections.current.permission === permission && live.current.stamp === d.stamp &&
        !reviewOnly && (localRequest.jobs.length || localRequest.issue === 'sensitive')) clear()
      return
    }
    if (lookupConflict) {
      report(route?.local === 'account'
        ? 'Ask about the account by itself. Use Automatic or Solo and clear attachments and worker choices.'
        : 'Send a connector lookup by itself. Use Automatic or Solo and clear attachments and worker choices.')
      return
    }
    if (team.active && team.reason) {
      report(team.reason)
      return
    }
    if (d.text.trim() === '/compact' && (!canCompact || busy)) {
      report(
        busy
          ? 'Wait for the current reply before compacting.'
          : 'Send a read-only solo message on this branch before compacting.',
      )
      return
    }
    const exact = [...availableCommands, ...choices.filter((i) => i.command || i.insert)].find(
      (c) => c.label === d.text.trim(),
    )
    if (exact && exact.command !== 'compact') {
      choose(exact)
      return
    }
    if (hub.blocked || (hub.link && ((hub.link.edit && (!trusted || d.attachments.length > 0)) || busy || target || directing || prerequisite.after || d.text.trim() === '/compact'))) {
      report('Review the Hub claim or detach it before sending. Use a new request in an idle chat. Edits require a trusted project and no attachments.')
      return
    }
    if (allowText && !textResearch) {
      report('Text research needs a new read-only swarm with a short brief and no attachments. Clear the option in Work mode to continue.')
      setPanel('options')
      return
    }
    if (reviewRoutes && !canReviewRoutes) {
      report('Route review needs a new local edit. Clear the choice or queue an editing request.')
      setPanel('options')
      return
    }
    if (prerequisite.stale) {
      report('Review the changed linked revision before sending.')
      setPanel('options')
      return
    }
    if (prerequisite.after && target) {
      report('Clear the worker target or the linked prerequisite before sending.')
      return
    }
    if (!prerequisite.after && !busy && options.route === 'steer') {
      report('The worker has finished. Choose Automatic or Queue to start a new request.')
      setPanel('options')
      return
    }
    setSending(true)
    setPanel('')
    try {
      await send(d, {
        ...request,
        permission,
        access: trusted ? options.access : 'read',
        target,
        after: prerequisite.after,
        route: prerequisite.after ? 'queue' : request.route,
        astra: directing ? undefined : options.astra,
        provider: directing ? undefined : options.provider,
        workerModes: directing || hub.link ? {} : activeWorkerModes(slots),
        effort: directing || options.astra === 'persistent' ? '' : options.effort,
        ...(textResearch ? { textResearch: true, access: 'read', route: 'queue' } as const : {}),
        ...(reviewRoutes ? { reviewRoutes: true, route: 'queue' } as const : {}),
        ...(hub.link ? { hub: hub.link, mode: 'solo', route: 'queue', access: hubAccess } as const : {}),
      })
      if (team.active) team.clear()
      if (textResearch) allowTextWorkers(false)
      if (reviewRoutes) setReviewRoutes(false)
      if (hub.link) hub.clear()
      if (prerequisite.after) prerequisite.clear()
      if (live.current.stamp === d.stamp) {
        const reset = {
          ...emptyDraft(),
          options: { ...options, route: 'auto', target: undefined, provider: undefined },
          permission,
        }
        set(reset)
        live.current = reset
        select('')
      }
      focus()
    } catch (e) {
      report(errorText(e))
    } finally {
      setSending(false)
    }
  }
  function key(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.nativeEvent.isComposing) return
    if (e.key === 'Escape') {
      hide(true)
      setPanel('')
      return
    }
    if (items.length) {
      if (['ArrowDown', 'ArrowUp'].includes(e.key)) {
        e.preventDefault()
        const next = (cursor + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length
        select(choiceKey(items[next]))
        return
      }
      if (!e.shiftKey && (e.key === 'Enter' || e.key === 'Tab')) {
        e.preventDefault()
        choose(items[cursor] ?? items[0])
        return
      }
    }
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault()
      void submit()
    }
  }
  async function pick(source: 'file' | 'folder' | File[]) {
    setPanel('')
    if (!attach) return
    setPicking(true)
    try {
      await attach(source)
      focus()
    } catch (e) {
      report(errorText(e))
    } finally {
      setPicking(false)
    }
  }
  function paste(e: ClipboardEvent<HTMLTextAreaElement>) {
    if (e.clipboardData.files.length) {
      e.preventDefault()
      void pick(Array.from(e.clipboardData.files))
    }
  }
  function patch(partial: Partial<Options>) {
    const current = live.current
    const next = {
      ...current,
      options: { ...selections.current.options, ...partial },
      permission,
      stamp: Math.max(Date.now(), current.stamp + 1),
    }
    live.current = next
    selections.current = { options: next.options, permission }
    set(next)
    save.current(next)
  }
  const stopOnly = busy && !d.text.trim()
  // Live Automatic steering depends on the running graph. Show its actual
  // route until the user explicitly queues a different request.
  const steering = directing || (busy && request.route === 'auto' && !prerequisite.after)
  const draftText = d.text.trim()
  const route = useRoutePreview(localRequest || steering || hub.blocked || (team.active && team.reason) ? '' : draftText, hub.link ? { ...options, mode: 'solo', access: hubAccess, route: 'queue' } : request, workerLimit)
  const lookupConflict = !!route?.local && (setupBlocked || mode === 'swarm')
  const previewRole = hub.link ? (hub.link.edit ? 'implementer' : 'assistant') : (route?.editing ?? (options.access === 'write')) ? 'planner' :
    (route?.count ?? (mode === 'swarm' ? request.count : 1)) > 1 ? 'researcher' : 'assistant'
  const researchAvailable = !team.active && previewRole === 'researcher' && !hub.badge && !busy && !directing &&
    !prerequisite.after && !d.attachments.length && options.access === 'read' &&
    new TextEncoder().encode(d.text).length <= 4500
  const textResearch = allowText && researchAvailable
  const canReviewRoutes = projectId && trusted && options.access === 'write' && !steering &&
    !target && !hub.badge && !hub.link && previewRole === 'planner' && draftText.trim() !== '/compact'
  const folder = projectRoot?.replace(/^\\\\\?\\/, '')
  return (
    <>
    {setup.card}
    <section
      className="composer"
      aria-label="Message composer"
      aria-busy={picking || sending}
      onKeyDown={(e) => {
        if (e.key === 'Escape' && panel) {
          e.preventDefault()
          input.current?.focus({ preventScroll: true })
          hide(true)
          setPanel('')
        }
      }}
    >
      {items.length > 0 && (
        <div
          ref={list}
          id="suggestions"
          className="popup suggestions"
          role="listbox"
          aria-label="Suggestions"
        >
          {items.map((item, i) => (
            <button
              key={i}
              id={'suggestion' + i}
              role="option"
              aria-selected={i === cursor}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => choose(item)}
            >
              {item.chip?.type === 'session' ? (
                <MessageSquare />
              ) : item.chip?.type === 'folder' ? (
                <Folder />
              ) : item.chip ? (
                <File />
              ) : (
                <Terminal />
              )}
              <span className="ellipsis">{item.label}</span>
              <small>{item.hint}</small>
              {cursor === i && <CornerDownLeft />}
            </button>
          ))}
        </div>
      )}
      {panel && (
        <div
          className="scrim"
          onClick={() => {
            input.current?.focus({ preventScroll: true })
            setPanel('')
          }}
        />
      )}
      {panel === 'attach' && (
        <div
          className="popup attach"
          role="dialog"
          aria-modal="true"
          aria-label="Attach or reference"
          ref={popup}
        >
          <button onClick={() => pick('file')}>
            <Paperclip /> Attach files
          </button>
          <button onClick={() => pick('folder')}>
            <Folder /> Attach folder
          </button>
          {!hub.link && !hub.blocked && (
            <button onClick={() => setPanel('utilities')}><Globe /> Browser and voice input</button>
          )}
          {projectId && !hub.link && !hub.blocked && (
            <button onClick={() => setPanel('local-tools')}>Local tools</button>
          )}
          {!hub.link && !hub.blocked && (
            <button onClick={() => setPanel('feedback')}>
              <Images /> {import.meta.env.VITE_OFFLINE_WORKSPACE === '1' ? 'Creative workspace and feedback' : 'Review Studio feedback'}
            </button>
          )}
          <button
            onClick={() => {
              setPanel('')
              replace((d.selection[0] ? ' ' : '') + '@')
            }}
          >
            <AtSign /> Reference a file or chat
          </button>
        </div>
      )}
      {panel === 'utilities' && !hub.link && !hub.blocked && (
        <div className="popup studio-feedback" role="dialog" aria-modal="true" aria-label="Browser and voice input" ref={popup}>
          <button onClick={() => setPanel('attach')}>Back to attachments</button>
          <ComposerUtilities key={JSON.stringify([projectId,permission,chatKey,target,currentRun?.id])}
            insert={(body) => {
              if (sending || picking || live.current.stamp !== d.stamp) {
                report('The draft changed. Check the transcript and try again.')
                return
              }
              const combined = d.text ? d.text + '\n\n' + body : body
              if (new TextEncoder().encode(combined).length > 1_000_000) {
                report('Shorten the draft before adding the transcript.')
                return
              }
              change(combined)
              hide(true)
              setPanel('')
              focus(combined.length)
            }}
          />
        </div>
      )}
      {panel === 'local-tools' && projectId && !hub.link && !hub.blocked && (
        <div className="popup studio-feedback" role="dialog" aria-modal="true" aria-label="Local tools" ref={popup}>
          <button onClick={() => setPanel('attach')}>Back to attachments</button>
          <ChatTools
            key={JSON.stringify([projectId, permission, chatKey, target, currentRun?.id, currentRun?.branch, options.access])}
            project={projectId}
            permission={permission}
            target={{
              worker: target ? {
                task: target,
                chat: chatKey ?? '',
                branch: currentRun && currentRun.project === projectId && currentRun.chat === chatKey ? currentRun.branch : '',
                write: options.access === 'write',
              } : undefined,
              draftStamp: d.stamp,
              insert: (body) => {
                if (sending || picking || live.current.stamp !== d.stamp) {
                  report('The draft changed. Review the extension text and try again.')
                  return
                }
                const combined = d.text ? d.text + '\n\n' + body : body
                if (new TextEncoder().encode(combined).length > 1_000_000) {
                  report('Shorten your draft before adding extension text.')
                  return
                }
                change(combined)
                // Pasted extension text must not preselect a slash command or reference.
                hide(true)
                setPanel('')
                focus(combined.length)
              },
            }}
          />
        </div>
      )}
      {panel === 'feedback' && attach && !hub.link && !hub.blocked && (
        <div className="popup studio-feedback" role="dialog" aria-modal="true" aria-label="Review Studio feedback" ref={popup}>
          <button onClick={() => setPanel('attach')}>Back to attachments</button>
          <StudioFeedback
            desktop
            key={JSON.stringify([projectId, permission, chatKey, target, currentRun?.id])}
            recipient={target ? 'worker ' + target.slice(0,6) : 'this conversation'}
            onAdd={(body) => {
              if (sending || picking) return
              const previous = live.current.text
              const combined = previous + (previous ? '\n\n' : '') + body
              if (new TextEncoder().encode(combined).length > 1_000_000) {
                report('Shorten your draft before adding feedback.')
                return
              }
              change(combined)
              hide(true)
              setPanel('')
              focus(combined.length)
            }}
          />
        </div>
      )}
      {panel === 'options' && (
        <div
          className="popup form-pop"
          role="dialog"
          aria-modal="true"
          aria-label="Work mode and priority"
          ref={popup}
        >
          {team.available && (
            <div>
              <label>
                <input type="checkbox" checked={team.active} disabled={team.disabled} onChange={team.toggle} />
                Roblox team · 8 roles
              </label>
              <small>{team.reason || 'Queue once. Seven specialists report to the Lead. Edits use only needed roles. Worker and usage limits still apply.'}</small>
            </div>
          )}
          <label>
            Work mode
            <select
              value={mode}
              disabled={!!hub.link || team.active}
              onChange={(e) => patch({ mode: e.target.value as Options['mode'] })}
            >
              <option value="auto">Automatic</option>
              <option value="solo">Solo</option>
              <option value="swarm">Swarm</option>
            </select>
          </label>
          {mode === 'swarm' && !team.active && (
            <label>
              Workers
              <input
                type="number"
                min="2"
                max="32"
                value={options.count}
                onChange={(e) =>
                  patch({
                    count: Math.min(32, Math.max(2, Math.floor(Number(e.target.value)))),
                  })
                }
              />
            </label>
          )}
          {trusted && (
            <label>
              Project files
              <select
                value={hub.link ? hubAccess : options.access}
                disabled={!!hub.link}
                onChange={(e) => patch({ access: e.target.value as Options['access'] })}
              >
                <option value="write">Isolated changes</option>
                <option value="read">Read only</option>
              </select>
            </label>
          )}
          {hub.link
            ? <small>Hub uses {hub.link.edit ? 'one author with verification and independent review' : 'one read-only worker'}. Detach the assignment to restore your work mode.</small>
            : !team.active && prerequisite.picker}
          {!team.active && (busy || options.route !== 'auto') && !prerequisite.after && (
            <label>
              During work
              <select
                value={options.route}
                onChange={(e) => patch({ route: e.target.value, target: undefined })}
              >
                <option value="auto">Automatic</option>
                <option value="steer">Steer</option>
                <option value="queue">Queue</option>
              </select>
            </label>
          )}
          <label>
            Priority
            <select value={options.priority} onChange={(e) => patch({ priority: e.target.value })}>
              {['low', 'normal', 'high', 'urgent'].map((p) => (
                <option value={p} key={p}>
                  {p[0].toUpperCase() + p.slice(1)}
                </option>
              ))}
            </select>
          </label>
          {directing ? (
            <small>
              Steering keeps the worker’s Astra setting. Change the worker’s mode in Activity.
            </small>
          ) : (
            <>
              {busy && !prerequisite.after && request.route === 'auto' && (
                <small>
                  These settings apply to new work. Corrections keep each worker’s Astra setting.
                </small>
              )}
              <StrategyPicker options={request} patch={patch} limit={workerLimit} ultra={ultra} />
              <AstraPicker options={slots} patch={(part) =>
                team.active && part.workerModes ? team.setOverrides(part.workerModes) : patch(part)
              } text={localRequest || route?.local ? '' : d.text} />
              {projectId && <small>When routing is enabled, the provider order overrides Astra unless the configured native option is selected.</small>}
              {(canReviewRoutes || reviewRoutes) && (
                <div>
                  <label>
                    <input type="checkbox" checked={reviewRoutes} disabled={sending}
                      onChange={event => setReviewRoutes(event.target.checked)} />
                    Review routes after planning
                  </label>
                  <small>The planner can run first. Editors and the reviewer wait for Preview and Resume in Activity.</small>
                </div>
              )}
              {projectId && (researchAvailable || allowText) && (
                <div>
                  <label>
                    <input type="checkbox" checked={allowText} onChange={(event) => allowTextWorkers(event.target.checked)} />
                    Allow text-only researchers
                  </label>
                  <small>
                    {researchAvailable
                      ? 'Local researchers receive this brief only. Use up to 4,500 bytes. The lead still needs tools. Check each worker’s order before sending.'
                      : 'Clear this choice or use a short read-only swarm request with no attachments.'}
                  </small>
                </div>
              )}
              {projectId && !localRequest && !route?.local && (
                <ComposerProviders
                  project={projectId}
                  nativeDraft={{ text: draftText, astra: options.astra, effort: options.effort, strategy: options.strategy, workerModes: activeWorkerModes(slots) }}
                  role={previewRole}
                  previewCount={previewRole==='researcher' ? (team.active ? slots.count : route?.count ?? options.count) : undefined}
                  textResearch={textResearch}
                  slot={previewRole==='planner'?0:1}
                  capabilities={[(textResearch||previewRole==='assistant'||previewRole==='planner') && !d.attachments.length ? 'text':'tools']}
                  {...options.provider}
                  disabled={sending}
                  onSelect={provider=>patch({provider:provider.team||provider.order?provider:undefined})}
                  onRevision={revision=>patch({provider:{...options.provider,revision}})}
                />
              )}
            </>
          )}
        </div>
      )}
      {(target || prerequisite.after || d.attachments.length > 0 || (options.provider && !directing)) && (
        <div className="chips">
          {options.provider && !directing && <button type="button" className="chip"
            title="Remove provider override for this request" onClick={()=>patch({provider:undefined})}>
            {options.provider.order?.length===0?'Pause provider work':options.provider.order?'Custom provider order':'Team preset'}
            {' · v'+options.provider.revision} <X/>
          </button>}
          {prerequisite.after && (
            <button
              title="Remove linked prerequisite"
              className="chip"
              onClick={prerequisite.clear}
            >
              <span className="ellipsis">After {prerequisite.label}</span>
              <X />
            </button>
          )}
          {target && (
            <button className="chip" onClick={() => patch({ target: undefined, route: 'auto' })}>
              Direct to worker {target.slice(0, 6)} <X />
            </button>
          )}
          {d.attachments.map((chip, i) => (
            <span key={i} className="chip">
              <button className="ellipsis" title={chip.label} onClick={() => inspect?.(chip)}>
                {chip.type === 'session' ? (
                  <MessageSquare />
                ) : chip.mime?.startsWith('image/') ? (
                  <Images />
                ) : (
                  <File />
                )}
                {chip.label.split(/[/\\]/).pop()}
                {chip.full ? ' · Full file' : chip.range && ' · ' + chip.range}
              </button>
              <Tool
                label={'Remove ' + chip.label}
                onClick={() =>
                  change(
                    d.text,
                    ...d.selection,
                    d.attachments.filter((_, n) => n !== i),
                  )
                }
              >
                <X />
              </Tool>
            </span>
          ))}
        </div>
      )}
      {hub.badge}
      {lookupConflict && <small role="status">
        Use Automatic or Solo and clear other assignments for {route?.local === 'account' ? 'an account check' : 'a connector lookup'}.
      </small>}
      {localRequest && <small role="status">
        {localRequest.issue === 'sensitive' ? 'Keep credentials out of chat. Use secure settings for private values.' :
          setupBlocked ? 'Clear attachments and worker choices before reviewing plugin setup.' :
            'Local plugin review · No message to a provider'}
      </small>}
      {team.active && <small role="status">
        Roblox team · {team.reason || 'Next send queues a new request'} ·{' '}
        <button type="button" disabled={team.disabled} onClick={team.toggle}>Remove team</button>
      </small>}
      {reviewRoutes && <small role="status">Route review {canReviewRoutes ? 'after planning' : 'needs a new edit'} · <button type="button" onClick={() => setReviewRoutes(false)}>Clear</button></small>}
      {allowText && <small role="status">Text-only researchers {textResearch ? 'allowed for this brief' : 'need review'} · <button type="button" onClick={() => allowTextWorkers(false)}>Clear</button></small>}
      {!hub.link && trusted && options.access === 'write' && projectRoot && route?.editing !== false && (
        <small className="work-destination" title={projectRoot}>
          Isolated working copies in Harness storage · Verified changes go to{' '}
          {projectRoot.replace(/^\\\\\?\\/, '')}
        </small>
      )}
      <textarea
        ref={input}
        aria-label="Message"
        placeholder={
          busy
            ? 'Steer the work or queue another request'
            : 'Ask about your project or describe a change'
        }
        rows={2}
        onPointerDown={() => setPanel('')}
        spellCheck={false}
        value={d.text}
        readOnly={sending}
        onKeyDown={key}
        onPaste={paste}
        onChange={(e) => change(e.target.value, e.target.selectionStart, e.target.selectionEnd)}
        aria-controls={items.length ? 'suggestions' : undefined}
        aria-activedescendant={items.length ? 'suggestion' + cursor : undefined}
      />
      <footer>
        {attach && (
          <Tool
            label="Attach or reference"
            className="plus"
            aria-haspopup="dialog"
            aria-expanded={panel === 'attach'}
            onClick={() => setPanel(panel === 'attach' ? '' : 'attach')}
            disabled={picking || sending}
          >
            <Plus />
          </Tool>
        )}
        <button
          title="Work mode and priority"
          className="mode"
          aria-haspopup="dialog"
          aria-expanded={panel === 'options'}
          onClick={() => setPanel(panel === 'options' ? '' : 'options')}
        >
          {mode === 'swarm' ? (
            <UsersRound />
          ) : mode === 'auto' ? (
            <WandSparkles />
          ) : (
            <SlidersHorizontal />
          )}
          {team.active ? 'Roblox · ' + teamSize : mode === 'swarm' ? 'Swarm · ' + options.count : mode === 'solo' ? 'Solo' : 'Auto'}
          <ChevronDown />
        </button>
        <RouteStatus preview={route} root={folder} project={projectName} open={openProjects}
          run={(!draftText || steering) ? currentRun : undefined} directing={directing} />
        {picking && <small>Preparing…</small>}
        {context}
        <Tool
          className="send"
          label={stopOnly ? 'Stop' : localRequest ? 'Review plugin setup' : 'Send'}
          disabled={sending || picking || (!stopOnly && (!d.text.trim() || hub.blocked || setup.busy))}
          onClick={() => (stopOnly ? stop() : void submit())}
        >
          {stopOnly ? <Square fill="currentColor" /> : <ArrowUp strokeWidth={2.3} />}
        </Tool>
      </footer>
    </section>
    </>
  )
}
