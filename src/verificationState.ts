import type { State, Run, RecordRow, Project, Task } from './model'

// Display a directory's collected files without turning them into selectable
// assignment roots or treating a sibling with a similar name as owned.
export function assignedFiles(task: Task) {
  const paths = task.paths ?? []
  const normalized = (p: string) => p.replaceAll('\\','/').toLowerCase()
  const roots = paths.map(normalized)
  const children = (task.patch?.touched ?? []).filter(path => {
    const file = normalized(path)
    return !file.split('/').some(part => !part || part === '.' || part === '..') &&
      roots.some(root => file === root || file.startsWith(root + '/'))
  })
  return [...new Set([...paths, ...children])]
}

export const checks: Record<string, [string, string]> = {
  ownership: ['File ownership', 'Changes must stay inside the assigned paths.'],
  diff: ['Change consistency', 'Git must accept the combined changes without formatting errors.'],
  runtime: [
    'Build and runtime',
    'Applicable project tests or supported media readers must succeed.',
  ],
  'runtime-python': ['Python tests', 'Run the applicable isolated Python tests successfully.'],
  'runtime-node': ['Node tests', 'Run the applicable isolated Node tests successfully.'],
  'runtime-cargo': ['Rust tests', 'Run the applicable isolated Cargo tests successfully.'],
  'runtime-unsupported': [
    'Missing runtime',
    'Verify the changed language with a matching isolated runtime.',
  ],
  'dependencies-python': [
    'Python dependencies',
    'Check installation and compatibility of changed Python dependencies.',
  ],
  'dependencies-node': ['Node dependencies', 'Verify the changed packages and lockfile together.'],
  'build-cmake': ['CMake build', 'Configure, build and test the changed project in isolation.'],
  'build-meson': ['Meson build', 'Verify the changed build configuration in isolation.'],
  'build-configuration': [
    'Build configuration',
    'Run an isolated build with the changed settings.',
  ],
  'audio-export': ['Audio export', 'Verify a playable export from the same sound assignment.'],
  'motion-export': ['Animation export', 'Verify playable motion from the same source assignment.'],
  'visual-export': [
    'Visual export',
    'Inspect a rendered image or model from the same source assignment.',
  ],
  parser: ['Project parsing', 'The engine must import the updated project.'],
  visual: [
    'Visual evidence',
    'Inspect the images, model or rendered scene against the requested appearance.',
  ],
  'blender-source': [
    'Blender source',
    'Check the companion script and require a separately verified scene.',
  ],
  'blend-geometry': [
    'Blender geometry',
    'Read evaluated mesh data in an isolated scene copy. This cannot establish artistic quality.',
  ],
  'writing-tests': [
    'Writing checks',
    'Check the proposed writing changes against the project requirements.',
  ],
  'exact-bytes': ['Exact contents', 'Compare the requested output bytes with the actual file.'],
  'asset-removal': ['Removed assets', 'Confirm the requested assets were removed.'],
  motion: ['Motion', 'The output must contain measurable movement.'],
  audio: ['Audio', 'The required sound must decode and be audible.'],
  audiovisual: [
    'Sound and picture',
    'Inspect the required streams and any requested timing evidence together.',
  ],
  hitbox: ['Hit detection', 'Check the collision geometry against the visible action.'],
  multiplayer: ['Multiplayer', 'Check the requested behavior from the required player seats.'],
  performance: ['Performance', 'Measure frame timing against the requested target.'],
  workspace: ['Combined changes', 'Validate the final combination with other workspace changes.'],
}
export const checkTitle = (kind: string) => checks[kind]?.[0] ?? kind
const media = [
  'visual',
  'motion',
  'audio',
  'audiovisual',
  'hitbox',
  'multiplayer',
  'performance',
  'blend-geometry',
]
export const inRun = (run: Run) => (row: { run?: string; project?: string; chat?: string; branch?: unknown }) =>
  row.run === run.id &&
  (!row.project || row.project === run.project) &&
  (!row.chat || row.chat === run.chat) &&
  (row.branch == null || row.branch === run.branch)

// Board references and verification records may outlive their original grant.
export function inspectable(state: State, project: Project) {
  const denied = project?.denied?.includes('read') ||
    state.settings?.some(s => s.id === 'global' && s.denied?.includes('read'))
  const restricted = new Set(state.tasks?.filter(t => t.denied?.includes('read')).map(t => t.run))
  const sources = new Map(state.chats?.map(c => [c.id, c]))
  return (run: Run) => {
    const chat = sources.get(run.chat)
    return !denied && !restricted.has(run.id) && !run.side && !chat?.side &&
      (!project?.id || run.project === project.id) &&
      (run.permission == null || run.permission === project?.permission) &&
      (!chat?.project || chat.project === run.project) &&
      (chat?.branch == null || chat.branch === run.branch)
  }
}
export function assessment(state: State, run: Run) {
  const scoped = inRun(run)
  const tasks = state.tasks.filter(scoped)
  const verifier = tasks.find((t) => t.role === 'verification')
  const workers = tasks.filter((t) => t.role === 'implementer')
  const records = state.evidence.filter(scoped).sort((a, b) => (b.at ?? 0) - (a.at ?? 0))
  const reviews = state.reviews.filter(scoped)
  const stale = run.technical === 'superseded' || run.status === 'reopened'
  const tree =
    run.testedTree ?? records.find((e) => e.status !== 'stale' && e.revision === run.revision)?.tree
  const current = (row: RecordRow) =>
    !stale && row.revision === run.revision && row.status !== 'stale' && !!tree && tree === row.tree
  const active = records.filter(current)
  // A newly queued verifier initially holds the objective, not the resolved checks.
  const required = new Set((verifier?.criteria ?? []).filter((k) => k !== run.objective))
  for (const row of active) if (row.optional !== true) required.add(String(row.kind))
  const fingerprint = active.find((e) => e.fingerprint)?.fingerprint
  function evidenceGap(e: RecordRow) {
    if (!e.accessible) return 'The saved evidence is inaccessible.'
    if (!e.fingerprint) return 'The dependency record is missing.'
    if (e.fingerprint !== fingerprint) return 'The dependency records disagree.'
    if (!e.environment) return 'The test environment was not recorded.'
    if (String(e.observed ?? '').trim().length < 14)
      return 'The observation is missing or incomplete.'
    if (media.includes(String(e.kind)) && (!Array.isArray(e.artifacts) || !e.artifacts.length))
      return 'This check requires a preview or recording, but none was attached.'
    if (
      Array.isArray(e.artifacts) &&
      e.artifacts.some(
        (id) =>
          !state.artifacts?.some((a) => a.project === run.project && a.id === id && !a.expired),
      )
    )
      return 'A required attachment is missing or expired.'
  }
  function status(e: RecordRow) {
    if (!current(e)) return 'Out of date'
    if (e.status === 'missing' || e.status === 'blocked') return 'Blocked'
    if (e.status === 'failed') return 'Failed'
    if (e.status !== 'passed') return e.status === 'deferred' ? 'Waiting' : 'Checking'
    return evidenceGap(e) ? 'Blocked' : 'Passed'
  }
  const pending = [...required].filter((k) => !active.some((e) => e.kind === k))
  const unresolved = [...required].filter(
    (k) => pending.includes(k) || active.some((e) => e.kind === k && status(e) !== 'Passed'),
  )
  const relevant = reviews.filter((v) => v.status === 'current' && current(v))
  const independent = (v: RecordRow) =>
    !!v.critic &&
    (!v.worker || v.worker === v.critic) &&
    (!tasks.some((t) => t.role === 'critic') ||
      tasks.some((t) => t.role === 'critic' && t.worker === v.critic)) &&
    workers.every((t) => t.worker && t.worker !== v.critic)
  const rejected = relevant.some((v) => v.verdict === 'reject')
  const reviewChecks = [...required].filter((k) => k !== 'workspace')
  const accepted =
    reviewChecks.length > 0 &&
    !unresolved.some((k) => k !== 'workspace') &&
    relevant.length > 0 &&
    relevant.every(
      (v) =>
        independent(v) &&
        v.verdict === 'accept' &&
        Array.isArray(v.issues) &&
        !v.issues.length &&
        typeof v.observations === 'string' &&
        v.observations.trim().length >= 20 &&
        !/could not verify|not tested|not verified|unable to|missing evidence|cannot verify|unavailable/i.test(
          v.observations,
        ) &&
        reviewChecks.every((k) => Array.isArray(v.checks) && v.checks.includes(k)),
    )
  const review = rejected
    ? 'Changes needed'
    : accepted
      ? 'Accepted'
      : relevant.length
        ? 'Blocked'
        : reviews.length
          ? 'Out of date'
          : 'Waiting'
  const failed = active.find((e) => required.has(String(e.kind)) && status(e) === 'Failed')
  const blocked = active.find((e) => required.has(String(e.kind)) && status(e) === 'Blocked')
  const decision = stale
    ? 'Out of date'
    : failed
      ? 'Failed'
      : blocked ||
          review === 'Blocked' ||
          (run.technical === 'verified' &&
            (unresolved.length ||
              ((reviews.length || run.editing || verifier || records.length) && !accepted)))
        ? 'Blocked'
        : rejected
          ? 'Failed'
          : undefined
  return {
    records,
    workers,
    verifier,
    reviews,
    required,
    active,
    current,
    status,
    evidenceGap,
    pending,
    unresolved,
    review,
    decision,
    blocked,
    failed,
    independent,
  }
}
export function reuse(e: RecordRow, records: RecordRow[]) {
  const earlier = records.find(
    (old) => old.kind === e.kind && old.id !== e.id && (old.at ?? 0) < (e.at ?? 0),
  )
  if (e.status === 'stale')
    return (
      'Historical evidence. It cannot approve a replacement.' +
      (e.reuseReason ? ' ' + String(e.reuseReason) : '')
    )
  if (e.reuseReason) return String(e.reuseReason)
  if (e.reused === true) return 'The supervisor recorded a matching check for this candidate.'
  if (!earlier)
    return 'First recorded measurement for this check. Reuse requires matching inputs and a current permission check.'
  if (earlier.revision !== e.revision || earlier.tree !== e.tree)
    return 'Measured again for a different revision or set of files.'
  if (earlier.environment !== e.environment || earlier.fingerprint !== e.fingerprint)
    return 'Measured again after a change in dependencies or environment.'
  if (e.capture && earlier.capture === e.capture)
    return 'The same capture was assessed again for this candidate.'
  return 'Another measurement was recorded. The reason for repeating it was not recorded.'
}
