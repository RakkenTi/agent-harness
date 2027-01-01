// @vitest-environment jsdom
import { StrictMode } from 'react'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { Project } from '../src/model'
import type { RobloxCall } from '../src/roblox/api'
import { CloudPanel } from '../src/roblox/CloudPanel'
import { destinationValid, phrase } from '../src/roblox/cloud'
import type { Job } from '../src/roblox/cloud'

const project: Project = {
  id: 'sample',
  name: 'Sample',
  root: 'sample',
  trusted: true,
  permission: 4,
  plugins: { roblox: true },
}
const target = { universeId: '9007199254740993', placeId: '34', ownerId: '56', group: false }
const setup = { configured: true, stale: false, binding: 'current', target }
const verified = {
  experience: 'Example',
  place: 'Test',
  visibility: 'PRIVATE',
  serverSize: 20,
  root: true,
  matches: true,
}
const pending: Job = {
  kind: 'save',
  digest: 'a'.repeat(64),
  started: 1,
  operation: 'job-1',
  receipt: { status: 'pending' },
}
const saved: Job = { ...pending, receipt: { status: 'complete', asset: '34', revision: '42' } }
const dev = { environment: 'development', binding: 'current' }
const release = { environment: 'release', binding: 'current' }
const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement
const click = (label: string) => fireEvent.click(button(label))
const change = (label: string | RegExp, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
function renderPanel(call: (...args: Parameters<RobloxCall>) => Promise<unknown>, scope = project) {
  return render(
    <StrictMode>
      <CloudPanel call={call as RobloxCall} project={scope} />
    </StrictMode>,
  )
}
afterEach(cleanup)

it('only checks local setup on mount and sends decimal IDs without a renderer key field', async () => {
  const call = vi
    .fn<RobloxCall>()
    .mockResolvedValueOnce({ configured: false })
    .mockResolvedValueOnce(setup)
  renderPanel(call)
  await screen.findByText('Review development setup…')
  expect(call.mock.calls).toEqual([['cloud.status', { environment: 'development' }]])
  expect(document.querySelector('input[type=password],input[type=file]')).toBeNull()
  change('Universe ID', target.universeId)
  change('Place ID', '34')
  change('Owner user ID', '56')
  expect(button('Review development setup…').disabled).toBe(true)
  fireEvent.click(screen.getByRole('checkbox'))
  change('Owner user ID', '057')
  expect(button('Review development setup…').disabled).toBe(true)
  change('Owner user ID', '56')
  fireEvent.click(screen.getByRole('checkbox'))
  click('Review development setup…')
  await screen.findByText(/connection unverified/)
  expect(call.mock.calls[1]).toEqual(['cloud.configure', { environment: 'development', target }])
  expect(screen.queryByText('Save unpublished version…')).toBeNull()
  expect(destinationValid({ ...target, universeId: '9223372036854775808' })).toBe(false)
})

it('limits previews and announcements to verified private development, and isolates switching destinations', async () => {
  const call = vi
    .fn<RobloxCall>()
    .mockResolvedValueOnce(setup)
    .mockResolvedValueOnce(verified)
    .mockResolvedValueOnce({ entry: 'test-alpha', preview: { score: 10 } })
    .mockResolvedValueOnce({
      ...setup,
      last: {
        ...pending,
        kind: 'message',
        operation: null,
        digest: '',
        receipt: { status: 'sent' },
      },
    })
    .mockResolvedValueOnce(setup)
    .mockResolvedValueOnce({ ...verified, visibility: 'PUBLIC' })
  renderPanel(call)
  await screen.findByText('Check destination…')
  click('Check destination…')
  fireEvent.click(await screen.findByText('Inspect a DataStore fixture'))
  change(/Fixture name after/, 'alpha')
  click('Inspect fixture…')
  await screen.findByText(/"score": 10/)
  expect(call.mock.calls[2]).toEqual(['cloud.inspect', { ...dev, fixture: 'alpha' }])
  fireEvent.click(screen.getByText('Message development servers'))
  change(/Topic after/, 'updates')
  change('Test announcement', 'Ready')
  click('Review test message…')
  await screen.findByText(/accepted the test message/)
  expect(call.mock.calls[3]).toEqual([
    'cloud.message',
    { ...dev, topic: 'updates', message: 'Ready' },
  ])
  change('Cloud destination', 'release')
  await screen.findByText('Check destination…')
  expect(screen.queryByText('Inspect a DataStore fixture')).toBeNull()
  click('Check destination…')
  await screen.findByText('Save unpublished version…')
  expect(call.mock.calls.at(-1)).toEqual(['cloud.metadata', release])
  expect(screen.queryByText('Upload a restricted image')).toBeNull()
  expect(screen.queryByText('Message development servers')).toBeNull()
  expect(screen.queryByLabelText('Fixture preview')).toBeNull()
})

it('requires a confirmed upload and exact destination-specific phrase before a separate publish', async () => {
  const call = vi
    .fn<RobloxCall>()
    .mockResolvedValueOnce({ configured: false })
    .mockResolvedValueOnce(setup)
    .mockResolvedValueOnce({ ...verified, visibility: 'PUBLIC' })
    .mockResolvedValueOnce({ ...setup, last: pending })
    .mockResolvedValueOnce({ ...setup, last: saved, saved })
    .mockResolvedValueOnce({ ...setup, last: { ...pending, kind: 'publish' } })
  renderPanel(call)
  await screen.findByText('Review development setup…')
  change('Cloud destination', 'release')
  await screen.findByText('Check destination…')
  click('Check destination…')
  await screen.findByText('Save unpublished version…')
  click('Save unpublished version…')
  await screen.findByText('Check upload status…')
  expect(call.mock.calls.at(-1)).toEqual(['cloud.save', release])
  expect(screen.queryByText('Save unpublished version…')).toBeNull()
  expect(screen.queryByText('Publish the reviewed file')).toBeNull()
  click('Check upload status…')
  fireEvent.click(await screen.findByText('Publish the reviewed file'))
  expect(call.mock.calls.at(-1)).toEqual(['cloud.check', release])
  change(/to continue/, 'PUBLISH 34 v41')
  expect(button('Review public publish…').disabled).toBe(true)
  change(/to continue/, 'PUBLISH 34 v42')
  click('Review public publish…')
  await screen.findByText('Check upload status…')
  expect(call.mock.calls.at(-1)).toEqual([
    'cloud.publish',
    { ...release, confirmation: 'PUBLISH 34 v42' },
  ])
  expect(phrase({ ...target, placeId: '99' }, saved)).toBe('')
  expect(phrase(target, pending)).toBe('')
})

it('on a lost reply reads only local status, blocks a second write and never silently resubmits', async () => {
  let fail!: (error: Error) => void
  const call = vi
    .fn<RobloxCall>()
    .mockResolvedValueOnce(setup)
    .mockResolvedValueOnce(verified)
    .mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          fail = reject
        }),
    )
    .mockResolvedValueOnce({
      ...setup,
      last: { ...pending, operation: null, receipt: { status: 'unknown' } },
    })
  renderPanel(call)
  await screen.findByText('Check destination…')
  click('Check destination…')
  await screen.findByText('Save unpublished version…')
  click('Save unpublished version…')
  click('Save unpublished version…')
  expect(call.mock.calls.length).toBe(3)
  expect((screen.getByLabelText('Cloud destination') as HTMLSelectElement).disabled).toBe(true)
  await act(async () => fail(Error('No confirmed response.')))
  await screen.findByText(/Outcome unknown/)
  expect(call.mock.calls.at(-1)).toEqual(['cloud.status', { environment: 'development' }])
  expect(call.mock.calls.filter(([op]) => op === 'cloud.save')).toHaveLength(1)
  expect(screen.queryByText('Save unpublished version…')).toBeNull()
  expect(screen.queryByText('Check upload status…')).toBeNull()
})

it('drops delayed project replies and refuses actions on a stale grant', async () => {
  let finish!: (v: unknown) => void
  const call = vi
    .fn<RobloxCall>()
    .mockResolvedValueOnce(setup)
    .mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve
        }),
    )
    .mockResolvedValueOnce({ ...setup, stale: true })
  const ui = renderPanel(call)
  await screen.findByText('Check destination…')
  click('Check destination…')
  ui.rerender(
    <StrictMode>
      <CloudPanel call={call as RobloxCall} project={{ ...project, permission: 5 }} />
    </StrictMode>,
  )
  await screen.findByText(/incomplete or no longer matches/)
  await act(async () => finish(verified))
  expect(screen.queryByText('Example · Test')).toBeNull()
  expect(screen.queryByText('Check destination…')).toBeNull()
  fireEvent.click(screen.getByText('Manage local key'))
  expect(button('Forget local setup…')).toBeTruthy()
  ui.rerender(
    <StrictMode>
      <CloudPanel call={call as RobloxCall} project={{ ...project, trusted: false }} />
    </StrictMode>,
  )
  await waitFor(() => expect(call).toHaveBeenCalledTimes(3))
  expect(screen.queryByText('Manage local key')).toBeNull()
})

it('does not offer writes when a development destination becomes public', async () => {
  const call = vi
    .fn<RobloxCall>()
    .mockResolvedValueOnce(setup)
    .mockResolvedValueOnce({ ...verified, visibility: 'PUBLIC', matches: false })
  renderPanel(call)
  await screen.findByText('Check destination…')
  click('Check destination…')
  await screen.findByText(/Visibility does not match/)
  expect(screen.queryByText('Save unpublished version…')).toBeNull()
  expect(screen.queryByText('Message development servers')).toBeNull()
  expect(call).toHaveBeenCalledTimes(2)
})
