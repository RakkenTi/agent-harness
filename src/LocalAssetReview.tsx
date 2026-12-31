import { useRef, useState } from 'react'
import { AssetPair } from './AssetReview'
import { type Anchor, type AssetNote, type AssetSource } from './assetReviewData'
import { readFeedback, type ReviewNote, ReviewProblem } from './creativeFeedback'

// File picker results never become attachments or paths. Accept only bounded
// local binary media, with a known signature and a matching filename suffix.
const formats: Record<string, string> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  webp: 'image/webp',
  wav: 'audio/wav',
  mp3: 'audio/mpeg',
  ogg: 'audio/ogg',
  flac: 'audio/flac',
  m4a: 'audio/mp4',
  webm: 'video/webm',
  mp4: 'video/mp4',
  mov: 'video/quicktime',
}
function supported(bytes: Uint8Array, mime: string) {
  const at = (start: number, signature: string) =>
    [...signature].every((c, i) => c.charCodeAt(0) === bytes[start + i])
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const area = (w: number, h: number) => w > 0 && h > 0 && w <= 8192 && h <= 8192 && w * h <= 16_777_216
  if (mime === 'image/png' && at(0, '\x89PNG\r\n\x1a\n') && at(12, 'IHDR'))
    return area(view.getUint32(16), view.getUint32(20))
  if (mime === 'image/jpeg' && at(0, '\xff\xd8')) {
    let i = 2
    while (i + 10 < bytes.length && bytes[i++] === 255) {
      while (bytes[i] === 255) i++
      if (i + 9 >= bytes.length) return false
      const marker = bytes[i++],
        size = view.getUint16(i)
      if (size < 2 || i + size > bytes.length || marker === 218 || marker === 217) return false
      if ([192, 193, 194].includes(marker)) return area(view.getUint16(i + 5), view.getUint16(i + 3))
      i += size
    }
  }
  if (mime === 'image/webp' && at(0, 'RIFF') && at(8, 'WEBP')) {
    if (at(12, 'VP8X') && !(bytes[20] & 2))
      return area(1 + (view.getUint32(24, true) & 0xffffff), 1 + (view.getUint32(26, true) >>> 8))
    if (at(12, 'VP8L') && bytes[20] === 47) {
      const bits = view.getUint32(21, true)
      return area(1 + (bits & 16383), 1 + ((bits >>> 14) & 16383))
    }
    if (at(12, 'VP8 ') && at(23, '\x9d\x01\x2a'))
      return area(view.getUint16(26, true) & 16383, view.getUint16(28, true) & 16383)
  }
  switch (mime) {
    case 'audio/wav':
      return at(0, 'RIFF') && at(8, 'WAVE')
    case 'audio/ogg':
      return at(0, 'OggS')
    case 'audio/flac':
      return at(0, 'fLaC')
    case 'audio/mpeg':
      return at(0, 'ID3') || (bytes[0] === 255 && (bytes[1] & 224) === 224)
    case 'video/webm':
      return at(0, '\x1aE\xdf\xa3')
    case 'audio/mp4':
    case 'video/mp4':
    case 'video/quicktime':
      return at(4, 'ftyp')
    default:
      return false
  }
}

export async function readLocalAsset(file: File): Promise<AssetSource> {
  const ext = /\.([a-z0-9]+)$/i.exec(file.name)?.[1].toLowerCase() ?? ''
  if (
    !Object.hasOwn(formats, ext) ||
    /html|svg|xml/i.test(file.type) ||
    file.size < 32 ||
    file.size > 12 * 1024 * 1024
  )
    throw new ReviewProblem('Choose supported local images, audio or video up to 12 MiB each.')
  const mime = formats[ext]
  const bytes = new Uint8Array(await file.arrayBuffer())
  if (bytes.length !== file.size || !supported(bytes, mime))
    throw new ReviewProblem(
      'Check the file format. Images must fit 16 megapixels and 8,192 pixels per edge.',
    )
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
  const digest = [...hash].map((b) => b.toString(16).padStart(2, '0')).join('')
  const chunks: string[] = []
  for (let i = 0; i < bytes.length; i += 12288)
    chunks.push(btoa(String.fromCharCode(...bytes.subarray(i, i + 12288))))
  return {
    name: file.name,
    size: file.size,
    digest,
    url: 'data:' + mime + ';base64,' + chunks.join(''),
    origin: 'Local preview',
  }
}

function matches(source: AssetSource, notes: ReviewNote[]): AssetNote[] {
  return notes.flatMap((note, i) => {
    if (!source.digest || source.digest !== note.digest) return []
    const data = JSON.parse(note.data)
    const time = data.time ?? (data.atMs != null ? data.atMs / 1000 : undefined)
    const percent = (n: number) => Math.round(n * 1000) / 10
    const point = data.x == null ? undefined : { x: percent(data.x), y: percent(data.y) }
    return [{ id: String(i), digest: source.digest, text: note.message, point, time }]
  })
}

export function LocalAssetReview({
  notes,
  stage,
  disabled,
}: {
  notes: ReviewNote[]
  stage: (note: ReviewNote) => void
  disabled: boolean
}) {
  const [files, setFiles] = useState<AssetSource[]>([])
  const [error, fail] = useState('')
  const [busy, wait] = useState(false)
  const [writing, setWriting] = useState<string[]>([])
  const ticket = useRef(0)
  async function open(input: File[]) {
    const id = ++ticket.current
    if (!input.length) return
    fail('')
    wait(true)
    try {
      if (input.length > 2) throw new ReviewProblem('Choose one file or a pair for comparison.')
      const next: AssetSource[] = []
      for (const file of input) {
        const asset = await readLocalAsset(file)
        if (ticket.current !== id) return
        if (next[0]?.digest === asset.digest)
          throw new ReviewProblem('These files have identical bytes. Choose a different version.')
        next.push(asset)
      }
      setFiles(next)
    } catch (e) {
      if (ticket.current === id)
        fail(e instanceof ReviewProblem ? e.message : 'Unable to read this file locally.')
    } finally {
      if (ticket.current === id) wait(false)
    }
  }
  function prepare(source: AssetSource, anchor: Anchor, text: string) {
    if (disabled || notes.length >= 300)
      throw Error('Finish loading or submit a smaller review batch first.')
    const data = {
      name: source.name,
      sha256: source.digest,
      time: anchor.time,
      x: anchor.point && anchor.point.x / 100,
      y: anchor.point && anchor.point.y / 100,
      text: text.trim(),
    }
    stage(readFeedback(JSON.stringify({ format: 'agent-feedback/1', notes: [data] }))[0])
  }
  const versions = files.map((source, index) => ({
    source,
    title: files.length > 1 ? (index ? 'B' : 'A') : 'Selected',
    notes: matches(source, notes),
    pending: (draft: boolean) =>
      setWriting((current) => {
        const other = current.filter((digest) => digest !== source.digest)
        return draft ? [...other, source.digest!] : other
      }),
    persist: async (anchor: Anchor, text: string) => prepare(source, anchor, text),
  }))
  return (
    <details className="local-asset-review">
      <summary>Preview or compare local media</summary>
      <small>
        Choose one or two files up to 12 MiB each. Only exact file hashes match imported notes. Staged
        notes stay here until you select them for the draft.
      </small>
      <input
        type="file"
        multiple
        disabled={busy || !!writing.length}
        aria-label="Local media for review"
        accept={Object.keys(formats)
          .map((ext) => '.' + ext)
          .join(',')}
        onChange={(e) => {
          const input = Array.from(e.target.files ?? [])
          e.target.value = ''
          void open(input)
        }}
      />
      {error && <p role="alert">{error}</p>}
      {busy && <small role="status">Checking local media…</small>}
      {!!writing.length && <small>Stage or clear your note before replacing these previews.</small>}
      {versions.length > 0 && (
        <section className="asset-review" aria-label="Local media review">
          <button
            type="button"
            disabled={busy || !!writing.length}
            onClick={() => {
              setFiles([])
              fail('')
            }}
          >
            Close media
          </button>
          <AssetPair versions={versions} />
        </section>
      )}
    </details>
  )
}
