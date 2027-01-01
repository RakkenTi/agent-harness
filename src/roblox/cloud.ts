export type Environment = 'development' | 'release'
export type Destination = { universeId: string; placeId: string; ownerId: string; group: boolean }
type Confirmation = { status: 'complete'; asset: string; revision: string }
export type Job = {
  kind: 'image' | 'save' | 'publish' | 'message'
  started: number
  digest: string
  operation: string | null
  receipt: Confirmation | { status: 'unknown' | 'pending' | 'failed' | 'sent' }
}
export type State = {
  configured: boolean
  binding?: string
  stale?: boolean
  target?: Destination
  saved?: Job | null
  last?: Job | null
}
export type Metadata = {
  experience: string
  place: string
  visibility: 'UNKNOWN' | 'PRIVATE' | 'PUBLIC'
  matches: boolean
  serverSize: number | null
  root: boolean | null
}
export type Fixture = { entry: string; preview: unknown }
export type Operation =
  | 'status'
  | 'configure'
  | 'forget'
  | 'metadata'
  | 'inspect'
  | 'save'
  | 'publish'
  | 'check'
  | 'resolve'
  | 'message'
  | 'upload'
export type Run = (action: Operation, input?: Record<string, unknown>) => void
export const token = /^[a-zA-Z0-9_-]{1,40}$/

export function destinationValid(destination: Destination) {
  return [destination.universeId, destination.placeId, destination.ownerId].every(
    (id) => /^[1-9]\d{0,18}$/.test(id) && BigInt(id) <= 9223372036854775807n,
  )
}

export function receiptText(job: Job) {
  const receipt = job.receipt
  switch (receipt.status) {
    case 'unknown':
      return 'Outcome unknown. Check Creator Dashboard before you submit anything else.'
    case 'pending':
      return 'Roblox is processing the upload. Check the result here.'
    case 'failed':
      return 'Roblox rejected the operation. Review the request and account permissions.'
    case 'sent':
      return 'Roblox accepted the test message. Delivery to subscribers is unverified.'
    case 'complete':
      return job.kind === 'image'
        ? `Image ${receipt.asset} uploaded. Check moderation in Creator Dashboard.`
        : `Place ${receipt.asset} · version ${receipt.revision} ${job.kind === 'save' ? 'saved without publishing' : 'published'}.`
  }
}

export function phrase(target: Destination, saved?: Job | null) {
  if (
    saved?.kind !== 'save' ||
    saved.receipt.status !== 'complete' ||
    saved.receipt.asset !== target.placeId ||
    !/^[a-f0-9]{64}$/.test(saved.digest)
  )
    return ''
  return `PUBLISH ${target.placeId} v${saved.receipt.revision}`
}
