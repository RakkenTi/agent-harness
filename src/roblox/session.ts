import type { RobloxCall } from './api'

export type Studio = {
  id: string
  name: string
  placeId: string
  mode: string
  cloud: boolean
  selectable: boolean
}
export type Undo = { ticket: string; label: string }
export type Session = {
  installed: boolean
  running: boolean
  connected: boolean
  studios: Studio[]
  tools: string[]
  selected?: Studio
  history: Undo[]
  token?: string
}
export type Model = 'Edit' | 'Client' | 'Server'
export type LiveProps = {
  session: Session
  call: RobloxCall
  refresh: () => Promise<void>
}
export const displayPath = (parts: string[]) => parts.join(' / ') || 'Game'
export const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e))
export const selected = (s?: Session) =>
  s?.connected && s.selected?.selectable ? s.selected : undefined
export const registered = (s: Session, name: string) => s.tools.includes(name)
export function forSelection(invoke: RobloxCall, token?: string): RobloxCall {
  return (op, fields = {}) => {
    if (op === 'playtest.export' || op === 'playtest.install' || op === 'playtest.installed')
      return invoke(op, fields)
    if (!(op.startsWith('studio.') || op.startsWith('playtest.')) || !token)
      return Promise.reject(Error('Select a Studio window first.'))
    return invoke(op, { ...fields, token })
  }
}
