import { invoke } from '@tauri-apps/api/core'
import { PortableProgress } from './PortableProgress'
import { PortableQuota, type Wait } from './PortableQuota'
import { useImperativeHandle, useMemo, useState, type Ref } from 'react'
import { checkBoardSources, type BoardSource, type DraftTarget } from './PortableBoardAssignments'
import { Check, Plus, RotateCcw, Square, X } from 'lucide-react'
import { ComposerProviders, type ProviderSelection } from './Providers'
import { bytes } from './libraryModel'

type Assignment = {
  board?: BoardSource
  provider?: ProviderSelection
  path: string
  baseline: string
  instruction: string
  content: string | null
  contains: string
}
type FileContents = { text: string | null; baseline: string }
type Change = {
  path: string
  before: FileContents
  after: FileContents
  worker: boolean
  retained?: string
  instruction: string
  contains: string
}
export type EditReview = {
  chat: string
  digest: string
  status: 'ready' | 'applying' | 'applied' | 'reverting'
  changes: Change[]
}
export type PendingAssignments = {
  parallel?: number
  digest: string
  assignments: (Assignment & {
    before: string | null
    retained: boolean
    hold?: string | null
    quota?: Wait | null
  })[]
}
type Props = {
  draftTarget?: Ref<DraftTarget>
  visible?: boolean
  recovery?: PendingAssignments | null
  project: string
  chat: string
  review?: EditReview | null
  busy: boolean
  running?: string
  openChat: (id: string) => void
  perform: (kind: string, work: () => Promise<void>) => Promise<void>
  refresh: () => Promise<void>
  report: (message: string) => void
}
const status = {
  ready: 'Verified proposals',
  applying: 'Apply interrupted',
  applied: 'Applied and verified',
  reverting: 'Restore interrupted',
}
const empty = (): Assignment => ({
  provider: undefined,
  path: '',
  baseline: '',
  instruction: '',
  content: '',
  contains: '',
})

export function PortableRouting({
  project,
  kind,
  disabled,
  slot,
  choice,
  batch,
  change,
}: {
  project: string
  kind: 'chat' | 'batch' | 'file'
  disabled: boolean
  slot: number
  choice?: ProviderSelection
  batch?: ProviderSelection
  change: (p?: ProviderSelection) => void
}) {
  const effective = choice ?? batch
  const label =
    kind === 'chat'
      ? 'Team and fallback'
      : kind === 'batch'
        ? 'Batch routing'
        : 'Worker ' + slot + ' routing'
  return (
    <div className="pt-routing">
      <ComposerProviders
        portable
        project={project}
        role={kind === 'chat' ? 'assistant' : 'implementer'}
        slot={slot}
        capabilities={[kind === 'chat' ? 'tools' : 'text']}
        label={label}
        disabled={disabled}
        {...effective}
        onSelect={(next) => change(next.team || next.order || batch ? next : undefined)}
        onRevision={(revision) => change({ ...effective, revision })}
      />
      {choice && (
        <div className="pr-row">
          <small>
            {choice.order?.length === 0
              ? 'Pause provider work'
              : choice.team || choice.order
                ? 'Provider override'
                : 'Saved policy'}{' '}
            · v{choice.revision}
          </small>
          <button type="button" disabled={disabled} onClick={() => change(undefined)}>
            {kind === 'file' ? 'Use batch routing' : 'Remove override'}
          </button>
        </div>
      )}
    </div>
  )
}

type Report = {
  digest: string
  status: EditReview['status']
  checkedAt: number
  files: {
    path: string
    disk: 'original' | 'replacement' | null
    conflict: string | null
    format: string | null
    invalid: string | null
    advice: string | null
  }[]
}

// Keep line endings in the comparison. Cap the LCS table before allocating
// it, so thousands of tiny lines cannot stall the review on a laptop.
export function reviewDiff(from: string | null, to: string | null) {
  const split = (value: string | null) => value?.match(/[^\n]*\n|[^\n]+$/g) ?? []
  const a = split(from),
    b = split(to)
  let start = 0,
    endA = a.length,
    endB = b.length
  while (start < endA && start < endB && a[start] === b[start]) start++
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA--
    endB--
  }
  const width = endB - start + 1
  const cells = (endA - start + 1) * width
  const table = cells <= 1_000_000 ? new Uint16Array(cells) : undefined
  const at = (i: number, j: number) => (i - start) * width + j - start
  if (table) {
    for (let i = endA - 1; i >= start; i--)
      for (let j = endB - 1; j >= start; j--) {
        const k = at(i, j)
        table[k] =
          a[i] === b[j] ? 1 + table[k + width + 1] : Math.max(table[k + 1], table[k + width])
      }
  }
  const groups: { mark: string; text: string }[] = []
  let added = 0,
    removed = 0
  function emit(mark: string, text: string) {
    const prior = groups.at(-1)
    if (prior?.mark === mark) prior.text += text
    else groups.push({ mark, text })
  }
  function line(mark: string, value: string) {
    if (mark === '+') added++
    if (mark === '-') removed++
    // Expose CR and the final newline explicitly, even on a whitespace-only edit.
    const text = value
      .replace(/\r/g, '␍')
      .replace(
        /[\u202a-\u202e\u2066-\u2069]/g,
        (c) => '⟨U+' + c.charCodeAt(0).toString(16).toUpperCase() + '⟩',
      )
    emit(mark, mark + ' ' + text + (value.endsWith('\n') ? '' : '  ⟨no final newline⟩\n'))
  }
  let i = start,
    j = start
  function context() {
    emit('@', '@@ −' + (Math.max(0, i - 2) + 1) + ' +' + (Math.max(0, j - 2) + 1) + ' @@\n')
    for (let k = Math.max(0, i - 2); k < i; k++) line(' ', a[k])
  }
  context()
  while (i < endA || j < endB) {
    if (table && i < endA && j < endB && a[i] === b[j]) {
      const previous = i
      while (i < endA && j < endB && a[i] === b[j]) {
        i++
        j++
      }
      const skip = i - previous > 4
      for (let k = previous; k < (skip ? previous + 2 : i); k++) line(' ', a[k])
      if (skip) context()
    } else if (i < endA && (j === endB || !table || table[at(i + 1, j)] >= table[at(i, j + 1)])) {
      line('-', a[i++])
    } else line('+', b[j++])
  }
  for (let k = endA; k < Math.min(endA + 2, a.length); k++) line(' ', a[k])
  return { added, removed, groups, coarse: !table }
}

function ConflictComparison({
  chat,
  busy,
  perform,
  path,
  expected,
}: Pick<Props, 'chat' | 'busy' | 'perform'> & { path: string; expected: string | null }) {
  const [comparison, compare] = useState<ReturnType<typeof reviewDiff>>()
  function read() {
    void perform('read', async () => {
      compare(undefined)
      const file = await invoke<FileContents>('portable_file', { chat, path })
      compare(reviewDiff(expected, file.text))
    })
  }
  return (
    <>
      <button disabled={busy} onClick={read}>
        Compare disk contents
      </button>
      {comparison &&
        (comparison.added || comparison.removed ? (
          <>
            <p>
              Reviewed baseline → disk snapshot · +{comparison.added} −{comparison.removed} lines
            </p>
            <pre className="pt-diff" tabIndex={0} aria-label={path + ' external changes'}>
              {comparison.groups.map((g, i) => (
                <span key={i} data-mark={g.mark}>
                  {g.text}
                </span>
              ))}
            </pre>
          </>
        ) : (
          <p>Text matches. Recheck the file state and permissions before continuing.</p>
        ))}
    </>
  )
}

function ReviewFiles({
  review,
  busy,
  perform,
  refresh,
}: Pick<Props, 'busy' | 'perform' | 'refresh'> & { review: EditReview }) {
  const { chat, status, digest, changes } = review
  const undo = status === 'applied' || status === 'reverting'
  const [report, show] = useState<Report>()
  const [error, fail] = useState('')
  const stale = !!error || report?.files.some((f) => !f.disk || !!f.conflict)
  const invalid = report?.files.some((f) => !!f.invalid)
  const diffs = useMemo(
    () =>
      changes.map(({ before, after }) =>
        undo ? reviewDiff(after.text, before.text) : reviewDiff(before.text, after.text),
      ),
    [changes, undo],
  )
  async function verify() {
    show(undefined)
    fail('')
    try {
      const result = await invoke<Report>('portable_verify_review', { chat, digest, status })
      if (
        result.digest !== digest ||
        result.status !== status ||
        result.files.length !== changes.length ||
        result.files.some((file, i) => file.path !== changes[i].path)
      )
        throw Error('The review changed. Reload it before continuing.')
      show(result)
    } catch (e) {
      fail(String(e))
    }
  }
  function decide(op: 'apply' | 'undo' | 'discard') {
    void perform('decide', async () => {
      try {
        await invoke('portable_decide', { chat, op, digest, status })
      } catch (e) {
        if (op !== 'discard') await verify()
        throw e
      } finally {
        await refresh()
      }
    })
  }
  return (
    <>
      <div className="pt-buttons">
        <strong>
          {undo ? 'Undo' : 'Batch'} · {changes.length} {changes.length === 1 ? 'file' : 'files'} ·{' '}
          {changes.filter((c) => c.before.text === null).length} {undo ? 'to remove' : 'new'}
        </strong>
        <button disabled={busy} onClick={() => void perform('verify', verify)}>
          Check files now
        </button>
        {error && (
          <button disabled={busy} onClick={() => void perform('refresh', refresh)}>
            Reload review
          </button>
        )}
      </div>
      <small>
        Checks the saved proposals and current files locally. No worker, project command or test
        suite runs. File versions and permissions are checked again before writing.
      </small>
      {error && <p role="alert">{error}</p>}
      {report && (
        <div role={stale || invalid ? 'alert' : 'status'}>
          Checked {new Date(report.checkedAt).toLocaleString()} ·{' '}
          {stale
            ? 'Files changed or are unavailable. Local edits are preserved. Review the affected files below, then recheck.'
            : invalid
              ? 'A saved proposal failed validation. Review the affected file below.'
              : 'All reviewed file states match.'}
        </div>
      )}
      {changes.map((change, i) => {
        const diff = diffs[i],
          result = report?.files[i]
        const before = change.before.text,
          after = change.after.text
        const from = undo ? after : before,
          to = undo ? before : after
        const size = (value: string | null) => (value === null ? 'absent' : bytes(value) + ' bytes')
        return (
          <section key={change.path}>
            <h3>
              {i + 1} · {change.path}
            </h3>
            <small>
              {change.worker
                ? 'Model worker'
                : change.retained
                  ? 'Retained worker proposal'
                  : 'Local replacement'}{' '}
              ·{' '}
              {before === null
                ? undo
                  ? 'Remove created file'
                  : 'New file'
                : undo
                  ? 'Restore original'
                  : 'Existing file'}{' '}
              · {size(from)} → {size(to)}
            </small>
            {(change.instruction || change.retained) && (
              <p>{change.instruction || change.retained}</p>
            )}
            {result && (
              <div className="pt-check">
                {result.conflict ? (
                  <>
                    <p role="alert">
                      {result.conflict}{' '}
                      {status === 'ready'
                        ? 'Save a copy of the replacement before discarding and reloading this file.'
                        : 'Keep a copy of any outside edits before restoring the reviewed file state.'}
                    </p>
                    <ConflictComparison
                      {...{ chat, busy, perform }}
                      path={change.path}
                      expected={from}
                    />
                  </>
                ) : (
                  <strong>
                    On disk ·{' '}
                    {result.disk === 'original'
                      ? before === null
                        ? 'File absent'
                        : 'Original'
                      : 'Replacement'}
                  </strong>
                )}
                {result.invalid ? (
                  <p role="alert">{result.invalid}</p>
                ) : (
                  result.format && <div>Proposal check · {result.format}</div>
                )}
                {result.advice && <p className="pt-advice">{result.advice}</p>}
              </div>
            )}
            <div>
              <strong>
                {undo ? 'Undo diff' : 'Proposed diff'} · +{diff.added} −{diff.removed} lines
              </strong>
              {diff.coarse && <small> · Large edit shown as one replacement block</small>}
              <pre tabIndex={0} className="pt-diff" aria-label={change.path + ' line changes'}>
                {diff.groups.map((g, k) => (
                  <span key={k} data-mark={g.mark}>
                    {g.text}
                  </span>
                ))}
              </pre>
            </div>
            <details>
              <summary>Full file comparison</summary>
              <div className="pt-images">
                {(undo ? (['after', 'before'] as const) : (['before', 'after'] as const)).map(
                  (side) => (
                    <div key={side}>
                      <strong>{side === 'before' ? 'Original' : 'Replacement'}</strong>
                      <pre tabIndex={0} aria-label={change.path + ' ' + side}>
                        {change[side].text ?? 'File absent'}
                      </pre>
                    </div>
                  ),
                )}
              </div>
            </details>
            <div className="pt-check">
              <Check aria-hidden />
              Staged proposal · UTF-8 and size · credential scan · no conflict markers · staged
              bytes
              {change.path.toLowerCase().endsWith('.json') ? ' · valid JSON' : ''}
              {change.contains ? ' · required text found' : ''}
            </div>
            {change.contains && <pre>{change.contains}</pre>}
          </section>
        )
      })}
      <small>Review ID · {digest}</small>
      <div className="pt-buttons">
        {!undo && (
          <button
            disabled={busy || stale || invalid}
            className="primary"
            onClick={() => decide('apply')}
          >
            {status === 'ready' ? 'Apply reviewed changes…' : 'Finish applying…'}
          </button>
        )}
        {status === 'ready' ? (
          <button disabled={busy} onClick={() => decide('discard')}>
            Discard proposals…
          </button>
        ) : (
          <button disabled={busy || stale} onClick={() => decide('undo')}>
            <RotateCcw />
            {status === 'applied' ? 'Undo latest batch…' : 'Restore originals…'}
          </button>
        )}
      </div>
    </>
  )
}

export function PortableEdits({
  draftTarget,
  visible = true,
  project,
  chat,
  review,
  recovery,
  busy,
  running,
  openChat,
  perform,
  refresh,
  report,
}: Props) {
  const [tasks, set] = useState<Assignment[]>([empty()])
  const [provider, route] = useState<ProviderSelection>()
  const [before, remember] = useState<Record<string, string | null>>({})
  const [parallel, limit] = useState(3)
  const [next, compose] = useState(false)
  const [restored, mark] = useState<string>()
  const waiting = !!recovery && restored !== recovery.digest
  useImperativeHandle(draftTarget, () => ({
    hasDraft: () => tasks.some((task) => !!(
      task.board || task.path || task.instruction || task.contains || task.content
    )),
    append(scope, conversation, items) {
      if (
        scope !== project ||
        chat !== conversation ||
        busy ||
        running ||
        recovery ||
        (review && review.status !== 'applied')
      )
        throw Error('Finish the current work before adding assignments.')
      // Only trim trailing placeholders. Team presets can depend on the worker slot.
      const prior = tasks.slice(
        0,
        tasks.findLastIndex((t) => !!(t.path || t.baseline || t.board)) + 1,
      )
      if (items.length + prior.length > 8)
        throw Error(
          'Only ' +
            (8 - prior.length) +
            ' assignments available. Choose fewer cards or remove an assignment in Changes.',
        )
      if (items.some((item) => prior.some((t) => t.board?.id === item.board.id)))
        throw Error('A selected card already has an assignment. Review it in Changes first.')
      set([...prior, ...items.map((item) => ({ ...empty(), ...item, content: null }))])
      compose(true)
    },
  }))
  function restore(saved: PendingAssignments) {
    remember(Object.fromEntries(saved.assignments.map((t) => [t.baseline, t.before])))
    set(
      saved.assignments.map((t) => ({
        path: t.path,
        baseline: t.baseline,
        content: t.content,
        contains: t.contains,
        instruction: t.content === null ? t.instruction : '',
        provider: t.content === null ? (t.provider ?? undefined) : undefined,
      })),
    )
    route(undefined)
    limit(saved.parallel ?? 3)
    mark(saved.digest)
    compose(true)
  }
  function discard(saved: PendingAssignments) {
    void perform('discard', async () => {
      if (await invoke<boolean>('portable_clear_assignments', { chat, digest: saved.digest })) {
        mark(undefined)
        set([empty()])
        remember({})
        route(undefined)
        await refresh()
      }
    })
  }
  const workers = tasks.filter((t) => t.content === null).length
  const paths = tasks.map((t) => t.path.toLowerCase()).filter(Boolean)
  const duplicate = new Set(paths).size !== paths.length
  const complete = tasks.every(
    (t) =>
      t.baseline &&
      bytes(t.contains) <= 512 &&
      (t.content === null
        ? bytes(t.instruction) <= 4096 && t.instruction.trim()
        : bytes(t.content) <= 16384 && t.content.trim() && t.content !== before[t.baseline]),
  )
  // Browsers expose textarea line breaks as LF even for CRLF input.
  function usesCRLF(t: Assignment) {
    const text = before[t.baseline]
    return !!text && text.includes('\r\n') && !text.replaceAll('\r\n', '').match(/[\r\n]/)
  }
  function update(index: number, part: Partial<Assignment>) {
    if (workers === 1 && tasks[index].content === null && typeof part.content === 'string')
      route(undefined)
    set((rows) => rows.map((t, i) => (i === index ? { ...t, ...part } : t)))
  }
  function read(index: number) {
    const { path } = tasks[index]
    void perform('read', async () => {
      const file = await invoke<FileContents>('portable_file', { chat, path })
      remember((old) => ({ ...old, [file.baseline]: file.text }))
      update(
        index,
        tasks[index].board
          ? { baseline: file.baseline }
          : { ...empty(), path, content: file.text ?? '', baseline: file.baseline },
      )
    })
  }
  function stage() {
    void perform('stage', async () => {
      if (waiting) return
      await checkBoardSources(
        project,
        chat,
        tasks.flatMap((t) => (t.board ? [t.board] : [])),
      )
      const assignments = tasks.map(({ provider, board, ...task }) => {
        if (task.content !== null) return board ? { ...task, instruction: '' } : task
        return provider ? { ...task, provider } : task
      })
      let declined = false
      try {
        declined = !(await invoke<boolean>('portable_stage', {
          chat,
          tasks: assignments,
          ...(recovery ? { recovery: recovery.digest } : {}),
          ...(workers && parallel !== 3 ? { parallel } : {}),
          ...(workers && provider ? { provider } : {}),
        }))
        if (!declined) {
          mark(undefined)
          route(undefined)
          set([empty()])
          remember({})
          compose(false)
        }
      } finally {
        if (!declined) await refresh()
      }
    })
  }
  const show = review && (review.status !== 'applied' || (!next && !recovery))
  return (
    <section className="pt-edits" aria-label="Isolated changes">
      {running && (
        <div className="pt-running" role="status">
          Assignments · One attempt per worker
          <button
            onClick={() =>
              void invoke('portable_stop', { chat: running }).catch((e) => report(String(e)))
            }
          >
            <Square /> Stop
          </button>
        </div>
      )}
      {running === chat && (
        <PortableProgress key={JSON.stringify([project, chat])} project={project} chat={chat} />
      )}
      {recovery && !show && !running && (
        <section className="pt-retained" aria-label="Saved assignments">
          <h2>{waiting ? 'Saved assignments' : 'Recovered assignments'}</h2>
          {visible && recovery.assignments.some((t) => t.quota && t.content === null) && (
            <PortableQuota
              key={recovery.digest}
              {...{ project, chat, busy, perform }}
              saved={recovery}
            />
          )}
          {waiting ? (
            <>
              <p>
                Restore the last saved batch to review it. Completed proposals return as local
                replacements. Only unfinished workers need another request.
              </p>
              <ul>
                {recovery.assignments.map((t) => (
                  <li key={t.path}>
                    {t.path} ·{' '}
                    {t.retained
                      ? 'Verified proposal'
                      : t.content === null
                        ? t.hold || 'Pending worker'
                        : 'Local edit'}
                  </li>
                ))}
              </ul>
              <div className="pt-buttons">
                <button disabled={busy} className="primary" onClick={() => restore(recovery)}>
                  Restore assignments
                </button>
                <button disabled={busy} onClick={() => discard(recovery)}>
                  Discard saved assignments…
                </button>
              </div>
            </>
          ) : (
            <p>
              Review the saved text and routing before continuing. Reset any file that changed on
              disk. Starting a revised batch replaces this checkpoint.
            </p>
          )}
        </section>
      )}
      {running ? null : show ? (
        <div className="pt-review">
          <h2>{status[review.status]}</h2>
          <p>
            {review.status === 'ready'
              ? 'Review the proposed changes and check the current files before applying.'
              : review.status === 'applied'
                ? 'Originals are kept in the local journal. Undo checks the current files before restoring.'
                : 'Some files may already have changed. Confirm the same batch again to finish or restore from the saved originals. Other edits are preserved.'}
          </p>
          {review.chat !== chat ? (
            <button disabled={busy} onClick={() => openChat(review.chat)}>
              Open original chat to review
            </button>
          ) : (
            <ReviewFiles
              key={JSON.stringify([review.digest, review.status])}
              {...{ review, busy, perform, refresh }}
            />
          )}
          {review.status === 'applied' && (
            <button disabled={busy} onClick={() => compose(true)}>
              <Plus /> New changes
            </button>
          )}
        </div>
      ) : waiting ? null : (
        <>
          <h2>Prepare changes</h2>
          <p>
            Choose up to eight distinct text files, each at most 16 KiB. Assign separate workers or
            write local replacements. New files need an existing parent folder.
          </p>
          {workers > 1 && (
            <div className="pt-buttons">
              <label>
                Max simultaneous workers
                <select
                  disabled={busy}
                  value={parallel}
                  onChange={(e) => limit(Number(e.target.value))}
                >
                  {Array.from({ length: 8 }, (_, i) => (
                    <option key={i + 1} value={i + 1}>
                      {i + 1}
                    </option>
                  ))}
                </select>
              </label>
              <small>
                Up to {Math.min(workers, parallel)} at once · {workers} total requests
              </small>
            </div>
          )}
          {workers > 0 && (
            <PortableRouting
              project={project}
              kind="batch"
              disabled={busy}
              slot={tasks.findIndex((t) => t.content === null) + 1}
              choice={provider}
              change={route}
            />
          )}
          {tasks.map((task, index) => (
            <fieldset key={index} disabled={busy}>
              <legend>Assignment {index + 1}</legend>
              {task.board && (
                <small>
                  Board · {task.board.title} · v{task.board.versions.get(task.board.id)} · Unsent.
                  Review this assignment here. Board decisions are separate.
                </small>
              )}
              <div className="pt-buttons">
                <label>
                  Project file
                  <input
                    aria-label={'Project file ' + (index + 1)}
                    value={task.path}
                    placeholder="docs/guide.md"
                    maxLength={300}
                    disabled={!!task.baseline}
                    onChange={(e) => update(index, { path: e.target.value })}
                  />
                </label>
                {task.baseline ? (
                  <button
                    onClick={() =>
                      update(
                        index,
                        task.board
                          ? { path: '', baseline: '', content: null, contains: '' }
                          : empty(),
                      )
                    }
                  >
                    Reset file
                  </button>
                ) : (
                  <button disabled={!task.path.trim()} onClick={() => read(index)}>
                    Load file
                  </button>
                )}
                {(tasks.length > 1 || task.board) && (
                  <button
                    aria-label={'Remove assignment ' + (index + 1)}
                    onClick={() => {
                      if (workers === 1 && task.content === null) route(undefined)
                      set(tasks.length === 1 ? [empty()] : tasks.filter((_, i) => i !== index))
                    }}
                  >
                    <X />
                  </button>
                )}
              </div>
              {task.baseline && (
                <>
                  <small>
                    {before[task.baseline] === null
                      ? 'New file · nothing will be overwritten'
                      : 'Original loaded · stale changes will be blocked'}
                  </small>
                  {recovery?.assignments.some(
                    (v) =>
                      v.retained &&
                      v.path === task.path &&
                      v.baseline === task.baseline &&
                      v.content === task.content &&
                      v.contains === task.contains,
                  ) && <small>Verified proposal · No new worker request for this file</small>}
                  <label>
                    Method
                    <select
                      value={task.content === null ? 'worker' : 'local'}
                      onChange={(e) =>
                        update(index, {
                          content:
                            e.target.value === 'worker' ? null : (before[task.baseline] ?? ''),
                          instruction: task.board ? task.instruction : '',
                          provider: task.board ? task.provider : undefined,
                        })
                      }
                    >
                      <option value="local">Local edit</option>
                      <option value="worker">Model worker</option>
                    </select>
                  </label>
                </>
              )}
              {task.content === null ? (
                <>
                  <label>
                    Worker instruction
                    <textarea
                      rows={3}
                      maxLength={4096}
                      value={task.instruction}
                      onChange={(e) => update(index, { instruction: e.target.value })}
                    />
                  </label>
                  <PortableRouting
                    key={task.baseline}
                    project={project}
                    kind="file"
                    disabled={busy}
                    slot={index + 1}
                    batch={provider}
                    choice={task.provider}
                    change={(provider) => update(index, { provider })}
                  />
                </>
              ) : (
                task.baseline && (
                  <label>
                    Replacement
                    <textarea
                      rows={6}
                      spellCheck={false}
                      maxLength={16384}
                      value={task.content.replaceAll('\r\n', '\n')}
                      onChange={(e) =>
                        update(index, {
                          content: usesCRLF(task)
                            ? e.target.value.replaceAll('\n', '\r\n')
                            : e.target.value,
                        })
                      }
                    />
                  </label>
                )
              )}
              {task.content === null ? (
                <small>{bytes(task.instruction)} / 4096 instruction bytes</small>
              ) : (
                task.baseline && (
                  <small>
                    {bytes(task.content)} / 16384 bytes
                    {usesCRLF(task) ? ' · Preserving CRLF on edit' : ''}
                  </small>
                )
              )}
              {task.baseline && (
                <>
                  <label>
                    Required text (optional)
                    <input
                      maxLength={512}
                      value={task.contains}
                      onChange={(e) => update(index, { contains: e.target.value })}
                    />
                  </label>
                  {bytes(task.contains) > 512 && (
                    <small role="alert">Required text exceeds 512 bytes.</small>
                  )}
                </>
              )}
            </fieldset>
          ))}
          {duplicate && <p role="alert">Choose distinct paths for independent work.</p>}
          <div className="pt-buttons">
            {tasks.length < 8 && (
              <button disabled={busy} onClick={() => set([...tasks, empty()])}>
                <Plus />
                Add assignment
              </button>
            )}
            <button className="primary" disabled={busy || duplicate || !complete} onClick={stage}>
              {workers
                ? 'Approve ' + workers + ' worker request' + (workers === 1 ? '' : 's') + '…'
                : 'Verify local changes'}
            </button>
            {review && (
              <button disabled={busy} onClick={() => compose(false)}>
                Previous review
              </button>
            )}
          </div>
          <small>
            {workers
              ? 'Each read-only proposal can run for up to three minutes. File contents and instructions go to the provider after approval. Usage charges may apply.'
              : 'Local editing and verification use no model.'}{' '}
            Applying changes requires a separate confirmation.
          </small>
        </>
      )}
    </section>
  )
}
