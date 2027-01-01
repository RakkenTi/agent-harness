export const playtestSchema = 'agent-harness.playtest/1'
export const checks = {
  lobby: 'Join lobby',
  matchmaking: 'Matchmaking',
  movement: 'Movement',
  combat: 'Combat',
  inventory: 'Inventory',
  progression: 'Progression',
  leave: 'Leave match',
  reconnect: 'Reconnect',
  rewards: 'Rewards',
  profile: 'Profile',
} as const
export type Check = keyof typeof checks
export const order = Object.keys(checks) as Check[]
export type PlaytestPlan = {
  schema: typeof playtestSchema
  id: string
  mode: 'demo' | 'instrumented'
  players: number
  checks: Check[]
  seed: number
  durationSeconds: number
  demoFault: boolean
  baselineId?: string
}
export type PlaytestStatus = {
  schema: typeof playtestSchema
  id: string
  state: 'staged' | 'running' | 'complete' | 'cancelled' | 'error' | 'missing'
  detail: string
}
export type Observation = {
  check: Check
  actor: string
  result: 'pass' | 'fail' | 'unavailable'
  expected: string
  observed: string
  ms: number
}
export type Measurement = {
  actor: string
  metric: string
  unit: string
  average: number
  peak: number
  count: number
}
export type PlaytestReport = PlaytestStatus & {
  state: 'complete'
  request: PlaytestPlan
  elapsedMs: number
  assertions: Observation[]
  samples: Measurement[]
  limitations: string[]
}
export const demoPlan = (id: string): PlaytestPlan => ({
  schema: playtestSchema,
  id,
  mode: 'demo',
  players: 4,
  seed: 37,
  durationSeconds: 120,
  checks: order.filter((name) => name !== 'reconnect'),
  demoFault: false,
})
const idPattern = /^[A-Za-z0-9_-]{1,64}$/
const integer = (v: unknown, min: number, max: number) =>
  typeof v === 'number' && Number.isInteger(v) && v >= min && v <= max
const isObject = (value: unknown): value is Record<string, unknown> =>
  !!value && typeof value === 'object' && !Array.isArray(value)
function isText(value: unknown, length = 512): value is string {
  return typeof value === 'string' && value.length <= length && !/[\u0000-\u001f\u007f]/.test(value)
}
const supported = (kind: unknown): kind is Check => typeof kind === 'string' && Object.hasOwn(checks, kind)
const isId = (id: unknown): id is string => typeof id === 'string' && idPattern.test(id)
export function planProblem(value: unknown) {
  if (
    !isObject(value) ||
    value.schema !== playtestSchema ||
    !isId(value.id) ||
    (value.baselineId !== undefined && (!isId(value.baselineId) || value.baselineId === value.id))
  )
    return 'Choose a new test ID.'
  if (
    Object.keys(value).some(
      (key) =>
        ![
          'schema',
          'id',
          'mode',
          'players',
          'checks',
          'seed',
          'durationSeconds',
          'demoFault',
          'baselineId',
        ].includes(key),
    )
  )
    return 'Unexpected field in playtest plan.'
  if (
    (value.mode !== 'demo' && value.mode !== 'instrumented') ||
    typeof value.demoFault !== 'boolean' ||
    (value.mode !== 'demo' && value.demoFault)
  )
    return 'Choose a scenario. The duplicate payout is available in Signal Relay only.'
  if (!integer(value.players, 1, 8)) return 'Use 1 to 8 simulated players.'
  if (!integer(value.durationSeconds, 15, 180)) return 'Use a 15 to 180 second timeout.'
  if (!integer(value.seed, 1, 2147483647)) return 'Use a whole seed from 1 to 2147483647.'
  const list = value.checks
  if (
    !Array.isArray(list) ||
    !list.length ||
    list.length > order.length ||
    new Set(list).size !== list.length ||
    !list.every(supported)
  )
    return 'Choose one or more distinct checks.'
  if (value.players === 1 && (list.includes('leave') || list.includes('reconnect')))
    return 'Leave and reconnect need at least two players.'
  if (value.players === 8 && list.includes('reconnect'))
    return 'Reserve a slot for the returning player. Start with seven or fewer.'
  return ''
}
const invalid = 'Studio returned a malformed or mismatched playtest result.'
function requireValue(ok: unknown, message = invalid): asserts ok {
  if (!ok) throw Error(message)
}
function decode(value: unknown) {
  const text = typeof value === 'string' ? value : JSON.stringify(value)
  requireValue(
    typeof text === 'string' && text.length <= 49152 && new TextEncoder().encode(text).length <= 49152,
  )
  const row: unknown = JSON.parse(text)
  requireValue(isObject(row))
  return row
}
function readStatus(row: Record<string, unknown>, expectedId?: string): PlaytestStatus {
  requireValue(row.schema === playtestSchema && isId(row.id) && (!expectedId || row.id === expectedId))
  requireValue(
    typeof row.state === 'string' &&
      ['staged', 'running', 'complete', 'cancelled', 'error', 'missing'].includes(row.state) &&
      isText(row.detail),
  )
  return {
    schema: playtestSchema,
    id: row.id,
    state: row.state as PlaytestStatus['state'],
    detail: row.detail,
  }
}
export function parseStatus(value: unknown, expectedId: string) {
  return readStatus(decode(value), expectedId)
}
const units: Record<string, string> = {
  memory: 'MB',
  instances: 'count',
  received: 'KB/s',
  sent: 'KB/s',
  physics: 'ms',
  luaHeap: 'MB',
  moving: 'count',
  physicsReceived: 'KB/s',
  physicsSent: 'KB/s',
  scheduler: 'ms',
  frame: 'ms',
  drawCalls: 'count',
  triangles: 'count',
}
const isActor = (actor: unknown, plan: PlaytestPlan): actor is string =>
  actor === 'Server' ||
  (actor === 'Replacement' && plan.checks.includes('reconnect')) ||
  (typeof actor === 'string' && /^P[1-8]$/.test(actor) && Number(actor[1]) <= plan.players)
export function parseReport(value: unknown, expected?: PlaytestPlan): PlaytestReport {
  const row = decode(value)
  const status = readStatus(row, expected?.id)
  requireValue(status.state === 'complete' && !planProblem(row.request))
  const request = row.request as PlaytestPlan
  requireValue(
    request.id === status.id &&
      (!expected ||
        (request.players === expected.players &&
          request.mode === expected.mode &&
          request.seed === expected.seed &&
          request.demoFault === expected.demoFault &&
          request.baselineId === expected.baselineId &&
          request.durationSeconds === expected.durationSeconds &&
          request.checks.join(',') === expected.checks.join(','))),
  )
  requireValue(integer(row.elapsedMs, 0, 86400000))
  const elapsedMs = Number(row.elapsedMs)
  requireValue(Array.isArray(row.assertions) && row.assertions.length > 0 && row.assertions.length <= 96)
  const assertions = row.assertions.map((a: unknown): Observation => {
    requireValue(
      isObject(a) &&
        supported(a.check) &&
        isActor(a.actor, request) &&
        (a.result === 'fail' || a.result === 'pass' || a.result === 'unavailable') &&
        isText(a.expected) &&
        isText(a.observed) &&
        integer(a.ms, 0, elapsedMs),
    )
    return {
      check: a.check,
      actor: a.actor,
      result: a.result,
      expected: a.expected,
      observed: a.observed,
      ms: Number(a.ms),
    }
  })
  requireValue(Array.isArray(row.samples) && row.samples.length <= 192)
  const seen = new Set<string>()
  const samples = row.samples.map((s: unknown): Measurement => {
    requireValue(
      isObject(s) &&
        request.checks.includes('profile') &&
        isActor(s.actor, request) &&
        isText(s.metric, 32) &&
        isText(s.unit, 10),
    )
    const key = s.actor + '/' + s.metric
    requireValue(
      s.actor === 'Server'
        ? !['frame', 'drawCalls', 'triangles'].includes(s.metric)
        : s.metric !== 'scheduler',
    )
    const unit =
      s.metric.startsWith('phase.') && supported(s.metric.slice(6))
        ? 'ms'
        : Object.hasOwn(units, s.metric)
          ? units[s.metric]
          : undefined
    requireValue(
      !seen.has(key) &&
        unit === s.unit &&
        typeof s.average === 'number' &&
        typeof s.peak === 'number' &&
        s.average >= 0 &&
        s.peak >= s.average &&
        s.peak <= 1e12 &&
        integer(s.count, 1, 10000),
    )
    seen.add(key)
    return {
      actor: s.actor,
      metric: s.metric,
      unit: s.unit,
      average: s.average,
      peak: s.peak,
      count: Number(s.count),
    }
  })
  requireValue(
    Array.isArray(row.limitations) &&
      row.limitations.length <= 18 &&
      row.limitations.every((s: unknown) => isText(s)),
  )
  return {
    ...status,
    state: 'complete',
    request,
    elapsedMs,
    assertions,
    samples,
    limitations: row.limitations,
  }
}

export function outcomes(report: PlaytestReport) {
  return order
    .filter(
      (check) => report.request.checks.includes(check) || report.assertions.some((a) => a.check === check),
    )
    .map((check) => {
      const rows = report.assertions.filter((a) => a.check === check)
      const result = rows.some((a) => a.result === 'fail')
        ? 'fail'
        : !rows.length
          ? 'not run'
          : rows.some((a) => a.result === 'unavailable') || (check === 'profile' && !report.samples.length)
            ? 'unavailable'
            : 'pass'
      return { check, result, rows }
    })
}
export function sameScenario(a: PlaytestPlan, b: PlaytestPlan) {
  return a.mode === b.mode && a.players === b.players && a.seed === b.seed
}
const diagnosticHints: Record<Check, string> = {
  lobby: 'Check join readiness, character startup and the expected player count.',
  matchmaking: 'Check queue admission, duplicate entries and team assignment.',
  movement: 'Trace the in-game key event through character controls to the server position.',
  combat: 'Compare client input with the server range check and damage count.',
  inventory: 'Check whether the server grants each item once and the client receives the change.',
  progression: 'Compare the server experience award with the replicated value.',
  leave: 'Check the disconnect event and removal from active match state.',
  reconnect: 'Inspect seat recovery, account identity and any restored state.',
  rewards: 'Check duplicate settlement and whether departed players are excluded.',
  profile: 'Inspect the sampling deadline and available performance counters.',
}
export function correctionBrief(report: PlaytestReport) {
  // Only closed-vocabulary labels and trusted hints may cross into a draft.
  // Never interpolate IDs, adapter output, actor names, free text or media.
  const failed = outcomes(report).filter((row) => row.result === 'fail')
  if (!failed.length) return ''
  return [
    'Diagnose these failed Roblox Studio checks in a disposable local copy.',
    ...failed.map(({ check }) => '- ' + checks[check] + '. ' + diagnosticHints[check]),
    'Show the proposed changes and how to undo them. Wait for my approval before editing. Keep all tests offline and do not publish. Offer a focused rerun with the original player count and seed.',
  ].join('\n')
}
export function compareSamples(before: PlaytestReport | undefined, after: PlaytestReport) {
  const compatible = before && sameScenario(before.request, after.request)
  return after.samples.map((sample) => {
    const prior = compatible
      ? before.samples.find(
          (s) => s.metric === sample.metric && s.actor === sample.actor && s.unit === sample.unit,
        )
      : undefined
    return {
      ...sample,
      prior,
      delta: prior ? sample.average - prior.average : undefined,
      peakDelta: prior ? sample.peak - prior.peak : undefined,
    }
  })
}
export function rerunPlan(
  report: PlaytestReport,
  selected: Check[],
  correctDemo: boolean,
  id: string,
): PlaytestPlan {
  // Replay the same departure conditions when checking rewards after a leave.
  const requested = new Set(selected)
  if (selected.includes('rewards')) {
    for (const key of ['leave', 'reconnect'] as const)
      if (report.request.checks.includes(key)) requested.add(key)
  }
  const request = {
    ...report.request,
    id,
    baselineId: report.id,
    checks: order.filter((k) => requested.has(k)),
    demoFault: correctDemo ? false : report.request.demoFault,
  }
  requireValue(!planProblem(request), 'Choose at least one check to rerun.')
  return request
}
