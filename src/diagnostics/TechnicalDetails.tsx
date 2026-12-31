import type { Attempt, RecordRow, Run, Task } from '../model'

// Legacy records may predate native filtering. Only show bounded excerpts
// locally. The copyable summary is built from separate, fixed vocabulary.
export function sanitized(input?: string | null) {
  return (input ?? '')
    .slice(0, 4096)
    .replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f\u202a-\u202e\u2066-\u2069]/g, '�')
    .replace(
      /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|$)/gi,
      '[redacted]',
    )
    .replace(
      /(?:authorization|password|passphrase|api[_ -]?key|(?:access|refresh|auth)[_ -]?token|secret|private[_ -]?key|\btoken)["']?\s*[:=]\s*(?:"(?:[^"\\]|\\.)*(?:"|$)|'(?:[^'\\]|\\.)*(?:'|$)|[^\r\n]*)/gi,
      '[redacted]',
    )
    .replace(
      /^.*(?:authorization|password|passphrase|api[_ -]?key|access[_ -]?token|secret|bearer|private[_ -]?key|(?:sk-|gh[pousr]_|github_pat_|xox[baprs]-)[a-z0-9_-]{10,}|(?:AKIA|ASIA)[A-Z0-9]{16}|eyJ[\w-]+\.[\w-]+\.[\w-]+|:\/\/[^\s/@]+:[^\s/@]+@).*$/gim,
      '[redacted]',
    )
    .replace(
      /(?:[a-z]:[\\/]|\\\\|~[\\/]|\/(?:home|Users|root|private|mnt|media|var\/folders)\/)[^\r\n]*/gi,
      '[private path]',
    )
    .slice(0, 1600)
}

const counters = [
  ['input_tokens', 'Input tokens'],
  ['cached_input_tokens', 'Cached input tokens'],
  ['output_tokens', 'Output tokens'],
  ['reasoning_output_tokens', 'Reasoning output tokens'],
  ['total_tokens', 'Total tokens'],
] as const

export function TechnicalDetails({
  run,
  task,
  attempt,
  check,
}: {
  run: Run
  task?: Task
  attempt?: Attempt
  check?: RecordRow
}) {
  const usage = attempt?.usage
  const log = sanitized(attempt?.text)
  return (
    <details>
      <summary>Technical details</summary>
      <dl className="diag-answer">
        <dt>Run revision</dt>
        <dd>{run.revision}</dd>
        {task?.revision != null && (
          <>
            <dt>Worker revision</dt>
            <dd>{task.revision}</dd>
          </>
        )}
        {attempt && (
          <>
            {attempt.revision != null && (
              <>
                <dt>Attempt revision</dt>
                <dd>{attempt.revision}</dd>
              </>
            )}
            {attempt.pid != null && (
              <>
                <dt>Process ID</dt>
                <dd>{attempt.pid}</dd>
              </>
            )}
            {attempt.exitCode != null && (
              <>
                <dt>Exit code</dt>
                <dd>{attempt.exitCode}</dd>
              </>
            )}
            {attempt.model && (
              <>
                <dt>Requested model</dt>
                <dd>{sanitized(attempt.model)}</dd>
              </>
            )}
            {(attempt.model || attempt.runtimeModel || attempt.runtimeSelector) && (
              <>
                <dt>Reported runtime</dt>
                <dd>
                  {sanitized(attempt.runtimeModel) || 'Model unconfirmed'} ·{' '}
                  {sanitized(attempt.runtimeSelector) || 'Mode unconfirmed'}
                </dd>
              </>
            )}
            {(attempt.model || attempt.runtimeModel || attempt.runtimeSandbox) && (
              <>
                <dt>Reported sandbox</dt>
                <dd>{sanitized(attempt.runtimeSandbox) || 'Sandbox unconfirmed'}</dd>
              </>
            )}
            {usage &&
              counters.flatMap(([key, label]) =>
                usage[key] == null
                  ? []
                  : [<dt key={key}>{label}</dt>, <dd key={key + '-value'}>{usage[key]}</dd>],
              )}
            {attempt.usageStatus && (
              <>
                <dt>Usage status</dt>
                <dd>{attempt.usageStatus}</dd>
              </>
            )}
          </>
        )}
        {typeof check?.fingerprint === 'string' && (
          <>
            <dt>Dependency fingerprint</dt>
            <dd>
              <code>{sanitized(check.fingerprint)}</code>
            </dd>
          </>
        )}
      </dl>
      {log && (
        <details>
          <summary>Local output excerpt · excluded from copy</summary>
          <pre>{log}</pre>
        </details>
      )}
    </details>
  )
}
