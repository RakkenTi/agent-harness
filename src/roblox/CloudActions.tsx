import { useState } from 'react'
import { destinationValid, phrase, receiptText, token } from './cloud'
import type { Destination, Fixture, Job, Run } from './cloud'

export function CloudSetup({ release, run }: { release: boolean; run: Run }) {
  const [target, setTarget] = useState<Destination>({
    universeId: '',
    placeId: '',
    ownerId: '',
    group: false,
  })
  const [confirmed, setConfirmed] = useState(false)
  function edit(update: Partial<Destination>) {
    setConfirmed(false)
    setTarget((previous) => ({ ...previous, ...update }))
  }
  function idField(field: 'universeId' | 'placeId' | 'ownerId', label: string) {
    return (
      <label>
        {label}
        <input
          type="text"
          inputMode="numeric"
          autoComplete="off"
          maxLength={19}
          value={target[field]}
          onChange={(e) => edit({ [field]: e.target.value.trim() })}
        />
      </label>
    )
  }
  return (
    <div className="cloud-stack">
      <p className="rb-note">
        Use Creator Dashboard IDs. A Windows dialog will ask for the key after you approve this
        destination.
      </p>
      <div className="rb-grid">
        {idField('universeId', 'Universe ID')}
        {idField('placeId', 'Place ID')}
        <label>
          Experience owner
          <select
            value={target.group ? 'group' : 'user'}
            onChange={(e) => edit({ group: e.target.value === 'group' })}
          >
            <option value="user">User</option>
            <option value="group">Group</option>
          </select>
        </label>
        {idField('ownerId', target.group ? 'Group ID' : 'Owner user ID')}
      </div>
      <details>
        <summary>Choose key permissions</summary>
        <p className="rb-note">
          Create a dedicated API key for this experience. Restrict the resource, allowed IPs and
          expiry. Start with read access for the experience and place.
        </p>
        <ul>
          <li>
            To save an unpublished version, add <code>universe-places:write</code>.
          </li>
          <li>
            Only a user-owned key with <code>universe:publish</code> can publish.
          </li>
          {!release && (
            <>
              <li>Fixture inspection needs DataStore entry read access only.</li>
              <li>
                Use asset write access for PNG uploads and{' '}
                <code>universe-messaging-service:publish</code> for messages.
              </li>
            </>
          )}
        </ul>
        <p className="rb-note">
          Save the key only in the native dialog. Clear your clipboard afterward. Each destination
          has its own Windows Credential Manager entry.
        </p>
      </details>
      <label className="cloud-consent">
        <input
          type="checkbox"
          checked={confirmed}
          onChange={(e) => setConfirmed(e.target.checked)}
        />
        {release
          ? 'I can manage this public experience and will use a separate release key.'
          : 'I control this private development experience and use synthetic data.'}
      </label>
      <div className="rb-actions">
        <button
          type="button"
          className="primary"
          disabled={!confirmed || !destinationValid(target)}
          onClick={() => run('configure', { target })}
        >
          {release ? 'Review release setup…' : 'Review development setup…'}
        </button>
      </div>
    </div>
  )
}

export function CloudReceipt({ job, run }: { job: Job; run: Run }) {
  const status = job.receipt.status
  return (
    <div className="cloud-receipt">
      <strong>
        {
          {
            save: 'Place save',
            publish: 'Place publication',
            image: 'Image upload',
            message: 'Test message',
          }[job.kind]
        }
      </strong>
      <p role="status">{receiptText(job)}</p>
      <span className="rb-note">{new Date(job.started).toLocaleString()}</span>
      {job.operation && (
        <div className="rb-note">
          Operation <code>{job.operation}</code>
        </div>
      )}
      {job.digest && (
        <details>
          <summary>Reviewed file digest</summary>
          <code>SHA-256 {job.digest}</code>
        </details>
      )}
      {status === 'pending' && (
        <div className="rb-actions">
          <button type="button" className="primary" onClick={() => run('check')}>
            Check upload status…
          </button>
        </div>
      )}
      {(status === 'pending' || status === 'unknown') && (
        <details>
          <summary>Already checked Creator Dashboard?</summary>
          <p className="rb-note">
            Close tracking only after you confirm the outcome. The operation can still complete at
            Roblox. A new upload could duplicate it.
          </p>
          <button type="button" onClick={() => run('resolve')}>
            Close local tracking…
          </button>
        </details>
      )}
    </div>
  )
}

export function PlaceActions({
  target,
  run,
  saved,
  release,
}: {
  target: Destination
  run: Run
  saved?: Job | null
  release: boolean
}) {
  const [typed, setTyped] = useState('')
  const confirmation = phrase(target, saved)
  return (
    <div className="cloud-stack">
      <h4>Place versions</h4>
      <p className="rb-note">
        Choose a reviewed .rbxl or .rbxlx file inside this project, up to 20 MB. Saving creates an
        unpublished version.
      </p>
      <div className="rb-actions">
        <button type="button" onClick={() => run('save')}>
          Save unpublished version…
        </button>
      </div>
      {confirmation ? (
        <details className="cloud-publish">
          <summary>Publish the reviewed file</summary>
          <p>
            This uploads the same file as a new published version. Check for newer changes from
            collaborators first.{' '}
            {release
              ? 'Players on new servers may see it immediately.'
              : 'This updates the private development place only.'}
          </p>
          <p className="rb-note">
            Saved file · SHA-256 <code>{saved?.digest}</code>
          </p>
          <label>
            Type <code>{confirmation}</code> to continue
            <input
              type="text"
              autoComplete="off"
              spellCheck="false"
              value={typed}
              maxLength={64}
              onChange={(e) => setTyped(e.target.value)}
            />
          </label>
          <div className="rb-actions">
            <button
              type="button"
              disabled={typed !== confirmation}
              onClick={() => {
                setTyped('')
                run('publish', { confirmation: typed })
              }}
            >
              {release ? 'Review public publish…' : 'Review development publish…'}
            </button>
          </div>
        </details>
      ) : (
        <p className="rb-note">
          Publishing becomes available after Roblox confirms a save for this destination.
        </p>
      )}
    </div>
  )
}

export function CloudDevelopment({ run, fixture }: { run: Run; fixture?: Fixture }) {
  const [entry, setEntry] = useState('')
  const [name, setName] = useState('')
  const [topic, setTopic] = useState('')
  const [message, setMessage] = useState('')
  const size = new TextEncoder().encode(message).length
  return (
    <div className="cloud-tools">
      <details>
        <summary>Inspect a DataStore fixture</summary>
        <p className="rb-note">
          Read one synthetic entry in <code>AgentHarnessDev / fixtures</code>. The preview shows
          some field names, counters and flags. Entries associated with users are blocked.
        </p>
        <label>
          Fixture name after <code>test-</code>
          <input
            type="text"
            autoComplete="off"
            value={entry}
            maxLength={40}
            onChange={(e) => setEntry(e.target.value)}
          />
        </label>
        <div className="rb-actions">
          <button
            type="button"
            disabled={!token.test(entry)}
            onClick={() => run('inspect', { fixture: entry })}
          >
            Inspect fixture…
          </button>
        </div>
        {fixture && fixture.entry === 'test-' + entry && (
          <pre aria-label="Fixture preview">{JSON.stringify(fixture.preview, null, 2)}</pre>
        )}
      </details>
      <details>
        <summary>Upload a restricted image</summary>
        <p className="rb-note">
          Choose a PNG inside this project, up to 4096 × 4096 and 20 MB. The creator owns the new
          image. Uploads may use quota. The maximum upload fee is 0 Robux.
        </p>
        <label>
          Image name
          <input
            type="text"
            autoComplete="off"
            maxLength={50}
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <div className="rb-actions">
          <button
            type="button"
            disabled={!name.trim()}
            onClick={() => run('upload', { name: name.trim() })}
          >
            Choose PNG…
          </button>
        </div>
      </details>
      <details>
        <summary>Message development servers</summary>
        <p className="rb-note">
          All servers subscribed to this test topic can act on the message. Send only plain test
          announcements. Messages cannot be recalled.
        </p>
        <label>
          Topic after <code>AHDev-</code>
          <input
            type="text"
            autoComplete="off"
            maxLength={40}
            value={topic}
            onChange={(e) => setTopic(e.target.value)}
          />
        </label>
        <label>
          Test announcement
          <input
            type="text"
            autoComplete="off"
            value={message}
            maxLength={256}
            onChange={(e) => setMessage(e.target.value)}
          />
        </label>
        <div className="rb-actions">
          <button
            type="button"
            disabled={!token.test(topic) || !message.trim() || size > 256}
            onClick={() => run('message', { topic, message: message.trim() })}
          >
            Review test message…
          </button>
          <span className="rb-note">{size} / 256 bytes</span>
        </div>
      </details>
    </div>
  )
}
