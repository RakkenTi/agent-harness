/** Only known local tools can be launched. Form data never enters these calls. */
export const routes = {
  blender: ['desktop_tools', 'blender', 'Set up Blender'],
  godot: ['desktop_tools', 'godot', 'Set up Godot'],
  meshy: ['open_workspace', 'meshy', 'Plan in Meshy'],
  mesh: ['desktop_tools', 'mesh', 'Review Meshy proposal'],
  voice: ['open_workspace', 'voice', 'Open Voice Studio'],
  eleven: ['desktop_tools', 'voice', 'Review in ElevenLabs'],
  studio: ['open_workspace', 'studio', 'Open Game Studio'],
  wiki: ['open_workspace', 'wiki', 'Open Game Wiki'],
} as const
export type Route = keyof typeof routes

export type ArtReview = {
  format: 'roblox-art/1'
  targetStuds: number
  scale: number
  budget: number
  triangles: number[]
  vertices: number
  bones: number
  hasUV: boolean
  sha256: { 'asset.fbx': string; 'review.obj': string }
}
export type Cue =
  { kind: 'line'; speaker: string; text: string } | { kind: 'sfx'; duration: string; text: string }
export type Page = {
  id: string
  kind: string
  version: string
  title: string
  text: string
  studs: string
  budget: string
}
export type Stat = { name: string; value: string }
export const kinds = ['item', 'character', 'ability', 'enemy', 'mechanic', 'location']
export const emptyPage: Page = {
  id: '',
  kind: 'item',
  version: 'v1',
  title: '',
  text: '',
  studs: '4',
  budget: '20000',
}

function integer(n: unknown, min: number, max: number): n is number {
  return typeof n === 'number' && Number.isInteger(n) && n >= min && n <= max
}
function exact(obj: unknown, fields: string): obj is Record<string, unknown> {
  const keys = fields.split(' ')
  return (
    !!obj &&
    typeof obj === 'object' &&
    !Array.isArray(obj) &&
    Object.keys(obj).length === keys.length &&
    keys.every((k) => Object.hasOwn(obj, k))
  )
}

export function parseReview(raw: string): ArtReview {
  const message = 'Choose the asset-review.json from a checked Blender export.'
  if (raw.length > 8192) throw Error(message)
  let value: unknown
  try {
    value = JSON.parse(raw)
  } catch {
    throw Error(message)
  }
  if (
    !exact(value, 'format targetStuds scale budget triangles vertices bones hasUV sha256') ||
    value.format !== 'roblox-art/1' ||
    typeof value.hasUV !== 'boolean' ||
    typeof value.targetStuds !== 'number' ||
    !(value.targetStuds >= 0.01 && value.targetStuds <= 10000) ||
    typeof value.scale !== 'number' ||
    !(value.scale >= 0.001 && value.scale <= 1000) ||
    !integer(value.budget, 4, 20000) ||
    !integer(value.vertices, 4, 120000) ||
    !integer(value.bones, 0, 100000) ||
    !Array.isArray(value.triangles) ||
    value.triangles.length < 1 ||
    value.triangles.length > 64 ||
    !exact(value.sha256, 'asset.fbx review.obj') ||
    !Object.values(value.sha256).every((x) => typeof x === 'string' && /^[a-f0-9]{64}$/.test(x))
  )
    throw Error(message)
  const budget = value.budget
  if (
    !value.triangles.every((n) => integer(n, 1, budget)) ||
    value.triangles.reduce((a, b) => a + b, 0) > 120000
  )
    throw Error(message)
  return value as ArtReview
}

export async function matchFile(file: File, review: ArtReview) {
  const name = file.name.toLowerCase().endsWith('.fbx')
    ? 'asset.fbx'
    : file.name.toLowerCase().endsWith('.obj')
      ? 'review.obj'
      : undefined
  if (!name || file.size < 1 || file.size > (name === 'asset.fbx' ? 64 : 12) * 1024 * 1024)
    throw Error('Choose an exported FBX up to 64 MiB or an OBJ up to 12 MiB.')
  const bytes = await file.arrayBuffer()
  if (file.size !== bytes.byteLength) throw Error('File size changed. Select it again.')
  const digest = await crypto.subtle.digest('SHA-256', bytes)
  const hash = Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('')
  if (hash !== review.sha256[name])
    throw Error('The file differs from the Blender report. Check the export version.')
  return name
}

export function size(page: Page) {
  const target = Number(page.studs),
    budget = Number(page.budget)
  if (
    !/^\d{1,5}(\.\d{1,4})?$/.test(page.studs) ||
    target < 0.01 ||
    target > 10000 ||
    !/^\d+$/.test(page.budget) ||
    !integer(budget, 4, 20000)
  )
    throw Error('Use 0.01–10,000 studs and a budget of 4–20,000 triangles per mesh.')
  return { target, budget }
}

const controls = /[\u0000-\u001f\u007f-\u009f\u2028-\u202e\u2066-\u2069\ufeff\ud800-\udfff]/u
function plain(text: string, max: number) {
  return !!text && text.length <= max && !controls.test(text)
}

export function wikiInput(page: Page, extra: Stat[]) {
  const { target, budget } = size(page)
  const id = page.id.trim(),
    title = page.title.trim(),
    text = page.text.trim(),
    version = page.version.trim()
  if (!/^[a-z][a-z0-9-]{0,63}$/.test(id))
    throw Error('Use a lowercase page ID starting with a letter. Separate words with hyphens.')
  if (!/^[A-Za-z0-9][A-Za-z0-9._-]{0,79}$/.test(version) || !kinds.includes(page.kind))
    throw Error('Choose a page type and a short version such as v1.2.')
  if (!plain(title, 140) || !plain(text.replaceAll('\n', ' '), 4000))
    throw Error('Add a title and a description without tabs or hidden characters.')
  const stats: Record<string, number> = { 'Target studs': target, 'Triangle budget': budget }
  if (extra.length > 6) throw Error('Use up to six additional stats.')
  for (const stat of extra) {
    const name = stat.name.trim(),
      raw = stat.value.trim()
    if (
      !/^[a-zA-Z][a-zA-Z0-9 _-]{0,47}$/.test(name) ||
      Object.keys(stats).some((k) => k.toLowerCase() === name.toLowerCase()) ||
      !/^-?\d{1,10}(\.\d{1,6})?$/.test(raw) ||
      Math.abs(Number(raw)) > 1e9
    )
      throw Error(
        'Give each stat a different short name and a number up to 1 billion with at most six decimals.',
      )
    stats[name] = Number(raw)
  }
  return { id, title, text, version, kind: page.kind, stats }
}

function cell(input: string, max: number) {
  const value = input.trim()
  if (!plain(value, max) || /^[=+\-@]/.test(value))
    throw Error('Use one line per cue and speaker. Avoid tabs and leading =, +, - or @.')
  return value
}

export function cueInput(cues: Cue[]) {
  if (cues.length < 1 || cues.length > 32) throw Error('Use 1–32 cues.')
  return {
    cues: cues.map((cue) => {
      if (cue.kind === 'line')
        return { kind: cue.kind, speaker: cell(cue.speaker, 80), text: cell(cue.text, 1000) }
      const tenths = Math.round(Number(cue.duration) * 10)
      if (!/^\d{1,2}(\.\d)?$/.test(cue.duration) || !integer(tenths, 5, 300))
        throw Error('Use 0.5–30 seconds, in tenths, for each effect.')
      return { kind: cue.kind, tenths, text: cell(cue.text, 450) }
    }),
  }
}

export function modelBrief(page: Page) {
  const { target, budget } = size(page)
  const title = page.title.trim(),
    text = page.text.trim()
  if (!plain(title, 140) || !plain(text.replaceAll('\n', ' '), 4000))
    throw Error('Describe the asset and give it a title first.')
  return (
    'Roblox ' +
    page.kind +
    ' · ' +
    title +
    '\n' +
    text +
    '\n' +
    'Target ' +
    target +
    ' studs on the longest side. Limit each mesh to ' +
    budget +
    ' triangles. Preserve the silhouette, clean up topology and review UVs, normals and collision in a private test place.'
  )
}
