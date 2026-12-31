import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import './ComposerUtilities.css'

interface Engine {
  lang: string
  processLocally: boolean
  continuous: boolean
  interimResults: boolean
  start(): void
  abort(): void
  onresult: (e: { results: ArrayLike<{ isFinal: boolean; 0: { transcript: string } }> }) => void
  onerror: () => void
  onend: () => void
}
type Recognizer = {
  new (): Engine
  available?: (opts: { langs: string[]; processLocally: true }) => Promise<string>
}
function engine() {
  const api = window as Window & {
    SpeechRecognition?: Recognizer
    webkitSpeechRecognition?: Recognizer
  }
  const candidate = api.SpeechRecognition ?? api.webkitSpeechRecognition
  return candidate?.available && 'processLocally' in candidate.prototype ? candidate : undefined
}
const missing =
  'On-device speech is unavailable in this webview. You can type here or use an installed dictation tool.'
function speechLanguage(value: string) {
  try {
    return Intl.getCanonicalLocales(value.trim())[0]
  } catch {
    return undefined
  }
}
function Dictation({
  insert,
  value,
  edit,
}: {
  insert: (text: string) => void
  value: string
  edit: React.Dispatch<React.SetStateAction<string>>
}) {
  const [busy, setBusy] = useState(false)
  const [message, show] = useState('')
  const [language, choose] = useState(navigator.language || 'en-US')
  const windows = /\bWindows NT\b/.test(navigator.userAgent)
  const native = useRef<string | undefined>(undefined)
  const active = useRef<Engine | undefined>(undefined)
  const timeout = useRef<number | undefined>(undefined)
  const generation = useRef(0)
  function cancel() {
    ++generation.current
    window.clearTimeout(timeout.current)
    const running = active.current
    active.current = undefined
    const session = native.current
    native.current = undefined
    if (session) void invoke('stop_dictation', { session }).catch(() => {})
    try {
      running?.abort()
    } catch {
      /* The native engine has already stopped. */
    }
  }
  function stop(text: string) {
    cancel()
    setBusy(false)
    show(text)
  }
  useEffect(() => {
    function hidden() {
      if (document.hidden) stop('Stopped while hidden.')
    }
    document.addEventListener('visibilitychange', hidden)
    return () => {
      document.removeEventListener('visibilitychange', hidden)
      cancel()
    }
  }, [])
  function review(text: string) {
    if (text.length + value.length + (value ? 1 : 0) > 8000) {
      stop('Recording too long. Split it into shorter phrases.')
      return
    }
    edit((previous) => [previous, text].filter(Boolean).join(' '))
    stop('Check the transcript before adding it.')
  }
  async function startWindows() {
    if (!windows || busy || document.hidden) return
    const lang = speechLanguage(language)
    if (!lang) {
      show('Enter a language code such as en-US or fr-CA.')
      return
    }
    const seq = ++generation.current
    const session = crypto.randomUUID()
    native.current = session
    setBusy(true)
    show('Confirm microphone access, then speak one phrase. Listening ends after 30 seconds.')
    timeout.current = window.setTimeout(() => stop('Voice input timed out.'), 30000)
    try {
      const result = await invoke<string | null>('windows_dictation', {
        session,
        language: lang,
      })
      if (seq !== generation.current) return
      native.current = undefined
      if (document.hidden || !result?.trim()) stop('Stopped without a transcript.')
      else review(result.trim())
    } catch (error) {
      if (seq === generation.current) {
        native.current = undefined
        const guidance = typeof error === 'string' && (
          error === 'No supported Windows desktop speech language is installed.' ||
          /^Choose an installed Windows speech language\. Available options include [a-zA-Z0-9, -]{2,340}\.$/.test(error)
        )
        stop(guidance ? error : 'Check the installed Microsoft desktop speech language and microphone permissions.')
      }
    }
  }
  async function start() {
    const Api = engine()
    if (!Api || busy || document.hidden) return
    setBusy(true)
    show('Checking local speech support…')
    const seq = ++generation.current
    timeout.current = window.setTimeout(() => stop('Voice input timed out.'), 30000)
    try {
      const lang = speechLanguage(language)
      if (!lang) {
        stop('Enter a language code such as en-US or fr-CA.')
        return
      }
      const state = await Api.available!({
        langs: [lang],
        processLocally: true,
      })
      if (seq !== generation.current) return
      if (state !== 'available') {
        stop(missing)
        return
      }
      const recognition = new Api()
      active.current = recognition
      recognition.processLocally = true
      if (recognition.processLocally !== true) {
        stop(missing)
        return
      }
      recognition.lang = lang
      recognition.continuous = false
      recognition.interimResults = false
      recognition.onresult = ({ results }) => {
        if (seq !== generation.current) return
        const text = Array.from(results)
          .filter((r) => r.isFinal)
          .map((r) => r[0].transcript)
          .join(' ')
          .trim()
        if (!text) return
        review(text)
      }
      recognition.onend = () => {
        if (seq === generation.current) stop('No speech captured.')
      }
      recognition.onerror = () => {
        if (seq === generation.current)
          stop('Could not record. Check local speech and microphone permissions.')
      }
      show('Listening on this device…')
      recognition.start()
    } catch {
      if (seq === generation.current) stop(missing)
    }
  }
  return (
    <div className="assistant-utility">
      <small>
        Dictate a short phrase using on-device recognition. No audio is saved by Harness.
      </small>
      {engine() || windows ? (
        <>
          <label>
            Installed speech language
            <input
              type="text"
              value={language}
              maxLength={40}
              placeholder="en-US"
              autoComplete="off"
              spellCheck={false}
              disabled={busy}
              onChange={(e) => {
                choose(e.target.value)
                show('')
              }}
            />
          </label>
          {busy ? (
            <button type="button" onClick={() => stop('Stopped.')}>
              Stop listening
            </button>
          ) : (
            <>
              {windows && (
                <button type="button" onClick={() => void startWindows()}>
                  Start Windows dictation
                </button>
              )}
              {engine() && (
                <button type="button" onClick={() => void start()}>
                  {windows ? 'Use on-device browser speech' : 'Start dictation'}
                </button>
              )}
            </>
          )}
        </>
      ) : (
        <small>{missing}</small>
      )}
      <textarea
        aria-label="Review transcript"
        maxLength={8000}
        rows={4}
        value={value}
        readOnly={busy}
        onChange={(e) => edit(e.target.value)}
      />
      {message && <small role="status">{message}</small>}
      <button type="button" disabled={busy || !value.trim()} onClick={() => insert(value.trim())}>
        Add to draft
      </button>
    </div>
  )
}
// Match the native destination policy before enabling script consent. Native
// validation and the separate origin confirmation remain authoritative.
function destination(address: string) {
  const value = address.trim()
  if (!value || /[^\x21-\x7e]|[\\?#@]/.test(value)) return
  try {
    const url = new URL(value)
    if (url.href !== value && url.href !== value + '/') return
    if (
      url.protocol === 'http:' &&
      ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname) &&
      Number(url.port) >= 1024 &&
      url.port !== '18765'
    )
      return 'local'
    if (
      url.protocol === 'https:' &&
      !url.port &&
      url.hostname.includes('.') &&
      !/(?:\.localhost|\.local|\.|\.\d+)$/.test(url.hostname)
    )
      return 'docs'
  } catch {
    return
  }
}
type PreviewSession = {
  session: string
  origin: string
  active: boolean
  width: number
  height: number
}
type PreviewAction = 'attach' | 'measure' | 'resize' | 'focus' | 'reload' | 'close'
function Browser() {
  const [address, set] = useState('')
  const [width, resize] = useState(1120)
  const [active, allow] = useState(false)
  const [busy, wait] = useState(false)
  const [note, show] = useState('')
  const windows = /\bWindows NT\b/.test(navigator.userAgent)
  const [page, attach] = useState<PreviewSession | null>(null)
  const kind = destination(address)
  const local = kind === 'local'
  async function control(action: PreviewAction) {
    if (!windows || (!page && action !== 'attach')) return
    wait(true)
    show('')
    try {
      const current = await invoke<PreviewSession | null>('browser_control', {
        action,
        session: action === 'attach' ? null : page?.session,
        width: action === 'resize' ? width : null,
      })
      attach(current)
      if (!current) {
        allow(false)
        show(action === 'close' ? 'Preview closed.' : 'No preview is open.')
      } else if (action === 'attach') {
        show('Preview opened. Resize to check another layout without reloading.')
      } else if (action === 'reload') show('Reload requested.')
    } catch {
      attach(null)
      allow(false)
      show('The preview changed or is unavailable. Reconnect before trying again.')
    } finally {
      wait(false)
    }
  }
  async function open() {
    if (!kind || busy) return
    wait(true)
    show('')
    try {
      await invoke('open_browser', {
        address: address.trim(),
        width,
        active: active && local,
      })
      if (windows) await control('attach')
      else show('Preview opened. Close that window to start a new preview.')
    } catch (e) {
      show(typeof e === 'string' && e.length < 200 ? e : 'Could not open the preview.')
    } finally {
      wait(false)
    }
  }
  return (
    <div className="assistant-utility">
      {page ? (
        <>
          <strong>{page.origin}</strong>
          <small role="status">
            {page.width} × {page.height} logical px at last measurement ·{' '}
            {page.active ? 'Local scripts enabled' : 'Scripts disabled'}
          </small>
        </>
      ) : (
        <>
          <small>
            Open HTTPS documentation or an existing local web server in a separate window. Links
            stay on the same origin. Pages may load external resources.
          </small>
          <input
            type="url"
            placeholder="http://127.0.0.1:3000/"
            aria-label="Page address"
            value={address}
            autoComplete="off"
            spellCheck={false}
            maxLength={2048}
            disabled={busy}
            onChange={(e) => {
              set(e.target.value)
              allow(false)
              show('')
            }}
          />
        </>
      )}
      <select
        value={width}
        disabled={busy}
        aria-label="Preview width"
        onChange={(e) => resize(Number(e.target.value))}
      >
        <option value={390}>Narrow · 390 px</option>
        <option value={768}>Medium · 768 px</option>
        <option value={1120}>Wide · 1120 px</option>
      </select>
      {page ? (
        <div className="utility-switch">
          <button type="button" disabled={busy} onClick={() => void control('resize')}>
            Apply width
          </button>
          <button type="button" disabled={busy} onClick={() => void control('measure')}>
            Measure
          </button>
          <button type="button" disabled={busy} onClick={() => void control('focus')}>
            Show preview
          </button>
          <button type="button" disabled={busy} onClick={() => void control('reload')}>
            Reload
          </button>
          <button type="button" disabled={busy} onClick={() => void control('close')}>
            Close preview
          </button>
        </div>
      ) : (
        <>
          {local && (
            <label>
              <input
                type="checkbox"
                checked={active}
                disabled={busy}
                onChange={(e) => allow(e.target.checked)}
              />
              Enable scripts for this local preview
            </label>
          )}
          {address.trim() && !kind && (
            <small role="status">
              Use a plain HTTPS documentation page or local HTTP address with an allowed port.
              Remove credentials, query strings and fragments.
            </small>
          )}
          <button type="button" disabled={busy || !kind} onClick={() => void open()}>
            {busy ? 'Opening…' : 'Open preview'}
          </button>
          {windows && (
            <button type="button" disabled={busy} onClick={() => void control('attach')}>
              Reconnect to preview
            </button>
          )}
        </>
      )}
      {note && <small role="status">{note}</small>}
    </div>
  )
}
export function ComposerUtilities({ insert }: { insert: (text: string) => void }) {
  const [value, edit] = useState('')
  const [voice, toggle] = useState(false)
  return (
    <section className="assistant-utility">
      <div className="utility-switch">
        <button type="button" aria-pressed={!voice} onClick={() => toggle(false)}>
          Browser
        </button>
        <button type="button" aria-pressed={voice} onClick={() => toggle(true)}>
          Voice input
        </button>
      </div>
      {!voice ? <Browser /> : <Dictation insert={insert} value={value} edit={edit} />}
    </section>
  )
}
