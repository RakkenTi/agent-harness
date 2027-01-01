import { useId, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ChevronRight } from 'lucide-react'

import { googleReading, publishReading, type GoogleReport as Result } from './ProviderOverview'

function modelList(value: unknown) {
  if (!Array.isArray(value)) return 'Model list unavailable.'
  // Render only known levels, never CLI output or custom model names.
  const levels = ['low', 'medium', 'high', 'xhigh'].filter((level) => value.includes(level))
  return levels.length
    ? 'Neon appears in the model list with ' + levels.join(', ') + ' effort.'
    : 'No recognized Neon entries in the model list.'
}

function message(data: Result) {
  switch (data.status) {
    case 'missing':
      return 'Antigravity CLI was not found in its default install folder.'
    case 'signedOut':
      return 'Signed out. Run agy login in a terminal, then check again.'
    case 'cancelled':
      return 'Check cancelled.'
    case 'busy':
      return 'Another check is running.'
    case 'signedIn':
      return [
        'CLI signed in.',
        modelList(data.efforts),
        data.report === true ? 'Usage command returned JSON.' : 'No usable usage report.',
        googleReading(data).limits?.length
          ? 'See Provider overview for reported limits.'
          : 'Remaining quota and reset time are unconfirmed.',
      ].join(' ')
    default:
      return 'Could not confirm account status. Check the CLI installation and try again.'
  }
}

export async function checkGoogle(): Promise<Result> {
  try {
    return await invoke<Result>('google_status')
  } catch {
    return { status: 'unknown' }
  }
}

export function GoogleStatus({ project }: { project?: string }) {
  const [open, toggle] = useState(false)
  const [busy, pending] = useState(false)
  const [result, show] = useState('')
  const id = useId()
  const generation = useRef(0)
  async function check() {
    const current = ++generation.current
    pending(true)
    show('')
    try {
      const data = await checkGoogle()
      if (current === generation.current) {
        show(message(data))
        publishReading(project, 'google-neon', googleReading(data))
      }
    } catch {
      if (current === generation.current) show(message({ status: 'unknown' }))
    } finally {
      pending(false)
    }
  }
  return (
    <div className="pr-direct">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => {
          ++generation.current
          show('')
          toggle(!open)
        }}
      >
        <ChevronRight /> Google subscription
      </button>
      <div id={id} hidden={!open}>
        <small>
          Check the local Antigravity CLI with your approval. It may contact Google for account metadata.
          No prompt or project files are sent.
        </small>
        <button type="button" disabled={busy} onClick={check}>
          {busy ? 'Checking Google…' : 'Check Google account'}
        </button>
        <small role="status">{result}</small>
        <small>
          Dispatch stays blocked. A signed-in account with Neon can also use metered billing. Harness
          cannot verify the payer or rule out credit use.
        </small>
        <details>
          <summary>Check your plan and quota in Antigravity</summary>
          <small>
            Personal Neon access requires Google AI Ultra, paid Google AI Pro or an eligible device trial.
            Open <code>/usage</code> in the Antigravity CLI to check your plan and limits. Review{' '}
            <strong>Use AI Credits</strong> in <code>/config</code> before working there. That option
            applies to personal plans only. The CLI cannot lock a headless run to a specific personal
            subscription. This check never changes settings or enables routing.
          </small>
        </details>
      </div>
    </div>
  )
}
