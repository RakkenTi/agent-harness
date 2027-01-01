import { useState } from 'react'
import { Camera, Download, Play, Square, Video } from 'lucide-react'
import { errorText, registered, type LiveProps } from './session'

type Capture = {
  ticket: string
  mime: 'image/jpeg' | 'image/png' | 'video/mp4'
  data: string
  size: number
}
type Log = { text: string; truncated: boolean }
const keys = ['Space', 'W', 'A', 'S', 'D', 'F', 'E', 'Q', 'R', 'Up', 'Down', 'Left', 'Right']

export function PlayControls({ call, session, refresh }: LiveProps) {
  const [pending, wait] = useState(false)
  const [error, warn] = useState('')
  const [note, set] = useState('')
  const [log, show] = useState<Log>()
  const [frame, store] = useState<Capture>()
  const [input, choose] = useState('key')
  const [key, select] = useState('Space')
  const [position, edit] = useState(['0', '0', '0'])
  const [duration, adjust] = useState(3)
  const playing = session.selected?.mode === 'Play'
  const editMode = session.selected?.mode === 'Edit'
  const has = (name: string) => registered(session, name)
  async function run(operation: string, fields: Record<string, unknown> = {}) {
    if (pending) return
    wait(true)
    warn('')
    set('')
    try {
      const result = await call('studio.' + operation, fields)
      if (operation === 'frame' || operation === 'clip') store(result as Capture)
      else if (operation === 'state' || operation === 'console') show(result as Log)
      else if (operation === 'saveCapture')
        set((result as { saved: boolean }).saved ? 'Saved a new copy.' : 'Save cancelled.')
      else if (operation === 'start' || operation === 'stop') {
        set('Studio accepted the request. Refresh the connection if the mode is still changing.')
        await refresh()
      } else set('Studio accepted the input. Check the viewport or console to verify the result.')
    } catch (e) {
      warn(errorText(e))
    } finally {
      wait(false)
    }
  }
  const control =
    input === 'key'
      ? 'user_keyboard_input'
      : input === 'move'
        ? 'character_navigation'
        : 'user_mouse_input'
  const valid =
    input === 'key' ||
    position
      .slice(0, input === 'move' ? 3 : 2)
      .every((v) => v.trim() !== '' && Number.isFinite(Number(v)))
  const src = frame ? 'data:' + frame.mime + ';base64,' + frame.data : ''
  return (
    <div className="rb-section">
      <header className="rb-title">
        <div>
          <h3>Play and debug</h3>
          <p className="rb-note">
            Use an unpublished copy with live service access off. Play runs its scripts.
          </p>
        </div>
        <button
          className="primary"
          disabled={pending || (!playing && !editMode) || !has('start_stop_play')}
          onClick={() => void run(playing ? 'stop' : 'start')}
        >
          {playing ? <Square size={16} /> : <Play size={16} />}
          {playing ? 'Stop playtest' : 'Start playtest'}
        </button>
      </header>
      <div className="rb-actions">
        <button disabled={pending || !has('get_studio_state')} onClick={() => void run('state')}>
          Studio state
        </button>
        <button
          disabled={pending || !has('get_console_output')}
          onClick={() => void run('console')}
        >
          Read Output
        </button>
        <button disabled={pending} onClick={() => void refresh()}>
          Refresh mode
        </button>
        {log && <button onClick={() => show(undefined)}>Clear preview</button>}
      </div>
      {log && (
        <div>
          <pre tabIndex={0} className="rb-code">
            {log.text || 'No output.'}
          </pre>
          <small>
            Local preview of untrusted Studio output.{' '}
            {log.truncated && 'Only the last 32,000 characters are shown.'}
          </small>
        </div>
      )}
      <fieldset disabled={pending || !playing}>
        <legend>Player input</legend>
        <div className="rb-grid">
          <label>
            Action
            <select value={input} onChange={(e) => choose(e.target.value)}>
              <option value="key">Press a key</option>
              <option value="move">Move to world position</option>
              <option value="click">Click in viewport</option>
            </select>
          </label>
          {input === 'key' ? (
            <label>
              Gameplay key
              <select value={key} onChange={(e) => select(e.target.value)}>
                {keys.map((k) => (
                  <option key={k}>{k}</option>
                ))}
              </select>
            </label>
          ) : (
            ['X', 'Y', 'Z'].slice(0, input === 'move' ? 3 : 2).map((n, i) => (
              <label key={n}>
                {n} {input === 'move' ? 'studs' : 'pixels'}
                <input
                  type="number"
                  value={position[i]}
                  onChange={(e) => edit(position.map((v, j) => (i === j ? e.target.value : v)))}
                />
              </label>
            ))
          )}
        </div>
        <div className="rb-actions">
          <button
            disabled={!has(control) || !valid}
            onClick={() =>
              void run(
                input,
                input === 'key'
                  ? { key }
                  : { x: Number(position[0]), y: Number(position[1]), z: Number(position[2]) },
              )
            }
          >
            Review input
          </button>
          <small>
            {!playing
              ? 'Available during a client playtest.'
              : !has(control)
                ? 'This Studio session does not expose the selected input.'
                : 'Targets the selected game client only.'}
          </small>
        </div>
      </fieldset>
      <fieldset disabled={pending}>
        <legend>Viewport captures</legend>
        <div className="rb-actions">
          <button
            disabled={!has('screen_capture') || (!editMode && !playing)}
            onClick={() => void run('frame', { model: playing ? 'Client' : 'Edit' })}
          >
            <Camera size={17} /> Screenshot
          </button>
          <select
            aria-label="Clip duration"
            disabled={!playing || !has('video_capture')}
            value={duration}
            onChange={(e) => adjust(Number(e.target.value))}
          >
            {[1, 2, 3, 5, 8].map((v) => (
              <option key={v} value={v}>
                {v} {v === 1 ? 'second' : 'seconds'}
              </option>
            ))}
          </select>
          <button
            disabled={!playing || !has('video_capture')}
            onClick={() => void run('clip', { model: 'Client', seconds: duration })}
          >
            <Video size={17} /> Record client
          </button>
          {frame && (
            <button onClick={() => void run('saveCapture', { ticket: frame.ticket })}>
              <Download size={17} /> Save a copy…
            </button>
          )}
        </div>
        <small>
          Clips include game audio. Studio keeps recordings locally. Save a copy within ten minutes
          before taking another capture.
        </small>
        {frame && (
          <figure className="rb-capture">
            {frame.mime === 'video/mp4' ? (
              <video controls preload="metadata" src={src} aria-label="Local playtest clip" />
            ) : (
              <img src={src} alt="Selected Studio viewport" />
            )}
            <figcaption>
              {frame.mime} · {(frame.size / 1048576).toFixed(2)} MiB
            </figcaption>
          </figure>
        )}
      </fieldset>
      {error && (
        <p className="rb-error" role="alert">
          {error}
        </p>
      )}
      {(pending || note) && (
        <p className="rb-note" role="status">
          {pending ? 'Waiting for Studio…' : note}
        </p>
      )}
    </div>
  )
}
