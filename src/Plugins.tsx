import packages from './plugins.json'
import type { Project } from './model'
import type { Context } from './App'
import { useState } from 'react'
import { Addons } from './Addons'
import { LocalPackages } from './LocalPackages'
import { PluginInstallers } from './PluginInstallers'
import { ProjectAdapterInstaller } from './ProjectAdapterInstaller'

function extensionProject(p: Project) {
  return !!p.extensionMatch && !!p.provider?.digest
}

export function enabled(p: Project, id: string): boolean {
  if (!p) return id === 'files'
  if (id === 'extension') return !!(p.trusted && !p.personal && extensionProject(p) && p.plugins?.extension && p.provider?.digest===p.extensionDigest)
  if (id === 'godot' && p.kind !== 'Godot') return false
  if (id === 'connector') return !!(p.provider?.connector && enabled(p, 'extension') && p.plugins?.connector)
  return (
    p.plugins?.[id] ??
    ['files', 'blender', 'godot'].includes(id)
  )
}
export function available(p: Project, name: string) {
  if (['game', 'evidence'].includes(name)) return enabled(p, 'godot')
  if (name === 'connector') return !!p?.connector || enabled(p, 'connector')
  return true
}
export function Plugins({ ctx }: { ctx: Context }) {
  const { project: p } = ctx
  const [expanded, setExpanded] = useState(false)
  const provider=p.provider
  const catalog=[...packages]
  if(provider?.digest && extensionProject(p)) {
    const shared={api:provider.api!,version:provider.version!}
    catalog.push({...shared,id:'extension',name:provider.name!,access:'Project instructions and configured checks',description:'Apply this reviewed adapter to this project only.'})
    if(provider.connector)catalog.push({...shared,id:'connector',name:provider.connector.name,access:'Separate connection approval required',description:'Review linked content at '+provider.connector.origin})
  }
  const [busy, set] = useState(false)
  const [error, report] = useState('')
  async function change(plugins: Record<string, boolean>) {
    set(true)
    report('')
    if (!p.connector && (!extensionProject(p) || !p.trusted)) {
      delete plugins.extension
      delete plugins.connector
    }
    try {
      await ctx.act({
        kind: 'configure',
        target: 'project',
        key: 'plugins',
        value: plugins,
        version: p.preferencesRevision ?? 0,
      })
    } catch (e) {
      report(String(e))
    } finally {
      set(false)
    }
  }
  return (
    <details onToggle={(event) => {
      if (event.target === event.currentTarget) setExpanded(event.currentTarget.open)
    }}>
      <summary>Plugins · {p.name}</summary>
      {expanded && import.meta.env.VITE_OFFLINE_WORKSPACE === '1' &&
        import.meta.env.VITE_DESKTOP_TOOLS === '1' && <PluginInstallers key={'creative-' + p.id} />}
      {expanded && <ProjectAdapterInstaller key={'adapter-' + p.id} />}
      <LocalPackages key={'packages-' + p.id} ctx={ctx} />
      <Addons key={'mcp-' + p.id} project={p.id} permission={p.permission}
        globalSafe={!!(ctx.state.settings.find(v => v.id === 'global') as {pluginSafeMode?:boolean} | undefined)?.pluginSafeMode} />
      <h4>Project integrations</h4>
      {provider?.error && <p role="alert">{provider.error}</p>}
      {provider?.digest && <details><summary>Installed locally · {provider.name} {provider.version}</summary>
        <p>{provider.capabilities?.join(' · ')} · API {provider.api}</p>
        <code style={{overflowWrap:'anywhere'}}>{provider.digest}</code>
        <p>Refresh the project files to detect a match. Close the application before replacing or removing this adapter.</p>
      </details>}
      {p.connector && !enabled(p,'connector') && <button onClick={()=>ctx.panel('connector')}>Review paused connection</button>}
      <p>
        These switches apply only to {p.name}. Enable when idle. Disabling a plugin can block active
        work at the next checkpoint.
      </p>
      {p.kind === 'Godot' && !enabled(p, 'godot') && (
        <p>Godot project detected. Enable Godot to see scene and capture tools.</p>
      )}
      {extensionProject(p) && !enabled(p, 'extension') && (
        <p>
          {provider?.name} files detected.{' '}
          {p.trusted
            ? 'Enable the matching adapter to use its project tools.'
            : 'Review project trust before enabling the adapter.'}{' '}
          Connector and publishing each require separate approval.
        </p>
      )}
      {catalog.map((m) => {
        const privateAdapter = ['extension', 'connector'].includes(m.id)
        if (privateAdapter && (!extensionProject(p) || p.personal)) return null
        const active = enabled(p, m.id)
        const reason =
          privateAdapter && !p.trusted
            ? 'Requires a trusted project'
            : m.id === 'godot' && p.kind !== 'Godot'
              ? 'Requires a Godot project'
              : m.id === 'connector' && !enabled(p, 'extension')
                ? 'Requires Extension'
                : p.connector && ['extension', 'connector'].includes(m.id)
                  ? 'Disconnect Connector first'
                  : ''
        return (
          <section className="plugin" key={m.id}>
            <div className="row">
              <strong>{m.name}</strong>
              <small>{active ? 'Enabled' : 'Available locally'}</small>
              <button
                disabled={busy || !!reason}
                onClick={() =>
                  void change({
                    ...p.plugins,
                    [m.id]: !active,
                    ...(m.id === 'extension' && (active || p.plugins?.connector) ? { connector: false } : {}),
                  })
                }
              >
                {active ? 'Disable' : 'Enable'}
              </button>
            </div>
            <p>{m.description}</p>
            <small>
              {reason || m.access} · v{m.version} · API {m.api}
            </small>
          </section>
        )
      })}
      <button disabled={busy} onClick={() => void change({})}>
        Reset plugin settings
      </button>
      {error && <p role="alert">{error}</p>}
    </details>
  )
}
