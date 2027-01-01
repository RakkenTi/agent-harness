import { lazy, Suspense, useEffect, useRef, useState, type ReactNode } from 'react'
import { invoke } from '@tauri-apps/api/core'
import {
  ArrowUpRight,
  Boxes,
  ChevronRight,
  CircleArrowUp,
  Cpu,
  FolderCheck,
  HardDrive,
  Power,
  Puzzle,
  RotateCw,
  Search,
  Settings2,
  ShieldCheck,
  ToolCase,
  Users,
} from 'lucide-react'
import type { Context } from './App'
import { Plugins, available } from './Plugins'
import { PreferencesPanel } from './Preferences'
import { Storage } from './Storage'
import { ToolSetup } from './ToolSetup'
import { Updates } from './Updates'
import './settings.css'

const Machine = lazy(() => import('./Machine'))
const sections = [
  ['general', 'General', Settings2, 'Workspace', 'version quit tray runtime sign in codex'],
  [
    'plugins',
    'Plugins',
    Puzzle,
    'Workspace',
    'creative tools editor godot blender studio wiki meshy elevenlabs roblox rojo mcp extensions offline package adapter',
  ],
  [
    'workers',
    'Workers and context',
    Users,
    'Workspace',
    'swarm limits tasks usage reasoning concurrency permission restricted operations',
  ],
  [
    'access',
    'Projects and trust',
    FolderCheck,
    'Access',
    'folder connection connector policy blocked sandbox permissions windows helper',
  ],
  ['tools', 'Development tools', ToolCase, 'Access', 'install dependencies command line cli setup'],
  [
    'storage',
    'Storage and retention',
    HardDrive,
    'Application',
    'cache archive disk cleanup location history backup',
  ],
  [
    'updates',
    'App updates',
    CircleArrowUp,
    'Application',
    'install automatic signed channel notify version rollback',
  ],
] as const
type Page = (typeof sections)[number][0]

function Jump({
  children,
  detail,
  go,
  external = false,
}: {
  children: ReactNode
  detail: string
  go: () => void
  external?: boolean
}) {
  return (
    <button className="pref-jump" onClick={go}>
      <span>
        <strong>{children}</strong>
        <small>{detail}</small>
      </span>
      {external ? <ArrowUpRight /> : <ChevronRight />}
    </button>
  )
}

export function Settings({
  ctx,
  onNotesOpened,
  initial = 'general',
}: {
  ctx: Context
  onNotesOpened?: () => void
  initial?: Page
}) {
  const { cap, project, panel, state } = ctx
  const [active, setActive] = useState<Page>(onNotesOpened ? 'updates' : initial)
  const [visited, remember] = useState<Set<Page>>(() => new Set([active]))
  const [query, filter] = useState('')
  const nav = useRef<HTMLElement>(null)
  const body = useRef<HTMLDivElement>(null)
  const [fault, report] = useState('')
  const global = state.settings.find((item) => item.id === 'global')
  const match = sections.filter(([, label, , group, tags]) =>
    (label + ' ' + group + ' ' + tags).toLowerCase().includes(query.trim().toLowerCase()),
  )
  function choose(page: Page) {
    remember((prev) => new Set(prev).add(page))
    filter('')
    setActive(page)
    if (body.current) body.current.scrollTop = 0
  }
  useEffect(() => {
    if (onNotesOpened) choose('updates')
  }, [onNotesOpened])
  const notes = active === 'updates' ? onNotesOpened : undefined
  function general() {
    return (
      <>
        <div className="pref-status">
          <Cpu aria-hidden="true" />
          <div>
            <strong>
              {cap?.authenticated
                ? 'Signed in to Codex'
                : cap
                  ? 'Sign in with Codex to continue'
                  : 'Checking Codex…'}
            </strong>
            {cap && (
              <small>
                Native Persistent · {cap.persistent ? 'Available' : 'Unavailable in this runtime'}
              </small>
            )}
          </div>
          <button onClick={ctx.probe}>
            <RotateCw /> Check again
          </button>
        </div>
        <h4>Workspace</h4>
        <div className="pref-links">
          <Jump
            go={() => choose('plugins')}
            detail="Creative tools, integrations and local packages"
          >
            Plugins
          </Jump>
          <Jump
            go={() => panel('providers')}
            detail="Accounts, model order, teams and costs"
            external
          >
            Model providers
          </Jump>
          <Jump
            go={() => panel('background')}
            detail="Scheduling, worker activity and budgets"
            external
          >
            Background work and usage limits
          </Jump>
          <Jump go={() => panel('hub')} detail="Pair this computer and review shared work" external>
            Harness Hub
          </Jump>
        </div>
        <h4>Desktop</h4>
        <Jump
          go={() => choose('updates')}
          detail={
            state.updates?.[0]?.pending?.version
              ? 'Review version ' + state.updates[0].pending!.version
              : global?.updates === 'auto'
                ? 'Automatically when idle'
                : global?.updates === 'notify'
                  ? 'Notify only'
                  : 'Check the update channel'
          }
        >
          App updates
        </Jump>
        <div className="pref-end">
          <span>Closing the window keeps work running in the tray.</span>
          <button onClick={() => void invoke('quit').catch((error) => report(String(error)))}>
            <Power /> Quit
          </button>
        </div>
        {fault && <p role="alert">{fault}</p>}
      </>
    )
  }
  function content(page: Page) {
    switch (page) {
      case 'general':
        return general()
      case 'updates':
        return <Updates ctx={ctx} onNotesOpened={notes} page />
      case 'plugins':
        return <Plugins key={project.id} ctx={ctx} page />
      case 'workers':
        return (
          <>
            <PreferencesPanel ctx={ctx} page />
            <Jump go={() => panel('background')} detail="Manage schedules and budgets" external>
              Background work and usage limits
            </Jump>
          </>
        )
      case 'access':
        return (
          <>
            <div className="pref-status">
              <ShieldCheck />
              <div>
                <strong>{project.name}</strong>
                <small>
                  {project.personal
                    ? 'Personal workspace'
                    : project.trusted
                      ? 'Trusted folder'
                      : 'Restricted folder'}
                </small>
              </div>
            </div>
            <Jump go={() => panel('projects')} detail="Review folders and change access" external>
              Projects and trust
            </Jump>
            {available(project, 'connector') && (
              <Jump
                go={() => panel('connector')}
                detail="Review the linked source and sync settings"
                external
              >
                Connector connection
              </Jump>
            )}
            <Jump
              go={() => choose('workers')}
              detail="Choose which actions to block in this project or across all projects"
            >
              Restricted operations
            </Jump>
            <Suspense fallback={<p>Checking Windows helper…</p>}>
              <Machine key={project.id + ':' + project.permission} ctx={ctx} />
            </Suspense>
          </>
        )
      case 'tools':
        return <ToolSetup key={project.id} ctx={ctx} page />
      case 'storage':
        return <Storage ctx={ctx} page />
    }
  }
  return (
    <div className="pref-shell">
      <div className="pref-rail">
        <label className="pref-filter">
          <Search size={17} />
          <input
            type="search"
            aria-label="Find a setting"
            placeholder="Find a setting"
            value={query}
            onChange={(event) => filter(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Escape' && query) {
                event.preventDefault()
                event.stopPropagation()
                filter('')
              }
              if (event.key === 'ArrowDown') {
                event.preventDefault()
                nav.current?.querySelector('button')?.focus()
              }
              if (event.key === 'Enter' && match.length) {
                event.preventDefault()
                event.stopPropagation()
                choose(match[0][0])
                body.current?.focus()
              }
            }}
          />
        </label>
        <label className="pref-compact">
          Section
          <select value={active} onChange={(e) => choose(e.target.value as Page)}>
            {sections.map(([id, label]) => (
              <option value={id} key={id}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <nav
          ref={nav}
          aria-label="Settings sections"
          onKeyDown={(event) => {
            const buttons = Array.from(event.currentTarget.querySelectorAll('button'))
            const index = buttons.indexOf(event.target as HTMLButtonElement)
            if (index < 0) return
            const target = (
              {
                Home: 0,
                End: buttons.length - 1,
                ArrowDown: (index + 1) % buttons.length,
                ArrowUp: (index + buttons.length - 1) % buttons.length,
              } as Record<string, number>
            )[event.key]
            if (target !== undefined) {
              event.preventDefault()
              buttons[target]?.focus()
            }
          }}
        >
          {match.map(([id, label, Icon, group], i) => (
            <div key={id}>
              {match[i - 1]?.[3] !== group && <h4>{group}</h4>}
              <button aria-current={id === active ? 'page' : undefined} onClick={() => choose(id)}>
                <Icon aria-hidden="true" />
                {label}
              </button>
            </div>
          ))}
          {!match.length && <p role="status">No matching section.</p>}
        </nav>
        <div className="pref-version">
          <Boxes size={16} />
          Agent Harness {state.version}
        </div>
      </div>
      <div ref={body} tabIndex={-1} className="pref-body">
        {sections.map(
          ([id, label]) =>
            visited.has(id) && (
              <div key={id} hidden={active !== id} className={'pref-page pref-' + id}>
                <div className="pref-heading">
                  <h3>{label}</h3>
                  {id !== 'updates' && <span title={project.name}>{project.name}</span>}
                </div>
                {content(id)}
              </div>
            ),
        )}
      </div>
    </div>
  )
}

const toolGroups = [
  ['Work', ['board', 'activity', 'history', 'side', 'check', 'usage', 'background', 'memory']],
  [
    'Project',
    ['files', 'git', 'review', 'undo', 'terminal', 'decisions', 'knowledge', 'library', 'publish'],
  ],
  ['Editors and services', ['roblox', 'game', 'evidence', 'connector', 'hub', 'providers']],
  ['Workspace', ['commands', 'projects', 'layout', 'settings']],
] as const
export function WorkspaceTools({ ctx, panels }: { ctx: Context; panels: Record<string, string> }) {
  const [query, set] = useState('')
  const groups = toolGroups.map(([label, names]) => ({
    label,
    names: names.filter(
      (name) =>
        panels[name] &&
        available(ctx.project, name) &&
        (label + ' ' + panels[name]).toLowerCase().includes(query.trim().toLowerCase()),
    ),
  }))
  const first = groups.flatMap((g) => g.names)[0]
  return (
    <div className="tool-directory">
      <label className="pref-filter">
        <Search size={18} />
        <input
          type="search"
          placeholder="Find tools"
          aria-label="Find tools"
          value={query}
          onChange={(e) => set(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && first) {
              e.preventDefault()
              e.stopPropagation()
              ctx.panel(first)
            }
          }}
        />
      </label>
      {!first && <p role="status">No matching tools.</p>}
      {groups.map(
        (group) =>
          !!group.names.length && (
            <div key={group.label}>
              <h3>{group.label}</h3>
              <div className="menu-list">
                {group.names.map((k) => (
                  <button key={k} onClick={() => ctx.panel(k)}>
                    {panels[k]}
                    <ChevronRight />
                  </button>
                ))}
              </div>
            </div>
          ),
      )}
    </div>
  )
}
