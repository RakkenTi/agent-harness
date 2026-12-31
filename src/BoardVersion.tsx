import { lazy, Suspense, useState } from 'react'
import type { Context } from './App'
import type { Card, VersionRef } from './boardModel'
import { inspectable } from './verificationState'

const Files = lazy(() => import('./BoardVersionFiles'))

// These links are bookmarks. The native Git reader still resolves the
// repository and current branch, and the revert action checks ownership.
export function BoardVersion({
  ctx,
  card,
  version,
  checkpoint = false,
}: {
  ctx: Context
  card: Card
  version: VersionRef
  checkpoint?: boolean
}) {
  const [open, toggle] = useState(false)
  const { project, state, scope } = ctx
  const run = state.runs.find((r) => r.id === version.run && r.project === project.id)
  const matching = run && run.revision === version.revision && run.commit === version.commit
  const receipt =
    run &&
    state.receipts?.find(
      (r) =>
        r.project === project.id &&
        r.chat === run.chat &&
        r.kind === 'integration' &&
        r.run === run.id &&
        r.commit === version.commit,
    )
  const denied = [
    ...(project.denied ?? []),
    ...(state.settings?.find((s) => s.id === 'global')?.denied ?? []),
  ]
  if (
    !run ||
    !inspectable(state, project)(run) ||
    (!matching && !receipt) ||
    !project.git ||
    !project.trusted ||
    denied.includes('read') ||
    card.project !== project.id ||
    scope.project !== project.id ||
    !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(version.commit)
  )
    return checkpoint ? <small>The linked commit is unavailable for review.</small> : null

  return (
    <div className="board-source">
      <div className="board-row">
        <button aria-expanded={open} onClick={() => toggle(!open)}>
          {open
            ? 'Close file review'
            : checkpoint
              ? 'Review checkpoint files'
              : 'Review files and hunks'}
        </button>
        <small>
          Revision {version.revision} · {version.commit.slice(0, 10)}
        </small>
      </div>
      {open && (
        <Suspense fallback={<small>Opening file review…</small>}>
          <Files
            key={JSON.stringify([
              card.id,
              card.version,
              run.id,
              run.revision,
              version.commit,
              project.permission,
            ])}
            {...{ ctx, card, run, version }}
            current={!!matching && card.run === run.id && card.sourceVersion === version.revision}
            owned={!!receipt && !!run.testedTree && receipt.tree === run.testedTree}
            denied={denied}
          />
        </Suspense>
      )}
    </div>
  )
}
