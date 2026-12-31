import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { DraftQueue } from '../src/drafts'
import type { Draft, Scope } from '../src/model'

const first: Scope = { chat: 'a', project: 'game', branch: 'branch-a', expected: 3 }
const other: Scope = { ...first, chat: 'b', branch: 'branch-b' }
const remote: Scope = { ...first, chat: 'c', project: 'work', branch: 'branch-c' }
const draft = (text: string, stamp: number): Draft => ({
  text,
  stamp,
  attachments: [],
  selection: [text.length, text.length],
})
const original = draft('Original', 1)
const after = draft('Next steps', 2)
function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: Error) => void
  const promise = new Promise<T>((yes, no) => {
    resolve = yes
    reject = no
  })
  return { promise, resolve, reject }
}
function setup() {
  const write = vi.fn(async (_scope: Scope, _draft: Draft) => {})
  const publish = vi.fn()
  const report = vi.fn()
  const queue = new DraftQueue(write, publish, report)
  return { queue, write, publish, report }
}

describe('draft persistence during navigation and dispatch', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  it('flushes every edited chat in the selected project before archiving', async () => {
    const { queue, write } = setup()
    queue.cache(first, original)
    queue.cache(other, after)
    queue.cache(remote, original)
    await queue.flush(first.project)
    expect(write.mock.calls).toEqual([
      [first, original],
      [other, after],
    ])
    expect(queue.size).toBe(1)
    await queue.flush()
    expect(write).toHaveBeenLastCalledWith(remote, original)
    expect(queue.size).toBe(0)
    await vi.runAllTimersAsync()
    expect(write).toHaveBeenCalledTimes(3)
  })

  it('keeps a later draft and uses the acknowledged revision even if a send takes longer than debounce', async () => {
    const { queue, write, publish } = setup()
    const ack = deferred<{ revision: number }>()
    queue.cache(first, original)
    const sending = queue.send(first, original, () => ack.promise)
    queue.cache(first, after)
    await vi.advanceTimersByTimeAsync(900)
    expect(write).not.toHaveBeenCalled()
    expect(queue.sending(first.chat)).toBe(true)
    const duplicate = vi.fn()
    await expect(queue.send(first, after, duplicate)).rejects.toThrow(/saving/i)
    expect(duplicate).not.toHaveBeenCalled()
    await expect(queue.flush()).rejects.toThrow(/saving/i)
    ack.resolve({ revision: 4 })
    await sending
    await queue.flush()
    expect(publish).toHaveBeenLastCalledWith(first.chat, after)
    expect(write.mock.calls).toEqual([[{ ...first, expected: 4 }, after]])
    expect(queue.size).toBe(0)
  })

  it('preserves the latest attachments if dispatch fails', async () => {
    const { queue, write, publish } = setup()
    const ack = deferred<{ revision: number }>()
    const sending = queue.send(first, original, () => ack.promise)
    const attached = {
      ...after,
      attachments: [{ type: 'file' as const, id: 'guide.md', label: 'Guide', project: 'game' }],
    }
    queue.cache(first, attached)
    ack.reject(Error('Offline'))
    await expect(sending).rejects.toThrow('Offline')
    await queue.flush()
    expect(write.mock.calls).toEqual([[first, attached]])
    expect(publish).toHaveBeenLastCalledWith(first.chat, attached)
  })

  it('holds shutdown when persistence fails and allows an explicit retry', async () => {
    const { queue, write } = setup()
    write.mockRejectedValueOnce(Error('Database busy'))
    queue.cache(first, original)
    await expect(queue.flush()).rejects.toThrow('Database busy')
    expect(queue.size).toBe(1)
    await queue.flush()
    expect(queue.size).toBe(0)
  })

  it('a late write acknowledgement cannot clear a newer draft or resurrect a sent one', async () => {
    const { queue, write, publish, report } = setup()
    const ack = deferred<void>()
    write.mockReturnValueOnce(ack.promise)
    queue.cache(first, original)
    await vi.advanceTimersByTimeAsync(200)
    queue.cache(first, after)
    ack.resolve()
    await vi.advanceTimersByTimeAsync(10)
    expect(queue.size).toBe(1)
    await queue.send(first, after, async () => ({ revision: 4 }))
    expect(queue.size).toBe(0)
    await vi.runAllTimersAsync()
    expect(write.mock.calls).toEqual([[first, original]])
    expect(report).not.toHaveBeenCalled()
    expect(publish).toHaveBeenLastCalledWith(
      first.chat,
      expect.objectContaining({ text: '', attachments: [] }),
    )
  })

  it('does not acknowledge an out-of-date draft while clearing other conversations', async () => {
    const { queue, write } = setup()
    const ack = deferred<void>()
    write.mockReturnValueOnce(ack.promise)
    queue.cache(first, original)
    const flushing = queue.flush()
    queue.cache(first, after)
    ack.resolve()
    await flushing
    expect(write.mock.calls).toEqual([
      [first, original],
      [first, after],
    ])
    expect(queue.size).toBe(0)
  })

  it('merges a delayed file pick with later typing after switching conversations', async () => {
    const { queue, write, publish } = setup()
    const chip = { type: 'file' as const, id: 'guide.md', label: 'Guide', project: 'game' }
    const files = deferred<(typeof chip)[]>()
    const preparing = queue.attach(first, original, files.promise)
    await expect(queue.flush()).rejects.toThrow(/attachment/i)
    await expect(queue.send(first, original, vi.fn())).rejects.toThrow(/attachment/i)
    queue.cache(first, after)
    await vi.advanceTimersByTimeAsync(200)
    expect(queue.size).toBeGreaterThan(0)
    queue.cache(other, original)
    files.resolve([chip])
    await preparing
    await queue.flush()
    expect(queue.size).toBe(0)
    expect(publish).toHaveBeenLastCalledWith(
      first.chat,
      expect.objectContaining({ text: after.text, attachments: [chip] }),
    )
    expect(write).toHaveBeenCalledWith(
      first,
      expect.objectContaining({ text: after.text, attachments: [chip] }),
    )
  })

  it('keeps simultaneous drops on the original chat even when they complete in the opposite order', async () => {
    const { queue, write } = setup()
    const one = { type: 'file' as const, id: 'a.md', label: 'A', project: 'game' }
    const two = { ...one, id: 'b.md', label: 'B' }
    const files = deferred<(typeof one)[]>()
    const pending = queue.attach(first, original, files.promise)
    await queue.attach(first, original, Promise.resolve([two]))
    files.resolve([one])
    await pending
    await queue.flush()
    expect(write).toHaveBeenLastCalledWith(first, expect.objectContaining({ attachments: [two, one] }))
  })

  it('puts a file dropped while a send completes in the next draft only', async () => {
    const { queue, write } = setup()
    const chip = { type: 'file' as const, id: 'guide.md', label: 'Guide', project: 'game' }
    const reply = deferred<{ revision: number }>()
    const sending = queue.send(first, original, () => reply.promise)
    const files = deferred<(typeof chip)[]>()
    const attaching = queue.attach(first, original, files.promise)
    reply.resolve({ revision: 4 })
    await sending
    files.resolve([chip])
    await attaching
    await queue.flush()
    expect(write).toHaveBeenLastCalledWith(
      { ...first, expected: 4 },
      expect.objectContaining({ text: '', attachments: [chip] }),
    )
  })
})
