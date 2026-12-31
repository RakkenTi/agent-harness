// External previews consume counts only. Never interpolate a title, reason or message.
export type NoticeCounts = Partial<
  Record<'ready' | 'decision' | 'limit' | 'blocked' | 'milestone' | 'appUpdate' | 'routes', number>
>

export function noticeSummary(counts: NoticeCounts) {
  const count = (key: keyof NoticeCounts) => {
    const n = counts[key]
    return typeof n === 'number' && Number.isSafeInteger(n) && n > 0 ? n : 0
  }
  if (count('appUpdate')) return 'Verified update available'
  const labels = [
    [count('ready'), 'ready to test'],
    [count('decision'), 'need a decision'],
    [count('limit'), 'usage holds'],
    [count('routes'), 'plans awaiting route review'],
    [count('blocked'), 'blocked'],
    [count('milestone'), 'milestones'],
  ] as const
  const groups = labels.filter(([n]) => n > 0)
  if (groups.length > 2) return groups.reduce((total, [n]) => total + n, 0) + ' work updates'
  const single: Record<string, string> = {
    'need a decision': 'needs a decision',
    'usage holds': 'usage hold',
    'plans awaiting route review': 'plan awaiting route review',
    milestones: 'milestone',
  }
  return groups
    .map(([n, label]) => n + ' ' + (n === 1 ? (single[label] ?? label) : label))
    .join(' · ')
}
