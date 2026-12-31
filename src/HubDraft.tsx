import { useState } from 'react'

export type Saved = { id: string; expires: number; uncertain: boolean }
export type DraftStore = { proof: string; saved?: Saved }
export type Proposal = {
  access?: 'write'
  requestId: string
  title: string
  detail: string
  target: string
  required: string[]
  reservation?: { project: string; resources: string[] }
}
type Device = { writeProtocol?: number; id: string; name: string; capabilities: string[] }

export function HubDraft({
  saved, devices, scoped, writes, open, remove, submit,
}: {
  saved: Saved
  devices: Device[]
  writes?: boolean
  scoped: boolean
  open: () => Promise<Proposal | undefined>
  remove: () => void
  submit: () => void
}) {
  const [draft, show] = useState<Proposal>()
  const [deleting, ask] = useState(false)
  const target = devices.find((d) => d.id === draft?.target)
  const incompatible = draft?.target && (!target || draft.required.some((c) => !target.capabilities.includes(c)))
  const lostScope = (draft?.reservation && !scoped) || (draft?.access === 'write' && (!writes || target?.writeProtocol !== 1))
  return (
    <section className="hub-card" aria-label="Saved proposal">
      <strong>{saved.uncertain ? 'Delivery unconfirmed' : 'Unsent proposal'}</strong>
      <small>
        Private Windows copy · expires {new Date(saved.expires).toLocaleString()}.{' '}
        {saved.uncertain
          ? 'Check with the recipient first. A retry uses the original request ID.'
          : 'Opening the draft only shows it here.'}
      </small>
      {!draft ? (
        <button type="button" onClick={async () => show(await open())}>Review saved proposal</button>
      ) : (
        <>
          <strong><bdi>{draft.title}</bdi></strong>
          {draft.access === 'write' && <strong>Exclusive project edit · local approval required</strong>}
          {draft.detail && <p>{draft.detail}</p>}
          <small>
            {draft.target ? (target?.name ?? 'Unavailable computer') + ' · ' + draft.target : 'Any eligible computer'}
            {draft.required.length > 0 && ' · Requires ' + draft.required.join(', ')}
          </small>
          {draft.reservation && (
            <small>{draft.reservation.project} · {draft.reservation.resources.join(', ') || 'Whole project'}</small>
          )}
          {(incompatible || lostScope) && (
            <p role="alert" className="warning">
              The recipient, required capabilities or reservation support changed. Sync again after restoring them.
            </p>
          )}
          <button type="button" className="primary" disabled={!!incompatible || !!lostScope || deleting}
            onClick={submit}>
            {saved.uncertain ? 'Retry exact proposal' : 'Send saved proposal'}
          </button>
          <button type="button" onClick={() => show(undefined)}>Hide proposal</button>
        </>
      )}
      {deleting ? (
        <>
          <small>Deleting this copy loses the retry ID. Any offer already received by the Hub stays there.</small>
          <div className="hub-line">
            <button type="button" onClick={() => ask(false)}>Keep copy</button>
            <button type="button" onClick={remove}>Confirm deletion</button>
          </div>
        </>
      ) : <button type="button" onClick={() => ask(true)}>Delete local proposal</button>}
    </section>
  )
}
