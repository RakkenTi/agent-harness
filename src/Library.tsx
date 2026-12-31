import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ArrowLeft, BookOpen, ChevronRight, FileText, Plus, RotateCw, Trash2 } from 'lucide-react'
import type { Context } from './App'
import {
  bytes,
  inclusions,
  preview,
  promptFields,
  type Catalog,
  type Edit,
  type Item,
} from './libraryModel'
import './library.css'

type Props = { ctx: Context }
const kindName = (kind: Item['kind']) => (kind === 'skill' ? 'Skill' : 'Prompt')
const keyOf = (item: Item) => ({ id: item.id, digest: item.digest })
const where = (item: Item) =>
  item.source || (item.scope === 'chat' ? 'This conversation' : 'Project')

export function Library({ ctx }: Props) {
  const { scope, state, project } = ctx
  const chat = state.chats.find((c) => c.id === scope.chat)
  const denied = [
    ...(state.settings.find((s) => s.id === 'global')?.denied ?? []),
    ...(project.denied ?? []),
  ]
  if (
    scope.project !== project.id ||
    (chat && (chat.project !== scope.project || chat.branch !== scope.branch)) ||
    denied.includes('read') ||
    chat?.side ||
    chat?.archived ||
    chat?.background
  )
    return <p>Open an active project conversation with read access to view this library.</p>
  const saved = state.drafts?.find(
    (d) =>
      d.project === scope.project &&
      d.chat === scope.chat &&
      d.branch === scope.branch &&
      d.permission === project.permission &&
      d.stamp === ctx.draftStamp,
  )
  const key = JSON.stringify([
    scope.project,
    scope.chat,
    scope.branch,
    project.permission,
    project.trusted,
    denied,
  ])
  return (
    <Browser
      key={key}
      ctx={{
        name: project.name,
        revision: scope.expected,
        draftStamp: ctx.draftStamp,
        templateDraft: saved?.text,
        insert: ctx.insert,
        canUse: (i) => i.shared === project.permission,
        receipts: (item) => inclusions(ctx, item),
        query: <T,>(action: object) =>
          invoke<T>('library', {
            request: { ...scope, permission: project.permission, ...action },
          }),
      }}
    />
  )
}

type LibraryAccess = {
  name: string
  revision?: number
  draftStamp?: number | string
  portableDraft?: string
  templateDraft?: string
  insert: (text: string) => void
  canUse: (item: Item) => boolean
  receipts: (item: Item, catalog: Catalog) => ReturnType<typeof inclusions>
  query: <T>(action: object) => Promise<T>
}

export function PortableLibrary({
  project,
  chat,
  draft,
  insert,
}: {
  project: string
  chat: string
  draft: string
  insert: (text: string) => void
}) {
  return (
    <Browser
      key={JSON.stringify([project, chat])}
      ctx={{
        name: 'Project library',
        draftStamp: draft,
        portableDraft: draft,
        templateDraft: draft,
        insert,
        canUse: (i) => i.shared === 1,
        receipts: (item, catalog) =>
          (catalog.receipts ?? []).flatMap((r) => {
            const entry = r.entries.find((x) => x.id === item.id)
            return entry
              ? [
                  {
                    id: r.id,
                    at: r.at,
                    worker: r.worker,
                    revision: entry.revision,
                  },
                ]
              : []
          }),
        query: <T,>(action: object) =>
          invoke<T>('portable_library', {
            request: { project, chat, ...action },
          }),
      }}
    />
  )
}

function SamplePrompt({ edit, fields }: { edit: Edit; fields: string[] }) {
  const [samples, setSamples] = useState<Record<string, string>>({})
  const sample = preview(edit, samples)
  return (
    <details>
      <summary>Try variables · {fields.length}</summary>
      <small>These test values stay in this form. Only the template is saved.</small>
      {fields.map((field) => (
        <label key={field}>
          Sample {field}
          <input
            value={Object.hasOwn(samples, field) ? samples[field] : ''}
            autoComplete="off"
            spellCheck={false}
            maxLength={1024}
            onChange={(e) => setSamples({ ...samples, [field]: e.target.value })}
          />
        </label>
      ))}
      <pre aria-label="Sample prompt">{sample}</pre>
      {(bytes(sample) > 8192 ||
        fields.some((name) => Object.hasOwn(samples, name) && bytes(samples[name]) > 1024)) && (
        <small>Each value allows 1,024 bytes and the filled prompt allows 8,192 bytes.</small>
      )}
    </details>
  )
}

function Browser({ ctx }: { ctx: LibraryAccess }) {
  const [catalog, setCatalog] = useState<Catalog>()
  const [filter, setFilter] = useState('')
  const [kind, setKind] = useState('all')
  const [selected, select] = useState<string>()
  const [edit, setEdit] = useState<Edit>()
  const [values, fill] = useState<Record<string, string>>({})
  const [removing, remove] = useState(false)
  const [error, report] = useState('')
  const [busy, wait] = useState(false)
  const latest = useRef(ctx)
  const generation = useRef(0)
  const locked = useRef(false)
  useLayoutEffect(() => {
    latest.current = ctx
  })
  useLayoutEffect(
    () => () => {
      generation.current++
    },
    [],
  )

  const item = catalog?.items.find((i) => i.id === selected)
  const change = (key?: string) => {
    select(key)
    setEdit(undefined)
    fill({})
    remove(false)
    report('')
  }
  const run = async <T,>(action: object, done: (result: T) => void) => {
    if (locked.current) return
    locked.current = true
    const session = generation.current
    report('')
    wait(true)
    try {
      const result = await ctx.query<T>(action)
      if (session === generation.current) done(result)
    } catch (e) {
      if (session === generation.current) report(String(e))
    } finally {
      if (session === generation.current) {
        locked.current = false
        wait(false)
      }
    }
  }
  const refresh = () => {
    change()
    void run<Catalog>({ op: 'list' }, setCatalog)
  }
  useEffect(() => {
    locked.current = false
    refresh()
  }, [])
  const replace = (updated: Item) => {
    setCatalog(
      (old) =>
        old && {
          ...old,
          items: [updated, ...old.items.filter((i) => i.id !== updated.id)],
        },
    )
    change(updated.id)
  }
  const create = (kind: Item['kind']) => {
    change()
    setEdit({ kind, title: '', scope: 'project', body: '' })
  }
  const draft = (i: Item) => {
    const stamp = ctx.draftStamp
    void run<{ text: string }>({ op: 'render', ...keyOf(i), values }, ({ text }) => {
      if (latest.current.draftStamp !== stamp || latest.current.revision !== ctx.revision) {
        report('The draft changed. Review it and add again.')
        return
      }
      latest.current.insert(text)
    })
  }
  const active = (i: Item) => !!catalog?.canShare && ctx.canUse(i)
  const shown = catalog?.items.filter(
    (i) =>
      (kind === 'all' ||
        i.kind === kind ||
        (kind === 'files' && i.source) ||
        (kind === 'shared' && active(i)) ||
        (kind === 'inactive' && i.shared && !active(i))) &&
      [i.title, i.source, i.origin?.source, i.body]
        .join(' ')
        .toLowerCase()
        .includes(filter.trim().toLowerCase()),
  )
  const filled = item ? preview(item, values) : ''
  const fields = edit?.kind === 'prompt' ? promptFields(edit.body) : []
  const portableDraft = ctx.portableDraft ?? ''
  const templateDraft = ctx.templateDraft ?? ''
  const remaining = portableDraft ? Math.max(0, 16384 - bytes(portableDraft) - 2) : 16384
  const tooLong = bytes(filled) > remaining
  const shared = item && active(item)
  const original = item?.origin && catalog?.items.find((i) => i.source === item.origin?.source)
  const receipts = item && catalog?.canShare ? ctx.receipts(item, catalog) : []
  const complete = item?.variables.every(
    (key) => Object.hasOwn(values, key) && values[key].trim() && bytes(values[key]) <= 1024,
  )
  return (
    <div className="lib-panel">
      <div className="lib-row">
        {edit || item ? (
          <button disabled={busy} onClick={() => (edit ? setEdit(undefined) : change())}>
            <ArrowLeft />
            {edit ? 'Cancel' : 'Library'}
          </button>
        ) : (
          <strong className="ellipsis">{ctx.name}</strong>
        )}
        <span className="grow" />
        {!edit && (
          <button
            disabled={busy}
            aria-label="Refresh library"
            title="Refresh library"
            onClick={refresh}
          >
            <RotateCw className={busy ? 'spin' : ''} />
          </button>
        )}
      </div>
      {error && (
        <p role="alert" className="warning">
          {error}
        </p>
      )}
      {!catalog && !error && <small>Checking available skills and prompts…</small>}
      {catalog && (
        <fieldset className="lib-fields" disabled={busy}>
          {edit ? (
            <form
              className="lib-form"
              onSubmit={(e) => {
                e.preventDefault()
                if (typeof fields === 'string') return
                void run<Item>({ op: 'save', ...edit }, replace)
              }}
            >
              <h2>
                {edit.id ? 'Edit' : 'New'} {kindName(edit.kind).toLowerCase()}
              </h2>
              {edit.origin && (
                <p>
                  {edit.id
                    ? 'Review the file instructions below. Saving replaces your local instructions.'
                    : 'Review the instructions and choose where to save your local copy.'}
                </p>
              )}
              <label>
                Name
                <input
                  autoFocus
                  required
                  value={edit.title}
                  onChange={(e) => setEdit({ ...edit, title: e.target.value })}
                />
              </label>
              <label>
                Available in
                <select
                  value={edit.scope}
                  onChange={(e) => setEdit({ ...edit, scope: e.target.value as Edit['scope'] })}
                >
                  <option value="project">This project</option>
                  {catalog.canScope && <option value="chat">This conversation</option>}
                </select>
              </label>
              <label>
                {edit.kind === 'prompt' ? 'Template' : 'Skill instructions'}
                <textarea
                  required
                  rows={10}
                  value={edit.body}
                  onChange={(e) => setEdit({ ...edit, body: e.target.value })}
                  placeholder={
                    edit.kind === 'prompt'
                      ? 'Summarize {{topic}} for {{audience}}'
                      : 'Describe a repeatable approach and when it helps.'
                  }
                />
              </label>
              <small>{bytes(edit.body).toLocaleString()} / 8,192 bytes</small>
              {typeof fields === 'string' ? (
                <small role="alert">{fields}</small>
              ) : fields.length > 0 ? (
                <SamplePrompt edit={edit} fields={fields} />
              ) : null}
              {edit.kind === 'prompt' && (
                <small>
                  Use up to 12 variables like <code>{'{{topic}}'}</code>. Begin with a letter, then
                  use letters, numbers or underscores.
                </small>
              )}
              {edit.kind === 'prompt' &&
                !edit.id &&
                !edit.body &&
                templateDraft.trim() &&
                (bytes(templateDraft) > 8192 ? (
                  <small>Shorten the current draft to 8,192 bytes to use it as a template.</small>
                ) : (
                  <button type="button" onClick={() => setEdit({ ...edit, body: templateDraft })}>
                    Copy current draft into template
                  </button>
                ))}
              <p>
                Saved in this project’s local library. Project files stay unchanged.
                {edit.kind === 'skill' ? ' Saving turns off worker sharing.' : ''}
              </p>
              <button
                type="submit"
                className="primary"
                disabled={
                  !edit.title.trim() ||
                  typeof fields === 'string' ||
                  !edit.body.trim() ||
                  bytes(edit.title) > 100 ||
                  bytes(edit.body) > 8192
                }
              >
                Save {kindName(edit.kind).toLowerCase()}
              </button>
              {bytes(edit.title) > 100 && <small>Shorten the name to 100 bytes or less.</small>}
            </form>
          ) : item ? (
            <div className="lib-detail">
              <small>
                {kindName(item.kind)} · {where(item)}
                {item.revision ? ' · Revision ' + item.revision : ''}
              </small>
              <h2>{item.title}</h2>
              {item.source && (
                <p>
                  Read-only project file. Review its contents before adding them to a draft.
                  {item.kind === 'skill' && ' Save a local copy to choose worker access.'}
                </p>
              )}
              {item.variables.map((key) => (
                <label key={key}>
                  {key}
                  <input
                    value={Object.hasOwn(values, key) ? values[key] : ''}
                    onChange={(e) => fill({ ...values, [key]: e.target.value })}
                  />
                  {Object.hasOwn(values, key) && bytes(values[key]) > 1024 && (
                    <small>Use at most 1,024 bytes.</small>
                  )}
                </label>
              ))}
              <pre aria-label="Draft preview">{filled}</pre>
              {item.origin && (
                <section className="lib-origin">
                  <small>Copied from {item.origin.source}</small>
                  {!original ? (
                    <p>File unavailable at last refresh. Your saved instructions are still here.</p>
                  ) : original.digest === item.origin.digest ? (
                    <small>
                      {original.body === item.body
                        ? 'Instructions matched the file at last refresh.'
                        : 'Local edits saved. The source file was unchanged at last refresh.'}
                    </small>
                  ) : (
                    <details>
                      <summary>Source changed · Compare instructions</summary>
                      <p>Your saved instructions above stay in effect until you change them.</p>
                      <pre aria-label="Current file instructions">{original.body}</pre>
                      <button
                        onClick={() =>
                          setEdit({
                            ...keyOf(item),
                            kind: item.kind,
                            title: item.title,
                            scope: item.scope,
                            body: original.body,
                            origin: keyOf(original),
                          })
                        }
                      >
                        Review update
                      </button>
                    </details>
                  )}
                </section>
              )}
              {bytes(filled) > 8192 && (
                <p role="alert">Shorten the filled draft to 8,192 bytes or less.</p>
              )}
              {complete && tooLong && bytes(filled) <= 8192 && (
                <p role="alert">
                  Only {remaining.toLocaleString()} bytes remain in the composer. Shorten the
                  existing draft or the text above.
                </p>
              )}
              <div className="lib-row">
                <button
                  className="primary"
                  disabled={!complete || tooLong || bytes(filled) > 8192}
                  onClick={() => draft(item)}
                >
                  <Plus />
                  Add to draft
                </button>
                <button
                  onClick={() =>
                    setEdit({
                      kind: item.kind,
                      title: item.title,
                      body: item.body,
                      scope: item.scope,
                      ...(!item.source
                        ? keyOf(item)
                        : item.kind === 'skill'
                          ? { origin: keyOf(item) }
                          : {}),
                    })
                  }
                >
                  {item.source ? 'Edit a local copy' : 'Edit'}
                </button>
                {!item.source && !item.origin && (
                  <button
                    onClick={() =>
                      setEdit({
                        kind: item.kind,
                        title: item.title + ' copy',
                        body: item.body,
                        scope: item.scope,
                      })
                    }
                  >
                    Duplicate
                  </button>
                )}
              </div>
              <small>Appends text to your composer. Review it before sending.</small>
              {item.kind === 'skill' && !item.source && (
                <section className="lib-access">
                  <h3>Worker access</h3>
                  <p>
                    {shared
                      ? 'Shared with editing workers in ' +
                        (item.scope === 'project' ? 'this project.' : 'this conversation.')
                      : item.shared
                        ? 'Sharing is inactive. Review permissions before enabling it again.'
                        : 'Draft only.'}
                  </p>
                  {catalog.canShare ? (
                    <>
                      <small>
                        Applies to future editing requests in this scope. Each conversation allows
                        four skills and 4 KiB including project skills and labels. Sharing grants no
                        extra permissions.
                      </small>
                      <button
                        onClick={() =>
                          void run<Item>(
                            {
                              op: shared ? 'disable' : 'enable',
                              ...keyOf(item),
                            },
                            replace,
                          )
                        }
                      >
                        {shared ? 'Stop sharing' : 'Share with editing workers'}
                      </button>
                    </>
                  ) : (
                    <small>Sharing requires trusted editing access.</small>
                  )}
                  {item.shared != null && !shared && (
                    <button
                      onClick={() => void run<Item>({ op: 'disable', ...keyOf(item) }, replace)}
                    >
                      Clear inactive sharing
                    </button>
                  )}
                  <h3>Recorded in this conversation</h3>
                  {receipts.length ? (
                    <>
                      <small>
                        Included in prompts for started workers. This does not confirm that they
                        followed the skill.
                      </small>
                      {receipts.slice(0, 8).map((r) => (
                        <div key={r.id} className="lib-proof">
                          Worker {r.worker} · Revision {r.revision}
                          <small>{new Date(r.at).toLocaleString()}</small>
                        </div>
                      ))}
                    </>
                  ) : (
                    <small>No worker prompt records available.</small>
                  )}
                </section>
              )}
              {!item.source &&
                (removing ? (
                  <div className="lib-row">
                    <button
                      onClick={() =>
                        void run({ op: 'remove', ...keyOf(item) }, () => {
                          setCatalog({
                            ...catalog,
                            items: catalog.items.filter((i) => i.id !== item.id),
                          })
                          change()
                        })
                      }
                    >
                      Remove from library
                    </button>
                    <button onClick={() => remove(false)}>Keep</button>
                  </div>
                ) : (
                  <button onClick={() => remove(true)}>
                    <Trash2 />
                    Remove
                  </button>
                ))}
            </div>
          ) : (
            <>
              <div className="lib-row">
                <button onClick={() => create('skill')}>
                  <Plus />
                  New skill
                </button>
                <button onClick={() => create('prompt')}>
                  <Plus />
                  New prompt
                </button>
              </div>
              <div className="lib-row">
                <input
                  aria-label="Search skills and prompts"
                  className="grow"
                  type="search"
                  placeholder="Search library"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                />
                <select
                  aria-label="Filter library"
                  value={kind}
                  onChange={(e) => setKind(e.target.value)}
                >
                  <option value="all">All</option>
                  <option value="skill">Skills</option>
                  <option value="prompt">Prompts</option>
                  <option value="files">Project files</option>
                  <option value="shared">Shared skills</option>
                  <option value="inactive">Inactive sharing</option>
                </select>
              </div>
              {!shown?.length && (
                <p>
                  {catalog.items.length
                    ? 'No matching entries.'
                    : 'Save a reusable prompt or a skill for this project.'}
                </p>
              )}
              {shown?.map((i) => (
                <button className="lib-item" key={i.id} onClick={() => change(i.id)}>
                  {i.kind === 'skill' ? <BookOpen /> : <FileText />}
                  <span>
                    <strong>{i.title}</strong>
                    <small>
                      {kindName(i.kind)} · {where(i)}
                      {active(i) ? ' · Shared' : i.shared ? ' · Sharing inactive' : ''}
                      {i.origin && ' · Local copy'}
                    </small>
                  </span>
                  <ChevronRight />
                </button>
              ))}
              <details>
                <summary>Project files</summary>
                <p>
                  Refresh to discover <code>skills/*/SKILL.md</code> and <code>prompts/*.md</code>{' '}
                  inside <code>.agents</code> or <code>.agent-harness</code>. Files are read-only.
                  This panel never runs bundled scripts.
                </p>
              </details>
              {catalog.skipped && (
                <small>
                  Some files were skipped. Discovery is limited to 32 entries, 8 KiB each. Check for
                  links, private content or invalid templates.
                </small>
              )}
            </>
          )}
        </fieldset>
      )}
    </div>
  )
}
