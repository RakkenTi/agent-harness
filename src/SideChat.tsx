import { useRef, useState } from 'react'
import type { Context } from './App'
import {
  forChat,
  running,
  keep,
  remember,
  formatTime,
  uuid,
  errorText,
  type SideTarget,
} from './model'
import { estimate, summarize } from './usage'
import { floating } from './Layout'
import { ContextMeter } from './ContextMeter'
import { covered, sourceAccess } from './sideAccess'
import './inspection.css'
export const localQuestion = (text: string) =>
  /^(?:(?:what(?:'s| is| are) (?:the )?(?:current )?|(?:show|check)(?: me)? (?:the )?(?:current )?)?(?:status|usage|dependencies|progress|token usage)(?:(?:, |,? and )(?:status|usage|dependencies|progress|token usage)){0,4}|who(?:'s| is) (?:working|waiting|blocked)|how many tokens(?: (?:have been )?used| (?:have|did) (?:we|i|they|you) use[d]?)?|what(?:'s| is) (?:happening|running|blocked|waiting|still running|it waiting (?:on|for))|how long (?:has (?:it|this) been running|has it been)|(?:is (?:it|this|the worker) still|are (?:we|they) still) (?:working|running)|how(?:'s| is) (?:it|this) going)\s*[?.!]?$/i.test(
    text.trim(),
  )
export function SideChat({ ctx }: { ctx: Context }) {
  const { scope, state } = ctx
  const key = 'question.' + scope.project + '.' + scope.chat + '.' + scope.branch
  const children = state.chats.filter(
    (c) =>
      c.side?.chat === scope.chat && c.side.branch === scope.branch && c.project === scope.project,
  )
  const chats = children.filter((c) => !c.archived)
  const closed = children.filter((c) => c.archived)
  const [saving, archive] = useState(false)
  const [archiveError, error] = useState('')
  const sources = state.runs
    .filter(
      (r) => r.chat === scope.chat && r.branch === scope.branch && r.project === scope.project,
    )
    .sort((a, b) => b.turn - a.turn)
  const [selection, set] = useState<SideTarget>(() =>
    remember(key, ctx.sideTarget ?? { run: sources[0]?.id, chat: uuid() }),
  )
  function choose(next: SideTarget) {
    set(next)
    keep(key, next)
  }
  const unsent = remember<SideTarget[]>(key + '.unsent', []).filter(
    (t) =>
      !children.some((c) => c.id === t.chat) &&
      sources.some((r) => r.id === t.run) &&
      ctx.sideDraft(t.chat).text,
  )
  const chat = chats.find((c) => c.id === selection.chat)
  const run = sources.find((r) => r.id === selection.run)
  const main = state.chats.find(
    (c) =>
      c.id === scope.chat && c.branch === scope.branch && c.project === scope.project && !c.side,
  )
  const restricted =
    (ctx.project && ctx.project.id !== scope.project) ||
    ctx.project?.denied?.includes('read') ||
    state.settings?.find((s) => s.id === 'global')?.denied?.includes('read')
  const sourceById = new Map(sources.map((r) => [r.id, r]))
  const readable = new Map(
    state.tasks
      .filter(
        (t) =>
          t.chat === scope.chat &&
          t.project === scope.project &&
          (!t.branch || t.branch === scope.branch) &&
          sourceById.has(t.run) &&
          covered(sourceById.get(t.run)!, t) &&
          !(
            'request' in t &&
            t.request &&
            typeof t.request === 'object' &&
            !covered(sourceById.get(t.run)!, t.request)
          ) &&
          !t.denied?.includes('read'),
      )
      .map((t) => [t.id, t.run]),
  )
  const workers = new Map<string, Set<string>>()
  for (const m of state.messages) {
    if (m.project !== scope.project || !m.sideSnapshot?.workers?.length) continue
    const ids = workers.get(m.chat) ?? new Set<string>()
    for (const id of m.sideSnapshot.workers) ids.add(id)
    workers.set(m.chat, ids)
  }
  function unavailable(target: SideTarget, permission?: number) {
    const source = sourceById.get(target.run)
    if (
      restricted ||
      !source ||
      !sourceAccess(state, source) ||
      !covered(source, source) ||
      (source.permission != null && source.permission !== ctx.project?.permission) ||
      (permission != null && permission !== ctx.project?.permission) ||
      (target.task && readable.get(target.task) !== target.run)
    )
      return true
    for (const id of workers.get(target.chat) ?? [])
      if (readable.get(id) !== target.run) return true
    if (
      target.attempt &&
      (!target.task ||
        !state.attempts.some(
          (a) =>
            a.id === target.attempt &&
            a.task === target.task &&
            a.run === source.id &&
            a.project === scope.project &&
            a.chat === scope.chat &&
            covered(source, a) &&
            (!a.branch || a.branch === scope.branch),
        ))
    )
      return true
    if (
      target.message &&
      !state.messages.some(
        (m) =>
          m.id === target.message &&
          m.run === source.id &&
          m.branch === scope.branch &&
          m.chat === scope.chat &&
          m.project === scope.project &&
          covered(source, m),
      )
    )
      return true
    return (
      !!target.evidence &&
      !state.evidence?.some(
        (e) =>
          e.id === target.evidence &&
          e.run === source.id &&
          e.project === scope.project &&
          e.chat === scope.chat &&
          covered(source, e) &&
          (e.branch == null || e.branch === scope.branch) &&
          (target.task ?? null) === (e.task ?? null) &&
          e.status !== 'stale' &&
          e.revision === source.revision &&
          (!source.testedTree || source.testedTree === e.tree),
      )
    )
  }
  const denied =
    unavailable(selection, chat?.side?.permission) ||
    closed.some((c) => c.id === selection.chat) ||
    (chat &&
      (!chat.side ||
        (['run', 'task', 'message', 'attempt', 'evidence'] as const).some(
          (k) => (chat.side?.[k] ?? null) !== (selection[k] ?? null),
        )))
  if (!main || !run || main.archived)
    return (
      <div className="stack">
        <p>
          Source unavailable. Open the original conversation and branch or start a new question.
        </p>
        {sources[0] && (
          <button onClick={() => choose({ chat: uuid(), run: sources[0].id })}>
            Use latest run
          </button>
        )}
      </div>
    )
  const worker = state.tasks.find((t) => t.id === selection.task && readable.get(t.id) === run.id)
  const records = state.attempts
    .filter(
      (a) =>
        a.run === run.id &&
        a.project === scope.project &&
        a.chat === scope.chat &&
        (!a.branch || a.branch === scope.branch) &&
        covered(run, a) &&
        readable.get(a.task) === run.id &&
        (!selection.task || a.task === selection.task) &&
        (!selection.attempt || a.id === selection.attempt),
    )
    .sort((a, b) => (b.updated ?? b.at) - (a.updated ?? a.at))
  const attempt = selection.attempt ? records[0] : undefined
  const checks = denied
    ? []
    : (state.evidence ?? [])
        .filter(
          (e) =>
            e.run === run.id &&
            e.project === scope.project &&
            e.chat === scope.chat &&
            (e.branch == null || e.branch === scope.branch) &&
            covered(run, e) &&
            (e.task == null || (typeof e.task === 'string' && readable.get(e.task) === run.id)) &&
            (!selection.task || selection.task === e.task) &&
            (!selection.attempt ||
              selection.attempt === e.attempt ||
              (selection.evidence === e.id && e.attempt == null)) &&
            (!selection.evidence || selection.evidence === e.id) &&
            e.revision === run.revision &&
            (!run.testedTree || e.tree === run.testedTree) &&
            e.status !== 'stale' &&
            typeof e.kind === 'string' &&
            typeof e.status === 'string',
        )
        .sort((a, b) => (b.at ?? 0) - (a.at ?? 0))
  const evidence = checks.find((e) => e.id === selection.evidence)
  async function setClosed(c: (typeof children)[number], archived: boolean) {
    if (saving || !c.side || unavailable({ ...c.side, chat: c.id }, c.side.permission)) return
    archive(true)
    error('')
    try {
      if (archived) {
        await ctx.flushSide(c.id)
        if (ctx.sideDraft(c.id).text) {
          error('Send or clear this side draft before closing the conversation.')
          return
        }
      }
      await ctx.act({ kind: 'archive', archived }, forChat(c))
      choose(archived ? { run: c.side.run, chat: uuid() } : { ...c.side, chat: c.id })
    } catch (e) {
      error(errorText(e))
    } finally {
      archive(false)
    }
  }
  return (
    <div className="stack side-questions">
      {!denied && (
        <small>
          About {main.title} · Turn {run.turn}
          {worker ? ' · Worker ' + worker.number : ''}
          {attempt ? ' · Attempt ' + formatTime(attempt.at) : ''}
          {evidence ? ' · Check ' + String(evidence.kind) : ''}
          {selection.message ? ' · Selected message' : ''}
        </small>
      )}
      <div className="row">
        <select
          disabled={saving}
          data-side-busy={saving || undefined}
          aria-label="Side conversations"
          value={chat?.id ?? (unsent.some((t) => t.chat === selection.chat) ? selection.chat : '')}
          onChange={(e) => {
            const c = chats.find((x) => x.id === e.target.value)
            if (c?.side) choose({ ...c.side, chat: c.id })
            else {
              const draft = unsent.find((t) => t.chat === e.target.value)
              if (draft) choose(draft)
            }
          }}
        >
          {!chat && !unsent.some((t) => t.chat === selection.chat) && (
            <option value="">New question</option>
          )}
          {unsent.map((t) => (
            <option key={t.chat} value={t.chat}>
              Draft · Turn {sources.find((r) => r.id === t.run)?.turn ?? '—'} · {t.chat.slice(0, 6)}
            </option>
          ))}
          {chats.map((c, i) => (
            <option key={c.id} value={c.id}>
              {!c.side ||
              unavailable({ ...c.side, chat: c.id }, c.side.permission) ||
              (c.id === chat?.id && denied)
                ? 'Source access changed'
                : i + 1 + ' · ' + c.title}
            </option>
          ))}
        </select>
        <button disabled={saving} onClick={() => choose({ run: sources[0].id, chat: uuid() })}>
          New
        </button>
        {chat && !denied && (
          <button disabled={saving} onClick={() => void setClosed(chat, true)}>
            Close side chat
          </button>
        )}
      </div>
      {closed.length > 0 && (
        <details>
          <summary>Closed side chats</summary>
          {closed.map((c) =>
            c.side && !unavailable({ ...c.side, chat: c.id }, c.side.permission) ? (
              <button key={c.id} disabled={saving} onClick={() => void setClosed(c, false)}>
                Reopen {c.title}
              </button>
            ) : (
              <small key={c.id}>Source access changed</small>
            ),
          )}
        </details>
      )}
      {archiveError && <p role="alert">{archiveError}</p>}
      {denied ? (
        <p role="alert">
          Source access or evidence changed. Return to the original work and open a new question.
        </p>
      ) : (
        <>
          <p>{run.objective.slice(0, 140)}</p>
          <small>
            Current · {(run.status ?? 'Unknown').replaceAll('_', ' ')} · Revision {run.revision} ·{' '}
            {formatTime(run.updated ?? run.at)}
            {worker && ' · ' + worker.status}
          </small>
          {!!records.length && (
            <details>
              <summary>
                Latest worker reports · As of {formatTime(records[0].updated ?? records[0].at)}
              </summary>
              {records.slice(0, 8).map((a) => (
                <div key={a.id} className="row">
                  <small>
                    Worker {state.tasks.find((t) => t.id === a.task)?.number ?? '—'} · {a.status}
                    {' · '}
                    {formatTime(a.updated ?? a.at)}
                    {a.compactions != null && ' · ' + a.compactions + ' compactions'}
                    {a.usage?.total_tokens != null &&
                      ' · ' + a.usage.total_tokens.toLocaleString() + ' tokens'}
                    {a.workload?.frame != null &&
                      ' · Frame ' +
                        a.workload.frame +
                        (a.workload.frames == null ? '' : ' of ' + a.workload.frames)}
                  </small>
                  <button
                    onClick={() =>
                      ctx.follow(run.id, 'activity', {
                        task: a.task,
                        attempt: a.id,
                      })
                    }
                  >
                    View attempt
                  </button>
                </div>
              ))}
              <small>Live records only. Earlier answers keep their original snapshot.</small>
            </details>
          )}
          {!!checks.length && (
            <details>
              <summary>
                Verification · Revision {run.revision}
                {checks[0].at != null && ' · As of ' + formatTime(checks[0].at)}
              </summary>
              {checks.slice(0, 8).map((check) => (
                <div key={check.id} className="row">
                  <small>
                    {String(check.kind).slice(0, 80)} · {String(check.status).slice(0, 48)}
                    {check.at != null && ' · ' + formatTime(check.at)}
                  </small>
                  <button
                    onClick={() =>
                      ctx.follow(run.id, 'check', {
                        evidence: check.id,
                        task: typeof check.task === 'string' ? check.task : undefined,
                      })
                    }
                  >
                    Inspect check
                  </button>
                </div>
              ))}
              {checks.length > 8 && <small>Showing the latest 8 of {checks.length} checks.</small>}
            </details>
          )}
          <div className="actions">
            <button onClick={() => ctx.follow(run.id, 'continue')}>Return to main thread</button>
            <button
              onClick={() =>
                ctx.follow(run.id, evidence ? 'check' : attempt ? 'diagnostics' : 'activity', {
                  task: worker?.id,
                  attempt: attempt?.id,
                  evidence: evidence?.id,
                })
              }
            >
              {evidence
                ? 'View source check'
                : attempt
                  ? 'View source attempt'
                  : 'View source in Activity'}
            </button>
          </div>
          <Conversation
            key={selection.chat}
            ctx={ctx}
            target={selection}
            revision={run.revision}
            expected={chat?.revision ?? 0}
          />
        </>
      )}
    </div>
  )
}
function Conversation({
  ctx,
  target,
  revision,
  expected,
}: {
  ctx: Context
  target: SideTarget
  revision: number
  expected: number
}) {
  const { scope, state } = ctx
  const saved = ctx.sideDraft(target.chat)
  const draft = saved.text
  const latest = useRef(saved)
  latest.current = saved
  const [name, setName] = useState<{ text: string; version: number }>()
  const [busy, set] = useState(false)
  const [error, report] = useState('')
  const main = state.chats.find(
    (c) => c.id === scope.chat && c.project === scope.project && c.branch === scope.branch,
  )
  const destination = JSON.stringify([
    scope.project,
    scope.chat,
    scope.branch,
    scope.expected,
    revision,
    target.run,
    target.chat,
    expected,
    ctx.draftStamp ?? 0,
  ])
  const [preview, show] = useState<{
    text: string
    destination: string
    title: string
    source: string
    original: string
  }>()
  const [details, toggle] = useState(false)
  const chat = state.chats.find(
    (c) =>
      c.id === target.chat &&
      c.project === scope.project &&
      c.side?.chat === scope.chat &&
      c.side.branch === scope.branch &&
      c.side.run === target.run &&
      !c.archived,
  )
  const replies = state.messages
    .filter(
      (m) =>
        m.chat === chat?.id &&
        m.project === scope.project &&
        (!m.branch || m.branch === chat?.branch),
    )
    .sort((a, b) => a.at - b.at)
  const runs = state.runs.filter(
    (r) => r.chat === chat?.id && r.project === scope.project && r.branch === chat?.branch,
  )
  const pending = runs.find((r) => running(r.status) || r.status === 'paused')
  const attempts = state.attempts
    .filter((a) => a.chat === chat?.id && a.project === scope.project && a.branch === chat?.branch)
    .sort((a, b) => b.at - a.at)
  const a = attempts[0]
  function edit(value: string, version = expected) {
    const index = 'question.' + scope.project + '.' + scope.chat + '.' + scope.branch + '.unsent'
    const savedTargets = remember<SideTarget[]>(index, []).filter((t) => t.chat !== target.chat)
    if (!chat && value) savedTargets.push(target)
    keep(index, savedTargets)
    keep('question.' + scope.project + '.' + scope.chat + '.' + scope.branch, target)
    ctx.saveSide(
      {
        project: scope.project,
        chat: target.chat,
        branch: 'side-' + target.chat,
        expected: version,
      },
      {
        ...saved,
        text: value,
        selection: [value.length, value.length],
        stamp: Math.max(saved.stamp + 1, Date.now()),
      },
    )
  }
  async function ask(text: string, model: boolean, fromDraft = true) {
    if (busy) return
    report('')
    keep('question.' + scope.project + '.' + scope.chat + '.' + scope.branch, target)
    set(true)
    try {
      await ctx.flushSide(target.chat)
      await ctx.act({
        kind: 'askSide',
        question: {
          chat: target.chat,
          draftStamp: fromDraft ? saved.stamp : undefined,
          run: target.run,
          task: target.task ?? undefined,
          message: target.message ?? undefined,
          attempt: target.attempt ?? undefined,
          evidence: target.evidence ?? undefined,
          text,
          model,
          expected,
          revision,
        },
      })
      if (fromDraft && latest.current.stamp === saved.stamp && latest.current.text === text)
        ctx.acknowledgeSide(target.chat, saved)
    } catch (e) {
      report(errorText(e))
    } finally {
      set(false)
    }
  }
  async function rename() {
    if (!chat || !name || busy || !name.text.trim()) return
    report('')
    set(true)
    try {
      await ctx.act({
        kind: 'renameSide',
        chat: chat.id,
        expected,
        nameVersion: name.version,
        title: name.text.trim(),
      })
      setName(undefined)
    } catch (e) {
      report(errorText(e))
    } finally {
      set(false)
    }
  }
  return (
    <>
      {chat &&
        (name ? (
          <form
            className="row"
            onSubmit={(e) => {
              e.preventDefault()
              void rename()
            }}
          >
            <input
              data-side-edit
              aria-label="Side chat name"
              autoFocus
              maxLength={80}
              value={name.text}
              onChange={(e) => setName({ ...name, text: e.target.value })}
              disabled={busy}
              onKeyDown={(e) => {
                if (e.key === 'Escape') {
                  e.stopPropagation()
                  setName(undefined)
                }
              }}
            />
            <button disabled={busy || !name.text.trim()}>Save name</button>
            <button type="button" disabled={busy} onClick={() => setName(undefined)}>
              Cancel
            </button>
          </form>
        ) : (
          <button
            disabled={busy}
            onClick={() => setName({ text: chat.title, version: chat.nameVersion ?? 0 })}
          >
            Rename side chat
          </button>
        ))}

      <div className="stack">
        {replies.map((m) => {
          const anchor =
            m.sideSnapshot ??
            state.messages.find(
              (x) => x.chat === chat?.id && x.run && x.run === m.run && x.role === 'user',
            )?.sideSnapshot
          const changed = anchor?.assignments?.some(([id, worker, version]) =>
            !state.tasks.some(t => t.id === id && t.run === target.run &&
              (t.worker ?? null) === worker && (t.revision ?? null) === version))
          return (
            <section key={m.id}>
              <small>
                {m.role === 'user' ? 'You' : m.local ? 'Local records' : 'Astra'} ·{' '}
                {anchor
                  ? 'As of ' +
                    formatTime(anchor.at) +
                    ' · Event ' +
                    anchor.seq +
                    ' · Revision ' +
                    anchor.revision +
                    (anchor.revision === revision && !changed ? '' : ' · Out of date')
                  : formatTime(m.at)}
              </small>
              <p className="side-body">{m.text}</p>
              {m.role === 'assistant' && !floating && (
                <button
                  onMouseDown={(event) => {
                    // Preserve an explicit selection inside the answer across button focus.
                    if (!window.getSelection()?.isCollapsed) event.preventDefault()
                  }}
                  onClick={(e) => {
                    const body = e.currentTarget.previousElementSibling
                    const selected = window.getSelection()
                    const text =
                      selected &&
                      !selected.isCollapsed &&
                      body?.contains(selected.anchorNode) &&
                      body.contains(selected.focusNode)
                        ? selected.toString()
                        : m.text
                    show({
                      text,
                      source: m.id,
                      original: m.text,
                      destination,
                      title: main?.title ?? 'Main conversation',
                    })
                  }}
                >
                  Send to main thread…
                </button>
              )}
            </section>
          )
        })}
      </div>
      {floating && replies.some((m) => m.role === 'assistant') && (
        <button
          onClick={() => {
            keep('question.' + scope.project + '.' + scope.chat + '.' + scope.branch, target)
            ctx.panel('side')
          }}
        >
          Open in main window to review a handoff
        </button>
      )}
      {preview && (
        <section className="stack">
          <strong>Append to the main draft?</strong>
          <p>
            To {preview.title} · {scope.branch}. Your existing draft stays in place. Review the
            merged text in the main composer before sending. During active work, choose Queue for a
            new request or Steer to redirect the worker there.
          </p>
          <textarea
            aria-label="Text for main draft"
            data-side-edit
            value={preview.text}
            onChange={(e) => show({ ...preview, text: e.target.value })}
          />
          <button
            disabled={!preview.text.trim()}
            onClick={() => {
              if (
                preview.destination !== destination ||
                !replies.some(
                  (m) =>
                    m.id === preview.source &&
                    m.role === 'assistant' &&
                    m.text === preview.original,
                )
              ) {
                report('The main draft or source changed. Preview it again.')
                show(undefined)
                return
              }
              ctx.insert(preview.text)
              show(undefined)
            }}
          >
            Append to draft
          </button>
          <button onClick={() => show(undefined)}>Cancel</button>
        </section>
      )}
      {runs
        .slice(-1)
        .filter((r) => ['blocked', 'failed', 'interrupted'].includes(r.status))
        .map((r) => (
          <p key={r.id} className="warning">
            {r.reason}
          </p>
        ))}
      {pending && chat && (
        <div className="row">
          <small>{pending.reason || pending.status}</small>
          <button
            onClick={() =>
              void ctx
                .act({ kind: 'control', command: 'cancel', run: pending.id }, forChat(chat))
                .catch((e) => report(errorText(e)))
            }
          >
            Stop side reply
          </button>
        </div>
      )}
      {a && (
        <>
          <div className="row">
            <ContextMeter a={a} owner="Side chat" open={() => toggle(!details)} />
            <small>Side chat · {estimate(summarize(attempts))}</small>
          </div>
          {details &&
            attempts.map((item) => (
              <small key={item.id}>
                {formatTime(item.at)} · {item.status} ·{' '}
                {item.usage?.total_tokens?.toLocaleString() ?? 'Unknown'} tokens ·{' '}
                {item.compactions ?? 'Unknown'} compactions
              </small>
            ))}
        </>
      )}
      <button
        className="local-answer"
        disabled={busy}
        onClick={() => void ask('Show current status, usage and dependencies', false, false)}
      >
        Check status, usage and dependencies · Local
      </button>
      <textarea
        data-side-busy={busy || undefined}
        aria-label="Side question"
        rows={3}
        disabled={busy}
        placeholder="Ask about this work…"
        value={draft}
        onKeyDown={(e) => {
          if (
            e.key === 'Enter' &&
            e.ctrlKey &&
            !e.nativeEvent.isComposing &&
            !e.repeat &&
            draft.trim() &&
            (!pending || localQuestion(draft))
          ) {
            e.preventDefault()
            e.stopPropagation()
            void ask(draft, !localQuestion(draft))
          }
        }}
        onChange={(e) => edit(e.target.value)}
      />
      <small>
        {localQuestion(draft)
          ? 'Local records only. No model usage.'
          : 'Standard Astra · Medium · Read only. Uses model allowance and a snapshot of the request, selected sources and recent side replies. Waits for spare capacity.'}{' '}
        Ctrl+Enter to ask.
      </small>
      <button
        className="primary"
        disabled={(!!pending && !localQuestion(draft)) || busy || !draft.trim()}
        onClick={() => void ask(draft, !localQuestion(draft))}
      >
        {localQuestion(draft) ? 'Answer locally' : 'Ask Astra'}
      </button>
      {error && <p role="alert">{error}</p>}
    </>
  )
}
