import { useEffect, useRef, useState } from 'react'
import type { RobloxCall } from './api'
import { checks, demoPlan, order, parseReport, parseStatus, planProblem } from './playtest'
import type { Check, PlaytestPlan, PlaytestStatus, PlaytestReport } from './playtest'
import { PlaytestResults } from './PlaytestResults'
import './playtest.css'

type Props = { call: RobloxCall; connected: boolean; insert?: (brief: string) => void }
type Entry = { report: PlaytestReport; origin: 'Studio' | 'Pasted JSON' }
const fresh = () => crypto.randomUUID()

export function PlaytestPanel({ call, connected, insert }: Props) {
  const [plan, setPlan] = useState(() => demoPlan(fresh()))
  const [tracked, setTracked] = useState<PlaytestPlan>()
  const [status, setStatus] = useState<PlaytestStatus>()
  const [history, setHistory] = useState<Entry[]>([])
  const [current, setCurrent] = useState('')
  const [input, setInput] = useState('')
  const [note, setNote] = useState('')
  const [problem, setProblem] = useState('')
  const [busy, setBusy] = useState(false)
  const locked = useRef(false)
  const mounted = useRef(true)
  const form = useRef<HTMLDivElement>(null)
  const [showLocal, setShowLocal] = useState(false)
  const awaitingReport =
    status?.state === 'complete' && !history.some((entry) => entry.report.id === tracked?.id)
  const pending = !!tracked && (awaitingReport || ['staged', 'running'].includes(status?.state ?? ''))
  const issue = planProblem(plan)
  const entry = history.find((item) => item.report.id === current)

  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])
  function edit(patch: Partial<PlaytestPlan>) {
    setPlan((previous) => ({ ...previous, ...patch, id: fresh() }))
    setNote('')
    setProblem('')
  }
  function changeCheck(name: Check, selected: boolean) {
    edit({ checks: order.filter((key) => (key === name ? selected : plan.checks.includes(key))) })
  }
  function load(item: Entry) {
    if (history.some((v) => v.report.id === item.report.id))
      throw Error('That run is already in the results list.')
    setHistory((previous) => [item, ...previous].slice(0, 8))
    setCurrent(item.report.id)
    setInput('')
    if (tracked?.id === item.report.id) setStatus(item.report)
    setNote('Report ready for review.')
  }
  async function run(action: () => Promise<void>) {
    if (locked.current) return
    locked.current = true
    setBusy(true)
    setProblem('')
    setNote('')
    try {
      await action()
    } catch (error) {
      if (mounted.current) setProblem(error instanceof Error ? error.message : String(error))
    } finally {
      locked.current = false
      if (mounted.current) setBusy(false)
    }
  }
  function stage() {
    if (!connected || issue || pending) return
    void run(async () => {
      const request = plan
      // If transport fails, retain the exact ID and allow a read-only status
      // check. Never repeat a staging operation to guess its outcome.
      setTracked(request)
      setStatus({
        schema: request.schema,
        id: request.id,
        state: 'staged',
        detail: 'Request may be pending. Refresh its status before trying again.',
      })
      const result = parseStatus(await call('playtest.stage', { request }), request.id)
      if (!mounted.current) return
      setStatus(result)
      if (result.state === 'error' || result.state === 'cancelled') edit({})
    })
  }
  function refresh() {
    if (!tracked || !connected) return
    const request = tracked
    void run(async () => {
      const result = parseStatus(await call('playtest.status', { id: request.id }), request.id)
      if (!mounted.current) return
      if (result.state === 'complete') {
        const report = parseReport(await call('playtest.report', { id: request.id }), request)
        if (!mounted.current) return
        load({ report, origin: 'Studio' })
      } else {
        setStatus(result)
        if (result.state === 'cancelled' || result.state === 'error' || result.state === 'missing')
          setPlan((p) => ({ ...p, id: fresh() }))
      }
    })
  }
  function choose(next: PlaytestPlan) {
    setPlan(next)
    setProblem('')
    setNote('Rerun prepared. Review the checks, then stage it in Studio.')
    form.current?.scrollIntoView?.({ block: 'start' })
  }
  const received = history.some((item) => item.report.id === plan.id)
  const blocked = busy || pending
  return (
    <section className="rb-section rb-playtests" aria-label="Multiplayer playtests">
      <div className="rb-actions">
        <h3>Multiplayer playtests</h3>
        <button
          type="button"
          disabled={busy}
          onClick={() =>
            void run(async () => {
              const saved = await call<{ saved: boolean }>('playtest.export')
              if (mounted.current)
                setNote(
                  saved.saved ? 'Plugin saved. Open your local Studio copy to enable it.' : 'Save cancelled.',
                )
            })
          }
        >
          Save Studio plugin…
        </button>
      </div>
      <details>
        <summary>Set up the optional Studio plugin</summary>
        <ol>
          <li>
            Save AgentHarnessPlaytests.lua to Studio’s local Plugins folder, then restart Studio. For a new
            demo, open a blank local place.
          </li>
          <li>
            Use an unpublished, disposable copy. Disable production services in your test code. The plugin
            adds two temporary scripts. Don’t save or publish during a test.
          </li>
          <li>
            In Agent Harness → Playtests, enable the local bridge. Stage a plan here, check the player count
            and actions, then approve it in Studio.
          </li>
          <li>
            Use Studio Stop to interrupt a session. Return here and refresh the result. You can also exchange
            a plan and report by hand.
          </li>
        </ol>
      </details>
      <div ref={form}>
        <fieldset disabled={blocked} className="pt-planning">
          <legend>Scenario</legend>
          <div className="rb-grid">
            <label>
              Test environment
              <select
                value={plan.mode}
                onChange={(e) =>
                  edit({
                    mode: e.target.value as PlaytestPlan['mode'],
                    demoFault: false,
                    baselineId: undefined,
                  })
                }
              >
                <option value="demo">Signal Relay demo</option>
                <option value="instrumented">My game adapters</option>
              </select>
            </label>
            <label>
              Simulated players
              <input
                type="number"
                min="1"
                max="8"
                value={plan.players || ''}
                onChange={(e) => edit({ players: e.target.valueAsNumber || 0 })}
              />
            </label>
            <label>
              Seed
              <input
                type="number"
                min="1"
                max="2147483647"
                value={plan.seed || ''}
                onChange={(e) => edit({ seed: e.target.valueAsNumber || 0 })}
              />
            </label>
            <label>
              Timeout (seconds)
              <input
                type="number"
                min="15"
                max="180"
                value={plan.durationSeconds || ''}
                onChange={(e) => edit({ durationSeconds: e.target.valueAsNumber || 0 })}
              />
            </label>
          </div>
          {plan.mode === 'demo' ? (
            <>
              <p className="rb-note">
                Move with W, hit a target with F and replay settlement after a player leaves. Each finisher
                should get 10 coins once. If Studio blocks a key, the demo can try a separate walk or strike.
                The key check stays unavailable.
              </p>
              <label className="pt-toggle">
                <input
                  type="checkbox"
                  checked={plan.demoFault}
                  onChange={(e) => edit({ demoFault: e.target.checked })}
                />
                Reproduce duplicate payout
              </label>
            </>
          ) : (
            <p className="rb-note">
              Runs the game’s own AgentHarnessScenario and AgentHarnessScenarioClient modules. Missing
              adapters are reported as unavailable.
            </p>
          )}
          <div className="pt-checks">
            {order.map((key) => (
              <label key={key} className="pt-toggle">
                <input
                  type="checkbox"
                  checked={plan.checks.includes(key)}
                  onChange={(e) => changeCheck(key, e.target.checked)}
                />
                {checks[key]}
              </label>
            ))}
          </div>
          {plan.checks.includes('reconnect') && (
            <p className="rb-note">
              Reconnect also disconnects one player. Studio may supply a different player for the same seat.
            </p>
          )}
          {plan.baselineId && <span className="rb-note">Baseline · {plan.baselineId}</span>}
          <div className="rb-actions">
            <button
              type="button"
              className="primary"
              disabled={!connected || !!issue || received}
              onClick={stage}
            >
              Stage for Studio review
            </button>
            <button
              type="button"
              onClick={() => {
                setPlan(demoPlan(fresh()))
                setProblem('')
                setNote('')
              }}
            >
              Reset four-player demo
            </button>
          </div>
        </fieldset>
      </div>
      {issue && (
        <p role="alert" className="rb-error">
          {issue}
        </p>
      )}
      {!connected && (
        <p className="rb-note">
          Connect Studio for the bridge, or use JSON below. Pasting a plan in Studio still requires approval.
        </p>
      )}
      {status && tracked && (
        <div className="pt-tracked" role="status">
          <strong>
            {status.state} · {tracked.id}
          </strong>
          <span>{status.detail}</span>
          <div className="rb-actions">
            {(status.state !== 'complete' || awaitingReport) && (
              <button type="button" disabled={busy || !connected} onClick={refresh}>
                Refresh result
              </button>
            )}
            {pending && (
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setStatus(undefined)
                  setTracked(undefined)
                  edit({})
                  setNote('Tracking stopped here. Discard the staged request or stop the test in Studio.')
                }}
              >
                Stop tracking
              </button>
            )}
            {received && (
              <button type="button" disabled={busy} onClick={() => edit({ baselineId: plan.id })}>
                Prepare another run
              </button>
            )}
          </div>
        </div>
      )}
      <details open={showLocal} onToggle={(e) => setShowLocal(e.currentTarget.open)}>
        <summary>Local JSON handoff</summary>
        <p className="rb-note">
          Copy this plan into the Studio plugin, then paste the resulting JSON here. Pasted reports are
          labeled separately.
        </p>
        <label>
          Plan JSON
          <textarea
            readOnly
            rows={4}
            onFocus={(e) => e.target.select()}
            value={issue ? '' : JSON.stringify(plan)}
          />
        </label>
        <label>
          Completed report JSON
          <textarea maxLength={49152} rows={4} value={input} onChange={(e) => setInput(e.target.value)} />
        </label>
        <button
          type="button"
          disabled={busy || !input.trim()}
          onClick={() =>
            void run(async () => {
              const report = parseReport(input, pending ? tracked : undefined)
              if (report.id === plan.id) parseReport(input, plan)
              load({ report, origin: 'Pasted JSON' })
              if (report.id === plan.id && !pending) setPlan((p) => ({ ...p, id: fresh() }))
            })
          }
        >
          Review pasted report
        </button>
      </details>
      {problem && (
        <p className="rb-error" role="alert">
          {problem}
        </p>
      )}
      {note && <p role="status">{note}</p>}
      {entry && (
        <>
          <label>
            Recent reports
            <select value={current} onChange={(e) => setCurrent(e.target.value)}>
              {history.map(({ report, origin }) => (
                <option key={report.id} value={report.id}>
                  {origin} · {report.id}
                </option>
              ))}
            </select>
          </label>
          <PlaytestResults
            report={entry.report}
            origin={entry.origin}
            reports={history.map((v) => v.report)}
            disabled={blocked}
            prepare={choose}
            insert={insert}
          />
        </>
      )}
    </section>
  )
}
