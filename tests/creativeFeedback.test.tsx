// @vitest-environment jsdom
import { createHash, webcrypto } from 'node:crypto'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { readCreativeFeedback, readFeedback } from '../src/creativeFeedback'
import { StudioFeedback } from '../src/StudioFeedback'
import { PortableExtras } from '../src/PortableExtras'
import { Composer } from '../src/Composer'
import { emptyDraft } from '../src/model'
const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
HTMLDialogElement.prototype.showModal = function () {
  this.open = true
}
HTMLDialogElement.prototype.close = function () {
  this.open = false
}
beforeEach(() => vi.stubGlobal('crypto', webcrypto))
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  invoke.mockReset()
  vi.unstubAllEnvs()
})
const sha256 = 'e'.repeat(64)
const shot = {
  name: 'take.webm',
  scene: 'res://rooms/intro.tscn',
  target: 'Scene/Camera',
  frame: 57,
  time: 1.24,
  sceneSha256: 'b'.repeat(64),
  reportSha256: 'c'.repeat(64),
  sha256,
  x: 0.22,
  y: 0.8,
  text: 'Hold this frame',
  dispatch: true,
}
const studio = { format: 'agent-feedback/1', notes: [shot] }
const version = {
  voice: 'private-voice-id',
  text: 'private script',
  direction: 'private direction',
  takes: [{ hash: sha256 }],
  reviews: [
    { take: 0, decision: 'Accept', atMs: 1, note: 'earlier note' },
    { take: 0, decision: 'Adjust', atMs: 760, note: 'Less noise' },
  ],
}
const voice = {
  format: 'voice-studio/1',
  voices: [],
  cast: [],
  cues: [
    { role: 'Narrator', versions: [version, { ...version, reviews: [] }] },
    { role: '@sfx', versions: [version] },
  ],
}
const mesh = {
  format: 'meshy-prototypes/1',
  caps: { job: 40 },
  jobs: [
    {
      args: { prompt: 'private prompt' },
      task: { id: 'private task', status: 'SUCCEEDED' },
      asset: { sha256, triangles: 95 },
      note: 'Simplify legs',
      verdict: 'Reject',
    },
    { verdict: 'Pending', note: 'not reviewed' },
  ],
}
const entry = {
  id: 'beacon',
  title: 'Beacon',
  text: 'private article',
  private: false,
  spoiler: false,
  unreleased: false,
}
const page = {
  id: entry.id,
  canon: 0,
  held: false,
  history: [{ entry, version: '2.0', source: 'private label' }],
}
const wiki = {
  format: 'game-wiki-archive/1',
  pages: [
    page,
    ...['private', 'spoiler', 'unreleased'].map((flag) => ({
      ...page,
      history: [{ ...page.history[0], entry: { ...entry, title: 'private title', [flag]: true } }],
    })),
    { ...page, held: true },
    { ...page, canon: null },
  ],
}
function setOf(...docs: unknown[]) {
  return JSON.stringify({
    format: 'creative-set/1',
    documents: docs.map((d) => {
      const raw = JSON.stringify(d)
      return { raw, sha256: createHash('sha256').update(raw).digest('hex') }
    }),
  })
}
const mixed = setOf(studio, voice, mesh, wiki, {
  format: 'agent-scene-edit/1',
  edits: [{ op: 'private command' }],
})
function choose(raw: string) {
  const file = {
    name: 'input.json',
    size: raw.length,
    arrayBuffer: async () => new TextEncoder().encode(raw).buffer,
  }
  fireEvent.change(screen.getByLabelText('Studio export'), { target: { files: [file] } })
}
it('retains precise references and only current feedback from a verified private set', async () => {
  const { notes, skipped } = await readCreativeFeedback(mixed)
  expect(notes).toHaveLength(4)
  expect(skipped).toBe(8)
  expect(JSON.stringify(notes)).not.toMatch(/private|dispatch|script|earlier|not reviewed/)
  const [video, audio, prototype, article] = notes.map((n) => JSON.parse(n.data))
  expect(video).toMatchObject({
    scene: shot.scene,
    sceneSha256: shot.sceneSha256,
    reportSha256: shot.reportSha256,
    time: 1.24,
    frame: 57,
  })
  expect(audio).toMatchObject({
    cue: 2,
    take: 1,
    sha256,
    atMs: 760,
    text: 'Less noise',
    role: 'Sound effect',
  })
  expect(prototype).toMatchObject({ triangles: 95, recorded: 'Reject', text: 'Simplify legs' })
  expect(article).toEqual({ kind: 'wiki reference', id: 'beacon', version: '2.0', title: 'Beacon' })
})
it('rejects ambiguity, malformed references, stale hashes, unknown sets and nested documents', async () => {
  for (const value of [
    mixed.replace('Hold this frame', 'Different'),
    setOf(JSON.parse(mixed)),
    setOf(studio, studio),
    setOf(studio, { format: 'unknown' }),
    setOf(...Array(25).fill(studio)),
    '{"format":"agent-feedback/1","fo\\u0072mat":"agent-feedback/1","notes":[]}',
  ])
    await expect(readCreativeFeedback(value)).rejects.toThrow()
  for (const change of [
    { scene: 'res://../secret' },
    { target: '/absolute/name' },
    { target: 'C:\\data\\sample' },
    { name: '../a' },
    { name: 'server/path' },
    { text: 'See https://example.invalid' },
    { text: 'authorization: synthetic' },
    { name: 'a\u200bb' },
    { scene: 'file:///sensitive' },
    { text: 'Use /home/test/project' },
  ]) {
    expect(() =>
      readFeedback(JSON.stringify({ ...studio, notes: [{ ...shot, ...change }] })),
    ).toThrow()
  }
  const duplicate = JSON.stringify(wiki).replace('"held":false', '"held":true,"he\\u006cd":false')
  expect(() => readFeedback(duplicate)).toThrow(/Duplicate/)
  const bad = { ...version, reviews: [{ ...version.reviews[0], take: 5 }] }
  expect(() =>
    readFeedback(JSON.stringify({ ...voice, cues: [{ role: 'A', versions: [bad] }] })),
  ).toThrow()
  expect(() =>
    readFeedback(
      JSON.stringify({ ...mesh, jobs: [{ ...mesh.jobs[0], task: { status: 'FAILED' } }] }),
    ),
  ).toThrow()
})
it('withholds stale Wiki entries even if the archive drops a hold or mislinks its source check', () => {
  const checked = { ...page, history: [{ ...page.history[0], edit: 0 }] }
  const read = (check: unknown) => readFeedback(JSON.stringify({
    ...wiki, pages: [{ ...checked, check }],
  }))
  const match = { state: 'match', index: 0, version: '2.0' }
  expect(read(match)[0].message).toEqual('Beacon')
  for (const change of [{ state: 'withdrawn' }, { state: 'changed' }, { index: 1 }, { version: '2.1' }])
    expect(() => read({ ...match, ...change })).toThrow(/eligible Wiki/)
})
it('preserves Wiki source identity and rejects edits that silently lift restrictions', () => {
  const base = { ...page.history[0], source: 'world', edit: 0 }
  const revised = { ...base, edit: 1, entry: { ...entry, title: 'Edited' } }
  const read = (...history: unknown[]) => readFeedback(JSON.stringify({
    ...wiki, pages: [{ ...page, history, canon: history.length - 1 }],
  }))
  expect(read(base, revised)[0].message).toBe('Edited')
  for (const replacement of [
    { ...base, source: 'elsewhere', version: '2.1' }, { ...revised, source: 'elsewhere' },
    { ...revised, edit: 2 }, { ...revised, version: '2.1' }, base,
  ]) expect(() => read(base, replacement)).toThrow(/eligible Wiki/)
  expect(() => read({ ...base, entry: { ...entry, id: 'other' } }, revised)).toThrow(/eligible Wiki/)
  for (const key of ['private', 'unreleased', 'spoiler']) {
    const limited = { ...base, entry: { ...entry, [key]: true } }
    expect(() => read(limited, revised)).toThrow(/eligible Wiki/)
    expect(read(limited, { ...base, version: '2.1' })[0].message).toBe('Beacon')
  }
})
it('shows exact unsent text, checks recipient and replaces a stale selection on a portable project switch', async () => {
  const append = vi.fn()
  const dialog = (project: string) => (
    <PortableExtras draft="Keep this" project={project} chat="c" append={append} />
  )
  const view = render(dialog('one'))
  fireEvent.click(screen.getByRole('button', { name: 'Local tools and feedback' }))
  choose(mixed)
  const controls = await screen.findAllByRole('checkbox')
  fireEvent.click(controls[1])
  expect(append).not.toHaveBeenCalled()
  expect(
    screen.getByText(/Draft preview for/).parentElement?.querySelector('pre')?.textContent,
  ).toContain('Less noise')
  view.rerender(dialog('two'))
  expect(screen.queryByText(/Draft preview for/)).toBeNull()
  choose(JSON.stringify(mesh))
  fireEvent.click(await screen.findByText('Select visible (1)'))
  fireEvent.click(screen.getByText('Add to draft (1)'))
  expect(append.mock.calls[0][0]).toMatch(/^Keep this[\s\S]*Simplify legs/)
  expect(append.mock.calls[0][0]).not.toMatch(/Less noise|private/)
  expect(invoke).not.toHaveBeenCalled()
})
it.each([false,true])('inserts a selected note without dispatch, bundled desktop tools %s', async (bundled) => {
  vi.stubEnv('VITE_OFFLINE_WORKSPACE', bundled ? '1' : '')
  vi.stubEnv('VITE_DESKTOP_TOOLS', bundled ? '1' : '')
  invoke.mockResolvedValue(undefined)
  const send = vi.fn(),
    command = vi.fn(),
    attach = vi.fn(),
    onDraft = vi.fn()
  render(
    <Composer
      draft={emptyDraft()}
      send={send}
      command={command}
      attach={attach}
      onDraft={onDraft}
      choices={[]}
      stop={vi.fn()}
      report={vi.fn()}
      trusted
      busy={false}
    />,
  )
  fireEvent.click(screen.getByRole('button', { name: 'Attach or reference' }))
  fireEvent.click(screen.getByText(bundled ? 'Creative workspace and feedback' : 'Review Studio feedback'))
  choose(mixed)
  await screen.findByText('Select visible (4)')
  fireEvent.change(screen.getByLabelText('Search assets and notes'), {
    target: { value: 'Sound effect' },
  })
  fireEvent.click(screen.getByText('Select visible (1)'))
  const expected = screen
    .getByText(/Draft preview for/)
    .parentElement?.querySelector('pre')?.textContent
  expect(expected).toContain('Less noise')
  expect(expected).not.toMatch(/private|Beacon|legs|frame/)
  fireEvent.click(screen.getByText('Add to draft (1)'))
  await waitFor(() => expect(onDraft.mock.calls.at(-1)?.[0].text).toBe(expected))
  for (const fn of [send, attach, command]) expect(fn).not.toHaveBeenCalled()
  expect(invoke.mock.calls).toEqual(bundled ? [
    ['restore_companions', {inspect:true}],
    ['open_workspace', {inspect:true}],
    ['desktop_tools', {inspect:true}],
  ] : [])
})
it('blocks excessive insertion and discards previously selected content on a failed read', async () => {
  const onAdd = vi.fn()
  render(<StudioFeedback recipient="test draft" maxBytes={120} onAdd={onAdd} />)
  choose(JSON.stringify(voice))
  fireEvent.click(await screen.findByText('Select visible (1)'))
  expect((screen.getByText('Add to draft (1)') as HTMLButtonElement).disabled).toBe(true)
  choose(mixed.replace('Hold this frame', 'Changed'))
  await screen.findByText(/review document changed/i)
  expect(screen.queryByRole('checkbox')).toBeNull()
  expect(onAdd).not.toHaveBeenCalled()
})
