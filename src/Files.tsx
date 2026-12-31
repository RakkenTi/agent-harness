import { useEffect, useRef, useState, type PointerEvent } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Folder, FolderOpen, File, Plus, Search, ArrowUpRight, RefreshCw, Eye } from 'lucide-react'
import { type Chip, errorText, remember, keep } from './model'
import type { Context } from './App'
import { Tool } from './ui'

type Hit = Chip & { symbol?: string; size: number }
type Change = { path: string; staged: string; working: string }
type Tree = {
  ctx: Context
  edits: Change[]
  refresh: number
  query: string
  folder: string
  depth: number
}
const under = (path: string, root: string) => path === root || path.startsWith(root + '/')
const relative = (path: string) => path.split('/').at(-1)
function status({ staged, working }: Change) {
  if (staged === '?') return 'Untracked'
  if (staged === 'U' || working === 'U') return 'Conflict'
  if (working === 'D') return 'Deleted'
  return [staged.trim() ? 'Staged' : '', working.trim() ? 'Edited' : ''].filter(Boolean).join(' · ')
}
function Entry({ item, tree }: { item: Hit; tree: Tree }) {
  const { ctx, depth, edits, query } = tree
  const folder = item.type === 'folder'
  const pref = 'tree.' + ctx.project.id + '.' + item.id
  const [open, toggle] = useState(() => remember(pref, false))
  const from = useRef<{ x: number; y: number; moved: boolean } | null>(null)
  const ignoreClick = useRef(false)
  const path = item.id
  const marks = edits.filter((f) => under(f.path, path))
  const owners = ctx.state.tasks.filter(
    (t) =>
      t.project === ctx.project.id &&
      ['working', 'queued', 'redirecting', 'verifying'].includes(t.status) &&
      t.paths.some((p) => under(p, path) || under(path, p)),
  )
  const detail = [
    marks.length ? (folder ? marks.length + ' changed' : status(marks[0])) : '',
    ...owners.map((t) => t.role + ' ' + t.number),
  ]
    .filter(Boolean)
    .join(' · ')
  function pointer(e: PointerEvent<HTMLButtonElement>) {
    const current = from.current
    if (!current || !e.currentTarget.hasPointerCapture(e.pointerId)) return
    if (Math.hypot(e.clientX - current.x, e.clientY - current.y) > 6) current.moved = true
    if (current.moved)
      ctx.drag(
        item,
        e.screenX,
        e.screenY,
        e.type === 'pointerup' ? 'drop' : e.type === 'pointercancel' ? 'cancel' : 'move',
      )
    if (e.type !== 'pointermove') {
      ignoreClick.current = current.moved
      from.current = null
    }
  }
  return (
    <>
      <div className="row file-entry" data-path={path} style={{ paddingLeft: Math.min(60, depth * 14) }}>
        <button
          title={path}
          aria-expanded={folder ? open : undefined}
          onPointerDown={(e) => {
            if (e.button === 0 && e.isPrimary) {
              e.currentTarget.setPointerCapture(e.pointerId)
              ignoreClick.current = false
              from.current = { x: e.clientX, y: e.clientY, moved: false }
            }
          }}
          onPointerMove={pointer}
          onPointerUp={pointer}
          onPointerCancel={pointer}
          onLostPointerCapture={() => {
            if (from.current?.moved) ctx.drag(item, 0, 0, 'cancel')
            from.current = null
          }}
          onClick={(e) => {
            if (ignoreClick.current && e.detail) {
              ignoreClick.current = false
              return
            }
            if (folder) {
              toggle(!open)
              keep(pref, !open)
            } else ctx.inspect(item)
          }}
        >
          {folder ? open ? <FolderOpen /> : <Folder /> : <File />}
          <span>
            {query ? path : relative(path)}
            {item.symbol && <small>{item.symbol}</small>}
            {detail && <small className="file-state">{detail}</small>}
          </span>
        </button>
        {folder ? (
          <Tool label={'Preview ' + path} onClick={() => ctx.inspect(item)}>
            <Eye />
          </Tool>
        ) : (
          <Tool
            label={'Open ' + path + ' in editor'}
            onClick={() =>
              void invoke('open_external', {
                tool: 'editor',
                project: ctx.project.id,
                path,
                line: parseInt(item.symbol ?? '', 10) || 1,
                task: '',
              }).catch((e) => ctx.report(errorText(e)))
            }
          >
            <ArrowUpRight />
          </Tool>
        )}
        <Tool label={'Attach ' + path + ' to chat'} onClick={() => ctx.reference(item)}>
          <Plus />
        </Tool>
      </div>
      {folder && open && <Entries {...tree} query="" folder={path} depth={depth + 1} />}
    </>
  )
}
function Entries(tree: Tree) {
  const { ctx, query, folder, refresh } = tree
  const [rows, update] = useState<Hit[]>([])
  const [pages, show] = useState(1)
  const [err, error] = useState('')
  const [loading, wait] = useState(true)
  const [more, hasMore] = useState(false)
  useEffect(() => {
    let done = false
    const project = ctx.scope.project
    const size = 120
    wait(true)
    error('')
    const load = async () => {
      if (query) return invoke<Hit[]>('search_files', { project, query, limit: pages * size + 1 })
      const list: Hit[] = []
      for (let page = 0; page < pages && !done; page++) {
        const slice = await invoke<Hit[]>('list_folder', {
          project,
          folder,
          offset: page * size,
          limit: size + 1,
        })
        if (page + 1 === pages || slice.length <= size) {
          list.push(...slice)
          break
        }
        list.push(...slice.slice(0, size))
      }
      return list
    }
    void load()
      .then((items) => {
        if (!done) {
          update(items.slice(0, size * pages))
          hasMore(items.length > size * pages)
        }
      })
      .catch((e) => {
        if (!done) error(errorText(e))
      })
      .finally(() => {
        if (!done) wait(false)
      })
    return () => {
      done = true
    }
  }, [ctx.project.id, ctx.project.indexed, folder, query, pages, refresh])
  if (err) return <p role="alert">{err}</p>
  return (
    <>
      {!rows.length && (
        <p>
          {loading || ctx.project.indexing
            ? 'Reading files…'
            : query
              ? 'No matches.'
              : 'This folder is empty.'}
        </p>
      )}
      {rows.map((h) => (
        <Entry key={h.id} item={h} tree={tree} />
      ))}
      {more && (
        <button disabled={loading} onClick={() => show(pages + 1)}>
          Show more
        </button>
      )}
    </>
  )
}
export default function Files({ ctx }: { ctx: Context }) {
  const [query, search] = useState('')
  const [edits, set] = useState<Change[]>([])
  const [error, report] = useState('')
  const [refresh, reload] = useState(0)
  const { id, trusted, git, indexed } = ctx.project
  useEffect(() => {
    let stale = false
    let timer: ReturnType<typeof setTimeout>
    set([])
    report('')
    if (!trusted || !git) return
    async function read() {
      try {
        const data = await invoke<{ files: Change[] }>('review', {
          project: id,
          request: { op: 'summary' },
        })
        if (!stale) {
          set(data.files)
          report('')
        }
      } catch (e) {
        if (!stale) report(errorText(e))
      }
      if (!stale) timer = setTimeout(read, 20000)
    }
    void read()
    return () => {
      stale = true
      clearTimeout(timer)
    }
  }, [id, trusted, git, indexed, refresh])
  return (
    <>
      <div className="row">
        <label className="file-search grow">
          <Search />
          <input
            autoFocus
            type="search"
            placeholder="Paths, symbols, references"
            value={query}
            onChange={(e) => search(e.target.value)}
          />
        </label>
        <Tool
          label="Refresh files"
          onClick={() => {
            reload(refresh + 1)
            void invoke('refresh_index', { project: id }).catch((e) => report(errorText(e)))
          }}
        >
          <RefreshCw />
        </Tool>
      </div>
      {error && <p role="alert">{error}</p>}
      {edits.length > 0 && (
        <button onClick={() => ctx.panel('git')}>{edits.length} changed · Review</button>
      )}
      <Entries
        key={id + '/' + query}
        ctx={ctx}
        edits={edits}
        refresh={refresh}
        query={query.trim()}
        folder=""
        depth={0}
      />
    </>
  )
}
