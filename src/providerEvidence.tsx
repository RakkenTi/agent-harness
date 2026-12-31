import type { Attempt, Task } from './model'
import { localStep } from './usage'

const providers: Record<string, string> = {
  native: 'Codex',
  'google-neon': 'Google',
  'openai-astra': 'OpenAI API',
  'deepseek-api': 'DeepSeek',
  'local-gguf': 'Local GGUF',
}
export function providerName(lane: string) {
  if (/^chatgpt-astra(?:-|$)/.test(lane)) return 'ChatGPT'
  return Object.hasOwn(providers, lane) ? providers[lane] : lane
}
export function requestedSelector(a: Attempt) {
  return a.resolvedMode === 'persistent' ? 'persistent' : a.effort
}

function matchesRequest(a: Attempt) {
  return !!a.runtimeModel && !!a.runtimeSelector &&
    a.runtimeModel === a.model && a.runtimeSelector === requestedSelector(a)
}

export function routeLabel(a: Attempt) {
  const lane = a.providerLane
  const provider = lane ? providerName(lane) : 'Provider unrecorded'
  const confirmed = matchesRequest(a)
  return [
    provider,
    a.runtimeModel || a.model,
    a.runtimeSelector || requestedSelector(a),
    !confirmed && 'Runtime unconfirmed',
  ]
    .filter(Boolean)
    .join(' · ')
}
export function laneSummary(attempt: Attempt) {
  if (!attempt.providerLane || localStep(attempt)) return ''
  const name = providerName(attempt.providerLane)
  return matchesRequest(attempt)
    ? name + ' · ' + attempt.runtimeSelector
    : name + ' · unconfirmed'
}
export function nodeProvider(members: Task[], byTask: Map<string, Attempt[]>) {
  const labels = new Set<string>()
  for (const task of members) {
    let latest: Attempt | undefined
    for (const attempt of byTask.get(task.id) ?? []) {
      if (!latest || attempt.at >= latest.at) latest = attempt
    }
    if (latest) {
      const label = laneSummary(latest)
      if (label) labels.add(label)
    }
  }
  return [...labels].join(' / ')
}

export function ProviderEvidence({ attempt: a }: { attempt: Attempt }) {
  if (!a.providerLane || localStep(a)) return null
  const confirmed = matchesRequest(a)
  return (
    <div className="pr-evidence">
      <strong>
        {providerName(a.providerLane)} ·{' '}
        {confirmed ? 'Runtime confirmed' : 'Selected · Runtime unconfirmed'}
      </strong>
      <small>
        {confirmed
          ? a.runtimeModel + ' · ' + a.runtimeSelector
          : 'Requested · ' + [a.model, requestedSelector(a)].filter(Boolean).join(' · ')}{' '}
        · {a.providerLane}
      </small>
      {!confirmed && a.runtimeModel && a.runtimeSelector && (
        <small>Reported · {a.runtimeModel} · {a.runtimeSelector} · Check this mismatch</small>
      )}
      {a.providerReason && <small>{a.providerReason}</small>}
    </div>
  )
}
