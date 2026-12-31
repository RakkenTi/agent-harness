import { available, Plugins } from "./Plugins";
import { UsageSummary } from "./UsageSummary";
import { BatchUsage } from "./Budget";
import { Updates } from "./Updates";
import { ToolSetup } from "./ToolSetup";
import { lazy, Suspense } from "react";
import { invoke } from "@tauri-apps/api/core";
import { CircleCheck, RotateCw, Folder, Power } from "lucide-react";
const SideChat = lazy(() =>
  import("./SideChat").then((m) => ({ default: m.SideChat })),
);
const Verification = lazy(() =>
  import("./Verification").then((m) => ({ default: m.Verification })),
);
const MemoryPanel = lazy(() =>
  import("./Memory").then((m) => ({ default: m.MemoryPanel })),
);
import { PanelTools, Presets } from "./Layout";
import { RewindPanel } from "./History";
import { Commands } from "./Commands";
import { PreferencesPanel } from "./Preferences";
import { Dialog } from "./ui";
import { Projects } from "./References";
import { formatTime } from "./model";
import type { Context } from "./App";
const Publish = lazy(() => import("./Publish"));
const WorkHistory = lazy(() => import("./WorkHistory").then((m) => ({ default: m.WorkHistory })));
const Activity = lazy(() => import("./Activity"));
const Background = lazy(() => import("./Background"));
const Files = lazy(() => import("./Files"));
const Connector = lazy(() => import("./Connector").then((m) => ({ default: m.Connector })));
const Board = lazy(() => import("./Board").then((m) => ({ default: m.Board })));
const Providers = lazy(() => import("./Providers").then((m) => ({ default: m.Providers })));
const Hub = lazy(() => import("./Hub").then((m) => ({ default: m.Hub })));
const Knowledge = lazy(() => import("./Knowledge").then((m) => ({ default: m.Knowledge })));
const Library = lazy(() => import("./Library").then((m) => ({ default: m.Library })));
const Decisions = lazy(() =>
  import("./Decisions").then((m) => ({ default: m.Decisions })),
);
import { Storage } from "./Storage";
const Game = lazy(() => import("./Game").then((m) => ({ default: m.Game })));
const ReviewPanel = lazy(() => import("./Review"));
const TerminalPanel = lazy(() => import("./Terminal"));
import { displayCredits, standard, summarize, estimate, localStep, directBilling, tokenSplit } from "./usage";
import { tokenReport } from "./UsageBreakdown";
import { routeLabel } from "./providerEvidence";
export const panels: Record<string, string> = {
  background: "Background work",
  publish: "Publish a release",
  connector: "Connector",
  decisions: "Design decisions",
  board: "Task board",
  library: "Skills and prompts",
  knowledge: "Project knowledge",
  hub: "Harness Hub",
  providers: "Model providers",
  game: "Godot playtest",
  evidence: "Captures",
  commands: "Commands",
  layout: "Panel layouts",
  projects: "Projects",
  tools: "Workspace tools",
  settings: "Settings",
  activity: "Activity",
  history: "History",
  side: "Side chat",
  check: "Verification",
  usage: "Context and usage",
  undo: "Rewind",
  files: "Project files",
  review: "Review",
  git: "Git changes",
  terminal: "Terminal",
  memory: "Memory",
};
const Machine = lazy(() => import("./Machine"));
export function Panel({
  name,
  ctx,
  embedded = false,
  onNotesOpened,
}: {
  name: string;
  ctx: Context;
  embedded?: boolean;
  onNotesOpened?: () => void;
}) {
  const { panel, state, scope, cap, project } = ctx;
  const focus = embedded ? undefined : ctx.selection?.run;
  const attempts =
    name === "usage"
      ? state.attempts.filter(
          (a) =>
            a.project === project.id &&
            a.chat === scope.chat &&
            a.branch === scope.branch &&
            (!focus || a.run === focus),
        )
      : [];
  const runs = state.runs
    .filter((r) => r.project === project.id)
    .sort((a, b) => b.at - a.at);
  const totals = summarize(attempts);
  const content = !available(project, name) ? (
    <p>
      This panel is unavailable for {project.name}. Check Settings → Plugins.
    </p>
  ) : (
    <Suspense fallback={<p>Opening {panels[name]}…</p>}>
      {["game", "evidence"].includes(name) && (
        <Game key={project.id + name} ctx={ctx} gallery={name === "evidence"} />
      )}
      {name === "publish" && <Publish ctx={ctx} key={project.id} />}
      {name === "background" && <Background ctx={ctx} key={project.id} />}
      {name === "connector" && <Connector key={project.id} ctx={ctx} />}
      {name === "providers" && <Providers project={project.id} />}
      {name === "hub" && <Hub ctx={ctx} />}
      {name === "knowledge" && <Knowledge key={project.id} ctx={ctx} />}
      {name === "board" && <Board key={project.id} ctx={ctx} />}
      {name === "library" && <Library key={scope.chat} ctx={ctx} />}
      {name === "decisions" && <Decisions key={project.id} ctx={ctx} />}
      {name === "commands" && <Commands ctx={ctx} />}
      {name === "layout" && <Presets ctx={ctx} />}
      {name === "tools" && (
        <div className="menu-list">
          {Object.entries(panels)
            .filter(([k]) => k !== "tools" && available(project, k))
            .map(([k, title]) => (
              <button key={k} onClick={() => panel(k)}>
                {title}
              </button>
            ))}
        </div>
      )}
      {name === "settings" && (
        <>
          <h3>Workspace</h3>
          <div className="row">
            <span>Agent Harness</span>
            <button onClick={() => invoke("quit")}>
              <Power />
              Quit
            </button>
          </div>
          <p>Closing the window keeps work running in the tray.</p>
          <Updates ctx={ctx} onNotesOpened={onNotesOpened} />
          <Plugins ctx={ctx} />
          <PreferencesPanel ctx={ctx} />
          <button onClick={() => panel("background")}>
            Background work and usage limits
          </button>
          <Storage ctx={ctx} />
          <h3>Access</h3>
          <div className="access-actions">
            <button onClick={() => panel("projects")}>
              Projects and trust
            </button>
            {available(project, "connector") && (
              <button onClick={() => panel("connector")}>Connector connection</button>
            )}
          </div>
          <Suspense fallback={<p>Checking Windows helper…</p>}>
            <Machine key={project.id + ":" + project.permission} ctx={ctx} />
          </Suspense>
          <h3>Runtime</h3>
          <div className="row">
            <span>
              {cap?.authenticated
                ? "Signed in to Codex"
                : cap
                  ? "Sign in with Codex to continue"
                  : "Checking Codex…"}
            </span>
            <button onClick={ctx.probe}>
              <RotateCw />
              Check again
            </button>
          </div>
          {cap && (
            <>
              <p>GPT-6.3 Astra · Standard at Medium or higher</p>
              <p>
                Native Persistent ·{" "}
                {cap.persistent ? "Available" : "Unavailable in this runtime"}
              </p>
            </>
          )}
          <ToolSetup ctx={ctx} key={project.id} />
        </>
      )}
      {name === "undo" && (
        <RewindPanel ctx={ctx} initial={ctx.selection?.message} />
      )}
      {["review", "git"].includes(name) && (
        <Suspense fallback={<p>Loading review…</p>}>
          <ReviewPanel
            key={project.id}
            ctx={ctx}
            initial={embedded ? undefined : ctx.selection?.commit}
          />
        </Suspense>
      )}
      {name === "terminal" && (
        <Suspense fallback={<p>Opening the terminal…</p>}>
          <TerminalPanel ctx={ctx} />
        </Suspense>
      )}
      {name === "memory" && <MemoryPanel ctx={ctx} />}
      {name === "projects" && (
        <>
          <Projects ctx={ctx} />
          {!project.personal && (
            <Machine key={project.id + ":" + project.permission} ctx={ctx} />
          )}
        </>
      )}
      {name === "files" && <Files key={project.id} ctx={ctx} />}
      {name === "history" && <WorkHistory ctx={ctx} />}
      {name === "activity" && <Activity ctx={ctx} initial={focus} />}
      {name === "side" && (
        <SideChat
          key={scope.chat + scope.branch + (ctx.sideTarget?.chat ?? "")}
          ctx={ctx}
        />
      )}
      {name === "check" && <Verification ctx={ctx} runs={runs} />}
      {name === "usage" && (
        <>
          {focus && (
            <button onClick={() => ctx.panel("usage")}>Show all turns</button>
          )}
          {!focus && <BatchUsage ctx={ctx} key={project.id} />}
          {attempts.length > 0 && (
            <section className="stack">
              <h3>
                {focus ? "Selected run" : "Current branch"} · {estimate(totals)}
              </h3>
              <p>
                {attempts.length} attempts · {tokenReport(totals)}
              </p>
              {totals.last > 0 && (
                <small>Last usage record · {formatTime(totals.last)}</small>
              )}
              {totals.missing > 0 && (
                <p className="warning">
                  {totals.missing} attempts lack reliable estimates.
                  {totals.measured > 0 &&
                    " Known portion ≈ " +
                      displayCredits(totals.measured) +
                      " credits."}
                </p>
              )}
              {focus && (
                <details>
                  <summary>Check daily limits and other runs</summary>
                  <BatchUsage ctx={ctx} key={project.id} />
                </details>
              )}
              <UsageSummary
                state={state}
                attempts={attempts}
                follow={ctx.follow}
                selected={ctx.selection?.task}
              />
              <details>
                <summary>How estimates work</summary>
                <p>
                  Assumes GPT-6.3 Astra at {standard.speed} speed, {standard.date}. Per
                  million tokens, input costs {standard.input} credits, cached input {standard.cached} and
                  output {standard.output.toLocaleString("en-US")}. Reasoning is part of output. Older receipts use
                  this same assumption. Missing counters or unknown rates
                  prevent an estimate.
                </p>
                <p>
                  Your allowance, billing and service speed can differ. This is
                  a credit equivalent only.
                </p>
              </details>
            </section>
          )}
          {attempts
            .sort(
              (a, b) =>
                Number(b.id === ctx.selection?.attempt) -
                  Number(a.id === ctx.selection?.attempt) || b.at - a.at,
            )
            .map((a) => (
              <section key={a.id}>
                <h3>
                  {a.id === ctx.selection?.attempt ? "Selected · " : ""}
                  {a.role} ·{" "}
                  {localStep(a)
                    ? "Local · No model call"
                    : a.providerLane ? routeLabel(a)
                    : a.resolvedMode === "persistent"
                      ? "Persistent Astra"
                      : a.effort === "ultra" ? a.model + " · Ultra" : a.model + " · Standard · " + a.effort}{" "}
                  · {formatTime(a.at)}
                </h3>
                {a.usageStatus && (
                  <small>
                    Usage counters · {a.usageStatus}
                    {a.usageRecovered && " · Recovered after restart"}
                  </small>
                )}
                {!!a.ownedPaths?.length && (
                  <p>Assigned at start · {a.ownedPaths.join(", ")}</p>
                )}
                <p>
                  {estimate(summarize([a]))} ·{" "}
                  {a.ownedPaths?.length ? a.ownedPaths.join(", ") : "Shared or unrecorded assignment"}
                  {a.revision != null && " · Revision " + a.revision}
                </p>
                {!localStep(a) && (
                  <>
                    <p>
                      Last window {a.context?.toLocaleString() ?? "unknown"} of{" "}
                      {a.window?.toLocaleString() ?? "unknown"}
                    </p>
                    <p>
                      This turn ·{" "}
                      {a.usage?.total_tokens?.toLocaleString() ?? "unknown"}{" "}
                      tokens,{" "}
                      {a.usage?.cached_input_tokens?.toLocaleString() ??
                        "unknown"}{" "}
                      cached
                    </p>
                    <p>{tokenSplit(summarize([a]))}</p>
                    {directBilling(a) && <small>{directBilling(a)}</small>}
                    <p>
                      Thread total ·{" "}
                      {a.cumulative?.total_tokens?.toLocaleString() ??
                        "unknown"}{" "}
                      tokens
                    </p>
                    <p>Compactions · {a.compactions ?? "unknown"}</p>
                  </>
                )}
                {a.checkpoint && (
                  <details>
                    <summary>Continuity checkpoint</summary>
                    <p>
                      {String(
                        state.checkpoints.find((c) => c.id === a.checkpoint)
                          ?.reason ?? "Before dispatch",
                      )}
                    </p>
                    <code>{a.checkpoint}</code>
                    {a.reconstructed && (
                      <p>Started from original local records.</p>
                    )}
                    {a.continuityValid != null && (
                      <p>
                        {a.continuityValid
                          ? "Integrity verified"
                          : "Checkpoint changed"}
                      </p>
                    )}
                  </details>
                )}
              </section>
            ))}
          {!attempts.length && (
            <p>
              {focus
                ? "No usage was reported for this turn."
                : "This chat has no reported usage."}
            </p>
          )}
        </>
      )}
    </Suspense>
  );
  return embedded ? (
    content
  ) : (
    <Dialog
      title={panels[name] ?? name}
      onClose={() => panel("")}
      tools={
        <PanelTools name={name} layout={ctx.layout} close={() => panel("")} />
      }
      wide={[
        "publish",
        "background",
        "activity",
        "history",
        "check",
        "review",
        "git",
        "terminal",
        "game",
        "evidence",
      ].includes(name)}
    >
      {content}
    </Dialog>
  );
}
