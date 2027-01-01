export type RojoScript = {
  path: string
  kind: string
  instances: Array<{ instance: string; kind: string }>
}

export type RojoSession = {
  tool: { path: string; digest: string } | null
  server: { manifest: string; revision: string; port: number } | null
}

export type RojoReport = {
  manifests: string[]
  selected: string
  scripts: RojoScript[]
  places: string[]
  models: string[]
  error: string
  partial: boolean
  gitAvailable: boolean
  historyError?: string
  session: RojoSession
  checkpoints: Array<{ commit: string; at: number; path: string }>
  plan: null | {
    name: string
    revision: string
    port: number
    place: boolean
    bytes: number
    files: number
    allowedPlaces: string[]
    warnings: string[]
    inputs: string[]
    nodes: Array<{ instance: string; className: string; source: string | null }>
  }
}

export type RojoBuild = { file: string; bytes: number; digest: string; revision: string }
export type ScriptSource = { path: string; content: string; base: string }
export type ScriptDraft = { source: ScriptSource; content: string }
export type ScriptReview = {
  ticket: string
  path: string
  before: string
  after: string
  beforeHash: string
  afterHash: string
  rollback: string | null
}

export function lineEndings(original: string, input: string) {
  // A textarea exposes normalized line endings. Keep uniform Windows sources
  // byte-for-byte outside the intended change, including their final newline.
  return original.includes('\r\n') && !original.replace(/\r\n/g, '').includes('\n')
    ? input.replace(/\r?\n/g, '\r\n')
    : input
}

export function changedLines(before: string, after: string) {
  const left = before.split('\n')
  const right = after.split('\n')
  let first = 0
  while (first < left.length && first < right.length && left[first] === right[first]) first++
  let end = 0
  while (
    end < left.length - first &&
    end < right.length - first &&
    left[left.length - 1 - end] === right[right.length - 1 - end]
  )
    end++
  return {
    line: first + 1,
    removed: left.slice(first, left.length - end).join('\n'),
    added: right.slice(first, right.length - end).join('\n'),
  }
}
