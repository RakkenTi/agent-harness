import { useEffect, useRef, useState } from 'react'

type Estimate = { credits: number; ticket: string; expiresAt: number }
type Receipt = { kind: 'speech' | 'model'; id: string }
export type GenerationResult = { estimate?: Estimate; receipt?: Receipt }
export type GenerationAction =
  | { action: 'estimate'; description: string; choice?: string; credits: number }
  | { action: 'generate'; ticket: string }
type Props = {
  revision: number
  speech: boolean
  voices: { label: string; choice?: string }[]
  busy: boolean
  expiresAt?: number
  validate(text: string): boolean
  send(request: GenerationAction): Promise<GenerationResult | undefined>
}

// A quote belongs only to this form, the active account and this exact draft.
// It is consumed before the approval dialog, including on failure or cancellation.
export function CreativeAccountGeneration({
  speech,
  voices,
  busy,
  send,
  validate,
  expiresAt,
  revision,
}: Props) {
  const [description, describe] = useState('')
  const [limit, budget] = useState('')
  const [choice, select] = useState('')
  const [quote, offer] = useState<Estimate>()
  const [receipt, record] = useState<Receipt>()
  const [notice, warn] = useState('')
  const edits = useRef(0)
  useEffect(() => {
    // A new provider read invalidates any pending estimate in the native slot.
    // Keep the draft, but never present its old approval again.
    edits.current++
    offer(undefined)
    warn('')
  }, [revision])
  const usable = voices.filter((v) => typeof v.choice === 'string' && !!v.choice)
  const voice = usable.findIndex((item) => item.choice === choice)
  const text = description.trim()
  const credits = Number(limit)
  const valid = !!text && text.length <= 500 && validate(text)
  const withinLimit = /^[1-9]\d{0,5}$/.test(limit) && credits <= 100000
  const ready = valid && withinLimit && (!speech || voice >= 0)
  const label = speech ? 'ElevenLabs' : 'Meshy'
  const kind = speech ? 'speech' : 'model'
  function edit() {
    edits.current++
    offer(undefined)
    record(undefined)
    warn('')
  }
  function expire() {
    offer(undefined)
    warn('This estimate expired. Request a new estimate before continuing.')
  }
  useEffect(() => {
    if (!quote) return
    const timer = window.setTimeout(expire, Math.max(0, quote.expiresAt - Date.now()))
    return () => window.clearTimeout(timer)
  }, [quote])
  async function estimate() {
    if (busy || !ready || quote) return
    edit()
    const revision = edits.current
    const reply = await send({
      action: 'estimate',
      description: text,
      credits,
      ...(speech ? { choice } : {}),
    })
    if (revision !== edits.current) return
    const price = reply?.estimate
    if (
      !price ||
      !Number.isSafeInteger(price.credits) ||
      price.credits < 1 ||
      !Number.isSafeInteger(price.expiresAt) ||
      typeof price.ticket !== 'string' ||
      !price.ticket ||
      price.ticket.length > 512
    ) {
      warn('No usable estimate was confirmed. No generation request was sent.')
    } else if (price.credits > credits) {
      warn('The estimate exceeds your limit. No generation request was sent.')
    } else if (price.expiresAt <= Date.now()) expire()
    else offer({ ...price, expiresAt: Math.min(price.expiresAt, Date.now() + 120000) })
  }
  async function review() {
    if (busy || !ready || !quote || quote.credits > credits) return
    if (quote.expiresAt <= Date.now() || (expiresAt !== undefined && expiresAt <= Date.now())) return expire()
    const ticket = quote.ticket
    edit()
    const revision = edits.current
    describe('')
    budget('')
    select('')
    const result = await send({ action: 'generate', ticket })
    const item = result?.receipt
    if (revision !== edits.current || !item) return
    if (item.kind === kind && typeof item.id === 'string' && /^[a-zA-Z0-9_-]{8,64}$/.test(item.id)) {
      record(item)
    } else warn('No usable receipt was returned. Check the provider account before trying again.')
  }
  return (
    <div className="account-create">
      <strong>{speech ? 'One speech take' : 'One untextured 3D prototype'}</strong>
      {receipt && (
        <p role="status">
          {speech ? 'Speech flow' : 'Model task'} <code>{receipt.id}</code>Check this ID in your {label}{' '}
          account.
        </p>
      )}
      {speech && !usable.length ? (
        <p>Use Show voices to find a voice available for speech.</p>
      ) : (
        <>
          {speech && (
            <label>
              Voice
              <select
                value={voice < 0 ? '' : voice}
                disabled={busy}
                onChange={(event) => {
                  edit()
                  select(event.target.value === '' ? '' : (usable[Number(event.target.value)]?.choice ?? ''))
                }}
              >
                <option value="">Select a voice</option>
                {usable.map((item, i) => (
                  <option key={i} value={i}>
                    {item.label}
                  </option>
                ))}
              </select>
            </label>
          )}
          <label>
            {speech ? 'Speech text' : 'Prototype description'}
            <textarea
              rows={2}
              autoComplete="off"
              spellCheck={false}
              maxLength={500}
              value={description}
              disabled={busy}
              onChange={(event) => {
                edit()
                describe(event.target.value)
              }}
            />
          </label>
          <label>
            Credit limit for this request
            <input
              type="number"
              inputMode="numeric"
              min={1}
              max={100000}
              step={1}
              autoComplete="off"
              placeholder="1 to 100,000"
              disabled={busy}
              value={limit}
              onChange={(event) => {
                edit()
                budget(event.target.value)
              }}
            />
          </label>
          <small>
            {speech
              ? 'Getting an estimate sends your speech text and voice choice to ElevenLabs for one take with eleven_v4.'
              : 'Review the Meshy estimate for one untextured model with meshy-t3.'}{' '}
            Leave out private information. Generation requires separate approval. The app checks your limit
            against the estimate. The provider sets the final charge.
          </small>
          {text && !valid && (
            <p role="alert">Use a single line of plain text without links or private values.</p>
          )}
          {limit && !withinLimit && <p role="alert">Enter a whole number from 1 to 100,000.</p>}
          {quote && (
            <p role="status">
              Estimate <b>{quote.credits} credits</b> · Limit {credits}. Valid until{' '}
              {new Date(quote.expiresAt).toLocaleTimeString()}. Editing clears this estimate.
            </p>
          )}
          {notice && <p role="alert">{notice}</p>}
          {quote ? (
            <div className="account-actions">
              <button
                type="button"
                className="primary"
                disabled={busy || !ready}
                onClick={() => void review()}
              >
                Review {label} request
              </button>
              <button type="button" disabled={busy} onClick={edit}>
                Discard estimate
              </button>
            </div>
          ) : (
            <button
              type="button"
              className="primary"
              disabled={busy || !ready}
              onClick={() => void estimate()}
            >
              Get {label} estimate
            </button>
          )}
        </>
      )}
    </div>
  )
}
