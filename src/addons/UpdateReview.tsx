export type UpdateReview = {
  id: string
  digest: string
  name: string
  from: string
  to: string
  signer: string
  pinned: string
  platform: string
  api: number
  before: string
  executableChanged: boolean
  added: string[]
  removed: string[]
  toolsChanged?: string[]
  toolDefaultsCleared?: string[]
  tools: {
    id: string
    name: string
    reviewApp?: boolean
    panel?: { title: string }
    inputs?: { label: string; control: { kind: string } }[]
  }[]
  entriesChanged: string[]
  entriesRemoved: string[]
  defaultsCleared: string[]
  grantsCleared: string[]
  blockers: string[]
  ticket?: string
}

export function UpdatePanel({
  review,
  previous,
  apply,
  dismiss,
}: {
  review: UpdateReview
  previous?: string
  apply: (ticket: string) => void
  dismiss: () => void
}) {
  const ticket = review.ticket
  const eligible = !!ticket && review.blockers.length === 0 && review.signer === review.pinned
  const changes: [string, string[]][] = [
    ['Added tools', review.added],
    ['Removed tools', review.removed],
    ['Changed tools', review.toolsChanged ?? []],
    ['Saved tool choices cleared', review.toolDefaultsCleared ?? []],
    ['Grants cleared', review.grantsCleared],
    ['New or changed drafts', review.entriesChanged],
    ['Removed drafts', review.entriesRemoved],
    ['Draft defaults cleared', review.defaultsCleared],
  ]
  const platform = (value: string) => (value === 'any' ? 'Text only' : value)
  return (
    <section className="ah-box ah-update" aria-label="Local package review">
      <strong>
        {eligible ? 'Update available' : 'Update unavailable'} · {review.id}
      </strong>
      <div>
        {review.name} · v{review.from} → v{review.to}
      </div>
      {review.blockers.length > 0 && (
        <div role="alert">
          {review.blockers.map((reason) => (
            <p key={reason}>{reason}</p>
          ))}
        </div>
      )}
      <dl>
        <dt>Platform · API {review.api}</dt>
        <dd>
          {platform(review.before)} → {platform(review.platform)}
        </dd>
        {review.executableChanged && (
          <>
            <dt>Offline executable</dt>
            <dd>
              {review.platform === 'any'
                ? 'Removed'
                : review.before === 'any'
                  ? 'Added'
                  : 'Changed'}
            </dd>
          </>
        )}
        <dt>
          {review.signer === review.pinned
            ? 'Verified signature · publisher matches'
            : 'Selected signer fingerprint'}
        </dt>
        <dd>{review.signer}</dd>
        {review.signer !== review.pinned && (
          <>
            <dt>Pinned signer fingerprint</dt>
            <dd>{review.pinned}</dd>
          </>
        )}
        {changes
          .filter(([, values]) => values.length > 0)
          .map(([name, values]) => (
            <div key={name}>
              <dt>{name}</dt>
              <dd>{values.join(', ')}</dd>
            </div>
          ))}
      </dl>
      {!!review.tools.length && (
        <details>
          <summary>Declared tools · {review.tools.length}</summary>
          <small>Local input only. No tool starts during this check.</small>
          <ul>
            {review.tools.map((tool) => (
              <li key={tool.id}>
                {tool.name} · {tool.id}
                {tool.reviewApp && ' · Optional local review app'}
                {tool.panel && ' · ' + tool.panel.title}
                {!!tool.inputs?.length && (
                  <small>
                    {tool.inputs
                      .map((field) => field.label + ' (' + field.control.kind + ')')
                      .join(', ')}
                  </small>
                )}
              </li>
            ))}
          </ul>
        </details>
      )}
      {eligible && (
        <small>
          The update starts disabled and clears all tool grants. Daily limits and usage stay in
          place. Version {review.from} becomes the rollback copy
          {previous ? ' and replaces ' + previous : ''}. This review expires in five minutes.
        </small>
      )}
      <div className="ah-actions">
        <button type="button" onClick={dismiss}>
          Dismiss review
        </button>
        {eligible && (
          <button type="button" className="primary" onClick={() => apply(ticket)}>
            Review update approval
          </button>
        )}
      </div>
    </section>
  )
}
