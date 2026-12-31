import { useState, useId } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ChevronRight } from 'lucide-react'

type Profile = {
  configured: boolean
  project: string
  allowPrivate: boolean
  model: string
  modelSha256: string
  engineSha256: string
  verified: boolean
  reason: string
  probe?: { matched: boolean; checkedAt: number }
}
type Operation = 'configure' | 'check' | 'disable' | 'probe'

export function ProviderLocalModel({
  project,
  refresh,
}: {
  project?: string
  refresh: () => Promise<void>
}) {
  const id = useId()
  const [open, toggle] = useState(false)
  const [busy, wait] = useState(false)
  const [account, set] = useState<Profile>()
  const [action, choose] = useState<Operation>()
  const [consent, approve] = useState(false)
  const [allowPrivate, allow] = useState(false)
  const [error, fail] = useState(false)
  function start(op?: Operation) {
    fail(false)
    approve(false)
    allow(false)
    choose(op)
  }
  async function run(op: 'local' | Operation) {
    if (busy || (op !== 'local' && !consent) || (op === 'configure' && !project)) return
    if (op === 'probe' && (!project || !account?.configured || account.project !== project)) return
    wait(true)
    fail(false)
    approve(false)
    if (account?.probe) set({ ...account, probe: undefined })
    try {
      const request =
        op === 'local'
          ? { op }
          : op === 'configure'
            ? { op, project, allowPrivate, consent: true }
            : op === 'probe'
              ? { op, project, consent: true }
              : { op, consent: true }
      const result = await invoke<Profile>('local_model', { request })
      if (
        op === 'probe' &&
        (!result.verified ||
          result.project !== project ||
          typeof result.probe?.matched !== 'boolean' ||
          !Number.isSafeInteger(result.probe.checkedAt))
      )
        throw new Error('No matching runtime receipt.')
      set(result)
      start()
      if (op !== 'local' && op !== 'probe') await refresh()
    } catch {
      fail(true)
    } finally {
      wait(false)
    }
  }
  function reveal() {
    start()
    set(undefined)
    toggle(!open)
    if (!open) void run('local')
  }
  const configured = account?.configured
  const here = account?.project === project
  return (
    <div className="pr-direct">
      <button
        type="button"
        onClick={reveal}
        disabled={busy}
        aria-expanded={open}
        aria-controls={id}
      >
        <ChevronRight />
        Local GGUF model
      </button>
      <div id={id} hidden={!open}>
        {open && (
          <>
            <small>
              Offline text only · One approved project on this device. Every model call needs your
              approval. No automatic downloads.
            </small>
            {account && (
              <>
                <strong>
                  {configured ? account.model || 'Configured model' : 'No local model configured'}
                </strong>
                {configured && (
                  <>
                    <small>
                      Approved for {here ? 'this project' : account.project} · Private context{' '}
                      {account.allowPrivate ? 'allowed by this profile' : 'blocked'}
                    </small>
                    <small className={account.verified ? 'pr-ready' : 'pr-warn'}>
                      {account.verified ? 'Configuration verified' : 'Configuration unverified'}.
                      This status covers files only. Model output requires separate verification.
                    </small>
                    {account.probe && (
                      <small
                        role="status"
                        className={account.probe.matched ? 'pr-ready' : 'pr-warn'}
                      >
                        {account.probe.matched
                          ? 'Isolated runtime returned the expected marker.'
                          : 'The runtime returned text but missed the expected marker. Check model compatibility.'}{' '}
                        {new Date(account.probe.checkedAt).toLocaleString()} · No routing
                        permissions changed.
                      </small>
                    )}
                    <details>
                      <summary>SHA-256 fingerprints</summary>
                      <dl>
                        <dt>Engine</dt>
                        <dd>{account.engineSha256}</dd>
                        <dt>Model</dt>
                        <dd>{account.modelSha256}</dd>
                      </dl>
                    </details>
                  </>
                )}
                {account.reason && <small>{account.reason}</small>}
                {action ? (
                  <fieldset className="pr-editor pr-box" disabled={busy}>
                    {action === 'probe' && (
                      <small>
                        Run the saved engine once in isolation. The fixed prompt asks for READY. Up
                        to 16 output tokens on CPU. No chat, project content or online services.
                        Only the match result and time appear here.
                      </small>
                    )}
                    {action === 'configure' && (
                      <>
                        <small>
                          Choose a trusted standalone CPU llama-completion executable and one GGUF
                          file up to 8 GiB in the native dialogs. Review both before approving. This
                          replaces any previous project configuration.
                        </small>
                        <small>Current project · {project}</small>
                        <label className="pr-toggle">
                          <input
                            type="checkbox"
                            checked={allowPrivate}
                            onChange={(e) => allow(e.target.checked)}
                          />
                          Allow private text if provider policy also permits it
                        </label>
                      </>
                    )}
                    <label className="pr-toggle">
                      <input
                        type="checkbox"
                        checked={consent}
                        onChange={(e) => approve(e.target.checked)}
                      />
                      {action === 'configure'
                        ? 'Approve setup for this project'
                        : action === 'check'
                          ? 'Check files on disk without running the model'
                          : action === 'probe'
                            ? 'Approve one offline runtime test'
                            : 'Forget this device configuration and keep both files'}
                    </label>
                    <div className="pr-row">
                      <button type="button" onClick={() => start()}>
                        Cancel
                      </button>
                      <button
                        type="button"
                        className="primary"
                        disabled={!consent}
                        onClick={() => run(action)}
                      >
                        {action === 'configure'
                          ? 'Choose files'
                          : action === 'check'
                            ? 'Verify files'
                            : action === 'probe'
                              ? 'Run offline test'
                              : 'Forget configuration'}
                      </button>
                    </div>
                  </fieldset>
                ) : (
                  <div className="pr-row">
                    <button type="button" disabled={!project} onClick={() => start('configure')}>
                      {configured ? 'Replace local model' : 'Set up local model'}
                    </button>
                    {configured && (
                      <>
                        <button type="button" onClick={() => start('check')}>
                          Check configuration
                        </button>
                        {here && (
                          <button type="button" onClick={() => start('probe')}>
                            Test offline runtime
                          </button>
                        )}
                        <button type="button" onClick={() => start('disable')}>
                          Disable local model
                        </button>
                      </>
                    )}
                  </div>
                )}
                {!project && <small>Choose a project to set up a model.</small>}
              </>
            )}
            {busy && (
              <small role="status">
                {action === 'probe'
                  ? 'Checking the isolated runtime…'
                  : 'Waiting for local model settings…'}
              </small>
            )}
            {error && (
              <small role="alert" className="pr-warn">
                {action === 'probe'
                  ? 'Test cancelled or unavailable. Verify the saved files and check isolation support before retrying.'
                  : 'Local model settings unavailable or cancelled. Reopen this section to check the saved configuration.'}
              </small>
            )}
          </>
        )}
      </div>
    </div>
  )
}
