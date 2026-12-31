import { useRef, useState } from 'react'
import { HubBatch } from './HubBatch'
import { invoke } from '@tauri-apps/api/core'

export type Transfer = {
  id: string
  source: string
  target: string
  work: string
  project: string
  status: string
  fence: number
  expires: number
  files: { path: string; baseSha256: string; sha256: string; bytes?: number }[]
}
type Job = {
  id: string
  owner: string
  title: string
  status: string
  fence: number
  access?: string
  project?: string
  resources?: string[]
  transferOpen?: number
  needsRecovery?: number
}
type Device = {
  id: string
  name: string
  capabilities: string[]
  writeProtocol?: number
}
type Props = {
  batches?: boolean
  project: string
  device: string
  jobs: Job[]
  devices: Device[]
  transfers: Transfer[]
  refresh: () => Promise<unknown>
}
type Action = { kind: string; [key: string]: unknown }
type Preview = {
  proof?: string
  before?: string
  after: string
  current?: string
  digest?: string
  base?: string
  project?: string
  source?: string
  conflict?: boolean
  already?: boolean
}
type Review = { action: Action; preview: Preview; label: string }
const call = <T,>(action: Action) => invoke<T>('hub', { request: { op: 'transfer', action } })
function Text({ label, text }: { label: string; text: string }) {
  const endings = new Set(text.match(/\r\n|\r|\n/g) ?? [])
  const lineBreak =
    endings.size > 1
      ? 'mixed line endings'
      : endings.has('\r\n')
        ? 'CRLF'
        : endings.has('\r')
          ? 'CR'
          : endings.has('\n')
            ? 'LF'
            : 'single line'
  return (
    <>
      <label>
        {label}
        <textarea readOnly spellCheck={false} rows={8} value={text} />
      </label>
      <small>
        {text
          ? new TextEncoder().encode(text).length + ' bytes · ' + lineBreak
          : 'Current contents unavailable for safe display'}
      </small>
    </>
  )
}

export function HubTransfer({ project, device, jobs, devices, transfers, refresh, batches }: Props) {
  const [path, setPath] = useState('')
  const [base, setBase] = useState('')
  const [work, setWork] = useState('')
  const [target, setTarget] = useState('')
  const [receipt, setReceipt] = useState('')
  const [message, setMessage] = useState('')
  const [review, setReview] = useState<Review>()
  const [busy, setBusy] = useState(false)
  const lock = useRef(false)
  const edits = jobs.filter(
    (j) =>
      j.owner === device &&
      j.access === 'write' &&
      j.project &&
      !j.resources?.length &&
      j.transferOpen === 1 &&
      !j.needsRecovery &&
      ['review', 'complete'].includes(j.status),
  )
  const peers = devices.filter(
    (d) => d.id !== device && d.writeProtocol === 1 && d.capabilities.includes('edit'),
  )
  const name = (id: string) => devices.find((d) => d.id === id)?.name ?? id
  const job = edits.find((j) => j.id === work)
  const selected = { project, path }
  const preview = review?.preview
  const valid = !!project && !!path && path === path.trim()
  async function run(task: () => Promise<void>) {
    if (lock.current) return
    lock.current = true
    setBusy(true)
    setMessage('')
    setReview(undefined)
    try {
      await task()
    } catch (e) {
      setMessage(e instanceof Error ? e.message : String(e))
    } finally {
      lock.current = false
      setBusy(false)
    }
  }
  function previewFile(action: Action, label: string) {
    return run(async () => {
      const result = await call<Preview>(action)
      setReview({ action, label, preview: result })
    })
  }
  function decide(action: Action) {
    return run(async () => {
      const result = await call<{ status: string; id?: string }>(action)
      setMessage('Transfer ' + result.status + (result.id ? ' · ' + result.id : ''))
      try {
        await refresh()
      } catch {
        setMessage('Transfer ' + result.status + '. Sync again to refresh the receipt.')
      }
    })
  }
  if (!project) return null
  return (
    <details className="hub-card">
      <summary data-hub-attention="files">
        Review file transfers ·{' '}
        {
          transfers.filter((t) => t.target === device && ['offered', 'reserved'].includes(t.status))
            .length
        }{' '}
        pending
      </summary>
      {batches && <HubBatch {...{ project, device, edits, peers, refresh }}
        transfers={transfers.filter((t) => t.files[0]?.bytes != null)} />}
      <p>
        For individual text transfers, use a trusted local project and one existing UTF-8 text or source file up to 16 KiB. The Hub
        alias does not choose a local folder. Check the active project before continuing.
      </p>
      <fieldset className="hub-card" disabled={busy}>
        <label>
          Relative file in this project
          <input
            value={path}
            spellCheck={false}
            placeholder="docs/readme.md"
            onChange={(e) => {
              setPath(e.target.value)
              setBase('')
              setReview(undefined)
              setMessage('')
            }}
          />
        </label>
        <details>
          <summary>Send one reviewed file</summary>
          <p>
            Capture the shared original before editing or enter its SHA-256 from the other device.
            Keep the digest until transfer. A different original blocks replacement.
          </p>
          <button
            type="button"
            disabled={!valid}
            onClick={() =>
              run(async () => {
                setBase(
                  (
                    await call<{ sha256: string }>({
                      kind: 'base',
                      file: selected,
                    })
                  ).sha256,
                )
                setMessage('Original digest captured locally. Nothing was sent.')
              })
            }
          >
            Capture original digest
          </button>
          <label>
            Shared original SHA-256
            <input
              value={base}
              spellCheck={false}
              onChange={(e) => {
                setBase(e.target.value)
                setReview(undefined)
              }}
            />
          </label>
          <label>
            Finished editing assignment
            <select
              value={work}
              onChange={(e) => {
                setWork(e.target.value)
                setReview(undefined)
              }}
            >
              <option value="">Select exclusive work in review or complete</option>
              {edits.map((j) => (
                <option key={j.id} value={j.id}>
                  {j.title} · {j.project} · {j.fence}
                </option>
              ))}
            </select>
          </label>
          <label>
            Receiving device
            <select
              value={target}
              onChange={(e) => {
                setTarget(e.target.value)
                setReview(undefined)
              }}
            >
              <option value="">Choose another editing device</option>
              {peers.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name} · {d.id.slice(-8)}
                </option>
              ))}
            </select>
          </label>
          <button
            type="button"
            disabled={
              !job || !valid || !peers.some((d) => d.id === target) || !/^[a-f0-9]{64}$/.test(base)
            }
            onClick={() =>
              previewFile(
                {
                  kind: 'share',
                  file: selected,
                  work,
                  fence: job?.fence,
                  target,
                  base,
                },
                'Send to ' + name(target) + ' · ' + target.slice(-8),
              )
            }
          >
            Review outgoing text
          </button>
        </details>
        {transfers.filter((t) => t.files[0]?.bytes == null).map((t) => {
          const inbox = t.target === device
          const offered = inbox && ['offered', 'reserved'].includes(t.status)
          const file = t.files[0]
          if (!file) return null
          return (
            <div className="hub-event" key={t.id}>
              <strong>
                {inbox ? 'From ' + name(t.source) : 'To ' + name(t.target)} · {t.project} ·{' '}
                {t.status}
              </strong>
              <p>{file.path}</p>
              <small>Receipt {t.id}</small>
              {offered && (
                <>
                  {path !== file.path && (
                    <small>Enter the matching relative path above to compare the local file.</small>
                  )}
                  <div className="hub-line">
                    <button
                      type="button"
                      disabled={!valid || path !== file.path}
                      onClick={() =>
                        previewFile(
                          { kind: 'receive', file: selected, id: t.id },
                          'Compare with ' + name(t.source),
                        )
                      }
                    >
                      Compare versions
                    </button>
                    {t.status === 'offered' && (
                      <button
                        type="button"
                        onClick={() =>
                          decide({
                            kind: 'resolve',
                            id: t.id,
                            status: 'declined',
                          })
                        }
                      >
                        Decline transfer
                      </button>
                    )}
                  </div>
                </>
              )}
              {inbox && t.status === 'recovery' && (
                <p className="warning">
                  The reservation ended. Check local edits and the protected copy before releasing
                  this assignment from the Hub.
                </p>
              )}
              {inbox && ['reserved', 'recovery', 'applied', 'expired'].includes(t.status) && (
                <button
                  type="button"
                  disabled={!valid || path !== file.path}
                  onClick={() =>
                    previewFile(
                      { kind: 'backup', file: selected, id: t.id },
                      'Protected original and current file',
                    )
                  }
                >
                  Inspect protected copy
                </button>
              )}
            </div>
          )
        })}
        <details>
          <summary>Recover a protected original by receipt ID</summary>
          <label>
            Transfer receipt
            <input
              value={receipt}
              onChange={(e) => {
                setReceipt(e.target.value)
                setReview(undefined)
              }}
            />
          </label>
          <button
            type="button"
            disabled={!valid || !/^[a-f0-9]{32}$/.test(receipt)}
            onClick={() =>
              previewFile(
                { kind: 'backup', file: selected, id: receipt },
                'Protected original and current file',
              )
            }
          >
            Read original locally
          </button>
        </details>
        {review && preview && (
          <div className="hub-card">
            <h3>{review.label}</h3>
            <p>
              {path} {preview.project && '· ' + preview.project}
            </p>
            {preview.source && <small>Source {preview.source}</small>}
            {preview.before !== undefined && (
              <Text
                label={review.action.kind === 'backup' ? 'Protected original' : 'Local file'}
                text={preview.before}
              />
            )}
            <Text
              label={review.action.kind === 'backup' ? 'Current local file' : 'Proposed file'}
              text={preview.after}
            />
            {preview.base && (
              <small style={{ overflowWrap: 'anywhere' }}>Expected original {preview.base}</small>
            )}
            {preview.current && (
              <small style={{ overflowWrap: 'anywhere' }}>Local {preview.current}</small>
            )}
            {preview.digest && (
              <small style={{ overflowWrap: 'anywhere' }}>Proposed {preview.digest}</small>
            )}
            {preview.conflict ? (
              <>
                <p className="warning">
                  The originals differ. Local changes are safe. Resolve differences separately and
                  request a fresh offer.
                </p>
                <button
                  type="button"
                  onClick={() =>
                    decide({
                      kind: 'resolve',
                      id: review.action.id,
                      status: 'conflict',
                    })
                  }
                >
                  Keep local and report conflict
                </button>
              </>
            ) : (
              preview.proof && (
                <>
                  <p>
                    {review.action.kind === 'share'
                      ? 'This sends the relative path, digests and complete text above to the private Hub and selected device. Remove sensitive content before sharing.'
                      : preview.already
                        ? 'The local bytes match. Only a matching prior backup can confirm this receipt.'
                        : 'This replaces the selected file after a fresh reservation and saves a protected original. A transfer does not run or test code.'}
                  </p>
                  <button
                    type="button"
                    className="primary"
                    onClick={() => decide({ ...review.action, proof: preview.proof })}
                  >
                    {review.action.kind === 'share'
                      ? 'Send reviewed text'
                      : preview.already
                        ? 'Retry receipt'
                        : 'Apply reviewed file'}
                  </button>
                </>
              )
            )}
            <button type="button" onClick={() => setReview(undefined)}>
              Close review
            </button>
          </div>
        )}
      </fieldset>
      <p role="status">{busy ? 'Checking transfer…' : message}</p>
    </details>
  )
}
