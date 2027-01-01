import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Box, Boxes, Gamepad2, Library, Clapperboard, AudioLines } from 'lucide-react'
import type { CompanionStatus } from './CompanionRecovery'
import { CreativeAccounts } from './CreativeAccounts'
import './plugin-installers.css'

const icons = { blender: Box, godot: Gamepad2, studio: Clapperboard, wiki: Library, voice: AudioLines, mesh: Boxes }
const tools = [
  ['desktop_tools', 'blender', 'Set up Blender', 'Inspect, install or remove the editor add-on. Enable it in Blender.'],
  ['desktop_tools', 'godot', 'Set up Godot', 'Review a project and install the editor add-on. Enable it in Godot.'],
  ['open_workspace', 'studio', 'Open Studio', 'Review models, timelines, images, video and sound.'],
  ['open_workspace', 'wiki', 'Open Game Wiki', 'Compare sources, versions and drafts locally.'],
  ['desktop_tools', 'voice', 'Open ElevenLabs', 'Voice and sound effects. Review the estimate before any paid request.'],
  ['desktop_tools', 'mesh', 'Open Meshy', 'Review a 3D prototype or configure a separate generation budget.'],
] as const

export function PluginInstallers({ portable = false, active = true }: { portable?: boolean; active?: boolean }) {
  const [kits, setKits] = useState<CompanionStatus & { disabledRoutes?: string[] }>()
  const [busy, setBusy] = useState(false)
  const [badKit, kitError] = useState('')
  const [problem, report] = useState('')
  const locked = useRef(false)
  const revision = useRef(0)
  async function refresh() {
    const ticket = ++revision.current
    try {
      const status = await invoke<CompanionStatus>('manage_companions', { action: 'inspect' })
      if (ticket !== revision.current) return
      setKits(status)
      kitError('')
    } catch (error) {
      if (ticket !== revision.current) return
      setKits(undefined)
      kitError(String(error))
    }
  }
  useEffect(() => {
    void refresh()
    function focus() { if (!locked.current) void refresh() }
    window.addEventListener('focus', focus)
    return () => { revision.current++; window.removeEventListener('focus', focus) }
  }, [])
  async function run(command?: string, args?: Record<string, unknown>) {
    if (locked.current) return
    locked.current = true
    revision.current++
    setBusy(true)
    report('')
    try {
      if (command) await invoke(command, args)
    } catch (error) {
      report(command === 'desktop_tools' && (args?.target === 'voice' || args?.target === 'mesh')
        ? 'The account helper did not confirm it opened. Check the installed tools before trying again.'
        : String(error))
    } finally {
      await refresh()
      locked.current = false
      setBusy(false)
    }
  }
  const ready = kits?.workspace === 'ready' && kits.tools === 'ready'
  const removed = kits?.workspace === 'removed' || kits?.tools === 'removed'
  const damaged = [kits?.workspace, kits?.tools].some((value) => value === 'changed' || value === 'conflict')
  const heldCount = portable ? kits?.disabledRoutes?.length ?? 0 : 0
  const status = !kits ? 'Checking packages…' : damaged ? 'Review the existing folders' :
    removed ? 'Removed from use' : !ready ? 'Files missing' : kits.disabled ? 'Creative tools disabled' :
      heldCount ? (tools.length - heldCount) + ' of ' + tools.length + ' tools enabled' :
        kits.runtime ? 'Creative tools ready' : 'Browser tools ready'
  const action = (label: string, task: string) =>
    <button type="button" disabled={busy} onClick={() => void run('manage_companions', { action: task })}>{label}</button>
  return (
    <div className="plugin-installers" aria-busy={busy}>
      <section className="plugin" aria-label="Creative tools">
        <div className="row"><strong>Creative tools</strong><small role="status">{badKit ? 'Check failed' : status}</small></div>
        {active && <CreativeAccounts
          enabled={!!kits && !kits.disabled && !removed && !badKit}
          held={portable ? kits?.disabledRoutes : undefined}
          helpersReady={!!(ready && kits.runtime) && !busy}
          openHelper={(target) => void run('desktop_tools', { inspect: false, target })}
        />}
        {badKit && <p role="alert">{badKit}</p>}
        {kits && <>
          <p>All six tools come with the app. Editor setup, account access and paid requests each need separate approval.</p>
          {damaged && <p role="alert">Keep a backup and move changed or duplicate tool folders aside before trying again.</p>}
          {!ready && !damaged && !removed && (
            <button type="button" disabled={busy} onClick={() => void run('restore_companions', { inspect: false })}>
              Repair creative tools
            </button>
          )}
          {removed && !damaged && action('Reinstate tools', 'reinstate')}
          {kits.disabled && <p>Launches are disabled. Reinstating or repairing files preserves this setting.</p>}
          {ready && !kits.runtime && !kits.disabled && <p role="alert">{portable ? 'Check the system Python and Tk packages on Linux or reinstall the tools on macOS.' : 'Check the bundled helper or repair the installation.'} Studio and Game Wiki can still open in the browser.</p>}
          <ul>{tools.map(([command, target, label, detail]) => {
            const Icon = icons[target]
            const held = portable && kits.disabledRoutes?.includes(target)
            return (
            <li key={label}>
              <button type="button"
                disabled={!ready || busy || kits.disabled || held || (command === 'desktop_tools' && !kits.runtime)}
                onClick={() => void run(command, { inspect: false, target })}>
                <Icon aria-hidden="true"/>{label}
              </button>
              <small>{held ? 'Disabled on this device. Ask to enable ' + label.replace(/^(Set up|Open) /, '') + ' in chat.' : detail}</small>
            </li>
          )})}</ul>
          {ready && <div className="package-actions">
            {kits.disabled ? action('Enable creative tools', 'enable') : action('Disable creative tools', 'disable')}
            {action('Remove creative tools…', 'remove')}
          </div>}
          {ready && <small>Removal sets the verified folders aside. Editor installations and open tools are separate.</small>}
        </>}
      </section>
      <button type="button" disabled={busy} onClick={() => void run()}>Check installed tools</button>
    </div>
  )
}
