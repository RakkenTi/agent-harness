// The default Node summary counts a successfully loaded file as a test when
// it registered no cases. Count completed test bodies from runner events.
import { resolve } from 'node:path'
import { inspect } from 'node:util'

export default async function* verification(events) {
  let passed = 0
  let empty = 0
  let summary
  for await (const { type, data } of events) {
    if (type === 'test:fail' && !data.todo) {
      yield (
        '\n# fail 1\n' +
        inspect(data.details.error, { depth: 2, customInspect: false }).slice(0, 4096) +
        '\n'
      )
    }
    if (type === 'test:pass' && data.details.type === 'test' && !data.skip && !data.todo) {
      if (
        data.line === 1 &&
        data.column === 1 &&
        data.file &&
        resolve(data.name) === resolve(data.file)
      )
        empty++
      else passed++
    }
    if (type === 'test:summary' && !data.file) summary = data
  }
  if (!summary?.success) return
  const { counts } = summary
  if (counts.failed || counts.cancelled || passed + empty !== counts.passed) return
  yield (
    '\nAGENT_TEST_SUMMARY ' +
    JSON.stringify({
      passed,
      empty,
      discovered: counts.tests,
      skipped: counts.skipped + counts.todo,
    }) +
    '\n'
  )
}
