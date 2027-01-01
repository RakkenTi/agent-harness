import { it, expect } from 'vitest'
import { pluginSetupIntent as parse } from '../src/pluginSetupIntent'
import type { Project } from '../src/model'

it('splits multi-plugin directives and broad repairs without a second approval for the same target', () => {
  const parsed = parse(
    'Set up Godot and Blender for this project, repair any broken integrations and verify they work.',
  )
  expect(parsed?.issue).toBeUndefined()
  expect(parsed?.jobs.slice(0, 2)).toEqual([
    { plugin: 'godot', action: 'setup' },
    { plugin: 'blender', action: 'setup' },
  ])
  expect(parsed?.jobs.slice(2).every((j) => j.broad && j.action === 'repair')).toBe(true)
  expect(parsed?.jobs.map((j) => j.plugin)).toEqual([
    'godot',
    'blender',
    'studio',
    'roblox',
    'rojo',
    'open-cloud',
    'files',
    'local.inventory',
    'local.portable',
    'extension',
    'connector',
    'mcp',
  ])
})

it.each([
  ['Can you configure Roblox Studio, Rojo and Open Cloud?', 'configure', ['roblox', 'rojo', 'open-cloud']],
  [
    'Please enable Asset inventory and Portable filenames for this project',
    'enable',
    ['local.inventory', 'local.portable'],
  ],
  ['Verify Game Wiki, Game Studio, ElevenLabs and Meshy', 'verify', ['wiki', 'studio', 'voice', 'mesh']],
  ['Set up and verify the Blender add-on.', 'setup', ['blender']],
  ['Repair all broken creative plugins', 'repair', ['godot', 'blender', 'studio']],
  ['Enable the output checklist', 'enable', ['files']],
  ['Set up the project adapter and connector.', 'setup', ['extension', 'connector']],
  ['Please get Godot working!', 'setup', ['godot']],
  ['Turn off the Roblox Studio plugin', 'disable', ['roblox']],
  ['Fix the Blender plug-in without making any changes', 'verify', ['blender']],
  ['Verify the status of the offline MCP extensions', 'verify', ['mcp']],
] as const)('recognizes %s', (text, action, keys) => {
  const request = parse(text)
  expect(request?.jobs.map((j) => j.plugin)).toEqual(keys)
  expect(request?.jobs.every((j) => j.action === action)).toBe(true)
})

it.each([
  'How do I set up Godot?',
  'Are the Blender and Godot plugins connected?',
  'Can you use Roblox Studio?',
  'What tools are installed?',
  'Inspect the Godot camera code',
  'Check the Blender scene for performance regressions.',
  'Fix my Roblox game',
  'Set up a Godot project',
  'Set up a new scene in Godot',
  'Create a game in Godot and set up a shop.',
  'Write a setup wizard for Blender.',
  'Verify the project builds before changing the plugin.',
  'Configure the server script to use a different camera in Roblox.',
  'Edit a file called Godot.luau',
  'Disable opening a new window on app startup.',
  'Review my project, including my Blender assets.',
])('keeps ordinary questions and project tasks on their existing path: %s', (text) => {
  expect(parse(text)).toBeUndefined()
})

it('stops ambiguous exclusions and conflicting lifecycle directions', () => {
  for (const text of [
    'Enable and disable Blender',
    'Enable all plugins except Blender',
    'Repair Godot but not Blender',
  ]) {
    expect(parse(text)?.issue, text).toBe('conflict')
  }
})
it('never forwards potentially private values or resolves private aliases without explicit scope', () => {
  for (const payload of ['my API key is EXAMPLE', 'token=EXAMPLE', 'password EXAMPLE']) {
    const result = parse('Configure Open Cloud using ' + payload)
    expect(result?.issue).toBe('sensitive')
    expect(result?.destination).toBe('roblox-cloud')
    expect(JSON.stringify(result)).not.toContain('EXAMPLE')
  }
  const profile: Project = {
    id: 'fixture',
    name: 'Fixture',
    root: 'fixture',
    permission: 3,
    trusted: true,
    personal: false,
    extensionMatch: true,
    extensionDigest: 'fixture',
    plugins: { extension: true },
    provider: {
      name: 'Example Bridge',
      digest: 'fixture',
      connector: { name: 'Workshop Link', origin: 'fixture' },
    },
  }
  expect(parse('Configure Example Bridge', profile)?.jobs).toEqual([
    { plugin: 'extension', action: 'configure' },
  ])
  expect(parse('Verify Workshop Link', profile)?.jobs).toEqual([{ plugin: 'connector', action: 'verify' }])
  for (const key of [
    { trusted: false },
    { personal: true },
    { extensionDigest: 'changed' },
    { plugins: {} },
    { extensionMatch: false },
  ]) {
    expect(parse('Configure Example Bridge', { ...profile, ...key })).toBeUndefined()
  }
})
it('uses only exact installed names for MCP and blocks unresolved names', () => {
  const packages = [{ id: 'sample_1', name: 'Example Notes' }]
  for (const portable of [true, false]) {
    expect(parse('Enable the Example Notes plugin', undefined, portable)?.issue).toBe('inventory')
    expect(parse('Enable the Example Notes plugin', undefined, portable, packages)?.jobs).toEqual([
      { plugin: 'mcp', action: 'enable', packageId: 'sample_1' },
    ])
    expect(parse('Enable another plugin', undefined, portable, packages)?.issue).toBe('unclear')
    expect(parse('Enable Example Notes Plus extension', undefined, portable, packages)?.issue).toBe('unclear')
    const duplicates = [...packages, { id: 'sample_2', name: 'Example Notes' }]
    expect(parse('Enable Example Notes plugin', undefined, portable, duplicates)).toEqual({
      jobs: [],
      issue: 'ambiguous',
      destination: portable ? 'tools' : 'plugins',
    })
  }
})
it('uses portable per-route holds and shared package repair', () => {
  expect(parse('Disable all creative tools', undefined, true)?.jobs).toHaveLength(6)
  expect(parse('Repair all creative tools', undefined, true)?.jobs).toHaveLength(3)
  expect(parse('Verify every plugin', undefined, true)?.jobs).toHaveLength(6)
})
it.each([false, true])('keeps each named account and editor repair once (portable=%s)', (portable) => {
  const repairs = (text: string) =>
    parse(text, undefined, portable)?.jobs.map(({ plugin, action }) => [plugin, action])
  expect(repairs('Repair ElevenLabs and Meshy')).toEqual([
    ['voice', 'repair'],
    ['mesh', 'repair'],
  ])
  expect(repairs('Repair Godot, Blender, Meshy and Voice Studio and repair Meshy')).toEqual([
    ['godot', 'repair'],
    ['blender', 'repair'],
    ['mesh', 'repair'],
    ['voice', 'repair'],
  ])
  expect(repairs('Repair all creative tools and repair ElevenLabs and Meshy')).toEqual([
    ['godot', 'repair'],
    ['blender', 'repair'],
    ['voice', 'repair'],
    ['mesh', 'repair'],
  ])
  expect(repairs('Repair all creative tools')).toEqual([
    ['godot', 'repair'],
    ['blender', 'repair'],
    ['studio', 'repair'],
  ])
})
it('keeps the Windows package hold shared across named repairs', () => {
  expect(parse('Disable ElevenLabs and repair Meshy')?.issue).toBe('conflict')
  expect(parse('Enable ElevenLabs and Meshy')?.jobs).toEqual([{ plugin: 'voice', action: 'enable' }])
})
it.each([false, true])('keeps browser accounts separate from local package actions (portable=%s)', (portable) => {
  for (const [text, plugin, action] of [
    ['Sign in to Suno', 'suno', 'configure'],
    ['How do I log into Eleven Labs?', 'voice', 'configure'],
    ['Please sign me in to my Meshy account', 'mesh', 'configure'],
    ['Verify Suno sign-in offline', 'suno', 'verify'],
    ['Connect Suno via my browser', 'suno', 'configure'],
    ['Repair my ElevenLabs login', 'voice', 'repair'],
    ['Disconnect my Meshy session', 'mesh', 'configure'],
    ['Disable the ElevenLabs account', 'voice', 'configure'],
    ['Show my Suno library', 'suno', 'verify'],
    ['What is my Meshy balance?', 'mesh', 'verify'],
    ['Check my recent tasks from Meshy', 'mesh', 'verify'],
    ['List my ElevenLabs voices', 'voice', 'verify'],
  ]) {
    expect(parse(text, undefined, portable)?.jobs, text).toEqual([{ plugin, action }])
  }
  const named = parse('Repair Suno, ElevenLabs and Meshy', undefined, portable)
  expect(named?.jobs.map((j) => j.plugin)).toEqual(['suno', 'voice', 'mesh'])
  expect(parse('Enable all plugins', undefined, portable)?.jobs.some((j) => j.plugin === 'suno')).toBe(false)
  expect(parse('Sign in to Suno and run this job', undefined, portable)?.issue).toBe('unclear')
  expect(parse('Configure a Meshy model for game use', undefined, portable)).toBeUndefined()
  expect(parse('Check the spelling of these Suno lyrics', undefined, portable)).toBeUndefined()
  for (const [provider, target] of [['Suno', 'suno'], ['Eleven Labs', 'elevenlabs'], ['Meshy', 'meshy']]) {
    const ignored = parse('Sign in to ' + provider + ' using password EXAMPLE', undefined, portable)
    expect(ignored).toEqual({ jobs: [], issue: 'sensitive', destination: 'creative-' + target })
  }
})
it('keeps named checks independent from group repairs and routes account recovery locally', () => {
  for (const portable of [true, false]) {
    const rows = parse('Repair all creative tools and verify Meshy', undefined, portable)?.jobs
    expect(rows?.find((job) => job.plugin === 'mesh')?.action).toBe('verify')
    expect(rows?.filter((job) => job.action === 'repair').map((job) => job.plugin)).toEqual([
      'godot',
      'blender',
      'studio',
    ])
    expect(parse('Repair my Meshy sign-in', undefined, portable)?.jobs).toEqual([
      { plugin: 'mesh', action: 'repair' },
    ])
    expect(parse('Verify the ElevenLabs account offline', undefined, portable)?.readOnly).toBe(true)
  }
  expect(parse('Verify Open Cloud account')?.jobs).toEqual([{ plugin: 'open-cloud', action: 'verify' }])
  expect(parse('Verify the offline MCP extensions')?.readOnly).toBe(false)
  expect(parse('Check the Blender account')).toBeUndefined()
  for (const prefix of ['msy_', 'sk_']) {
    const outcome = parse('Configure Meshy using ' + prefix + 'syntheticfixture')
    expect(outcome?.issue).toBe('sensitive')
    expect(JSON.stringify(outcome)).not.toContain('syntheticfixture')
  }
})
it('preserves explicit subjects alongside broad status checks and never downgrades approved work to a check', () => {
  const rows = parse('Set up Godot and verify all plugins')?.jobs
  expect(rows?.find((job) => job.plugin === 'godot')?.action).toBe('setup')
  expect(rows?.find((job) => job.plugin === 'blender')?.action).toBe('verify')
  expect(parse('Verify only Rojo sync')?.jobs).toEqual([{ plugin: 'rojo', action: 'verify' }])
  expect(parse('Verify that the Blender addon works.')?.jobs).toEqual([
    { plugin: 'blender', action: 'verify' },
  ])
})
