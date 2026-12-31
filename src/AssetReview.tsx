import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { MapPin, MessageSquarePlus, Pause, Waves } from 'lucide-react'
import type { Context } from './App'
import { errorText, keep, remember, type RecordRow } from './model'
import {
  annotation,
  candidates,
  clock,
  feedback,
  fingerprint,
  mimeOf,
  position,
  readNote,
  validHash,
  waveform,
  type Anchor,
  type AssetNote,
  type AssetSource,
  type Point,
} from './assetReviewData'
import './assetReview.css'

type Props = { ctx: Context; source: AssetSource; before?: AssetSource; close?: () => void }

export function AssetReview(props: Props) {
  const { ctx, source, before } = props
  if (
    ctx.project.id !== ctx.scope.project ||
    ctx.project.denied?.includes('read') ||
    ctx.state?.settings?.some((s) => s.id === 'global' && s.denied?.includes('read'))
  )
    return <p>Open this project with read access to review the media.</p>
  if (!mimeOf(source.url) || (before && !mimeOf(before.url)))
    return <p role="alert">Unsupported local media.</p>
  const key = JSON.stringify([
    ctx.project.id,
    ctx.project.permission,
    ctx.scope.chat,
    source.name,
    source.origin,
    source.digest,
    before?.digest,
  ])
  return <Session key={key} {...props} />
}

function Session({ ctx, source, before, close }: Props) {
  const project = ctx.project.id
  const [hash, setHash] = useState<{ url: string; digest: string }>()
  const [error, fail] = useState('')
  const [choice, choose] = useState('')
  const [loaded, load] = useState<AssetSource>()
  const [saved, save] = useState<RecordRow[]>([])
  // Only identifiers belong in UI preferences. Note text stays in the native journal.
  const preference = 'media-exclusions.' + project
  const [excluded, exclude] = useState<string[]>(() => {
    const ids = remember<unknown>(preference, [])
    return Array.isArray(ids) ? ids.filter((id) => typeof id === 'string') : []
  })
  function toggle(id: string) {
    const next = excluded.includes(id) ? excluded.filter((v) => v !== id) : [...excluded, id]
    exclude(next)
    try {
      keep(preference, next)
    } catch {
      fail('The selection applies only to this view. Your saved notes are unchanged.')
    }
  }
  const [review, show] = useState(false)
  const main = {
    ...source,
    digest: validHash(source.digest)
      ? source.digest
      : hash?.url === source.url
        ? hash.digest
        : undefined,
  }
  const options = candidates(ctx.state?.artifacts ?? [], project, main)
  const candidate = options.find((v) => v.id === choice)
  useEffect(() => {
    if (validHash(source.digest)) return
    let active = true
    fingerprint(source.url)
      .then((digest) => {
        if (active) setHash({ url: source.url, digest })
      })
      .catch(() => {
        if (active) fail('Cannot identify this media version. Notes are disabled.')
      })
    return () => {
      active = false
    }
  }, [source.url, source.digest])
  useEffect(() => {
    let active = true
    load(undefined)
    if (!candidate) return
    fail('')
    invoke<string>('media', { project, chip: candidate })
      .then((url) => {
        if (!active) return
        if (mimeOf(url) !== candidate.mime) throw Error('The comparison format changed.')
        load({
          url,
          digest: candidate.digest,
          name: candidate.label,
          origin: 'Attachment ' + candidate.id,
        })
      })
      .catch((e) => {
        if (active) fail(errorText(e))
      })
    return () => {
      active = false
    }
  }, [project, choice, candidate?.id, candidate?.digest, candidate?.mime, candidate?.label])
  const peer =
    choice === ''
      ? before
      : loaded && candidate && loaded.digest === candidate.digest
        ? loaded
        : undefined
  const rows = [
    ...new Map([...saved, ...(ctx.state?.comments ?? [])].map((row) => [row.id, row])).values(),
  ]
  const versions = peer ? [peer, main] : [main]
  const groups = versions.map((v) => ({
    source: v,
    notes: v.digest ? rows.flatMap((row) => readNote(row, project, v.digest!)) : [],
  }))
  const selected = new Set<string>()
  const batch = feedback(
    groups.map((g) => ({
      ...g,
      notes: g.notes.filter((n) => {
        if (excluded.includes(n.id) || selected.has(n.id)) return false
        selected.add(n.id)
        return true
      }),
    })),
  )
  return (
    <section className="asset-review" aria-label="Media review">
      {(before || options.length > 0) && (
        <label className="asset-select">
          Compare with
          <select
            value={choice}
            onChange={(e) => {
              choose(e.target.value)
              fail('')
              show(false)
            }}
          >
            {before && <option value="">Before</option>}
            <option value={before ? 'solo' : ''}>No comparison</option>
            {options.map((v) => (
              <option value={v.id} key={v.id}>
                {v.label} · {v.digest?.slice(0, 10)}
              </option>
            ))}
          </select>
        </label>
      )}
      {choice && choice !== 'solo' && !peer && !error && (
        <small role="status">
          {candidate ? 'Loading comparison…' : 'Comparison no longer available.'}
        </small>
      )}
      {error && (
        <p role="alert" className="warning">
          {error}
        </p>
      )}
      <AssetPair
        versions={groups.map(({ source: v, notes }, i) => {
          const primary = i === groups.length - 1
          return {
            source: v,
            title:
              v.phase ?? (primary ? (before ? 'After' : 'Selected') : choice ? 'Comparison' : 'Before'),
            notes,
            excluded,
            toggle,
            persist: async (anchor, text) => {
              const receipt = (await ctx.act(annotation(v.digest!, anchor, text))) as {
                comment?: RecordRow
              }
              const row = receipt.comment
              if (!row || !readNote(row, project, v.digest!).length)
                throw Error('Save confirmation missing. Check the notes before retrying.')
              save((list) => [...list, row])
            },
          }
        })}
      />
      {groups.some((g) => g.notes.length > 0) && (
        <div className="asset-batch">
          <button disabled={!batch} aria-expanded={review} onClick={() => show(!review)}>
            <MessageSquarePlus aria-hidden="true" />
            {review ? 'Hide feedback' : 'Prepare feedback'} · {selected.size}
          </button>
          {review && batch && (
            <>
              <pre tabIndex={0}>{batch}</pre>
              <small>
                Review the selected notes in the current chat before sending. Media stays local.
              </small>
              <button
                className="primary"
                onClick={() => {
                  ctx.insert(batch)
                  close?.()
                }}
              >
                Add to chat draft
              </button>
            </>
          )}
        </div>
      )}
    </section>
  )
}

type VersionProps = {
  source: AssetSource
  title: string
  notes: AssetNote[]
  excluded?: string[]
  toggle?: (id: string) => void
  pending?: (draft: boolean) => void
  persist: (anchor: Anchor, text: string) => Promise<void>
}

export function AssetPair({ versions }: { versions: VersionProps[] }) {
  const [linked, link] = useState(true)
  const [first, second] = versions
  const images = second && versions.every((v) => mimeOf(v.source.url)?.startsWith('image/'))
  const timed = second && versions.every((v) => !mimeOf(v.source.url)?.startsWith('image/'))
  const players = useRef(new Map<string, (seconds: number) => void>())
  return (
    <>
      {images && <ImageComparison left={first} right={second} />}
      {timed && (
        <label className="asset-link">
          <input type="checkbox" checked={linked} onChange={(e) => link(e.target.checked)} />
          Link timeline seeks and saved notes · each clip stops at its end
        </label>
      )}
      <div className="asset-pair">
        {versions.map((v, i) => {
          const id = (i === versions.length - 1 ? 'main' : 'peer') + v.source.origin + v.source.digest
          return <Version key={id} {...v} id={id} players={players.current} sync={timed && linked} />
        })}
      </div>
    </>
  )
}

function ImageComparison({ left, right }: { left: VersionProps; right: VersionProps }) {
  const [open, show] = useState(false)
  const [percent, set] = useState(50)
  return (
    <div className="asset-wipe">
      <button type="button" aria-expanded={open} onClick={() => show(!open)}>
        {open ? 'Close image overlay' : 'Compare with slider'}
      </button>
      {open && (
        <>
          <div className="asset-split">
            <img alt={right.title + ' overlay'} src={right.source.url} />
            <img
              alt={left.title + ' overlay'}
              src={left.source.url}
              style={{ clipPath: 'inset(0 ' + (100 - percent) + '% 0 0)' }}
            />
            <span aria-hidden="true" style={{ left: percent + '%' }} />
          </div>
          <input
            type="range"
            aria-label="Image split"
            min={0}
            max={100}
            value={percent}
            aria-valuetext={
              left.title + ' ' + percent + '%, ' + right.title + ' ' + (100 - percent) + '%'
            }
            onChange={(e) => set(e.target.valueAsNumber)}
          />
          <small>
            {left.title} {percent}% · {right.title} {100 - percent}% · Fitted independently. Mark the
            original previews below.
          </small>
        </>
      )}
    </div>
  )
}

function Version({
  source,
  title,
  notes,
  excluded = [],
  toggle,
  persist,
  id,
  players,
  sync,
  pending,
}: VersionProps & {
  id: string
  players: Map<string, (seconds: number) => void>
  sync: boolean
}) {
  const type = mimeOf(source.url)!.split('/')[0]
  const media = useRef<HTMLMediaElement | null>(null)
  const [time, tick] = useState(0)
  const [pinned, pin] = useState<number>()
  const [dimensions, measure] = useState('')
  const [duration, length] = useState(0)
  const [point, mark] = useState<Point>()
  const [placing, place] = useState(false)
  const [open, edit] = useState(false)
  const [text, write] = useState('')
  const [busy, wait] = useState(false)
  const [error, fail] = useState('')
  const [failed, invalid] = useState(false)
  const label = title + ' · ' + source.name
  const timed = type !== 'image'
  const ready = (!timed || duration > 0) && !failed
  const anchor = { point, time: timed ? Math.round((pinned ?? time) * 1000) / 1000 : undefined }
  const pointVisible = !timed || pinned === undefined || Math.abs(time - pinned) < 0.001
  useEffect(() => {
    const el = media.current
    if (!el) return
    const pause = () => {
      if (!el.paused) el.pause()
    }
    const hidden = () => {
      if (document.hidden || el.closest('[hidden],details:not([open])')) pause()
    }
    const observer =
      typeof IntersectionObserver !== 'undefined'
        ? new IntersectionObserver(([entry]) => {
            if (!entry.isIntersecting) pause()
          })
        : null
    observer?.observe(el)
    document.addEventListener('visibilitychange', hidden)
    document.addEventListener('toggle', hidden, true)
    return () => {
      pause()
      observer?.disconnect()
      document.removeEventListener('visibilitychange', hidden)
      document.removeEventListener('toggle', hidden, true)
    }
  }, [])
  const player = {
    controls: true,
    preload: 'metadata',
    src: source.url,
    'aria-label': label,
    ref: (v: HTMLMediaElement | null) => {
      media.current = v
    },
    onError: () => invalid(true),
    onLoadedMetadata: () => {
      const d = media.current?.duration
      if (d && Number.isFinite(d)) length(d)
      const video = media.current
      if (video instanceof HTMLVideoElement && video.videoWidth)
        measure(video.videoWidth + ' × ' + video.videoHeight + ' px')
    },
    onTimeUpdate: () => {
      const t = media.current?.currentTime ?? 0
      tick(t)
      if (!open && pinned != null && Math.abs(t - pinned) > 0.001) mark(undefined)
    },
    onPlay: () => {
      place(false)
      if (!open) mark(undefined)
      for (const other of document.querySelectorAll<HTMLMediaElement>(
        '.asset-review audio,.asset-review video',
      ))
        if (other !== media.current && !other.paused) other.pause()
    },
  }
  function freeze() {
    const el = media.current
    if (el) {
      el.pause()
      tick(el.currentTime)
      return el.currentTime
    }
  }
  function seekHere(t: number) {
    const el = media.current
    if (!el || !duration) return
    el.pause()
    el.currentTime = Math.max(0, Math.min(duration, t))
    tick(el.currentTime)
    if (!open) mark(undefined)
    place(false)
  }
  useEffect(() => {
    if (!timed) return
    players.set(id, seekHere)
    return () => {
      players.delete(id)
    }
  }, [players, id, timed, duration, open])
  function seek(t: number) {
    seekHere(t)
    if (sync) for (const [key, move] of players) if (key !== id) move(t)
  }
  async function save() {
    if (busy || !text.trim() || !ready) return
    wait(true)
    fail('')
    try {
      await persist(anchor, text)
      write('')
      pending?.(false)
      mark(undefined)
      place(false)
      edit(false)
      pin(undefined)
    } catch (e) {
      fail(errorText(e))
    } finally {
      wait(false)
    }
  }
  return (
    <section className="asset-version" aria-label={label}>
      <header>
        <strong>{title}</strong>
        <span>{source.name}</span>
      </header>
      <small>
        {source.origin}
        {source.size != null ? ' · ' + source.size.toLocaleString() + ' bytes' : ''} ·{' '}
        {source.digest?.slice(0, 12) ?? 'Identifying…'}
        {dimensions && ' · ' + dimensions}
      </small>
      {type === 'audio' ? (
        <audio {...player} />
      ) : (
        <div className="asset-frame">
          {type === 'image' ? (
            <img
              alt={source.phase ?? source.name}
              src={source.url}
              onError={() => invalid(true)}
              onLoad={({ currentTarget: img }) =>
                measure(img.naturalWidth + ' × ' + img.naturalHeight + ' px')
              }
            />
          ) : (
            <video {...player} playsInline />
          )}
          {placing && (
            <button
              className="asset-overlay"
              aria-label="Place marker on preview"
              onClick={(e) => {
                const rect = e.currentTarget.getBoundingClientRect()
                const pct = (n: number) => Math.min(100, Math.max(0, Math.round(n * 1000) / 10))
                if (e.detail && rect.width && rect.height)
                  mark({
                    x: pct((e.clientX - rect.left) / rect.width),
                    y: pct((e.clientY - rect.top) / rect.height),
                  })
                place(false)
              }}
            />
          )}
          {point && pointVisible && (
            <span
              className="asset-marker"
              aria-hidden="true"
              style={{ left: point.x + '%', top: point.y + '%' }}
            />
          )}
        </div>
      )}
      {failed && <p role="alert">This format cannot be displayed by the local viewer.</p>}
      {timed && ready && (
        <Waveform url={source.url} label={label} duration={duration} time={time} seek={seek} />
      )}
      {source.digest && ready && (
        <>
          <div className="asset-actions">
            <button
              aria-expanded={open}
              onClick={() => {
                const t = freeze()
                pin(open ? undefined : t)
                edit(!open)
                place(false)
                mark(undefined)
              }}
            >
              {open ? (
                'Close note'
              ) : timed ? (
                <>
                  <Pause aria-hidden="true" />
                  Note at {clock(time)}
                </>
              ) : (
                'Add note'
              )}
            </button>
            {type !== 'audio' && (
              <button
                aria-pressed={placing}
                onClick={() => {
                  pin(freeze())
                  edit(true)
                  place(!placing)
                  mark(point ?? { x: 50, y: 50 })
                }}
              >
                <MapPin aria-hidden="true" />
                {placing ? 'Finish placing' : 'Mark point'}
              </button>
            )}
          </div>
          {open && (
            <div className="asset-editor">
              {timed && pinned != null && !pointVisible && (
                <div className="asset-actions">
                  <button type="button" onClick={() => seek(pinned)}>
                    Return to note
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      pin(freeze())
                      mark(undefined)
                    }}
                  >
                    Use current time
                  </button>
                </div>
              )}
              {point && (
                <>
                  <small>Choose a point on the preview or set percentages from the top left.</small>
                  <div className="asset-actions">
                    {(['x', 'y'] as const).map((axis) => (
                      <label key={axis}>
                        {axis.toUpperCase()} %
                        <input
                          type="number"
                          min={0}
                          max={100}
                          step={0.1}
                          value={point[axis]}
                          onChange={(e) =>
                            mark({
                              ...point,
                              [axis]: Math.min(100, Math.max(0, Number(e.target.value))),
                            })
                          }
                        />
                      </label>
                    ))}
                    <button
                      onClick={() => {
                        mark(undefined)
                        place(false)
                      }}
                    >
                      Clear point
                    </button>
                  </div>
                </>
              )}
              <label>
                {position(anchor)}
                <textarea
                  rows={2}
                  aria-label={'Note for ' + label}
                  maxLength={3000}
                  disabled={busy}
                  placeholder="What needs attention?"
                  value={text}
                  onFocus={freeze}
                  onChange={(e) => {
                    write(e.target.value)
                    pending?.(!!e.target.value.trim())
                  }}
                />
              </label>
              <button disabled={busy || !text.trim()} onClick={save}>
                {busy ? 'Saving…' : toggle ? 'Save note' : 'Stage note'}
              </button>
              {error && (
                <p role="alert" className="warning">
                  {error}
                </p>
              )}
            </div>
          )}
        </>
      )}
      {!!notes.length && (
        <div className="asset-notes">
          <small>
            {toggle ? 'Saved notes · select for feedback' : 'Matching notes · jump to position'}
          </small>
          {notes.map((n) => (
            <div key={n.id}>
              {toggle && (
                <input
                  aria-label={'Include ' + n.text.slice(0, 60)}
                  type="checkbox"
                  checked={!excluded.includes(n.id)}
                  onChange={() => toggle(n.id)}
                />
              )}
              <button
                disabled={!ready || (n.time != null && (!timed || n.time > duration + 0.001))}
                onClick={() => {
                  if (n.time != null) seek(n.time)
                  if (!open) {
                    pin(n.time)
                    mark(n.point)
                  }
                  place(false)
                }}
              >
                <strong>{position(n)}</strong>
                <span>{n.text}</span>
              </button>
            </div>
          ))}
        </div>
      )}
    </section>
  )
}

function Waveform({
  url,
  label,
  time,
  duration,
  seek,
}: {
  url: string
  label: string
  time: number
  duration: number
  seek: (v: number) => void
}) {
  const [bars, set] = useState<number[] | null>()
  useEffect(() => {
    let current = true
    waveform(url, duration)
      .then((values) => {
        if (current) set(values)
      })
      .catch(() => {
        if (current) set(null)
      })
    return () => {
      current = false
    }
  }, [url, duration])
  return (
    <div className="asset-wave">
      <div>
        {bars && (
          <svg
            viewBox={'0 -1 ' + bars.length + ' 2'}
            preserveAspectRatio="none"
            aria-label="Audio waveform"
            role="img"
          >
            <path
              d={bars.map((h, i) => 'M' + (i + 0.5) + ' ' + -h + 'V' + h).join(' ')}
              stroke="currentColor"
              strokeWidth=".7"
            />
            <rect x={(time / duration) * bars.length} y="-1" height="2" width="1" fill="var(--text)" />
          </svg>
        )}
        <input
          type="range"
          aria-label={'Seek ' + label}
          aria-valuetext={clock(time)}
          min={0}
          max={duration}
          step={0.001}
          value={time}
          onChange={(e) => seek(Number(e.target.value))}
        />
      </div>
      <small>
        <Waves aria-hidden="true" /> {clock(time)} / {clock(duration)}
        {bars === null ? ' · Waveform unavailable' : !bars ? ' · Decoding locally…' : ''}
      </small>
    </div>
  )
}
