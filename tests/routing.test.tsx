// @vitest-environment jsdom
import React from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { render, screen, fireEvent, cleanup, waitFor, act } from '@testing-library/react'
import { Composer } from '../src/Composer'
import { emptyDraft } from '../src/model'
import { invoke } from '@tauri-apps/api/core'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => { cleanup(); vi.resetAllMocks() })
function setup() {
  const send = vi.fn().mockResolvedValue(undefined)
  render(<Composer draft={emptyDraft()} onDraft={vi.fn()} send={send}
    report={vi.fn()} command={vi.fn()} choices={[]} busy={false} stop={vi.fn()}
    trusted permission={7} projectRoot="C:\\Work\\Studio" />)
  return send
}
it('identifies a local account question without calling the account service', async () => {
  vi.mocked(invoke).mockResolvedValue({count:0, editing:false, local:'account', reason:'Local session only.'})
  const send=setup()
  fireEvent.change(screen.getByRole('textbox'),{target:{value:'Am I signed into Suno?'}})
  expect(await screen.findByText('Account status · No model')).toBeTruthy()
  expect(screen.queryByText(/Solo ·/)).toBeNull()
  expect(send).not.toHaveBeenCalled()
  expect(vi.mocked(invoke).mock.calls.map(([name])=>name)).toEqual(['preview_route'])
})
it('shows the native connector lookup as zero model work and uses ordinary Send only once', async () => {
  vi.mocked(invoke).mockResolvedValue({count:0, editing:false, local:'connector', reason:'A direct read.'})
  const send=setup()
  fireEvent.change(screen.getByRole('textbox'),{target:{value:'Show my connector tasks.'}})
  expect(await screen.findByText('Connector lookup · No model')).toBeTruthy()
  expect(screen.queryByText(/Solo ·/)).toBeNull()
  expect(send).not.toHaveBeenCalled()
  fireEvent.keyDown(screen.getByRole('textbox'),{key:'Enter'})
  await waitFor(()=>expect(send).toHaveBeenCalledOnce())
  expect(vi.mocked(invoke).mock.calls.map(([name])=>name)).toEqual(['preview_route'])
})
it('previews a question without changing the access preference or sending a model request', async () => {
  vi.mocked(invoke).mockResolvedValue({count:1, editing:false, reason:'One reader can answer.'})
  const send = setup()
  expect(screen.getByText('Studio')).toBeTruthy()
  fireEvent.change(screen.getByRole('textbox'),{target:{value:'How does this work?'}})
  expect(await screen.findByText('Solo · Read only')).toBeTruthy()
  expect(screen.queryByText(/Verified changes go to/)).toBeNull()
  expect(send).not.toHaveBeenCalled()
  expect(vi.mocked(invoke).mock.calls.map(([name])=>name)).toEqual(['preview_route'])
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  expect((screen.getByLabelText('Project files') as HTMLSelectElement).value).toBe('write')
})
it('ignores an obsolete response when the user changes the request', async () => {
  let finish!: (value: unknown) => void
  vi.mocked(invoke).mockReturnValueOnce(new Promise(r=>{finish=r}))
    .mockResolvedValueOnce({count:3,editing:true,reason:'Independent assignments.'})
  setup()
  const input=screen.getByRole('textbox')
  fireEvent.change(input,{target:{value:'Why?'}})
  await waitFor(()=>expect(invoke).toHaveBeenCalledOnce())
  fireEvent.change(input,{target:{value:'Build the UI, fix the backend and add tests.'}})
  const next=await screen.findByText('Swarm ×3 · Isolated changes')
  await act(async()=>finish({count:1,editing:false,reason:'Old draft'}))
  expect(next.isConnected).toBe(true)
  expect(screen.queryByText('Solo · Read only')).toBeNull()
})

it('opts into post-plan review only for a new edit and clears it after sending', async () => {
  vi.mocked(invoke).mockResolvedValue({ count: 2, editing: true, reason: 'Separate edits.' })
  const send = vi.fn().mockResolvedValue(undefined)
  const change = vi.fn()
  render(<Composer draft={emptyDraft()} onDraft={change} send={send} report={vi.fn()} command={vi.fn()} choices={[]} busy={false} stop={vi.fn()}
    trusted permission={7} projectId="example" chatKey="one" />)
  const input = screen.getByRole('textbox')
  fireEvent.change(input, { target: { value: 'Add two independent examples.' } })
  await screen.findByText('Swarm ×2 · Isolated changes')
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  const check = screen.getByLabelText('Review routes after planning') as HTMLInputElement
  expect(check.checked).toBe(false)
  fireEvent.click(check)
  fireEvent.keyDown(check, { key: 'Escape' })
  fireEvent.keyDown(input, { key: 'Enter' })
  await waitFor(() => expect(send).toHaveBeenCalledTimes(1))
  expect(send.mock.calls[0][1]).toMatchObject({ access: 'write', permission: 7, route: 'queue', reviewRoutes: true })
  expect(JSON.stringify(change.mock.calls)).not.toContain('reviewRoutes')
  await waitFor(() => expect(screen.queryByText(/Route review after planning/)).toBeNull())
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  expect((screen.getByLabelText('Review routes after planning') as HTMLInputElement).checked).toBe(false)
  const calls = vi.mocked(invoke).mock.calls.map(([name]) => name)
  expect(calls).not.toContain('dispatch')
  expect(calls).not.toContain('providers')
})

it('permits brief-only research once without weakening ordinary swarm capability requirements', async () => {
  vi.mocked(invoke).mockResolvedValue({ count: 2, editing: false, reason: 'Independent notes.' })
  const send = vi.fn().mockResolvedValue(undefined)
  const change = vi.fn()
  render(<Composer draft={emptyDraft()} onDraft={change} send={send} report={vi.fn()} command={vi.fn()} choices={[]} busy={false} stop={vi.fn()}
    trusted permission={7} projectId="example" chatKey="one" />)
  const input = screen.getByRole('textbox')
  fireEvent.change(input, { target: { value: 'Compare two designs in the supplied notes.' } })
  await screen.findByText('Swarm ×2 · Read only')
  fireEvent.click(screen.getByTitle('Work mode and priority'))
  expect(screen.queryByLabelText('Allow text-only researchers')).toBeNull()
  fireEvent.change(screen.getByLabelText('Project files'), {target:{value:'read'}})
  const check = await screen.findByLabelText('Allow text-only researchers') as HTMLInputElement
  expect(check.checked).toBe(false)
  fireEvent.click(check)
  fireEvent.keyDown(check,{key:'Escape'})
  await screen.findByText('Swarm ×2 · Read only')
  fireEvent.keyDown(input,{key:'Enter'})
  await waitFor(()=>expect(send).toHaveBeenCalledTimes(1))
  expect(send.mock.calls[0][1]).toMatchObject({access:'read',textResearch:true,route:'queue'})
  expect(JSON.stringify(change.mock.calls)).not.toContain('textResearch')
  await waitFor(()=>expect(screen.queryByText(/Text-only researchers allowed/)).toBeNull())
})
