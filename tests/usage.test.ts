import { expect, test } from "vitest";
import { directBilling, estimate, summarize, selectedWindow, tokenSplit } from "../src/usage";
import type { Attempt, Scope } from "../src/model";
const scope = { project: "p", chat: "c", branch: "b" } as Scope;
const a = {
  ...scope,
  id: "a",
  task: "t",
  role: "assistant",
  status: "completed",
  effort: "medium",
  run: "r",
  at: 1,
  model: "gpt-6.3-astra",
  usage: {
    total_tokens: 1297576,
    input_tokens: 1257361,
    cached_input_tokens: 1157196,
    output_tokens: 40215,
    reasoning_output_tokens: 2100,
  },
} as Attempt;
test("prices reported deltas once including cached input, never adding reasoning twice", () => {
  expect(summarize([a, a])).toMatchObject({
    fresh: 100165,
    cached: 1157196,
    total: 1297576,
    output: 40215,
    credits: 71.81996,
    missing: 0,
  });
  expect(
    summarize([a, { ...a, id: "b", usage: { total_tokens: 326748 } }]),
  ).toMatchObject({
    total: 1624324,
    missing: 1,
    credits: null,
  });
  for (const invalid of [
    { model: "other" },
    { usage: { ...a.usage, reasoning_output_tokens: 40216 } },
    { usage: { ...a.usage, input_tokens: 1 } },
    { usage: undefined },
    { rate: "other" },
  ])
    expect(summarize([{ ...a, ...invalid }]).credits).toBeNull();
});

test("API usage includes cache and reasoning once without supplying a subscription price or invoice", () => {
  const api = {
    ...a,
    providerLane: "openai-astra",
    directSent: 3,
    directReservation: 123,
    usage: { input_tokens: 30, cached_input_tokens: 7, output_tokens: 10,
      reasoning_output_tokens: 3, total_tokens: 40 },
  };
  const report = summarize([api, api]);
  expect(report).toMatchObject({ total: 40, input: 30, fresh: 23, cached: 7, output: 10,
    reasoningTotal: 3, reportedReasoning: 1, credits: null });
  expect(tokenSplit(report)).toContain("10 output (includes 3 reasoning)");
  expect(directBilling(api)).toBe("Local reservation $0.000123 · Send initiated · API charge unconfirmed");
  for (const directChargeMicros of [null, -3, 0.1, Number.MAX_SAFE_INTEGER + 1])
    expect(directBilling({ ...api, directChargeMicros })).toContain("API charge unconfirmed");
  expect(directBilling({ ...api, directChargeMicros: 0 })).toContain("Recorded API charge $0.00");
  expect(directBilling({ ...api, directSent: undefined, directChargeMicros: 12 })).toContain("API charge unconfirmed");
  expect(directBilling(a)).toBe("");
  const incomplete = { ...api, id: "partial", providerLane: "deepseek-api",
    usage: { input_tokens: 2, output_tokens: 1, total_tokens: 3 } };
  expect(tokenSplit(summarize([api, incomplete]))).toBe("32 input · Fresh and cached split unavailable · 11 output (reasoning count unreported)");
  expect(tokenSplit(summarize([{ ...api, usageStatus: "reset" }]))).toContain("unavailable");
  expect(tokenSplit(summarize([{ ...api, usage: { ...api.usage, cached_input_tokens: 31 } }]))).toContain("unavailable");
});
test("no sibling, stale or background window substitution", () => {
  const list = [
    a,
    ...["project", "chat", "branch", "run", "task"].map((k, i) => ({
      ...a,
      id: String(i),
      at: 2,
      [k]: "x",
    })),
  ];
  expect(selectedWindow(list, scope, "r", "t")).toEqual(a);
  expect(selectedWindow(list, scope, "r", "z")).toBeUndefined();
  expect(
    selectedWindow(
      [...list, { ...a, id: "new", at: 3, context: undefined }],
      scope,
      "r",
      "t",
    )?.id,
  ).toBe("new");
});

test("local recovery cannot add a second estimate or invalidate the original usage", () => {
  const local = {
    ...a,
    id: "recheck",
    localCollection: true,
    model: "local",
    usage: undefined,
  };
  expect(summarize([a, local]).credits).toBe(summarize([a]).credits);
  expect(summarize([local]).credits).toBe(0);
});
test("partial budget and duplicate polling receipts preserve unknowns", () => {
  const sample = { ...a, usage: { total_tokens: 326748 } };
  expect(summarize([sample, sample])).toMatchObject({
    total: 326748,
    missing: 1,
    credits: null,
  });
  expect(
    summarize([
      { ...sample, updated: 3 },
      { ...a, updated: 4 },
    ]).total,
  ).toBe(1297576);
});

test("the known portion uses one final division, even when missing receipts arrive first", () => {
  const samples = [3, 15, 187].map((o, i) => ({
    ...a,
    id: String(i),
    usage: {
      input_tokens: 0,
      cached_input_tokens: 0,
      output_tokens: o,
      total_tokens: o,
    },
  }));
  const missing = { ...a, id: "missing", usage: undefined };
  const before = summarize([missing, ...samples]);
  const after = summarize([...samples.reverse(), missing]);
  expect(before).toEqual(after);
  expect(before).toMatchObject({ credits: null, measured: 0.205, missing: 1 });
  expect(estimate(summarize(samples))).toBe("≈ 0.21 credits");
  expect(estimate(summarize([{ ...samples[0], rate: "unknown" }]))).toBe(
    "Estimate unavailable",
  );
});
