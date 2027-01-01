import { createHash } from 'node:crypto'
import { describe, expect, it } from 'vitest'
import { cueInput, emptyPage, matchFile, modelBrief, parseReview, wikiInput } from '../src/roblox/creative'

const body = new TextEncoder().encode('Synthetic preview')
const digest = createHash('sha256').update(body).digest('hex')
const report = {
  format: 'roblox-art/1',
  targetStuds: 4,
  budget: 1200,
  scale: 0.56,
  triangles: [12, 24],
  vertices: 30,
  bones: 0,
  hasUV: true,
  sha256: { 'asset.fbx': 'a'.repeat(64), 'review.obj': digest },
}
const page = { ...emptyPage, id: 'harbor-light', title: 'Harbor light', text: 'Marks the mooring.' }

describe('local art handoff', () => {
  it('checks the selected file contents against the right member independent of the local name', async () => {
    const review = parseReview(JSON.stringify(report))
    const file = (name: string) => new File([body], name)
    await expect(matchFile(file('renamed.obj'), review)).resolves.toBe('review.obj')
    await expect(matchFile(file('renamed.fbx'), review)).rejects.toThrow(/differs/)
    await expect(matchFile(file('unexpected.json'), review)).rejects.toThrow(/Choose/)
    await expect(matchFile({ name: 'a.obj', size: 12 * 1024 * 1024 + 1 } as File, review)).rejects.toThrow(
      /Choose/,
    )
  })
  it('ignores no unexpected report fields and enforces finite positive budgets', () => {
    for (const patch of [
      { format: 'other' },
      { vertices: 0 },
      { triangles: [1400] },
      { triangles: [1.1] },
      { triangles: Array(65).fill(4) },
      { triangles: Array(10).fill(20000), budget: 20000 },
      { budget: 20001 },
      { bones: -1 },
      { hasUV: 1 },
      { scale: null },
      { targetStuds: 0 },
      { sha256: { ...report.sha256, extra: 'x' } },
      { sha256: {} },
      { path: '/other' },
    ])
      expect(() => parseReview(JSON.stringify({ ...report, ...patch }))).toThrow()
    expect(() => parseReview(' '.repeat(8193))).toThrow()
    expect(() => parseReview('{')).toThrow()
  })
  it('retains a stable wiki identity and rejects duplicate, unknown and out-of-range fields', () => {
    expect(wikiInput(page, [{ name: 'Charge percent', value: '12.5' }]).stats['Charge percent']).toBe(12.5)
    for (const fields of [
      { id: '../entry' },
      { version: 'unsafe tag' },
      { budget: '20001' },
      { studs: 'NaN' },
      { kind: '__proto__' },
    ])
      expect(() => wikiInput({ ...page, ...fields }, [])).toThrow()
    for (const stat of [
      { name: 'Target studs', value: '1' },
      { name: 'bad.name', value: '1' },
      { name: 'Power', value: '1e5' },
      { name: 'Power', value: '1000000001' },
    ])
      expect(() => wikiInput(page, [stat])).toThrow()
    expect(() => modelBrief({ ...page, budget: '4.5' })).toThrow()
  })
  it('limits cue duration, rejects formula prefixes and disallows embedded new lines', () => {
    for (const text of ['x\ty', 'x\ny', '+foo', '@test', '-140', '=anything', '\u202e'])
      expect(() => cueInput([{ kind: 'line', speaker: 'Guide', text }])).toThrow()
    for (const duration of ['0.4', '30.1', '1.25', '-2', '1e2'])
      expect(() => cueInput([{ kind: 'sfx', duration, text: 'Latch.' }])).toThrow()
    expect(cueInput([{ kind: 'sfx', duration: '0.5', text: 'Latch.' }]).cues[0]).toEqual({
      kind: 'sfx',
      tenths: 5,
      text: 'Latch.',
    })
  })
})
