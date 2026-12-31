import { invoke } from '@tauri-apps/api/core'
import { useEffect, useRef, useState } from 'react'
import { ClipboardCheck, Square } from 'lucide-react'
import { Dialog } from './ui'
import './PortableChecks.css'

const checks = {
  text: {
    name: 'Text quality',
    hint: 'Flag possible merge markers, trailing spaces, mixed line endings and a missing final newline.',
  },
  json: {
    name: 'JSON syntax',
    hint: 'Parse .json, .webmanifest, .jsonl or .ndjson files. Each JSON Lines record must fit on one line.',
  },
  python: {
    name: 'Python syntax',
    hint: 'Compile UTF-8 .py or .pyi text with the system Python 3 parser. No project imports or script execution.',
  },
}
type Kind = keyof typeof checks
type Result = {
  path: string
  issue: string | null
  bytes?: number
  lines?: number
  digest?: string
}
const labels = {
  running: 'Running',
  passed: 'Passed',
  issues: 'Needs attention',
  interrupted: 'Interrupted',
  stopped: 'Stopped',
  timeout: 'Timed out',
}
type Session = {
  id: string
  kind: Kind
  status: keyof typeof labels
  started: number
  ended: number | null
  paths: string[]
  results: Result[]
}
type History = { sessions: Session[]; python: boolean }
type Props = {
  project: string
  name: string
  chat: string
  checking: boolean
  close: () => void
  perform: (kind: string, work: () => Promise<void>) => Promise<void>
}

function SessionRow({ session, latest }: { session: Session; latest: boolean }) {
  const [expanded, toggle] = useState(latest)
  const { kind, status, started, ended, results, paths } = session
  const elapsed =
    ended !== null && ended >= started ? ((ended - started) / 1000).toFixed(2) + ' s' : ''
  return (
    <article>
      <button
        type="button"
        className="pc-summary"
        aria-expanded={expanded}
        onClick={() => toggle(!expanded)}
      >
        <span>
          <strong>{checks[kind].name}</strong>
          <small>
            {new Date(started).toLocaleString()} {elapsed && ' · ' + elapsed}
          </small>
        </span>
        <span data-status={status}>
          {labels[status]} · {results.length}/{paths.length}
        </span>
      </button>
      {expanded && (
        <div className="pc-output">
          {status === 'interrupted' && (
            <p>
              The app closed before this check completed. Review the saved results and run any
              remaining checks manually.
            </p>
          )}
          {status === 'timeout' && <p>The 12-second limit was reached. Try fewer files.</p>}
          {paths.map((path) => {
            const row = results.find((r) => r.path === path)
            return (
              <div key={path}>
                <strong>{path}</strong>
                {row ? (
                  <>
                    <span data-status={row.issue ? 'issues' : 'passed'}>
                      {row.issue ?? 'Passed'}
                    </span>
                    {row.digest && (
                      <details>
                        <summary>
                          {row.bytes} bytes · {row.lines} lines · File digest
                        </summary>
                        <code>SHA-256 · {row.digest}</code>
                      </details>
                    )}
                  </>
                ) : (
                  <span>{status === 'running' ? 'Pending' : 'Not checked'}</span>
                )}
              </div>
            )
          })}
        </div>
      )}
    </article>
  )
}

export default function PortableChecks({ project, chat, name, checking, close, perform }: Props) {
  const [history, setHistory] = useState<History>()
  const [kind, setKind] = useState<Kind>('text')
  const [draft, edit] = useState('')
  const [error, fail] = useState('')
  const [notice, report] = useState('')
  const [stopping, stop] = useState(false)
  const current = useRef(0)
  const paths = draft
    .split('\n')
    .map((p) => p.trim())
    .filter(Boolean)
  const duplicate = new Set(paths.map((p) => p.toLowerCase())).size !== paths.length
  const invalid = paths.some((p) =>
    p
      .split('/')
      .some((part) => !part || part.startsWith('.') || part.startsWith('-') || part.includes('\\')),
  )
  const active = history?.sessions.find((s) => s.status === 'running')
  const running = checking || !!active
  async function load() {
    const token = ++current.current
    try {
      const latest = await invoke<History>('portable_check_history', { project, chat })
      if (token === current.current) setHistory(latest)
    } catch (e) {
      if (token === current.current) {
        fail(String(e))
        setHistory(undefined)
      }
    }
  }
  useEffect(() => {
    void load()
    return () => {
      current.current++
    }
  }, [project, chat])
  useEffect(() => {
    if (!running) return
    const tick = () => {
      if (!document.hidden) void load()
    }
    const timer = window.setInterval(tick, 650)
    document.addEventListener('visibilitychange', tick)
    return () => {
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange', tick)
    }
  }, [running])
  function run() {
    void perform('checks', async () => {
      fail('')
      report('')
      try {
        const accepted = await invoke<boolean>('portable_check_start', {
          request: { project, chat, kind, paths },
        })
        if (!accepted) report('Cancelled. No check started.')
        else await load()
      } catch (e) {
        fail(String(e))
        await load()
      }
    })
  }
  async function cancel() {
    if (!active || stopping) return
    stop(true)
    fail('')
    try {
      const sent = await invoke<boolean>('portable_check_stop', {
        project,
        chat,
        session: active.id,
      })
      report(
        sent ? 'Stop requested. Completed results will be kept.' : 'The check has already ended.',
      )
      await load()
    } catch (e) {
      fail(String(e))
    } finally {
      stop(false)
    }
  }
  return (
    <Dialog wide title={'Project checks · ' + name} onClose={close}>
      <div className="pt-checks">
        <p>
          Run a predefined read-only check on up to eight project files. No model requests. You
          approve each run.
        </p>
        <fieldset disabled={running || !history}>
          <label>
            Check
            <select value={kind} onChange={(e) => setKind(e.target.value as Kind)}>
              {(Object.keys(checks) as Kind[])
                .filter((k) => k !== 'python' || history?.python)
                .map((k) => (
                  <option value={k} key={k}>
                    {checks[k].name}
                  </option>
                ))}
            </select>
          </label>
          <small>{checks[kind].hint}</small>
          <label>
            Project files
            <textarea
              rows={4}
              placeholder={'docs/guide.md\nsrc/example.ts'}
              spellCheck={false}
              value={draft}
              onChange={(e) => edit(e.target.value)}
              maxLength={2500}
            />
          </label>
          <small>
            One relative path per line · UTF-8 · 16 KiB per file · 12 seconds per session
          </small>
          {paths.length > 8 && <p role="alert">Choose at most eight files.</p>}
          {duplicate && <p role="alert">Remove duplicate paths.</p>}
          {invalid && <p role="alert">Choose relative, non-hidden paths with forward slashes.</p>}
          <button
            className="primary"
            disabled={!paths.length || paths.length > 8 || duplicate || invalid}
            onClick={run}
          >
            <ClipboardCheck />
            Review and run…
          </button>
        </fieldset>
        {error && (
          <p role="alert">
            {error}{' '}
            <button
              onClick={() => {
                fail('')
                void load()
              }}
            >
              Reload history
            </button>
          </p>
        )}
        {(running || notice) && (
          <div className="pc-running" role="status">
            {active
              ? 'Checking files · ' + active.results.length + '/' + active.paths.length
              : checking
                ? 'Waiting for confirmation or results…'
                : notice}
            {active && (
              <button disabled={stopping} onClick={cancel}>
                <Square />
                Stop check
              </button>
            )}
          </div>
        )}
        <strong>Session history</strong>
        <small>
          Last 24 checks in this chat. Paths, digests and results stay on this device. Source text
          stays out of history.
        </small>
        {!history && !error && <p role="status">Opening history…</p>}
        {history?.sessions.length === 0 && <p>No checks recorded in this chat.</p>}
        {history?.sessions.map((session, i) => (
          <SessionRow key={session.id} session={session} latest={i === 0} />
        ))}
      </div>
    </Dialog>
  )
}
