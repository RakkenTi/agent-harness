import { useMemo, useState } from 'react'
import type { Model } from './session'

type Property = { key: string; kind: string; value: string; choices?: string[]; locked?: boolean }
type Track = {
  id: string
  name: string
  length: number
  time: number
  speed: number
  playing: boolean
}
export type ObjectView = {
  path: string[]
  class: string
  properties: Property[]
  script: boolean
  tracks?: Track[]
}
type Fields = Record<string, unknown>
type Review = (edit: Fields) => void
const formats: Record<string, string> = {
  UDim2: 'X scale, X pixels, Y scale, Y pixels',
  UDim: 'Scale, pixels',
  Vector3: 'X, Y, Z',
  Vector2: 'X, Y',
  Color3: 'Red, green, blue from 0 to 1',
  CFrame: 'X, Y, Z, then pitch, yaw, roll in degrees',
  NumberRange: 'Minimum, maximum',
  BasePart: 'Explorer path as an array of names',
  Attachment: 'Attachment path as an array of names',
  asset: 'rbxassetid:// followed by the numeric ID',
}
const types = [
  [
    'World',
    'Folder',
    'Model',
    'Part',
    'WedgePart',
    'TrussPart',
    'SpawnLocation',
    'Attachment',
    'Decal',
    'Texture',
    'Sound',
  ],
  ['Scripts', 'ModuleScript', 'Script', 'LocalScript'],
  [
    'Light and effects',
    'PointLight',
    'SurfaceLight',
    'SpotLight',
    'Atmosphere',
    'BloomEffect',
    'DepthOfFieldEffect',
    'ColorCorrectionEffect',
    'SunRaysEffect',
    'BlurEffect',
    'Beam',
    'Trail',
    'ParticleEmitter',
    'Fire',
    'Smoke',
    'Sparkles',
  ],
  [
    'Interface',
    'ScreenGui',
    'SurfaceGui',
    'BillboardGui',
    'Frame',
    'TextLabel',
    'TextButton',
    'ImageLabel',
    'ImageButton',
    'ScrollingFrame',
    'ViewportFrame',
    'UIAspectRatioConstraint',
    'UISizeConstraint',
    'UITextSizeConstraint',
    'UIListLayout',
    'UIGridLayout',
    'UIPadding',
    'UICorner',
    'UIStroke',
    'UIScale',
  ],
  [
    'Rig and animation',
    'AnimationController',
    'Animator',
    'Animation',
    'Motor6D',
    'Bone',
    'WeldConstraint',
    'KeyframeSequence',
    'Keyframe',
    'Pose',
    'KeyframeMarker',
  ],
]
const materials = [
  'Rock',
  'Grass',
  'Ground',
  'Mud',
  'LeafyGrass',
  'Snow',
  'Water',
  'Sand',
  'Sandstone',
  'Slate',
  'Glacier',
  'Basalt',
  'Concrete',
  'Salt',
  'Ice',
]

function PropertyEditor({
  item,
  review,
  readOnly,
}: {
  item: Property
  review: Review
  readOnly: boolean
}) {
  const [value, set] = useState(item.value)
  const options = item.kind === 'boolean' ? ['true', 'false'] : item.choices
  const locked = item.locked || readOnly
  return (
    <div className="rb-property">
      <label>
        <span>{item.key}</span>
        {options?.length ? (
          <select disabled={locked} value={value} onChange={(e) => set(e.target.value)}>
            {options.map((v) => (
              <option key={v}>{v}</option>
            ))}
          </select>
        ) : (
          <input readOnly={locked} value={value} onChange={(e) => set(e.target.value)} />
        )}
        {formats[item.kind] && <small>{formats[item.kind]}</small>}
      </label>
      {!locked && (
        <button
          disabled={value === item.value}
          aria-label={'Review ' + item.key}
          onClick={() => review({ kind: 'set', key: item.key, value, expected: item.value })}
        >
          Review
        </button>
      )}
    </div>
  )
}

const devices = [
  ['Phone', 390, 844],
  ['Tablet', 1024, 768],
  ['Desktop', 1920, 1080],
] as const
function LayoutPreview({ values }: { values: Property[] }) {
  const pair = (k: string) =>
    values
      .find((v) => v.key === k)
      ?.value.split(',')
      .map(Number) ?? []
  const size = pair('Size'),
    pos = pair('Position'),
    anchor = pair('AnchorPoint')
  if (size.length !== 4 || pos.length !== 4 || anchor.length !== 2) return null
  return (
    <details className="rb-preview">
      <summary>Phone, tablet and desktop layout</summary>
      <div className="rb-device-set">
        {devices.map(([name, w, h]) => {
          const width = size[0] * w + size[1],
            height = size[2] * h + size[3]
          const x = pos[0] * w + pos[1] - anchor[0] * width,
            y = pos[2] * h + pos[3] - anchor[1] * height
          const clipped = x < 0 || y < 0 || x + width > w || y + height > h
          return (
            <div key={name}>
              <svg role="img" aria-label={name + ' position'} viewBox={'0 0 ' + w + ' ' + h}>
                <rect x={0} y={0} width={w} height={h} fill="var(--nav)" />
                <rect
                  x={x}
                  y={y}
                  width={Math.max(width, 0)}
                  height={Math.max(height, 0)}
                  fill={clipped ? '#eca989' : 'var(--sky)'}
                />
              </svg>
              <strong>{name}</strong>
              <small>
                {Math.round(width)} × {Math.round(height)} px {clipped ? '· clipped' : ''}
              </small>
            </div>
          )
        })}
      </div>
      <small>
        Projection of the current size, anchor and position inside a full-screen parent. Check
        nested layouts, safe areas and constraints in Studio’s Device Emulator.
      </small>
    </details>
  )
}

function Create({ review }: { review: Review }) {
  const [childClass, choose] = useState('Folder')
  const [name, set] = useState('')
  return (
    <details>
      <summary>Add a child object</summary>
      <div className="rb-grid">
        <label>
          Class
          <select value={childClass} onChange={(e) => choose(e.target.value)}>
            {types.map(([group, ...items]) => (
              <optgroup key={group} label={group}>
                {items.map((t) => (
                  <option key={t}>{t}</option>
                ))}
              </optgroup>
            ))}
          </select>
        </label>
        <label>
          Unique name
          <input
            value={name}
            maxLength={120}
            onChange={(e) => set(e.target.value)}
            placeholder={childClass}
          />
        </label>
      </div>
      <div className="rb-actions">
        <button
          disabled={!name.trim()}
          onClick={() => review({ kind: 'create', childClass, name })}
        >
          Review new {childClass}
        </button>
        <small>Parts start anchored. New scripts start disabled.</small>
      </div>
    </details>
  )
}
function Terrain({ review }: { review: Review }) {
  const [material, set] = useState('Grass')
  const [size, shape] = useState('12, 4, 12')
  const [position, center] = useState('0, 2, 0')
  return (
    <details>
      <summary>Fill empty terrain</summary>
      <div className="rb-grid">
        <label>
          Material
          <select value={material} onChange={(e) => set(e.target.value)}>
            {materials.map((v) => (
              <option key={v}>{v}</option>
            ))}
          </select>
        </label>
        <label>
          Center in studs
          <input value={position} onChange={(e) => center(e.target.value)} />
        </label>
        <label>
          Size in studs
          <input value={size} onChange={(e) => shape(e.target.value)} />
        </label>
      </div>
      <small>Use multiples of 4 up to 64 studs per side. Occupied regions stay untouched.</small>
      <div className="rb-actions">
        <button onClick={() => review({ kind: 'terrain', material, size, position })}>
          Review terrain
        </button>
      </div>
    </details>
  )
}
function Animator({ tracks, animate }: { tracks: Track[]; animate: (r: Fields) => void }) {
  const [asset, ref] = useState('')
  const [sequence, sequencePath] = useState('')
  const [speed, pace] = useState('1')
  const [loop, repeat] = useState(false)
  const [time, seek] = useState('0')
  return (
    <div className="rb-section">
      <h4>Animation tracks</h4>
      <div className="rb-grid">
        <label>
          Animation ID
          <input
            value={asset}
            disabled={!!sequence}
            placeholder="Numeric ID"
            inputMode="numeric"
            onChange={(e) => ref(e.target.value)}
          />
        </label>
        <label>
          Or local keyframe sequence
          <input
            value={sequence}
            placeholder="Workspace/Rig/Idle"
            onChange={(e) => sequencePath(e.target.value)}
          />
        </label>
        <label>
          Speed
          <input
            type="number"
            step="0.1"
            min="0"
            max="4"
            value={speed}
            onChange={(e) => pace(e.target.value)}
          />
        </label>
        <label>
          Time in seconds
          <input
            type="number"
            step="0.05"
            min="0"
            value={time}
            onChange={(e) => seek(e.target.value)}
          />
        </label>
      </div>
      <div className="rb-actions">
        <label>
          <input type="checkbox" checked={loop} onChange={(e) => repeat(e.target.checked)} /> Loop
        </label>
        <button
          disabled={!sequence && !/^[1-9]\d*$/.test(asset)}
          onClick={() =>
            animate({
              action: 'load',
              ...(sequence
                ? { sequence: sequence.split('/') }
                : { asset: 'rbxassetid://' + asset }),
              speed: Number(speed),
              loop,
            })
          }
        >
          Play track
        </button>
      </div>
      {tracks.map(({ name, id, length, time: at }, i) => (
        <div className="rb-track" key={i}>
          <b>{name}</b>{' '}
          <small>
            {id} · {at.toFixed(2)} of {length.toFixed(2)} s
          </small>
          <div className="rb-actions">
            <button onClick={() => animate({ action: 'speed', id, speed: 0 })}>Pause</button>
            <button onClick={() => animate({ action: 'speed', id, speed: Number(speed) })}>
              Set speed
            </button>
            <button onClick={() => animate({ action: 'seek', id, time: Number(time) })}>
              Go to time
            </button>
            <button onClick={() => animate({ action: 'stop', id })}>Stop</button>
          </div>
        </div>
      ))}
    </div>
  )
}

export function Properties({
  object,
  model,
  review,
  animate,
}: {
  object: ObjectView
  model: Model
  review: Review
  animate: (input: Fields) => void
}) {
  const [filter, search] = useState('')
  const [folder, move] = useState('')
  const items = useMemo(() => (Array.isArray(object.properties) ? object.properties : []), [object])
  const editable = model === 'Edit'
  return (
    <div className="rb-section">
      {editable && <Create review={review} />}
      {editable && object.class === 'Terrain' && <Terrain review={review} />}
      {editable &&
        ['Animation', 'Sound', 'Decal', 'Texture', 'SpecialMesh', 'ImageLabel'].includes(
          object.class,
        ) && (
          <details>
            <summary>Organize asset</summary>
            <label>
              Empty destination slot in a storage folder
              <input
                placeholder="ReplicatedStorage/Effects"
                value={folder}
                onChange={(e) => move(e.target.value)}
              />
            </label>
            <button
              disabled={!folder}
              onClick={() => review({ kind: 'organize', destination: folder.split('/') })}
            >
              Review move
            </button>
          </details>
        )}
      {object.class === 'Animator' &&
        (editable ? (
          <p className="rb-note">Select this Animator during Play to load, seek and stop tracks.</p>
        ) : (
          <Animator tracks={Array.isArray(object.tracks) ? object.tracks : []} animate={animate} />
        ))}
      <LayoutPreview values={items} />
      {!!items.length && (
        <div className="rb-props">
          <input
            type="search"
            aria-label="Find a property"
            placeholder="Find a property"
            value={filter}
            onChange={(e) => search(e.target.value)}
          />
          {items
            .filter((v) => v.key.toLowerCase().includes(filter.toLowerCase()))
            .map((item) => (
              <PropertyEditor
                key={item.key + ':' + item.value}
                item={item}
                review={review}
                readOnly={!editable}
              />
            ))}
        </div>
      )}
    </div>
  )
}
