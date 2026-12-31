import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { createRoot } from 'react-dom/client'
import { noticeSummary } from './notice'
import './style.css'

function Notice() {
  const p = new URLSearchParams(location.search)
  const total = (name: string) => Math.max(0, Math.trunc(Number(p.get(name)) || 0))
  const update = total('update') > 0
  const summary = noticeSummary({
    appUpdate: total('update'),
    milestone: total('milestones'),
    ready: total('ready'),
    blocked: total('blocked'),
    decision: total('decision'),
    limit: total('limit'),
    routes: total('routes'),
  })
  const respond = (inspect: boolean) => void invoke('handle_notice', { inspect })
  return (
    <div className="milestone" role="status">
      <strong>Agent Harness</strong>
      <span>{summary}</span>
      <div>
        <button onClick={() => respond(true)}>
          {update ? 'View release notes' : 'Inspect work'}
        </button>
        <button onClick={() => respond(false)}>Dismiss</button>
      </div>
    </div>
  )
}

const label = getCurrentWindow().label
const root = createRoot(document.getElementById('root')!)
if (label === 'portable') {
  void import('./Portable').then(({ Portable }) => root.render(<Portable native />))
} else if (label.startsWith('notice-')) {
  root.render(<Notice />)
} else {
  void import('./App').then(({ App }) => root.render(<App />))
}
