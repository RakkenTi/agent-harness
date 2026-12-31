import type { Context } from "./App";
import type { State, Attempt } from "./model";
import { useState } from "react";
import { Forecast, UsageBreakdown, tokenReport } from "./UsageBreakdown";
import { routeLabel } from "./providerEvidence";
import { readableRuns } from "./historyAccess";
import { assignmentRows, contextChanges, repeatedFailure } from "./usageAttribution";
import { Deliverable, RunUsage, Investigation, Trends } from "./UsageTrends";
import { directBilling, estimate, summarize, uniqueAttempts, localStep, tokenSplit } from "./usage";

export function UsageSummary({
  state,
  attempts,
  follow,
  selected,
}: {
  state: State;
  attempts: Attempt[];
  follow?: Context["follow"];
  selected?: string;
}) {
  const [filter, setFilter] = useState("");
  attempts = uniqueAttempts(attempts);
  const runs = readableRuns(state);
  // Account totals survive lost access. Assignment history, including the
  // original paths on an earlier attempt, needs a current readable worker.
  const rows = assignmentRows(state.tasks, runs, attempts, selected);
  const scoped = rows.filter((row) => row.run && row.task);
  const tools = scoped.flatMap((row) => row.list);
  const repeated = rows.flatMap((row) => row.retries);
  const repeatUsage = summarize(repeated);
  const failures = scoped.flatMap((row) => row.failedRepeats);
  const visible =
    rows.length < 2
      ? rows
      : rows.filter((row) =>
          filter === "repeat"
            ? row.retries.length || row.failedRepeats.length
            : filter === "incomplete"
              ? row.usage.complete < row.modelSteps.length
              : true,
        );
  const retained = rows.reduce((sum, row) => sum + row.recoveries, 0);
  const changes = contextChanges(scoped);
  // Older attempt records allow a within-task comparison even when the
  // runtime did not record a link between consecutive turns.
  const latestWindows = scoped.flatMap((row) => {
    const measured = row.modelSteps.filter(
      (a) => a.thread && a.usageStatus !== "reset" && Number.isSafeInteger(a.context)
        && Number.isSafeInteger(a.window) && a.window! > 0 && a.context! >= 0 && a.context! <= a.window!,
    );
    if (measured.length < 2) return [];
    const last = measured.at(-1)!;
    const first = measured.find(
      (a) => a.thread === last.thread && a.window === last.window,
    );
    if (!first || first === last) return [];
    return [{ last, worker: row.worker, delta: last.context! - first.context! }];
  });
  return (
    <>
      <UsageBreakdown attempts={attempts} />
      <RunUsage rows={rows} follow={follow} />
      <Investigation rows={scoped} follow={follow} />
      {changes.length > 0 && (
        <details>
          <summary>Context changes · {changes.length} linked {changes.length === 1 ? "pair" : "pairs"}</summary>
          <p>
            Up to eight recent pairs with matching native receipts. These are window
            measurements. Compaction can reduce the count. Changes do not measure spending.
          </p>
          {changes.slice(0, 8).map(({ prev, next, delta }) => (
            <section key={next.a.id} className="usage-row">
              <strong>{next.a.role} · {delta > 0 && "+"}{delta.toLocaleString()} tokens</strong>
              <small>
                {prev.count.toLocaleString()} → {next.count.toLocaleString()} of {next.a.window!.toLocaleString()}
              </small>
              {[prev, next].map(({ a, turn }) => {
                const label = "Turn " + turn + " · " + new Date(a.at).toLocaleString();
                return follow ? (
                  <button key={a.id} onClick={() => follow(a.run, "activity", { task: a.task, attempt: a.id })}>
                    Inspect {label}
                  </button>
                ) : <small key={a.id}>{label}</small>;
              })}
            </section>
          ))}
        </details>
      )}
      {(repeated.length > 0 || retained > 0 || failures.length > 0) && (
        <details open>
          <summary>Repeat work and recovery</summary>
          {repeated.length > 0 && (
            <>
              <strong>
                {repeated.length} additional model{" "}
                {repeated.length === 1 ? "attempt" : "attempts"} ·{" "}
                {estimate(repeatUsage)} · {tokenReport(repeatUsage)}
              </strong>
              <p>
                Already included in the total. Later attempts can cover
                requested changes. Only some of this work may be avoidable.
              </p>
            </>
          )}
          {failures.length > 0 && (
            <small>
              Repeated command failures in {failures.length} model{" "}
              {failures.length === 1 ? "attempt" : "attempts"}. Inspect the
              failed inputs before retrying. Per-command savings are unknown.
            </small>
          )}
          {retained > 0 && (
            <p>Local collections without a model call · {retained}</p>
          )}
          {latestWindows.map(({ last, worker, delta }) => (
            <small key={last.id}>
              {worker} · Context change on the same thread {delta > 0 && "+"}
              {delta.toLocaleString()} tokens
            </small>
          ))}
        </details>
      )}
      <details open>
        <summary>Where the work went</summary>
        {rows.length > 1 && (
          <label>
            Show tasks{" "}
            <select value={filter} onChange={(e) => setFilter(e.target.value)}>
              <option value="">All by reported tokens</option>
              <option value="repeat">Retries or repeated failures</option>
              <option value="incomplete">Incomplete counters</option>
            </select>
          </label>
        )}
        {!visible.length && <p>No matching tasks.</p>}
        {visible.map((row) => {
          const {
            id,
            list,
            task,
            modelSteps,
            failedRepeats,
            worker,
            run,
            usage,
            reassigned,
            retries,
            target,
            recoveries,
          } = row;
          if (!run) return (
            <section className="usage-row" key={row.key}>
              <strong>Assignment details unavailable · {estimate(usage)}</strong>
              <small>{tokenReport(usage)} · {list.length} {list.length === 1 ? "attempt" : "attempts"}</small>
            </section>
          );
          return (
            <section
              className={
                "usage-row" + (selected === id ? " inspection-focus" : "")
              }
              key={row.key}
            >
              {follow && run && task && (
                <button
                  onClick={() =>
                    follow("" + run.id, "diagnostics", {
                      task: id,
                      attempt: target?.id,
                    })
                  }
                >
                  Inspect activity
                </button>
              )}
              <strong>
                {id === selected && "Selected · "}
                {worker} {task?.number != null && "· #" + task.number} ·{" "}
                {estimate(usage)}
              </strong>
              <small>
                {[
                  task?.worker,
                  list[0].role,
                  task?.status ?? run?.status,
                  run?.technical,
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </small>
              <small>
                Turn {run?.turn ?? "—"} · {list.length} attempt
                {list.length === 1 ? "" : "s"} · {tokenReport(usage)}
              </small>
              {modelSteps.length > 0 && (
                <>
                  {modelSteps.length === 1 ? (
                    <>
                      <small>{routeLabel(modelSteps[0])}</small>
                      {directBilling(modelSteps[0]) && <small>{directBilling(modelSteps[0])}</small>}
                    </>
                  ) : (
                    <details>
                      <summary>Model attempts and routing</summary>
                      {modelSteps.map((a, i) => (
                        <div className="usage-row" key={a.id}>
                          <strong>
                            {i + 1} · {routeLabel(a)}
                          </strong>
                          <small>
                            {a.status} · {tokenReport(summarize([a]))}
                            {" · "}
                            {estimate(summarize([a]))}
                          </small>
                          {directBilling(a) && (
                            <>
                              <small>{tokenSplit(summarize([a]))}</small>
                              <small>{directBilling(a)}</small>
                            </>
                          )}
                          <small>
                            Revision {a.revision ?? "unknown"} ·{" "}
                            {(run && task && a.ownedPaths?.join(", ")) ||
                              "No recorded assignment"}
                          </small>
                          {run && task && a.providerReason && (
                            <small>{a.providerReason}</small>
                          )}
                        </div>
                      ))}
                    </details>
                  )}
                  {usage.complete === modelSteps.length ? (
                    <small>
                      Fresh input {usage.fresh.toLocaleString()} · Cached input{" "}
                      {usage.cached.toLocaleString()} · Output{" "}
                      {usage.output.toLocaleString()}
                      {usage.reportedReasoning === usage.modelSteps
                        ? " (includes " + usage.reasoningTotal.toLocaleString() + " reasoning)"
                        : " (reasoning count unreported)"}
                    </small>
                  ) : (
                    <small>{tokenSplit(usage)}</small>
                  )}
                  {task && run && !reassigned && (
                    <Forecast attempts={modelSteps} state={state} />
                  )}
                </>
              )}
              <Deliverable row={row} follow={follow} />
              {usage.last > 0 && (
                <small>
                  Last usage record · {new Date(usage.last).toLocaleString()}
                </small>
              )}
              {usage.partial > 0 && (
                <small>Partial counters · {usage.partial} attempts</small>
              )}
              {run?.user && <small>User review · {run.user}</small>}
              {retries.length > 0 && (
                <small>
                  After first model attempt · {tokenReport(summarize(retries))}
                </small>
              )}
              {failedRepeats.length > 0 && (
                <small>Repeated command failures recorded</small>
              )}
              {recoveries > 0 && (
                <small>Local collection · No model call</small>
              )}
            </section>
          );
        })}
      </details>
      <details
        open={
          tools.some((a) =>
            a.tools?.recent.some(repeatedFailure),
          ) || undefined
        }
      >
        <summary>Retries and tool activity</summary>
        <p>
          Repeated commands can be useful. Only reported model tokens count
          toward estimates. Timings can overlap.
        </p>
        {tools
          .filter((a) => a.tools || a.workload || a.localCollection || a.mediaSetup?.encoder || a.workerMedia)
          .map((a) => (
            <ToolReport key={a.id} a={a} follow={follow} />
          ))}
        {!tools.some((a) => a.tools || a.workload || a.localCollection || a.mediaSetup?.encoder || a.workerMedia) && (
          <p>No tool measurements for these attempts.</p>
        )}
      </details>
      <Trends rows={scoped} follow={follow} />
    </>
  );
}

function duration(ms: number) {
  return ms < 1000 ? Math.round(ms) + " ms" : (ms / 1000).toFixed(1) + " s";
}
function ToolReport({ a, follow }: { a: Attempt; follow?: Context["follow"] }) {
  const load = a.workload;
  const groups = Object.entries(a.tools?.groups ?? {});
  const mixed = groups.some(([name]) => name === "MCP" || name === "Dynamic tool");
  const unknown = a.tools?.recent.filter((t) => t.outcomeKnown === false).length ?? 0;
  const timing = a.tools?.timing;
  const slow = a.tools?.recent.filter(repeatedFailure) ?? [];
  return (
    <section className="usage-row">
      <strong>
        {a.role} · {new Date(a.at).toLocaleTimeString()} · {a.status}
      </strong>
      {localStep(a) && (
        <small>
          Local {a.localCollection ? "collection" : "step"} · No model call
        </small>
      )}
      <small>
        {a.ended ? duration(a.ended - a.at) + " elapsed · " : ""}
        {a.firstOutput
          ? duration(a.firstOutput - a.at) + " to first reply · "
          : ""}
        {(a.usageBoundary?.promptBytes ?? a.promptBytes)?.toLocaleString() ?? "Unknown"} prompt bytes
      </small>
      {groups.map(([name, [calls, failed, repeats, ms]]) => (
        <span key={name}>
          {name} · {calls} {calls === 1 ? "call" : "calls"} · {ms === 0 && timing?.untimed
            ? "No measured duration" : duration(ms) + " measured"} · {failed} failed ·{" "}
          {repeats} repeated
        </span>
      ))}
      {unknown > 0 && <small>Outcome unreported for {unknown} recent tool {unknown === 1 ? "call" : "calls"}.</small>}
      {timing && (
        <>
          <small>
            {timing.timed > 0
              ? duration(timing.busyMs) + (mixed ? " with at least one tool running" : " with at least one command running")
              : "Tool duration unavailable"}
            {timing.waitMs > 0 && " · " + duration(timing.waitMs) + " included explicit waits"}
            {timing.untimed > 0 && " · " + timing.untimed + " untimed"}
          </small>
          {timing.reportedFrames > 0 && (
            <small>
              Blender reported {duration(timing.reportedMs)} across {timing.reportedFrames} saved
              frames, including saves. Coverage may be partial.
            </small>
          )}
          {timing.readBytes > 0 && (
            <small>
              Observed read results · {timing.readBytes.toLocaleString()} bytes
              {timing.duplicateReads > 0 &&
                " · " + timing.duplicateReads + (timing.duplicateReads === 1 ? " repeated result (" : " repeated results (") +
                timing.duplicateBytes.toLocaleString() + " bytes)"}
            </small>
          )}
        </>
      )}
      {a.tools?.truncated && (
        <small>Partial record · tool measurement limit reached</small>
      )}
      {a.mediaSetup?.encoder?.probe === "PNG pixel round trip" && (
        <small>
          Host video tools · PNG round trip {a.mediaSetup.encoder.reused
            ? "reused from an unchanged setup"
            : "checked for this attempt"}. Worker access needs a separate check.
        </small>
      )}
      {a.workerMedia?.writeReadback && (
        <small>
          Worker shell · Temporary write and readback confirmed · {a.workerMedia.outputFolders} existing output folders
          {a.workerMedia.partial && " · Partial coverage"}
          {!!a.workerMedia.readableTools?.length &&
            " · Tool files readable · " + a.workerMedia.readableTools.join(", ") +
            " · Rendering and format support need separate checks."}
        </small>
      )}
      {a.workerMedia?.writeReadback === null && (
        <small>Worker shell writes unconfirmed · Host scratch checked. Review normal output checks.</small>
      )}
      {slow.length > 0 && (
        <p>
          {slow.length} repeated failures in the last {a.tools?.recent.length}{" "}
          tool calls. Inspect the inputs before repeating work. There is no
          reliable per-command credit estimate.
        </p>
      )}
      {load && (
        <>
          {load.lastOutputGrowthMs != null && (
            <small>Last assigned output growth · {duration(load.lastOutputGrowthMs)} after launch</small>
          )}
          <small>
            {load.progress} · {new Date(load.observed).toLocaleTimeString()} ·{" "}
            {load.processes == null
              ? "Process count unavailable"
              : load.processes + " processes"}
          </small>
          <small>
            {load.cpuMs == null
              ? "CPU time unavailable"
              : duration(load.cpuMs) + " CPU time"}{" "}
            ·{" "}
            {load.written == null
              ? "Write count unavailable"
              : (load.written / 1048576).toFixed(1) + " MiB written"}{" "}
            ·{" "}
            {load.peakBytes == null
              ? "Unknown peak memory"
              : Math.round(load.peakBytes / 1048576) + " MB peak memory"}
          </small>
          <small>
            GPU {load.gpu == null ? "unknown" : Math.round(load.gpu) + "%"} ·
            Dedicated GPU memory{" "}
            {load.vram == null
              ? "unknown"
              : Math.round(load.vram / 1048576) + " MB"}
          </small>
        </>
      )}
      {follow && (
        <button
          onClick={() =>
            follow(a.run, "diagnostics", { task: a.task, attempt: a.id })
          }
        >
          Inspect this attempt
        </button>
      )}
    </section>
  );
}
