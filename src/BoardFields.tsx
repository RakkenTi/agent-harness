import { type TaskFields } from './boardModel'
const size = (text: string) => new TextEncoder().encode(text).length
export function taskFields(card: Partial<TaskFields> = {}): TaskFields {
  return {
    owner: card.owner ?? '',
    requirements: card.requirements ?? '',
    acceptanceCriteria: card.acceptanceCriteria ?? '',
  }
}
export function fieldChanges(fields: TaskFields, before: Partial<TaskFields> = {}) {
  const changes: Partial<TaskFields> = {}
  for (const key of Object.keys(fields) as (keyof TaskFields)[]) {
    if (fields[key] !== (before[key] ?? '')) changes[key] = fields[key]
  }
  return changes
}
export function invalidFields(fields: TaskFields) {
  return (
    Array.from(fields.owner).length > 100 ||
    /[\r\n]/.test(fields.owner) ||
    size(fields.requirements) > 4096 ||
    size(fields.acceptanceCriteria) > 4096
  )
}
export function BoardFields({
  value,
  change,
}: {
  value: TaskFields
  change: (v: TaskFields) => void
}) {
  return (
    <>
      <label>
        Owner
        <input
          value={value.owner}
          onChange={(e) => change({ ...value, owner: e.target.value })}
          placeholder="Optional name or role"
        />
      </label>
      <div className="board-fields">
        <label>
          Requirements
          <textarea
            rows={3}
            value={value.requirements}
            onChange={(e) => change({ ...value, requirements: e.target.value })}
          />
        </label>
        <label>
          Acceptance criteria
          <textarea
            rows={3}
            value={value.acceptanceCriteria}
            onChange={(e) => change({ ...value, acceptanceCriteria: e.target.value })}
          />
        </label>
      </div>
      {invalidFields(value) && (
        <p role="alert">
          Use up to 100 characters for the owner and 4,096 bytes each for requirements and
          acceptance criteria.
        </p>
      )}
    </>
  )
}
export function BoardFacts({ card }: { card: Partial<TaskFields> }) {
  if (!card.owner && !card.requirements && !card.acceptanceCriteria) return null
  return (
    <dl className="board-facts">
      {card.owner && (
        <>
          <dt>Owner</dt>
          <dd>{card.owner}</dd>
        </>
      )}
      {card.requirements && (
        <>
          <dt>Requirements</dt>
          <dd>{card.requirements}</dd>
        </>
      )}
      {card.acceptanceCriteria && (
        <>
          <dt>Acceptance criteria</dt>
          <dd>{card.acceptanceCriteria}</dd>
        </>
      )}
    </dl>
  )
}
