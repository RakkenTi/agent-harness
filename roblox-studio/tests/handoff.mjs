// With Node 24, pipe "lune run roblox-studio/tests/session --handoff" to this test.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { compareSamples, outcomes, parseReport, rerunPlan } from '../../src/roblox/playtest.ts'

const lines = readFileSync(0, 'utf8')
  .split(/\r?\n/)
  .filter((line) => line.startsWith('REPORT '))
const reports = lines.map((line) => parseReport(line.slice(7)))
assert.equal(reports.length, 7)
const [fault, corrected, eight, blocked, unavailable, reconnect, instrumented] = reports
const outcome = (report, key) => outcomes(report).find((row) => row.check === key)?.result
assert.equal(outcome(fault, 'rewards'), 'fail')
assert.equal(outcome(corrected, 'rewards'), 'pass')
assert.deepEqual(corrected.request, rerunPlan(fault, ['rewards', 'profile'], true, corrected.id))
assert.ok(compareSamples(fault, corrected).some((row) => row.metric === 'luaHeap' && row.prior))
assert.equal(eight.request.players, 8)
assert.equal(outcome(eight, 'profile'), 'pass')
assert.equal(outcome(blocked, 'rewards'), 'unavailable')
assert.equal(outcome(unavailable, 'profile'), 'unavailable')
assert.equal(outcome(unavailable, 'movement'), 'unavailable')
assert.equal(outcome(unavailable, 'combat'), 'unavailable')
assert.equal(outcome(reconnect, 'reconnect'), 'unavailable')
assert.equal(instrumented.request.mode, 'instrumented')
assert.ok(outcomes(instrumented).every((row) => row.result === 'pass'))
console.log('Verified all seven simulated Luau reports against the desktop parser and rerun logic.')
