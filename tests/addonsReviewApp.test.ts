import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'
import source from '../src/addons/review-app.html?raw'
import panelSource from '../src/addons/panel-app.html?raw'

const policy: string = JSON.parse(
  readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'),
).app.security.csp
function pin(html: string) {
  const script = html.replaceAll('\r\n', '\n').split('<script>')[1].split('</script>')[0]
  return "'sha256-" + createHash('sha256').update(script).digest('base64') + "'"
}
const digest = pin(source)
const panelPin = pin(panelSource)

it('pins each app script independently while retaining all other desktop restrictions', () => {
  for (const html of [source, panelSource]) {
    expect(html.split('<script>')).toHaveLength(2)
    expect(html).toContain(
      "default-src 'none'; script-src " + pin(html) + "; connect-src 'none'; frame-src 'none'",
    )
  }
  expect(
    policy
      .split(';')
      .map((x) => x.trim())
      .filter((x) => x.startsWith('script-src')),
  ).toEqual(["script-src 'self' " + digest + ' ' + panelPin])
  for (const directive of [
    "frame-src 'none'",
    "object-src 'none'",
    "base-uri 'none'",
    "form-action 'none'",
  ])
    expect(policy).toContain(directive)
})

it.runIf(process.env.HARNESS_CHECK_REVIEW_APP === '1')(
  'negotiates the pinned MCP app and handles local interactions offline in opaque Edge frames',
  async () => {
    const { chromium } = await import('playwright-core')
    const browser = await chromium.launch({
      channel: 'msedge',
      headless: true,
      chromiumSandbox: true,
      args: ['--disable-background-networking', '--disable-component-update'],
    })
    try {
      const context = await browser.newContext({ offline: true, serviceWorkers: 'block' })
      const shell = 'http://harness.localhost/'
      const requests: string[] = []
      // Bundle the exact host bridge without any web server or disk output.
      const built = await (
        await import('vite')
      ).build({
        configFile: false,
        publicDir: false,
        logLevel: 'error',
        build: {
          lib: { entry: 'src/addons/reviewBridge.ts', name: 'Review', formats: ['iife'] },
          write: false,
        },
      })
      const bundle = Array.isArray(built) ? built[0] : built
      if (!('output' in bundle)) throw new Error('Expected in-memory Vite bundle')
      const panel = {
        title: 'Grouped notes',
        version: 1,
        columns: ['Name', 'Group', 'Count'],
        filter: 'Group',
        views: [
          { kind: 'cards', label: 'Records', group: 'Group', heading: 'Name', fields: ['Count'] },
          { kind: 'totals', label: 'Breakdown', group: 'Group', measure: 'Count' },
          { kind: 'compare', label: 'Compare', heading: 'Name', fields: ['Group', 'Count'] },
        ],
      }
      const panelInput = {
        input: { title: 'Approved text', count: 2, numbered: false, style: 'Brief' },
        text: 'Local report',
        panel,
        table: {
          columns: panel.columns,
          rows: [
            ['One', 'North', Number.MAX_SAFE_INTEGER],
            ['Two', 'North', 2],
            ['<img src="other">', 'South', -5],
          ],
        },
      }
      let showPanel = false
      const host = () =>
        bundle.output[0].code +
        '\n' +
        [
          'const frame=document.querySelector("iframe");',
          showPanel
            ? 'const input=' + JSON.stringify(panelInput) + ';'
            : 'const input={input:"fixture",text:"Local summary",table:{columns:["Name","Count"],rows:[["One",20],["Two",3],["<b>Three</b>",10]]}};',
          'const status=document.querySelector("output");',
          'const session=Review.connectReview(frame,input,()=>status.textContent="Ready",()=>status.textContent="Blocked");',
          'document.querySelector("button").onclick=()=>session.close(()=>{frame.remove();status.textContent="Closed"});',
        ].join('\n')
      let policyForTest = policy
      await context.route('**/*', (route) => {
        const req = route.request()
        if (!req.frame().parentFrame() && req.url() === shell && req.isNavigationRequest())
          return route.fulfill({
            contentType: 'text/html',
            headers: { 'Content-Security-Policy': policyForTest },
            body: '<!doctype html><meta charset="utf-8"><output>Waiting</output><button>Close review</button><iframe sandbox="allow-scripts"></iframe><script type="module" src="/host.js"></script>',
          })
        if (!req.frame().parentFrame() && req.url() === shell + 'host.js')
          return route.fulfill({ contentType: 'text/javascript', body: host() })
        requests.push(req.url())
        return route.abort()
      })
      const page = await context.newPage()
      const errors: string[] = []
      page.on('pageerror', (error) => errors.push(error.message))
      page.on('console', (message) => {
        if (message.type() === 'error') errors.push(message.text())
      })
      page.setDefaultTimeout(6500)
      await page.goto(shell)
      await page
        .getByText('Ready', { exact: true })
        .waitFor()
        .catch((err) => {
          throw new Error(errors.join('\n') || err.message)
        })
      expect(errors).toEqual([])
      const proxy = page.frameLocator('iframe')
      const app = proxy.frameLocator('iframe')
      expect(await app.locator('tbody tr').count()).toBe(3)
      expect(await app.getByText('<b>Three</b>').count()).toBe(1)
      expect(await app.locator('b,a,form,img,iframe').count()).toBe(0)
      for (const frame of [page.locator('iframe'), proxy.locator('iframe')]) {
        expect(await frame.getAttribute('sandbox')).toBe('allow-scripts')
        expect(
          await frame.evaluate((el) => (el as HTMLIFrameElement).contentDocument === null),
        ).toBe(true)
      }
      await app.getByRole('button', { name: 'Count' }).click()
      expect(await app.locator('tbody tr').first().innerText()).toContain('Two')
      await app.getByLabel('Select row 2').check()
      await app.getByRole('button', { name: 'Selected only' }).click()
      expect(await app.locator('tbody tr').count()).toBe(1)
      await app.getByRole('button', { name: 'Clear selection' }).click()
      await app.getByLabel('Filter results').fill('Three')
      expect(await app.locator('output').innerText()).toContain('1 shown')
      await page.getByRole('button', { name: 'Close review' }).click()
      await page.getByText('Closed', { exact: true }).waitFor()
      expect(page.frames()).toHaveLength(1)
      showPanel = true
      await page.goto(shell)
      await page.getByText('Ready', { exact: true }).waitFor()
      expect(await app.getByRole('heading', { name: 'Grouped notes' }).count()).toBe(1)
      expect(await app.locator('article').count()).toBe(3)
      expect(await app.locator('img,iframe,a,form').count()).toBe(0)
      expect(await app.getByText('<img src="other">').count()).toBe(1)
      await app.getByLabel('Filter by Group').selectOption({ label: 'South' })
      expect(await app.locator('article').count()).toBe(1)
      await app.getByRole('button', { name: 'Reset filters' }).click()
      await app.getByRole('button', { name: 'Breakdown' }).click()
      await app.getByText('North · 9007199254740993').click()
      await app.locator('details[open] article').first().waitFor()
      expect(await app.locator('details[open] article').count()).toBe(2)
      await app.getByRole('button', { name: 'Compare' }).click()
      expect(await app.locator('tbody tr').count()).toBe(2)
      await app.getByLabel('Differences only').check()
      expect(await app.locator('tbody tr').count()).toBe(1)
      await app.getByLabel('Second row').selectOption({ index: 2 })
      expect(await app.locator('tbody tr').count()).toBe(2)
      await app.getByLabel('Search rows').fill('Two')
      expect(await app.getByText('Show at least two rows to compare.').count()).toBe(1)
      await page.getByRole('button', { name: 'Close review' }).click()
      await page.getByText('Closed', { exact: true }).waitFor()
      expect(errors).toEqual([])
      policyForTest = policy.replace(' ' + panelPin, '')
      await page.goto(shell)
      await page.getByText('Blocked', { exact: true }).waitFor()
      expect(errors.some((message) => message.includes('Content Security Policy'))).toBe(true)
      expect(requests).toEqual([])
    } finally {
      await browser.close()
    }
  },
  75000,
)
