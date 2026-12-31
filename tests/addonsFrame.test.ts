import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'
import { previewDocument } from '../src/addons/InlinePreview'

// Optional offline integration check on a machine with Edge installed.
it.runIf(process.env.HARNESS_CHECK_STATIC_FRAME === '1')(
  'renders an opaque static document under the desktop CSP without any resource requests',
  async () => {
    const { chromium } = await import('playwright-core')
    const policy = JSON.parse(
      readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'),
    ).app.security.csp
    const browser = await chromium.launch({
      channel: 'msedge',
      headless: true,
      chromiumSandbox: true,
      args: ['--disable-background-networking', '--disable-component-update'],
    })
    try {
      const context = await browser.newContext({ offline: true, serviceWorkers: 'block' })
      const requests: string[] = []
      // Give Chromium a synthetic app origin. The shell is fulfilled from
      // memory before navigation and every other request is rejected.
      const shell = 'http://harness.localhost/'
      await context.route('**/*', (route) => {
        if (
          route.request().url() === shell &&
          route.request().isNavigationRequest() &&
          !route.request().frame().parentFrame()
        ) {
          return route.fulfill({
            contentType: 'text/html',
            headers: { 'Content-Security-Policy': policy },
            body: '<!doctype html><iframe sandbox="" referrerpolicy="no-referrer"></iframe>',
          })
        }
        requests.push(route.request().url())
        return route.abort()
      })
      const page = await context.newPage()
      const doc = previewDocument(
        {
          blocks: [
            ['h1', 'Report'],
            ['p', '<b>Literal text</b>'],
          ],
        },
        (s) => s,
      )!
      await page.goto(shell)
      await page.locator('iframe').evaluate((el, html) => {
        ;(el as HTMLIFrameElement).srcdoc = html
      }, doc)
      const frame = page.frameLocator('iframe')
      await frame.getByRole('heading', { name: 'Report' }).waitFor({ timeout: 4000 })
      expect(await frame.locator('p').textContent()).toBe('<b>Literal text</b>')
      expect(
        await page
          .locator('iframe')
          .evaluate((el) => (el as HTMLIFrameElement).contentDocument === null),
      ).toBe(true)
      expect(requests).toEqual([])
    } finally {
      await browser.close()
    }
  },
  20000,
)
