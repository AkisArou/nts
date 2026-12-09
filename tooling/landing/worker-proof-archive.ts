import { existsSync, linkSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, symlinkSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { durableBytes, durableRecord } from "../gate/durable-record.ts";
import type { summarizeCosts } from "../gate/case-costs.ts";
import type { Ran, RunOptions, StepResult, runLanding } from "./run.ts";

type MainChange = { observed: string | null; reason: string };
const summaries = ["summary.json", "summary.tsv"] as const;
const landing = "landing.json";
export const proofGateDirectory = (run: string) => join(run, "measurements", "gate");
export const proofVerdictDirectory = (run: string) => join(run, "verdict");
export function proofAttempts(gate: string): string[] {
  return [gate, ...readdirSync(gate, { withFileTypes: true })
    .filter(entry => entry.isDirectory() && /^attempt-\d+$/.test(entry.name))
    .sort((a, b) => a.name.localeCompare(b.name, "en", { numeric: true }))
    .map(entry => join(gate, entry.name))];
}

/** Strip the verdict names and latest links from unpublished measurements.
 * The logs and the original measured rows remain available for diagnosis. */
function retainMeasurements(gate: string): void {
  for (const dir of proofAttempts(gate)) {
    for (const report of [landing, ...summaries]) {
      const path = join(dir, report);
      if (existsSync(path)) renameSync(path, join(dir, `measured-${report}`));
    }
    rmSync(join(dir, "latest"), { force: true });
  }
  rmSync(join(dirname(gate), "latest"), { force: true });
}

type AttemptSummary = {
  schema: number; started: string; wall_s: number; identities: unknown; environment: { canonical: boolean };
  root: string; fail_fast: boolean; scope_execution: boolean; scope_cleanup: { state: string };
  interrupted: string | null; steps: (StepResult & { slots?: number })[];
  case_costs?: Awaited<ReturnType<typeof summarizeCosts>>;
};

/** Use the landing receipt to choose the source for every owed row. Extra
 * prerequisite rows come from the last invocation that measured them. */
function publishRetrySummary(pending: string, gate: string, result: Ran): void {
  const dirs = proofAttempts(gate);
  const attempts = new Map(dirs.map(dir => [dir === gate ? 1 : Number(basename(dir).slice("attempt-".length)), {
    path: join(dir, "summary.json"),
    summary: JSON.parse(readFileSync(join(dir, "summary.json"), "utf8")) as AttemptSummary,
  }]));
  const first = attempts.get(1)!.summary;
  const chosen = new Map<string, { row: AttemptSummary["steps"][number]; attempt: number }>();
  for (const [attempt, { summary }] of attempts) for (const row of summary.steps) chosen.set(row.name, { row, attempt });
  for (const row of result.steps) {
    const attempt = row.attempt ?? 1;
    const observed = attempts.get(attempt)?.summary.steps.find(step => step.name === row.name);
    chosen.set(row.name, { row: { ...observed, ...row }, attempt });
  }
  const steps = [...chosen.values()].map(({ row, attempt }) => attempt > 1 ? { ...row, attempt } : row);
  const reports = [...attempts.values()].map(({ summary }) => summary);
  // The published interval ends with the last gate attempt and excludes
  // runner preparation before the first gate attempt.
  const last = reports.at(-1)!;
  const beforeLast = Date.parse(last.started) - Date.parse(first.started);
  const gateWall = beforeLast >= 0 && typeof last.wall_s === "number" && last.wall_s >= 0
    ? beforeLast / 1000 + last.wall_s : null;
  const costs = reports.flatMap(report => report.case_costs ? [report.case_costs] : []);
  const caseCosts = costs.length === reports.length && costs.every(cost => cost.version === 1
    && (cost.status === "partial" || cost.status === "complete") && Array.isArray(cost.errors)
    && Number.isSafeInteger(cost.error_count) && cost.error_count >= 0 && cost.steps) ? {
    version: 1, status: costs.some(cost => cost.status === "partial") ? "partial" : "complete",
    error_count: costs.reduce((total, cost) => total + cost.error_count, 0), errors: costs.flatMap(cost => cost.errors).slice(0, 20),
    steps: Object.fromEntries([...chosen].flatMap(([name, { attempt }]) => {
      const stepCosts = attempts.get(attempt)?.summary.case_costs?.steps[name];
      return stepCosts === undefined ? [] : [[name, stepCosts]];
    })),
  } : undefined;
  durableRecord(join(pending, "summary.json"), {
    schema: first.schema, root: first.root, identities: first.identities, environment: first.environment,
    started: first.started, wall_s: gateWall, verdict: result.state, fail_fast: first.fail_fast,
    interrupted: reports.find(report => report.interrupted != null)?.interrupted ?? null,
    scope_execution: reports.every(report => report.scope_execution),
    scope_cleanup: { state: reports.every(report => report.scope_cleanup?.state === "complete") ? "complete" : "incomplete" },
    requested: result.steps.map(row => row.name), steps, case_costs: caseCosts,
    attempts: [...attempts].map(([attempt, { path }]) => ({ attempt, summary: path })),
  });
  durableBytes(join(pending, "summary.tsv"), ["step\tverdict\twall_s\tcpu_s\tslots\treason", ...steps.map(row =>
    [row.name, row.verdict, row.wall?.toFixed(1), row.cpu?.toFixed(1), row.slots, row.reason].join("\t"))].join("\n") + "\n");
}

/** All public report names resolve only after the verdict directory is
 * renamed into place. A held proof publishes just its landing receipt. */
function publish(run: string, gate: string, result: Ran, main: string, change: MainChange | undefined): void {
  const completed = result.state === "green" || result.state === "red";
  const retried = completed && result.steps.some(row => (row.attempt ?? 1) > 1);
  const measured = retried ? summaries : completed ? summaries.filter(name => existsSync(join(gate, name))) : [];
  const reports = [landing, ...measured];
  const pending = join(run, ".verdict"), verdict = proofVerdictDirectory(run);
  mkdirSync(pending);
  try {
    durableRecord(join(pending, landing), { ...result, proofMain: { accepted: main, observed: change ? change.observed : main } });
    if (retried) publishRetrySummary(pending, gate, result);
    else for (const name of measured) linkSync(join(gate, name), join(pending, name));
    for (const name of reports) symlinkSync(join("verdict", name), join(run, name));
    renameSync(pending, verdict);
  } catch (error) {
    for (const name of reports) rmSync(join(run, name), { force: true });
    rmSync(pending, { recursive: true, force: true });
    throw error;
  }
  if (!measured.includes("summary.json")) return;
  const pendingLink = join(run, ".latest");
  try {
    symlinkSync(run, pendingLink);
    renameSync(pendingLink, join(dirname(run), "latest"));
  } catch (error) {
    console.error(`landing: could not update the latest proof link: ${(error as Error).message}`);
    try { rmSync(pendingLink, { force: true }); }
    catch (cleanup) { console.error(`landing: could not remove ${pendingLink}: ${(cleanup as Error).message}`); }
  }
}

/** The accepted runner can write its usual reports, even with an older gate.
 * Its output parent is private to this proof until main has been rechecked. */
export async function runWorkerProof(options: RunOptions, runner: typeof runLanding, main: string,
  mainChange: () => MainChange | undefined): Promise<Ran> {
  const { run } = options;
  const gate = proofGateDirectory(run);
  mkdirSync(dirname(run), { recursive: true });
  mkdirSync(run);
  mkdirSync(gate, { recursive: true });
  let published = false;
  try {
    const measured = await runner({ ...options, run: gate });
    const change = mainChange();
    const result: Ran = change ? { run, state: "held", message: change.reason, steps: [], pending: [], refresh: [], wall_s: measured.wall_s }
      : { ...measured, run };
    if (result.state !== "green" && result.state !== "red") retainMeasurements(gate);
    publish(run, gate, result, main, change);
    published = true;
    return result;
  } finally {
    if (!published) retainMeasurements(gate);
  }
}
