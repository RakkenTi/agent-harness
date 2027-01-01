import type { Project } from '../model'
import { teamAvailable, useTeamSelection } from './team'
import roles from './team.json'
import './team.css'

export function TeamPanel({
  project,
  chat,
  workerLimit = 4,
}: {
  project: Project
  chat: string
  workerLimit?: number
}) {
  const choice = useTeamSelection(project, chat)
  const available = teamAvailable(project)
  const slots = Math.max(1, Math.min(roles.length - 1, Math.floor(workerLimit)))
  const reason = !available
    ? 'Trust this Roblox project and enable its plugin to choose the team.'
    : !choice
      ? 'Open a main chat in this project with the Roblox plugin active.'
      : choice.reason

  return (
    <section className="rb-section rb-team" aria-label="Roblox team">
      <header>
        <h3>Roblox team</h3>
        <p className="rb-note">
          Read-only work starts seven reviews. The Lead combines their findings. For edits, the Lead assigns
          only the specialists needed. Verification and independent review still apply.
        </p>
      </header>
      <ol className="rb-team-roles">
        {roles.map(({ name, focus }) => (
          <li key={name}>
            <strong>{name}</strong>
            <span>{focus}</span>
          </li>
        ))}
      </ol>
      <p className="rb-note">
        Up to {slots} {slots === 1 ? 'specialist' : 'specialists'} at once. Your strategy, usage limits,
        provider settings and project access still apply. Each worker can use your allowance.
      </p>
      <div className="rb-actions">
        <button
          type="button"
          className={choice?.active ? undefined : 'primary'}
          aria-pressed={!!choice?.active}
          disabled={!available || !choice || choice.disabled}
          onClick={choice?.toggle}
        >
          {choice?.active ? 'Remove team' : 'Use for next message'}
        </button>
      </div>
      <p className="rb-note" role="status">
        {reason ||
          (choice?.active
            ? 'Selected for this chat. Review Work mode, then press Send to queue your request.'
            : 'Selecting a team starts no work. It applies once, in this chat only.')}
      </p>
    </section>
  )
}
