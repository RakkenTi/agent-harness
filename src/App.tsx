import { ContextMeter } from "./ContextMeter";
import { BudgetNotice } from "./Budget";
import { ProviderShortcut } from "./ProviderOverview";
import { teamAvailable, useTeamSelection } from "./roblox/team";
import { pluginSetupIntent, safeSetupLine } from "./pluginSetupIntent";
import { Notifications } from "./Notifications";
import { noticeSummary, type NoticeCounts } from "./notice";
import { selectedWindow } from "./usage";
import { ScheduledUpdate, useMaintenance } from "./Updates";
import { canCompactBranch, messageWorker } from "./composerState";
import { DraftQueue } from "./drafts";
import { useReviewInbox, type ReviewDrafts } from "./reviewDrafts";
import { useBoardInbox, type BoardDrafts } from "./BoardDrafts";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  PanelLeft,
  Bell,
  SquarePen,
  Folder,
  History,
  ChevronDown,
  Search,
  Settings2,
  X,
  Minus,
  Square,
  Workflow,
  ListChecks,
  Columns3,
  PanelsTopLeft,
  Boxes,
  LoaderCircle,
  RotateCcw,
  MessageSquare,
  FileText,
} from "lucide-react";
import { Tool, Dialog, DialogNotice, Mark } from "./ui";
import { linkedChoices } from "./Linked";
import { Composer, type Choice } from "./Composer";
import { lazy, Suspense } from "react";
import { commandChoices, useSources } from "./Commands";
import { Panel } from "./Panel";
import { LayoutFrame, useLayout, type Controller, floating } from "./Layout";
import { listen } from "@tauri-apps/api/event";
import { Preview, pickAttachments, useFileChoices } from "./References";
import {
  type Project,
  type Action,
  type Chat,
  type State,
  type Scope,
  type Receipt,
  type Draft,
  type Run,
  type Options,
  type Chip,
  type Capability,
  forChat,
  uuid,
  type SideTarget,
  emptyDraft,
  errorText,
  useWorkspace,
  keep,
  remember,
  submit,
  fresh,
  running,
} from "./model";
import { MiniSwarm } from "./SwarmMap";
import "./swarm.css";
const Timeline = lazy(() =>
  import("./Timeline").then((m) => ({ default: m.Timeline })),
);
const win = getCurrentWindow();
function Chrome({ toggle }: { toggle?: () => void }) {
  return (
    <div className="chrome" data-tauri-drag-region>
      {toggle && (
        <Tool label="Toggle sidebar (Ctrl+B)" onClick={toggle}>
          <PanelLeft />
        </Tool>
      )}
      <span className="wordmark" data-tauri-drag-region>
        <Mark size={17} />
        Agent Harness
      </span>
      <span className="grow" data-tauri-drag-region />
      <Tool label="Minimize" className="win" onClick={() => win.minimize()}>
        <Minus />
      </Tool>
      <Tool
        label="Maximize or restore"
        className="win"
        onClick={() => win.toggleMaximize()}
      >
        <Square />
      </Tool>
      <Tool
        label="Close to tray"
        className="win close"
        onClick={() => win.close()}
      >
        <X />
      </Tool>
    </div>
  );
}
export type Context = {
  askSide?: (
    run: string,
    task?: string,
    message?: string,
    detail?: { attempt?: string; evidence?: string },
  ) => void;
  sideTarget?: SideTarget;
  draftStamp?: number;
  reviewDrafts?: ReviewDrafts;
  boardDrafts?: BoardDrafts;
  sideDraft: (id: string) => Draft;
  saveSide: (at: Scope, d: Draft) => void;
  flushSide: (id: string) => Promise<void>;
  acknowledgeSide: (id: string, sent: Draft) => void;
  follow: (
    run: string,
    intent:
      | "continue"
      | "ask"
      | "review"
      | "revert"
      | "activity"
      | "usage"
      | "check"
      | "diagnostics",
    focus?: { task?: string; attempt?: string; evidence?: string },
  ) => void;
  selection?: {
    task?: string;
    evidence?: string;
    diagnostics?: boolean;
    attempt?: string;
    commit?: string;
    message?: string;
    run?: string;
  };
  layout: Controller;
  state: State;
  scope: Scope;
  project: Project;
  report: (message: string) => void;
  panel: (name: string) => void;
  act: (a: Action, other?: Scope) => Promise<Receipt>;
  navigate: (scope: Scope) => void;
  insert: (text: string) => void;
  drag: (
    chip: Chip,
    x: number,
    y: number,
    step: "move" | "drop" | "cancel",
  ) => void;
  reference: (chip: Chip) => void;
  direct: (id: string) => void;
  inspect: (chip: Chip) => void;
  cap?: Capability;
  probe: () => void;
};
export function App() {
  const { state, error, reconnect } = useWorkspace();
  if (!state)
    return (
      <>
        <Chrome />
        <main className="startup">
          <Mark size={38} />
          {error ? (
            <>
              <p>{error}</p>
              <button className="primary" onClick={reconnect}>
                Retry
              </button>
            </>
          ) : (
            <p>Opening workspace…</p>
          )}
        </main>
      </>
    );
  return <Workspace state={state} fault={error} reconnect={reconnect} />;
}
function initial(state: State) {
  const last = remember<Scope | undefined>("scope", undefined);
  if (last && state.projects.some((p) => p.id === last.project)) {
    const c = state.chats.find((c) => c.id === last.chat);
    if (c && !c.archived && !c.side) return forChat(c);
    if (!c && last.branch !== "side-" + last.chat) return last;
  }
  const chat = state.chats
    .filter((c) => !c.archived && !c.background)
    .sort((a, b) => b.at - a.at)[0];
  return chat ? forChat(chat) : fresh(state.projects[0].id);
}
function Workspace({
  state,
  fault,
  reconnect,
}: {
  state: State;
  fault: string;
  reconnect: () => void;
}) {
  const [active, setActive] = useState(() => initial(state));
  const [side, sidebar] = useState(() =>
    remember("side", window.innerWidth > 720),
  );
  const [jumpSlot, setJumpSlot] = useState<HTMLSpanElement | null>(null);
  const [dialog, setPanel] = useState("");
  const [selection, select] = useState<Context["selection"]>();
  const [batch, alert] = useState("");
  const [batchId, identify] = useState("");
  const [openAlerts, inspect] = useState<string>();
  const [selectedBatch, showBatch] = useState("");
  const [preview, showPreview] = useState<Chip>();
  const [openRelease, release] = useState(false);
  const panel = (name: string) => {
    if (dialog === "settings" && name !== "settings") release(false);
    select(undefined);
    setPanel(name);
  };
  const notesOpened = useCallback(() => release(false), []);
  useEffect(() => {
    if (preview || (dialog && dialog !== "notifications")) return;
    if (openRelease && !dialog) setPanel("settings");
    else if (openAlerts !== undefined) {
      showBatch(openAlerts);
      inspect(undefined);
      setPanel("notifications");
    }
  }, [openRelease, openAlerts, dialog, preview]);
  useEffect(() => {
    if (floating) return;
    const event = listen<{
      counts: NoticeCounts;
      id: string;
      tray: boolean;
    }>("milestones", ({ payload }) => {
      if (!document.hidden && !payload.tray) {
        identify(payload.id ?? "");
        alert(noticeSummary(payload.counts));
      }
    });
    const updates = listen("show-updates", () => {
      alert("");
      release(true);
    });
    const activity = listen<string>("show-activity", ({ payload }) => {
      alert("");
      window.dispatchEvent(new Event("refresh"));
      inspect(payload ?? "");
    });
    return () => {
      void event.then((stop) => stop());
      void activity.then((stop) => stop());
      void updates.then((stop) => stop());
    };
  }, []);
  useEffect(() => {
    if (batch) {
      const timer = setTimeout(() => alert(""), 9000);
      return () => clearTimeout(timer);
    }
  }, [batch]);
  const [cap, capability] = useState<Capability>();
  const [notice, report] = useState("");
  const [drafts, saveDrafts] = useState<Record<string, Draft>>({});
  const [query, search] = useState("");
  const [archived, history] = useState(false);
  const liveDrop = useRef<(ticket: string) => void>(() => {});
  const [filter, focusSearch] = useState(false);
  const scale = state.settings.find((s) => s.id === "global")?.textScale ?? 100;
  useEffect(() => {
    document.documentElement.style.fontSize = String((14 * scale) / 100) + "px";
  }, [scale]);
  const current = state.chats.find((c) => c.id === active.chat);
  const scope =
    current && current.revision >= active.expected ? forChat(current) : active;
  const currentRef = useRef(scope);
  currentRef.current = scope;
  const project =
    state.projects.find((p) => p.id === scope.project) ?? state.projects[0];
  const robloxTeam = useTeamSelection(project, scope.chat);
  const robloxEnabled = !current?.background && !current?.side &&
    teamAvailable(project, state.settings.find((s) => s.id === "global"));
  const reviews = useReviewInbox(state);
  const boards = useBoardInbox(state);
  const tasks = state.runs
    .filter((r) => r.chat === scope.chat)
    .sort((a, b) => a.turn - b.turn);
  const work = tasks.find((r) => running(r.status));
  const recent = state.chats.filter(
    (c) => c.project === scope.project && !c.background,
  );
  const messages = state.messages
    .filter((m) => m.chat === scope.chat)
    .sort((a, b) => a.at - b.at);
  const draft =
    drafts[scope.chat] ??
    state.drafts.find((d) => d.chat === scope.chat) ??
    emptyDraft();
  const activeRank = (r: Run) =>
    r.status === "queued" ? 1 : running(r.status) ? 2 : 0;
  const windowRun = tasks
    .filter(
      (r) =>
        r.project === scope.project &&
        r.branch === scope.branch &&
        !r.background,
    )
    .sort((a, b) => activeRank(b) - activeRank(a) || b.turn - a.turn)[0];
  const attempt = selectedWindow(
    state.attempts,
    scope,
    windowRun?.id ?? "",
    draft.options?.target,
  );
  const owner = state.tasks.find((t) => t.id === attempt?.task);
  const [queue] = useState(
    () =>
      new DraftQueue(
        (at, d) => {
          const privateSetup = !safeSetupLine(d.text) && pluginSetupIntent(d.text)?.issue === "sensitive";
          return submit(at, {
            kind: "draft",
            text: privateSetup ? "" : d.text,
            selection: privateSetup ? [0, 0] : d.selection,
            attachments: d.attachments,
            stamp: d.stamp,
            options: d.options ?? undefined,
            permission: d.permission,
          });
        },
        (chat, d) => saveDrafts((map) => ({ ...map, [chat]: d })),
        report,
      ),
  );
  const layout = useLayout(project.id, report, reviews.store, queue, boards.store);
  const maintenance = useMaintenance(state, queue, report);
  const probeRevision = useRef(0);
  const probe = useCallback(() => {
    const revision = ++probeRevision.current;
    void invoke<Capability>("capabilities", { project: project.id })
      .then((result) => {
        if (revision === probeRevision.current) capability(result);
      })
      .catch((e) => {
        if (revision === probeRevision.current) report(errorText(e));
      });
  }, [project.id]);
  useEffect(() => {
    capability(undefined);
    if (maintenance.ready) probe();
  }, [probe, maintenance.ready]);
  useEffect(() => {
    if (!floating) keep("scope", scope);
  }, [scope.project, scope.chat, scope.expected]);
  useEffect(() => {
    if (!floating) keep("side", side);
  }, [side]);
  useEffect(() => {
    if (!floating) return;
    // Keep the original project visible until its detached edits are resolved.
    const resume = () => {
      if (reviews.store.first() || boards.store.first()) return;
      const s = remember<Scope | undefined>("scope", undefined);
      if (s) setActive(s);
    };
    const sync = (event: StorageEvent) => {
      if (event.key === "agent.v1.scope") resume();
    };
    resume();
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, [reviews.store, reviews.first, boards.store, boards.first]);
  useEffect(() => {
    if (notice) {
      const t = setTimeout(() => report(""), 6000);
      return () => clearTimeout(t);
    }
  }, [notice]);
  const navigate = (to: Scope) => {
    if (to.branch === "side-" + to.chat) {
      report("Open this conversation from Side chat.");
      return;
    }
    setActive(to);
    panel("");
    history(false);
    search("");
    focusSearch(false);
    showPreview(undefined);
    if (window.innerWidth <= 720) sidebar(false);
  };
  const newChat = () => navigate(fresh(scope.project));
  const act = async (action: Action, other: Scope = scope) => {
    try {
      const receipt = await submit(other, action);
      window.dispatchEvent(new Event("refresh"));
      return receipt;
    } catch (e) {
      // Settings show failures inline. A second, timed alert would follow
      // the user into other dialogs even after a successful retry.
      if (action.kind !== "configure") report(errorText(e));
      throw e;
    }
  };
  const cache = (at: Scope, d: Draft) => queue.cache(at, d);
  const insert = (text: string) => {
    const value = draft.text ? draft.text + "\n" + text : text;
    cache(scope, {
      ...draft,
      text: value,
      selection: [value.length, value.length],
      stamp: Math.max(Date.now(), draft.stamp + 1),
    });
    panel("");
  };
  const reference = (chip: Chip) => {
    cache(scope, {
      ...draft,
      attachments: [...draft.attachments, chip],
      stamp: Math.max(Date.now(), draft.stamp + 1),
    });
    panel("");
  };
  async function archive(c: Chat, archived: boolean) {
    try {
      if (archived) await queue.flush(c.project);
      if (archived && boards.store.pending(c.project, c.id)) {
        report("Save or discard the unsaved board changes first.");
        return;
      }
      const unsent = drafts[c.id] ?? state.drafts.find((d) => d.chat === c.id);
      if (archived && unsent && (unsent.text || unsent.attachments.length)) {
        report("Save or clear the draft first.");
        return;
      }
      await act({ kind: "archive", archived }, forChat(c));
      if (!archived) navigate(forChat(c));
      else if (c.id === currentRef.current.chat) newChat();
    } catch {}
  }
  async function clear() {
    try {
      await queue.flush(scope.project);
      if (boards.store.pending(scope.project)) {
        report("Save or discard the unsaved board changes first.");
        return;
      }
      await act({ kind: "clearInactive" });
      if (
        !work &&
        !draft.text &&
        !draft.attachments.length &&
        currentRef.current.chat === scope.chat
      )
        newChat();
    } catch (e) {
      report(errorText(e));
    }
  }
  async function send(d: Draft, options: Options) {
    const receipt = await queue.send(scope, d, () =>
      act({ kind: "send", text: d.text, attachments: d.attachments, options }),
    );
    if (currentRef.current.chat === scope.chat)
      setActive({ ...scope, expected: receipt.revision });
  }
  function command(name: string) {
    if (name === "new") newChat();
    else panel(name);
  }
  const files = useFileChoices(project, draft);
  liveDrop.current = (ticket) => {
    if (document.body.inert) return;
    const files = invoke<Chip[]>("attach", {
      project: scope.project,
      source: "drop",
      ticket,
    });
    void queue.attach(scope, draft, files).catch((e) => report(errorText(e)));
  };
  useEffect(() => {
    if (floating) return;
    const dropped = listen<string>("files-dropped", (e) =>
      liveDrop.current(e.payload),
    );
    return () => {
      void dropped.then((stop) => stop());
    };
  }, []);
  const sources = useSources(project);
  const linked = useMemo(
    () => linkedChoices(state, scope.project),
    [state.links, state.runs, state.projects, scope.project],
  );
  const choices = useMemo<Choice[]>(
    () => [
      ...commandChoices(sources, state.commands, scope.project),
      ...state.chats
        .filter(
          (c) =>
            (c.project === scope.project ||
              state.links.some(
                (l) => l.project === scope.project && l.target === c.project,
              )) &&
            c.id !== scope.chat &&
            !c.background,
        )
        .map((c) => ({
          label: c.title,
          hint: "Chat",
          chip: {
            type: "session" as const,
            id: c.id,
            label: c.title,
            project: c.project,
          },
        })),
      ...files,
    ],
    [
      state.chats,
      state.links,
      files,
      scope.project,
      scope.chat,
      state.commands,
      sources,
    ],
  );
  useEffect(() => {
    if (floating) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !dialog && !preview) {
        focusSearch(false);
        search("");
      }
      if (!e.ctrlKey && !e.metaKey) return;
      const k = e.key.toLowerCase();
      if (["n", "b", "k", ","].includes(k) || e.code === "Backquote")
        e.preventDefault();
      if (k === "n") newChat();
      else if (k === "b") sidebar(!side);
      else if (k === "k") {
        focusSearch(true);
        sidebar(true);
      } else if (k === ",") panel("settings");
      else if (e.code === "Backquote") panel("terminal");
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });
  const drag: Context["drag"] = (chip, x, y, step) => {
    const target = document.querySelector(".composer");
    if (!target) return;
    const box = target.getBoundingClientRect();
    const hit =
      x - window.screenX >= box.left &&
      x - window.screenX <= box.right &&
      y - window.screenY >= box.top &&
      y - window.screenY <= box.bottom;
    target.classList.toggle("drop-here", step === "move");
    target.classList.toggle("drop-ready", step === "move" && hit);
    if (step === "drop" && hit) reference(chip);
  };
  const [sideTarget, pickSide] = useState<SideTarget>();
  const askSide: NonNullable<Context["askSide"]> = (
    id,
    task,
    message,
    detail,
  ) => {
    const r = state.runs.find((x) => x.id === id);
    const c = state.chats.find(
      (x) =>
        x.id === r?.chat && x.branch === r?.branch && !x.side && !x.archived,
    );
    if (!r || !c) {
      report("Open a current main conversation to ask a question.");
      return;
    }
    const prior = remember<SideTarget | undefined>(
      "question." + c.project + "." + c.id + "." + c.branch,
      undefined,
    );
    const next =
      prior &&
      prior.run === id &&
      (prior.task ?? undefined) === task &&
      (prior.message ?? undefined) === message &&
      (prior.attempt ?? undefined) === detail?.attempt &&
      (prior.evidence ?? undefined) === detail?.evidence
        ? prior
        : { run: id, task, message, ...detail, chat: uuid() };
    keep("question." + c.project + "." + c.id + "." + c.branch, next);
    pickSide(next);
    if (scope.chat !== c.id) navigate(forChat(c));
    if (c.project === scope.project && window.innerWidth >= 900 && !floating) {
      panel("");
      layout.dock("side");
    } else panel("side");
  };
  const follow: Context["follow"] = (id, intent, focus) => {
    const run = state.runs.find((r) => r.id === id);
    const chat = state.chats.find(
      (c) => c.id === run?.chat && c.project === run?.project,
    );
    if (!run || !chat) {
      report("This activity has no available session.");
      return;
    }
    if (chat.side) {
      const parent = state.chats.find(
        (c) =>
          c.id === chat.side!.chat &&
          c.project === chat.project &&
          c.branch === chat.side!.branch &&
          !c.archived,
      );
      if (!parent) {
        report("This conversation is no longer available.");
        return;
      }
      const next = { ...chat.side, chat: chat.id };
      keep(
        "question." + parent.project + "." + parent.id + "." + parent.branch,
        next,
      );
      pickSide(next);
      navigate(forChat(parent));
      panel("side");
      return;
    }
    if (intent === "ask") {
      askSide(id);
      return;
    }
    const to = forChat(chat);
    if (
      to.chat !== scope.chat ||
      to.project !== scope.project ||
      to.branch !== scope.branch ||
      intent === "continue"
    )
      navigate(to);
    if (
      intent === "activity" ||
      intent === "usage" ||
      intent === "diagnostics" ||
      intent === "check"
    ) {
      select({ ...focus, run: run.id, diagnostics: intent === "diagnostics" });
      setPanel(intent === "diagnostics" ? "activity" : intent);
    } else if (intent === "review") {
      select({ commit: run.commit });
      setPanel("review");
    } else if (intent === "revert") {
      const at = state.messages.find(
        (m) => m.run === id && m.role === "assistant",
      );
      if (!at) {
        report("Review this change under Git changes.");
        return;
      }
      select({ message: at.id });
      setPanel("undo");
    }
  };
  const ctx: Context = {
    reviewDrafts: reviews.store,
    boardDrafts: boards.store,
    draftStamp: draft.stamp,
    sideDraft: (id) => {
      const saved = state.drafts.find(
        (d) =>
          d.chat === id &&
          d.project === scope.project &&
          d.branch === "side-" + id,
      );
      const local = drafts[id];
      if (!local) return saved ?? emptyDraft();
      return saved && saved.stamp > local.stamp ? saved : local;
    },
    acknowledgeSide: (id, sent) =>
      saveDrafts((map) => {
        const current = map[id];
        if (current && (current.stamp > sent.stamp ||
            (current.stamp === sent.stamp && current.text !== sent.text))) return map;
        return { ...map, [id]: { ...emptyDraft(), stamp: sent.stamp } };
      }),
    saveSide: cache,
    flushSide: (id) => queue.flush(scope.project, id),
    askSide,
    sideTarget:
      sideTarget &&
      tasks.some((r) => r.id === sideTarget.run && r.branch === scope.branch)
        ? sideTarget
        : undefined,
    follow,
    selection,
    drag,
    layout,
    state,
    scope,
    project,
    report,
    panel,
    act,
    navigate,
    insert,
    reference,
    direct: (id) => {
      cache(
        scope,
        messageWorker(draft, project.trusted, project.permission, id),
      );
      panel("");
    },
    inspect: showPreview,
    cap,
    probe,
  };
  const found = recent
    .filter(
      (c) =>
        c.archived === archived &&
        (!query ||
          c.title.toLowerCase().includes(query.toLowerCase()) ||
          state.messages.some(
            (m) =>
              m.chat === c.id &&
              m.text.toLowerCase().includes(query.toLowerCase()),
          )),
    )
    .sort((a, b) => b.at - a.at);
  if (floating)
    return (
      <>
        <LayoutFrame ctx={ctx}>{null}</LayoutFrame>
        {notice && (
          <div role="alert" className="toast">
            {notice}
          </div>
        )}
      </>
    );
  const warning = maintenance.quitNotice &&
    (!notice || notice === maintenance.quitBlock) ? (
    maintenance.quitNotice
  ) : notice ? (
    <div role="alert" className="toast">
      {notice}
      <Tool label="Dismiss" onClick={() => report("")}>
        <X />
      </Tool>
    </div>
  ) : null;
  return (
    <DialogNotice.Provider value={warning}>
      <div className={"app " + (side ? "expanded" : "collapsed")}>
        {maintenance.overlay}
        <Chrome toggle={() => sidebar(!side)} />
        <aside aria-hidden={!side} inert={!side}>
          <button
            className="project"
            title="Switch project"
            onClick={() => panel("projects")}
          >
            <Folder />
            <span className="ellipsis">{project.name}</span>
            <ChevronDown />
          </button>
          <button className="new" onClick={newChat}>
            <SquarePen />
            New chat<kbd>Ctrl N</kbd>
          </button>
          <button onClick={() => focusSearch(!filter)}>
            <Search />
            Search chats<kbd>Ctrl K</kbd>
          </button>
          {filter && (
            <input
              className="search"
              autoFocus
              value={query}
              onChange={(e) => search(e.target.value)}
              placeholder="Search messages"
              aria-label="Search messages"
            />
          )}
          <div className="subhead">
            <span>{archived ? "Archived chats" : "Recent chats"}</span>
            <span className="grow" />
            {found.length > 0 && !archived && (
              <button title="Archive inactive chats" onClick={clear}>
                Clear
              </button>
            )}
            <Tool
              label={archived ? "Show recent chats" : "Archived chats"}
              onClick={() => history(!archived)}
            >
              <History />
            </Tool>
          </div>
          <nav>
            {found.map((c) => {
              const busy = state.runs.some(
                (r) => r.chat === c.id && running(r.status),
              );
              const unsent =
                drafts[c.id] ?? state.drafts.find((v) => v.chat === c.id);
              return (
                <div
                  key={c.id}
                  className={
                    "chat-link " + (c.id === scope.chat ? "selected" : "")
                  }
                >
                  <button
                    title={c.title}
                    onClick={() =>
                      archived ? archive(c, false) : navigate(forChat(c))
                    }
                  >
                    {busy ? (
                      <LoaderCircle className="spin" />
                    ) : unsent && (unsent.text || unsent.attachments.length) ? (
                      <FileText />
                    ) : null}
                    <span className="ellipsis">{c.title}</span>
                  </button>
                  <Tool
                    label={archived ? "Restore chat" : "Archive chat"}
                    onClick={() => archive(c, !archived)}
                  >
                    {archived ? <RotateCcw /> : <X />}
                  </Tool>
                </div>
              );
            })}
            {state.drafts
              .filter(
                (d) =>
                  d.project === scope.project &&
                  !archived &&
                  d.branch !== "side-" + d.chat &&
                  !state.chats.some((c) => c.id === d.chat) &&
                  (d.text || d.attachments.length),
              )
              .map((d) => (
                <button
                  className="scratch"
                  key={d.chat}
                  onClick={() =>
                    navigate({
                      project: d.project,
                      chat: d.chat,
                      branch: d.branch,
                      expected: 0,
                    })
                  }
                >
                  <FileText />
                  <span className="ellipsis">{d.text || "Draft"}</span>
                </button>
              ))}
            {!found.length && archived && (
              <p className="empty">No archived chats</p>
            )}
            {!found.length && query && (
              <p className="empty">No matching chats</p>
            )}
          </nav>
          <div className="tail">
            <ProviderShortcut project={project.id} open={() => panel("providers")} />
            <button onClick={() => panel("board")}>
              <Columns3 />
              Task board
            </button>
            <button onClick={() => panel("activity")}>
              <Workflow />
              Activity
            </button>
            <button onClick={() => panel("history")}>
              <History />
              History
            </button>
            <button onClick={() => panel("check")}>
              <ListChecks />
              Verification
            </button>
            <button onClick={() => panel("settings")}>
              <Settings2 />
              Settings
            </button>
          </div>
        </aside>
        <LayoutFrame ctx={ctx}>
          <main className={messages.length === 0 ? "blank" : ""}>
            <header className="chat-head">
              {!side && (
                <button className="compact" onClick={() => panel("projects")}>
                  <Folder />
                  {project.name}
                  <ChevronDown />
                </button>
              )}
              {current && <span className="ellipsis">{current.title}</span>}
              <span className="grow" />
              {reviews.first && (
                <button data-pending-review onClick={() => follow(reviews.first!, "check")}>
                  Unsent feedback
                </button>
              )}
              {boards.first && (
                <button
                  data-pending-board
                  onClick={() => {
                    const at = boards.store.first();
                    if (!at) return;
                    navigate(at);
                    panel("board");
                  }}
                >
                  Unsaved board changes
                </button>
              )}
              <ScheduledUpdate state={state} open={() => release(true)} />
              <Tool label="Work notifications" onClick={() => inspect("")}>
                <Bell />
              </Tool>
              {windowRun && (
                <Tool
                  label="Ask in side chat"
                  onClick={() => askSide(windowRun.id)}
                >
                  <MessageSquare />
                </Tool>
              )}
              {work?.mode === "swarm" && (
                <MiniSwarm
                  run={work}
                  tasks={state.tasks.filter((task) => task.run === work.id)}
                  open={() => follow(work.id, "activity")}
                />
              )}
              <span ref={setJumpSlot} className="jump-slot" />
              {!side && (
                <Tool label="New chat (Ctrl+N)" onClick={newChat}>
                  <SquarePen />
                </Tool>
              )}
              {robloxEnabled && (
                <Tool label="Roblox Studio controls" className="roblox-chat-link" onClick={() => panel("roblox")}>
                  <Boxes />
                </Tool>
              )}
              <Tool label="Workspace tools" onClick={() => panel("tools")}>
                <PanelsTopLeft />
              </Tool>
            </header>
            {fault && (
              <div className="fault">
                {fault}
                <button onClick={reconnect}>Reconnect</button>
              </div>
            )}
            {messages.length === 0 ? (
              <div className="welcome">
                <Mark size={42} />
                <h1>What are we working on?</h1>
              </div>
            ) : (
              <Suspense
                fallback={
                  <div
                    className="grow"
                    aria-busy="true"
                    aria-label="Opening conversation"
                  />
                }
              >
                <Timeline
                  key={scope.chat}
                  ctx={ctx}
                  messages={messages}
                  runs={tasks}
                  jumpSlot={jumpSlot}
                />
              </Suspense>
            )}
            <div className="compose-wrap">
              <BudgetNotice
                ctx={ctx}
                run={windowRun}
                draft={Boolean(
                  draft.text.trim() &&
                  !draft.options?.target &&
                  (robloxTeam?.active ||
                    draft.options?.mode === "swarm" ||
                    draft.options?.mode === "auto" ||
                    draft.options?.access === "write" ||
                    draft.options?.astra === "persistent"),
                )}
              />
              {queue.sending(scope.chat) && (
                <small className="saving">Saving request…</small>
              )}
              <Composer
                key={scope.chat}
                linked={linked}
                chatKey={scope.chat}
                draft={draft}
                onDraft={(d) => cache(scope, d)}
                send={send}
                report={report}
                choices={choices}
                command={command}
                trusted={project.trusted}
                robloxEnabled={robloxEnabled}
                pluginProject={project}
                projectRoot={project.root}
                projectId={project.id}
                projectName={project.name}
                ultra={cap?.ultra}
                openProjects={() => panel("projects")}
                currentRun={windowRun}
                workerLimit={Math.min(
                  project.workers ?? 32,
                  state.settings.find((s) => s.id === "global")?.workers ?? 4,
                )}
                permission={project.permission}
                canCompact={canCompactBranch(
                  scope,
                  project.permission,
                  messages,
                  tasks,
                  state.attempts,
                )}
                inspect={showPreview}
                attach={(source) =>
                  queue.attach(scope, draft, pickAttachments(scope, source))
                }
                busy={Boolean(work)}
                stop={() =>
                  work &&
                  void act({
                    kind: "control",
                    run: work.id,
                    command: "cancel",
                  }).catch(() => {})
                }
                context={
                  <ContextMeter
                    a={attempt}
                    owner={
                      owner
                        ? "Worker " +
                          owner.number +
                          " · " +
                          (owner.specialty || owner.role)
                        : "Current chat"
                    }
                    open={() => {
                      select({ run: windowRun?.id, attempt: attempt?.id });
                      setPanel("usage");
                    }}
                  />
                }
              />
              {cap &&
                (!cap.authenticated || !cap.tools.codex || !cap.supported) && (
                  <button className="blocked" onClick={() => panel("settings")}>
                    Codex needs attention · Open settings
                  </button>
                )}
            </div>
          </main>
        </LayoutFrame>
        {dialog === "notifications" ? (
          <Notifications key={selectedBatch} ctx={ctx} batch={selectedBatch} />
        ) : dialog && (
          <Panel
            key={dialog}
            name={dialog}
            ctx={ctx}
            onNotesOpened={openRelease ? notesOpened : undefined}
          />
        )}
        {preview && (
          <Preview
            ctx={ctx}
            chip={preview}
            draft={draft}
            close={() => showPreview(undefined)}
            replace={(chip) => {
              const exists = draft.attachments.includes(preview);
              if (exists)
                cache(scope, {
                  ...draft,
                  attachments: draft.attachments.map((c) =>
                    c === preview ? chip : c,
                  ),
                  stamp: Math.max(Date.now(), draft.stamp + 1),
                });
              else reference(chip);
            }}
          />
        )}
        {!warning && batch && !dialog && !preview && (
          <div className="toast" role="status">
            {batch}
            {batch === "Verified update available" ? (
              <button
                onClick={() => {
                  alert("");
                  release(true);
                }}
              >
                View release notes
              </button>
            ) : (
              <button
                onClick={() => {
                  alert("");
                  inspect(batchId);
                }}
              >
                Inspect work
              </button>
            )}
            <Tool label="Dismiss notification" onClick={() => alert("")}>
              <X />
            </Tool>
          </div>
        )}
        {!dialog && !preview && warning}
      </div>
    </DialogNotice.Provider>
  );
}
