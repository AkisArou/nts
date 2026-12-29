// The program oracle's consumers: the steps that read the run's one
// authenticated Node answer per program (`program-oracles`). A step is one
// exactly when its row in the step table needs that producer, so the table's
// `needs` column is the only list. The runner hands these steps the producer's
// reference and schedules the producer before them (run.mjs); the landing
// selection adds the producer to any change that owes one of them (change-steps.ts).
//
// It reads whichever table it is given, so a test's stand-in table keeps its
// own consumers.
import type { StepRow } from "./step-table.mjs";

/** The names of the steps whose row needs `program-oracles`, in table order. */
export function programOracleConsumers(steps: readonly Pick<StepRow, "name" | "needs">[]): readonly string[] {
  return Object.freeze(steps.filter((step) => step.needs?.includes("program-oracles")).map((step) => step.name));
}

const PROGRAMS = ["tests/programs/"], CASES = ["benchmarks/cases/"];
/** The programs each consumer reads, by the start of their subjects (program-oracles.ts). */
const READS: Readonly<Record<string, readonly string[]>> = {
  outcomes: ["tests/outcomes/", "outcome-control/"], jvm: [...PROGRAMS, "gate/jvm-sweep"],
  llvm: PROGRAMS, "llvm-rc": PROGRAMS, examples: PROGRAMS, rc: PROGRAMS, "bench-agree": CASES, "launch-agree": CASES,
};
/** Whether one of these steps reads this program's answer. A step this table does not name reads every one. */
export function readsProgram(steps: readonly string[], subject: string): boolean {
  return steps.some((step) => !Object.hasOwn(READS, step) || READS[step]!.some((area) => subject.startsWith(area)));
}

/** Requested steps and the gate's implicitly owned oracle producers, in table order. */
export function plannedGateSteps(steps:readonly Pick<StepRow,"name"|"needs">[], want:readonly string[]):string[] {
  const set=new Set(want),consumers=programOracleConsumers(steps);
  if(want.some(name=>consumers.includes(name)))set.add("program-oracles");
  if(want.some(name=>["typescript-c","typescript-llvm","typescript-jvm"].includes(name)))set.add("typescript-oracles");
  return steps.map(row=>row.name).filter(name=>set.has(name));
}
