import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { Project } from '../model'
import type { CompanionStatus } from '../CompanionRecovery'
import type { RobloxCall } from './api'
import {
  cueInput,
  emptyPage,
  kinds,
  matchFile,
  modelBrief,
  parseReview,
  routes,
  wikiInput,
} from './creative'
import type { ArtReview, Cue, Page, Route, Stat } from './creative'
import './creative.css'

type Props = { project: Project; call: RobloxCall; insert: (text: string) => void }
const steps = ['3D asset', 'Dialogue & SFX', 'Game Wiki', 'Media review'] as const
type Step = (typeof steps)[number]

export function CreativePanel(props: Props) {
  const { project } = props
  if (
    project.kind !== 'Roblox' ||
    !project.trusted ||
    project.personal ||
    project.plugins?.roblox === false
  )
    return <p className="rb-note">Choose an enabled, trusted Roblox project to prepare assets.</p>
  return <CreativeWorkspace key={JSON.stringify([project.id, project.permission])} {...props} />
}

function CreativeWorkspace({ call, insert }: Props) {
  const [step, setStep] = useState<Step>('3D asset')
  const [page, setPage] = useState<Page>(emptyPage)
  const [stats, setStats] = useState<Stat[]>([])
  const [cues, setCues] = useState<Cue[]>([{ kind: 'line', speaker: '', text: '' }])
  const [kits, setKits] = useState<CompanionStatus>()
  const [inspection, setInspection] = useState('Checking creative tools…')
  const [report, setReport] = useState<ArtReview>()
  const [matches, setMatches] = useState<string[]>([])
  const [feedback, setFeedback] = useState('')
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState('')
  const [notice, setNotice] = useState('')
  const locked = useRef(false)
  const current = useRef(false)
  const ticket = useRef(0)

  async function inspect() {
    const id = ++ticket.current
    setKits(undefined)
    setInspection('Checking creative tools…')
    try {
      const status = await invoke<CompanionStatus>('manage_companions', { action: 'inspect' })
      if (!current.current || ticket.current !== id) return
      const ready = status?.workspace === 'ready' && status?.tools === 'ready' && status.disabled === false
      setKits(ready ? status : undefined)
      setInspection(
        !ready
          ? 'Check or enable Creative tools in Settings → Plugins.'
          : status.runtime === true
            ? ''
            : 'Browser tools are available. Check the desktop helper in Settings → Plugins.',
      )
    } catch {
      if (current.current && ticket.current === id)
        setInspection('Could not check Creative tools. Review Settings → Plugins.')
    }
  }
  useEffect(() => {
    current.current = true
    void inspect()
    return () => {
      current.current = false
      ticket.current++
    }
  }, [])

  function clear() {
    setNotice('')
    setProblem('')
  }
  function change(fields: Partial<Page>) {
    clear()
    setPage((p) => ({ ...p, ...fields }))
  }
  async function run(action: () => Promise<void>) {
    if (locked.current || !current.current) return
    locked.current = true
    setBusy(true)
    clear()
    try {
      await action()
    } catch (e) {
      if (current.current) setProblem(e instanceof Error ? e.message : String(e))
    } finally {
      locked.current = false
      if (current.current) setBusy(false)
    }
  }
  function tool(route: Route) {
    const [command, target, label] = routes[route]
    const allowed = !!kits && (command === 'open_workspace' || kits.runtime === true)
    return (
      <button
        type="button"
        disabled={busy || !allowed}
        onClick={() => {
          if (allowed)
            void run(async () => {
              await invoke(command, { inspect: false, target })
            })
        }}
      >
        {label}
      </button>
    )
  }
  function save(op: 'saveBlenderPrep' | 'saveCreativeWiki' | 'saveCreativeCues') {
    void run(async () => {
      const result =
        op === 'saveBlenderPrep'
          ? await call<{ saved: boolean }>(op)
          : await call<{ saved: boolean }>(
              op,
              op === 'saveCreativeWiki' ? wikiInput(page, stats) : cueInput(cues),
            )
      if (!current.current) return
      if (typeof result?.saved !== 'boolean')
        throw Error('Could not confirm the save. Check the destination.')
      setNotice(
        !result.saved
          ? 'Save cancelled.'
          : op === 'saveBlenderPrep'
            ? 'Script saved. Review it in Blender before running it.'
            : op === 'saveCreativeWiki'
              ? 'Private draft saved. Choose Import snapshot in Game Wiki.'
              : 'Cue sheet saved. Assign speakers in Voice Studio, then choose Import TSV.',
      )
    })
  }

  function pick(files: File[], isReport: boolean) {
    if (!files.length) return
    void run(async () => {
      if (isReport) {
        const file = files[0]
        setReport(undefined)
        setMatches([])
        if (file.size > 8192) throw Error('Choose an asset-review.json up to 8 KiB.')
        const parsed = parseReview(await file.text())
        if (current.current) setReport(parsed)
      } else if (report) {
        setMatches([])
        if (files.length > 2) throw Error('Choose the FBX and OBJ from a single export.')
        const checked = new Set<string>()
        for (const file of files) {
          const name = await matchFile(file, report)
          if (checked.has(name)) throw Error('Choose at most one FBX and one OBJ.')
          checked.add(name)
        }
        if (current.current) setMatches(Array.from(checked))
      }
    })
  }

  function addFeedback() {
    void run(async () => {
      const notes = feedback.trim()
      if (!notes) throw Error('Add a review note for the draft.')
      const text = ['Roblox asset review' + (page.title.trim() ? ' · ' + page.title.trim() : '')]
      if (report) {
        text.push(
          'Blender report · ' +
            report.triangles.reduce((a, b) => a + b, 0) +
            ' triangles · ' +
            report.targetStuds +
            ' studs · ' +
            report.bones +
            ' bones',
        )
        if (matches.length) text.push('Matched local file · ' + matches.join(', '))
      }
      insert([...text, notes].join('\n'))
    })
  }

  const asset = step === '3D asset'
  const wiki = step === 'Game Wiki'
  const total = report?.triangles.reduce((a, b) => a + b, 0)
  return (
    <section className="rb-section rb-creative" aria-label="Art and media">
      <div className="rb-actions">
        <h3>Art &amp; media</h3>
        <button type="button" disabled={busy} onClick={() => void inspect()}>
          Check tools
        </button>
      </div>
      {inspection && <p className="rb-note">{inspection}</p>}
      <div role="group" aria-label="Creative task" className="rb-creative-steps">
        {steps.map((name) => (
          <button
            type="button"
            key={name}
            aria-pressed={step === name}
            disabled={busy}
            onClick={() => {
              clear()
              setStep(name)
            }}
          >
            {name}
          </button>
        ))}
      </div>
      <fieldset disabled={busy} className="rb-section">
        {(asset || wiki) && (
          <>
            <div className="rb-grid">
              <label>
                Asset title
                <input
                  value={page.title}
                  maxLength={140}
                  placeholder="Signal lantern"
                  onChange={(e) => change({ title: e.target.value })}
                />
              </label>
              <label>
                Type
                <select value={page.kind} onChange={(e) => change({ kind: e.target.value })}>
                  {kinds.map((kind) => (
                    <option key={kind}>{kind}</option>
                  ))}
                </select>
              </label>
            </div>
            <label>
              Description
              <textarea
                rows={2}
                maxLength={4000}
                value={page.text}
                placeholder="Describe its appearance and what it does in the game."
                onChange={(e) => change({ text: e.target.value })}
              />
            </label>
            <div className="rb-grid">
              <label>
                Longest side (studs)
                <input
                  inputMode="decimal"
                  maxLength={10}
                  value={page.studs}
                  onChange={(e) => change({ studs: e.target.value })}
                />
              </label>
              <label>
                Triangles per mesh
                <input
                  inputMode="numeric"
                  maxLength={5}
                  value={page.budget}
                  onChange={(e) => change({ budget: e.target.value })}
                />
              </label>
            </div>
          </>
        )}
        {asset && (
          <>
            <h4>Prepare in Blender</h4>
            <p>
              Save the script, review it in Blender’s Scripting workspace and run it. Select your meshes and
              optional armature in Object Mode. Open the viewport sidebar → Roblox and enter the targets
              above.
            </p>
            <div className="rb-actions">
              <button type="button" onClick={() => save('saveBlenderPrep')}>
                Save Blender script
              </button>
              {tool('blender')}
            </div>
            <p className="rb-note">
              The script works independently of the optional editor add-on. Check the selection and export a
              new ZIP. Extract it before media review. Test the FBX in a private place.
            </p>
            <details>
              <summary>Prototype or optimize a Meshy model</summary>
              <p>
                Use a local GLB or plan a geometry draft. Review the face target and credit limits in Meshy.
                Export a proposal only if you intend to review a purchase.
              </p>
              <div className="rb-actions">
                {tool('meshy')}
                {tool('mesh')}
              </div>
              <p>
                In Blender, simplify a duplicate and apply modifiers. Check the silhouette, UVs, weights and
                triangle count before exporting.
              </p>
            </details>
            <button type="button" onClick={() => void run(async () => insert(modelBrief(page)))}>
              Add model brief to draft
            </button>
          </>
        )}
        {step === 'Dialogue & SFX' && (
          <>
            <p>
              Queue one line per cue. Assign each speaker to a voice you can use before importing the TSV.
              You can attach local takes for review.
            </p>
            {cues.map((cue, i) => {
              const update = (next: Cue) => {
                clear()
                setCues(cues.map((c, j) => (i === j ? next : c)))
              }
              return (
                <div key={i} className="rb-creative-cue">
                  {cue.kind === 'line' ? (
                    <label>
                      Speaker {i + 1}
                      <input
                        value={cue.speaker}
                        maxLength={80}
                        onChange={(e) => update({ ...cue, speaker: e.target.value })}
                      />
                    </label>
                  ) : (
                    <label>
                      Seconds {i + 1}
                      <input
                        inputMode="decimal"
                        value={cue.duration}
                        maxLength={4}
                        onChange={(e) => update({ ...cue, duration: e.target.value })}
                      />
                    </label>
                  )}
                  <label>
                    {cue.kind === 'line' ? 'Dialogue' : 'Effect'} {i + 1}
                    <input
                      value={cue.text}
                      maxLength={cue.kind === 'line' ? 1000 : 450}
                      onChange={(e) => update({ ...cue, text: e.target.value })}
                    />
                  </label>
                  <button
                    type="button"
                    aria-label={'Remove cue ' + (i + 1)}
                    onClick={() => {
                      clear()
                      setCues(cues.filter((_, j) => i !== j))
                    }}
                  >
                    Remove
                  </button>
                </div>
              )
            })}
            <div className="rb-actions">
              <button
                type="button"
                disabled={cues.length >= 32}
                onClick={() => {
                  clear()
                  setCues([...cues, { kind: 'line', speaker: '', text: '' }])
                }}
              >
                Add dialogue
              </button>
              <button
                type="button"
                disabled={cues.length >= 32}
                onClick={() => {
                  clear()
                  setCues([...cues, { kind: 'sfx', duration: '1.5', text: '' }])
                }}
              >
                Add SFX
              </button>
              <button type="button" disabled={!cues.length} onClick={() => save('saveCreativeCues')}>
                Save cue sheet
              </button>
            </div>
            <p>
              In Voice Studio, choose Import TSV. For an optional take, export the current cue and review
              the estimate in ElevenLabs before approving any generation.
            </p>
            <div className="rb-actions">
              {tool('voice')}
              {tool('eleven')}
            </div>
          </>
        )}
        {wiki && (
          <>
            <div className="rb-grid">
              <label>
                Stable page ID
                <input
                  value={page.id}
                  maxLength={64}
                  placeholder="signal-lantern"
                  onChange={(e) => change({ id: e.target.value })}
                />
              </label>
              <label>
                Version
                <input
                  value={page.version}
                  maxLength={80}
                  onChange={(e) => change({ version: e.target.value })}
                />
              </label>
            </div>
            <h4>Balance values</h4>
            {stats.map((stat, i) => {
              const update = (fields: Partial<Stat>) => {
                clear()
                setStats(stats.map((s, j) => (i === j ? { ...s, ...fields } : s)))
              }
              return (
                <div className="rb-creative-cue" key={i}>
                  <label>
                    Stat {i + 1}
                    <input
                      maxLength={48}
                      value={stat.name}
                      placeholder="Cooldown seconds"
                      onChange={(e) => update({ name: e.target.value })}
                    />
                  </label>
                  <label>
                    Value {i + 1}
                    <input
                      inputMode="decimal"
                      maxLength={18}
                      value={stat.value}
                      onChange={(e) => update({ value: e.target.value })}
                    />
                  </label>
                  <button
                    type="button"
                    aria-label={'Remove stat ' + (i + 1)}
                    onClick={() => {
                      clear()
                      setStats(stats.filter((_, j) => i !== j))
                    }}
                  >
                    Remove
                  </button>
                </div>
              )
            })}
            <div className="rb-actions">
              <button
                type="button"
                disabled={stats.length >= 6}
                onClick={() => {
                  clear()
                  setStats([...stats, { name: '', value: '' }])
                }}
              >
                Add stat
              </button>
              <button type="button" onClick={() => save('saveCreativeWiki')}>
                Save private snapshot
              </button>
              {tool('wiki')}
            </div>
            <p className="rb-note">
              Import snapshot opens your private, unreleased page. Keep the page ID and change the version
              to compare balance changes in Patch history.
            </p>
          </>
        )}
        {step === 'Media review' && (
          <>
            <p>
              Extract the Blender ZIP. Load the report here, then check the exported FBX or OBJ against it.
              Keep the files local.
            </p>
            <label>
              Blender report
              <input
                type="file"
                accept=".json"
                onChange={(e) => {
                  pick(Array.from(e.target.files ?? []), true)
                  e.target.value = ''
                }}
              />
            </label>
            {report && (
              <>
                <div className="rb-creative-stats">
                  <span>
                    <strong>{total?.toLocaleString()}</strong> triangles
                  </span>
                  <span>
                    <strong>{report.targetStuds}</strong> studs
                  </span>
                  <span>
                    <strong>{report.bones}</strong> bones
                  </span>
                </div>
                <p className="rb-note">
                  {report.triangles.length} meshes · {report.vertices.toLocaleString()} vertices ·{' '}
                  {report.hasUV ? 'UV layers present' : 'Check missing UVs'}
                </p>
                <label>
                  Check exported files
                  <input
                    type="file"
                    multiple
                    accept=".fbx,.obj"
                    onChange={(e) => {
                      pick(Array.from(e.target.files ?? []), false)
                      e.target.value = ''
                    }}
                  />
                </label>
                <small>
                  {matches.length
                    ? 'Digest matched · ' + matches.join(', ')
                    : 'Report only. File identity unchecked.'}
                </small>
              </>
            )}
            <div className="rb-actions">{tool('studio')}</div>
            <p>
              Open review.obj in Mesh, or compare audio, video and images in Media. Export detailed feedback
              in Game Studio or add a note here.
            </p>
            <details>
              <summary>Use a Godot scene as reference</summary>
              <p>
                For an existing Godot prototype, export a scene report from the optional editor add-on.
                Open its JSON in Game Studio to inspect layout and scale before rebuilding in Roblox.
              </p>
              <div className="rb-actions">{tool('godot')}</div>
            </details>
            <label>
              Review note
              <textarea
                value={feedback}
                rows={3}
                maxLength={2000}
                placeholder="Describe the pose, frame, timestamp or change needed."
                onChange={(e) => {
                  clear()
                  setFeedback(e.target.value)
                }}
              />
            </label>
            <button type="button" disabled={!feedback.trim()} onClick={addFeedback}>
              Add review to draft
            </button>
          </>
        )}
      </fieldset>
      {problem && (
        <p className="rb-error" role="alert">
          {problem}
        </p>
      )}
      {notice && <p role="status">{notice}</p>}
      <p className="rb-note">
        Save your work before leaving this panel. Tools open separately. Provider requests and publishing
        require your approval.
      </p>
    </section>
  )
}
