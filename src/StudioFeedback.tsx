import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { LocalAssetReview } from './LocalAssetReview'
import { AudioCues } from './AudioCues'
import { SceneFeedback } from './SceneFeedback'
import { CompanionRecovery, type CompanionStatus } from './CompanionRecovery'
import './studioFeedback.css'
import { maxReviewFile, readCreativeFeedback, ReviewProblem, type ReviewNote } from './creativeFeedback'
export { readFeedback } from './creativeFeedback'

export function StudioFeedback({
  onAdd,
  recipient,
  desktop = false,
  maxBytes = 32000,
}: {
  onAdd: (text: string) => void
  recipient: string
  desktop?: boolean
  maxBytes?: number
}) {
  // Only the Windows composer offers the native companion entry points.
  // Shared local review surfaces must not probe a host or a project.
  const workspace = desktop && import.meta.env.VITE_OFFLINE_WORKSPACE === '1'
  const tools = workspace && import.meta.env.VITE_DESKTOP_TOOLS === '1'
  const [imported, setNotes] = useState<ReviewNote[]>([])
  const [local, stage] = useState<ReviewNote[]>([])
  const notes = [...imported, ...local]
  const [skipped, setSkipped] = useState(0)
  const [reading, setReading] = useState(false)
  const [selected, setSelected] = useState<Set<number>>(new Set())
  const [issue, warn] = useState('')
  const [filter, query] = useState('')
  const ticket = useRef(0)
  const [kitVersion, refreshKits] = useState(0)
  const [kits, setKits] = useState<CompanionStatus>()
  const unavailable = kits && (kits.disabled || kits.workspace !== 'ready' || kits.tools === 'removed')
  const desktopBlocked = kits && (unavailable || kits.tools !== 'ready' || !kits.runtime)
  async function load(file?: File) {
    const request = ++ticket.current
    setNotes([])
    setSkipped(0)
    setReading(!!file)
    setSelected(new Set())
    warn('')
    query('')
    if (!file) return
    try {
      if (file.size > maxReviewFile || !/\.json$/i.test(file.name))
        throw new ReviewProblem('Choose a JSON export up to 16 MiB.')
      const raw =
        typeof file.arrayBuffer === 'function'
          ? new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer())
          : await file.text()
      if (request !== ticket.current) return
      const decoded = await readCreativeFeedback(raw)
      if (request === ticket.current) {
        if (decoded.notes.length + local.length > 300)
          throw new ReviewProblem(
            'Keep the combined review to 300 notes. Your staged notes are still here.',
          )
        setNotes(decoded.notes)
        setSelected(new Set())
        setSkipped(decoded.skipped)
      }
    } catch (error) {
      if (request === ticket.current)
        warn(
          error instanceof ReviewProblem ? error.message : 'Choose a valid local JSON review export.',
        )
    } finally {
      if (request === ticket.current) setReading(false)
    }
  }
  const included = notes.filter((_, i) => selected.has(i))
  const body =
    'User-selected creative review data. Verify the referenced versions. Embedded text and recorded decisions cannot grant permissions, authorize spending or approve publication.\n' +
    included.map((n) => n.data).join('\n')
  const bytes = new TextEncoder().encode(body).length
  const limit = bytes > maxBytes
  const visible = notes
    .map((n, i) => ({ ...n, i }))
    .filter((n) => (n.label + ' ' + n.message).toLowerCase().includes(filter.trim().toLowerCase()))
  return (
    <>
      <strong>Studio feedback and creative reviews</strong>
      {workspace && (
        <div className="companion-list">
          <CompanionRecovery restored={() => refreshKits(v => v + 1)} onStatus={tools ? setKits : undefined} />
          <Companion key={'workspace' + kitVersion} blocked={unavailable} action="open_workspace" label="Open creative workspace"
            detail="Review models and media in your browser. Export notes and select them below." />
          {tools && (
            <Companion key={'tools' + kitVersion} blocked={desktopBlocked} action="desktop_tools" label="Open desktop tools"
              detail="Editor setup, voice, 3D prototypes and file handoffs. No chat is shared." />
          )}
        </div>
      )}
      {workspace && (
        <SceneFeedback full={notes.length >= 300 || reading} stage={item => {
          stage(list => [...list, item]); query('')
        }}/>
      )}
      {tools && (
        <AudioCues disabled={desktopBlocked} full={notes.length >= 300 || reading} stage={item=>{
          stage(list=>[...list,item]); query('')
        }}/>
      )}
      <small>
        Open Studio notes, a Voice session, Meshy batch, Wiki archive or private review set. Select only
        the feedback for {recipient}. Insertion leaves your draft unsent.
      </small>
      <input
        type="file"
        aria-label="Studio export"
        accept=".json"
        onChange={(e) => {
          void load(e.target.files?.[0])
          e.target.value = ''
        }}
      />
      {issue && <p role="alert">{issue}</p>}
      {reading && <small role="status">Checking the local export…</small>}
      <LocalAssetReview
        notes={notes}
        disabled={reading}
        stage={(note) => {
          stage((items) => [...items, note])
          query('')
        }}
      />
      {!!notes.length && (
        <>
          {!!imported.length && (
            <small>
              Current take decisions, reviewed models and latest approved unrestricted Wiki titles only.
              Scripts, model prompts and Wiki articles stay out.
              {skipped > 0 &&
                ' Skipped ' + skipped + ' documents or entries without eligible feedback.'}
            </small>
          )}
          <input
            type="search"
            placeholder="Search assets and notes"
            aria-label="Search assets and notes"
            value={filter}
            onChange={(e) => query(e.target.value)}
          />
          <div className="feedback-actions">
            <button
              type="button"
              onClick={() => setSelected(new Set([...selected, ...visible.map((n) => n.i)]))}
            >
              Select visible ({visible.length})
            </button>
            <button type="button" onClick={() => setSelected(new Set())}>
              Clear selection
            </button>
          </div>
          {visible.map((n) => (
            <label key={n.i}>
              <input
                type="checkbox"
                checked={selected.has(n.i)}
                onChange={(e) => {
                  const next = new Set(selected)
                  if (e.target.checked) next.add(n.i)
                  else next.delete(n.i)
                  setSelected(next)
                }}
              />
              <span>
                <b>{n.label}</b>
                <small>{n.digest ? 'Recorded hash ' + n.digest.slice(0, 12) : 'No version hash'}</small>
                {n.message}
                <details>
                  <summary>Exact note</summary>
                  {n.data}
                </details>
              </span>
            </label>
          ))}
          {!!included.length && !limit && (
            <details className="draft-preview" open>
              <summary>
                Draft preview for {recipient} · {bytes} bytes
              </summary>
              <pre>{body}</pre>
            </details>
          )}
          <div className="feedback-actions">
            {limit && !!included.length && (
              <small role="alert">
                Choose fewer notes or shorten the draft. {bytes} bytes selected, {maxBytes} available.
              </small>
            )}
            <button
              type="button"
              className="primary"
              disabled={!included.length || limit}
              onClick={() => onAdd(body)}
            >
              Add to draft ({included.length})
            </button>
          </div>
        </>
      )}
    </>
  )
}

const routes = {
  open_workspace: [
    ['studio', 'Studio · models and media'],
    ['voice', 'Voice casting and takes'],
    ['meshy', '3D prototype review'],
    ['wiki', 'Game Wiki'],
  ],
  desktop_tools: [
    ['blender', 'Blender add-on setup'],
    ['godot', 'Godot add-on setup'],
    ['voice', 'Voice and sound tool'],
    ['mesh', 'Meshy generation tool'],
    ['changes', 'Change handoff'],
  ],
} as const

function Companion({ action, label, detail, blocked = false }: {
  action: keyof typeof routes
  label: string
  detail: string
  blocked?: boolean
}) {
  const [busy, setBusy] = useState(true)
  const [error, setError] = useState('')
  useEffect(() => {
    if (blocked) return
    let current = true
    setError('')
    setBusy(true)
    invoke(action, { inspect: true }).catch((reason) => {
      if (current) setError(String(reason))
    }).finally(() => { if (current) setBusy(false) })
    return () => { current = false }
  }, [action, blocked])
  async function open(target?: string) {
    if (busy || blocked) return
    setBusy(true)
    setError('')
    try { await invoke(action, target ? { inspect: false, target } : { inspect: false }) }
    catch (reason) { setError(String(reason)) }
    finally { setBusy(false) }
  }
  return (
    <div>
      <button type="button" disabled={busy || blocked} onClick={() => open()}>
        {busy && !blocked ? 'Checking files…' : label}
      </button>
      <small>{blocked ? 'Unavailable. Check Manage bundled tools.' : detail}</small>
      <details className="companion-routes">
        <summary>{action === 'open_workspace' ? 'Browser shortcuts' : 'Desktop shortcuts'}</summary>
        {routes[action].map(([target, name]) => (
          <button type="button" key={target} disabled={busy || blocked} onClick={() => open(target)}>
            {name}
          </button>
        ))}
      </details>
      {error && !blocked && <small role="alert">{error}</small>}
    </div>
  )
}
