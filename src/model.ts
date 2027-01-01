import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";

export type Scope = {
  project: string;
  chat: string;
  branch: string;
  expected: number;
};
export type Lane = {
  dailyTokens: number;
  reserve: number;
  temporaryReserve: number;
  until: number;
};
export type UsagePlan = { mode: string; assigned: Lane; proactive: Lane };
export type GoalPolicy = {
  allowed: string[];
  within: string[];
  exclude: string[];
  boundaries: string;
};
export type Goal = {
  schedule?: { afterHours: number; intervalHours: number; total: number; windowHours?: number } | null;
  windowUntil?: number | null;
  windowExpired?: boolean;
  started?: number;
  nextAt?: number | null;
  previous?: string;
  id: string;
  project: string;
  version: number;
  category: string;
  objective: string;
  paths: string[];
  checks: string[];
  priority: string;
  status: string;
  reason?: string;
  run?: string;
  at: number;
};
export type OperatingPolicy = {
  profile: string;
  customWorkers: number;
  cpu: number;
  gpu: number;
  memoryMib: number;
  foreground: string[];
  alternate: string;
  awake: string[];
  alerts: string[];
  quiet: boolean;
  start: number;
  end: number;
  suppressFullscreen: boolean;
};
export type Preferences = {
  autoTools?: boolean | null;
  toolUpdates?: boolean | null;
  usagePlan?: UsagePlan;
  preferencesRevision?: number;
  workers?: number;
  threshold?: number;
  effort?: string;
  roleEffort?: Record<string, string>;
  denied?: string[];
};
export type Project = Preferences & {
  plugins?: Record<string, boolean>;
  extensionMatch?: boolean;
  extensionDigest?: string;
  provider?: { id?: string; name?: string; api?: number; digest?: string; version?: string; error?: string; connector?: {name:string;origin:string}; destination?: string; capabilities?: string[] };
  connectorRequiresMatch?: boolean;
  folderId?: string;
  proactive?: boolean;
  proactiveVersion?: number;
  proactivePolicy?: GoalPolicy;
  connector?: boolean;
  connectorTaskAccess?: boolean;
  connectorRevision?: number;
  connectorInterval?: number;
  connectorLast?: number;
  connectorDue?: number;
  connectorError?: string;
  applyWriting?: boolean;
  syncWriting?: boolean;
  feedback?: boolean;
  id: string;
  name: string;
  root: string;
  trusted: boolean;
  permission: number;
  personal?: boolean;
  group?: string;
  files?: number;
  indexError?: string;
  indexing?: boolean;
  indexed?: number;
  git?: boolean;
  kind?: string;
};
export type SideTarget = {
  chat: string;
  run: string;
  task?: string;
  message?: string;
  attempt?: string;
  evidence?: string;
};
export type Chat = {
  side?: SideTarget & { branch: string; permission: number };
  nameVersion?: number;
  id: string;
  branch: string;
  project: string;
  revision: number;
  title: string;
  archived: boolean;
  at: number;
  background?: boolean;
};
export type Chip = {
  type: "session" | "file" | "folder" | "attachment";
  id: string;
  label: string;
  project?: string;
  range?: string;
  full?: boolean;
  preview?: string;
  digest?: string;
  mime?: string;
  snapshot?: string;
};
export type Draft = {
  text: string;
  attachments: Chip[];
  selection: [number, number];
  stamp: number;
  options?: Pick<
    Options,
    | "mode"
    | "count"
    | "access"
    | "priority"
    | "route"
    | "target"
    | "effort"
    | "strategy"
    | "strategySlots"
    | "astra"
    | "workerModes"
    | "provider"
  > | null;
  permission?: number;
};
export const emptyDraft = (): Draft => ({
  text: "",
  attachments: [],
  selection: [0, 0],
  stamp: 0,
});
export type AstraMode = "auto" | "standard" | "persistent";
export type Prerequisite = {
  project: string;
  run: string;
  revision: number;
  permission: number;
};
export type ProviderSelection = { team?: string; order?: string[]; revision: number };
export type Options = {
  hub?: { work: string; fence: number };
  textResearch?: boolean;
  robloxTeam?: boolean;
  reviewRoutes?: boolean;
  provider?: ProviderSelection;
  permission?: number;
  after?: Prerequisite;
  astra?: AstraMode;
  workerModes?: Record<string, AstraMode>;
  mode: "auto" | "solo" | "swarm";
  strategy?: "automatic" | "fast" | "autonomous" | "quality" | "economy" | "custom";
  strategySlots?: number;
  count: number;
  access: "read" | "write";
  priority: string;
  route: string;
  target?: string;
  paths?: string[];
  checks?: string[];
  effort: string;
};
export type BlockedKind = "authentication" | "permission" | "connection" | "unavailable" | "other";
export type Message = {
  targets?: string[] | null;
  branch?: string;
  local?: boolean;
  pluginStatus?: boolean;
  connectorLookup?: boolean;
  blocked?: boolean;
  blockedKind?: BlockedKind;
  sideSnapshot?: {
    at: number; revision: number; seq: number; workers?: string[];
    assignments?: [string, string | null, number | null][];
  };
  revision: number;
  id: string;
  project: string;
  chat: string;
  run?: string;
  at: number;
  role: "user" | "assistant";
  text: string;
  attachments?: Chip[];
  pinned?: boolean;
};
export type Release = {
  id: string;
  project: string;
  status: string;
  reason: string;
  at: number;
  label: string;
  wakeAt?: number;
  commit?: string;
  started?: number;
  receipt?: string;
  milestones: { run: string; revision: number }[];
  refinement?: { run: string; revision: number };
};
export type Run = {
  blockedKind?: BlockedKind;
  attachments?: Chip[];
  side?: unknown;
  recovery?: { commit: string; paths: string[] };
  reverse?: unknown[];
  writerChange?: string;
  options?: Options;
  mode?: string;
  count?: number;
  routingReason?: string;
  editing?: boolean;
  permission?: number;
  updated?: number;
  origin?: string;
  commit?: string;
  testedTree?: string;
  reviewedAssets?: Record<string, string>;
  reviewedMoves?: Record<string, string>;
  id: string;
  project: string;
  chat: string;
  branch: string;
  objective: string;
  status: string;
  at: number;
  reason: string;
  revision: number;
  turn: number;
  technical: string;
  user: string;
  publication: string;
  writing: string;
  background?: boolean;
};
export type Task = Preferences & {
  blockedKind?: BlockedKind;
  routeReview?: boolean;
  briefRevision?: number;
  provider?: ProviderSelection;
  branch?: string;
  committing?: boolean;
  dependencyCancelled?: boolean;
  retryCollection?: unknown;
  apiCheckpoint?: string | null;
  attempt?: string;
  researchReceipt?: { from: string; previous: string; bytes: number } | null;
  patch?: { touched?: string[] };
  specialty?: string;
  requester?: string;
  team?: number;
  at?: number;
  capacityAt?: number;
  usageWait?: {
    kind: 'subscription' | 'credits';
    automatic: boolean;
    resetAt?: number | null;
    manual?: boolean;
    lane?: string;
    routed?: boolean;
    lastProbe?: number;
    verifiedLane?: string | null;
    checkedAt?: number | null;
    verifiedUntil?: number | null;
  };
  astra?: AstraMode;
  resolvedMode?: AstraMode;
  ultra?: boolean;
  modeReason?: string;
  number: number;
  objective: string;
  worker: string;
  criteria: string[];
  dependencies: string[];
  id: string;
  chat: string;
  project: string;
  run: string;
  role: string;
  status: string;
  revision: number;
  attempts: number;
  reason: string;
  paths: string[];
  priority: string;
  tree?: string;
};
export type Attempt = {
  workerMedia?:
    | { writeReadback: true; outputFolders: number; partial: boolean; readableTools?: string[] }
    | { writeReadback: null; status: "unconfirmed" };
  mediaSetup?: {
    assignment?: string;
    blender?: { fileVersion?: number[]; pinned?: boolean };
    encoder?: { reused?: boolean; source?: string; probe?: string };
  };
  worker?: string;
  usagePermission?: number;
  usageBoundary?: { roots?: string[]; thread?: string; runtimeTurn?: string; writable?: boolean; startedTurns?: number; promptBytes?: number };
  providerLane?: string;
  directReservation?: number;
  directSent?: number;
  directChargeMicros?: number | null;
  researchOutput?: boolean;
  researchToolEvent?: boolean;
  providerReason?: string;
  revision?: number;
  proactive?: boolean;
  usageStatus?: "partial" | "reset" | "missing" | "complete";
  usageRecovered?: boolean;
  ownedPaths?: string[];
  ended?: number;
  firstOutput?: number;
  promptBytes?: number;
  localCollection?: boolean;
  localStep?: boolean;
  blockedKind?: BlockedKind;
  tools?: {
    timing?: {
      timed: number;
      untimed: number;
      busyMs: number;
      waitMs: number;
      reportedFrames: number;
      reportedMs: number;
      readBytes: number;
      duplicateReads: number;
      duplicateBytes: number;
    };
    groups: Record<string, [number, number, number, number]>;
    recent: {
      key: string;
      tool: string;
      readTag?: string;
      readBytes?: number;
      ms?: number;
      at: number;
      failed: boolean;
      outcomeKnown?: boolean;
      repeated: boolean;
      repeatedFailure?: boolean;
      failureCategory?: string;
    }[];
    truncated?: boolean;
  };
  workload?: {
    lastOutputGrowthMs?: number;
    frame?: number;
    frames?: number;
    processes: number;
    cpuMs: number;
    written: number;
    peakBytes?: number;
    gpu?: number;
    vram?: number;
    observed: number;
    progress?: string;
  };
  exitCode?: number;
  branch?: string;
  resumeVersion?: string;
  historyThrough?: string;
  rate?: string;
  sampledAt?: number;
  runtimeTurn?: string;
  runtimeSandbox?: string;
  resolvedMode?: AstraMode;
  runtimeSelector?: string;
  runtimeModel?: string;
  modeReason?: string;
  role: string;
  reason?: string;
  checkpoint?: string;
  reconstructed?: boolean;
  continuityValid?: boolean;
  id: string;
  project: string;
  chat: string;
  task: string;
  run: string;
  model: string;
  effort: string;
  pid?: number;
  thread?: string;
  status: string;
  at: number;
  updated?: number;
  text?: string;
  usage?: Usage;
  cumulative?: Usage;
  context?: number;
  window?: number;
  compactions?: number;
};
type Usage = {
  total_tokens?: number;
  reasoning_output_tokens?: number;
  input_tokens?: number;
  cached_input_tokens?: number;
  output_tokens?: number;
};
export type RecordRow = {
  id: string;
  project?: string;
  chat?: string;
  at?: number;
  run?: string;
  [key: string]: unknown;
};
export type MemoryChange = {
  op: string;
  entry?: string;
  key?: string;
  text?: string;
  source?: string;
  confirmed?: boolean;
  layer?: string;
  target?: string;
  pinned?: boolean;
};
export type Memory = Required<Omit<MemoryChange, "op" | "entry">> & {
  id: string;
  status: string;
  project: string;
  chat: string;
  version: number;
  at: number;
  stale?: boolean;
  contradiction?: string;
  previous?: string;
  provenance: string;
};
export type Settings = RecordRow &
  Preferences & {
    tray?: boolean;
    pluginSafeMode?: boolean;
    maintenancePending?: boolean;
    awaySince?: number;
    returnedAt?: number;
    environment?: OperatingPolicy;
    textScale?: number;
    resumeAssigned: boolean;
    resumeProactive: boolean;
    notify: boolean;
    keepAwake: boolean;
    workers: number;
    threshold: number;
    pauseProactive?: boolean;
    updates: string;
    usage: string;
    performance: string;
  };
export type ApplicationUpdate = {
  id: string;
  channel?: "stable" | "experimental";
  paused?: boolean;
  rollback?: string;
  after?: {
    run: string;
    revision: number;
    permission?: number;
    project: string;
    chat: string;
    branch: string;
  };
  notice?: string;
  sourceError?: string;
  result?: string;
  lastCheck?: number;
  lastTicket?: string;
  until?: number;
  waiting?: string;
  approved?: string;
  pending?: { version: string; notes: string; transition?: { series: number }; artifact?: { sha256: string } };
  previous?: { version: string; ticket: string };
  pendingSeries?: number;
  quarantined?: string[];
  history?: { at: number; message: string }[];
};
export type State = {
  seq: number;
  version: string;
  projects: Project[];
  chats: Chat[];
  drafts: (Draft & Chat & { chat: string })[];
  messages: Message[];
  runs: Run[];
  tasks: Task[];
  attempts: Attempt[];
  settings: Settings[];
  activity: {
    attempt?: string;
    tool?: string;
    severity?: string;
    id: string;
    project: string;
    chat: string;
    run: string;
    at: number;
    label: string;
    text: string;
    task?: string;
  }[];
  connector: RecordRow[];
  writing: RecordRow[];
  captures: RecordRow[];
  evidence: RecordRow[];
  decisions: RecordRow[];
  board?: import("./boardModel").Card[];
  commands: RecordRow[];
  memory: Memory[];
  links: RecordRow[];
  artifacts: RecordRow[];
  effects: RecordRow[];
  approvals: RecordRow[];
  checkpoints: RecordRow[];
  goals: Goal[];
  plans: RecordRow[];
  reviews: RecordRow[];
  inbox: RecordRow[];
  comments: RecordRow[];
  notifications: RecordRow[];
  updates: ApplicationUpdate[];
  releases: Release[];
  versions: RecordRow[];
  receipts: RecordRow[];
};
export type Action =
  | { kind: "renameSide"; chat: string; expected: number; nameVersion: number; title: string }
  | { kind:"broadcast"; run:string; revision:number; permission:number; access:"read"|"write"; members:{id:string;revision:number}[]; text:string }
  | {
      kind: "askSide";
      question: SideTarget & {
        draftStamp?: number;
        expected: number;
        revision: number;
        text: string;
        model: boolean;
      };
    }
  | { kind: "publication"; change: { entry: string; op: string } }
  | { kind: "goal"; change: Record<string, unknown> }
  | { kind: "decision"; change: Record<string, unknown> }
  | { kind: "board"; change: Record<string, unknown> }
  | { kind: "boardRevisions"; change: {
      permission: number;
      items: {entry: string; version: number; task: string; revision: number; commit: string; text: string; paths: string[]}[];
    } }
  | { kind: "boardWorker"; change: {
      entry: string; version: number; permission: number;
      task: string; revision: number; worker: string; status: string;
    } & ({specialty: string} | {provider: ProviderSelection} | {exchange: {task:string; worker:string; status:string; revision:number}}) }
  | ({ kind: "memory" } & MemoryChange)
  | { kind: "setMode"; task: string; revision: number; mode: AstraMode }
  | { kind: "setProvider"; task: string; revision: number; provider: ProviderSelection; checkpoint?: string }
  | {
      kind: "command";
      name: string;
      template: string;
      workspace: boolean;
      remove: boolean;
    }
  | {
      kind: "configure";
      target: string;
      key: string;
      value: unknown;
      version: number;
    }
  | ({ kind: "draft" } & Draft)
  | { kind: "send"; text: string; attachments: Chip[]; options: Options }
  | { kind: "archive"; archived: boolean }
  | { kind: "clearInactive" }
  | { kind: "pin"; message: string }
  | { kind: "addProject"; root: string }
  | { kind: "link"; target: string; enabled: boolean }
  | { kind: "group"; name: string }
  | { kind: "revert"; run: string; path: string; hunk?: number; digest: string }
  | { kind: "rewind"; message: string; include: boolean }
  | {
      kind: "comment";
      task: string;
      path: string;
      revision: string;
      line: number;
      text: string;
    }
  | { kind: "fork"; message: string; include: boolean }
  | { kind: "replayMessage"; message: string; edit: boolean; restore: boolean }
  | { kind: "control"; run: string; task?: string; command: string }
  | { kind: "resumeRoutes"; run: string; reviews: { task: string; stamp: string }[] }
  | {
      kind: "feedback";
      run: string;
      revision: number;
      verdict: "accept" | "changes" | "regression";
      text: string;
      paths: string[];
    };
export type Receipt = {
  operation: string;
  chat: string;
  branch: string;
  revision: number;
  run?: string;
  project?: string;
};
export type ToolInfo = {
  owner: "external" | "harness" | "missing";
  path?: string;
  version?: string;
  hash?: string;
  error?: string;
};
export type Capability = {
  inventory?: Record<string, ToolInfo>;
  sourceError?: string;
  persistent?: boolean;
  ultra?: boolean;
  model: string;
  tools: Record<string, { version?: string; error?: string; path: string }>;
  available: string[];
  authenticated: boolean;
  supported: boolean;
  window?: number;
  efforts?: string[];
};
export const uuid = () => crypto.randomUUID();
export const fresh = (project: string): Scope => ({
  project,
  chat: uuid(),
  branch: uuid(),
  expected: 0,
});
export const forChat = (c: Chat): Scope => ({
  project: c.project,
  chat: c.id,
  branch: c.branch,
  expected: c.revision,
});
export const running = (s: string) =>
  [
    "queued",
    "working",
    "verifying",
    "redirecting",
    "pausing",
    "stopping",
  ].includes(s);
export function remember<T>(key: string, fallback: T): T {
  try {
    return (
      JSON.parse(localStorage.getItem("agent.v1." + key) ?? "null") ?? fallback
    );
  } catch {
    return fallback;
  }
}
export function keep(key: string, value: unknown) {
  localStorage.setItem("agent.v1." + key, JSON.stringify(value));
}
export const errorText = (e: unknown) =>
  e instanceof Error ? e.message : String(e);
export const formatTime = (at: number) =>
  new Date(at).toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
type Update = {
  after: number;
  seq: number;
  snapshot?: State;
  events: { seq: number }[];
  changes: {
    kind: Exclude<keyof State, "seq" | "version">;
    key: string;
    row: { id: string } | null;
  }[];
};
export function merge(current: State, update: Update): State {
  if (update.snapshot)
    return update.snapshot.seq >= current.seq ? update.snapshot : current;
  if (current.seq >= update.seq) return current;
  if (
    current.seq !== update.after ||
    update.events.length !== update.seq - update.after ||
    update.events.some((v, i) => v.seq !== current.seq + i + 1)
  )
    throw Error("Missing events");
  const next = { ...current, seq: update.seq };
  const changed = new Set<string>();
  for (const { kind, key, row } of update.changes) {
    if (!changed.has(kind)) {
      Object.assign(next, { [kind]: [...(current[kind] ?? [])] });
      changed.add(kind);
    }
    const list: { id: string }[] = next[kind]!;
    const i = list.findIndex((v) => v.id === key);
    if (row) {
      if (i === -1) list.push(row);
      else list[i] = row;
    } else if (i !== -1) list.splice(i, 1);
  }
  return next;
}

export async function submit(scope: Scope, action: Action, id = uuid()) {
  const request = { ...scope, id, action };
  return invoke<Receipt>("dispatch", { request });
}
export function useWorkspace() {
  const [state, setState] = useState<State>();
  const [error, setError] = useState("");
  const [epoch, reset] = useState(0);
  useEffect(() => {
    let current: State | undefined,
      closed = false,
      loading = false,
      again = false;
    async function refresh() {
      if (loading) {
        again = true;
        return;
      }
      loading = true;
      try {
        const after = current?.seq ?? -1;
        let next: State;
        if (!current) next = await invoke<State>("snapshot");
        else {
          const update = await invoke<Update>("replay", { after });
          try {
            next = merge(current, update);
          } catch {
            next = await invoke<State>("snapshot");
          }
        }
        if (!closed && (!current || next.seq >= current.seq)) {
          current = next;
          setState((old) => (old && old.seq >= next.seq ? old : next));
          setError("");
        }
      } catch (e) {
        if (!closed) setError(errorText(e));
      } finally {
        loading = false;
        if (again && !closed) {
          again = false;
          void refresh();
        }
      }
    }
    void refresh();
    const changed = listen<number>("changed", (e) => {
      if (e.payload !== (current?.seq ?? -1)) void refresh();
    });
    const faults = listen<string>("fault", (e) => {
      if (!closed) setError(e.payload);
    });
    const timer = setInterval(refresh, 3500);
    window.addEventListener("focus", refresh);
    window.addEventListener("refresh", refresh);
    return () => {
      closed = true;
      clearInterval(timer);
      void changed.then((unlisten) => unlisten());
      void faults.then((unlisten) => unlisten());
      window.removeEventListener("focus", refresh);
      window.removeEventListener("refresh", refresh);
    };
  }, [epoch]);
  return { state, error, reconnect: () => reset((n) => n + 1) };
}

/** Keep the original reason in diagnostics, including the old thresholds. */
export function budgetReason(
  reason: string,
  settings?: Settings,
  background = false,
) {
  const prior =
    /^(Worker|Run) token budget reached \(\d+ of (\d+)(?:, including cached input| total tokens including cached input| uncached input and output tokens)\)\./.exec(
      reason,
    );
  if (!prior || background) return reason;
  const worker = prior[1] === "Worker";
  const current = settings?.[worker ? "workerTokens" : "runTokens"];
  if (current != null && current !== 0) return reason;
  return (
    "The previous " +
    prior[1].toLowerCase() +
    " limit stopped this attempt. Retry reuses retained work. The current setting allows this chat to continue."
  );
}
