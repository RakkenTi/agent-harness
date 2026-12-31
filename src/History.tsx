import { useBranchNavigation } from './useBranchNavigation'
import { useState } from 'react'
import type { Context } from './App'
import { formatTime, errorText } from './model'
export type Intent = 'rewind' | 'branch' | 'edit' | 'retry'
export function RewindPanel({
  ctx,
  initial,
  intent = 'rewind',
}: {
  ctx: Context
  initial?: string
  intent?: Intent
}) {
  const branch = useBranchNavigation(ctx)
  const replay = intent === 'edit' || intent === 'retry'
  const messages = ctx.state.messages.filter((m) => m.chat === ctx.scope.chat)
  const [at, select] = useState(initial ?? messages.at(-1)?.id ?? '')
  const [include, set] = useState(intent === 'branch')
  const [reverse, restore] = useState(false)
  const [error, report] = useState('')
  const [pending, wait] = useState(false)
  const start = messages.findIndex((m) => m.id === at)
  const later = messages
    .slice(start + Number(include))
    .filter((m) => m.role === 'assistant' && m.run)
    .map((m) => ctx.state.runs.find((r) => r.id === m.run))
    .filter((r) => r?.commit)
  async function fork() {
    wait(true)
    report('')
    try {
      const choice = reverse && later.length ? 'rewind' : 'fork'
      const receipt = replay
        ? await ctx.act({
            kind: 'replayMessage',
            message: at,
            edit: intent === 'edit',
            restore: choice === 'rewind',
          })
        : await ctx.act({ kind: choice, message: at, include })
      branch.open(receipt)
    } catch (e) {
      report(errorText(e))
    } finally {
      wait(false)
    }
  }
  if (messages.length === 0) return <p>Open a saved conversation to rewind it.</p>
  return (
    <div className="stack rewind-options">
      <p>Start a new branch here. The original conversation and draft stay available.</p>
      {intent === 'rewind' && (
        <label>
          Checkpoint
          <select aria-label="Checkpoint" value={at} onChange={(e) => select(e.target.value)}>
            {messages
              .slice()
              .reverse()
              .map((m) => (
                <option key={m.id} value={m.id}>
                  {formatTime(m.at)} · {m.role} · {m.text.slice(0, 48)}
                </option>
              ))}
          </select>
        </label>
      )}
      <pre>{messages[start]?.text}</pre>
      {intent === 'rewind' && (
        <label>
          <input type="checkbox" checked={include} onChange={(e) => set(e.target.checked)} />
          Include this message
        </label>
      )}
      {replay && (
        <p>
          {intent === 'edit'
            ? 'The request will open as a draft.'
            : reverse && later.length
              ? 'Retry starts after the selected changes are restored in a new verified commit.'
              : 'Retry sends this request with its original worker settings. References will be read again.'}
        </p>
      )}
      <h3>Project files</h3>
      <label>
        <input
          type="radio"
          name="restore"
          checked={!reverse || !later.length}
          onChange={() => restore(false)}
        />
        Keep current changes
      </label>
      <label>
        <input
          type="radio"
          name="restore"
          disabled={!later.length}
          checked={reverse && !!later.length}
          onChange={() => restore(true)}
        />
        Restore this conversation’s later changes
      </label>
      {later.length ? (
        <p>
          Restoration prepares a new verified commit for{' '}
          {later.map((r) => r!.commit!.slice(0, 9)).join(', ')}. Overlapping edits will be held for
          inspection.
        </p>
      ) : (
        <p>No later Harness commits are associated with this point.</p>
      )}
      {error && (
        <p role="alert" className="warning">
          {error}
        </p>
      )}
      <div>
        <button className="primary" disabled={pending || branch.opening} onClick={fork}>
          {branch.opening
            ? 'Opening branch…'
            : reverse && later.length
              ? intent === 'retry'
                ? 'Restore and queue retry'
                : 'Branch and prepare restoration'
              : intent === 'edit'
                ? 'Open draft'
                : intent === 'retry'
                  ? 'Retry request'
                  : 'Branch here'}
        </button>
      </div>
    </div>
  )
}
