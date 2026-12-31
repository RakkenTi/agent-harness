import type { Options } from './model'

const presets = {
  automatic: ['Automatic', 'Choose the team for each request. Keep your current limits.'],
  fast: ['Fast iteration', 'Use native Ultra for new visual work and Standard for revisions. Start with one pass for feedback.'],
  autonomous: ['Autonomous', 'Reuse checkpoints and continue independent work. Required decisions and usage limits still apply.'],
  quality: ['Quality focused', 'Use at least High for implementation, research and review. Check relevant edge cases.'],
  economy: ['Economy', 'Prefer Standard and one assignment. An explicitly requested team runs one worker at a time.'],
  custom: ['Custom', 'Set the concurrency ceiling here. Choose the team, Astra mode and reasoning separately.'],
} as const

export function StrategyPicker({options, patch, limit, ultra}: {
  options: Options
  patch: (value: Partial<Options>) => void
  limit: number
  ultra?: boolean
}) {
  const strategy = options.strategy ?? 'automatic'
  return <>
    <label>
      Execution strategy
      <select value={strategy}
        onChange={e => patch({strategy: e.target.value as Options['strategy']})}>
        {Object.entries(presets).map(([id, [name]]) =>
          <option key={id} value={id} disabled={id === 'fast' && !ultra}>{name}</option>)}
      </select>
    </label>
    {strategy === 'custom' && <label>
      Parallel workers
      <input type="number" min={1} max={32} value={options.strategySlots || 2}
        onChange={e => patch({strategySlots:Math.min(32,Math.max(1,Math.floor(+e.target.value)))})} />
    </label>}
    {strategy !== 'automatic' && <small>
      {presets[strategy][1]}{' '}
      {strategy === 'fast' && 'Up to ' + Math.min(8,limit) + ' parallel workers. '}
      {strategy === 'custom' && 'Current limit ' + Math.min(limit,options.strategySlots || 2) + '. '}
      {options.astra && options.astra !== 'auto' && 'Manual Astra choices override this preset.'}
    </small>}
    {!ultra && <small>Fast iteration requires a signed-in runtime advertising native Ultra.</small>}
  </>
}
