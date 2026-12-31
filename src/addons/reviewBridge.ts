import documentSource from './review-app.html?raw'
import panelSource from './panel-app.html?raw'
import type { ToolTable } from './ToolReport'
import type { ToolArguments } from './ToolInputs'

const view = documentSource.replaceAll('\r\n', '\n')
const panelDocument = panelSource.replaceAll('\r\n', '\n')
const panelPin = panelDocument.match(/script-src ('sha256-[a-zA-Z0-9+/]{43}=');/)?.[1]
const protocolVersion = '2026-01-26'
export type Panel = {
  version: 1
  title: string
  columns: string[]
  filter?: string
  views: (
    | { kind: 'cards'; label: string; heading: string; fields: string[]; group?: string }
    | { kind: 'totals'; label: string; group: string; measure?: string }
    | { kind: 'compare'; label: string; heading: string; fields: string[] }
  )[]
}
export type ReviewPayload = {
  input: string | ToolArguments
  text: string
  table?: ToolTable
  panel?: Panel
}

// A native result marker refers to one byte-verified document. Neither
// arbitrary server code nor server-selected URLs enter the webview.
export function connectReview(
  frame: HTMLIFrameElement,
  payload: ReviewPayload,
  ready: () => void,
  failed: () => void,
) {
  let phase: 'proxy' | 'init' | 'ready' | 'active' | 'closing' | 'closed' = 'proxy'
  let closed: (() => void) | undefined
  const send = (body: object) => frame.contentWindow?.postMessage({ jsonrpc: '2.0', ...body }, '*')
  const timeout = window.setTimeout(() => {
    dispose()
    failed()
  }, 5000)
  let closing: number | undefined
  function dispose() {
    phase = 'closed'
    window.clearTimeout(timeout)
    window.clearTimeout(closing)
    window.removeEventListener('message', receive)
  }
  function finish() {
    dispose()
    closed?.()
  }
  function receive(event: MessageEvent) {
    const m = event.data
    if (
      !frame.contentWindow ||
      event.source !== frame.contentWindow ||
      event.origin !== 'null' ||
      m?.jsonrpc !== '2.0' ||
      event.ports.length
    )
      return
    if (phase === 'proxy' && m.method === 'ui/notifications/sandbox-proxy-ready' && m.id == null) {
      phase = 'init'
      send({
        method: 'ui/notifications/sandbox-resource-ready',
        params: { html: payload.panel ? panelDocument : view, sandbox: 'allow-scripts' },
      })
    } else if (
      phase === 'init' &&
      m.method === 'ui/initialize' &&
      m.id === 1 &&
      m.params?.protocolVersion === protocolVersion &&
      m.params?.appInfo?.name === (payload.panel ? 'offline-panel' : 'offline-review')
    ) {
      phase = 'ready'
      send({
        id: 1,
        result: {
          protocolVersion,
          hostInfo: { name: 'agent-harness', version: '1.0.0' },
          hostCapabilities: {
            sandbox: {
              permissions: {},
              csp: {
                connectDomains: [],
                resourceDomains: [],
                frameDomains: [],
                baseUriDomains: [],
              },
            },
          },
          hostContext: {
            displayMode: 'inline',
            availableDisplayModes: ['inline'],
            platform: 'desktop',
          },
        },
      })
    } else if (phase === 'ready' && m.method === 'ui/notifications/initialized' && m.id == null) {
      phase = 'active'
      send({
        method: 'ui/notifications/tool-input',
        params: {
          arguments: typeof payload.input === 'string' ? { text: payload.input } : payload.input,
        },
      })
      send({
        method: 'ui/notifications/tool-result',
        params: {
          content: [{ type: 'text', text: payload.text }],
          ...(payload.table ? { structuredContent: payload.table } : {}),
          ...(payload.panel ? { _meta: { 'agent-harness/panel': payload.panel } } : {}),
        },
      })
    } else if (
      phase === 'active' &&
      m.method === 'ui/notifications/size-changed' &&
      m.id == null &&
      Number.isSafeInteger(m.params?.height) &&
      m.params.height > 0
    ) {
      frame.style.height = Math.min(440, Math.max(160, m.params.height)) + 'px'
      window.clearTimeout(timeout)
      ready()
    } else if (phase === 'closing' && m.id === 2 && m.result && !m.method) {
      finish()
    }
    // This app has no tool proxy, open-link, sampling or context capability.
  }
  frame.setAttribute('sandbox', 'allow-scripts')
  frame.setAttribute(
    'allow',
    "camera 'none'; microphone 'none'; geolocation 'none'; clipboard-read 'none'; clipboard-write 'none'; fullscreen 'none'; payment 'none'",
  )
  frame.referrerPolicy = 'no-referrer'
  window.addEventListener('message', receive)
  const proxy = view.replace('<html lang="en">', '<html lang="en" data-proxy>')
  // A srcdoc child inherits its proxy's CSP. Only add the second app's
  // bundled pin for a verified panel. Each child keeps its own single pin.
  frame.srcdoc =
    payload.panel && panelPin ? proxy.replace('script-src ', 'script-src ' + panelPin + ' ') : proxy
  return {
    dispose,
    close(done: () => void) {
      if (phase === 'closing') return
      closed = done
      if (phase !== 'active') return finish()
      phase = 'closing'
      window.clearTimeout(timeout)
      closing = window.setTimeout(finish, 250)
      send({ id: 2, method: 'ui/resource-teardown', params: {} })
    },
  }
}
