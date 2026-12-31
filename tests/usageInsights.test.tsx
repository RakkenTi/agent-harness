// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { Attempt, State } from '../src/model'
import { summarize } from '../src/usage'
import { usageForecast } from '../src/usageForecast'
import { UsageSummary } from '../src/UsageSummary'
import { Providers } from '../src/Providers'
import { invoke } from '@tauri-apps/api/core'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
afterEach(() => {
  cleanup()
  vi.clearAllMocks()
})

const scope = { project: 'p', chat: 'c', branch: 'b' }
function receipt(index: number): Attempt {
  return {
    ...scope,
    id: 'a' + index,
    run: 'r' + index,
    task: 't' + index,
    role: 'implementer',
    providerLane: 'chatgpt-astra',
    runtimeModel: 'gpt-6.3-astra',
    runtimeSelector: 'medium',
    model: 'gpt-6.3-astra',
    effort: 'medium',
    revision: 1,
    at: 100 * index,
    ended: 100 * index + 80,
    status: 'completed',
    usageStatus: 'complete',
    usage: {
      input_tokens: index * 90,
      cached_input_tokens: 20,
      output_tokens: index * 10,
      total_tokens: index * 100,
    },
  }
}
function history() {
  const attempts = [1, 2, 3, 4].map(receipt)
  return {
    settings: [],
    projects: [{ id: 'p', permission: 5 }],
    chats: [{ ...scope, id: 'c' }],
    tasks: attempts.map((a, i) => ({
      ...scope,
      role: a.role,
      status: 'completed',
      id: a.task,
      run: a.run,
      revision: 1,
      worker: 'agent_' + (i + 1),
      paths: ['unit' + i + '.ts'],
      attempts: 1,
    })),
    runs: attempts.map((a) => ({
      ...scope,
      id: a.run,
      permission: 5,
      mode: 'swarm',
      editing: true,
      status: 'completed',
    })),
    attempts,
  } as unknown as State
}

it('attributes tokens once without applying subscription equivalents to other billing sources', () => {
  const a = receipt(1)
  for (const providerLane of [
    'openai-astra',
    'local-gguf',
    'google-neon',
    'deepseek-api',
    'other',
  ]) {
    const api = { ...receipt(2), providerLane, rate: 'openai-astra-standard-2026-12-30' }
    expect(summarize([api, api, a])).toMatchObject({
      total: 300,
      cached: 40,
      fresh: 230,
      output: 30,
      credits: null,
      measured: summarize([a]).credits,
      missing: 1,
      complete: 2,
    })
  }
  expect(summarize([{ ...a, usageStatus: 'reset' }])).toMatchObject({ complete: 0, credits: null })
  expect(
    summarize([{ ...a, usageStatus: 'partial', usage: { total_tokens: 100, output_tokens: 12 } }]),
  ).toMatchObject({ complete: 0, reported: 1, output: 12, total: 100, credits: null })
})

it('keeps half-token medians from even samples and excludes changed ownership', async () => {
  const s = history()
  const target = receipt(5)
  s.attempts.push(target)
  s.tasks.push({ ...s.tasks[0], run: target.run, id: target.task })
  s.runs.push({ ...s.runs[0], id: target.run })
  s.attempts[1].usage = { ...s.attempts[1].usage, total_tokens: 201, output_tokens: 21 }
  const view = render(<UsageSummary state={s} attempts={[target]} />)
  fireEvent.click(screen.getByText('Forecast from earlier work'))
  expect(await screen.findByText(/Typical full task · 250.5 tokens/)).toBeTruthy()
  s.attempts[1].ownedPaths = ['different.ts']
  view.rerender(<UsageSummary state={s} attempts={[target]} />)
  expect(screen.getByText(/Typical full task · 300 tokens/)).toBeTruthy()
})

it('forecasts whole prior tasks including retries and excludes live usage, duplicate and local receipts', () => {
  const s = history()
  const [a, b, , target] = s.attempts
  s.attempts.push(
    { ...b },
    { ...a, id: 'retry', at: 181, ended: 186 },
    { ...a, id: 'local', at: 187, ended: 189, localCollection: true, usage: undefined },
  )
  s.tasks[0].attempts = 3
  const expected = { count: 3, tokens: { low: 200, median: 200, high: 300 } }
  expect(usageForecast(s, [target])).toMatchObject(expected)
  target.status = 'working'
  target.usage = undefined
  target.runtimeSelector = undefined
  expect(usageForecast(s, [target])).toMatchObject(expected)
  s.attempts[0].usageStatus = 'partial'
  expect(usageForecast(s, [target])).toBeUndefined()
})

it('requires matching assignments, routing, complete receipts and current access', () => {
  for (const change of [
    (s: State) => (s.tasks[0].denied = ['read']),
    (s: State) => (s.runs[1].permission = 4),
    (s: State) => (s.attempts[0].branch = 'other'),
    (s: State) => (s.attempts[0].project = 'other'),
    (s: State) => (s.attempts[0].providerLane = 'openai-astra'),
    (s: State) => (s.attempts[0].runtimeSelector = 'persistent'),
    (s: State) => (s.attempts[0].runtimeModel = undefined),
    (s: State) => (s.attempts[0].usageStatus = 'reset'),
    (s: State) => (s.attempts[0].sampledAt = 401),
    (s: State) => (s.tasks[0].paths = ['output.mp4']),
    (s: State) => s.tasks[0].revision++,
    (s: State) => s.tasks[0].attempts++,
    (s: State) => (s.tasks[0].status = 'blocked'),
  ]) {
    const s = history()
    change(s)
    expect(usageForecast(s, [s.attempts[3]])).toBeUndefined()
  }
})

it('shows scoped uncertainty, missing counters and repeated failures on the first attempt with no IPC', async () => {
  const s = history()
  s.attempts[3].tools = {
    groups: {},
    recent: [{ tool: 'compile', key: 'x', failed: true, repeated: true, at: 410 }],
  }
  const extra = { ...receipt(5), providerLane: 'openai-astra', usage: undefined }
  const follow = vi.fn()
  render(<UsageSummary state={s} attempts={[s.attempts[3], extra]} follow={follow} />)
  expect(screen.getByText(/Tokens unreported · Estimate unavailable/)).toBeTruthy()
  expect(screen.getByText(/Repeated command failures in 1 model attempt/)).toBeTruthy()
  fireEvent.change(screen.getByLabelText('Show tasks'), { target: { value: 'repeat' } })
  fireEvent.click(screen.getByText('Forecast from earlier work'))
  expect(await screen.findByText(/Typical full task · 200 tokens/)).toBeTruthy()
  expect(screen.getByText(/Observed range 100–300 tokens/)).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Inspect activity' }))
  expect(follow).toHaveBeenCalledWith('r4', 'diagnostics', { task: 't4', attempt: 'a4' })
  fireEvent.change(screen.getByLabelText('Show tasks'), { target: { value: 'incomplete' } })
  expect(screen.queryByText('Inspect activity')).toBeNull()
  expect(invoke).not.toHaveBeenCalled()
})

it('splits ledger records by worker and filters without counting reservations or skipped lanes', async () => {
  const item = {
    lane: 'api',
    status: 'success',
    role: 'assistant',
    job: 'task',
    worker: 'A',
    project: 'demo',
    request: 'one',
    costMicros: 4,
    inputTokens: 80,
    outputTokens: 10,
    cachedInputTokens: 65,
    reasoningOutputTokens: 0,
    reservedMicros: 500,
    at: 100,
  }
  vi.mocked(invoke).mockResolvedValueOnce({
    revision: 1,
    policy: {
      order: [],
      overrides: [],
      allowPrivate: [],
      allowOverage: [],
      dayMicros: 0,
      monthMicros: 0,
      jobMicros: 0,
    },
    lanes: [],
    preset: [],
    recent: [
      item,
      { ...item, request: 'two', worker: 'B', costMicros: null, outputTokens: null, cachedInputTokens: null, reasoningOutputTokens: null },
      { ...item, status: 'reserved', request: 'three' },
      { ...item, status: 'skipped', request: 'four' },
      { ...item, lane: 'subscription', request: 'five', costMicros: 0 },
    ],
  })
  render(<Providers />)
  fireEvent.click(await screen.findByRole('button', { name: 'History' }))
  fireEvent.click(screen.getByText('Recorded usage across recent routes'))
  expect(screen.getByText('Recorded cost $0.000004 (1 of 2 records)')).toBeTruthy()
  expect(screen.getByText(/Still reserved \$0\.0005(00)? across 1 unconfirmed charge/)).toBeTruthy()
  expect(screen.getByText(/Input and output reported for 1 of 2 attempts/)).toBeTruthy()
  expect(screen.getByText('Input tokens 160 · Output tokens 10 (1 of 2 records)')).toBeTruthy()
  expect(screen.getByText('Cached input 65 (1 of 2 records) · Reasoning output 0 (1 of 2 records)')).toBeTruthy()
  expect(screen.getByText('Recorded cost $0.00')).toBeTruthy()
  fireEvent.change(screen.getByLabelText('Filter history'), { target: { value: 'api' } })
  fireEvent.click(screen.getByLabelText('Split by task and worker'))
  expect(screen.getByText('Recorded cost unknown')).toBeTruthy()
  expect(screen.getByText('demo · Task task · assistant · B')).toBeTruthy()
  expect(screen.queryByText('Recorded cost $0.00')).toBeNull()
  expect(invoke).toHaveBeenCalledTimes(1)
})
