import { useState } from 'react'
import { bytes } from '../libraryModel'

// Do not parse server HTML in the webview. The native host only returns
// static text blocks. Recheck their shape and encode every text node.
const kinds = new Set(['h1', 'h2', 'p', 'pre'])
const escape = (text: string) =>
  text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
const policy =
  "default-src 'none'; script-src 'none'; connect-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; style-src 'unsafe-inline'"

export function previewDocument(
  value: unknown,
  display: (s: string) => string,
): string | undefined {
  if (
    !value ||
    typeof value !== 'object' ||
    !('blocks' in value) ||
    Object.keys(value).length !== 1
  )
    return
  const rows = value.blocks
  if (!Array.isArray(rows) || rows.length < 1 || rows.length > 40) return
  const markup: string[] = []
  let size = 0
  for (const row of rows) {
    if (!Array.isArray(row) || row.length !== 2) return
    const [kind, raw] = row
    if (!kinds.has(kind) || typeof raw !== 'string' || !raw.trim() || bytes(raw) > 2048) return
    size += bytes(raw)
    if (size > 16384 || display(raw) !== raw) return
    markup.push('<' + kind + '>' + escape(raw) + '</' + kind + '>')
  }
  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${policy}">
<meta name="referrer" content="no-referrer"><meta name="format-detection" content="telephone=no,email=no,address=no">
<style>
:root{color-scheme:light dark;font:14px/1.55 system-ui;background:Canvas;color:CanvasText}
body{padding:12px;margin:0;overflow-wrap:anywhere}h1,h2,p,pre{margin:0 0 10px;unicode-bidi:plaintext}
h1{font-size:1.35rem}h2{font-size:1.1rem}pre{white-space:pre-wrap;border-inline-start:3px solid GrayText;padding-inline-start:10px}
</style></head><body>${markup.join('')}</body></html>`
}

export function InlinePreview({
  value,
  display,
}: {
  value: unknown
  display: (s: string) => string
}) {
  const [open, toggle] = useState(false)
  const [failed, fail] = useState(false)
  const document = previewDocument(value, display)
  if (!document || failed) return <small>Embedded view unavailable. Use the text above.</small>
  return (
    <div className="ah-entry">
      <button type="button" aria-expanded={open} onClick={() => toggle(!open)}>
        {open ? 'Close isolated preview' : 'Open isolated preview'}
      </button>
      <small>Untrusted static content. Scripts, links and network access are disabled.</small>
      {open && (
        <iframe
          title="Isolated extension preview"
          sandbox=""
          referrerPolicy="no-referrer"
          allow="camera 'none'; microphone 'none'; geolocation 'none'; clipboard-read 'none'; clipboard-write 'none'; fullscreen 'none'; payment 'none'"
          style={{
            width: '100%',
            height: 'min(34vh, 18rem)',
            border: '1px solid var(--line)',
            borderRadius: 8,
          }}
          onError={() => fail(true)}
          srcDoc={document}
        />
      )}
    </div>
  )
}
