import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'
import { TerminalSquare, ExternalLink, Plus, X } from 'lucide-react'
import type { Context } from './App'
import { errorText, remember, keep } from './model'
import { Tool } from './ui'

type Tab = {
  id: string
  directory: string
  task: string
  pid: number
  at: number
}
const terminal = <T,>(project: string, op: string, tab = '', data = {}) =>
  invoke<T>('terminal', { project, request: { op, tab, ...data } })
function Pane({
  project,
  tab,
  report,
}: {
  project: string
  tab: Tab
  report: (msg: string) => void
}) {
  const view = useRef<HTMLDivElement>(null)
  const [exit, end] = useState<number>()
  const [lost, disconnect] = useState(false)
  const tools = useRef<{ interrupt: () => void; clear: () => void } | null>(null)
  useEffect(() => {
    if (lost) return
    const screen = new Terminal({
      cursorBlink: true,
      fontSize: 13,
      fontFamily: 'Cascadia Mono, Consolas, monospace',
      scrollback: 12000,
      theme: {
        background: '#131519',
        foreground: '#e8edf3',
        cursor: '#a9cbfc',
        selectionBackground: '#36547b',
      },
      allowProposedApi: false,
    })
    const fit = new FitAddon()
    screen.loadAddon(fit)
    const element = view.current!
    screen.open(element)
    let cancelled = false,
      cursor = 0,
      timeout = 0
    let serial = Promise.resolve()
    function send(action: string, data: object) {
      serial = serial
        .then(async () => {
          if (!cancelled) await terminal(project, action, tab.id, data)
        })
        .catch((e) => {
          if (!cancelled) report(errorText(e))
        })
    }
    screen.onData((text) => {
      for (let i = 0; i < text.length; i += 7000) send('write', { text: text.slice(i, i + 7000) })
    })
    screen.onResize(({ rows, cols }) => send('resize', { rows, cols }))
    // Terminal output is untrusted. Do not allow OSC 52 to change the Windows clipboard.
    screen.parser.registerOscHandler(52, () => true)
    const observer = new ResizeObserver(() => {
      if (element.clientWidth && element.clientHeight) fit.fit()
    })
    observer.observe(element)
    fit.fit()
    screen.focus()
    let reading = false,
      finished = false
    tools.current = {
      interrupt() {
        if (cancelled || finished || document.hidden) return
        send('write', { text: '\x03' })
        screen.focus()
      },
      clear() {
        screen.clear()
        screen.focus()
      },
    }
    const poll = async () => {
      if (reading || finished || cancelled || document.hidden) return
      reading = true
      try {
        const data = await terminal<{
          text: string
          cursor: number
          exit?: number
          truncated: boolean
        }>(project, 'read', tab.id, { cursor })
        if (cancelled) return
        if (data.truncated) screen.writeln('Earlier output left the scrollback buffer.')
        if (data.text) screen.write(data.text)
        cursor = data.cursor
        if (data.exit != null) {
          finished = true
          end(data.exit)
          return
        }
        if (!document.hidden) timeout = window.setTimeout(poll, data.text ? 45 : 180)
      } catch (e) {
        finished = true
        if (!cancelled) {
          disconnect(true)
          report(errorText(e))
        }
      } finally {
        reading = false
      }
    }
    function visibility() {
      clearTimeout(timeout)
      if (!document.hidden) void poll()
    }
    document.addEventListener('visibilitychange', visibility)
    void poll()
    return () => {
      cancelled = true
      tools.current = null
      document.removeEventListener('visibilitychange', visibility)
      clearTimeout(timeout)
      observer.disconnect()
      screen.dispose()
    }
  }, [tab.id, project, report, lost])
  if (lost) return <p>Terminal disconnected. Close the tab or reopen the terminal panel.</p>
  return (
    <>
      <div ref={view} className="xterm-pane" aria-label="Interactive terminal" />
      {!lost && (
        <div className="row">
          <small>
            {exit == null ? 'PID ' + tab.pid : 'Shell exited ' + exit} · {tab.directory}
          </small>
          <button type="button" disabled={exit != null} onClick={() => tools.current?.interrupt()}>
            Interrupt · Ctrl+C
          </button>
          <button type="button" onClick={() => tools.current?.clear()}>
            Clear view
          </button>
        </div>
      )}
    </>
  )
}
export default function TerminalPanel({ ctx }: { ctx: Context }) {
  const blocked = (rules?: string[]) => rules?.some((v) => v === 'read' || v === 'terminal')
  if (
    !ctx.project.trusted ||
    ctx.project.id !== ctx.scope.project ||
    blocked(ctx.project.denied) ||
    ctx.state.settings.some((s) => s.id === 'global' && blocked(s.denied))
  ) {
    return (
      <>
        <p>Terminal access requires a trusted project with read and terminal permissions.</p>
        <button onClick={() => ctx.panel('projects')}>Projects and trust</button>
      </>
    )
  }
  const candidates = ctx.state.tasks.filter(
    (t) => t.project === ctx.project.id && t.tree && !blocked(t.denied),
  )
  // Discard the old scrollback and any pending response on a grant or project change.
  const key = JSON.stringify([
    ctx.project.id,
    ctx.project.permission,
    candidates.map((t) => [t.id, t.tree]),
  ])
  return <Sessions key={key} ctx={ctx} candidates={candidates} />
}

function Sessions({ ctx, candidates }: { ctx: Context; candidates: Context['state']['tasks'] }) {
  const project = ctx.project.id
  const cache = 'terminal.' + project
  const [task, choose] = useState(remember(cache + '.directory', ''))
  const [tabs, list] = useState<Tab[]>([])
  const [selected, select] = useState(remember(cache, ''))
  const [pending, set] = useState(false)
  const [loading, load] = useState(true)
  const [error, report] = useState('')
  const active = tabs.find((t) => t.id === selected) ?? tabs[0]
  const unavailable = !!task && !candidates.some((t) => t.id === task)
  useEffect(() => {
    let cancel = false
    terminal<Tab[]>(project, 'list')
      .then((v) => {
        if (!cancel)
          list(
            v
              .filter((t) => !t.task || candidates.some((c) => c.id === t.task))
              .sort((a, b) => a.at - b.at),
          )
      })
      .catch((e) => {
        if (!cancel) report(errorText(e))
      })
      .finally(() => {
        if (!cancel) load(false)
      })
    return () => {
      cancel = true
    }
  }, [project, ctx.project.permission])
  useEffect(() => {
    if (active) keep(cache, active.id)
  }, [active?.id])
  async function run(action: string, id = '') {
    if (unavailable && action !== 'close') return
    set(true)
    report('')
    try {
      if (action === 'external') {
        await invoke('open_external', {
          project,
          task,
          tool: 'terminal',
          path: '',
          line: 1,
        })
        return
      }
      const result = await terminal<Tab>(project, action, id, {
        task,
        rows: 28,
        cols: 100,
      })
      if (action === 'open') {
        list((v) => [...v, result])
        select(result.id)
        keep(cache + '.directory', task)
      } else list((v) => v.filter((t) => t.id !== id))
    } catch (e) {
      report(errorText(e))
    } finally {
      set(false)
    }
  }
  return (
    <>
      <div className="row">
        <select
          aria-label="Working directory"
          value={task}
          onChange={(e) => choose(e.target.value)}
        >
          {unavailable && (
            <option value={task} disabled>
              Choose a different working directory
            </option>
          )}
          <option value="">{ctx.project.name} · project</option>
          {candidates.map((t) => (
            <option key={t.id} value={t.id}>
              {t.role} {t.number || ''} · {t.objective.slice(0, 38)}
            </option>
          ))}
        </select>
        <button disabled={loading || pending || unavailable} onClick={() => run('open')}>
          <Plus />
          New terminal
        </button>
        <button disabled={pending || unavailable} onClick={() => run('external')}>
          <ExternalLink />
          External
        </button>
      </div>
      {unavailable && (
        <p role="status">Saved worktree unavailable. Select a directory to continue.</p>
      )}
      {error && (
        <p className="warning" role="alert">
          {error}
        </p>
      )}
      {tabs.length === 0 ? (
        <div className="empty-panel">
          <TerminalSquare />
          <p>Open PowerShell in the project or a worker’s worktree.</p>
        </div>
      ) : (
        <>
          <div className="tab-row">
            {tabs.map((t, i) => (
              <div key={t.id}>
                <button
                  aria-pressed={active?.id === t.id}
                  title={t.directory}
                  onClick={() => select(t.id)}
                >
                  PowerShell {i + 1}
                </button>
                <Tool label={'Stop terminal ' + (i + 1)} onClick={() => run('close', t.id)}>
                  <X />
                </Tool>
              </div>
            ))}
          </div>
          {active && <Pane key={active.id} tab={active} project={project} report={report} />}
        </>
      )}
      <p>
        Commands run as your Windows account. Tabs stay open in the tray. Quit stops all shells.
        Output stays in memory.
      </p>
    </>
  )
}
