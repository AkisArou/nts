// What a landing check runs of the steps a change owes, and what it costs.
//
// change-steps.ts says which steps run before a change lands and which the
// full check runs after it. This module adds the slow tooling tests, which
// only the full check runs, and an estimate of what the rest takes on this
// machine (docs/workflow.md, "Landing: the landing check").
//
// **The estimate is each step's recorded CPU over the width it can use**, as
// the gate's scheduler ranks steps (step-scheduling.ts). Measured by the
// landing check itself, a step's width is the parallelism it reached there:
// an incremental build is a chain of crates and reaches about a third of its
// eight slots. Measured only by a full gate, whose walls stretch with its
// contention, it is what its row in the step table grants, or what it was
// seen to reach when that is more. The selection costs
//
//   build + max(work / slots, the longest step)
//
// because the build runs before the other steps share the run's slots.
// Unmeasured work costs a minute at its full width.
import { readFileSync } from "node:fs";
import { futureStateVersion } from "../gate/state-version.ts";
import { landingCeiling } from "../gate/step-bound.ts";
import { usableWidth } from "../gate/step-scheduling.ts";
import { GNU_CPU_MEASURE, readStepBaseline, STEP_CPU_MEASURE } from "../gate/step-time.ts";

/** A step's row in tooling/gate/step-table.mjs, as far as the estimate reads it. */
export type StepRow = { readonly name: string; readonly slots?: number; readonly fe?: boolean; readonly nts?: boolean; readonly needs?: readonly string[]; readonly treeOnly?: boolean };
export type Budget = { slots: number; frontends: number; seconds: number };
/** A step's recorded cost. `source` says where it was read; `measured` is false for the default. */
export type StepCost = { cpu: number; wall?: number; measured: boolean; source: string };
export type Landing = { step: string; seconds: number; cost: StepCost };
/** `files`: the slow tooling tests the change owes, which only the full check runs. */
export type Deferred = { step: string; why: "after landing" | "slow tests"; files?: string[] };
/**
 * What the `tooling` step runs at landing: `files`, the test files the change
 * owes (null: the whole suite), less `deferred`, the slow ones among them.
 */
export type ToolingScope = { files: string[] | null; deferred: string[] };
export type Estimate = { seconds: number; build: number; work: number; longest: number; longestStep: string | null };
export type Selection = { landing: Landing[]; deferred: Deferred[]; estimate: Estimate; budget: Budget; fits: boolean };

/**
 * The tooling step's scope: `files` less the slow list. A file is slow only
 * when main and the change both list it, so a change cannot defer its own tests.
 */
export function toolingScope(files: readonly string[] | null, mainSlow: readonly string[], tipSlow: readonly string[]): ToolingScope {
  const tip = new Set(tipSlow), slow = new Set(mainSlow.filter(path => tip.has(path)));
  if (files === null) return { files: null, deferred: [...slow].sort() };
  return { files: files.filter(path => !slow.has(path)), deferred: files.filter(path => slow.has(path)) };
}

/** The slow list's paths (tooling/gate/tooling-slow.json), or none when absent. */
export function readToolingSlow(text: string | null): string[] {
  if (text === null) return [];
  const value = JSON.parse(text) as { version?: unknown; files?: unknown };
  if (value.version !== 1 || !Array.isArray(value.files)) throw new Error("invalid tooling slow list");
  return value.files.map(row => {
    const { path, seconds } = (row ?? {}) as { path?: unknown; seconds?: unknown };
    if (typeof path !== "string" || !/^tooling\/\S+$/.test(path) || typeof seconds !== "number" || !(seconds > 0)) throw new Error(`invalid tooling slow list row: ${JSON.stringify(row)}`);
    return path;
  });
}

export type SelectionInput = {
  /** What runs before the change lands, and every step it can affect (change-steps.ts). */
  steps: readonly string[]; reach: readonly string[];
  rows: ReadonlyMap<string, StepRow>;
  cost: (step: string) => StepCost;
  budget: Budget;
  tooling?: ToolingScope;
  /** The share of the whole tooling suite the scope runs: its cost scales with it. */
  toolingShare?: number;
};

/** The steps a landing runs, costed, and the ones it leaves to the full check. */
export function landingSelection(input: SelectionInput): Selection {
  const { budget, tooling } = input;
  // A scope with nothing but slow tests leaves the whole step to the full check.
  const runs = input.steps.filter(step => step !== "tooling" || tooling?.files?.length !== 0);
  const landing = runs.map((step): Landing => {
    const full = input.cost(step), share = step === "tooling" ? input.toolingShare ?? 1 : 1;
    const cost = share === 1 ? full : { ...full, cpu: full.cpu * share, ...(full.wall === undefined ? {} : { wall: full.wall * share }) };
    return { step, cost, seconds: stepSeconds(cost, input.rows.get(step), budget) };
  });
  const deferred: Deferred[] = input.reach.filter(step => !input.steps.includes(step)).map(step => ({ step, why: "after landing" }));
  if (tooling?.deferred.length) deferred.push({ step: "tooling", why: "slow tests", files: [...tooling.deferred] });
  const estimated = estimate(landing, budget);
  return { landing, deferred, estimate: estimated, budget, fits: estimated.seconds <= budget.seconds };
}

/** A step's seconds: its CPU over the width it can use (see the header). */
export function stepSeconds(cost: StepCost, row: StepRow | undefined, budget: Budget): number {
  const granted = usableWidth(row ?? {}, budget);
  const observed = cost.wall !== undefined && cost.wall > 0 ? Math.min(cost.cpu / cost.wall, budget.slots) : 0;
  if (cost.cpu === 0) return 0;
  return cost.cpu / (cost.source === "landing" && observed > 0 ? observed : Math.max(granted, observed));
}

function estimate(steps: readonly Landing[], budget: Budget): Estimate {
  const build = steps.find(s => s.step === "build")?.seconds ?? 0, rest = steps.filter(s => s.step !== "build");
  const work = rest.reduce((sum, s) => sum + s.cost.cpu, 0) / budget.slots;
  let longest = 0, longestStep: string | null = null;
  for (const s of rest) if (s.seconds > longest) { longest = s.seconds; longestStep = s.step; }
  return { seconds: build + Math.max(work, longest), build, work, longest, longestStep };
}

/** The steps a landing left to the full check. */
export function deferredSteps(selection: Pick<Selection, "deferred">): string[] {
  return [...new Set(selection.deferred.map(d => d.step))];
}

/** The steps the landing check runs, as all.sh names them, build first. */
export function landingSteps(selection: Pick<Selection, "landing">): string[] {
  const names = selection.landing.map(s => s.step);
  return names.includes("build") ? ["build", ...names.filter(name => name !== "build")] : names;
}

// ---------------------------------------------------------------------------
// Recorded costs.
//
// The landing check's own measurements come first: they are taken in its own
// profile, on its own warm tree. A build and the steps that compile Rust cost
// very different amounts when a change touches Rust and when it does not, so
// those are kept per kind of change. Then the gate's committed baseline
// (tooling/gate/times.tsv), then the default.
// ---------------------------------------------------------------------------

export const DOCTEST_PREPARATION = "doctest-preparation";

/** The steps whose cost depends on whether the change recompiles Rust. */
export const COMPILES = new Set(["build", "clippy", "tests", "doctests", DOCTEST_PREPARATION]);
export type ChangeKind = "rust" | "other";
type Measured = { cpu: number; wall?: number };
const positive = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value) && value > 0;
/** A measured CPU: a check that takes no measurable time measured 0. */
const measuredCpu = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value) && value >= 0;

/** The landing check's own record: `{ version: 2, steps: { "<step>" | "<step>:<kind>": { cpu, cpu_measure, wall } } }`. */
export function readLandingCosts(file: string,report:(warning:string)=>void=console.error,read:(file:string,encoding:"utf8")=>string=readFileSync): Map<string, Measured> {
  try {
    const value = JSON.parse(read(file, "utf8")) as { version?: unknown; steps?: Record<string, unknown> };
    const newer=futureStateVersion(value,2,file);if(newer){report(newer.message);return new Map();}
    if (value.version !== 2 || !value.steps || typeof value.steps !== "object") return new Map();
    const out = new Map<string, Measured>();
    for (const [key, row] of Object.entries(value.steps)) {
      const r = row as { cpu?: unknown; wall?: unknown;cpu_measure?:unknown };
      if (!/^[a-z][a-z0-9-]*(?::(?:rust|other))?$/.test(key) || !measuredCpu(r?.cpu)||r.cpu_measure!==landingCpuMeasure(key)) continue;
      out.set(key, positive(r.wall) ? { cpu: r.cpu, wall: r.wall } : { cpu: r.cpu });
    }
    return out;
  } catch { return new Map(); }
}

/** The key a step's measurement is kept under, for this kind of change. */
export function costKey(step: string, kind: ChangeKind): string {
  return COMPILES.has(step) ? `${step}:${kind}` : step;
}

/** The compatible CPU baseline; wall-only readers use readStepBaseline. */
export function landingCpuMeasure(key: string): string {
  const name = key.split(":")[0];
  return name === "build" || name === DOCTEST_PREPARATION ? GNU_CPU_MEASURE : STEP_CPU_MEASURE;
}
export function readBaseline(text: string): Map<string, Measured> {
  return new Map([...readStepBaseline(text)].filter(([name,row])=>row.cpu_measure===landingCpuMeasure(name)).map(([name,row])=>[name,{cpu:row.cpu,...(positive(row.wall)?{wall:row.wall}:{})}]));
}

/**
 * A cost for every step: the landing check's own, else the baseline, else
 * the default: seconds for a step the table says reads only the tree, and the
 * gate's minute at full width for any other.
 */
export function costLookup(own: ReadonlyMap<string, Measured>, baseline: ReadonlyMap<string, Measured>, kind: ChangeKind,
  rows: ReadonlyMap<string, StepRow>, budget: Budget): (step: string) => StepCost {
  return step => {
    const mine = own.get(costKey(step, kind)) ?? (COMPILES.has(step) ? undefined : own.get(step));
    if (mine) return { ...mine, measured: true, source: "landing" };
    const base = baseline.get(step);
    if (base) return { ...base, measured: true, source: "baseline" };
    const row = rows.get(step === DOCTEST_PREPARATION ? "build" : step);
    return { cpu: row?.treeOnly ? 5 : 60 * usableWidth(row ?? {}, budget), measured: false, source: "default" };
  };
}

/** The machine's budget, as the gate sizes itself: three quarters of the cores (run.mjs). */
export function machineBudget(cores: number, seconds = 600): Budget {
  const slots = Math.max(1, Math.floor(cores * 3 / 4));
  return { slots, frontends: slots, seconds };
}

// ---------------------------------------------------------------------------
// What a dry run prints.
// ---------------------------------------------------------------------------
const minutes = (seconds: number) => seconds >= 60 ? `${(seconds / 60).toFixed(1)} min` : `${Math.round(seconds)} s`;

/** `runs`: the steps a dry run runs now (dry-run.ts); every other row is an estimate. */
export function describeSelection(selection: Selection, runs: ReadonlySet<string>, tooling?: ToolingScope): string {
  const { estimate: e, budget } = selection, lines = [`landing steps (${selection.landing.length}):`];
  for (const step of [...selection.landing].sort((a, b) => b.seconds - a.seconds || (a.step < b.step ? -1 : 1)))
    lines.push(`  ${step.step.padEnd(26)} ~${minutes(step.seconds).padEnd(8)} ${step.cost.measured ? `cpu ${Math.round(step.cost.cpu)} s (${step.cost.source})` : "not measured"}${runs.has(step.step) ? "; runs now" : ""}`);
  if (tooling && landingSteps(selection).includes("tooling"))
    lines.push(tooling.files === null ? "tooling tests: every file" : `tooling tests (${tooling.files.length}):`, ...(tooling.files ?? []).map(file => `  ${file}`));
  lines.push(`left to the full check: ${selection.deferred.filter(d => d.why === "after landing").map(d => d.step).join(" ") || "none"}`);
  for (const d of selection.deferred) if (d.files) lines.push(`slow tests left to the full check: ${d.files.join(" ")}`);
  lines.push(`estimate: ${minutes(e.seconds)} of ${minutes(budget.seconds)} (build ${minutes(e.build)}, work ${minutes(e.work)} on ${budget.slots} slots, longest ${e.longestStep ?? "none"} ${minutes(e.longest)})`);
  lines.push(`ceiling: ${minutes(landingCeiling(e.seconds))} per step (step-bound.ts): a step still running then is stopped and held`);
  return lines.join("\n");
}
