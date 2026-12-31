import { useCallback, useState, useSyncExternalStore, type ReactNode } from 'react'
import { Link2, Unlink } from 'lucide-react'
import './hub.css'

export type HubScope = { project: string; chat: string; editing?: boolean }
export type HubLease = {
  work: string
  fence: number
  edit?: { project: string; alias: string; paths: string[] }
}
type Supervised = HubLease & { stopping: boolean }
type Job = {
  access?: string
  project?: string
  target?: string
  resources?: string[]
  needsRecovery?: number
  id: string
  title: string
  owner: string
  status: string
  fence: number
  remainingMs?: number
}
export type Start = { at: number; clock: number }
type Entry = {
  scope: HubScope
  lease: HubLease
  device: string
  title: string
  start: Start
  duration: number
  token: symbol
  reason?: string
}

// Local file selections stay in memory until sent, detached or reloaded.
// A failed or expired lease stays visibly blocked until explicitly replaced or detached.
let entry: Entry | undefined
let timer: ReturnType<typeof setTimeout> | undefined
const listeners = new Set<() => void>()
function subscribe(notify: () => void) {
  listeners.add(notify)
  return () => {
    listeners.delete(notify)
  }
}
function snapshot() {
  return entry
}
function matches(a: HubScope, b: HubScope) {
  return a.project === b.project && a.chat === b.chat
}
export function remainingLease(start: Start, ms?: number) {
  const elapsed = Date.now() - start.at
  const mono = performance.now() - start.clock
  if (!ms || !Number.isSafeInteger(ms) || ms < 1 || elapsed < 0 || mono < 0) return 0
  return Math.max(0, ms - Math.max(elapsed, mono))
}
function checkTime() {
  if (entry && !entry.reason) {
    const remaining = remainingLease(entry.start, entry.duration)
    if (!remaining) blockHubLink('Lease expired')
    else {
      clearTimeout(timer)
      timer = setTimeout(checkTime, Math.ceil(remaining))
    }
  }
}
function publish(next?: Entry) {
  clearTimeout(timer)
  window.removeEventListener('focus', checkTime)
  document.removeEventListener('visibilitychange', checkTime)
  entry = next
  if (next && !next.reason) {
    window.addEventListener('focus', checkTime)
    document.addEventListener('visibilitychange', checkTime)
    checkTime()
  }
  for (const notify of listeners) notify()
}
export function blockHubLink(reason: string) {
  if (entry && !entry.reason) publish({ ...entry, reason })
}
function eligible(job: Job, device: string, start: Start) {
  return (
    !!device &&
    job.owner === device &&
    job.needsRecovery !== 1 &&
    (job.access == null || job.access === 'read' ||
      (job.access === 'write' && job.target === device && !!job.project && job.resources?.length === 0)) &&
    job.status === 'working' &&
    !!job.id &&
    Number.isSafeInteger(job.fence) &&
    job.fence > 0 &&
    remainingLease(start, job.remainingMs) > 0
  )
}
export function checkHubAccount(device: string, supervised: Supervised[]) {
  if (!entry || entry.reason) return
  if (entry.device !== device) blockHubLink('Pairing changed')
  else if (supervised.some((s) => s.work === entry?.lease.work))
    blockHubLink('Already under supervision')
}
export function syncHubLink(device: string, jobs: Job[], supervised: Supervised[], start: Start) {
  checkHubAccount(device, supervised)
  checkTime()
  const current = entry
  if (!current || current.reason) return
  const job = jobs.find((j) => j.id === current.lease.work && j.fence === current.lease.fence)
  if (!job || !eligible(job, device, start) ||
      !!current.lease.edit !== (job.access === 'write') ||
      (current.lease.edit && current.lease.edit.alias !== job.project))
    blockHubLink('Claim no longer active')
  else publish({ ...current, start, duration: job.remainingMs! })
}

export function useHubLink(
  project: string,
  chat: string,
): { link?: HubLease; blocked: boolean; clear: () => void; badge: ReactNode } {
  const stored = useSyncExternalStore(subscribe, snapshot, snapshot)
  const current = stored && matches(stored.scope, { project, chat }) ? stored : undefined
  const token = current?.token
  const clear = useCallback(() => {
    if (token && entry?.token === token) publish()
  }, [token])
  const reason =
    current?.reason ||
    (current && !remainingLease(current.start, current.duration) ? 'Lease expired' : '')
  const badge = current ? (
    <div className="hub-binding" role={reason ? 'alert' : 'status'}>
      <Link2 aria-hidden="true" />
      <span>
        <strong>
          {reason || (current.lease.edit ? 'Next supervised edit' : 'Next read-only request')} · <bdi>{current.title}</bdi>
        </strong>
        {current.lease.edit && <small>{current.lease.edit.alias} · {current.lease.edit.paths.join(', ')}</small>}
        <small>
          {reason
            ? 'Review the claim in Hub or detach before sending.'
            : 'Local approval required. After a reload, review the draft and reattach.'}
        </small>
      </span>
      <button type="button" onClick={clear} aria-label="Detach Hub assignment">
        <Unlink />
        Detach
      </button>
    </div>
  ) : null
  return { link: reason ? undefined : current?.lease, blocked: !!reason, clear, badge }
}

export function AttachClaim({
  device,
  scope,
  job,
  start,
}: {
  device: string
  scope: HubScope
  job: Job
  start: Start
}) {
  const stored = useSyncExternalStore(subscribe, snapshot, snapshot)
  const [selection, select] = useState('')
  const edit = job.access === 'write'
  const paths = selection.split('\n').map((p) => p.trim()).filter(Boolean)
  const invalid = edit && (!scope.editing || !paths.length || paths.length > 64 ||
    paths.some((path) => path.length > 200 || /[\\:]/.test(path) ||
        path.split('/').some((part) => !part || part.startsWith('.'))) ||
    new Set(paths.map((p) => p.toLowerCase())).size !== paths.length)
  if (edit && !scope.editing) return <small>Open a trusted Git project to attach this edit.</small>
  if (!scope.chat || !scope.project || !eligible(job, device, start)) return null
  if (stored && !matches(stored.scope, scope))
    return <small>Detach the pending assignment in its original chat before linking another.</small>
  if (stored && !stored.reason)
    return (
      <small>
        {stored.lease.work === job.id
          ? 'Attached to this chat.'
          : 'Detach this chat’s pending assignment first.'}
      </small>
    )
  return (
    <div className="hub-attach">
      <strong>{edit ? 'Choose local files for this edit' : 'One local request'}</strong>
      {edit ? (
        <>
          <small>
            Confirm that {job.project} is the open project. Write your own prompt in chat.
            One author, verification and independent review precede a local commit.
            Sharing files requires a separate decision.
          </small>
          <label>
            Exact files relative to this project, one per line
            <textarea value={selection} maxLength={12864} spellCheck={false}
              placeholder="src/example.ts" onChange={(e) => select(e.target.value)} />
          </label>
          {invalid && <small>Choose 1–64 distinct non-hidden files with forward slashes.</small>}
        </>
      ) : (
        <small>
          Link only the next explicit, single read-only request in this chat. Write your own prompt
          and approve it locally. The Hub brief stays out of the prompt.
        </small>
      )}
      <small>
        The Hub receives no reply in automatic reports, only status and available usage.
        Excerpts and files need separate approval. Reloading forgets the attachment.
      </small>
      <button
        type="button"
        disabled={invalid}
        onClick={() => {
          if (invalid || !eligible(job, device, start) || entry !== stored) return
          publish({
            scope: { project: scope.project, chat: scope.chat },
            device,
            lease: { work: job.id, fence: job.fence,
              ...(edit ? { edit: { project: scope.project, alias: job.project!, paths } } : {}) },
            title: job.title,
            start,
            duration: job.remainingMs!,
            token: Symbol(),
          })
        }}
      >
        {stored ? 'Replace blocked attachment' : edit ? 'Attach to next supervised edit' : 'Attach to next read-only request'}
      </button>
    </div>
  )
}
