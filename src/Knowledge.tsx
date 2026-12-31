import { invoke } from '@tauri-apps/api/core'
import { useLayoutEffect, useRef, useState } from 'react'
import {
  ArrowLeft,
  BookOpen,
  ChevronRight,
  FileText,
  Pin,
  Plus,
  RotateCw,
  Search,
  Wrench,
  X,
} from 'lucide-react'
import type { Context } from './App'
import { bytes, type Catalog as LibraryCatalog } from './libraryModel'
import { enabled } from './Plugins'
import { errorText, formatTime } from './model'
import './knowledge.css'

type Recovery = { attempt: string; at: number; local: boolean } & (
  | { status: 'completed' }
  | { status: 'verified'; revision: number; receipt: string; evidence: string; commit: string }
)
type Item = {
  id: string
  digest: string
  revision: number
  at: number
  pinned: boolean
  edited: boolean
  title: string
  body: string
  kind: 'note' | 'instruction' | 'onboarding' | 'tool' | 'engine' | 'failure' | 'decision'
  origin: 'manual' | 'file' | 'failure' | 'decision'
  source?: string
  line?: number
  sourceDigest?: string
  metadataOnly?: boolean
  signals?: { version?: string; dotnet?: boolean }
  comparison?: { title?: string; body: string; line?: number; source?: string; digest: string }
  record?: string
  run?: string
  history?: {
    count: number
    last: string
    task: string
    revision: number
    outcome?: Recovery | null
  }
  freshness: 'current' | 'stale' | 'missing' | 'manual'
}
type Catalog = { items: Item[]; refreshedAt: number | null; partial: boolean; canScan: boolean }
type Draft = Pick<Item, 'title' | 'body' | 'pinned'> & Partial<Pick<Item, 'id' | 'digest'>>
const groups = {
  guide: 'Project guide',
  decision: 'Decisions',
  failure: 'Issues & solutions',
  tool: 'Tools & engines',
  note: 'Notes',
}
type Group = keyof typeof groups
const section: Record<Item['kind'], Group> = {
  instruction: 'guide',
  onboarding: 'guide',
  tool: 'tool',
  engine: 'tool',
  failure: 'failure',
  decision: 'decision',
  note: 'note',
}
const labels: Record<Item['kind'], string> = {
  instruction: 'Instructions',
  onboarding: 'Onboarding',
  tool: 'Tool',
  engine: 'Engine',
  failure: 'Issue',
  decision: 'Decision',
  note: 'Note',
}
const freshness = {
  current: 'Source current',
  stale: 'Source changed',
  missing: 'Source missing',
  manual: 'Manual note',
}
const outdated = (row: Item) => row.freshness === 'stale' || row.freshness === 'missing'
const keyOf = ({ id, digest }: Item) => ({ id, digest })
function confidence(row: Item) {
  if (outdated(row))
    return 'Review needed. The saved reference no longer matches an available source.'
  if (row.edited || row.origin === 'manual')
    return 'Owner note. Its contents have not been independently checked.'
  if (row.origin === 'failure')
    return row.history?.outcome?.status === 'verified'
      ? 'Verified integration for this revision. The cause of recovery is unconfirmed.'
      : 'Observed failure. A verified repair has not been established.'
  if (row.origin === 'decision') return 'Recorded decision in this conversation.'
  if (row.metadataOnly) return 'Only the file signature and metadata were checked.'
  if (row.kind === 'tool' || row.kind === 'engine')
    return 'Inferred from a project file. Installation is checked separately.'
  return 'Direct excerpt from the current source. Instructions have not been run.'
}
// A link may disappear while the notebook is open. Treat the native result
// as an upper bound and drop claims invalidated by a newer desktop snapshot.
function currentEvidence(item: Item, ctx: Context): Item {
  const h = item.history
  const retry = h?.outcome
  if (!h || !retry) return item
  const { scope, state } = ctx
  const matches = (r: { project?: string; chat?: string; run?: string }) =>
    r.project === scope.project && r.chat === scope.chat && r.run === item.run
  const run = state.runs.find(
    (r) =>
      r.id === item.run &&
      r.project === scope.project &&
      r.chat === scope.chat &&
      r.branch === scope.branch &&
      !r.side &&
      !r.background &&
      r.permission === ctx.project.permission,
  )
  const valid =
    run &&
    state.attempts.some(
      (a) =>
        matches(a) &&
        a.branch === scope.branch &&
        a.id === retry.attempt &&
        a.task === h.task &&
        a.revision === h.revision &&
        a.status === 'completed',
    ) &&
    state.tasks.some(
      (t) =>
        matches(t) &&
        t.id === h.task &&
        t.revision === h.revision &&
        t.status === 'completed' &&
        t.branch === scope.branch,
    )
  if (!valid || !run) return { ...item, history: { ...h, outcome: null } }
  if (retry.status !== 'verified') return item
  const receipt = state.receipts.find(
    (r) =>
      matches(r) &&
      r.id === retry.receipt &&
      r.kind === 'integration' &&
      r.commit === retry.commit &&
      r.tree === run.testedTree &&
      r.workspace,
  )
  if (
    run.status === 'completed' &&
    run.technical === 'verified' &&
    run.revision === retry.revision &&
    run.commit === retry.commit &&
    receipt &&
    state.evidence.some(
      (e) =>
        matches(e) &&
        e.id === retry.evidence &&
        e.revision === run.revision &&
        e.kind === 'workspace' &&
        e.tree === receipt.tree &&
        e.workspace === receipt.workspace &&
        e.status === 'passed' &&
        e.accessible === true,
    )
  )
    return item
  return {
    ...item,
    history: {
      ...h,
      outcome: { status: 'completed', attempt: retry.attempt, at: retry.at, local: retry.local },
    },
  }
}
function recoveryLabel(row: Item) {
  const history = row.history
  if (!history) return ''
  const result =
    history.outcome?.status === 'verified'
      ? 'Verified recovery'
      : history.outcome
        ? 'Retry completed'
        : 'No confirmed recovery'
  return (
    history.count + (history.count === 1 ? ' failed attempt' : ' failed attempts') + ' · ' + result
  )
}
const where = (row: Item) =>
  row.source
    ? row.source + (row.line ? ' · Line ' + row.line : '')
    : row.origin === 'manual'
      ? 'Local note'
      : row.origin === 'decision'
        ? 'Design decision'
        : row.origin === 'failure'
          ? 'Failed attempt'
          : 'Project file'
const isRelative = (path: string) =>
  !path.includes(':') && !path.split(/[\\/]/).some((p) => !p || p === '.' || p === '..')
const toolNames: Record<string, string> = {
  git: 'Git',
  node: 'Node.js',
  cargo: 'Rust and Cargo',
  godot: 'Godot',
  python: 'Python',
  blender: 'Blender',
  codex: 'Codex CLI',
  ffmpeg: 'FFmpeg',
  ffprobe: 'FFprobe',
  pdftotext: 'PDF text extraction',
  unity: 'Unity',
  unreal: 'Unreal Engine',
  dotnet: '.NET',
  go: 'Go',
  cmake: 'CMake',
  deno: 'Deno',
  maven: 'Maven',
  gradle: 'Gradle',
  make: 'Make',
}
const manifestTools: Record<string, string> = {
  'package.json': 'node',
  'cargo.toml': 'cargo',
  'pyproject.toml': 'python',
  'requirements.txt': 'python',
  'blender_manifest.toml': 'blender',
  'projectsettings/projectversion.txt': 'unity',
  'go.mod': 'go',
  'cmakelists.txt': 'cmake',
  'deno.json': 'deno',
  'pom.xml': 'maven',
  'build.gradle.kts': 'gradle',
  'build.gradle': 'gradle',
  makefile: 'make',
}

function ProjectSkills({ ctx }: { ctx: Context }) {
  const [rows, show] = useState<{ id: string; title: string; source: string; shared: boolean }[]>()
  const [busy, wait] = useState(false)
  const [error, fail] = useState('')
  const [partial, warn] = useState(false)
  async function discover() {
    if (busy) return
    wait(true)
    fail('')
    show(undefined)
    try {
      const library = await invoke<LibraryCatalog>('library', {
        request: { ...ctx.scope, permission: ctx.project.permission, op: 'list' },
      })
      warn(!!library.skipped)
      show(
        library.items
          .filter((item) => item.kind === 'skill')
          .map((item) => ({
            id: item.id,
            title: item.title,
            source:
              item.source || (item.scope === 'chat' ? 'This conversation' : 'Project library'),
            shared:
              !item.source &&
              !!ctx.project.trusted &&
              library.canShare &&
              item.shared === ctx.project.permission,
          })),
      )
    } catch (e) {
      fail(errorText(e))
    } finally {
      wait(false)
    }
  }
  return (
    <>
      <strong>Skills for this project</strong>
      <small>Find available instructions without applying them or changing worker access.</small>
      <div className="kn-row">
        <button type="button" disabled={busy} onClick={discover}>
          {busy ? 'Checking skills…' : rows ? 'Refresh skills' : 'Find skills'}
        </button>
        <button type="button" onClick={() => ctx.panel('library')}>
          Open skills and prompts
        </button>
      </div>
      {error && <small role="alert">{error}</small>}
      {rows && (
        <>
          <small role="status">
            {rows.length} found · {rows.filter((s) => s.shared).length} shared at last check
            {partial ? ' · Some files were skipped.' : ''}
          </small>
          {rows.slice(0, 8).map((row) => (
            <div className="kn-line" key={row.id}>
              <span>
                {row.title}
                <small> · {row.source}</small>
              </span>
              <span>{row.shared ? 'Shared' : 'Not shared'}</span>
            </div>
          ))}
          {rows.length > 8 && <small>Open the library to see all {rows.length} skills.</small>}
        </>
      )}
    </>
  )
}

function Discovery({ ctx, items, refreshed }: { ctx: Context; items: Item[]; refreshed: boolean }) {
  const { cap, project } = ctx
  const matches = items.filter((i) => i.origin === 'file' && i.freshness === 'current')
  const sources = new Set(matches.map((i) => i.source?.toLowerCase()))
  const relevant = new Set<string>()
  if (project.git) relevant.add('git')
  for (const source of sources) {
    if (source && Object.hasOwn(manifestTools, source)) relevant.add(manifestTools[source])
    if (source?.endsWith('.uproject')) relevant.add('unreal')
    if (source?.endsWith('.csproj')) relevant.add('dotnet')
  }
  const registered =
    !refreshed && !project.personal
      ? new Map([
          ['Godot', 'godot'],
          ['Blender', 'blender'],
          ['Rust', 'cargo'],
          ['Node', 'node'],
        ]).get(project.kind ?? '')
      : undefined
  if (registered) relevant.add(registered)
  if (sources.has('project.godot')) relevant.add('godot')
  if (Array.from(sources).some((s) => s?.endsWith('.blend'))) relevant.add('blender')
  if (matches.some((i) => i.signals?.dotnet)) relevant.add('dotnet')
  const inventory = cap?.inventory ?? {}
  const missing = Array.from(relevant).filter((id) => inventory[id]?.owner === 'missing')
  const tools = [
    ...new Set([...relevant, ...Object.keys(inventory), ...Object.keys(cap?.tools ?? {})]),
  ]
  const extensions = ['godot', 'blender']
    .filter((id) => relevant.has(id))
    .map((id) => ({ id, name: toolNames[id] }))
  if (project.extensionMatch && project.provider?.digest && !project.personal) {
    extensions.push({ id: 'extension', name: project.provider.name || 'Project adapter' })
    if (project.provider.connector)
      extensions.push({ id: 'connector', name: project.provider.connector.name })
  }
  return (
    <details className="kn-discovery">
      <summary>
        <Wrench />
        Tools & extensions <small>{relevant.size} project matches</small>
        {missing.length > 0 && <small className="kn-warn">{missing.length} missing</small>}
      </summary>
      <div className="kn-stack">
        <small>
          Project files suggest which tools you might need. Installation status comes from the
          desktop inventory.
        </small>
        {registered && (
          <small>
            {toolNames[registered]} was suggested when the folder was added. Refresh sources to
            check current requirements.
          </small>
        )}
        {missing.length > 0 && (
          <small className="kn-warn">
            Check {missing.map((id) => toolNames[id] ?? id).join(', ')} in tool settings before
            running project checks.
          </small>
        )}
        {matches
          .filter((i) => i.signals?.version)
          .map((i) => (
            <small key={i.id}>
              {where(i)} ·{' '}
              {i.source?.toLowerCase() === 'blender_manifest.toml'
                ? 'Minimum Blender version'
                : 'Version reference'}{' '}
              {i.signals?.version}
              {i.signals?.dotnet && ' · C# declared. Check the .NET editor and SDK.'}
            </small>
          ))}
        {!tools.length && <p>No tool inventory is available yet.</p>}
        {tools.map((id) => {
          const info = inventory[id]
          const found = info ?? cap?.tools?.[id]
          const state = !found
            ? 'Unchecked'
            : info?.owner === 'missing'
              ? 'Missing'
              : found.error
                ? 'Check needed'
                : found.version || (found.path ? 'Detected' : 'Unconfirmed')
          return (
            <div key={id} className="kn-line">
              <span>
                {toolNames[id] ?? id}
                {relevant.has(id) && <small> · Project match</small>}
              </span>
              <span>{state}</span>
            </div>
          )
        })}
        <strong>Relevant extensions</strong>
        {extensions.length === 0 && <small>No matching project extension detected.</small>}
        {extensions.map(({ id, name }) => (
          <div key={id} className="kn-line">
            <span>{name}</span>
            <span>{enabled(project, id) ? 'Enabled' : 'Off'}</span>
          </div>
        ))}
        <button type="button" onClick={() => ctx.panel('settings')}>
          Manage tools and plugins
        </button>
        <ProjectSkills ctx={ctx} />
      </div>
    </details>
  )
}

function Source({ item, ctx }: { item: Item; ctx: Context }) {
  const { scope, state } = ctx
  const history = item.history
  const outcome = history?.outcome
  const run =
    item.run &&
    state.runs.find(
      (r) =>
        r.id === item.run &&
        r.project === scope.project &&
        r.chat === scope.chat &&
        r.branch === scope.branch,
    )
  const attempt =
    run &&
    item.origin === 'failure' &&
    state.attempts.find(
      (a) =>
        a.run === run.id &&
        a.id === (history?.last ?? item.record) &&
        (!history || (a.task === history.task && a.revision === history.revision)) &&
        a.project === scope.project &&
        a.chat === scope.chat &&
        a.branch === scope.branch,
    )
  const path = item.source
  return (
    <>
      {outcome && (
        <div className="kn-check">
          <strong>{outcome.local ? 'Local file collection completed' : 'Retry completed'}</strong>
          <small>
            {outcome.status === 'verified'
              ? 'The run passed workspace verification and integrated commit ' +
                outcome.commit.slice(0, 10) +
                '. Check the original revision before applying the same fix elsewhere.'
              : 'The task finished. No matching verified integration is available.'}
          </small>
        </div>
      )}
      <div className="kn-row">
        {path && item.freshness !== 'missing' && isRelative(path) && (
          <button
            type="button"
            onClick={() =>
              ctx.inspect({ type: 'file', id: path, label: path, project: scope.project })
            }
          >
            <FileText />
            Preview current file
          </button>
        )}
        {run && (
          <button
            type="button"
            onClick={() =>
              attempt
                ? ctx.follow(run.id, 'diagnostics', { task: attempt.task, attempt: attempt.id })
                : ctx.follow(run.id, 'activity')
            }
          >
            {attempt ? 'Diagnose attempt' : 'Open related work'}
          </button>
        )}
        {item.origin === 'decision' && (
          <button type="button" onClick={() => ctx.panel('decisions')}>
            Design decisions
          </button>
        )}
        {run && history && outcome && (
          <button
            type="button"
            onClick={() =>
              ctx.follow(run.id, 'activity', { task: history.task, attempt: outcome.attempt })
            }
          >
            Inspect completed retry
          </button>
        )}
        {run && outcome?.status === 'verified' && (
          <button
            type="button"
            onClick={() => ctx.follow(run.id, 'check', { evidence: outcome.evidence })}
          >
            Inspect workspace check
          </button>
        )}
      </div>
      <details className="kn-source">
        <summary>Source details · Revision {item.revision}</summary>
        <dl>
          <dt>Origin</dt>
          <dd>{where(item)}</dd>
          <dt>Confidence</dt>
          <dd>{confidence(item)}</dd>
          <dt>Updated</dt>
          <dd>{new Date(item.at).toLocaleString()}</dd>
          {item.record && (
            <>
              <dt>Record</dt>
              <dd>{item.record}</dd>
            </>
          )}
          {history && (
            <>
              <dt>Latest failure</dt>
              <dd>{history.last}</dd>
            </>
          )}
          {outcome && (
            <>
              <dt>Completed retry</dt>
              <dd>{outcome.attempt}</dd>
              <dt>Retry started</dt>
              <dd>{new Date(outcome.at).toLocaleString()}</dd>
            </>
          )}
          {outcome?.status === 'verified' && (
            <>
              <dt>Commit</dt>
              <dd>{outcome.commit}</dd>
              <dt>Run revision</dt>
              <dd>{outcome.revision}</dd>
              <dt>Receipt</dt>
              <dd>{outcome.receipt}</dd>
              <dt>Workspace check</dt>
              <dd>{outcome.evidence}</dd>
            </>
          )}
          {item.sourceDigest && (
            <>
              <dt>{item.metadataOnly ? 'Header and metadata digest' : 'Source digest'}</dt>
              <dd>{item.sourceDigest}</dd>
            </>
          )}
          <dt>Entry digest</dt>
          <dd>{item.digest}</dd>
        </dl>
      </details>
    </>
  )
}

function Editor({
  draft,
  change,
  save,
  cancel,
  busy,
  conflict,
}: {
  draft: Draft
  change: (d: Draft) => void
  save: () => void
  cancel: () => void
  busy: boolean
  conflict: boolean
}) {
  const title = bytes(draft.title.trim()),
    body = bytes(draft.body)
  const invalid = title > 100 || body > 4096 || !title || !draft.body.trim()
  return (
    <form
      className="kn-stack"
      onSubmit={(e) => {
        e.preventDefault()
        if (!busy && !invalid && !conflict) save()
      }}
    >
      <fieldset disabled={busy} className="kn-stack">
        <strong>{draft.id ? 'Edit local entry' : 'New project note'}</strong>
        <small>
          Keep credentials out. Changes stay in project knowledge and leave the source untouched.
        </small>
        <label>
          Title
          <input
            autoFocus
            value={draft.title}
            aria-invalid={title > 100}
            onChange={(e) => change({ ...draft, title: e.target.value })}
          />
        </label>
        <small className={title > 100 ? 'kn-warn' : ''}>{title} / 100 bytes</small>
        <label>
          Details
          <textarea
            rows={8}
            value={draft.body}
            aria-invalid={body > 4096}
            onChange={(e) => change({ ...draft, body: e.target.value })}
          />
        </label>
        <small className={body > 4096 ? 'kn-warn' : ''}>{body} / 4096 bytes</small>
        <label className="kn-row">
          <input
            type="checkbox"
            checked={draft.pinned}
            onChange={(e) => change({ ...draft, pinned: e.target.checked })}
          />
          Pin to top
        </label>
        {conflict && (
          <div role="alert" className="kn-warn">
            The saved entry or its source changed. Cancel to review the latest version before
            editing again.
          </div>
        )}
        <div className="kn-row">
          <button type="button" onClick={cancel}>
            Cancel
          </button>
          <button className="primary" type="submit" disabled={invalid || conflict}>
            {draft.id ? 'Save changes' : 'Save note'}
          </button>
        </div>
      </fieldset>
    </form>
  )
}
export function Knowledge({ ctx }: { ctx: Context }) {
  const { project, scope, state } = ctx
  const chat = state.chats.find((c) => c.id === scope.chat)
  const denied = [
    ...(state.settings.find((s) => s.id === 'global')?.denied ?? []),
    ...(project.denied ?? []),
  ]
  if (
    scope.project !== project.id ||
    scope.branch.startsWith('side-') ||
    denied.includes('read') ||
    chat?.archived ||
    chat?.side ||
    chat?.background ||
    (chat && (chat.project !== project.id || chat.branch !== scope.branch))
  ) {
    return <p>Open an active project conversation with read access to view knowledge.</p>
  }
  return (
    <Notebook
      key={JSON.stringify([
        project.id,
        project.permission,
        project.trusted,
        scope.chat,
        scope.branch,
        scope.expected,
      ])}
      ctx={ctx}
    />
  )
}

function Notebook({ ctx }: { ctx: Context }) {
  const { project, scope } = ctx
  const [catalog, load] = useState<Catalog>()
  const [busy, wait] = useState('')
  const [error, fail] = useState('')
  const [notice, report] = useState('')
  const [query, search] = useState('')
  const [filter, choose] = useState('all')
  const [limit, show] = useState(24)
  const [selected, select] = useState('')
  const [draft, edit] = useState<Draft>()
  const [removing, remove] = useState(false)
  const [replacing, replace] = useState('')
  const pending = useRef(0)
  const generation = useRef(0)
  function changeSelection(id = '') {
    select(id)
    replace('')
    remove(false)
    edit(undefined)
    fail('')
    report('')
  }
  function reset() {
    search('')
    choose('all')
    show(24)
    changeSelection()
  }
  async function send(
    op: 'list' | 'refresh' | 'save' | 'pin' | 'remove' | 'reviewSource' | 'useSource',
    args: object = {},
    message = '',
  ) {
    if (pending.current) return
    const own = ++generation.current
    pending.current = own
    wait(op)
    replace('')
    fail('')
    report('')
    try {
      const next = await invoke<Catalog>('knowledge', {
        request: {
          project: project.id,
          permission: project.permission,
          chat: scope.chat,
          branch: scope.branch,
          expected: scope.expected,
          op,
          ...args,
        },
      })
      if (own !== generation.current) return
      load(next)
      remove(false)
      if (op === 'save') {
        const id =
          draft?.id ??
          next.items.find((row) => !catalog?.items.some((old) => old.id === row.id))?.id
        reset()
        if (id) select(id)
      }
      if (op === 'remove') select('')
      if ((op === 'reviewSource' || op === 'useSource') && filter === 'changed') choose('all')
      report(message)
    } catch (e) {
      if (own === generation.current) fail(errorText(e))
    } finally {
      if (own === generation.current) {
        wait('')
        pending.current = 0
      }
    }
  }
  useLayoutEffect(() => {
    pending.current = 0
    load(undefined)
    remove(false)
    void send('list')
    return () => {
      generation.current++
    }
  }, [scope.expected])
  const items = (catalog?.items ?? []).map((row) => currentEvidence(row, ctx))
  const changed = items.filter(outdated).length
  const text = query.trim().toLowerCase()
  const rows = items
    .filter(
      (row) =>
        (filter === 'all' ||
          (filter === 'changed'
            ? outdated(row)
            : filter === 'pinned'
              ? row.pinned
              : filter === 'recovered'
                ? row.history?.outcome?.status === 'verified'
                : section[row.kind] === filter)) &&
        [
          row.title,
          row.body,
          row.source,
          row.record,
          labels[row.kind],
          recoveryLabel(row),
          row.history?.outcome?.status === 'verified' ? row.history.outcome.commit : '',
        ]
          .join(' ')
          .toLowerCase()
          .includes(text),
    )
    .sort(
      (a, b) =>
        Number(b.pinned) - Number(a.pinned) || b.at - a.at || a.title.localeCompare(b.title),
    )
  const changeFilter = (kind: string) => {
    choose(kind)
    show(24)
    changeSelection()
  }
  const conflict =
    !!draft?.id && !!catalog && !items.some((i) => i.id === draft.id && i.digest === draft.digest)
  const summary = [
    catalog?.refreshedAt ? undefined : project.kind,
    project.git ? 'Git' : undefined,
    project.files != null ? project.files.toLocaleString() + ' indexed files' : undefined,
  ]
    .filter(Boolean)
    .join(' · ')
  return (
    <section className="knowledge kn-stack" aria-label="Project knowledge" aria-busy={!!busy}>
      <div className="kn-row kn-head">
        <BookOpen />
        <div className="kn-fill">
          <strong>{project.name}</strong>
          {summary && <small>{summary}</small>}
        </div>
        {!draft && catalog && (
          <button
            type="button"
            disabled={!!busy}
            onClick={() => {
              changeSelection()
              edit({ title: '', body: '', pinned: false })
            }}
          >
            <Plus />
            Add note
          </button>
        )}
      </div>
      {error && (
        <div role="alert" className="kn-error">
          {error}
          <button type="button" disabled={!!busy} onClick={() => send('list')}>
            Reload entries
          </button>
        </div>
      )}
      {(busy || notice) && (
        <small role="status">
          {busy
            ? busy === 'refresh'
              ? 'Checking local sources…'
              : busy === 'list'
                ? 'Reading knowledge…'
                : 'Saving…'
            : notice}
        </small>
      )}
      {draft ? (
        <Editor
          draft={draft}
          change={edit}
          busy={!!busy || !catalog}
          conflict={conflict}
          cancel={() => changeSelection(draft.id)}
          save={() =>
            send('save', { ...draft, title: draft.title.trim() }, 'Saved in project knowledge.')
          }
        />
      ) : (
        catalog && (
          <>
            <div className="kn-row kn-check">
              <div className="kn-fill">
                <strong>
                  {catalog.refreshedAt
                    ? 'Refreshed ' + formatTime(catalog.refreshedAt)
                    : 'Local project knowledge'}
                </strong>
                <small>
                  Recent failures and retries in this chat are grouped on open.{' '}
                  {catalog.canScan
                    ? 'Refresh to check project guides, manifests and decisions. No model request.'
                    : 'File discovery is off. Refresh to check decisions. No model request.'}
                </small>
              </div>
              <button
                type="button"
                disabled={!!busy}
                className={catalog.canScan && !catalog.refreshedAt ? 'primary' : ''}
                onClick={() => send('refresh', {}, 'Source check complete.')}
              >
                <RotateCw />
                {catalog.canScan ? 'Refresh sources' : 'Refresh history'}
              </button>
            </div>
            {catalog.partial && (
              <small className="kn-warn">
                Partial results. Some sources could not be included. Check the original files before
                relying on this guide.
              </small>
            )}
            {changed > 0 && (
              <button
                type="button"
                className="kn-warn"
                aria-pressed={filter === 'changed'}
                onClick={() => changeFilter(filter === 'changed' ? 'all' : 'changed')}
              >
                {changed} changed or missing {changed === 1 ? 'source' : 'sources'} ·{' '}
                {filter === 'changed' ? 'Show all' : 'Review'}
              </button>
            )}
            <Discovery ctx={ctx} items={items} refreshed={!!catalog.refreshedAt} />
            {items.length ? (
              <>
                <div className="kn-controls">
                  <label className="kn-search">
                    <Search />
                    <input
                      aria-label="Search project knowledge"
                      type="search"
                      value={query}
                      placeholder="Find text or a source"
                      onChange={(e) => {
                        search(e.target.value)
                        show(24)
                        changeSelection()
                      }}
                    />
                  </label>
                  <select
                    aria-label="Knowledge category"
                    value={filter}
                    onChange={(e) => changeFilter(e.target.value)}
                  >
                    <option value="all">All entries · {items.length}</option>
                    {Object.entries(groups).map(([id, label]) => (
                      <option key={id} value={id}>
                        {label}
                      </option>
                    ))}
                    <option value="pinned">Pinned</option>
                    <option value="recovered">Verified recoveries</option>
                    <option value="changed">Changed or missing</option>
                  </select>
                </div>
                <div className="kn-row">
                  <small className="kn-fill">
                    {rows.length} {rows.length === 1 ? 'entry' : 'entries'} · Pinned first
                  </small>
                  {(filter !== 'all' || query) && (
                    <button type="button" onClick={reset}>
                      <X />
                      Clear filters
                    </button>
                  )}
                </div>
                {!rows.length && <p>No matching entries.</p>}
                <div className="kn-list">
                  {rows.slice(0, limit).map((row) => {
                    const open = selected === row.id
                    const pin = row.pinned ? 'Unpin' : 'Pin'
                    const toggle = () => changeSelection(open ? '' : row.id)
                    return (
                      <article key={row.id} className={open ? 'kn-active' : ''}>
                        <div className="kn-row">
                          <button
                            type="button"
                            className="kn-item kn-fill"
                            aria-expanded={open}
                            onClick={toggle}
                          >
                            <ChevronRight />
                            <span>
                              <strong>{row.title}</strong>
                              <small>
                                {labels[row.kind]} · {where(row)}
                              </small>
                              {row.history && <small>{recoveryLabel(row)}</small>}
                              <small className={outdated(row) ? 'kn-warn' : ''}>
                                {freshness[row.freshness]}
                                {row.edited && ' · Edited locally'}
                              </small>
                            </span>
                          </button>
                          <button
                            type="button"
                            aria-pressed={row.pinned}
                            title={pin}
                            aria-label={pin + ' ' + row.title}
                            disabled={!!busy}
                            onClick={() =>
                              send(
                                'pin',
                                { ...keyOf(row), pinned: !row.pinned },
                                row.pinned ? 'Unpinned.' : 'Pinned locally.',
                              )
                            }
                          >
                            <Pin />
                          </button>
                        </div>
                        {open && (
                          <div className="kn-stack kn-detail">
                            {outdated(row) && (
                              <small className="kn-warn">
                                This entry may be out of date.{' '}
                                {row.edited
                                  ? 'Review the original source before updating your local edit.'
                                  : 'Refresh sources to recheck it.'}
                              </small>
                            )}
                            <p className="kn-body">{row.body}</p>
                            {!removing &&
                              (row.origin === 'file' || row.origin === 'decision') &&
                              row.freshness === 'stale' &&
                              row.comparison && (
                                <details className="kn-source">
                                  <summary>Compare with current source</summary>
                                  <p>
                                    {row.comparison.source ?? 'Current decision'}
                                    {row.comparison.line ? ' · Line ' + row.comparison.line : ''}
                                  </p>
                                  {row.comparison.title && <strong>{row.comparison.title}</strong>}
                                  <p className="kn-body">{row.comparison.body}</p>
                                  <small>
                                    Only this knowledge entry will change. Its pin and the original
                                    source stay intact.
                                  </small>
                                  {row.edited && (
                                    <button
                                      type="button"
                                      disabled={!!busy}
                                      onClick={() =>
                                        send(
                                          'reviewSource',
                                          keyOf(row),
                                          'Source reference updated. Your note is unchanged.',
                                        )
                                      }
                                    >
                                      Keep note and mark source reviewed
                                    </button>
                                  )}
                                  {row.edited && replacing !== row.digest ? (
                                    <button
                                      type="button"
                                      disabled={!!busy}
                                      onClick={() => replace(row.digest)}
                                    >
                                      Replace local note…
                                    </button>
                                  ) : (
                                    <div className="kn-row">
                                      {row.edited && (
                                        <>
                                          <small>
                                            Discard your local title and writing for this entry?
                                          </small>
                                          <button type="button" onClick={() => replace('')}>
                                            Keep editing
                                          </button>
                                        </>
                                      )}
                                      <button
                                        type="button"
                                        disabled={!!busy}
                                        onClick={() =>
                                          send(
                                            'useSource',
                                            keyOf(row),
                                            'Updated this entry from its source.',
                                          )
                                        }
                                      >
                                        {row.edited
                                          ? 'Discard note and use source'
                                          : 'Update this entry'}
                                      </button>
                                    </div>
                                  )}
                                </details>
                              )}
                            <Source item={row} ctx={ctx} />
                            {removing ? (
                              <div className="kn-stack kn-error">
                                <p>
                                  {row.origin === 'manual'
                                    ? 'Remove this local note?'
                                    : 'Discard local edits and hide this entry until its source changes? The original source stays intact.'}
                                </p>
                                <div className="kn-row">
                                  <button
                                    type="button"
                                    disabled={!!busy}
                                    onClick={() => remove(false)}
                                  >
                                    Cancel
                                  </button>
                                  <button
                                    type="button"
                                    disabled={!!busy}
                                    onClick={() => send('remove', keyOf(row), 'Entry removed.')}
                                  >
                                    Confirm removal
                                  </button>
                                </div>
                              </div>
                            ) : (
                              <div className="kn-row">
                                <button
                                  type="button"
                                  disabled={!!busy}
                                  onClick={() => {
                                    changeSelection(row.id)
                                    edit({
                                      ...keyOf(row),
                                      title: row.title,
                                      body: row.body,
                                      pinned: row.pinned,
                                    })
                                  }}
                                >
                                  {row.kind === 'failure'
                                    ? 'Edit issue or add solution'
                                    : 'Edit entry'}
                                </button>
                                <button
                                  type="button"
                                  disabled={!!busy}
                                  onClick={() => remove(true)}
                                >
                                  Remove
                                </button>
                                <button type="button" className="kn-end" onClick={toggle}>
                                  <ArrowLeft />
                                  Close
                                </button>
                              </div>
                            )}
                          </div>
                        )}
                      </article>
                    )
                  })}
                </div>
                {rows.length > limit && (
                  <button type="button" onClick={() => show(limit + 24)}>
                    Show more · {rows.length - limit} remaining
                  </button>
                )}
              </>
            ) : (
              <div className="kn-empty">
                <strong>
                  {catalog.refreshedAt ? 'No entries found' : 'Start your project guide'}
                </strong>
                <p>
                  {catalog.canScan && !catalog.refreshedAt
                    ? 'Refresh to collect local onboarding and architecture notes. '
                    : ''}
                  Add notes for decisions or fixes you want to keep handy.
                </p>
              </div>
            )}
            <small>Pinning changes the order here. It never adds entries to worker prompts.</small>
          </>
        )
      )}
    </section>
  )
}
