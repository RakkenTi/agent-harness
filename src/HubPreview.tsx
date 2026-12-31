import { useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { HubScope } from './HubLink'
type Preview = { proof: string; text: string; recipient: string; mode: string }
export function HubPreview({
  scope,
  device,
  request,
  recipient,
  mode,
  refresh,
  decline,
}: {
  scope?: HubScope
  device: string
  request: string
  recipient?: string
  mode: string
  refresh: () => Promise<unknown>
  decline: () => void
}) {
  const [approved, review] = useState<Preview>()
  const [message, report] = useState('')
  const [pending, wait] = useState(false)
  const [shared, done] = useState(false)
  const locked = useRef(false)
  async function inspect(proof?: string) {
    if (!scope || locked.current || shared) return
    locked.current = true
    wait(true)
    review(undefined)
    report('')
    try {
      const response = await invoke<Preview & { shared?: boolean }>('hub', {
        request: {
          op: 'excerpt',
          action: {
            project: scope.project,
            chat: scope.chat,
            request,
            device,
            ...(proof ? { proof } : {}),
          },
        },
      })
      if (proof) {
        if (!response.shared) throw Error('Delivery uncertain. Refresh before retrying.')
        done(true)
        report('Shared once. Check the phone for the preview.')
        await refresh()
      } else {
        if (
          !response.text ||
          !response.proof ||
          response.mode !== mode ||
          response.recipient !== recipient
        )
          throw Error('The private request changed. Check the recipient again.')
        review(response)
      }
    } catch (e) {
      report(String(e) + (proof ? ' Check the receipt before retrying.' : ''))
    } finally {
      wait(false)
      locked.current = false
    }
  }
  return (
    <fieldset disabled={pending || shared} className="hub-client">
      <strong>
        Private {mode} preview · <bdi>{recipient}</bdi>
      </strong>
      <small>
        Use the original supervised conversation in a trusted project. Only the selected phone
        receives the excerpt. The private Hub can read it. It is available for up to five minutes.
        The recipient may keep a copy.
      </small>
      {approved ? (
        <>
          <p tabIndex={0} aria-label="Exact text for phone">
            {approved.text}
          </p>
          <small>
            Review for private information. No other messages, attachments or local paths are
            selected automatically.
          </small>
          <button type="button" onClick={() => review(undefined)}>
            Discard preview
          </button>
          <button type="button" className="primary" onClick={() => inspect(approved.proof)}>
            Share this text once
          </button>
        </>
      ) : (
        <button
          type="button"
          disabled={!scope?.project || !scope.chat || !recipient}
          onClick={() => inspect()}
        >
          Review locally
        </button>
      )}
      <button type="button" onClick={decline}>
        Decline preview
      </button>
      {message && <p role="status">{message}</p>}
    </fieldset>
  )
}
