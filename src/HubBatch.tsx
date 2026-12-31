import { useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { Transfer } from './HubTransfer'

type Entry = Transfer['files'][number] & {
  current?: string
  conflict?: boolean
  before?: string
  after?: string
}
type Request = {
  mode: 'offer' | 'capture' | 'inspect' | 'receive' | 'restore'
  paths: string[]
  id?: string
  [key: string]: unknown
}
type Result = {
  proof?: string
  bases?: string[]
  project: string
  files: Entry[]
  conflict?: boolean
  already?: boolean
  id?: string
  status?: string
}
type Review = { request: Request; label: string; result: Result }

export function HubBatch({
  project,
  device,
  edits,
  peers,
  transfers,
  refresh,
}: {
  project: string
  device: string
  edits: { id: string; title: string; project?: string; fence: number }[]
  peers: { id: string; name: string; capabilities: string[] }[]
  transfers: Transfer[]
  refresh: () => Promise<unknown>
}) {
  const [selection, select] = useState('')
  const [base, setBase] = useState('')
  const [work, choose] = useState('')
  const [target, pick] = useState('')
  const [receipt, setReceipt] = useState('')
  const [message, report] = useState('')
  const [review, show] = useState<Review>()
  const [busy, wait] = useState(false)
  const lock = useRef(false)
  const paths = selection
    .split('\n')
    .map((p) => p.trim())
    .filter(Boolean)
  const bases = base.trim().split(/\s+/)
  const valid =
    paths.length > 0 &&
    paths.length <= 64 &&
    new Set(paths.map((p) => p.toLowerCase())).size === paths.length
  const validBases = bases.length === paths.length && bases.every((b) => /^[a-f0-9]{64}$/.test(b))
  const job = edits.find((j) => j.id === work)
  const recipients = peers.filter((p) => p.capabilities.includes('asset-batch-v1'))
  const peer = recipients.find((d) => d.id === target)
  const clear = () => {
    show(undefined)
    report('')
  }
  async function act(
    request: Request,
    label: string,
    proof?: string,
    decision?: 'declined' | 'conflict',
  ) {
    if (lock.current) return
    lock.current = true
    wait(true)
    clear()
    try {
      const action = decision
        ? { kind: 'resolve', id: request.id, status: decision }
        : { kind: 'batch', request: { project, ...request, ...(proof ? { proof } : {}) } }
      const result = await invoke<Result>('hub', { request: { op: 'transfer', action } })
      if (proof || decision) {
        report('Transfer ' + result.status + (result.id ? ' · ' + result.id : ''))
        await refresh()
      } else if (request.mode === 'capture') {
        setBase(result.bases!.join('\n'))
        report('Original digests captured locally. Save these with the file list before leaving.')
      } else show({ request, label, result })
    } catch (e) {
      report(e instanceof Error ? e.message : String(e))
    } finally {
      lock.current = false
      wait(false)
    }
  }
  const pending = transfers.filter(
    (t) => t.target === device && ['offered', 'reserved'].includes(t.status),
  )
  return (
    <details className="hub-card">
      <summary>Reviewed file batches · {pending.length} incoming</summary>
      <p>
        Choose 1–64 existing files, up to 4 MiB total. Text files up to 256 KiB, PNG, JPEG, WebP,
        WAV, OGG and GLB. The private Hub can read shared files and their relative names. Verify
        binary assets separately before sharing or using them.
      </p>
      <fieldset disabled={busy}>
        <details>
          <summary>Prepare a batch from this project</summary>
          <label>
            Project paths, one per line
            <textarea
              rows={4}
              spellCheck={false}
              value={selection}
              onChange={(e) => {
                select(e.target.value)
                setBase('')
                clear()
              }}
            />
          </label>
          <button
            type="button"
            disabled={!valid}
            onClick={() => act({ mode: 'capture', paths }, '')}
          >
            Capture batch originals
          </button>
          <label>
            Original SHA-256 digests in the same order
            <textarea
              rows={3}
              spellCheck={false}
              value={base}
              onChange={(e) => {
                setBase(e.target.value)
                clear()
              }}
            />
          </label>
          <small>
            Capture before editing or enter the other computer’s digests. Only verified changes in
            the selected Hub commit are eligible.
          </small>
          <label>
            Batch assignment
            <select
              value={work}
              onChange={(e) => {
                choose(e.target.value)
                clear()
              }}
            >
              <option value="">Select verified work</option>
              {edits.map((w) => (
                <option key={w.id} value={w.id}>
                  {w.title} · {w.project} · {w.fence}
                </option>
              ))}
            </select>
          </label>
          <label>
            Batch recipient
            <select
              value={target}
              onChange={(e) => {
                pick(e.target.value)
                clear()
              }}
            >
              <option value="">Select a batch-enabled computer</option>
              {recipients.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name} · {d.id.slice(-8)}
                </option>
              ))}
            </select>
          </label>
          <button
            type="button"
            disabled={!valid || !validBases || !job || !peer}
            onClick={() =>
              act(
                { mode: 'offer', work, fence: job?.fence, target, paths, bases },
                'Send to ' + peer?.name + ' · ' + target.slice(-8),
              )
            }
          >
            Review outgoing batch
          </button>
          <details>
            <summary>Inspect saved originals by receipt</summary>
            <small>
              Enter the same paths in the same order above. Recovery reads only the protected local
              copy and selected files.
            </small>
            <label>
              Batch receipt ID
              <input
                value={receipt}
                onChange={(e) => {
                  setReceipt(e.target.value)
                  clear()
                }}
              />
            </label>
            <button
              type="button"
              disabled={!valid || !/^[a-f0-9]{32}$/.test(receipt)}
              onClick={() => act({ mode: 'inspect', id: receipt, paths }, 'Protected originals')}
            >
              Inspect local batch backup
            </button>
          </details>
        </details>
        {transfers.map((t) => {
          const incoming = t.target === device
          const paths = t.files.map((f) => f.path)
          const request: Request = { mode: 'receive', id: t.id, paths }
          const sender = peers.find((p) => p.id === t.source)
          return (
            <article className="hub-event" key={t.id}>
              <strong>
                {incoming ? 'From ' + (sender?.name ?? t.source) : 'To ' + t.target} · {t.project} ·{' '}
                {t.status}
              </strong>
              <small>
                Receipt {t.id} · {t.files.length} files ·{' '}
                {t.files.reduce((sum, f) => sum + (f.bytes ?? 0), 0)} bytes
              </small>
              <ul>
                {paths.map((p) => (
                  <li key={p}>{p}</li>
                ))}
              </ul>
              {incoming && ['offered', 'reserved'].includes(t.status) && (
                <button
                  type="button"
                  onClick={() => act(request, 'Compare these paths in the current project')}
                >
                  Compare incoming batch
                </button>
              )}
              {incoming && t.status === 'offered' && (
                <button type="button" onClick={() => act(request, '', undefined, 'declined')}>
                  Decline batch
                </button>
              )}
              {incoming &&
                ['applied', 'reserved', 'recovery', 'expired', 'restored'].includes(t.status) && (
                  <button
                    type="button"
                    onClick={() => act({ ...request, mode: 'inspect' }, 'Protected originals')}
                  >
                    Inspect batch originals
                  </button>
                )}
              {incoming && ['applied', 'reserved'].includes(t.status) && (
                <button
                  type="button"
                  onClick={() =>
                    act({ ...request, mode: 'restore' }, 'Restore protected originals')
                  }
                >
                  Review batch restore
                </button>
              )}
              {incoming && t.status === 'recovery' && (
                <small>
                  Check local files and originals before asking an operator to release the project.
                </small>
              )}
            </article>
          )
        })}
        {review && (
          <article className="hub-card">
            <h3>{review.label}</h3>
            <small>
              Project alias {review.result.project} · {review.result.files.length} files
            </small>
            {review.result.files.map((f) => (
              <details key={f.path} open={f.conflict}>
                <summary>
                  {f.path} · {f.bytes} bytes {f.conflict ? '· Conflict' : ''}
                </summary>
                <small style={{ overflowWrap: 'anywhere' }}>Original {f.baseSha256}</small>
                <small style={{ overflowWrap: 'anywhere' }}>Shared {f.sha256}</small>
                {f.current && <small style={{ overflowWrap: 'anywhere' }}>Local {f.current}</small>}
                {typeof f.before === 'string' && (
                  <label>
                    {review.request.mode === 'inspect'
                      ? 'Protected original'
                      : 'Current local text'}
                    <textarea readOnly rows={6} value={f.before} />
                  </label>
                )}
                {typeof f.after === 'string' && (
                  <label>
                    Proposed text
                    <textarea readOnly rows={6} value={f.after} />
                  </label>
                )}
                {f.after == null && f.before == null && (
                  <small>Binary asset · bytes and digest only. No content executed.</small>
                )}
              </details>
            ))}
            {review.result.conflict ? (
              <p role="alert">
                A local file differs. The entire batch is blocked. Keep your changes and request a
                new offer.
              </p>
            ) : (
              review.result.proof && (
                <>
                  <p>
                    {review.request.mode === 'offer'
                      ? 'The private Hub and recipient will receive every listed file. Check each one for sensitive information.'
                      : 'Confirm that this alias belongs to the open project. A fresh reservation and a protected original are required for every replacement.'}
                  </p>
                  <button
                    type="button"
                    className="primary"
                    onClick={() => act(review.request, '', review.result.proof)}
                  >
                    {review.request.mode === 'offer'
                      ? 'Send reviewed batch'
                      : review.result.already
                        ? 'Retry batch receipt'
                        : review.request.mode === 'restore'
                          ? 'Restore reviewed originals'
                          : 'Apply reviewed batch'}
                  </button>
                </>
              )
            )}
            {review.result.conflict &&
              review.request.mode === 'receive' &&
              transfers.some((t) => t.id === review.request.id && t.status === 'offered') && (
                <button
                  type="button"
                  onClick={() => act(review.request, '', undefined, 'conflict')}
                >
                  Report batch conflict
                </button>
              )}
            <button type="button" onClick={clear}>
              Close batch review
            </button>
          </article>
        )}
      </fieldset>
      <p role="status">{busy ? 'Checking batch…' : message}</p>
    </details>
  )
}
