import { invoke } from '@tauri-apps/api/core'

export type RobloxCall = <T = unknown>(op: string, input?: Record<string, unknown>) => Promise<T>

// Scope each call to the folder and permission generation in which the view opened.
export function projectBridge(project: string, permission: number): RobloxCall {
  return (op, input = {}) => invoke('roblox', { project, permission, op, input })
}
