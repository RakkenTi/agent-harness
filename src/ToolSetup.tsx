import { useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { Context } from './App'
import { errorText } from './model'

const toolNames = {
  codex: 'Codex CLI',
  git: 'Git',
  godot: 'Godot',
  python: 'Python',
  ffmpeg: 'FFmpeg',
  ffprobe: 'FFprobe',
  pdftotext: 'PDF text extraction',
  node: 'Node.js',
  cargo: 'Rust and Cargo',
}
const policy = {
  autoTools: 'Set up missing tools for trusted projects',
  toolUpdates: 'Update managed tools automatically',
}

export function ToolSetup({ ctx, page }: { ctx: Context; page?: boolean }) {
  const { cap, project } = ctx
  const [area, select] = useState('global')
  const [pending, busy] = useState('')
  const [message, show] = useState('')
  const [error, fail] = useState('')
  const general = ctx.state.settings.find((s) => s.id === 'global')!
  const current = area === 'project' ? project : general
  async function run(label: string, work: () => Promise<unknown>) {
    fail('')
    show('')
    busy(label)
    try {
      await work()
    } catch (e) {
      fail(errorText(e))
    } finally {
      busy('')
    }
  }
  function install(name: string) {
    void run(name, async () => {
      const response = await invoke<{ result: string }>('setup_tool', { project: project.id, name })
      show(response.result)
      ctx.probe()
    })
  }
  return (
    <details data-page={page} open={page}>
      <summary>
        Development tools <small>{project.name}</small>
      </summary>
      <p>
        Harness reuses compatible installations. New tools stay in this project’s private profile.
        Untrusted projects need approval.
      </p>
      <fieldset disabled={!!pending} className="stack">
        <label>
          Apply to
          <select value={area} onChange={(e) => select(e.target.value)}>
            <option value="global">All projects</option>
            <option value="project">{project.name}</option>
          </select>
        </label>
        {Object.entries(policy).map(([setting, label]) => {
          const key = setting as keyof typeof policy
          const inherited = general[key] ?? key === 'autoTools'
          return (
            <label key={key}>
              {label}
              <select
                value={
                  current[key] == null && area === 'project'
                    ? 'inherit'
                    : String(current[key] ?? inherited)
                }
                onChange={(e) => {
                  const value = e.target.value === 'inherit' ? null : e.target.value === 'true'
                  void run(key, () =>
                    ctx.act({
                      kind: 'configure',
                      key,
                      value,
                      target: area,
                      version: current.preferencesRevision ?? 0,
                    }),
                  )
                }}
              >
                {area === 'project' && (
                  <option value="inherit">Default · {inherited ? 'On' : 'Off'}</option>
                )}
                <option value="true">On</option>
                <option value="false">Off</option>
              </select>
            </label>
          )
        })}
      </fieldset>
      {cap?.sourceError && <p className="warning">{cap.sourceError}</p>}
      {error && (
        <p role="alert" className="warning">
          {error}
        </p>
      )}
      {message && <p role="status">{message}</p>}
      {Object.entries(toolNames).map(([name, label]) => {
        const tool = cap?.inventory?.[name]
        return (
          <details key={name}>
            <summary>
              {label}
              <small>{tool?.version ?? (cap ? 'Unavailable' : 'Checking…')}</small>
            </summary>
            <p>
              {tool?.owner === 'external'
                ? 'Using your installation'
                : tool?.owner === 'harness'
                  ? 'Managed by Harness'
                  : tool?.error}
            </p>
            {tool?.path && <pre>{tool.path}</pre>}
            {tool?.hash && <pre>SHA-256 {tool.hash}</pre>}
            {tool && tool.owner !== 'external' && (
              <button disabled={!!pending || !!cap?.sourceError} onClick={() => install(name)}>
                {pending === name
                  ? 'Checking package…'
                  : tool.owner === 'harness'
                    ? 'Check for a signed update'
                    : 'Set up or repair'}
              </button>
            )}
          </details>
        )
      })}
    </details>
  )
}
