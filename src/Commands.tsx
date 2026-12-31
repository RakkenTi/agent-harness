import { useState, useEffect } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { Context } from './App'
import type { Choice } from './Composer'
import { errorText, type Project } from './model'
type Source = { name: string; source: string; type: string }
export function useSources(project: Project) {
  const [items, set] = useState<Source[]>([])
  useEffect(() => {
    let skip = false
    set([])
    void invoke<Source[]>('command_catalog', { project: project.id })
      .then((v) => {
        if (!skip) set(v)
      })
      .catch(() => {})
    return () => {
      skip = true
    }
  }, [project.id, project.indexed, project.permission])
  return items
}
export function commandChoices(
  items: Source[],
  user: Context['state']['commands'],
  project: string,
): Choice[] {
  const known = new Set<string>()
  const choices: Choice[] = []
  for (const row of user
    .filter((c) => !c.project || c.project === project)
    .sort((a, b) => Number(!!b.project) - Number(!!a.project))) {
    const label = '/' + row.name
    if (!known.has(label))
      choices.push({
        label,
        hint: row.project ? 'Project command' : 'Custom command',
        insert: String(row.template),
      })
    known.add(label)
  }
  for (const v of items) {
    const label = '/' + v.name
    if (!known.has(label))
      choices.push({
        label,
        hint: v.type,
        command: 'inspect',
        chip: { type: 'file', id: v.source, label: v.source, project, full: true },
      })
  }
  return choices
}
export function Commands({ ctx }: { ctx: Context }) {
  const [name, set] = useState('')
  const [template, edit] = useState('')
  const [workspace, all] = useState(false)
  const [error, report] = useState('')
  const sources = useSources(ctx.project)
  const own = ctx.state.commands.filter((c) => !c.project || c.project === ctx.project.id)
  async function save(name: string, workspace: boolean, remove = false) {
    try {
      await ctx.act({ kind: 'command', name, workspace, template, remove })
      set('')
      edit('')
      report('')
    } catch (e) {
      report(errorText(e))
    }
  }
  return (
    <>
      <p>
        Commands insert editable instructions. Project workflows and skills open for inspection before
        you attach them.
      </p>
      <form
        className="stack"
        onSubmit={(e) => {
          e.preventDefault()
          void save(name, workspace)
        }}
      >
        <label>
          Command
          <input value={name} onChange={(e) => set(e.target.value)} placeholder="check-build" required />
        </label>
        <label>
          Workflow
          <textarea
            rows={4}
            value={template}
            onChange={(e) => edit(e.target.value)}
            placeholder="List the steps to reuse"
            required
          />
        </label>
        <label>
          <input type="checkbox" checked={workspace} onChange={(e) => all(e.target.checked)} />
          Available in all projects
        </label>
        <div>
          <button type="submit" className="primary">
            {own.some((c) => c.name === name && workspace === !c.project)
              ? 'Update command'
              : 'Save command'}
          </button>
        </div>
      </form>
      {error && (
        <p className="warning" role="alert">
          {error}
        </p>
      )}
      {own.map((c) => (
        <section className="record" key={c.id}>
          <strong>/{String(c.name)}</strong>{' '}
          <small>{c.project ? ctx.project.name : 'All projects'}</small>
          <p>{String(c.template)}</p>
          <div className="actions">
            <button onClick={() => ctx.insert(String(c.template))}>Use in chat</button>
            <button
              onClick={() => {
                set(String(c.name))
                edit(String(c.template))
                all(!c.project)
              }}
            >
              Edit
            </button>
            <button onClick={() => save(String(c.name), !c.project, true)}>Remove</button>
          </div>
        </section>
      ))}
      <h3>Project sources</h3>
      {!sources.length && (
        <p>Discover Markdown in .agent/commands or a SKILL.md inside each .agents/skills subfolder.</p>
      )}
      {sources.map((s) => (
        <section key={s.source} className="record">
          <button
            onClick={() => ctx.inspect({ type: 'file', id: s.source, label: s.source, full: true })}
          >
            /{s.name}
          </button>
          <p>{s.source}</p>
        </section>
      ))}
    </>
  )
}
