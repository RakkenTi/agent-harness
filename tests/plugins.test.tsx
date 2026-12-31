// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { readFileSync } from 'node:fs'
import { webcrypto } from 'node:crypto'
import type { Context } from '../src/App'
import { LocalPackages, catalog, identify } from '../src/LocalPackages'
import { Plugins, available, enabled } from '../src/Plugins'
import type { Project } from '../src/model'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
})
function fixture() {
  const global = {
    id: 'global',
    preferencesRevision: 18,
    pluginPackages: {} as Record<string, unknown>,
    pluginSafeMode: false,
  }
  const project = {
    id: 'p',
    name: 'First',
    preferencesRevision: 2,
    pluginDenied: {} as Record<string, boolean>,
  }
  const act = vi.fn().mockResolvedValue({})
  const insert = vi.fn()
  const ctx = {
    project,
    scope: { chat: 'c', branch: 'b' },
    act,
    insert,
    state: {
      settings: [global],
      projects: [project],
      runs: [{ id: 'r', chat: 'c', branch: 'b', project: 'p' }],
      tasks: [
        { id: '1', role: 'Current worker', run: 'r', project: 'p', chat: 'c', status: 'completed' },
        { id: '2', role: 'Other worker', run: 'r', project: 'q', chat: 'c' },
      ],
      artifacts: [
        { id: '1', project: 'p', run: 'r', label: 'Current art' },
        { id: '2', project: 'q', run: 'r', label: 'Private art' },
      ],
    },
  } as unknown as Context
  const install = (index: number) => {
    const { id, version, digest, settings } = catalog[index]
    global.pluginPackages[id] = { version, digest, enabled: true, limit: settings.limit[2] }
  }
  return { global, project, act, insert, ctx, install }
}
it('identifies only exact host packages and refuses unverified file bytes', async () => {
  vi.stubGlobal('crypto', webcrypto)
  function file(bytes: Uint8Array) {
    return { size: bytes.length, arrayBuffer: async () => bytes } as unknown as File
  }
  for (const m of catalog) {
    const bytes = readFileSync('src/plugin-packages/' + m.id + '-' + m.version + '.json')
    expect(await identify(file(bytes))).toEqual(m)
    bytes[0] ^= 1
    await expect(identify(file(bytes))).rejects.toThrow('Unverified')
  }
  await expect(identify(file(new Uint8Array(8193)))).rejects.toThrow('8 KB')
})
it('shows access before install and sends only a scoped versioned request', async () => {
  const { ctx, act } = fixture()
  render(<LocalPackages ctx={ctx} />)
  fireEvent.click(screen.getByText('Available locally'))
  expect(screen.getByText(/task-metadata, artifact-metadata/)).toBeTruthy()
  fireEvent.click(screen.getByText('Install Asset inventory 1.0.0'))
  await waitFor(() =>
    expect(act).toHaveBeenCalledWith({
      kind: 'configure',
      target: 'global',
      version: 18,
      key: 'pluginPackages',
      value: { op: 'install', api: 1, id: 'local.inventory', version: '1.0.0' },
    }),
  )
})
it('isolates progress and artifact data and inserts a workflow only at user request', () => {
  const { ctx, project, insert, install, global } = fixture()
  install(1)
  const page = render(<LocalPackages ctx={ctx} />)
  expect(screen.getByText(/Current worker/)).toBeTruthy()
  expect(screen.getByText(/Current art/)).toBeTruthy()
  expect(screen.queryByText(/Private art|Other worker/)).toBeNull()
  expect(insert).not.toHaveBeenCalled()
  fireEvent.click(screen.getByText('Add review to draft'))
  expect(insert).toHaveBeenCalledWith(expect.stringContaining('read-only'))
  project.pluginDenied['local.inventory'] = true
  page.rerender(<LocalPackages ctx={ctx} />)
  expect(screen.queryByText(/Current worker/)).toBeNull()
  project.pluginDenied['local.inventory'] = false
  global.pluginSafeMode = true
  page.rerender(<LocalPackages ctx={ctx} />)
  expect(screen.queryByText(/Current art/)).toBeNull()
})
it('names the affected project on update and quarantines a changed package', () => {
  const { ctx, install, global } = fixture()
  install(0)
  const page = render(<LocalPackages ctx={ctx} />)
  fireEvent.click(screen.getByText('Updates'))
  expect(screen.getByText(/Affected projects · First/)).toBeTruthy()
  expect(screen.getByText('Update Asset inventory 1.1.0')).toBeTruthy()
  global.pluginPackages['local.inventory'] = {
    enabled: true,
    version: '1.0.0',
    digest: 'changed',
    limit: 10,
  }
  page.rerender(<LocalPackages ctx={ctx} />)
  fireEvent.click(screen.getByText('Problems (1)'))
  expect(screen.getByText(/Identity or integrity mismatch/)).toBeTruthy()
})
it('reports rollback slot damage and explains global dependency revocation', () => {
  const { ctx, install, global } = fixture()
  install(1)
  install(2)
  const page = render(<LocalPackages ctx={ctx} />)
  expect(screen.getByText(/also disables Portable filenames/)).toBeTruthy()
  Object.assign(global.pluginPackages['local.inventory'] as object, {
    previous: { enabled: true, version: '1.0.0', limit: 10, digest: 'changed' },
  })
  page.rerender(<LocalPackages ctx={ctx} />)
  fireEvent.click(screen.getByText('Problems (1)'))
  expect(screen.getByText(/Invalid rollback package/)).toBeTruthy()
})
it('keeps private adapters opt-in across folders, Git, Godot and explicit private fixtures', () => {
  const projects = [
    {},
    { git: true },
    { kind: 'Godot', git: true },
    { kind: 'Godot', trusted: true, provider: {digest:'v1',connector:{name:'Connector'}}, extensionDigest:'v1', extensionMatch: true, plugins: { extension: true, connector: true } },
  ] as unknown as Project[]
  expect(projects.map((p) => available(p, 'game'))).toEqual([false, false, true, true])
  expect(projects.map((p) => enabled(p, 'extension'))).toEqual([false, false, false, true])
  expect(projects.map((p) => available(p, 'connector'))).toEqual([false, false, false, true])
  const disabled = JSON.parse(
    JSON.stringify({ ...projects[3], plugins: { extension: false, connector: false } }),
  )
  expect(available(disabled, 'connector')).toBe(false)
  expect(available(disabled, 'game')).toBe(true)
})
it('suggests Extension only after native detection and never grants trust or connects automatically', async () => {
  const { ctx, act } = fixture()
  const p = ctx.project
  Object.assign(p, { kind: 'Godot', trusted: true, plugins: { extension: true, connector: true } })
  const page = render(<Plugins ctx={ctx} />)
  expect(enabled(p, 'extension')).toBe(false)
  expect(screen.queryByText('Extension')).toBeNull()
  expect(screen.queryByText('Connector')).toBeNull()
  Object.assign(p, { trusted: false, plugins: {}, extensionMatch: true, provider:{name:'Extension',digest:'v1',version:'1.0.0',api:1} })
  page.rerender(<Plugins ctx={ctx} />)
  expect(screen.getByText(/Review project trust before enabling/)).toBeTruthy()
  const button = () => screen.getByText('Extension').parentElement!.querySelector('button')!
  expect(button().disabled).toBe(true)
  p.trusted = true
  page.rerender(<Plugins ctx={ctx} />)
  expect(button().disabled).toBe(false)
  expect(act).not.toHaveBeenCalled()
  fireEvent.click(button())
  await waitFor(() =>
    expect(act).toHaveBeenCalledWith({
      kind: 'configure',
      target: 'project',
      key: 'plugins',
      value: { extension: true },
      version: 2,
    }),
  )
  expect(act).toHaveBeenCalledTimes(1)
})
it('requires the current adapter digest and still offers to disconnect a stale source', () => {
  const p = { ...fixture().ctx.project, trusted: true, connector: true, extensionMatch:true, plugins:{extension:true,connector:true}, extensionDigest:'one', provider:{digest:'one',connector:{name:'Example',origin:'invalid.example'}} } as Project
  expect(enabled(p, 'extension')).toBe(true)
  expect(enabled(p, 'connector')).toBe(true)
  p.extensionDigest='previous'
  expect(enabled(p, 'extension')).toBe(false)
  expect(enabled(p, 'connector')).toBe(false)
  expect(available(p, 'connector')).toBe(true)
  p.connector = false
  expect(available(p, 'connector')).toBe(false)
})
