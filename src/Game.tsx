import { invoke } from '@tauri-apps/api/core'
import { useState } from 'react'
import { Pin, PinOff, Download, Play, Square } from 'lucide-react'
import { errorText, formatTime, type RecordRow, type Chip, uuid, keep, remember } from './model'
import { bytes } from './Storage'
import type { Context } from './App'
import { Tool } from './ui'

const defaults = {
  scene: '',
  action: '',
  width: 960,
  height: 540,
  frames: 60,
  second: true,
  record: true,
  live: false,
  performance: false,
  minFps: 30,
  multiplayer: false,
}
type Request = typeof defaults
type Capture = RecordRow & {
  run?: string
  request: Request
  status: string
  reason?: string
  progress?: string
  report?: {
    fingerprint: string
    timingSource?: string
    seats: Seat[]
    benchmark?: { deferred: boolean; reason?: string }
  }
}
type Seat = {
  seat: string
  resolution: number[]
  process: number
  packets: number
  engine: string
  renderer: string
  gpu: string
  performance: boolean
  contended?: boolean
  load?: unknown
  artifacts: string[]
  metrics: {
    timing: { meanFps: number; p95Micros: number }
    motion?: { frames: number; changed: number }
    audio?: { peak: number; onsetMs: number }
    assertions: { failures: string[]; checks: Record<string, number> }
  }
}
export function Artifact({ ctx, id }: { ctx: Context; id: string }) {
  const a = ctx.state.artifacts.find((v) => v.id === id && v.project === ctx.project.id)
  if (!a) return <p className="warning">Missing evidence · {id.slice(0, 8)}</p>
  if (a.expired) return <p>Expired · {String(a.label)}</p>
  const project = ctx.project.id
  const chip: Chip = {
    type: 'attachment',
    id,
    label: String(a.label),
    project,
    digest: String(a.digest),
    mime: String(a.mime),
  }
  return (
    <div className="row file-entry">
      <button title={chip.label} onClick={() => ctx.inspect(chip)}>
        <span>
          {chip.label}
          <small>
            {bytes(Number(a.size))} · {String(a.category)}
          </small>
        </span>
      </button>
      <Tool
        label={a.pinned ? 'Unpin' : 'Pin evidence'}
        onClick={() =>
          invoke('storage', {
            request: { op: 'pin', scope: project, item: id, pinned: !a.pinned },
          }).catch((e) => ctx.report(errorText(e)))
        }
      >
        {a.pinned ? <PinOff /> : <Pin />}
      </Tool>
      <Tool
        label="Save a copy"
        onClick={() => invoke('save_artifact', { project, id }).catch((e) => ctx.report(errorText(e)))}
      >
        <Download />
      </Tool>
    </div>
  )
}
export function Game({ ctx, gallery = false }: { ctx: Context; gallery?: boolean }) {
  const { project, state } = ctx
  const pid = project.id
  const key = 'capture.' + pid
  const [request, set] = useState<Request>(() => ({ ...remember(key, defaults), live: false }))
  const [pending, wait] = useState(false)
  const [error, fail] = useState('')
  const rows = state.captures.filter((v) => v.project === pid).reverse() as Capture[]
  const active = rows.some((v) => ['running', 'stopping'].includes(v.status))
  function update(part: Partial<Request>) {
    set((v) => {
      const next = { ...v, ...part }
      keep(key, { ...next, live: false })
      return next
    })
  }
  async function start(previous?: string) {
    fail('')
    wait(true)
    try {
      if (previous) await invoke('retry_timing', { project: pid, id: uuid(), previous })
      else await invoke('playtest', { project: pid, id: uuid(), request })
    } catch (e) {
      fail(errorText(e))
    } finally {
      wait(false)
    }
  }
  return (
    <>
      {!gallery && (
        <>
          <p>
            Runs in a disposable project copy. Background rendering leaves your desktop available. Input
            is delivered only to the scene.
          </p>
          {project.kind !== 'Godot' ? (
            <p>Open a folder containing project.godot to run the engine.</p>
          ) : !project.trusted ? (
            <button onClick={() => ctx.panel('projects')}>Review project trust</button>
          ) : (
            <fieldset disabled={pending || active} className="stack">
              <label>
                Scene
                <input
                  value={request.scene}
                  placeholder="Default main scene"
                  onChange={(e) => update({ scene: e.target.value })}
                />
              </label>
              <label>
                Godot input action
                <input
                  value={request.action}
                  placeholder="Optional, e.g. ui_accept"
                  onChange={(e) => update({ action: e.target.value })}
                />
              </label>
              <div className="columns">
                <label>
                  Resolution
                  <select
                    value={request.width}
                    onChange={(e) => {
                      const width = Number(e.target.value)
                      update({ width, height: (width * 9) / 16 })
                    }}
                  >
                    {[640, 960, 1280, 1920, 2560].map((w) => (
                      <option key={w} value={w}>
                        {w} × {(w * 9) / 16}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  Frames
                  <input
                    type="number"
                    min={48}
                    max={600}
                    value={request.frames}
                    onChange={(e) => update({ frames: Number(e.target.value) })}
                  />
                </label>
              </div>
              <div className="columns">
                {(
                  [
                    ['second', 'Second resolution'],
                    ['record', 'Video and audio'],
                    ['multiplayer', 'Host and guest'],
                    ['performance', 'Separate timing run'],
                    ['live', 'Show game windows'],
                  ] as const
                ).map(([k, title]) => (
                  <label key={k}>
                    <input
                      type="checkbox"
                      checked={request[k]}
                      onChange={(e) => update({ [k]: e.target.checked })}
                    />
                    {title}
                  </label>
                ))}
              </div>
              {request.performance && (
                <label>
                  Minimum FPS
                  <input
                    type="number"
                    value={request.minFps}
                    min={10}
                    max={240}
                    onChange={(e) => update({ minFps: Number(e.target.value) })}
                  />
                </label>
              )}
              {request.live && (
                <p>Live view can take focus. Recording runs at a fixed simulation rate.</p>
              )}
              <button className="primary" onClick={() => start()}>
                <Play />
                {active || pending ? 'Testing…' : 'Run scene'}
              </button>
            </fieldset>
          )}
        </>
      )}
      {error && (
        <p className="warning" role="alert">
          {error}
        </p>
      )}
      {gallery && <button onClick={() => ctx.panel('game')}>Run a scene</button>}
      <h3>Captures</h3>
      {!rows.length && <p>Your game captures will appear here.</p>}
      {rows.map((row, i) => (
        <details key={row.id} open={i === 0}>
          <summary>
            <span>
              {row.request.scene || 'Main scene'} · {row.status}
            </span>
            <small>{formatTime(row.at!)}</small>
          </summary>
          {row.status === 'running' && (
            <button
              onClick={() =>
                invoke('stop_playtest', { project: pid, id: row.id }).catch((e) => fail(errorText(e)))
              }
            >
              <Square />
              Stop
            </button>
          )}
          {row.progress && <p role="status">{row.progress}</p>}
          {row.report?.benchmark?.deferred && (
            <>
              <p className="warning">Timing deferred. {row.report.benchmark.reason}.</p>
              {row.run ? (
                <p>The verification task can retry timing when the computer is idle.</p>
              ) : row.request.live ? (
                <p>Start a new capture when idle.</p>
              ) : (
                <button disabled={pending || active || !project.trusted} onClick={() => start(row.id)}>
                  Retry timing only
                </button>
              )}
            </>
          )}
          {row.report?.timingSource && (
            <p>
              Reused verified media from {row.report.timingSource.slice(0, 10)}. Recorded a separate
              timing attempt.
            </p>
          )}
          {row.reason && <p className="warning">{row.reason}</p>}
          {row.status === 'captured' && (
            <button
              onClick={() =>
                invoke('storage', { request: { op: 'discard', scope: pid, item: row.id } }).catch((e) =>
                  fail(errorText(e)),
                )
              }
            >
              Release unpinned files for cleanup
            </button>
          )}
          {row.report && (
            <>
              <code>Dependencies {row.report.fingerprint}</code>
              {row.report.seats.map((seat) => (
                <details key={seat.process}>
                  <summary>
                    {seat.seat} · {seat.resolution.join(' × ')} {seat.performance ? ' · Timing' : ''}
                  </summary>
                  <p>
                    {seat.engine} · {seat.renderer} · {seat.gpu} · PID {seat.process}
                  </p>
                  {seat.performance && seat.contended && (
                    <p className="warning">Timing excluded due to resource contention.</p>
                  )}
                  {seat.performance && !seat.contended && (
                    <p>
                      {seat.metrics.timing.meanFps.toFixed(1)} FPS · p95{' '}
                      {(seat.metrics.timing.p95Micros / 1000).toFixed(1)} ms
                    </p>
                  )}
                  {seat.metrics.motion && (
                    <p>
                      {seat.metrics.motion.frames} decoded frames · {seat.metrics.motion.changed} visible
                      changes
                    </p>
                  )}
                  {seat.metrics.audio && (
                    <p>
                      Audio peak {seat.metrics.audio.peak} · onset{' '}
                      {seat.metrics.audio.onsetMs ?? 'unknown'} ms
                    </p>
                  )}
                  {seat.packets > 0 && <p>{seat.packets} packets received</p>}
                  {seat.metrics.assertions.failures.map((f) => (
                    <p className="warning" key={f}>
                      {f}
                    </p>
                  ))}
                  <details>
                    <summary>Measurements</summary>
                    <pre>{JSON.stringify({ ...seat.metrics, load: seat.load }, null, 2)}</pre>
                  </details>
                  {seat.artifacts.map((id) => (
                    <Artifact key={id} ctx={ctx} id={id} />
                  ))}
                </details>
              ))}
            </>
          )}
        </details>
      ))}
    </>
  )
}
