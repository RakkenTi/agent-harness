import { useEffect, useRef, useState } from 'react'
import type { RobloxCall } from './api'
import type { Project } from '../model'
import type { RojoBuild, RojoReport, RojoSession } from './rojoModel'
import { RojoEditor } from './RojoEditor'
import './rojo.css'

type Props = { call: RobloxCall; project: Project; onDirty?: (dirty: boolean) => void }

export function RojoPanel(props: Props) {
  const p = props.project
  // Keep drafts in this permission generation's React tree only.
  if (!p.trusted) return <p className="rb-note">Trust this folder before inspecting its Rojo mappings.</p>
  return <Workspace key={JSON.stringify([p.id, p.folderId, p.permission])} {...props} />
}

function Workspace({ call, project, onDirty }: Props) {
  const [data, setData] = useState<RojoReport>()
  const [busy, setBusy] = useState('')
  const [error, setError] = useState('')
  const [build, setBuild] = useState<RojoBuild>()
  const running = useRef(false)
  const epoch = useRef(0)
  const bridge = useRef(call)
  bridge.current = call

  const session = data?.session
  const server = session?.server
  const plan = data?.plan
  const selected = data?.selected ?? ''
  const sameManifest = !!server && server.manifest === selected
  const stale = !!server && sameManifest && server.revision !== plan?.revision
  const ready = !busy && !!plan && !!session?.tool

  async function refresh(manifest = selected) {
    const version = epoch.current
    const report = await bridge.current<RojoReport>('rojo.inspect', { manifest })
    if (version === epoch.current) setData(report)
  }

  async function act(label: string, task: () => Promise<void>) {
    if (running.current) return
    const version = ++epoch.current
    running.current = true
    setBusy(label)
    setError('')
    try {
      await task()
    } catch (reason) {
      if (version === epoch.current) setError(String(reason))
    } finally {
      if (version === epoch.current) {
        running.current = false
        setBusy('')
      }
    }
  }

  useEffect(() => {
    void act('Inspecting project', () => refresh(''))
    return () => {
      epoch.current++
      running.current = false
    }
  }, [])

  useEffect(() => {
    if (!server) return
    let pending = false
    const timer = setInterval(async () => {
      if (pending || running.current) return
      const version = epoch.current
      pending = true
      try {
        const status = await bridge.current<RojoSession>('rojo.status')
        if (version === epoch.current && !running.current)
          setData((old) => old && { ...old, session: status })
      } catch (reason) {
        if (version === epoch.current) setError(String(reason))
      } finally {
        pending = false
      }
    }, 5000)
    return () => clearInterval(timer)
  }, [server?.manifest, server?.port])

  function sessionAction(action: 'choose' | 'serve' | 'stop' | 'sync') {
    const label = {
      choose: 'Selecting Rojo',
      serve: 'Starting server',
      stop: 'Stopping server',
      sync: 'Reviewing script sync',
    }[action]
    void act(label, async () => {
      const input =
        action === 'serve' || action === 'sync' ? { manifest: selected, revision: plan?.revision } : {}
      const result = await call<RojoSession>('rojo.' + action, input)
      setData((old) => old && { ...old, session: result })
    })
  }

  return (
    <div className="rojo-workspace">
      <section className="rb-section">
        <div className="rojo-heading">
          <h4>Rojo project</h4>
          <button
            type="button"
            disabled={!!busy}
            onClick={() => void act('Refreshing files', () => refresh())}
          >
            Refresh files
          </button>
        </div>
        {busy && (
          <p className="rb-note" role="status">
            {busy}…
          </p>
        )}
        {error && (
          <div role="alert" className="rb-error">
            {error}
          </div>
        )}
        {data && (
          <>
            {data.partial && (
              <div className="rb-error">Partial scan. Choose a smaller folder to build or serve.</div>
            )}
            {data.manifests.length ? (
              <label className="rojo-field">
                Manifest
                <select
                  disabled={!!busy}
                  value={selected}
                  onChange={(e) => {
                    const path = e.currentTarget.value
                    void act('Reading manifest', () => refresh(path))
                  }}
                >
                  {data.manifests.map((path) => (
                    <option key={path}>{path}</option>
                  ))}
                </select>
              </label>
            ) : (
              <p className="rb-note">
                No Rojo manifest found in {project.name}. Open a folder with a .project.json file to build or
                serve.
              </p>
            )}
            {data.error && (
              <div className="rb-error" role="alert">
                {data.error}
              </div>
            )}
            {plan && (
              <>
                <div className="rojo-heading">
                  <strong>{plan.name}</strong>
                  <span>
                    {plan.place ? 'Place' : 'Model'} · {plan.files} files
                  </span>
                </div>
                <details>
                  <summary>Studio hierarchy</summary>
                  <ul>
                    {plan.nodes.map((node, index) => (
                      <li key={index}>
                        {node.instance} {node.className && <small>{node.className}</small>}
                        {node.source && <small>Source · {node.source}</small>}
                      </li>
                    ))}
                  </ul>
                </details>
                <details>
                  <summary>Review mapped inputs · {Math.ceil(plan.bytes / 1024)} KiB</summary>
                  <small>Snapshot SHA-256 · {plan.revision}</small>
                  <ul>
                    {plan.inputs.map((path) => (
                      <li key={path}>{path}</li>
                    ))}
                  </ul>
                </details>
                {plan.warnings.map((warning) => (
                  <p className="rb-note" key={warning}>
                    {warning}
                  </p>
                ))}
              </>
            )}
            {(data.places.length > 0 || data.models.length > 0) && (
              <details>
                <summary>
                  Places ({data.places.length}) and models ({data.models.length})
                </summary>
                <ul>
                  {[...data.places, ...data.models].map((path) => (
                    <li key={path}>{path}</li>
                  ))}
                </ul>
              </details>
            )}
          </>
        )}
      </section>

      {data && (plan || server) && (
        <section className="rb-section">
          <div className="rojo-heading">
            <h4>Build and sync</h4>
            <span className={'rojo-status ' + (server ? 'is-live' : '')}>
              {server ? 'Serving locally' : 'Server stopped'}
            </span>
          </div>
          {session?.tool && (
            <details>
              <summary>Trusted CLI for this session</summary>
              <p>{session.tool.path}</p>
              <small>SHA-256 · {session.tool.digest}</small>
            </details>
          )}
          <div className="rb-actions">
            <button type="button" disabled={!!busy || !!server} onClick={() => sessionAction('choose')}>
              {session?.tool ? 'Change Rojo' : 'Choose rojo.exe'}
            </button>
            <button
              type="button"
              disabled={!ready}
              onClick={() =>
                void act('Building a private copy', async () => {
                  const result = await call<RojoBuild>('rojo.build', {
                    manifest: selected,
                    revision: plan?.revision,
                  })
                  setBuild(result)
                })
              }
            >
              Build {plan?.place ? 'place' : 'model'}
            </button>
            {!server && (
              <button
                type="button"
                className="primary"
                disabled={!ready}
                onClick={() => sessionAction('serve')}
              >
                Serve on localhost
              </button>
            )}
            {server && (
              <>
                <button
                  type="button"
                  disabled={!ready || !stale}
                  className="primary"
                  onClick={() => sessionAction('sync')}
                >
                  Sync changed scripts
                </button>
                <button type="button" disabled={!!busy} onClick={() => sessionAction('stop')}>
                  Stop server
                </button>
              </>
            )}
          </div>
          {server ? (
            <>
              <strong>
                127.0.0.1:{server.port} · {server.manifest}
              </strong>
              <p className="rb-note">
                {!sameManifest
                  ? 'Select the served manifest to compare files.'
                  : !plan
                    ? 'Mapping unavailable.'
                    : stale
                      ? 'The project differs from the served copy. Review the changed scripts or restart for a new layout.'
                      : 'The last scan matches the served snapshot. Refresh files to check for external saves.'}
              </p>
              <p className="rb-note">
                Connect in the Rojo Studio plugin and verify the target place. This panel cannot confirm a
                Studio connection. Local clients can access the served copy.
              </p>
            </>
          ) : (
            <p className="rb-note">
              Builds save a new file in your app profile. Serving shares a private snapshot on 127.0.0.1:
              {plan?.port}. Only an approved sync sends later script changes.
            </p>
          )}
          {plan && (
            <p className="rb-note">
              {plan.allowedPlaces.length
                ? 'Configured Studio place IDs · ' + plan.allowedPlaces.join(', ')
                : 'Verify the target place in Studio before connecting.'}
            </p>
          )}
          {build && (
            <label className="rojo-field">
              Last build · {Math.ceil(build.bytes / 1024)} KiB
              <input readOnly value={build.file} onFocus={(e) => e.currentTarget.select()} />
              <small>SHA-256 · {build.digest}</small>
            </label>
          )}
        </section>
      )}
      {data && (
        <RojoEditor call={call} report={data} busy={!!busy} act={act} refresh={refresh} onDirty={onDirty} />
      )}
    </div>
  )
}
