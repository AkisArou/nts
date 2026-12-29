// Which change of a landing made its check red (docs/workflow.md, "Landing:
// the landing check"). The landing's changes are a stack: prefix `n` of it is
// main with the first `n` changes. Only the failed step runs again, first on
// prefixes, by bisection, to find the first red one; then on that change by
// itself (service.ts's findFault). The prefixes only say where to look. A
// change is refused for what its own landing would have refused it for.
import { stepPrerequisites, STEPS } from "../gate/step-table.mjs";
import type { Ran, StepResult } from "./run.ts";
import type { StepRow } from "./selection.ts";

/** What a rerun of the failed step says of a tree: `unknown` when it did not finish, or something else failed. */
export type Rerun = "red" | "green" | "unknown";
const ROWS = new Map((STEPS as readonly StepRow[]).map(row => [row.name, row]));
const refusing = (row: StepResult) => row.verdict === "FAIL" || (row.verdict === "SKIPPED" && !row.accepted);

/** The step a red run is refused for: the first its message names. */
export function failedStep(ran: Pick<Ran, "steps">): string | undefined {
  return ran.steps.find(refusing)?.name;
}
export function rerunVerdict(ran: Pick<Ran, "state" | "steps">, step: string): Rerun {
  if (ran.state === "green") return "green";
  const row = ran.steps.find(row => row.name === step);
  return ran.state === "red" && row && refusing(row) ? "red" : "unknown";
}

/** `step` with the build and what it needs, of the steps a landing ran, in their order. */
export function rerunSteps(steps: readonly string[], step: string): string[] {
  const wanted = new Set(["build", step]), queue = [step];
  for (const name of queue) for (const needed of stepPrerequisites(ROWS.get(name)) as readonly string[])
    if (!wanted.has(needed)) { wanted.add(needed); queue.push(needed); }
  return steps.filter(name => wanted.has(name));
}

/**
 * The first red prefix of a stack of `count` changes whose whole is red, main
 * taken as green: the change that turns the step red where it stands. Null
 * when a rerun could not say.
 */
export async function firstRedPrefix(count: number, rerun: (prefix: number) => Promise<Rerun>): Promise<number | null> {
  let green = 0, red = count;
  while (red - green > 1) {
    const middle = (green + red) >> 1, verdict = await rerun(middle);
    if (verdict === "unknown") return null;
    if (verdict === "red") red = middle;
    else green = middle;
  }
  return red;
}
