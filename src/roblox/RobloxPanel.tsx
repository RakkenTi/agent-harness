import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  Blocks,
  Camera,
  Cloud,
  FolderTree,
  Gamepad2,
  GitBranch,
  Monitor,
  Paintbrush,
  RefreshCw,
  UsersRound,
} from 'lucide-react'
import type { Context } from '../App'
import { projectBridge } from './api'
import { CloudPanel } from './CloudPanel'
import { CreativePanel } from './CreativePanel'
import { PlaytestPanel } from './PlaytestPanel'
import { RojoPanel } from './RojoPanel'
import { TeamPanel } from './TeamPanel'
import { Explorer, type ScriptDraft } from './Explorer'
import { PlayControls } from './PlayControls'
import { errorText, forSelection, registered, selected, type Session } from './session'
import './roblox.css'

const pages = [
  ['session', 'Connect', Monitor],
  ['explorer', 'Explorer', FolderTree],
  ['play', 'Play & debug', Camera],
  ['multiplayer', 'Multiplayer', Gamepad2],
  ['rojo', 'Rojo', GitBranch],
  ['creative', 'Art & media', Paintbrush],
  ['team', 'Team', UsersRound],
  ['cloud', 'Open Cloud', Cloud],
] as const
type Page = (typeof pages)[number][0]
type Props = { ctx: Context; initial?: Page; onDirty: (value: boolean) => void }
const empty: Session = {
  installed: false,
  connected: false,
  running: false,
  studios: [],
  history: [],
  tools: [],
}

export default function RobloxPanel(props: Props) {
  const { project, state, panel } = props.ctx
  const global = state.settings.find((item) => item.id === 'global')
  if (
    !project.trusted ||
    project.personal ||
    project.kind !== 'Roblox' ||
    project.plugins?.roblox === false ||
    global?.pluginSafeMode ||
    project.denied?.includes('read') ||
    global?.denied?.includes('read')
  )
    return (
      <div className="rb-locked">
        <Blocks size={28} />
        <h3>Studio access is paused</h3>
        <p>
          Open a trusted Roblox project, allow reading its files and enable the integration outside
          plugin safe mode.
        </p>
        <button onClick={() => panel('projects')}>Projects and trust</button>
        <button onClick={() => panel('plugins')}>Plugin settings</button>
      </div>
    )
  return <Workspace {...props} />
}

function Workspace({ ctx, initial = 'session', onDirty }: Props) {
  const { project, scope, insert, state } = ctx
  const global = state.settings.find((row) => row.id === 'global')
  const call = useMemo(
    () => projectBridge(project.id, project.permission),
    [project.id, project.permission],
  )
  const [page, navigate] = useState<Page>(initial)
  const [visited, keep] = useState<Set<Page>>(() => new Set([initial]))
  const [session, update] = useState<Session>(empty)
  const [busy, wait] = useState('')
  const [error, warn] = useState('')
  const [draft, setDraft] = useState<ScriptDraft>()
  const [detached, detach] = useState(false)
  const [rojoDraft, setRojoDraft] = useState(false)
  const [addon, setAddon] = useState('')
  const pane = useRef<HTMLDivElement>(null)
  const checking = useRef(false)
  const generation = useRef(0)
  const stamp = useRef('')
  const live = useMemo(() => forSelection(call, session.token), [call, session.token])
  const active = selected(session)
  const canEdit = registered(session, 'execute_luau')
  const go = (next: Page) => {
    keep((prev) => new Set([...prev, next]))
    navigate(next)
    if (pane.current) pane.current.scrollTop = 0
  }
  const recover =
    !!draft && (detached || !canEdit || active?.mode !== 'Edit' || draft.token !== session.token)
  useEffect(() => {
    if (recover) detach(true)
  }, [recover])
  useEffect(() => {
    onDirty(!!draft || rojoDraft)
  }, [!!draft, rojoDraft, onDirty])
  const query = useCallback(
    async (op: string, id?: string, quiet = false) => {
      if (checking.current) return
      checking.current = true
      const current = ++generation.current
      if (!quiet) {
        wait(op)
        warn('')
      }
      try {
        let reply = await call<Session>('studio.' + op, { token: stamp.current, id })
        if (generation.current !== current) return
        stamp.current = reply.token || ''
        // An existing selection expires from the status cache while this panel is closed.
        // Recheck it without launching a helper or choosing a different window.
        if (op === 'status' && reply.running && reply.selected && !reply.connected && reply.token) {
          update(reply)
          reply = await call<Session>('studio.refresh', { token: reply.token })
          if (generation.current !== current) return
          stamp.current = reply.token || ''
        }
        update(reply)
        if (!quiet || reply.connected) warn('')
      } catch (reason) {
        if (generation.current !== current) return
        const message = errorText(reason)
        if (!quiet || !message.includes('Finish the current Studio action')) {
          warn(message)
          update((old) => ({ ...old, connected: false }))
        }
      } finally {
        if (generation.current === current) {
          checking.current = false
          wait('')
        }
      }
    },
    [call],
  )
  useEffect(() => {
    void query('status')
    return () => {
      generation.current++
      checking.current = false
    }
  }, [query])
  useEffect(() => {
    if (!session.running || !session.selected) return
    const timer = window.setInterval(() => {
      if (!document.hidden) void query('refresh', undefined, true)
    }, 14000)
    return () => window.clearInterval(timer)
  }, [query, session.running, session.selected?.id])
  useEffect(() => {
    if (page !== 'multiplayer') return
    let done = false
    void call<{ status: string }>('playtest.installed')
      .then((result) => {
        if (!done) setAddon(result.status)
      })
      .catch(() => {
        if (!done) setAddon('unverified')
      })
    return () => {
      done = true
    }
  }, [page, call])
  const refresh = useCallback(() => query('refresh'), [query])
  const ask = (op: string, id?: string) => {
    void query(op, id)
  }
  const status = active
    ? active.mode
    : session.running
      ? session.selected
        ? 'Unverified'
        : 'Choose a place'
      : 'Disconnected'
  const content = (id: Page) => {
    if (id === 'session')
      return (
        <div className="rb-section">
          <div className="rb-title">
            <div>
              <h3>Studio windows</h3>
              <p className="rb-note">
                Choose the open place that belongs to this project. Connecting starts only Roblox’s
                signed local MCP helper.
              </p>
            </div>
            {session.running ? (
              <button disabled={!!busy} onClick={() => ask('disconnect')}>
                Disconnect
              </button>
            ) : (
              <button
                className="primary"
                disabled={!!busy || !session.installed}
                onClick={() => ask('connect')}
              >
                {busy === 'connect' ? 'Connecting…' : 'Connect Studio'}
              </button>
            )}
          </div>
          {!session.installed && !busy && (
            <p role="status">
              No Studio MCP installation found. Install or update Roblox Studio for Windows, then
              check again.
            </p>
          )}
          {session.running && !session.studios.some((v) => v.selectable) && (
            <p role="status">
              No open places detected. Open a place in Studio, enable its MCP server and refresh.
            </p>
          )}
          {session.studios.map((v) => (
            <div className="rb-window" key={v.id}>
              <Blocks aria-hidden="true" />
              <div>
                <strong>{v.name || 'Studio start page'}</strong>
                <small>
                  {[
                    v.mode,
                    v.selectable
                      ? v.cloud
                        ? 'Place ' + (v.placeId || 'ID unavailable')
                        : 'Local file'
                      : 'Open a place first',
                    'Window ' + v.id.slice(-8),
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                </small>
              </div>
              <button
                disabled={!v.selectable || !!busy}
                className={v.id === active?.id ? 'primary' : ''}
                onClick={() => (v.id === active?.id ? go('explorer') : ask('select', v.id))}
              >
                {v.id === active?.id ? 'Open Explorer' : 'Select place'}
              </button>
            </div>
          ))}
          {session.running && !canEdit && (
            <p className="rb-note">
              This session has no targeted Luau tool. Check your Studio version and MCP access.
            </p>
          )}
          <div className="rb-setup">
            <h4>First connection</h4>
            <ol>
              <li>In Studio, open your local place. Start with an unpublished test copy.</li>
              <li>
                Open Assistant → … → Manage MCP Servers. Turn on <b>Enable Studio as MCP server</b>.
              </li>
              <li>
                Connect here, review the window name and select it. Refresh if Studio changes
                places.
              </li>
            </ol>
            <p className="rb-note">
              Connection checks run while these controls are open. Idle sessions close after 15
              minutes. Changes, tests and transfers each require review.
            </p>
          </div>
          <div className="rb-grid rb-shortcuts">
            <button onClick={() => go('rojo')}>
              <GitBranch /> Work from local files
            </button>
            <button onClick={() => go('multiplayer')}>
              <Gamepad2 /> Prepare a multiplayer test
            </button>
            <button onClick={() => go('team')}>
              <UsersRound /> Choose the Roblox team
            </button>
          </div>
        </div>
      )
    if (id === 'team')
      return (
        <TeamPanel
          project={project}
          chat={scope.chat}
          workerLimit={Math.min(project.workers ?? 32, global?.workers ?? 4)}
        />
      )
    if (id === 'rojo') return <RojoPanel project={project} call={call} onDirty={setRojoDraft} />
    if (id === 'cloud') return <CloudPanel project={project} call={call} />
    if (id === 'creative') return <CreativePanel project={project} call={call} insert={insert} />
    if (id === 'multiplayer')
      return (
        <>
          <div className="rb-window">
            <Gamepad2 />
            <div>
              <strong>Optional Studio plugin</strong>
              <small>
                {addon === 'verified'
                  ? 'Verified on disk. Reopen Studio, then use Plugins → Playtests. The local bridge starts off.'
                  : addon === 'different'
                    ? 'Your copy differs. Keep it and save the updated plugin separately to compare.'
                    : 'Use the Studio plugin to run multiple test clients on an unpublished copy.'}
              </small>
            </div>
            {addon !== 'verified' && (
              <button
                disabled={!!busy || addon !== 'missing'}
                onClick={async () => {
                  wait('install')
                  warn('')
                  try {
                    setAddon((await call<{ status: string }>('playtest.install')).status)
                  } catch (e) {
                    warn(errorText(e))
                  } finally {
                    wait('')
                  }
                }}
              >
                Install in Studio…
              </button>
            )}
          </div>
          <PlaytestPanel
            call={live}
            connected={!!active && active.mode === 'Edit' && !active.cloud && canEdit}
            insert={insert}
          />
        </>
      )
    if (id === 'explorer' && recover && draft)
      return (
        <section className="rb-section">
          <h3>Unsaved Luau draft</h3>
          <p>
            The selected Studio session changed. Copy your edits before reading a script again. This
            draft cannot be applied to another session.
          </p>
          <strong>{draft.path.join(' / ')}</strong>
          <textarea
            className="rb-script"
            aria-label="Recovered Luau draft"
            readOnly
            rows={14}
            value={draft.text}
            onFocus={(e) => e.target.select()}
          />
          <div>
            <button
              onClick={() => {
                if (window.confirm('Discard the unsaved Luau draft?')) {
                  setDraft(undefined)
                  detach(false)
                }
              }}
            >
              Discard draft
            </button>
          </div>
        </section>
      )
    if (!active)
      return (
        <section className="rb-section">
          <h3>{id === 'play' ? 'Play and debug' : 'Explore this place'}</h3>
          <p>
            Connect and select a Studio window to inspect its current objects and available
            controls.
          </p>
          <div>
            <button onClick={() => go('session')}>Choose a Studio window</button>
          </div>
        </section>
      )
    if (id === 'play')
      return <PlayControls key={session.token} session={session} call={live} refresh={refresh} />
    return canEdit ? (
      <Explorer
        key={JSON.stringify([session.token, active.mode])}
        session={session}
        call={live}
        refresh={refresh}
        onDraft={setDraft}
      />
    ) : (
      <p>Explorer needs Studio’s targeted Luau tool. Update Studio and reconnect.</p>
    )
  }
  return (
    <div className="roblox-workspace" data-pending-script={draft || rojoDraft ? true : undefined}>
      <header className="rb-header">
        <div className="rb-session">
          <span data-live={!!active} />
          <strong>{active?.name || project.name}</strong>
          <small>{status}</small>
          <button
            aria-label="Refresh Studio connection"
            title="Refresh Studio connection"
            disabled={!!busy}
            onClick={() => void query(session.running ? 'refresh' : 'status')}
          >
            <RefreshCw size={17} />
          </button>
        </div>
        <nav aria-label="Roblox tools">
          {pages.map(([id, label, Icon]) => (
            <button key={id} aria-current={page === id ? 'page' : undefined} onClick={() => go(id)}>
              <Icon size={17} />
              {label}
            </button>
          ))}
        </nav>
        <label className="rb-picker">
          Workspace
          <select onChange={(e) => go(e.target.value as Page)} value={page}>
            {pages.map(([id, label]) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
        </label>
      </header>
      <div
        ref={pane}
        className="rb-body"
        tabIndex={0}
        aria-label="Roblox controls"
        onFocusCapture={(e) => {
          if (!(e.target instanceof HTMLTextAreaElement)) return
          const box = e.currentTarget.getBoundingClientRect()
          const field = e.target.getBoundingClientRect()
          if (field.top < box.top || field.bottom > box.bottom)
            e.target.scrollIntoView({ block: 'center', inline: 'nearest' })
        }}
      >
        {error && (
          <p className="rb-error" role="alert">
            {error}
          </p>
        )}
        {recover && page !== 'explorer' && (
          <p role="status">
            You have an unsaved script. <button onClick={() => go('explorer')}>View draft</button>
          </p>
        )}
        {pages.map(
          ([id]) =>
            visited.has(id) && (
              <div key={id} hidden={page !== id}>
                {content(id)}
              </div>
            ),
        )}
      </div>
    </div>
  )
}
