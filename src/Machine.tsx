import { useCallback, useEffect, useState, useRef } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { formatTime, errorText } from './model'
import type { Context } from './App'

type Status = {
  available: boolean
  package?: boolean
  reason?: string
  status?: string
  enabled?: boolean
  protocol: number
  version?: number
  runtime?: string
  runtimeAllowed?: boolean
  serviceAllowed?: boolean
  uac?: boolean
  expired?: boolean
}
const labels = {
  install: 'Install helper…',
  repair: 'Repair and enable…',
  disable: 'Disable…',
  uninstall: 'Uninstall…',
  runtime: 'Request runtime…',
  runtimeUac: 'Request with UAC…',
}
export default function Machine({ ctx }: { ctx: Context }) {
  return <MachineControls key={ctx.project.id + '-' + ctx.project.permission} ctx={ctx} />
}
function MachineControls({ ctx }: { ctx: Context }) {
  const request = useRef(0)
  const [info, status] = useState<Status>()
  const [result, show] = useState('')
  const [busy, wait] = useState(false)
  const project = ctx.project.id
  const pending = ctx.state.approvals.filter(
    (r) =>
      r.project === project &&
      r.operation === 'vc14' &&
      ['pending', 'inspect', 'running'].includes(String(r.status)),
  )
  const denied =
    ctx.state.settings[0]?.denied?.includes('installMachine') ||
    ctx.project.denied?.includes('installMachine')
  const probe = useCallback(() => {
    const token = ++request.current
    void invoke<Status>('helper_status', { project })
      .then((value) => {
        if (request.current === token) status(value)
      })
      .catch((e) => {
        if (request.current === token) {
          status(undefined)
          show(errorText(e))
        }
      })
  }, [project, ctx.project.permission])
  useEffect(() => {
    probe()
    return () => {
      request.current++
    }
  }, [probe])
  async function run(task: keyof typeof labels | 'setup') {
    wait(true)
    try {
      show(
        task === 'setup'
          ? await invoke<string>('setup_machine', { project })
          : await invoke<string>('helper_action', { task, project }),
      )
    } catch (e) {
      show(errorText(e))
    } finally {
      probe()
      wait(false)
    }
  }
  const stopped = info?.status === 'stopped'
  const choices = {
    install: !denied && info?.serviceAllowed && info.status === 'missing',
    repair: !denied && info?.serviceAllowed && stopped,
    disable: info?.status === 'running' || (stopped && info?.enabled),
    uninstall: info?.status === 'running' || stopped,
    runtime: !denied && info?.runtimeAllowed,
    runtimeUac: !denied && info?.uac,
  }
  return (
    <details className="machine" open={pending.length > 0 || undefined}>
      <summary>
        Restricted Windows helper{' '}
        <small>
          {info?.available ? info.status : info ? 'Unavailable' : result ? 'Check failed' : 'Checking…'}
        </small>
      </summary>
      <div className="stack">
        <p>
          Visual C++ x64 ·{' '}
          {info?.runtime ? 'Installed ' + info.runtime : info ? 'No version detected' : 'Checking…'}
        </p>
        {info?.reason && <p>{info.reason}</p>}
        {denied && <p>Machine installations are blocked by access restrictions.</p>}
        {info?.package && !denied && (
          <>
            <p>
              Set up protected files or renew a signed policy for this project. Windows approval and
              service activation are separate. Disable an active service first.
            </p>
            {ctx.project.folderId && (
              <details>
                <summary>Project details for the policy issuer</summary>
                <p>Verify the original folder on this computer before issuing a grant.</p>
                <dl>
                  <dt>Project root</dt>
                  <dd>{ctx.project.root}</dd>
                  <dt>Folder identity</dt>
                  <dd>{ctx.project.folderId}</dd>
                  <dt>Permission revision</dt>
                  <dd>{ctx.project.permission}</dd>
                </dl>
              </details>
            )}
            <button disabled={busy || info.status === 'running'} onClick={() => run('setup')}>
              Choose signed grant…
            </button>
          </>
        )}
        {pending.map((r) => (
          <div key={r.id} className="record">
            <p>{String(r.reason)}</p>
            {r.status === 'running' ? (
              <span role="status">Waiting for a protected receipt…</span>
            ) : (
              <>
                {r.status === 'inspect' && (
                  <p>Check Windows installed apps before deciding whether to retry.</p>
                )}
                <button
                  onClick={() =>
                    void invoke('decline_runtime', { project, approval: r.id })
                      .then(probe)
                      .catch((e) => show(errorText(e)))
                  }
                >
                  Decline request
                </button>
              </>
            )}
          </div>
        ))}
        {info?.available && (
          <>
            <p>
              Protocol {info.protocol} · Signed policy {info.version} ·{' '}
              {info.expired ? 'Expired' : info.enabled ? 'Enabled' : 'Disabled'}
            </p>
            <p>
              Installation registers a Windows service only for the signed package and approved project.
              Disable it to revoke service access. Windows approval is separate.
            </p>
            <p>
              Automatic Visual C++ setup ·{' '}
              {info.runtimeAllowed && !denied ? 'Approved for verified requirements' : 'Off'}
            </p>
            <div className="actions">
              {(Object.keys(choices) as (keyof typeof labels)[])
                .filter((k) => choices[k])
                .map((k) => (
                  <button disabled={busy} key={k} onClick={() => run(k)}>
                    {labels[k]}
                  </button>
                ))}
            </div>
          </>
        )}
        {result && <p role="status">{result}</p>}
        <button disabled={busy} onClick={probe}>
          Recheck
        </button>
        <details>
          <summary>Permission history</summary>
          {ctx.state.activity
            .filter(
              (a) =>
                a.project === project &&
                [
                  'Machine operation',
                  'Interactive approval',
                  'Permissions',
                  'Machine approval needed',
                ].includes(a.label),
            )
            .reverse()
            .map((a) => (
              <p key={a.id}>
                {formatTime(a.at)} · {a.label} · {a.text}
              </p>
            ))}
        </details>
      </div>
    </details>
  )
}
