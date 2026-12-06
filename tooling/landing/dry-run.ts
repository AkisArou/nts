// Worker proofs (docs/workflow.md, "Landing: the landing check"). The dry
// run executes the owed steps the table marks treeOnly. The owed-tests proof
// runs the landing's tooling step with the same scope and compiler requirement.
//
// They run as `check.ts rerun` runs a step: through the landing's runner
// (run.ts) and the tree's own gate, in the caller's pool tree at its HEAD,
// at an agent's rank, with the caller's host capabilities only and the
// landing's ceiling. The dry run continues after a FAIL and names every red
// tree check. A tree that cannot stand for the commit (own-tree.ts) runs none,
// says why, and exits 3.
import { readFileSync, writeSync } from "node:fs";
import { dirname, join } from "node:path";
import { hostObservations } from "../gate/host-observations.ts";
import type { JobAdmission } from "../gate/job-admission.ts";
import { selectionInfrastructure } from "../gate/owed-range.ts";
import { landingCeiling } from "../gate/step-bound.ts";
import { STEPS } from "../gate/step-table.mjs";
import { toolingNeedsCompiler } from "../gate/tooling-discovery.ts";
import { startTransientUnit, TRANSIENT_COMPLETION_FD } from "../gate/user-manager.ts";
import { LANDING_HOME } from "./layout.ts";
import { callerHost, environmentRefusal, ownTreeRefusal } from "./own-tree.ts";
import { runLanding, type Ran } from "./run.ts";
import { landingSteps, type Selection, type StepRow, type ToolingScope } from "./selection.ts";
import { closeSelection } from "./selection-memory.ts";
import { KEEP_DAYS, prune, type Selected } from "./service.ts";
import type { InventoryPolicy } from "../gate/landing-inventory-output.ts";
import { isCommandExit, registerCommandCloser } from "../differential/command-entry/main.ts";

const say = (line: string) => console.log(`landing: ${line}`);

const LOG_LINES = 40;
export type ProofMode = "--dry-run" | "--owed-tests";
const LABEL = { "--dry-run": "tree checks", "--owed-tests": "owed tooling tests" };
export const SCOPED_PROOF_RESULT = "--report-scoped-proof-result";

/** The landing steps a dry run runs: those the step table marks `treeOnly`, in landing order. */
export function treeCheckSteps(selection: Pick<Selection, "landing">, rows: readonly StepRow[] = STEPS as readonly StepRow[]): string[] {
  const tree = new Set(rows.filter(row => row.treeOnly).map(row => row.name));
  return landingSteps(selection).filter(name => tree.has(name));
}

/** The gate keeps this transcript before the landing's log filter. */
function toolingFailures(attemptDirectory: string, filtered: readonly string[]): string[] {
  let raw: string[] = [];
  try { raw = readFileSync(join(attemptDirectory, "tooling-tests.raw.log"), "utf8").split("\n"); }
  catch { /* The step log still supplies any evidence if the transcript is unavailable. */ }
  const failures = [...raw, ...filtered].map(line => line.trim())
    .filter(line => /^tooling file\s+(?:FAIL:|.* \(failed\)$)/.test(line));
  return [...new Set(failures)];
}

/** The lines that say what ran: each step's verdict, time and log, and a failed step's own output. */
function describeProof(ran: Ran): string[] {
  const lines: string[] = [];
  for (const s of ran.steps) {
    lines.push(`  ${s.verdict.padEnd(10)} ${s.name.padEnd(24)} ${s.wall !== undefined ? `${s.wall.toFixed(1)} s` : ""}${s.reason ? `  ${s.reason}` : ""}${s.log ? `  log ${s.log}` : ""}`);
    if (s.verdict !== "FAIL") continue;
    let output: string[] = [];
    try { if (s.log) output = readFileSync(s.log, "utf8").split("\n").filter(line => line.trim() !== ""); }
    catch (error) { lines.push(`    (its log cannot be read: ${(error as Error).message})`); }
    const preview = output.slice(0, LOG_LINES);
    const failed = s.name === "tooling" && s.log
      ? toolingFailures(dirname(s.log), output)
      : [];
    const shown = new Set(preview.map(line => line.trim()));
    for (const line of failed) if (!shown.has(line)) lines.push(`    ${line}`);
    for (const line of preview) lines.push(`    ${line}`);
    const named = new Set(failed);
    const omitted = output.slice(LOG_LINES).filter(line => !named.has(line.trim())).length;
    if (omitted) lines.push(`    ... ${omitted} more line(s) in ${s.log}`);
  }
  return lines;
}

type ProofOptions = {
  runSteps?: typeof runLanding; home?: string; owned?: Record<string, string>; caller?: NodeJS.ProcessEnv;
  acceptedBase?: string;
  inventoryPolicy?: InventoryPolicy;
  /** Told, before anything runs, which steps will run now: none when the tree refuses them. */
  plan?: (runs: ReadonlySet<string>) => void;
};

/** A proof held before its checks could run exits 3 and names the reason. */
export function notRun(reason: string, mode: ProofMode): 3 {
  say(`${LABEL[mode]} NOT RUN: ${reason}`);
  return 3;
}

/** A completed worker proof reports its verdict on the launcher's private pipe. */
export function reportScopedProofResult(status: number): void {
  writeSync(TRANSIENT_COMPLETION_FD, `${status}\n`);
}

/** The launcher and the command can both exit 1. Only a proof that returned
 * its verdict on the inherited pipe can make that status a measured FAIL. */
export async function runScopedProof(mode: ProofMode, args: string[]): Promise<number> {
  let launch: ReturnType<typeof startTransientUnit>;
  try { launch = startTransientUnit(args, { forwardOutput: true }); }
  catch (error) {
    if (isCommandExit(error)) throw error;
    return notRun(`scope launcher could not start: ${String(error)}`, mode);
  }
  const { child } = launch;
  const ended = launch.ended.then(result => ({ result }), (error: unknown) => ({ error }));
  let receipt = "", pipeError: Error | undefined;
  const pipe = child.stdio[TRANSIENT_COMPLETION_FD]!;
  pipe.on("data", (chunk: Buffer) => { receipt = (receipt + chunk.toString()).slice(0, 3); });
  pipe.on("error", failure => { pipeError = failure; });
  const unregister = registerCommandCloser("ranked worker proof", {
    cancel: reason => { child.kill(reason.kind === "signal" ? reason.signal : "SIGTERM"); },
    close: async () => { await ended; },
  });
  try {
    const observed = await ended;
    if ("error" in observed) return notRun(`scope launcher could not complete: ${String(observed.error)}`, mode);
    const { status, signal, error = pipeError } = observed.result;
    if (!error && status !== null && status >= 0 && status <= 3 && receipt === `${status}\n`) return status;
    return notRun(`scope launcher returned no proof result (${error?.message ?? signal ?? `exit ${status}`})`, mode);
  } finally { unregister(); }
}

/** Admit selection, keep policy refusals separate from infrastructure holds,
 * and release the selection before the proof can launch its steps. */
export async function selectProof(mode: ProofMode, acquire: () => Promise<JobAdmission>, select: () => Selected): Promise<Selected | 2 | 3> {
  let hold: JobAdmission | undefined;
  let result: Selected | 2 | 3;
  try {
    hold = await acquire();
    result = select();
  } catch (error) {
    if (isCommandExit(error)) throw error;
    const reason = error instanceof Error ? error.message : String(error);
    if (!hold) result = notRun(`selection admission failed: ${reason}`, mode);
    else if (selectionInfrastructure(error)) result = notRun(`selection infrastructure failed: ${reason}`, mode);
    else { say(`${LABEL[mode]} selection refused: ${reason}`); result = 2; }
  } finally {
    try { await closeSelection(hold); }
    catch (error) {
      if (isCommandExit(error)) throw error;
      result = notRun(`selection could not close: ${String(error)}`, mode);
    }
  }
  return result;
}

/**
 * Run `steps` against `commit` in `tree`, the caller's pool tree, whose
 * resource lock the caller holds. Exit status: 0 green, 1 red, 3 held or not
 * run here, whatever kept them from running.
 */
export function runTreeChecks(root: string, tree: string, commit: string, steps: readonly string[], estimate_s: number, signal: AbortSignal,
  options: ProofOptions = {}): Promise<number> {
  return runProof(root, tree, commit, "--dry-run", steps, estimate_s, signal, options);
}

/** Test the exact tooling scope selected for landing. A compiler build is
 * needed only when a file in that scope consumes the gate compiler. */
export function runOwedTests(root: string, tree: string, commit: string, { selection, tooling }: Pick<Selected, "selection" | "tooling">,
  signal: AbortSignal, options: ProofOptions = {}): Promise<number> {
  const steps = !landingSteps(selection).includes("tooling") ? []
    : toolingNeedsCompiler(tooling?.files ?? null, tooling?.deferred) ? ["build", "tooling"] : ["tooling"];
  return runProof(root, tree, commit, "--owed-tests", steps, selection.estimate.seconds, signal, options, tooling);
}

async function runProof(root: string, tree: string, commit: string, mode: ProofMode, steps: readonly string[], estimate_s: number, signal: AbortSignal,
  options: ProofOptions, tooling?: ToolingScope): Promise<number> {
  const isDryRun = mode === "--dry-run", label = LABEL[mode];
  const home = options.home ?? LANDING_HOME, caller = options.caller ?? process.env, env = callerHost(caller);
  const treeRefusal = steps.length || !isDryRun
    ? ownTreeRefusal(isDryRun ? "the dry run" : "--owed-tests", root, tree, caller, commit) : null;
  const refusal = treeRefusal ?? (steps.length ? environmentRefusal(tree, steps, null, env) : null);
  options.plan?.(new Set(refusal ? [] : steps));
  if (refusal) return notRun(refusal.message, mode);
  if (!steps.length) { say(`${label}: the change owes none`); return 0; }
  prune(join(home, "runs"), KEEP_DAYS);
  const run = join(home, "runs", `${mode.slice(2)}-${commit.slice(0, 12)}-${hostObservations({ ...caller, ...options.owned }).wallNow()}`);
  say(`${label}: runs ${steps.join(" ")} on ${commit.slice(0, 12)} in this tree, as the landing runs them; logs ${run}`);
  if (!isDryRun) say("worker proof only. The landing runs its own tooling step.");
  let ran: Ran;
  try {
    ran = await (options.runSteps ?? runLanding)({
      tree, target: join(tree, "target"), run, commit, acceptedBase: options.acceptedBase, steps, priority: "agent", signal, env,
      failFast: !isDryRun, ceiling: landingCeiling(estimate_s),
      ...(tooling ? { tooling } : {}),
      ...(options.inventoryPolicy ? { inventoryPolicy: { ...options.inventoryPolicy, emit: false } } : {}),
      ...(options.owned ? { owned: options.owned } : {}),
      hold: reason => say(`held: ${reason}`),
    });
  } catch (error) { return notRun(`the runner failed: ${(error as Error).message}; logs ${run}`, mode); }
  for (const line of describeProof(ran)) console.log(line);
  say(`${label} ${ran.state} in ${ran.wall_s.toFixed(1)} s${isDryRun ? ", the dry run's added wall time" : ""}${ran.state === "green" ? "" : `: ${ran.message}`}`);
  return ran.state === "green" ? 0 : ran.state === "red" ? 1 : 3;
}
