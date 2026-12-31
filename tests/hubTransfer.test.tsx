// @vitest-environment jsdom
import { afterEach, it, expect, vi } from 'vitest'
import { cleanup, render, screen, fireEvent, waitFor } from '@testing-library/react'
import { invoke } from '@tauri-apps/api/core'
import { HubTransfer } from '../src/HubTransfer'
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
const ipc = vi.mocked(invoke)
const file = {
  path: 'docs/goal.md',
  baseSha256: 'a'.repeat(64),
  sha256: 'b'.repeat(64),
}
const item = {
  id: 'f'.repeat(32),
  work: 'job',
  project: 'scope',
  fence: 4,
  source: 'peer',
  target: 'local',
  status: 'offered',
  expires: 42,
  files: [file],
}
const refresh = vi.fn(async () => {})
function setup() {
  render(
    <HubTransfer
      project="project"
      device="local"
      jobs={[
        {
          id: 'job',
          owner: 'local',
          access: 'write',
          transferOpen: 1,
          status: 'complete',
          project: 'scope',
          title: 'Update',
          fence: 4,
        },
      ]}
      devices={[
        {
          id: 'peer',
          name: 'Laptop',
          writeProtocol: 1,
          capabilities: ['edit'],
        },
      ]}
      transfers={[item]}
      refresh={refresh}
    />,
  )
  for (const el of document.querySelectorAll('details')) el.open = true
}
function field(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } })
}
function click(text: string) {
  fireEvent.click(screen.getByText(text))
}
function call(n: number) {
  return (ipc.mock.calls[n][1] as { request: { action: Record<string, unknown> } }).request.action
}
afterEach(() => {
  cleanup()
  ipc.mockReset()
  refresh.mockClear()
})
it('requires an explicit local selection, comparison and matching approval', async () => {
  setup()
  click('Compare versions')
  expect(ipc).not.toHaveBeenCalled()
  field('Relative file in this project', file.path)
  ipc
    .mockResolvedValueOnce({
      before: 'old',
      after: '<img src=bad>',
      proof: 'read',
    })
    .mockResolvedValueOnce({ status: 'applied' })
  click('Compare versions')
  await screen.findByText('Apply reviewed file')
  expect(document.querySelector('img')).toBeNull()
  expect(ipc).toHaveBeenCalledTimes(1)
  expect(call(0)).toEqual({
    kind: 'receive',
    id: item.id,
    file: { project: 'project', path: file.path },
  })
  click('Apply reviewed file')
  await waitFor(() => expect(refresh).toHaveBeenCalledTimes(1))
  expect(call(1)).toEqual({ ...call(0), proof: 'read' })
})
it('conflict offers only keep-local or close, without any write proof', async () => {
  setup()
  field('Relative file in this project', file.path)
  ipc
    .mockResolvedValueOnce({
      before: 'local',
      after: 'remote',
      conflict: true,
      proof: 'forbidden',
    })
    .mockResolvedValueOnce({ status: 'conflict' })
  click('Compare versions')
  await screen.findByText('Keep local and report conflict')
  expect(screen.queryByText('Apply reviewed file')).toBeNull()
  click('Keep local and report conflict')
  await waitFor(() => expect(refresh).toHaveBeenCalledTimes(1))
  expect(call(1)).toEqual({ kind: 'resolve', id: item.id, status: 'conflict' })
})
it('changing the file invalidates the preview and digest before any upload', async () => {
  setup()
  field('Relative file in this project', file.path)
  field('Shared original SHA-256', file.baseSha256)
  field('Finished editing assignment', 'job')
  field('Receiving device', 'peer')
  ipc.mockResolvedValueOnce({ after: 'sample', proof: 'single' })
  click('Review outgoing text')
  await screen.findByText('Send reviewed text')
  expect(call(0)).toMatchObject({
    kind: 'share',
    target: 'peer',
    work: 'job',
    fence: 4,
    base: file.baseSha256,
  })
  field('Relative file in this project', 'docs/other.md')
  expect(screen.queryByText('Send reviewed text')).toBeNull()
  expect((screen.getByLabelText('Shared original SHA-256') as HTMLInputElement).value).toBe('')
  expect(ipc).toHaveBeenCalledTimes(1)
})

const batchFiles = [
  { ...file, bytes: 8 },
  { ...file, path: 'art/graphic.png', bytes: 80000 },
]
function batch(status = 'offered') {
  render(
    <HubTransfer
      project="project"
      device="local"
      batches
      jobs={[]}
      devices={[]}
      transfers={[{ ...item, status, files: batchFiles }]}
      refresh={refresh}
    />,
  )
  for (const el of document.querySelectorAll('details')) el.open = true
}
it('reviews every selected batch path before proof and sends no implicit approval', async () => {
  batch()
  expect(screen.queryByText('Compare versions')).toBeNull()
  expect(ipc).not.toHaveBeenCalled()
  ipc
    .mockResolvedValueOnce({ files: batchFiles, proof: 'bundle', project: 'scope' })
    .mockResolvedValueOnce({ status: 'applied' })
  click('Compare incoming batch')
  await screen.findByText('Apply reviewed batch')
  const request = {
    mode: 'receive',
    project: 'project',
    paths: batchFiles.map((f) => f.path),
    id: item.id,
  }
  expect(call(0)).toEqual({ kind: 'batch', request })
  expect(ipc).toHaveBeenCalledTimes(1)
  click('Apply reviewed batch')
  await waitFor(() => expect(refresh).toHaveBeenCalledTimes(1))
  expect(call(1)).toEqual({ kind: 'batch', request: { ...request, proof: 'bundle' } })
})
it('blocks every file on conflict and keeps restore separate', async () => {
  batch('applied')
  ipc.mockResolvedValueOnce({ files: batchFiles, proof: 'none', project: 'scope', conflict: true })
  click('Review batch restore')
  await screen.findByText(/entire batch is blocked/)
  expect(screen.queryByText('Restore reviewed originals')).toBeNull()
  expect(screen.queryByText('Report batch conflict')).toBeNull()
  expect(call(0)).toMatchObject({ kind: 'batch', request: { mode: 'restore', project: 'project' } })
  expect(ipc).toHaveBeenCalledTimes(1)
})
