import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { audioFeedback, readVoiceSnapshot, type ReviewNote, type VoiceChoice } from './creativeFeedback'

type Cue = { voice: string | null; seconds: number | null; text: string }
type Reply =
  | { status: 'cancelled' | 'draft' }
  | {
      status: 'saved'
      audio: string
      reported: number | null
      sha256: string
    }
type Take = {
  cue: Cue
  estimate: number
  reported: number | null
  sha256: string
  url: string
  decision?: string
  comment?: string
  atMs?: number
  lastNote?: string
}

export function AudioCues({ stage, full, disabled }: {
  stage: (note: ReviewNote) => void
  full: boolean
  disabled?: boolean
}) {
  const [speech, setSpeech] = useState(false)
  const [voice, setVoice] = useState('')
  const [catalog, setCatalog] = useState<VoiceChoice[]>([])
  const [balance, setBalance] = useState<number>()
  const [duration, setDuration] = useState('2')
  const [script, edit] = useState('')
  const [message, report] = useState('')
  const [busy, working] = useState(false)
  const [takes, save] = useState<Take[]>([])
  const [selected, select] = useState(0)
  const alive = useRef(true)
  const active = useRef(false)
  const urls = useRef<string[]>([])
  const input = useRef<HTMLTextAreaElement>(null)
  const player = useRef<HTMLAudioElement>(null)
  const take = takes[selected]
  function pause() {
    if (player.current && !player.current.paused) player.current.pause()
  }
  useEffect(() => {
    alive.current = true
    const hidden = () => { if (document.hidden) pause() }
    document.addEventListener('visibilitychange', hidden)
    window.addEventListener('pagehide', pause)
    return () => {
      alive.current = false
      document.removeEventListener('visibilitychange', hidden)
      window.removeEventListener('pagehide', pause)
      pause()
      urls.current.forEach((url) => URL.revokeObjectURL(url))
    }
  }, [])
  const text = script.trim()
  const seconds = Number(duration)
  const complete =
    text &&
    (speech
      ? /^(?!sk[-_])[a-zA-Z0-9_-]{1,96}$/i.test(voice) && text.length <= 4000
      : seconds >= 0.5 && seconds <= 30 && Number.isInteger(seconds * 10) && text.length <= 450)
  const estimate = speech ? text.length : Math.round(seconds * 40)
  const cue: Cue = { voice: speech ? voice : null, seconds: speech ? null : seconds, text }
  const matches = take && JSON.stringify(take.cue) === JSON.stringify(cue)
  async function importSnapshot(file: File) {
    try {
      if (file.size > 4 * 1024 * 1024) throw Error()
      const data = readVoiceSnapshot(new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer()))
      if (typeof data !== 'number') {
        setCatalog(data)
        setVoice('')
        setSpeech(true)
        report('Voice list loaded. Choose a voice before preparing dialogue.')
      } else {
        setBalance(data)
        report('Balance snapshot loaded. A fresh account check is required for generation.')
      }
    } catch {
      report('Choose a voice list or balance snapshot up to 1 MiB, or a Voice session up to 4 MiB.')
    }
  }
  async function prepare() {
    if (disabled || active.current || !complete) return
    if (takes.length === 8 && takes[7].comment?.trim()) {
      report('Stage or clear the feedback on the oldest take first. Only eight takes fit in this panel.')
      return
    }
    active.current = true
    working(true)
    pause()
    report('Choose a local folder and review the cue. Close the voice window to return here.')
    try {
      const result = await invoke<Reply>('audio_take', { cue })
      if (!alive.current) return
      if (result.status !== 'saved') {
        report(
          result.status === 'draft'
            ? 'Cue saved locally. No take was returned.'
            : 'Cancelled before saving a cue.',
        )
        return
      }
      const bytes = Uint8Array.from(atob(result.audio), (c) => c.charCodeAt(0))
      const url = URL.createObjectURL(new Blob([bytes], { type: 'audio/mpeg' }))
      urls.current.push(url)
      if (urls.current.length > 8) URL.revokeObjectURL(urls.current.shift()!)
      save((previous) =>
        [{ cue, url, reported: result.reported, sha256: result.sha256, estimate }, ...previous].slice(0, 8),
      )
      select(0)
      report(
        'Take saved beside your cue. Review playback below. The eight most recent takes stay here until you close this panel.',
      )
    } catch (error) {
      if (alive.current) report(String(error))
    } finally {
      active.current = false
      if (alive.current) working(false)
    }
  }
  function update(changes: Partial<Take>) {
    save((previous) => previous.map((item, index) => (index === selected ? { ...item, ...changes } : item)))
  }
  function decide(decision: string) {
    if (!take || full || busy) return
    let item: ReviewNote
    try {
      item = audioFeedback(take.sha256, decision, take.comment ?? '', take.atMs)
    } catch {
      report('Check the timestamp or remove sensitive values, links and paths from your feedback.')
      return
    }
    if (take.lastNote === item.data) {
      report('This note is already staged.')
      return
    }
    stage(item)
    update({ decision, lastNote: item.data, comment: '', atMs: undefined })
    report('Added a local review note. Select it below to include it in the draft.')
  }
  return (
    <details
      className="audio-cues"
      onToggle={(e) => {
        if (!e.currentTarget.open) pause()
      }}
    >
      <summary>Voice and sound effects</summary>
      <small>
        Only this cue goes to the local tool. No chat context or keys. Generation requires a separate
        confirmation in the voice window.
      </small>
      <fieldset disabled={busy}>
        <select
          aria-label="Audio type"
          value={speech ? 'voice' : 'sfx'}
          onChange={(e) => setSpeech(e.target.value === 'voice')}
        >
          <option value="sfx">Sound effect</option>
          <option value="voice">Dialogue</option>
        </select>
        {speech && !!catalog.length && (
          <select aria-label="Character or voice" value={catalog.some(v => v.voice_id === voice) ? voice : ''}
            onChange={(e) => setVoice(e.target.value)}>
            <option value="">Choose a character or voice</option>
            {catalog.map(v => <option key={v.voice_id} value={v.voice_id}>{v.name}</option>)}
          </select>
        )}
        {speech ? (
          <input
            placeholder="Voice ID"
            aria-label="Voice ID"
            maxLength={96}
            value={voice}
            onChange={(e) => setVoice(e.target.value)}
          />
        ) : (
          <label>
            Seconds{' '}
            <input
              aria-label="Seconds"
              type="number"
              min=".5"
              max="30"
              step=".1"
              value={duration}
              onChange={(e) => setDuration(e.target.value)}
            />
          </label>
        )}
        <textarea
          aria-label="Audio cue"
          ref={input}
          rows={3}
          maxLength={speech ? 4000 : 450}
          value={script}
          placeholder={speech ? 'Enter one line of dialogue' : 'Describe a sound effect'}
          onChange={(e) => edit(e.target.value)}
        />
        <small>
          {text.length} / {speech ? 4000 : 450} characters
          {complete ? ' · Estimated ' + estimate + ' credits at standard rates' : ''}
          {balance !== undefined ? ' · ' + balance + ' remaining at last import' : ''}
        </small>
        <small>
          Estimate only. Check the actual rate and available credits before confirming a paid take.
        </small>
        <details>
          <summary>Import voices or balance</summary>
          <small>Choose an offline Voice session for character assignments, or a snapshot from the voice tool. Scripts stay out.</small>
          <input
            type="file"
            accept=".json"
            aria-label="Voice or balance snapshot"
            onChange={(e) => {
              const file = e.target.files?.[0]
              if (file) void importSnapshot(file)
              e.target.value = ''
            }}
          />
        </details>
        {disabled && <small>To prepare a new take, check Manage bundled tools. You can still edit this cue and review existing takes.</small>}
        <button type="button" className="primary" disabled={disabled || !complete} onClick={prepare}>
          {busy ? 'Reviewing cue…' : matches ? 'Review another take' : 'Prepare and review cue'}
        </button>
      </fieldset>
      {message && <small role="status">{message}</small>}
      {take && (
        <div>
          <select
            aria-label="Recent audio takes"
            disabled={busy}
            value={selected}
            onChange={(e) => {
              pause()
              select(+e.target.value)
              report('')
            }}
          >
            {takes.map((v, i) => (
              <option key={v.url} value={i}>
                Take {takes.length - i} · {v.cue.voice ? 'Dialogue' : v.cue.seconds + ' s'} ·{' '}
                {v.sha256.slice(0, 8)} {v.decision}
              </option>
            ))}
          </select>
          <small>{take.cue.text}</small>
          <audio
            ref={player}
            key={take.url}
            src={take.url}
            controls
            preload="metadata"
            aria-label="Review take"
          />
          <small>
            Estimated {take.estimate} · Reported {take.reported ?? 'unknown'} credits
          </small>
          <input
            placeholder="Optional feedback"
            aria-label="Audio feedback"
            maxLength={500}
            disabled={busy}
            value={take.comment ?? ''}
            onChange={(e) => update({ comment: e.target.value })}
          />
          <button type="button" disabled={busy} onClick={() => {
            pause()
            update({ atMs: take.atMs === undefined ? Math.round((player.current?.currentTime ?? 0) * 1000) : undefined })
          }}>
            {take.atMs === undefined ? 'Pin feedback at playhead' : 'Remove pin at ' + take.atMs / 1000 + ' s'}
          </button>
          <div className="feedback-actions">
            <button disabled={busy || full} type="button" onClick={() => decide('Accept')}>
              Accept take
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => {
                setSpeech(!!take.cue.voice)
                setVoice(take.cue.voice ?? '')
                setDuration(String(take.cue.seconds ?? 2))
                edit(take.cue.text)
                input.current?.focus()
              }}
            >
              Adjust cue
            </button>
            <button disabled={busy || full} type="button" onClick={() => decide('Request changes')}>
              Request changes
            </button>
          </div>
        </div>
      )}
    </details>
  )
}
