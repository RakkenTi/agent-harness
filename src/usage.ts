import type { Attempt, Scope } from "./model";
// Stored on each attempt. Receipts without a version use the disclosed legacy assumption.
export const rate = "openai-astra-standard-2026-12-30";
const rates = {
  [rate]: {
    provider: "OpenAI",
    model: "gpt-6.3-astra",
    speed: "Standard",
    basis: "ChatGPT credit equivalent",
    date: "30 Dec 2026",
    input: 200,
    cached: 10,
    output: 1000,
  },
};
export const standard = rates[rate];
const twoPlaces = new Intl.NumberFormat("en-US", {
  minimumFractionDigits: 2,
  maximumFractionDigits: 2,
  useGrouping: false,
});
export function displayCredits(value: number) {
  return value > 0 && value < 0.01 ? "<0.01" : twoPlaces.format(value);
}
export function selectedWindow(
  attempts: Attempt[],
  scope: Scope,
  run: string,
  task?: string,
) {
  return attempts
    .filter(
      (a) =>
        a.project === scope.project &&
        a.chat === scope.chat &&
        a.branch === scope.branch &&
        a.run === run &&
        (!task || a.task === task),
    )
    .sort((a, b) => b.at - a.at)[0];
}
function valid(x: unknown): x is number {
  return typeof x === "number" && Number.isSafeInteger(x) && x >= 0;
}
// The queue stamps a default rate before routing. An API lane can use the
// same model ID, so the stamped rate alone cannot establish eligibility.
function standardEquivalent(a: Attempt) {
  return (
    (!a.providerLane ||
      a.providerLane === "native" ||
      /^chatgpt-astra(?:-high|-xhigh|-max|-ultra|-persistent)?$/.test(
        a.providerLane,
      )) &&
    (a.runtimeModel || a.model) === standard.model &&
    (!a.rate || a.rate === rate)
  );
}
export function uniqueAttempts(list: Attempt[]) {
  const attempts = new Map<string | Attempt, Attempt>();
  for (const a of list) {
    const key = a.id || a;
    const old = attempts.get(key);
    if (!old || (a.updated ?? a.at) >= (old.updated ?? old.at))
      attempts.set(key, a);
  }
  return [...attempts.values()];
}
export function localStep(a: Attempt) {
  return (
    !a.usage &&
    (a.localStep || a.localCollection || ["coordinator", "verification"].includes(a.role)) &&
    !a.thread &&
    !a.pid
  );
}
// A queued worker already has a model name. Only count it as model work
// after a runtime receipt or provider output, and count retries separately.
export function workSummary(rows: Attempt[]) {
  const workers = new Set<string>();
  let local = 0, unknown = 0, started = 0;
  for (const row of uniqueAttempts(rows)) {
    if (localStep(row)) {
      local++;
    } else if (row.usage || row.thread || row.runtimeTurn || row.directSent != null ||
      row.firstOutput != null || row.text?.trim()) {
      workers.add(row.worker || row.task || row.id);
      started++;
    } else {
      unknown++;
    }
  }
  return [
    workers.size ? workers.size + (workers.size === 1 ? " model worker" : " model workers") : "",
    started > workers.size ? started + " model attempts" : "",
    local ? local + (local === 1 ? " local step" : " local steps") : "",
    unknown ? unknown + (unknown === 1 ? " unconfirmed attempt" : " unconfirmed attempts") : "",
  ].filter(Boolean).join(" · ");
}
export function summarize(list: Attempt[]) {
  const attempts = uniqueAttempts(list);
  let total = 0,
    input = 0,
    reportedIO = 0,
    reasoningTotal = 0,
    reportedReasoning = 0,
    cached = 0,
    fresh = 0,
    output = 0,
    missing = 0,
    live = 0,
    last = 0,
    partial = 0,
    reported = 0,
    complete = 0,
    modelSteps = 0,
    microcredits = 0;
  for (const a of attempts) {
    const {
      input_tokens: i,
      cached_input_tokens: c,
      output_tokens: o,
      reasoning_output_tokens: reasoning,
      total_tokens: t,
    } = a.usage ?? {};
    if (a.status === "working") live++;
    if (localStep(a)) continue;
    modelSteps++;
    if (a.usageStatus === "partial") partial++;
    if (a.usage) last = Math.max(last, a.sampledAt ?? a.updated ?? a.at ?? 0);
    if (valid(t)) {
      total += t;
      reported++;
    }
    // Retain individually reported fields for partial snapshots. Callers
    // comparing the split to the total must check complete coverage first.
    if (valid(c) && (!valid(i) || i >= c)) cached += c;
    if (valid(o)) output += o;
    if (valid(i) && valid(c) && i >= c) fresh += i - c;
    if (
      a.usageStatus === "reset" ||
      a.usageStatus === "missing" ||
      !valid(i) ||
      !valid(o) ||
      (reasoning != null && (!valid(reasoning) || reasoning > o)) ||
      (c != null && (!valid(c) || i < c)) ||
      !valid(t) ||
      t !== i + o
    ) {
      missing++;
      continue;
    }
    // Some API receipts include input/output totals but no cache split.
    // Keep the measured counts without assuming all input was fresh.
    reportedIO++;
    input += i;
    if (valid(reasoning)) {
      reportedReasoning++;
      reasoningTotal += reasoning;
    }
    if (!valid(c)) {
      missing++;
      continue;
    }
    if (a.usageStatus !== "partial") complete++;
    if (!standardEquivalent(a)) missing++;
    else {
      // Sum integer millionths before converting. Even the known subtotal
      // must be invariant to the order of worker and late usage receipts.
      microcredits +=
        (i - c) * standard.input + c * standard.cached + o * standard.output;
    }
  }
  if (!Number.isSafeInteger(microcredits)) {
    missing = attempts.filter((a) => !localStep(a)).length;
    microcredits = 0;
  }
  const measured = microcredits / 1e6;
  const credits = missing || !attempts.length ? null : measured;
  return {
    total,
    input,
    reportedIO,
    reasoningTotal,
    reportedReasoning,
    cached,
    fresh,
    output,
    missing,
    live,
    credits,
    last,
    partial,
    measured,
    reported,
    complete,
    modelSteps,
  };
}
export function tokenSplit(s: ReturnType<typeof summarize>) {
  if (!s.modelSteps) return "Local only";
  if (s.reportedIO !== s.modelSteps || !valid(s.input) || !valid(s.output))
    return "Full input and output counts unavailable";
  const inputs =
    s.complete === s.modelSteps
      ? s.fresh.toLocaleString() + " fresh input · " + s.cached.toLocaleString() + " cached input"
      : s.input.toLocaleString() + " input · Fresh and cached split unavailable";
  const reasoning =
    s.reportedReasoning === s.modelSteps && valid(s.reasoningTotal)
      ? " (includes " + s.reasoningTotal.toLocaleString() + " reasoning)"
      : " (reasoning count unreported)";
  return inputs + " · " + s.output.toLocaleString() + " output" + reasoning;
}

function usd(micros: number) {
  const digits = String(micros).padStart(7, "0");
  const cents = digits.slice(-6).replace(/0+$/, "").padEnd(2, "0");
  return "$" + digits.slice(0, -6) + "." + cents;
}

export function directBilling(a: Attempt) {
  if (a.providerLane !== "openai-astra" && a.providerLane !== "deepseek-api")
    return "";
  const reservation = valid(a.directReservation)
    ? "Local reservation " + usd(a.directReservation)
    : "Local reservation unknown";
  const submitted = valid(a.directSent) && a.directSent > 0;
  const charge = submitted && valid(a.directChargeMicros)
    ? "Recorded API charge " + usd(a.directChargeMicros)
    : "API charge unconfirmed";
  return [reservation, submitted ? "Send initiated" : "Send unconfirmed", charge].join(" · ");
}
export function estimate(v: ReturnType<typeof summarize>) {
  return v.credits == null
    ? "Estimate unavailable"
    : (v.partial ? "Partial · " : v.live ? "So far · " : "") +
        "≈ " +
        displayCredits(v.credits) +
        " credits";
}
