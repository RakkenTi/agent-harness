import { useEffect, useRef, useState, type ReactNode } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  Columns2,
  PanelBottom,
  PanelLeft,
  PanelRight,
  PanelRightOpen,
  ExternalLink,
  X,
  LayoutTemplate,
} from 'lucide-react'
import { Panel, panels } from './Panel'
import type { Context } from './App'
import type { ReviewDrafts } from './reviewDrafts'
import type { BoardDrafts } from './BoardDrafts'
import type { DraftQueue } from './drafts'
import { remember, keep, errorText, type Chip, type Scope } from './model'
import { Tool } from './ui'

type Edge = 'left' | 'right' | 'bottom'
type Stack = { items: string[]; active: string; size: number }
type Layout = Record<Edge, Stack>
const stack = (size: number): Stack => ({ items: [], active: '', size })
const empty = (): Layout => ({ left: stack(320), right: stack(410), bottom: stack(330) })
const edges: Edge[] = ['left', 'right', 'bottom']
export const dockable = (panel: string) =>
  !['settings', 'plugins', 'tool-setup', 'projects', 'tools', 'layout', 'undo', 'roblox', 'roblox-cloud', 'roblox-rojo'].includes(panel) && Object.hasOwn(panels, panel)
export const floating =
  getCurrentWindow().label.replace(/^panel-/, '') !== 'main' ? getCurrentWindow().label.slice(6) : ''
const resolveReview = 'Send or discard unsent feedback in Verification first.'
export function useLayout(project: string, report: (e: string) => void, reviews: ReviewDrafts, queue: DraftQueue, boards?: BoardDrafts) {
  const key = 'layout.' + project
  const [cache, set] = useState<Record<string, Layout>>({})
  const current = cache[key] ?? remember(key, empty())
  function apply(layout: Layout) {
    set((c) => ({ ...c, [key]: layout }))
    keep(key, layout)
  }
  function without(name: string) {
    const layout = structuredClone(current)
    for (const edge of edges) {
      const group = layout[edge]
      group.items = group.items.filter((p) => p !== name)
      if (group.active === name) group.active = group.items.at(-1) ?? ''
    }
    return layout
  }
  function dock(name: string, edge: Edge = 'right') {
    if (!dockable(name)) return
    const layout = without(name)
    layout[edge].items.push(name)
    layout[edge].active = name
    apply(layout)
  }
  async function beforeMove(name: string) {
    if (name === 'check' && reviews.first()) throw Error(resolveReview)
    if (name === 'board' && boards?.first()) throw Error('Save or discard the unsaved board changes first.')
    if (name === 'side') {
      if (document.querySelector('[data-side-edit]'))
        throw Error('Finish or cancel the side chat edit first.')
      if (document.querySelector('[data-side-busy]'))
        throw Error('Wait for the side chat request to finish saving.')
      // A detached window can have drafts for several parents. Drain them
      // all before transferring control, including a just-switched chat.
      await queue.flush()
    }
  }
  async function detach(name: string) {
    try {
      await beforeMove(name)
      await invoke('detach', { name })
      apply(without(name))
      return true
    } catch (e) {
      report(errorText(e))
      return false
    }
  }
  return { current, apply, dock, detach, beforeMove, close: (name: string) => apply(without(name)) }
}
export type Controller = ReturnType<typeof useLayout>

export function PanelTools({
  name,
  layout,
  close,
}: {
  name: string
  layout: Controller
  close: () => void
}) {
  if (!dockable(name)) return null
  return (
    <>
      {edges.map((edge) => (
        <Tool
          key={edge}
          label={'Dock ' + edge}
          onClick={() => {
            layout.dock(name, edge)
            close()
          }}
        >
          {edge === 'left' ? <PanelLeft /> : edge === 'right' ? <PanelRight /> : <PanelBottom />}
        </Tool>
      ))}
      <Tool
        label="Detach panel"
        onClick={() =>
          void layout.detach(name).then((ok) => {
            if (ok) close()
          })
        }
      >
        <ExternalLink />
      </Tool>
    </>
  )
}
export function Presets({ ctx }: { ctx: Context }) {
  const layout = ctx.layout
  const key = 'presets.' + ctx.project.id
  const [saved, save] = useState<{ name: string; layout: Layout }[]>(() => remember(key, []))
  const [title, name] = useState('')
  function persist(next: typeof saved) {
    keep(key, next)
    save(next)
  }
  return (
    <>
      <div className="row">
        <h3>
          <LayoutTemplate /> Layout presets
        </h3>
        <button
          onClick={() => {
            layout.apply(empty())
            ctx.panel('')
          }}
        >
          Chat only
        </button>
      </div>
      <p>
        Dock panels to the left, right or bottom. Drag the dividers to resize. Each project keeps its own
        layout.
      </p>
      <form
        className="row"
        onSubmit={(e) => {
          e.preventDefault()
          if (!title.trim()) return
          persist([
            ...saved.filter((p) => p.name !== title.trim()),
            { name: title.trim(), layout: layout.current },
          ])
          name('')
        }}
      >
        <input
          placeholder="Preset name"
          aria-label="Preset name"
          required
          maxLength={80}
          value={title}
          onChange={(e) => name(e.target.value)}
        />
        <button type="submit">Save layout</button>
      </form>
      {saved.map((p) => (
        <div className="row record" key={p.name}>
          <button
            onClick={() => {
              layout.apply(p.layout)
              ctx.panel('')
            }}
          >
            {p.name}
          </button>
          <Tool label={'Delete ' + p.name} onClick={() => persist(saved.filter((item) => item !== p))}>
            <X />
          </Tool>
        </div>
      ))}
    </>
  )
}
function Dock({ edge, ctx }: { edge: Edge; ctx: Context }) {
  const layout = ctx.layout,
    group = layout.current[edge]
  const [size, resize] = useState<number>()
  const host = useRef<HTMLDivElement>(null)
  const name = group.active
  if (!name || !group.items.length) return null
  const horizontal = edge !== 'bottom'
  const min = horizontal ? 240 : 155
  const change = (v: Partial<Stack>) => layout.apply({ ...layout.current, [edge]: { ...group, ...v } })
  const move = (v: number) =>
    Math.round(
      Math.max(min, Math.min(v, horizontal ? window.innerWidth * 0.58 : window.innerHeight * 0.68)),
    )
  const style = { flexBasis: (size ?? group.size) + 'px' }
  return (
    <section ref={host} className={'dock ' + edge} style={style}>
      <div className="tabs">
        <div role="tablist">
          {group.items.map((item) => (
            <button
              role="tab"
              aria-selected={name === item}
              key={item}
              draggable
              onDragStart={(e) => e.dataTransfer.setData('application/x-agent-panel', item)}
              onClick={() => change({ active: item })}
            >
              {panels[item]}
            </button>
          ))}
        </div>
        <Tool
          label="Move to next split"
          onClick={() => layout.dock(name, edges[(edges.indexOf(edge) + 1) % edges.length])}
        >
          <Columns2 />
        </Tool>
        <Tool label="Detach panel" onClick={() => void layout.detach(name)}>
          <ExternalLink />
        </Tool>
        <Tool label={'Close ' + panels[name]} onClick={() => layout.close(name)}>
          <X />
        </Tool>
      </div>
      <div
        className="dialog-content"
        role="tabpanel"
        onDragOver={(e) => {
          if (e.dataTransfer.types.includes('application/x-agent-panel')) e.preventDefault()
        }}
        onDrop={(e) => {
          const name = e.dataTransfer.getData('application/x-agent-panel')
          if (name) {
            e.preventDefault()
            layout.dock(name, edge)
          }
        }}
      >
        <Panel key={name} name={name} ctx={ctx} embedded />
      </div>
      <div
        className="resizer"
        role="separator"
        tabIndex={0}
        aria-label={'Resize ' + edge + ' panels'}
        aria-orientation={horizontal ? 'vertical' : 'horizontal'}
        onKeyDown={(e) => {
          if (['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(e.key)) {
            e.preventDefault()
            const inc =
              edge === 'left'
                ? e.key === 'ArrowRight'
                : edge === 'right'
                  ? e.key === 'ArrowLeft'
                  : e.key === 'ArrowUp'
            change({ size: move(group.size + (inc ? 20 : -20)) })
          }
        }}
        onPointerDown={(e) => {
          const element = e.currentTarget,
            start = horizontal ? e.clientX : e.clientY,
            initial = horizontal ? host.current!.offsetWidth : host.current!.offsetHeight
          const calc = (ev: PointerEvent) =>
            move(initial + ((horizontal ? ev.clientX : ev.clientY) - start) * (edge === 'left' ? 1 : -1))
          element.setPointerCapture(e.pointerId)
          element.onpointermove = (ev) => resize(calc(ev))
          element.onpointerup = (ev) => {
            change({ size: calc(ev) })
            resize(undefined)
            element.onpointermove = null
            element.onpointerup = null
          }
          element.onpointercancel = () => {
            resize(undefined)
            element.onpointermove = null
            element.onpointerup = null
          }
        }}
      />
    </section>
  )
}
type Transfer = { kind: string; scope: Scope; data: unknown }
const channel = new BroadcastChannel('agent-workspace-panels')
export function LayoutFrame({ ctx, children }: { ctx: Context; children: ReactNode }) {
  const latest = useRef(ctx)
  latest.current = ctx
  const protectedPanel = floating === 'check' || floating === 'side' || floating === 'board'
  const dockOnClose = useRef(false)
  const [guarded, ready] = useState(!protectedPanel)
  useEffect(() => {
    if (!protectedPanel) return
    const win = getCurrentWindow()
    let disposed = false
    let closing = false
    let stop: (() => void) | undefined
    // Register before mounting editable results. Tauri's automatic destruction
    // would need extra privileges. Release our listener and use ordinary Close.
    async function arm() {
      try {
        const remove = await win.onCloseRequested(async event => {
          event.preventDefault()
          if (disposed || closing) return
          closing = true
          document.body.inert = true
          try {
            await latest.current.layout.beforeMove(floating)
            if (dockOnClose.current)
              channel.postMessage({ kind: 'dock', data: floating, scope: latest.current.scope })
            await remove()
            stop = undefined
            await win.close()
          } catch (e) {
            dockOnClose.current = false
            document.body.inert = false
            closing = false
            latest.current.report(errorText(e))
            if (!stop && !disposed) {
              ready(false)
              void arm()
            }
          }
        })
        if (disposed) remove()
        else {
          stop = remove
          ready(true)
        }
      } catch (e) {
        if (!disposed) latest.current.report(errorText(e))
      }
    }
    void arm()
    return () => {
      disposed = true
      stop?.()
    }
  }, [protectedPanel])
  useEffect(() => {
    if (floating) return
    function receive({ data: m }: MessageEvent<Transfer>) {
      const c = latest.current
      if (m.scope.project !== c.scope.project || m.scope.chat !== c.scope.chat ||
          m.scope.branch !== c.scope.branch) {
        c.report('The active chat changed. Retry the panel action.')
        return
      }
      switch (m.kind) {
        case 'follow':
          c.follow(...(m.data as Parameters<Context['follow']>))
          break
        case 'drag':
          c.drag(...(m.data as Parameters<Context['drag']>))
          break
        case 'reference':
          c.reference(m.data as Chip)
          break
        case 'insert':
          c.insert(m.data as string)
          break
        case 'navigate':
          c.navigate(m.data as Scope)
          break
        case 'direct':
          c.direct(m.data as string)
          break
        case 'panel':
          c.panel(m.data as string)
          break
        case 'inspect':
          c.inspect(m.data as Chip)
          break
        case 'dock':
          c.layout.dock(m.data as string)
          break
      }
    }
    channel.addEventListener('message', receive)
    return () => channel.removeEventListener('message', receive)
  }, [])
  if (floating) {
    const send = (kind: string, data: unknown) => channel.postMessage({ kind, data, scope: ctx.scope })
    const child = {
      ...ctx,
      follow: (...args: Parameters<Context['follow']>) => send('follow', args),
      drag: (...data: Parameters<Context['drag']>) => send('drag', data),
      reference: (v: Chip) => send('reference', v),
      insert: (v: string) => send('insert', v),
      navigate: (v: Scope) => send('navigate', v),
      direct: (v: string) => send('direct', v),
      panel: (v: string) => send('panel', v),
      inspect: (v: Chip) => send('inspect', v),
    }
    return (
      <div className="floating">
        <div className="tabs">
          <strong>{panels[floating]}</strong>
          <small className="grow">{ctx.project.name}</small>
          {ctx.reviewDrafts?.first() && <small role="status">Unsent feedback</small>}
          {ctx.boardDrafts?.first() && <small role="status">Unsaved board changes</small>}
          <button
            onClick={() => {
              if (protectedPanel && guarded) dockOnClose.current = true
              else send('dock', floating)
              void getCurrentWindow().close().catch(e => {
                dockOnClose.current = false
                ctx.report(errorText(e))
              })
            }}
          >
            <PanelRightOpen />
            Dock
          </button>
        </div>
        <div className="dialog-content">
          {guarded ? <Panel name={floating} ctx={child} embedded /> :
            <p>Waiting for window close protection. If unavailable, reopen the panel in the main window.</p>}
        </div>
      </div>
    )
  }
  return (
    <div className="desk">
      <Dock ctx={ctx} edge="left" />
      <div className="desk-body">
        {children}
        <Dock ctx={ctx} edge="bottom" />
      </div>
      <Dock ctx={ctx} edge="right" />
    </div>
  )
}
