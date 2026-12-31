import { useMemo, useState, type ReactNode } from 'react'
import { Check, ChevronRight, Circle, Clock3, Inbox, Plus, RotateCcw } from 'lucide-react'
import type { Context } from './App'
import { errorText, formatTime } from './model'
import { BoardIntake, modes, type Mode } from './BoardIntake'
import { boardScope, PendingBoardChanges, useBoardChanges, type BoardChanges, type WindowBoardDrafts } from './BoardDrafts'
import { BoardFacts, BoardFields, fieldChanges, invalidFields, taskFields } from './BoardFields'
import { BoardGraph } from './BoardGraph'
import { BoardReview, RevisionDraft, RevisionRequests, SavedReviews } from './BoardReview'
import { BoardVersion } from './BoardVersion'
import { BoardWorkers } from './BoardWorkers'
import { BoardAttempts } from './BoardAttempts'
import { BoardHandoff } from './BoardHandoff'
import { inRun } from './verificationState'
import { BoardCheckpoints, CheckpointEvent } from './BoardCheckpoints'
import { dependencyGraph } from './boardDependencies'
import { prerequisiteError } from './boardMarkdown'
import {
  actions,
  cardName,
  isChanged,
  lanes,
  linkedSources,
  pendingRevision,
  sourceKey,
  type Card,
  type Edit,
  type Lane,
  type Link,
  type Submit,
} from './boardModel'
import './board.css'

const icons = { backlog: Inbox, working: Clock3, review: Circle, complete: Check }
const actionLabels = {
  working: 'Move to Working',
  review: 'Send to Review',
  backlog: 'Move to Backlog',
  approve: 'Approve',
  incomplete: 'Incomplete',
  reject: 'Reject',
  reopen: 'Reopen',
  annotate: 'Annotate',
  draft: 'Save drafts',
}
type Op = keyof typeof actionLabels
function changes(c: Card) {
  return { entry: c.id, version: c.version }
}

function EditCard({
  card,
  pending,
  cards,
  submit,
  links,
  allowRuns,
  close,
}: {
  card: Card
  pending: BoardChanges
  cards: Card[]
  submit: Submit
  links: Map<string, Link>
  allowRuns: boolean
  close: () => void
}) {
  const draft = pending.editor(card)
  const { title, body, fields, run, dependencies: deps, sourceVersion } = draft?.text ?? {
    title: card.title, body: card.body, fields: taskFields(card),
    run: card.run, dependencies: card.dependencies, sourceVersion: card.sourceVersion,
  }
  function change(patch: Partial<NonNullable<typeof draft>['text']>) {
    const next = { title, body, fields, run, dependencies: deps, sourceVersion, ...patch }
    if (next.title === card.title && next.body === card.body && next.run === card.run &&
        !Object.keys(fieldChanges(next.fields, card)).length &&
        JSON.stringify(next.dependencies) === JSON.stringify(card.dependencies)) pending.cancel(card)
    else pending.change(card, next, draft?.previous)
  }
  const setDeps = (dependencies: string[]) => change({ dependencies })
  const [filter, search] = useState('')
  const source = links.get('run/' + run)
  const stale = run !== card.run && !!run && (!source?.available || source.version !== sourceVersion)
  const graphError = useMemo(() => {
    if (deps.length > 64) return 'Choose up to 64 prerequisites.'
    const graph = new Map(cards.map((c) => [c.id, c.dependencies]))
    graph.set(card.id, deps)
    return prerequisiteError(graph)
  }, [card.id, cards, deps])
  return (
    <div className="board-box" data-board-edit>
      {draft?.previous != null && (
        <small>
          Draft from version {draft.previous}. Current prerequisites and source links are
          preserved. Review before saving.
        </small>
      )}
      <label>
        Task title
        <input value={title} maxLength={220} onChange={(e) => change({ title: e.target.value })} />
      </label>
      <label>
        Details
        <textarea value={body} rows={4} onChange={(e) => change({ body: e.target.value })} />
      </label>
      <BoardFields value={fields} change={(fields) => change({ fields })} />
      {allowRuns && ['manual', 'checklist'].includes(card.source) && (
        <label>
          Linked run
          <select value={run} onChange={(e) => {
            const next = e.target.value
            change({
              run: next,
              sourceVersion: next === card.run ? card.sourceVersion : links.get('run/' + next)?.version ?? 0,
            })
          }}>
            <option value="">No run</option>
            {[...links.values()]
              .filter((l) => l.source === 'run')
              .reverse()
              .map((l) => (
                <option key={l.id} value={l.id}>
                  {l.status} · {l.label.slice(0, 100)}
                </option>
              ))}
          </select>
        </label>
      )}
      {(cards.length > 1 || deps.length > 0) && (
        <details>
          <summary>Prerequisites · {deps.length}</summary>
          <input
            type="search"
            aria-label="Find prerequisites"
            value={filter}
            onChange={(e) => search(e.target.value)}
          />
          <div className="board-options">
            {deps
              .filter((id) => !cards.some((c) => c.id === id))
              .map((id) => (
                <button
                  type="button"
                  key={id}
                  onClick={() => setDeps(deps.filter((key) => key !== id))}
                >
                  Remove missing prerequisite · {id}
                </button>
              ))}
            {cards
              .filter((c) => c.id !== card.id)
              .map((c) => {
                const label = cardName(c, links.get(sourceKey(c)))
                if (!label.toLowerCase().includes(filter.toLowerCase())) return null
                return (
                  <label key={c.id} className="board-option">
                    <input
                      type="checkbox"
                      checked={deps.includes(c.id)}
                      onChange={(e) =>
                        setDeps(
                          e.target.checked ? [...deps, c.id] : deps.filter((id) => id !== c.id),
                        )
                      }
                    />
                    {label}
                  </label>
                )
              })}
          </div>
        </details>
      )}
      {graphError && <p role="alert">{graphError}</p>}
      {stale && (
        <p role="alert">
          The selected run changed. Choose a run again to review its current revision.
        </p>
      )}
      <div className="board-row">
        <button onClick={close}>Cancel edit</button>
        <button
          className="primary"
          disabled={stale || !title.trim() || invalidFields(fields) || !!graphError}
          onClick={async () => {
            if (
              await submit(
                [
                  {
                    ...changes(card),
                    op: 'edit',
                    title,
                    body,
                    ...fieldChanges(fields, card),
                    dependencies: deps,
                    run,
                    sourceVersion,
                  },
                ],
                'Task updated.',
              )
            )
              close()
          }}
        >
          Save changes
        </button>
      </div>
    </div>
  )
}

function Detail({
  ctx,
  pending,
  ready,
  messageActions,
  card,
  cards,
  stale,
  links,
  submit,
  select,
}: {
  ctx?: Context
  pending: BoardChanges
  ready: boolean
  messageActions?: (card: Card) => ReactNode
  card: Card
  cards: Card[]
  stale: boolean
  links: Map<string, Link>
  submit: Submit
  select: (c: Card) => void
}) {
  const [open, edit] = useState(() => !!pending.editor(card))
  const editing = !stale && card.status !== 'complete' && (open || !!pending.editor(card))
  const link = links.get(sourceKey(card))
  const run =
    card.run && link?.available && ctx?.state.runs.find((r) => r.id === card.run && r.project === card.project)
  const checks =
    run && ctx
      ? ctx.state.evidence.filter((e) => inRun(run)(e) && e.project === card.project)
      : []
  const needs = cards.filter((c) => card.dependencies.includes(c.id))
  const unlocks = cards.filter((c) => c.dependencies.includes(card.id))
  return (
    <section className="board-detail">
      <div className="board-row">
        <small>
          {lanes[card.status]} · {card.source} · v{card.version}
        </small>
        <span className="grow" />
        {!stale && !editing && card.status !== 'complete' && (
          <button onClick={() => edit(true)}>Edit task</button>
        )}
      </div>
      {editing ? (
        <EditCard
          {...{ card, cards, submit, links, pending }}
          allowRuns={!!ctx}
          close={() => {
            edit(false)
            pending.cancel(card)
          }}
        />
      ) : (
        <>
          <strong>{cardName(card, link)}</strong>
          {!!card.body && <p>{card.body}</p>}
          <BoardFacts card={card} />
        </>
      )}
      {sourceKey(card) && (
        <div className="board-source">
          <small>
            {link
              ? link.status + ' · Revision ' + link.version
              : card.source === 'message'
                ? messageActions
                  ? 'Message outside the current page.'
                  : 'Open the source chat to inspect this message.'
                : 'Source unavailable'}
          </small>
          {isChanged(card, link) && (
            <p className="warning">
              Source needs review. The board still references revision {card.sourceVersion}.
            </p>
          )}
          {!stale && !editing && link?.available && isChanged(card, link) && card.status !== 'complete' && (
            <button
              onClick={() =>
                submit(
                  [{ op: 'sync', ...changes(card), sourceVersion: link.version }],
                  'Source revision acknowledged.',
                )
              }
            >
              Accept source revision
            </button>
          )}
          {card.source === 'connector' && ctx && (
            <button onClick={() => ctx.panel('connector')}>Inspect in Connector</button>
          )}
          {card.source === 'message' && link && <p>{link.label}</p>}
          {card.source === 'message' && !link && messageActions?.(card)}
          {card.source === 'message' &&
            !link &&
            ctx &&
            ctx.state.chats
              .filter((c) => c.project === card.project && c.id === card.chat)
              .map((c) => (
                <button
                  key={c.id}
                  onClick={() =>
                    ctx.navigate({
                      project: c.project,
                      chat: c.id,
                      branch: c.branch,
                      expected: c.revision,
                    })
                  }
                >
                  Open source chat
                </button>
              ))}
          {run && ctx && (
            <>
              <p>{run.objective}</p>
              <BoardAttempts ctx={ctx} run={run} />
              <div className="board-row">
                <button onClick={() => ctx.follow(run.id, 'activity')}>Open activity</button>
                <button onClick={() => ctx.follow(run.id, 'check')}>
                  Verification · {run.technical || 'pending'}
                </button>
                {run.commit && (
                  <button onClick={() => ctx.follow(run.id, 'review')}>
                    Review {run.commit.slice(0, 9)}
                  </button>
                )}
              </div>
              {!run.commit &&
                !stale &&
                !editing &&
                ready &&
                !cards.some(
                  (c) => c.run === run.id && (c.decision === 'approve' || c.status === 'complete'),
                ) && <BoardWorkers {...{ ctx, card, run }} />}
              {run.commit && !stale && !editing && (
                <BoardVersion
                  ctx={ctx}
                  card={card}
                  version={{ run: run.id, revision: run.revision, commit: run.commit }}
                />
              )}
              {!!checks.length && (
                <details>
                  <summary>Evidence · {checks.length}</summary>
                  {checks.map((e) => (
                    <button
                      key={e.id}
                      onClick={() => ctx.follow(run.id, 'check', {
                        evidence: e.id,
                        ...(typeof e.task === 'string' ? {task:e.task} : {}),
                        ...(typeof e.attempt === 'string' ? {attempt:e.attempt} : {}),
                      })}
                    >
                      {String(e.label || e.kind || 'Check')} · {String(e.status)}{' '}
                      {e.revision !== run.revision && '· earlier revision'}
                    </button>
                  ))}
                </details>
              )}
            </>
          )}
        </div>
      )}
      {[
        { name: 'Requires', group: needs },
        { name: 'Needed by', group: unlocks },
      ].map(
        ({ name, group }) =>
          group.length > 0 && (
            <div className="board-row" key={name}>
              <small>{name}</small>
              {group.map((c) => (
                <button key={c.id} onClick={() => select(c)}>
                  {cardName(c, links.get(sourceKey(c)))} · {actions[c.decision] || lanes[c.status]}
                </button>
              ))}
            </div>
          ),
      )}
      {!editing && !stale && (
        <BoardCheckpoints key={card.version} {...{ ctx, card, cards, submit }} />
      )}
      <details>
        <summary>History · {card.history.length}</summary>
        {[...card.history].reverse().map((h) => (
          <div className="board-event" key={h.version}>
            <strong>{actions[h.op] || h.op}</strong>
            <small>
              {formatTime(h.at)} · v{h.version} · Batch {h.batch.slice(0, 8)}
            </small>
            {h.imported && (
              <small>
                Markdown snapshot · v{h.imported.version} · {lanes[h.imported.status]}
                {h.imported.decision && ' · ' + actions[h.imported.decision]} · Local review
                required on import
              </small>
            )}
            {h.note && <p>{h.note}</p>}
            {ctx && h.revisionOrigin && links.get('run/' + h.revisionOrigin.run)?.available && (
              <div className="board-row">
                <button onClick={() => ctx.follow(h.revisionOrigin!.run, 'check')}>
                  Original verification · {h.revisionOrigin.commit.slice(0,10)}
                </button>
                {h.revisionRun && links.get('run/' + h.revisionRun)?.available && (
                  <button onClick={() => ctx.follow(h.revisionRun!, 'activity')}>Revision activity</button>
                )}
              </div>
            )}
            {h.checkpoint && <CheckpointEvent checkpoint={h.checkpoint} {...{ cards, select }} />}
            {h.previous && (
              <details>
                <summary>Previous text · v{h.previous.version}</summary>
                <strong>{h.previous.title}</strong>
                <p>{h.previous.body}</p>
                <BoardFacts card={h.previous} />
                {!stale && !editing && card.status !== 'complete' && (
                  <button
                    type="button"
                    onClick={() => {
                      const previous = h.previous!
                      pending.change(card, {
                        title: previous.title,
                        body: previous.body,
                        fields: taskFields(previous),
                        dependencies: card.dependencies,
                        run: card.run,
                        sourceVersion: card.sourceVersion,
                      }, previous.version)
                      edit(true)
                    }}
                  >
                    Restore text as draft
                  </button>
                )}
              </details>
            )}
          </div>
        ))}
      </details>
    </section>
  )
}

export function Board({ ctx }: { ctx: Context }) {
  const cards = useMemo(
    () => (ctx.state.board ?? []).filter((c) => c.project === ctx.project.id),
    [ctx.state.board, ctx.project.id],
  )
  const links = useMemo(
    () => linkedSources(ctx),
    [
      ctx.project,
      ctx.scope.chat,
      ctx.scope.branch,
      ctx.state.runs,
      ctx.state.chats,
      ctx.state.tasks,
      ctx.state.settings,
      ctx.state.messages,
      ctx.state.connector,
    ],
  )
  return (
    <ProjectBoard
      key={boardScope(ctx.project, ctx.scope)}
      ctx={ctx}
      cards={cards}
      links={links}
      save={(items) =>
        ctx.act({
          kind: 'board',
          change: {
            items,
            ...(ctx.project.permission != null ? { permission: ctx.project.permission } : {}),
          },
        })
      }
      insert={ctx.insert}
    />
  )
}

export function ProjectBoard({
  ctx,
  windowDrafts,
  cards: rows,
  links,
  save,
  insert,
  fits,
  messageActions,
  draftActions,
}: {
  ctx?: Context
  windowDrafts?: WindowBoardDrafts
  cards: Card[]
  links: Map<string, Link>
  save: (items: Edit[]) => Promise<unknown>
  insert: (text: string) => void
  fits?: (text: string) => boolean
  messageActions?: (card: Card) => ReactNode
  draftActions?: (items: { card: Card; text: string }[]) => ReactNode
}) {
  const [selected, set] = useState<Record<string, number>>({})
  const pending = useBoardChanges(ctx, windowDrafts)
  const batch = JSON.stringify(
    Object.keys(selected)
      .sort()
      .map((id) => [id, selected[id]]),
  )
  const shared = pending.shared(batch)
  const [filter, search] = useState('')
  const [mode, show] = useState<Mode>()
  const [preview, previewDraft] = useState(false)
  const [individual, decide] = useState(false)
  const [resuming, resume] = useState(false)
  const [error, fail] = useState('')
  const [info, report] = useState('')
  const [onlyDrafts, filterDrafts] = useState(false)
  const cards = useMemo(() => [...rows].sort((a, b) => b.at - a.at), [rows])
  const titles = new Map(cards.map((c) => [c.id, cardName(c, links.get(sourceKey(c)))]))
  const chosen = cards.filter((c) => selected[c.id] != null)
  const notes: Record<string, string> = Object.create(null)
  for (const card of cards) {
    const feedback = pending.feedback(card)
    if (feedback != null) notes[card.id] = feedback
  }
  const hasDraft = (c: Card) => c.draft || c.draftReview || notes[c.id] != null || pending.editor(c)
  const visible = cards.filter(
    (c) =>
      (!onlyDrafts || hasDraft(c)) &&
      [titles.get(c.id), c.body, c.draft, c.decision, c.owner, c.requirements, c.acceptanceCriteria]
        .join(' ')
        .toLowerCase()
        .includes(filter.toLowerCase()),
  )
  const stale =
    chosen.length !== Object.keys(selected).length ||
    chosen.some((c) => selected[c.id] !== c.version)
  const allReview = chosen.every((c) => c.status === 'review')
  const open = chosen.every((c) => c.status !== 'complete')
  const closed = chosen.every((c) => c.status === 'complete')
  const graph = useMemo(() => dependencyGraph(cards, links), [cards, links])
  const editing = chosen.some((c) => pending.editor(c))
  const approvalBlocked = allReview && !graph.canApprove(chosen)
  const ineligible = chosen.filter((c) => !graph.ready.has(c.id))
  const canPrepare = !stale && !editing && !!chosen.length && !ineligible.length
  const submit: Submit = async (items, message) => {
    if (!items.length) return false
    const finish = pending.begin()
    if (!finish) return false
    fail('')
    report('')
    try {
      await save(items)
      report(message)
      return true
    } catch (e) {
      fail(errorText(e))
      return false
    } finally {
      finish()
    }
  }
  function select(items: Card[], prepare = false) {
    if (items.length > 100) {
      fail('Choose up to 100 cards per batch.')
      return
    }
    set(Object.fromEntries(items.map((c) => [c.id, selected[c.id] ?? c.version])))
    resume(false)
    decide(false)
    previewDraft(prepare)
    fail('')
    report('')
  }
  async function saveDecisions(items: Edit[]) {
    if (stale || editing) return
    const requests = items.filter((i) => i.op === 'revise').length
    if (
      !(await submit(
        items,
        items[0]?.op === 'draft' ? 'Review saved for later. No decisions applied.' : 'Saved ' +
          items.length +
          ' decisions.' +
          (requests ? ' Find requested changes under Revision requests.' : ''),
      ))
    )
      return
    for (const item of items) pending.clear({ id: item.entry!, version: item.version! })
    decide(false)
    set({})
  }
  function review(op: Op) {
    const consume = ['draft', 'annotate', 'approve', 'incomplete', 'reject', 'reopen'].includes(op)
    const items: Edit[] = chosen.map((c) => ({
      op,
      ...changes(c),
      ...(consume ? { note: [notes[c.id] ?? c.draft, shared].filter(Boolean).join('\n') } : {}),
    }))
    void submit(items, op === 'draft' ? 'Saved review drafts.' : chosen.length + ' updated.').then(
      (ok) => {
        if (!ok) return
        if (consume) {
          for (const c of chosen) pending.clear(c)
          pending.discard(batch)
        }
        set({})
        previewDraft(false)
      },
    )
  }
  function action(op: Op, disabled = false) {
    return (
      <button
        key={op}
        className={op === 'approve' ? 'primary' : ''}
        disabled={stale || editing || disabled}
        onClick={() => review(op)}
      >
        {actionLabels[op]}
      </button>
    )
  }
  return (
    <fieldset className="board-shell" disabled={pending.busy}>
      <div className="board-row">
        <button className="primary" onClick={() => show('manual')}>
          <Plus />
          Add task
        </button>
        <select
          value={mode && mode !== 'manual' && mode !== 'export' ? mode : ''}
          aria-label="Import tasks"
          onChange={(e) => show((e.target.value as Mode) || undefined)}
        >
          <option value="">Import tasks…</option>
          {(
            (ctx
              ? ['checklist', 'message', 'run', 'connector']
              : ['checklist', 'message']) as Mode[]
          ).map((k) => (
            <option key={k} value={k}>
              {modes[k]}
            </option>
          ))}
        </select>
        <button disabled={!cards.length} onClick={() => show('export')}>
          Export
        </button>
        <span className="grow" />
        <input
          type="search"
          aria-label="Search tasks"
          placeholder="Search tasks"
          value={filter}
          onChange={(e) => search(e.target.value)}
        />
        <button aria-pressed={onlyDrafts} onClick={() => filterDrafts(!onlyDrafts)}>
          Drafts · {cards.filter(hasDraft).length}
        </button>
      </div>
      {error && <p role="alert">{error}</p>}
      {info && <p role="status">{info}</p>}
      <PendingBoardChanges changes={pending} cards={cards} names={titles}
        create={() => show('manual')} resume={(items) => select(items)} />
      {mode && (
        <BoardIntake
          key={mode}
          {...{ ctx, cards, links, chosen, stale, mode, submit, pending }}
          close={() => show(undefined)}
        />
      )}
      {!cards.length && !mode && (
        <p>
          {ctx
            ? 'Start with a task or bring in a checklist, a chat request or an unfinished run.'
            : 'Start with a task or bring in a checklist, a local note or a request from this chat.'}{' '}
          Adding tasks never starts a job.
        </p>
      )}
      {!!cards.length && (
        <BoardGraph {...{ cards, visible, chosen, graph, select }} names={titles} />
      )}
      <RevisionRequests cards={visible} graph={graph} select={select} names={titles} />
      <SavedReviews cards={cards} names={titles} resume={(items) => {
        if (items.some(c => pending.editor(c) || (notes[c.id] != null && notes[c.id] !== c.draft))) {
          fail('Save or discard the unsaved changes on these cards before resuming.')
          return
        }
        select(items)
        resume(true)
        decide(true)
      }} />
      <div className="board-lanes">
        {(Object.keys(lanes) as Lane[]).map((lane) => {
          const items = visible.filter((c) => c.status === lane)
          const Icon = icons[lane]
          return (
            <section className="board-lane" key={lane} data-lane={lane} aria-label={lanes[lane]}>
              <header>
                <Icon />
                <strong>{lanes[lane]}</strong>
                <span>{items.length}</span>
                {items.length > 0 && (
                  <button
                    aria-label={'Select ' + lanes[lane]}
                    onClick={() => select(items.slice(0, 100))}
                  >
                    {items.length > 100 ? 'First 100' : 'All'}
                  </button>
                )}
              </header>
              <div className="board-stack">
                {items.map((c) => {
                  const linked = links.get(sourceKey(c))
                  const name = titles.get(c.id)!
                  return (
                    <article key={c.id} data-selected={!!selected[c.id]}>
                      <input
                        aria-label={'Select ' + name}
                        type="checkbox"
                        checked={!!selected[c.id]}
                        onChange={(e) =>
                          select(
                            e.target.checked ? [...chosen, c] : chosen.filter((t) => t.id !== c.id),
                          )
                        }
                      />
                      <button onClick={() => select([c])} aria-label={'Inspect ' + name}>
                        <span>{name}</span>
                        <small>
                          {[
                            pendingRevision(c) ? actions.revise : c.decision && actions[c.decision],
                            c.owner && 'Owner · ' + c.owner,
                            c.source === 'manual' ? '' : c.source,
                            linked?.status,
                            graph.waiting(c).length ? 'Waiting on ' + graph.waiting(c).length : '',
                            graph.outdated.has(c.id) && 'Prerequisite approved again',
                            isChanged(c, linked) ? 'Source changed' : '',
                            pending.editor(c) && 'Unsaved edit',
                            notes[c.id] != null ? 'Unsaved note' : c.draftReview ? 'Saved review' : c.draft ? 'Draft' : '',
                          ]
                            .filter(Boolean)
                            .join(' · ') || 'v' + c.version}
                        </small>
                      </button>
                    </article>
                  )
                })}
                {!items.length && <small>{filter || onlyDrafts ? 'No matches' : 'Empty'}</small>}
              </div>
            </section>
          )
        })}
      </div>
      {(chosen.length > 0 || stale) && (
        <section className="board-box" aria-label="Review selection">
          <div className="board-row">
            <strong>{chosen.length} selected</strong>
            {chosen.some((c) => !visible.includes(c)) && <small>Includes hidden cards</small>}
            <span className="grow" />
            {!individual && !stale && !editing && chosen.some((c) => c.decision !== 'approve') && (
              <button
                onClick={() => {
                  decide(true)
                  previewDraft(false)
                }}
              >
                Decide individually
              </button>
            )}
            <button onClick={() => select([])}>Clear selection</button>
          </div>
          {stale && (
            <p role="alert">
              Selection changed elsewhere. Recheck before acting.{' '}
              <button
                onClick={() => {
                  decide(false)
                  set(Object.fromEntries(chosen.map((c) => [c.id, c.version])))
                }}
              >
                <RotateCcw />
                Use current versions
              </button>
            </p>
          )}
          {editing && <small>Save or discard the selected task edits before reviewing the saved cards.</small>}
          {individual && !stale && !editing ? (
            <BoardReview
              key={batch + String(resuming)}
              resume={resuming}
              cards={chosen}
              graph={graph}
              names={titles}
              notes={notes}
              write={(id, value) => pending.write(chosen.find(c => c.id === id)!, value)}
              submit={saveDecisions}
              cancel={() => { decide(false); resume(false) }}
            />
          ) : (
            <>
              {chosen.length === 1 && (
                <Detail
                  key={JSON.stringify([chosen[0].id, chosen[0].version])}
                  pending={pending}
                  ready={graph.ready.has(chosen[0].id)}
                  ctx={ctx}
                  messageActions={messageActions}
                  card={chosen[0]}
                  {...{ cards, links, stale }}
                  select={(c) => select([c])}
                  submit={async (items, message) => {
                    if (!(await submit(items, message))) return false
                    set({})
                    return true
                  }}
                />
              )}
              {chosen.length > 1 && (
                <label data-board-edit>
                  Shared feedback
                  <textarea
                    rows={2}
                    value={shared}
                    disabled={stale}
                    onChange={(e) => pending.share(batch, chosen, e.target.value)}
                    placeholder="Append to each selected review"
                  />
                </label>
              )}
              <div className="board-options" data-board-edit>
                {chosen.map((c) => (
                  <label key={c.id}>
                    {chosen.length === 1 ? 'Review note' : titles.get(c.id)}
                    <textarea
                      rows={2}
                      value={notes[c.id] ?? c.draft}
                      disabled={stale}
                      onChange={(e) => pending.write(c, e.target.value)}
                    />
                  </label>
                ))}
              </div>
              <div className="board-row">
                {action('draft')}
                {action(
                  'annotate',
                  chosen.some((c) => !(shared || (notes[c.id] ?? c.draft)).trim()),
                )}
                <button disabled={!canPrepare} onClick={() => previewDraft(!preview)}>
                  <ChevronRight />
                  {preview && canPrepare ? 'Hide revision draft' : 'Prepare revision draft'}
                </button>
              </div>
              {!stale && ineligible.length > 0 && (
                <div className="board-source">
                  <strong>Revision draft paused · {ineligible.length} ineligible</strong>
                  <div className="board-options">
                    {ineligible.map((c) => (
                      <small key={c.id}>
                        {titles.get(c.id)} · {graph.why(c)}
                      </small>
                    ))}
                  </div>
                  {chosen.length > ineligible.length && (
                    <>
                      <small>
                        Shared feedback stays with this selection. Check feedback again after
                        changing the batch.
                      </small>
                      <button
                        type="button"
                        onClick={() => select(chosen.filter((c) => graph.ready.has(c.id)))}
                      >
                        Keep eligible only · {chosen.length - ineligible.length}
                      </button>
                    </>
                  )}
                </div>
              )}
              {preview && canPrepare && (
                <RevisionDraft key={batch} cards={chosen} names={titles}
                  {...{ graph, notes, shared, fits, insert }}
                  draftActions={draftActions ?? (ctx ? items => (
                    <BoardHandoff ctx={ctx} items={items} onSubmitted={() => {
                      for (const { card } of items) pending.clear(card)
                      pending.discard(batch)
                      set({})
                      previewDraft(false)
                      report('Revision branches queued. Open the cards in Working to inspect each branch.')
                    }} />
                  ) : undefined)} />
              )}
              <small>
                Lane and review decisions update board records only. Save feedback before changing
                lanes. Unsaved changes stay with their original card versions.
              </small>
              {allReview && approvalBlocked && (
                <p>Review source changes and approve outstanding prerequisites first.</p>
              )}
              <div className="board-row">
                {open && (
                  <>
                    {allReview && action('approve', approvalBlocked)}
                    {allReview && action('incomplete')}
                    {!allReview && action('review')}
                    {!allReview && chosen.some((c) => c.status !== 'working') && action('working')}
                    {chosen.some((c) => c.status !== 'backlog') && action('backlog')}
                    {action('reject')}
                  </>
                )}
                {closed && action('reopen')}
              </div>
            </>
          )}
        </section>
      )}
    </fieldset>
  )
}
