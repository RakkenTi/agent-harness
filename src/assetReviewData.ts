import type { Action, Chip, RecordRow } from './model'

export type AssetSource = {
  url: string
  name: string
  origin: string
  digest?: string
  size?: number
  phase?: 'Before' | 'After'
}
export type Point = { x: number; y: number }
export type Anchor = { point?: Point; time?: number }
export type AssetNote = Anchor & { id: string; text: string; digest: string }

const allowed =
  /^data:(image\/(?:png|jpeg|webp|gif)|audio\/(?:wav|ogg|mpeg|flac|mp4)|video\/(?:mp4|webm|x-matroska|quicktime|x-msvideo));base64,/
export const mimeOf = (url: string) => allowed.exec(url)?.[1]
export const validHash = (value?: string): value is string => /^[a-f0-9]{64}$/.test(value ?? '')

export function candidates(rows: RecordRow[], project: string, source: AssetSource): Chip[] {
  const type = mimeOf(source.url)?.split('/')[0]
  return rows.flatMap((row) => {
    if (
      row.project !== project ||
      row.expired ||
      typeof row.mime !== 'string' ||
      row.mime.split('/')[0] !== type ||
      !mimeOf('data:' + row.mime + ';base64,') ||
      typeof row.digest !== 'string' ||
      !validHash(row.digest) ||
      source.digest === row.digest
    )
      return []
    return [
      {
        type: 'attachment' as const,
        project,
        id: row.id,
        label: String(row.label),
        digest: row.digest,
        mime: row.mime,
      },
    ]
  })
}

// Decode only bounded responses from the host. Never dereference a URL.
function bytes(url: string): ArrayBuffer {
  if (!mimeOf(url) || url.length > 24 * 1024 * 1024) throw Error('Local decoding limit reached.')
  const binary = atob(url.slice(url.indexOf(',') + 1))
  const data = new Uint8Array(binary.length)
  for (let i = 0; i < data.length; i++) data[i] = binary.charCodeAt(i)
  return data.buffer
}

export async function fingerprint(url: string) {
  const result = await crypto.subtle.digest('SHA-256', bytes(url))
  return [...new Uint8Array(result)].map((v) => v.toString(16).padStart(2, '0')).join('')
}

export function peaks(
  buffer: Pick<AudioBuffer, 'length' | 'numberOfChannels' | 'getChannelData'>,
  bins = 200,
) {
  const count = Math.min(bins, buffer.length)
  const values = new Float32Array(count)
  for (let c = 0; c < buffer.numberOfChannels; c++) {
    const channel = buffer.getChannelData(c)
    for (let i = 0; i < count; i++) {
      const end = Math.floor(((i + 1) * channel.length) / count)
      let peak = values[i]
      for (let j = Math.floor((i * channel.length) / count); j < end; j++)
        peak = Math.max(peak, Math.abs(channel[j]))
      values[i] = Math.min(peak, 1)
    }
  }
  return [...values]
}

export async function waveform(url: string, duration: number) {
  if (!(duration > 0 && duration <= 300) || typeof OfflineAudioContext === 'undefined')
    throw Error('Waveform unavailable')
  return peaks(await new OfflineAudioContext(1, 1, 16000).decodeAudioData(bytes(url)))
}

export function clock(time: number) {
  const ms = Math.round(time * 1000)
  return Math.floor(ms / 60000) + ':' + ((ms % 60000) / 1000).toFixed(3).padStart(6, '0')
}

export function position(anchor: Anchor) {
  return (
    [
      anchor.time == null ? '' : clock(anchor.time),
      anchor.point ? 'X ' + anchor.point.x + '% · Y ' + anchor.point.y + '%' : '',
    ]
      .filter(Boolean)
      .join(' · ') || 'Whole image'
  )
}

// Each digest identifies a one-line virtual document in the native redacted
// comment journal, independent of mutable filenames and worktree locations.
export function annotation(digest: string, anchor: Anchor, text: string): Action {
  if (!validHash(digest)) throw Error('Review requires a verified version.')
  return {
    kind: 'comment',
    task: '',
    path: 'asset-review/' + digest,
    line: 1,
    revision: 'asset-v1:' + JSON.stringify(anchor),
    text: text.trim(),
  }
}

export function readNote(row: RecordRow, project: string, digest: string): AssetNote[] {
  if (
    row.project !== project ||
    row.path !== 'asset-review/' + digest ||
    typeof row.revision !== 'string' ||
    !row.revision.startsWith('asset-v1:') ||
    typeof row.text !== 'string' ||
    !row.text.trim()
  )
    return []
  try {
    const { point, time } = JSON.parse(row.revision.slice('asset-v1:'.length))
    if (
      point !== undefined &&
      (!point || ![point.x, point.y].every((v) => Number.isFinite(v) && v >= 0 && v <= 100))
    )
      return []
    if (
      time !== undefined &&
      (!Number.isFinite(time) || time < 0 || time > Number.MAX_SAFE_INTEGER / 1000)
    )
      return []
    return [{ id: row.id, digest, text: row.text, point, time }]
  } catch {
    return []
  }
}

export function feedback(groups: { source: AssetSource; notes: AssetNote[] }[]) {
  return groups
    .filter((g) => g.notes.length)
    .map(({ source, notes }) =>
      [
        'Feedback on ' + JSON.stringify(source.name) + ' · ' + source.origin,
        'SHA-256 ' + source.digest,
        ...notes.map((n, i) => i + 1 + '. ' + position(n) + ' — ' + n.text),
      ].join('\n'),
    )
    .join('\n\n')
}
