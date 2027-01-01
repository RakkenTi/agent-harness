import { useLayoutEffect, useMemo, useState, useSyncExternalStore } from 'react'
import type { Options, Project, Settings } from '../model'
import roles from './team.json'

export const teamSize = roles.length

export function teamAvailable(project?: Project, settings?: Settings) {
  return Boolean(
    project?.kind === 'Roblox' &&
    !project.personal &&
    project.trusted &&
    project.plugins?.roblox !== false &&
    !settings?.pluginSafeMode &&
    !settings?.maintenancePending,
  )
}

// The active composer owns the selection. The Studio panel may toggle that
// selection, but it never sees the draft or gains a way to send a message.
type Choice = {
  active: boolean
  disabled: boolean
  reason: string
  toggle: () => void
}

const composers = new Map<string, Choice>()
const listeners = new Set<() => void>()
function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function key(project?: string, chat?: string, permission?: number) {
  return project && chat && permission !== undefined ? JSON.stringify([project, chat, permission]) : ''
}

export function useTeamSelection(project?: Project, chat?: string) {
  const scope = key(project?.id, chat, project?.permission)
  return useSyncExternalStore(
    subscribe,
    () => composers.get(scope),
    () => undefined,
  )
}

export function useComposerTeam(
  enabled: boolean,
  project: string | undefined,
  chat: string | undefined,
  permission: number | undefined,
  sending: boolean,
  reason: string,
) {
  const scope = enabled ? key(project, chat, permission) : ''
  const [selection, select] = useState<{ scope: string; overrides?: Options['workerModes'] }>()
  const active = !!scope && scope === selection?.scope
  const choice = useMemo(() => {
    const disabled = !scope || sending || (!active && !!reason)
    return {
      active,
      disabled,
      reason,
      toggle: () => {
        if (!disabled) select(active ? undefined : { scope })
      },
    }
  }, [scope, active, sending, reason])

  useLayoutEffect(() => {
    if (selection && selection.scope !== scope) select(undefined)
  }, [scope, selection])

  useLayoutEffect(() => {
    if (!scope) return
    composers.set(scope, choice)
    listeners.forEach((listener) => listener())
    return () => {
      if (composers.get(scope) === choice) {
        composers.delete(scope)
        listeners.forEach((listener) => listener())
      }
    }
  }, [scope, choice])

  return {
    ...choice,
    available: !!scope,
    clear: () => select((current) => (current === selection ? undefined : current)),
    overrides: active ? selection?.overrides : undefined,
    setOverrides: (overrides: Options['workerModes']) => {
      if (active) select({ scope, overrides })
    },
  }
}
