import { useEffect, useRef, useState } from 'react'
import type { Project } from '../model'
import type { RobloxCall } from './api'
import { CloudDevelopment, CloudReceipt, CloudSetup, PlaceActions } from './CloudActions'
import type { Environment, Fixture, Metadata, Operation, State } from './cloud'
import './cloud.css'

type Props = { call: RobloxCall; project: Project }
export function CloudPanel({ call, project }: Props) {
  if (
    !project.trusted ||
    project.personal ||
    project.plugins?.roblox === false ||
    project.denied?.includes('read')
  )
    return <p className="rb-note">Open Cloud requires a trusted Roblox project with read access.</p>
  // Unmount all transient drafts, confirmations and previews when scope changes.
  return (
    <Session
      key={JSON.stringify([
        project.id,
        project.folderId,
        project.permission,
        project.preferencesRevision,
      ])}
      call={call}
    />
  )
}

function Session({ call }: { call: RobloxCall }) {
  const [environment, setEnvironment] = useState<Environment>('development')
  const [busy, setBusy] = useState(false)
  const release = environment === 'release'
  return (
    <section aria-label="Roblox Open Cloud" className="rb-section rb-cloud">
      <div className="rb-actions">
        <h3>Open Cloud</h3>
        <select
          aria-label="Cloud destination"
          disabled={busy}
          value={environment}
          onChange={(e) => setEnvironment(e.target.value as Environment)}
        >
          <option value="development">Private development</option>
          <option value="release">Public release</option>
        </select>
      </div>
      {release ? (
        <p className="cloud-warning">
          Public release affects real players. Use a separate key and review the destination before
          every upload. Development saves stay separate.
        </p>
      ) : (
        <p className="rb-note">
          Optional · Windows only. Use a private test experience. Each request needs your approval.
        </p>
      )}
      <DestinationPanel
        key={environment}
        environment={environment}
        call={call}
        busy={busy}
        setBusy={setBusy}
      />
    </section>
  )
}

function DestinationPanel({
  environment,
  call,
  busy,
  setBusy,
}: {
  environment: Environment
  call: RobloxCall
  busy: boolean
  setBusy: (busy: boolean) => void
}) {
  const [state, setState] = useState<State>()
  const [metadata, setMetadata] = useState<Metadata>()
  const [fixture, setFixture] = useState<Fixture>()
  const [error, setError] = useState('')
  const [activity, setActivity] = useState('')
  const mounted = useRef(true)
  const lock = useRef(false)
  const release = environment === 'release'
  const target = state?.target
  const blocked = ['pending', 'unknown'].includes(state?.last?.receipt.status ?? '')
  const verified =
    metadata?.matches === true && metadata.visibility === (release ? 'PUBLIC' : 'PRIVATE')

  async function run(action: Operation, input: Record<string, unknown> = {}) {
    if (lock.current) return
    lock.current = true
    setBusy(true)
    setActivity(action === 'status' ? 'Reading local setup…' : 'Waiting for approval or a result…')
    setError('')
    if (action !== 'inspect') setFixture(undefined)
    if (['configure', 'forget', 'status', 'metadata'].includes(action)) setMetadata(undefined)
    try {
      const route =
        state?.binding && action !== 'status'
          ? { environment, binding: state.binding }
          : { environment }
      const response = await call('cloud.' + action, { ...route, ...input })
      if (!mounted.current) return
      if (action === 'metadata') setMetadata(response as Metadata)
      else if (action === 'inspect') setFixture(response as Fixture)
      else setState(response as State)
    } catch (reason) {
      if (!mounted.current) return
      setMetadata(undefined)
      setFixture(undefined)
      setError(reason instanceof Error ? reason.message : String(reason))
      // A lost response may follow a successful write. Read only the local
      // receipt. Never repeat a remote operation to infer the result.
      if (action !== 'status') {
        try {
          const local = await call<State>('cloud.status', { environment })
          if (mounted.current) setState(local)
        } catch {
          if (mounted.current) setState(undefined)
        }
      } else setState(undefined)
    } finally {
      lock.current = false
      if (mounted.current) {
        setActivity('')
        setBusy(false)
      }
    }
  }
  useEffect(() => {
    mounted.current = true
    void run('status')
    return () => {
      mounted.current = false
    }
  }, [])

  return (
    <>
      {activity && (
        <p role="status" className="rb-note">
          {activity}
        </p>
      )}
      {error && (
        <p role="alert" className="rb-error">
          {error}
        </p>
      )}
      <fieldset disabled={busy} className="cloud-form">
        {!state && !busy && (
          <div className="rb-actions">
            <button type="button" onClick={() => void run('status')}>
              Reload local setup
            </button>
          </div>
        )}
        {state && !state.configured && <CloudSetup release={release} run={run} />}
        {state?.configured && (
          <>
            {target && (
              <dl className="cloud-bound">
                <div>
                  <dt>Universe</dt>
                  <dd>{target.universeId}</dd>
                </div>
                <div>
                  <dt>Place</dt>
                  <dd>{target.placeId}</dd>
                </div>
                <div>
                  <dt>{target.group ? 'Group' : 'User'} owner</dt>
                  <dd>{target.ownerId}</dd>
                </div>
              </dl>
            )}
            {state.stale || !target || !state.binding ? (
              <p role="alert" className="rb-error">
                This setup is incomplete or no longer matches your permissions. Check pending
                uploads in Creator Dashboard, then forget it and set up again.
              </p>
            ) : (
              <>
                <div className="rb-actions">
                  <button
                    className={verified ? '' : 'primary'}
                    type="button"
                    onClick={() => void run('metadata')}
                  >
                    {metadata ? 'Recheck destination…' : 'Check destination…'}
                  </button>
                  {!metadata && (
                    <span className="rb-note">Saved locally · connection unverified</span>
                  )}
                </div>
                {metadata && (
                  <div className="cloud-check">
                    <strong>
                      {metadata.experience} · {metadata.place}
                    </strong>
                    <span>
                      {metadata.visibility}
                      {metadata.root ? ' · Start place' : ''}
                      {metadata.serverSize ? ` · ${metadata.serverSize} players per server` : ''}
                    </span>
                    {verified ? (
                      <p className="rb-note">Destination verified. Each change checks it again.</p>
                    ) : (
                      <p className="rb-error" role="alert">
                        Visibility does not match this destination. Changes are blocked.
                      </p>
                    )}
                  </div>
                )}
                {state.last && <CloudReceipt job={state.last} run={run} />}
                {verified && !blocked && (
                  <>
                    <PlaceActions
                      key={state.saved?.digest ?? 'empty'}
                      target={target}
                      release={release}
                      saved={state.saved}
                      run={run}
                    />
                    {!release && <CloudDevelopment run={run} fixture={fixture} />}
                  </>
                )}
              </>
            )}
            <details className="cloud-forget">
              <summary>Manage local key</summary>
              <p className="rb-note">
                To change the key or destination, forget this setup and add it again. Revoke access
                separately in Creator Dashboard.
              </p>
              <button type="button" onClick={() => void run('forget')}>
                Forget local setup…
              </button>
            </details>
          </>
        )}
      </fieldset>
    </>
  )
}
