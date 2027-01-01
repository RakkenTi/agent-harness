import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { errorText, type State } from './model'
import type { Context } from './App'
import { floating } from './Layout'
import type { DraftQueue } from './drafts'
import { QuitNotice, type QuitBlock } from './QuitNotice'
import { inspectable } from './verificationState'

// Only the live main renderer can acknowledge the last draft write. Keep
// unsaved form fields and uncommitted dialog edits out of the restart window.
export function useMaintenance(state: State, queue: DraftQueue, report: (value: string) => void) {
  const [ready, started] = useState(!!floating)
  const [retry, again] = useState(0)
  const [error, fail] = useState('')
  const [locked, freeze] = useState(false)
  const [hold, setHold] = useState<QuitBlock>()
  const watermark = useRef(state.seq)
  const current = state.updates?.[0]
  const ticket = useRef('')
  useEffect(() => {
    if (floating) return
    let alive = true,
      offered = ''
    // Remember edited controls, never their contents. Detached forms and
    // credentials must not be retained while waiting for a future restart.
    const unsaved = new WeakSet<HTMLElement>()
    const edited = () =>
      document.querySelector<HTMLElement>('[data-pending-review], [data-pending-board]') ??
      Array.from(document.querySelectorAll<HTMLElement>('input, textarea, [contenteditable]')).find(
        (field) => unsaved.has(field),
      )
    function holdOpen(reason: string) {
      const field = composing?.deref()?.isConnected ? composing.deref() : edited()
      setHold({ reason, field: field ? new WeakRef(field) : undefined })
      report(reason)
    }
    let composing: WeakRef<HTMLElement> | undefined
    const dialogs = () => Array.from(document.querySelectorAll<HTMLDialogElement>('dialog[open]'))
    let quitting = ''
    let elapsed: number | undefined
    let active: HTMLDialogElement[] = []
    function releaseQuit() {
      if (!quitting) return
      window.clearInterval(elapsed)
      document.body.inert = false
      for (const dialog of active) dialog.inert = false
      active = []
      quitting = ''
    }
    let hidden: HTMLDialogElement | null = null
    function changed(e: Event) {
      if (!(e.target instanceof HTMLElement)) return
      const field = e.target.closest<HTMLElement>('input, textarea, [contenteditable]')
      if (!field) return
      if (
        field.matches(
          '.composer > textarea[aria-label="Message"], .side-questions textarea[aria-label="Side question"], input[type=search], textarea[data-review-feedback], textarea[data-board-note], [data-board-edit] :is(input, textarea)',
        )
      )
        return
      if (
        field.matches('textarea, [contenteditable]:not([contenteditable=false])') ||
        (field instanceof HTMLInputElement &&
          [
            'text',
            'password',
            'url',
            'tel',
            'number',
            'email',
            'date',
            'time',
            'datetime-local',
          ].includes(field.type))
      )
        unsaved.add(field)
    }
    const begin = (e: CompositionEvent) => {
      if (e.target instanceof HTMLElement) composing = new WeakRef(e.target)
    }
    const end = (e: CompositionEvent) => {
      if (composing?.deref() === e.target) composing = undefined
    }
    function blocker() {
      if (composing?.deref()?.isConnected) return 'Finish entering text in the current field.'
      if (document.querySelector('[data-pending-review]'))
        return 'Open Unsent feedback in the chat header and send or discard the review first.'
      if (document.querySelector('[data-pending-board]'))
        return 'Open Unsaved board changes in the chat header and save or discard the edits first.'
      if (document.querySelector('[data-pending-script]'))
        return 'Return to Roblox Studio controls and save or discard the script draft first.'
      if (edited()) return 'Finish or close the edited form first.'
      if (document.querySelector('[aria-busy=true]'))
        return 'Wait for the current operation to finish.'
      return ''
    }
    function release() {
      if (alive) {
        document.body.inert = false
        freeze(false)
        offered = ''
        if (hidden?.isConnected && !hidden.open) hidden.showModal()
        hidden = null
      }
    }
    document.addEventListener('input', changed, true)
    document.addEventListener('compositionstart', begin, true)
    document.addEventListener('compositionend', end, true)
    const offer = listen<string>('maintenance-offer', ({ payload }) => {
      if (!alive) return
      const open = dialogs()
      const modal = open[0]
      const reason =
        blocker() ||
        (queue.size ? 'Wait for drafts and attachments to finish saving.' : '') ||
        (document.querySelector('[role=dialog][aria-modal=true]')
          ? 'Finish or close the open composer panel first.'
          : '') ||
        (open.length > 1 || (modal && !modal.querySelector('.app-updates'))
          ? 'Finish or close the open dialog first.'
          : '')
      const safe = !document.body.inert && !reason
      if (safe) {
        hidden = modal ?? null
        hidden?.close()
        document.body.inert = true
        freeze(true)
        offered = payload
      } else if (reason && !quitting && !offered) {
        report('Restart deferred. ' + reason)
      }
      void invoke('maintenance_reply', {
        ticket: payload,
        ready: !!safe,
      }).catch(() => {
        if (offered === payload) release()
      })
    })
    const done = listen<string>('maintenance-end', ({ payload }) => {
      if (offered === payload) release()
    })
    const progress = listen<string>('quit-progress', ({ payload }) => {
      if (alive) report(payload)
    })
    const blocked = listen<string>('quit-blocked', ({ payload }) => {
      if (alive) holdOpen(payload)
    })
    const cancelled = listen<string>('quit-cancelled', ({ payload }) => {
      if (alive && quitting === payload) {
        releaseQuit()
        holdOpen('Quit cancelled. Check your drafts before trying again.')
      }
    })
    const quit = listen<string>('prepare-quit', async ({ payload }) => {
      if (!alive) return
      const reason = blocker()
      if (offered || document.body.inert || reason) {
        holdOpen((reason || 'Wait for the restart to finish.') + ' Your workspace is still open.')
        await invoke('quit_reply', { ticket: payload, ready: false }).catch(() => {})
        return
      }
      setHold(undefined)
      quitting = payload
      const start = Date.now()
      elapsed = window.setInterval(() => {
        if (alive && quitting === payload)
          report(
            `Saving drafts before Quit · ${Math.floor((Date.now() - start) / 1000)}s elapsed. Keep the app open while saving.`,
          )
      }, 2000)
      // Native modal dialogs can escape an inert body. Freeze every layer
      // we own and preserve any pre-existing inert state.
      active = dialogs().filter((dialog) => !dialog.inert)
      for (const dialog of active) dialog.inert = true
      document.body.inert = true
      try {
        await queue.flush()
        if (!alive || quitting !== payload) return
        const changed = blocker()
        if (changed || queue.size || dialogs().some((dialog) => !dialog.inert)) {
          releaseQuit()
          holdOpen(
            'Quit deferred. ' +
              (changed || 'New activity started while saving. Review it and try again.'),
          )
          await invoke('quit_reply', { ticket: payload, ready: false }).catch(() => {})
          return
        }
        window.clearInterval(elapsed)
        await invoke('quit_reply', { ticket: payload, ready: true })
      } catch (e) {
        if (!alive || quitting !== payload) return
        releaseQuit()
        holdOpen('Could not quit safely. ' + errorText(e))
        await invoke('quit_reply', { ticket: payload, ready: false }).catch(() => {})
      }
    })
    void Promise.all([offer, done, quit, progress, blocked, cancelled])
      .then(async () => {
        if (!alive) return
        await invoke('workspace_ready', { watermark: watermark.current })
        if (alive) {
          started(true)
          window.dispatchEvent(new Event('refresh'))
        }
      })
      .catch((e) => {
        if (alive) fail(errorText(e))
      })
    return () => {
      alive = false
      releaseQuit()
      void cancelled.then((dispose) => dispose())
      void offer.then((dispose) => dispose())
      void done.then((dispose) => dispose())
      void progress.then((dispose) => dispose())
      void blocked.then((dispose) => dispose())
      void quit.then((dispose) => dispose())
      document.removeEventListener('input', changed, true)
      document.removeEventListener('compositionstart', begin, true)
      document.removeEventListener('compositionend', end, true)
      document.body.inert = false
    }
  }, [queue, retry, report])
  useEffect(() => {
    if (floating || !ready || !current) return
    if (current.lastTicket && current.notice && ticket.current !== current.lastTicket) {
      ticket.current = current.lastTicket
      const key = 'agent.v1.lastUpdate'
      if (localStorage.getItem(key) !== current.lastTicket) {
        report(current.notice)
        localStorage.setItem(key, current.lastTicket)
      }
    }
  }, [current, ready, report])
  return {
    ready,
    quitBlock: hold?.reason,
    quitNotice: hold && (
      <QuitNotice
        key={hold.reason}
        hold={hold}
        dismiss={() => {
          setHold(undefined)
          report('')
        }}
      />
    ),
    overlay: locked ? (
      <div className="maintenance-screen" role="status">
        Saving your workspace and restarting…
      </div>
    ) : error ? (
      <div className="maintenance-screen" role="alert">
        {error}
        <button
          onClick={() => {
            fail('')
            again((v) => v + 1)
          }}
        >
          Retry startup
        </button>
      </div>
    ) : null,
  }
}

// Keep an explicitly scheduled restart visible outside Settings. Use the
// persisted request, never the current thread's title or inferred progress.
export function ScheduledUpdate({ state, open }: { state: State; open: () => void }) {
  const row = state.updates?.[0]
  if (!row || (!row.after && !row.approved && !row.rollback)) return null
  const version = row.rollback ? row.previous?.version : row.pending?.version
  const action = row.rollback ? 'Rollback' : 'Update'
  const detail = row.waiting || row.result || 'Waiting for a safe restart.'
  const title = [action, version, row.after ? 'after a successful run' : 'when idle']
    .filter(Boolean)
    .join(' ')
  return (
    <button
      className="scheduled-update"
      onClick={open}
      type="button"
      title={title + ' · ' + detail}
      aria-label={title + '. ' + detail + ' Review or cancel in App updates.'}
    >
      {action}<span> scheduled</span>
    </button>
  )
}

export function Updates({ ctx, onNotesOpened, page }: { ctx: Context; onNotesOpened?: () => void; page?: boolean }) {
  const section = useRef<HTMLDetailsElement>(null)
  // A lazy settings panel can mount several frames after a notification.
  // Acknowledge only once this instance has exposed the signed notes.
  useEffect(() => {
    const info = section.current
    if (!onNotesOpened || !info) return
    info.open = true
    const frame = requestAnimationFrame(() => {
      if (!info.isConnected) return
      if (info.open) {
        info.scrollIntoView?.({ block: 'center' })
        ;(page ? info : info.querySelector('summary'))?.focus({ preventScroll: true })
      }
      onNotesOpened()
    })
    return () => cancelAnimationFrame(frame)
  }, [onNotesOpened, page])
  const settings = ctx.state.settings.find((v) => v.id === 'global')!
  const row = ctx.state.updates?.[0]
  const [error, fail] = useState('')
  const [busy, set] = useState('')
  const [confirm, ask] = useState<{ version: string; ticket: string }>()
  const previous = row?.previous
  useEffect(() => {
    ask(undefined)
  }, [previous?.ticket, previous?.version, row?.rollback])
  const pending = row?.pending
  const channel = row?.channel ?? 'stable'
  const visible = inspectable(ctx.state, ctx.project)
  const run = ctx.state.runs?.find(
    (r) =>
      visible(r) && r.permission != null &&
      r.project === ctx.scope?.project &&
      r.chat === ctx.scope?.chat &&
      r.branch === ctx.scope?.branch &&
      ['working', 'queued', 'verifying'].includes(r.status),
  )
  const after = row?.after
  const target =
    after &&
    ctx.state.runs?.find(
      (r) =>
        visible(r) && r.permission != null && r.permission === after.permission &&
        r.id === after.run &&
        r.revision === after.revision &&
        r.project === after.project &&
        r.chat === after.chat &&
        r.branch === after.branch,
    )
  const series = pending?.transition?.series ?? row?.pendingSeries ?? 0
  const held =
    !!pending &&
    row?.quarantined?.includes(series ? series + '@' + pending.version : pending.version)
  const deferred = (row?.until ?? 0) > Date.now()
  async function request(op: string, version = '') {
    set(op)
    fail('')
    ask(undefined)
    try {
      if (op === 'mode')
        await ctx.act({
          kind: 'configure',
          target: 'global',
          key: 'updates',
          value: version,
          version: settings.preferencesRevision ?? 0,
        })
      else {
        const action =
          op === 'channel'
            ? { op, channel: version }
            : op === 'after' || op === 'install'
              ? {
                  op: 'install',
                  version,
                  channel,
                  digest: pending?.artifact?.sha256,
                  ...(pending?.transition ? { switchSeries: pending.transition.series } : {}),
                  after:
                    op === 'after' && run
                      ? {
                          run: run.id,
                          project: run.project,
                          chat: run.chat,
                          branch: run.branch,
                          revision: run.revision,
                          permission: run.permission,
                        }
                      : null,
                }
              : op === 'rollback'
                ? { op, version, rollbackTicket: confirm?.ticket }
                : { op, version }
        await invoke('update_app', {
          action: { ...action, id: crypto.randomUUID() },
        })
      }
      window.dispatchEvent(new Event('refresh'))
    } catch (e) {
      fail(errorText(e))
    } finally {
      set('')
    }
  }
  return (
    <details ref={section} className="app-updates" data-page={page} open={page} tabIndex={page ? -1 : undefined}>
      <summary>
        App updates{' '}
        <small>
          {row?.rollback && previous
            ? 'Returning to ' + previous.version
            : pending && !held
            ? pending.version + ' available'
            : (
                {
                  auto: 'Automatic',
                  manual: 'Manual',
                  notify: 'Notify only',
                } as Record<string, string>
              )[settings.updates]}
        </small>
      </summary>
      <fieldset className="stack" disabled={!!busy || !row}>
        <label>
          Release channel
          <select
            value={channel}
            disabled={!!row?.sourceError || !!row?.approved || !!row?.rollback}
            onChange={(e) => void request('channel', e.target.value)}
          >
            <option value="stable">Stable</option>
            <option value="experimental">Experimental (opt in)</option>
          </select>
        </label>
        {channel === 'experimental' && (
          <small>
            Only signed Experimental releases will be considered. Switching back never downgrades
            the app.
          </small>
        )}
        <label>
          Install updates
          <select
            disabled={!!after || !!row?.rollback}
            value={settings.updates}
            onChange={(e) => void request('mode', e.target.value)}
          >
            <option value="auto">Automatically when idle</option>
            <option value="notify">Notify only</option>
            <option value="manual">Manual</option>
          </select>
        </label>
        {!row?.sourceError && (
          <small>
            {settings.updates === 'auto'
              ? 'The app checks for signed releases and restarts when idle, after saving drafts.'
              : settings.updates === 'notify'
              ? 'The app checks for signed releases. You choose when to install.'
              : 'Choose Check now to look for a signed release. You choose when to install.'}
          </small>
        )}
        <div className="row">
          <span>Installed {ctx.state.version}</span>
          <button disabled={!!row?.sourceError || !!row?.rollback} onClick={() => void request('check')}>
            {busy === 'check' ? 'Checking…' : 'Check now'}
          </button>
        </div>
        {row?.sourceError && <p className="warning">{row.sourceError}</p>}
        {!!row?.lastCheck && (
          <small>Last verified {new Date(row.lastCheck).toLocaleString()}</small>
        )}
        {pending && !row?.rollback && (
          <>
            <strong>
              {pending.version}
              {held ? ' · Quarantined' : ''}
            </strong>
            {pending.transition && (
              <p className="warning">
                This switches to release series {pending.transition.series}. The displayed version
                changes from {ctx.state.version} to {pending.version}. Review the notes and approve
                the switch explicitly, even if automatic updates are on.
              </p>
            )}
            <p className="release-notes">{pending.notes}</p>
          </>
        )}
        {(row?.waiting || row?.result) &&
          !(deferred && row?.result === 'Deferred for 24 hours.') && (
            <p role="status">{row.waiting ?? row.result}</p>
          )}
        {deferred && <p>Deferred until {new Date(row!.until!).toLocaleString()}</p>}
        {after && (
          <p role="status">
            Waiting for successful completion of{' '}
            {target?.objective.slice(0, 100) ?? 'the original run'} · {after.run} · revision{' '}
            {after.revision}. All projects must then be idle.
          </p>
        )}
        {row?.paused ? (
          <div>
            <p>Automatic installation paused. Checking for releases remains available.</p>
            {settings.updates === 'auto' && (
              <button onClick={() => void request('resume')}>Resume automatic installation</button>
            )}
          </div>
        ) : (
          (row?.approved ||
            row?.rollback ||
            (pending &&
              !pending.transition &&
              settings.updates === 'auto' &&
              !held &&
              !row?.sourceError)) && (
            <button onClick={() => void request('cancel')}>
              {row?.rollback ? 'Cancel rollback' : 'Cancel installation'}
            </button>
          )
        )}
        {pending && !held && !row?.sourceError && !row?.rollback && (
          <div className="row">
            <button
              disabled={
                !!after || !!row?.rollback || (row?.approved === pending.version && !deferred)
              }
              onClick={() => void request('install', pending.version)}
            >
              {pending.transition ? 'Switch series when idle' : 'Install when idle'}
            </button>
            {run && !pending.transition && !after && !row?.rollback && (
              <button onClick={() => void request('after', pending.version)}>
                Install after this run succeeds
              </button>
            )}
            <button disabled={deferred} onClick={() => void request('defer')}>
              Defer 24 hours
            </button>
          </div>
        )}
        {previous?.ticket &&
          !after &&
          !row?.rollback &&
          (!confirm || confirm.ticket !== previous.ticket || confirm.version !== previous.version ? (
            <button onClick={() => ask(previous)}>
              Roll back to {previous.version}…
            </button>
          ) : (
            <>
              <p>
                Restart with {confirm.version} when idle and keep this compatible workspace. Automatic
                installation of the current build will be paused.
              </p>
              <div className="row">
                <button onClick={() => ask(undefined)}>Cancel</button>
                <button onClick={() => void request('rollback', confirm.version)}>Confirm rollback</button>
              </div>
            </>
          ))}
      </fieldset>
      {error && (
        <p role="alert" className="warning">
          {error}
        </p>
      )}
      {!!row?.history?.length && (
        <details>
          <summary>Recent results</summary>
          {row.history.map((r, i) => (
            <p key={i}>
              <small>{new Date(r.at).toLocaleString()}</small>
              <br />
              {r.message}
            </p>
          ))}
        </details>
      )}
    </details>
  )
}
