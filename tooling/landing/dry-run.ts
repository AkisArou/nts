// `check.ts <commit> --dry-run`'s tree checks (docs/workflow.md, "Landing:
// the landing check"). The dry run estimates every landing step its change
// owes, and runs the ones that are pure source audits: the owed landing steps
// the step table marks `treeOnly` (they read only the tree, build and run
// nothing, and take seconds), such as test-host and test-timing. The table's
// property chooses them, so no second list can drift from it.
//
// They run as `check.ts rerun` runs a step: through the landing's runner
// (run.ts) and the tree's own gate, in the caller's pool tree at its HEAD,
// at an agent's rank, with the caller's host capabilities only and the
// landing's ceiling. Unlike a landing, the first FAIL cancels nothing, so one
// dry run names every red tree check. A tree that cannot stand for the commit
// (own-tree.ts) runs none, says why, and exits 3, as every run that did not
// happen here does.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { hostObservations } from "../gate/host-observations.ts";
import type { Reservation } from "../gate/memory-ledger.ts";
import { landingCeiling } from "../gate/step-bound.ts";
import { STEPS } from "../gate/step-table.mjs";
import { LANDING_HOME } from "./layout.ts";
import { callerHost, environmentRefusal, ownTreeRefusal } from "./own-tree.ts";
import { runLanding, type Ran } from "./run.ts";
import { landingSteps, type Selection, type StepRow } from "./selection.ts";
import { KEEP_DAYS, prune } from "./service.ts";
import type { InventoryPolicy } from "../gate/landing-inventory-output.ts";

const say = (line: string) => console.log(`landing: ${line}`);

/** The most of a failed step's log the dry run prints; the rest is in the log. */
export const LOG_LINES = 40;

/** The landing steps a dry run runs: those the step table marks `treeOnly`, in landing order. */
export function treeCheckSteps(selection: Pick<Selection, "landing">, rows: readonly StepRow[] = STEPS as readonly StepRow[]): string[] {
  const tree = new Set(rows.filter(row => row.treeOnly).map(row => row.name));
  return landingSteps(selection).filter(name => tree.has(name));
}

/** The lines that say what ran: each step's verdict, time and log, and a failed step's own output. */
export function describeTreeChecks(ran: Ran, read: (path: string) => string = path => readFileSync(path, "utf8")): string[] {
  const lines: string[] = [];
  for (const s of ran.steps) {
    lines.push(`  ${s.verdict.padEnd(10)} ${s.name.padEnd(24)} ${s.wall !== undefined ? `${s.wall.toFixed(1)} s` : ""}${s.reason ? `  ${s.reason}` : ""}${s.log ? `  log ${s.log}` : ""}`);
    if (s.verdict !== "FAIL" || !s.log) continue;
    let text: string;
    try { text = read(s.log); } catch (error) { lines.push(`    (its log cannot be read: ${(error as Error).message})`); continue; }
    const output = text.split("\n").filter(line => line.trim() !== "");
    for (const line of output.slice(0, LOG_LINES)) lines.push(`    ${line}`);
    if (output.length > LOG_LINES) lines.push(`    ... ${output.length - LOG_LINES} more line(s) in ${s.log}`);
  }
  return lines;
}

export type TreeCheckOptions = {
  runSteps?: typeof runLanding; home?: string; owned?: Record<string, string>; caller?: NodeJS.ProcessEnv;
  inventoryPolicy?: InventoryPolicy;
  /** The selection's reservation, handed on to the run's first request (run.ts). */
  handover?: Reservation;
  /** Told, before anything runs, which steps will run now: none when the tree refuses them. */
  plan?: (runs: ReadonlySet<string>) => void;
};

/** A dry run whose tree checks did not run here: said with its reason, and always exit status 3. */
export function notRun(reason: string): number {
  say(`tree checks NOT RUN: ${reason}`);
  return 3;
}

/**
 * Run `steps` against `commit` in `tree`, the caller's pool tree, whose
 * resource lock the caller holds. Exit status: 0 green, 1 red, 3 held or not
 * run here, whatever kept them from running.
 */
export async function runTreeChecks(root: string, tree: string, commit: string, steps: readonly string[], estimate_s: number, signal: AbortSignal,
  options: TreeCheckOptions = {}): Promise<number> {
  const home = options.home ?? LANDING_HOME, caller = options.caller ?? process.env, env = callerHost(caller);
  const refusal = steps.length ? ownTreeRefusal("the dry run", root, tree, caller, commit) ?? environmentRefusal(tree, steps, null, env) : null;
  options.plan?.(new Set(refusal ? [] : steps));
  if (!steps.length) { say("tree checks: the change owes none"); return 0; }
  if (refusal) return notRun(refusal.message);
  prune(join(home, "runs"), KEEP_DAYS);
  const run = join(home, "runs", `dry-run-${commit.slice(0, 12)}-${hostObservations({ ...caller, ...options.owned }).wallNow()}`);
  say(`tree checks: runs ${steps.join(" ")} on ${commit.slice(0, 12)} in this tree, as the landing runs them; logs ${run}`);
  let ran: Ran;
  try {
    ran = await (options.runSteps ?? runLanding)({
      tree, target: join(tree, "target"), run, commit, steps, priority: "agent", signal, env,
      failFast: false, ceiling: landingCeiling(estimate_s),
      ...(options.inventoryPolicy ? { inventoryPolicy: { ...options.inventoryPolicy, emit: false } } : {}),
      ...(options.handover ? { handover: options.handover } : {}),
      ...(options.owned ? { owned: options.owned } : {}),
      hold: reason => say(`held: ${reason}`),
    });
  } catch (error) { return notRun(`the runner failed: ${(error as Error).message}; logs ${run}`); }
  for (const line of describeTreeChecks(ran)) console.log(line);
  say(`tree checks ${ran.state} in ${ran.wall_s.toFixed(1)} s, the dry run's added wall time${ran.state === "green" ? "" : `: ${ran.message}`}`);
  return ran.state === "green" ? 0 : ran.state === "red" ? 1 : 3;
}
