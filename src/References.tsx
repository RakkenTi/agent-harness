import { AssetReview } from './AssetReview'
import { useState, useEffect } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Check, FolderOpen, MessageSquare, Plus, Link2, Link2Off, ArrowUpRight } from 'lucide-react'
import { type Chip, type Scope, type Draft, type Project, errorText, fresh, forChat } from './model'
import type { Context } from './App'
import { Dialog, Tool } from './ui'
import type { Choice } from './Composer'
const openLine = (project: string, path: string, line: number) =>
  invoke('open_external', { tool: 'editor', project, path, line, task: '' })
type Hit = Chip & { symbol?: string; size: number }
const files = (project: string, query: string, limit = 200) =>
  invoke<Hit[]>('search_files', { project, query, limit })
export function useFileChoices(project: Project, draft: Draft) {
  const [result, set] = useState<{
    project: string
    permission: number
    token: string
    items: Choice[]
  }>()
  const at = draft.text.slice(0, draft.selection[0]).match(/(?:^|\s)@([^@\s]*)$/)?.[1]
  useEffect(() => {
    if (at === undefined) return
    let stale = false
    const [query, range] = at.split(':')
    void files(project.id, query, 70)
      .then((hits) => {
        if (stale) return
        set({
          project: project.id,
          permission: project.permission,
          token: at,
          items: hits.map((h) => ({
            label: h.label + (range ? ':' + range : ''),
            hint: h.type === 'folder' ? 'Folder' : 'File',
            chip: { ...h, project: project.id, range },
          })),
        })
      })
      .catch(() => {
        if (!stale) set(undefined)
      })
    return () => {
      stale = true
    }
  }, [project.id, project.indexed, project.permission, at])
  return result?.project === project.id &&
    result.permission === project.permission &&
    result.token === at
    ? result.items
    : []
}
export function Projects({ ctx }: { ctx: Context }) {
  const { state, project, act, navigate, report } = ctx
  const [group, setGroup] = useState(project.group ?? '')
  async function add() {
    try {
      const root = await invoke<string | undefined>('pick_project')
      if (!root) return
      const r = await act({ kind: 'addProject', root })
      if (r.project) navigate(fresh(r.project))
    } catch (e) {
      report(errorText(e))
    }
  }
  return (
    <>
      <div className="row">
        <h3>Open folders</h3>
        <button onClick={add}>
          <Plus />
          Add project
        </button>
      </div>
      {state.projects
        .slice()
        .sort((a, b) => (a.group ?? '').localeCompare(b.group ?? ''))
        .map((p) => {
          const linked = state.links.some((l) => l.project === project.id && l.target === p.id)
          return (
            <section key={p.id}>
              <div className="row">
                <button
                  className="project-item"
                  onClick={() => {
                    const c = state.chats
                      .filter((c) => c.project === p.id && !c.archived && !c.background)
                      .sort((a, b) => b.at - a.at)[0]
                    navigate(c ? forChat(c) : fresh(p.id))
                  }}
                >
                  <FolderOpen />
                  <span className="ellipsis">
                    {p.group && p.group + ' / '}
                    {p.name}
                  </span>
                  {p.id === project.id && <Check />}
                </button>
                {p.id !== project.id && (
                  <Tool
                    label={(linked ? 'Unlink ' : 'Allow references from ') + p.name}
                    onClick={() =>
                      void act({ kind: 'link', target: p.id, enabled: !linked }).catch(() => {})
                    }
                  >
                    {linked ? <Link2Off /> : <Link2 />}
                  </Tool>
                )}
              </div>
              <small>
                {p.personal ? 'Local workspace' : p.root.replace(/^\\\\\?\\/, '')} ·{' '}
                {p.indexError ?? (p.indexing ? 'Indexing…' : (p.files ?? 0) + ' entries')}
              </small>
            </section>
          )
        })}
      <p>
        A link lets you attach chats and choose Start after under Work mode. Each folder keeps its
        own permissions.
      </p>
      <div className="row">
        <h3>{project.trusted ? 'Trusted for development' : 'Sandboxed · read only'}</h3>
        {!project.personal && (
          <button
            onClick={() =>
              void invoke('set_trust', {
                project: project.id,
                expected: project.permission,
                trusted: !project.trusted,
              })
                .then(() => window.dispatchEvent(new Event('refresh')))
                .catch((e) => report(errorText(e)))
            }
          >
            {project.trusted ? 'Revoke trust' : 'Trust folder…'}
          </button>
        )}
      </div>
      <label>
        Group
        <input
          value={group}
          placeholder="Optional group name"
          onChange={(e) => setGroup(e.target.value)}
        />
        <button onClick={() => void act({ kind: 'group', name: group }).catch(() => {})}>
          Save
        </button>
      </label>
    </>
  )
}
export function Preview({
  ctx,
  chip,
  draft,
  replace,
  close,
}: {
  ctx: Context
  chip: Chip
  draft: Draft
  replace: (chip: Chip) => void
  close: () => void
}) {
  const [item, set] = useState(chip)
  const [range, lines] = useState(chip.range ?? '')
  const [full, include] = useState(chip.full ?? false)
  const [media, src] = useState<{ url: string; chip: Chip; scope: string }>()
  const scope = JSON.stringify([ctx.scope.project, ctx.project.permission, range, full])
  const url = media?.chip === chip && media.scope === scope ? media.url : undefined
  const [error, failure] = useState('')
  const [loading, load] = useState(false)
  const historical = Boolean(chip.snapshot)
  useEffect(() => {
    let gone = false
    load(true)
    src(undefined)
    failure('')
    const task = historical
      ? Promise.resolve(chip)
      : invoke<Chip>('preview', {
          project: ctx.scope.project,
          chip: { ...chip, range: full ? '' : range, full },
          query: draft.text,
        })
    void task
      .then((v) => {
        if (gone) return
        set(v)
        if (v.mime?.match(/^(image|video|audio)\//))
          return invoke<string>('media', { project: ctx.scope.project, chip: v }).then((u) => {
            if (!gone) src({ url: u, chip, scope })
          })
      })
      .catch((e) => {
        if (!gone) failure(errorText(e))
      })
      .finally(() => {
        if (!gone) load(false)
      })
    return () => {
      gone = true
    }
  }, [chip, ctx.scope.project, ctx.project.permission, range, full])
  return (
    <Dialog title={chip.label} onClose={close} wide={true}>
      {item.type === 'session' && (
        <button
          onClick={() => {
            const c = ctx.state.chats.find((c) => c.id === item.id)
            if (c && !c.archived) ctx.navigate(forChat(c))
            else failure('Restore the source chat from history first.')
          }}
        >
          <MessageSquare />
          Open source chat
          <ArrowUpRight />
        </button>
      )}
      {chip.type === 'file' && (
        <button
          onClick={() =>
            void openLine(
              ctx.scope.project,
              chip.id,
              parseInt(range.replace(/^L/, ''), 10) || 1,
            ).catch((e) => failure(errorText(e)))
          }
        >
          <ArrowUpRight />
          Open in editor
        </button>
      )}
      {chip.type === 'file' && !item.mime && !historical && (
        <div className="row">
          <label>
            Lines
            <input
              disabled={full}
              placeholder="Relevant excerpt"
              value={range}
              onChange={(e) => lines(e.target.value)}
            />
          </label>
          <label>
            <input type="checkbox" checked={full} onChange={(e) => include(e.target.checked)} />
            Full file
          </label>
        </div>
      )}
      {url && (
        <AssetReview
          ctx={ctx}
          close={close}
          source={{
            url,
            name: item.label,
            digest: item.digest,
            origin: item.type === 'attachment' ? 'Attachment ' + item.id : 'File ' + item.id,
          }}
        />
      )}
      <pre>{loading ? 'Reading…' : error || item.preview || 'Empty'}</pre>
      {!historical && (
        <button
          className="primary"
          disabled={Boolean(error || loading)}
          onClick={() => {
            replace({ ...chip, range: full ? '' : range, full })
            close()
          }}
        >
          Use in chat
        </button>
      )}
    </Dialog>
  )
}
export async function pickAttachments(scope: Scope, source: 'file' | 'folder' | File[]) {
  if (typeof source === 'string')
    return invoke<Chip[]>('attach', { project: scope.project, source })
  const out: Chip[] = []
  for (const file of source) {
    if (file.size > 48 * 1024 * 1024) throw Error('Use the attachment picker for large files.')
    const bytes = await new Promise<string>((resolve, reject) => {
      const reader = new FileReader()
      reader.onload = () => resolve(String(reader.result).split(',')[1])
      reader.onerror = () => reject(reader.error)
      reader.readAsDataURL(file)
    })
    out.push(
      ...(await invoke<Chip[]>('attach', {
        project: scope.project,
        source: 'paste',
        name: file.name,
        bytes,
      })),
    )
  }
  return out
}
