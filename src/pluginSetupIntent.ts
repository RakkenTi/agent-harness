import catalog from './pluginSetupCatalog.json'
import type { Project } from './model'

export type PluginKey = keyof typeof catalog
export type SetupAction = 'setup' | 'configure' | 'repair' | 'verify' | 'enable' | 'disable'
export type SetupAccess = 'read' | 'write'
export type SetupTarget = { plugin: PluginKey; packageId?: string }
export type SetupJob = SetupTarget & { action: SetupAction; broad?: boolean }
export type SetupInventory = { id: string; name: string }[]
export type SetupRequest = {
  jobs: SetupJob[]
  readOnly?: boolean
  issue?: 'sensitive' | 'unclear' | 'inventory' | 'ambiguous' | 'conflict' | 'long'
  destination?: string
}

const names = Object.keys(catalog) as PluginKey[]
const creative: PluginKey[] = ['godot', 'blender', 'studio', 'wiki', 'voice', 'mesh']
const companions = new Set<PluginKey>(['studio', 'wiki', 'voice', 'mesh'])
// Suno is an optional account integration. It has no separate bundled package
// to repair and must never inherit the six tools' enable/disable operations.
const bundles = names.filter((plugin) => plugin !== 'suno')
const serviceNames = { voice: 'elevenlabs', mesh: 'meshy', suno: 'suno' } as const
const accountDirective =
  /^(?:(?:how (?:can|do) i|help me) )?(?:(?:sign|log) ?(?:me )?(?:in(?:to)?|out(?: of)?)|reconnect|disconnect|link|unlink)\b/
const accountRead = /\b(?:balances?|credits?|library|voices|recent tasks|songs)\b/

export function accountDestination(plugin: PluginKey) {
  if (plugin === 'suno' || plugin === 'voice' || plugin === 'mesh') return 'creative-' + serviceNames[plugin]
}

const verb =
  /^(set up|setup|install|reinstall|configure|reconfigure|connect|repair|fix|restore|diagnose|inspect|verify|check|test|validate|enable|disable|turn on|turn off)\b/
const actions: Record<string, SetupAction> = {
  'set up': 'setup',
  setup: 'setup',
  install: 'setup',
  reinstall: 'repair',
  configure: 'configure',
  reconfigure: 'configure',
  connect: 'configure',
  repair: 'repair',
  fix: 'repair',
  restore: 'repair',
  diagnose: 'verify',
  inspect: 'verify',
  verify: 'verify',
  check: 'verify',
  test: 'verify',
  validate: 'verify',
  enable: 'enable',
  disable: 'disable',
  'turn on': 'enable',
  'turn off': 'disable',
}
const prefix =
  /^(?:(?:please|also|now|go ahead and|help me|(?:can|could|would|will) you|i(?:'d like| need| want) (?:you )?to|for (?:this|my) project|in (?:this|my) project)\b[ ,]*)+/
const pluginWord = /\b(?:plugins?|integrations?|extensions?|add ons?)\b/
const sensitive =
  /\b(?:api[\s_-]*key|password|passphrase|secrets?|credentials?|private[\s_-]*key|(?:auth|access|refresh)[\s_-]*token|bearer|token|authorization|cookie)\b|(?:sk[-_]|msy_|gh[pousr]_|github_pat_|xox[baprs]-)[a-z0-9_-]{12,}|[a-z0-9_+/=-]{40,}|:\/\/\S*[:@]\S*/i
const normalize = (s: string) =>
  s
    .normalize('NFKC')
    .toLowerCase()
    .replace(/[‑–—-]/g, ' ')
    .replace(/\bplug in(s?)\b/g, 'plugin$1')
    .replace(/\s+/g, ' ')
    .trim()
const literal = (text: string) => text.replace(/[.*+?^\u0024{}()|[\]\\]/g, '\\$&')

function aliases(profile?: Project, inventory?: SetupInventory) {
  const table = new Map<string, SetupTarget | null>()
  for (const plugin of names) for (const name of catalog[plugin]) table.set(name, { plugin })
  function add(name: string | undefined, target: SetupTarget) {
    if (!name || name.length > 100 || sensitive.test(name) || /[\x00-\x1f]/.test(name)) return
    const key = normalize(name)
    if (!key) return
    const prior = table.get(key)
    if (prior === undefined) table.set(key, target)
    // Never choose an installed extension by inventory order. The user can
    // still identify it by a unique ID, and built-in names stay reserved.
    else if (prior?.packageId && target.packageId && prior.packageId !== target.packageId)
      table.set(key, null)
  }
  if (
    profile?.trusted &&
    !profile.personal &&
    profile.extensionMatch &&
    profile.plugins?.extension &&
    profile.provider?.digest &&
    profile.provider.digest === profile.extensionDigest
  ) {
    add(profile.provider.name, { plugin: 'extension' })
    add(profile.provider.connector?.name, { plugin: 'connector' })
  }
  for (const { id, name } of (inventory ?? []).slice(0, 128)) {
    if (!id || id.length > 128) continue
    const target: SetupTarget = { plugin: 'mcp', packageId: id }
    add(id, target)
    add(name, target)
  }
  return Array.from(table).sort((a, b) => b[0].length - a[0].length)
}

function subjects(body: string, table: ReturnType<typeof aliases>) {
  const matches: { target: SetupTarget; index: number }[] = []
  let rest = ' ' + body + ' '
  for (const [name, target] of table) {
    const pattern = new RegExp('(^|[^\\p{L}\\p{N}])' + literal(name) + '(?=$|[^\\p{L}\\p{N}])', 'gu')
    const match = pattern.exec(rest)
    if (!match) continue
    if (!target) return { targets: [], rest, ambiguous: true }
    matches.push({ target, index: match.index })
    rest = rest.replace(pattern, (term) => ' '.repeat(term.length))
  }
  const targets = matches.sort((a, b) => a.index - b.index).map((m) => m.target)
  if (targets.some((t) => t.packageId)) {
    return { targets: targets.filter((t) => t.plugin !== 'mcp' || t.packageId), rest }
  }
  return { targets, rest }
}

function merge(jobs: SetupJob[], next: SetupJob) {
  const prior = jobs.find((job) => job.plugin === next.plugin && job.packageId === next.packageId)
  if (prior) {
    if (next.action === 'verify') {
      // A shared package repair cannot verify a separately named account.
      if (prior.broad && !next.broad && prior.action === 'repair' && companions.has(next.plugin)) {
        Object.assign(prior, next, { broad: false })
      }
      return true
    }
    if (next.broad && !prior.broad) return true
    if (prior.broad && !next.broad) {
      Object.assign(prior, next, { broad: false })
      return true
    }
    if (next.action === prior.action) return true
    if (prior.action === 'verify') {
      prior.action = next.action
      return true
    }
    if (next.action === 'disable' || prior.action === 'disable') return false
    // One setup or repair already includes a fresh status check.
    if (next.action === 'setup' || prior.action === 'enable') prior.action = next.action
    return true
  }
  jobs.push(next)
  return true
}

export function safeSetupLine(text: string) {
  return (
    !sensitive.test(text) && !/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u202a-\u202e\u2066-\u2069]/.test(text)
  )
}

// Only explicit requests to manage integrations enter this route. Questions
// and ordinary editing tasks keep their original composer and provider flow.
export function pluginSetupIntent(
  text: string,
  profile?: Project,
  portable = false,
  inventory?: SetupInventory,
): SetupRequest | undefined {
  const sample = text.slice(0, 4096)
  let cleaned = normalize(sample)
    .replace(/^\/plugins?\s+/, '')
    .replace(prefix, '')
  const service = /\b(?:suno|eleven ?labs|voice studio|meshy)\b/.test(cleaned)
  const signIn = service && accountDirective.test(cleaned)
  if (signIn) cleaned = cleaned.replace(accountDirective, 'configure')
  if (service && accountRead.test(cleaned)) {
    cleaned = cleaned.replace(/^(?:what(?:'s| is| are)|show(?: me)?|list|view|get|read|open)\b/, 'verify')
  }
  if (service && !safeSetupLine(sample)) {
    const selected = (Object.keys(serviceNames) as (keyof typeof serviceNames)[]).filter((plugin) =>
      catalog[plugin].some((name) => cleaned.includes(name)),
    )
    const destination = selected.length === 1 ? accountDestination(selected[0]) : 'plugins'
    return { jobs: [], issue: 'sensitive', destination }
  }
  if (!verb.test(cleaned) && !/^get .+ (?:working|ready)[.!?]*$/.test(cleaned)) return
  const table = aliases(profile, inventory)
  const hasObject =
    pluginWord.test(cleaned) ||
    table.some(([name]) => cleaned.includes(name)) ||
    /\b(?:creative|bundled) tools\b/.test(cleaned)
  if (!safeSetupLine(sample)) {
    if (!hasObject && !/\b(?:api[\s_-]*key|password|credential|access token)\b/.test(cleaned)) return
    const destination = /\bopen cloud\b/.test(cleaned)
      ? 'roblox-cloud'
      : /\b(roblox|rojo)\b/.test(cleaned)
        ? 'roblox'
        : /\bconnector\b/.test(cleaned)
          ? 'connector'
          : 'plugins'
    return { jobs: [], issue: 'sensitive', destination }
  }
  if (!hasObject) return
  if (
    /^(?:check|read|verify)\b/.test(cleaned) &&
    /\b(?:tasks|task list|queue|requests|designs|library)\b/.test(cleaned) &&
    /\b(?:connector|linked source|from)\b/.test(cleaned) &&
    !service
  )
    return
  if (text.length > 4096) return { jobs: [], issue: 'long' }
  if (/\b(?:except|unless|but not|never|skip|avoid|do not|don't|excluding)\b/.test(cleaned)) {
    return { jobs: [], issue: 'conflict' }
  }
  const readOnly =
    /\b(?:read only|no changes|without (?:making )?(?:any )?changes|inspect only|verify only)\b/.test(cleaned) ||
    (/^(?:verify|check|test|diagnose|inspect|validate)\b/.test(cleaned) && /\boffline\b(?!\s+mcp\b)/.test(cleaned))
  const normalized = cleaned
    .replace(/^get (.+) (?:working|ready)[.!?]*$/, 'set up $1')
    .replace(/\b(verify|inspect) only\b/g, '$1')
    .replace(/\baddons?\b/g, 'add on')
    .replace(
      /\b(?:read only|no changes|without (?:making )?(?:any )?changes|inspect only|verify only)\b/g,
      ' ',
    )
    .replace(/\b(?:and then|then|also)\b/g, 'and')
  const segments = normalized.split(
    /\s*(?:[,;.!?]+(?:\s*and)?|\band\b)\s+(?=(?:please\s+)?(?:set up|setup|install|reinstall|configure|reconfigure|connect|repair|fix|restore|diagnose|inspect|verify|check|test|validate|enable|disable|turn on|turn off)\b)/,
  )
  const jobs: SetupJob[] = []
  let pending: SetupAction | undefined
  for (const segment of segments) {
    const clause = segment.replace(prefix, '').trim()
    const found = clause.match(verb)
    if (!found) return { jobs: [], issue: 'unclear' }
    const action: SetupAction = readOnly ? 'verify' : actions[found[1]]
    if (
      pending &&
      pending !== action &&
      pending !== 'verify' &&
      action !== 'verify' &&
      (pending === 'disable' || action === 'disable')
    )
      return { jobs: [], issue: 'conflict' }
    const body = clause
      .slice(found[0].length)
      .trim()
      .replace(/[,.!?; ]+$/, '')
    if (!body && segments.length > 1 && !jobs.length) {
      pending ??= action
      continue
    }
    if (
      action === 'verify' &&
      jobs.length &&
      /^(?:(?:they|these|it|them|all|each|everything|the results?|the setup|those)(?: (?:are|is|all|each|works?|ready|connected|working|properly|correctly))*)?$/.test(
        body,
      )
    )
      continue
    const { targets, rest, ambiguous } = subjects(body, table)
    if (ambiguous) return { jobs: [], issue: 'ambiguous', destination: portable ? 'tools' : 'plugins' }
    const accountOnly =
      targets.length > 0 && targets.every((t) => ['voice', 'mesh', 'suno', 'open-cloud'].includes(t.plugin))
    if (signIn && !accountOnly) return { jobs: [], issue: 'unclear' }
    // A normal request about a project, a scene or a source file belongs
    // to the worker. Do not treat the name of the editor as its subject.
    if (
      /\b(?:project builds?|source code|plugin (?:code|tests?|implementation)|test suite|build errors?)\b/.test(
        body,
      ) ||
      (!pluginWord.test(body) &&
        /\b(?:game|scene|camera|rig|shader|material|model|mesh|animation|map|level|script|code|file|world|tests?|assets?|project files|new project|gameplay|character|ui|renderer|rendering|texture|build|physics|pipeline)\b/.test(
          rest,
        )) ||
      /\b(?:godot|blender|roblox(?: studio)?) (?:project|game|scene|code|scripts?|files?|tests?)\b/.test(body)
    ) {
      return signIn || jobs.length ? { jobs: [], issue: 'unclear' } : undefined
    }
    const creativeGroup = /\b(?:creative|bundled) (?:tools|plugins|integrations)\b/.test(rest)
    const all =
      /\b(?:plugins|integrations|extensions|add ons)\b/.test(rest) ||
      /\b(?:all|any|every|each)\b.*\b(?:plugin|integration|extension|add on)\b/.test(rest)
    let subject = accountOnly
      ? rest.replace(/\b(?:accounts?|sign(?:ed)? ?in|log(?:ged)? ?in|authentication|browser|session|via|using|into|from|through)\b/g, '')
      : rest
    const accountRequest = accountOnly && targets.every((t) => accountDestination(t.plugin))
    if (accountRequest && action === 'verify') subject = subject.replace(new RegExp(accountRead, 'g'), '')
    const extras = subject
      .replace(
        /\b(?:the|a|an|my|this|these|that|our|and|or|also|please|both|in|for|on|of|with|to|is|are|if|here|me|you|us|project|workspace|machine|computer|pc|device|desktop|editor|harness|agent|app|locally|local|offline|now|all|any|every|each|available|installed|broken|damaged|unavailable|missing|existing|enabled|connected|properly|correctly|again|fully|ready|working|works?|setup|configuration|status|connection|settings|health|functioning|only|creative|bundled|tools|plugins?|integrations?|extensions?|add ons?)\b/g,
        '',
      )
      .replace(/[\s,&+;.!?]+/g, '')
    if (extras) {
      if (signIn) return { jobs: [], issue: 'unclear' }
      if (pluginWord.test(body) || targets.some((t) => t.plugin === 'mcp'))
        return { jobs: [], issue: !inventory ? 'inventory' : 'unclear' }
      return jobs.length ? { jobs: [], issue: 'unclear' } : undefined
    }
    const broad = !targets.length && (all || creativeGroup)
    if (!targets.length && !broad) {
      if (pluginWord.test(body) || jobs.length) return { jobs: [], issue: 'unclear' }
      return
    }
    const group = creativeGroup || portable ? creative : bundles
    const chosen = broad ? group.map((plugin) => ({ plugin })) : targets
    let op = pending ?? action
    // "Disable my account" asks for a session review. It is never authority
    // to disable a bundled tool or change the shared desktop preference.
    if (accountRequest && (op === 'enable' || op === 'disable') && /\b(?:accounts?|session|login|sign in)\b/.test(rest)) {
      op = 'configure'
    }
    pending = undefined
    for (const target of chosen) {
      if (!merge(jobs, { ...target, action: op, ...(broad ? { broad: true } : {}) })) {
        return { jobs: [], issue: 'conflict' }
      }
    }
  }
  if (!jobs.length) return { jobs: [], issue: 'unclear' }
  // A group repair needs one shared package check. Explicit requests can
  // review different accounts, even when the same packages are intact.
  const namedRepair = jobs.some(
    (job) => job.action === 'repair' && !job.broad && companions.has(job.plugin),
  )
  const shared = new Set<SetupAction>()
  const distinct = jobs.filter(({ plugin, action, broad }) => {
    if (
      !companions.has(plugin) ||
      !['repair', 'enable', 'disable'].includes(action) ||
      (portable && action !== 'repair')
    )
      return true
    const repeated = shared.has(action)
    shared.add(action)
    return action === 'repair' && namedRepair ? !broad : !repeated
  })
  if (shared.has('disable') && shared.size > 1) return { jobs: [], issue: 'conflict' }
  return { jobs: distinct, readOnly }
}
