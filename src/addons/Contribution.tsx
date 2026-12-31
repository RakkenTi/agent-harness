export type ContributionDefinition = {
  version: 1
  worker?: 'assistant' | 'researcher' | 'planner' | 'implementer'
  checks?: {
    title: string
    field: string
    rule:
      | { kind: 'contains' | 'excludes'; text: string }
      | { kind: 'maxBytes'; limit: number }
      | { kind: 'relativePath' | 'uniqueLines' }
  }[]
  steps?: { id: string; title: string; specialist?: string; after?: string[] }[]
}

export type Proposal = {
  text?: string | null
  ready: boolean
  checks: { title: string; field: string; passed: boolean }[]
}

export const kindName = (kind: string) => {
  switch (kind) {
    case 'role':
      return 'Specialty'
    case 'workflow':
      return 'Workflow'
    case 'recipe':
      return 'Input checks'
    case 'skill':
      return 'Skill'
    default:
      return 'Prompt'
  }
}

export function Definition({
  definition,
  result,
}: {
  definition: ContributionDefinition
  result?: Proposal
}) {
  return (
    <section aria-label="Signed contribution">
      {definition.worker && (
        <small>
          For the selected {definition.worker} only. The specialty cannot change worker permissions.
        </small>
      )}
      {!!definition.steps?.length && (
        <>
          <strong>Proposed steps · {definition.steps.length}</strong>
          <ol>
            {definition.steps.map((step) => (
              <li key={step.id}>
                {step.id} · {step.title}
                <small>
                  {step.after?.length ? 'After ' + step.after.join(', ') : 'Independent'}
                  {step.specialist && ' · Suggested specialty ' + step.specialist}
                </small>
              </li>
            ))}
          </ol>
          <small>
            The proposed checklist can be edited before sending. Adding it does not start workers or
            grant access.
          </small>
        </>
      )}
      {!!definition.checks?.length && (
        <>
          <strong>Local input checks</strong>
          <ul>
            {definition.checks.map(({ title, field, rule }, index) => (
              <li key={title}>
                {title} · {field} ·{' '}
                {rule.kind === 'maxBytes'
                  ? 'at most ' + rule.limit + ' bytes'
                  : rule.kind === 'relativePath'
                    ? 'relative path format'
                    : rule.kind === 'uniqueLines'
                      ? 'distinct nonempty lines'
                      : rule.kind === 'contains'
                        ? 'includes “' + rule.text + '”'
                        : 'excludes “' + ('text' in rule ? rule.text : '') + '”'}
                {result && (
                  <strong> · {result.checks[index]?.passed ? 'Passed' : 'Needs attention'}</strong>
                )}
              </li>
            ))}
          </ul>
          <small>
            Only the fields you enter are checked. These results cannot approve work or replace
            project verification.
          </small>
        </>
      )}
      {result && !result.ready && <p role="alert">Resolve the flagged inputs and check again.</p>}
    </section>
  )
}
