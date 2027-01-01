import { invoke } from '@tauri-apps/api/core'
import { useEffect, useId, useState } from 'react'
import type { Options, Run } from './model'

type Decision = { count: number; editing: boolean; reason: string; local?: 'connector' | 'account' }

export function useRoutePreview(text: string, options: Options, limit: number) {
  const { mode, count, access, strategy, strategySlots, robloxTeam } = options
  const [last, record] = useState<(Decision & { key: string })>()
  const key = text && !text.startsWith('/') ? [mode, count, access, strategy, strategySlots, robloxTeam, limit, text].join('|') : ''
  useEffect(() => {
    if (!key) return
    let current = true
    const timer = setTimeout(async () => {
      try {
        const route = await invoke<Decision>('preview_route', {
          text, options: { mode, count, access, strategy, strategySlots,
            ...(robloxTeam ? { robloxTeam, route: 'queue' } : {}) }, limit,
        })
        if (current && (route?.count || route?.local === 'connector' || route?.local === 'account')) record({ ...route, key })
      } catch {
        // Dispatch checks the real request. Never infer a route when preview is unavailable.
        if (current) record(undefined)
      }
    }, 200)
    return () => {
      current = false
      clearTimeout(timer)
    }
  }, [key, text, mode, count, access, strategy, strategySlots, robloxTeam, limit])
  return key && last?.key === key ? last : undefined
}

export function RouteStatus({ preview, run, root, project, open, directing }: {
  preview?: Decision
  run?: Run
  root?: string
  project?: string
  open?: () => void
  directing: boolean
}) {
  const id = useId()
  const [hidden, hide] = useState(false)
  const active = run?.count && run.mode ? {
    count: run.count, editing: !!run.editing, reason: run.routingReason,
  } : undefined
  const route = preview ?? active
  const name = project || root?.split(/[\\/]/).filter(Boolean).pop()
  if (!name && !route && !directing) return <span className="grow" />
  const label = preview?.local === 'connector' ? 'Connector lookup · No model' :
    preview?.local === 'account' ? 'Account status · No model' :
    route && ((route.count > 1 ? 'Swarm ×' + route.count : 'Solo') +
    (route.editing ? ' · Isolated changes' : ' · Read only'))
  const detail = directing ? 'Message to the selected worker' : label
  return (
    <div className="route-slot">
      <button type="button" className="route-summary" aria-describedby={id}
        onFocus={() => hide(false)} onMouseEnter={() => hide(false)}
        onKeyDown={(e) => { if (e.key === 'Escape') hide(true) }}
        onClick={() => open ? open() : hide(!hidden)}
        aria-label={[detail, name, open && 'Projects and trust'].filter(Boolean).join(' · ')}>
        {detail && <span className="ellipsis">{detail}</span>}
        {name && <span className="route-project ellipsis">{name}</span>}
      </button>
      <span role="tooltip" id={id} className="route-tooltip" hidden={hidden}>
        {detail && <strong>{directing ? detail : (preview ? 'Preview · ' : 'Run · ') + detail}</strong>}
        {!directing && route?.reason && <span>{route.reason}</span>}
        {preview?.editing && preview.count > 1 && <span>The planner can narrow the team.</span>}
        {root && <span>{root}</span>}
        {open && <span>Open Projects and trust</span>}
      </span>
    </div>
  )
}
