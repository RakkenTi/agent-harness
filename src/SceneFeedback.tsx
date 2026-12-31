import { useState } from 'react'
import { inspectEditorReport, ReviewProblem, sceneFeedback, type ReviewNote, type SceneReport } from './creativeFeedback'

export function SceneFeedback({ stage, full }: { stage: (note: ReviewNote) => void; full: boolean }) {
  const [report, setReport] = useState<SceneReport>()
  const [query, search] = useState('')
  const [selected, select] = useState(0)
  const [comment, edit] = useState('')
  const [busy, loading] = useState(false)
  const [status, notify] = useState('')
  async function load(file: File) {
    loading(true)
    setReport(undefined)
    notify('')
    try {
      setReport(await inspectEditorReport(file))
      select(0)
      search('')
    } catch (error) {
      notify(error instanceof ReviewProblem ? error.message : 'Could not read this editor report.')
    } finally {
      loading(false)
    }
  }
  const results = report?.items.map((item, index) => ({ ...item, index }))
    .filter(item => item.label.toLowerCase().includes(query.toLowerCase().trim())) ?? []
  const choices = results.slice(0, 100)
  const selectedItem = choices.find(item => item.index === selected)
  function add() {
    if (!selectedItem || full || !comment.trim()) return
    try {
      stage(sceneFeedback(selectedItem, comment.trim()))
      edit('')
      notify('Note staged. Select it below to include it in your draft.')
    } catch {
      notify('Remove sensitive values, links or private paths from the note.')
    }
  }
  return (
    <details className="audio-cues">
      <summary>Blender and Godot reports</summary>
      <small>
        Use Desktop shortcuts for add-on setup. In Blender, open Scene Bridge in the viewport sidebar
        and export a scene or render history. In Godot, open Agent Scene and export JSON or choose
        a playtest report. Use Studio under Browser shortcuts for visual comparisons and edit proposals.
      </small>
      <input type="file" accept=".json" aria-label="Editor report" disabled={busy || !!comment.trim()}
        onChange={e => {
          const file = e.target.files?.[0]
          if (file) void load(file)
          e.target.value = ''
        }} />
      {busy && <small role="status">Reading local report…</small>}
      {report && (
        <div>
          <strong>{report.summary}</strong>
          <small>Report {report.digest.slice(0, 12)} · Only your note and selected references can enter a draft.</small>
          <input type="search" placeholder="Find a node or render frame" aria-label="Filter editor targets"
            value={query} disabled={!!comment.trim()} onChange={e => { search(e.target.value); select(-1) }} />
          {results.length > 100 && <small>Showing the first 100 of {results.length}. Refine the search to see more.</small>}
          <select aria-label="Editor target" value={selectedItem?.index ?? -1}
            disabled={!!comment.trim()} onChange={e => select(Number(e.target.value))}>
            <option value="-1">{results.length ? 'Choose a target' : 'No matching targets'}</option>
            {choices.map(item => <option key={item.index} value={item.index}>{item.label}</option>)}
          </select>
          <textarea aria-label="Editor feedback" placeholder="What should change?" maxLength={2000}
            value={comment} disabled={!selectedItem} onChange={e => { edit(e.target.value); notify('') }} />
          {!!comment.trim() && <small>Stage or clear this note to change targets.</small>}
          <button type="button" onClick={add} disabled={full || !selectedItem || !comment.trim()}>Stage editor note</button>
        </div>
      )}
      {status && <small role="status">{status}</small>}
    </details>
  )
}
