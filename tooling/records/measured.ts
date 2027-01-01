// The gate keeps the comparison's candidate records beside its verdicts.
// Readers require PASS from the step and a completion receipt from the
// comparison that produced the candidate. The runner clears both before retry.
import { existsSync, readFileSync } from "node:fs";
import { isAbsolute, join, relative, resolve } from "node:path";
import { durableBytes } from "../gate/durable-record.ts";

export const MEASURED_STEPS = {
  typescript: ["typescript-c", "typescript-llvm", "typescript-jvm"],
  test262: ["test262-cases", "test262-builtins-cases", "test262-rest-cases", "test262-llvm", "test262-jvm",
    "test262-census-c", "test262-census-llvm", "test262-census-jvm"],
  outcomes: ["outcomes"],
} as const;
const steps = new Set<string>(Object.values(MEASURED_STEPS).flat());
export const measuresRecords = (step: string): boolean => steps.has(step);
export const measuredDirectory = (run: string, step: string): string => join(run, "record-updates", step);
const completionPath = (directory: string, record?: string): string =>
  record === undefined ? join(directory, "complete") : join(directory, `${record}.complete`);

/** A multi-directory comparison needs a receipt for the directory's own record. */
export function measuredComparisonComplete(run: string, step: string, record: string): boolean {
  const directory = measuredDirectory(run, step);
  if (relative(directory, resolve(directory, record)) !== record || isAbsolute(record) || record.startsWith("../")) return false;
  if (existsSync(completionPath(directory, record))) return true;
  // The earlier single-comparison format put its receipt at the step root.
  const single = step === "outcomes" || step.startsWith("typescript-") || step === "test262-cases" || step === "test262-builtins-cases";
  return single && existsSync(completionPath(directory));
}

export function measuredWriter(env: Readonly<NodeJS.ProcessEnv> = process.env) {
  const { NTS_GATE_STEP: step, NTS_GATE_RUN_DIR: run } = env;
  if (!run || !step || !steps.has(step)) return undefined;
  const directory = measuredDirectory(run, step);
  const recordPath = (record: string) => {
    const file = resolve(directory, record);
    if (relative(directory, file) !== record || isAbsolute(record) || record.startsWith("../")) throw Error(`invalid measured record path: ${record}`);
    return file;
  };
  const write = (record: string, text: string) => durableBytes(recordPath(record), text);
  return Object.assign(write, { complete: (record?: string) => {
    if (record !== undefined) recordPath(record);
    durableBytes(completionPath(directory, record), "");
  } });
}

export function passedSteps(run: string): Set<string> {
  const file = join(run, "summary.json");
  if (!existsSync(file)) return new Set();
  const summary: { steps?: { name: string; verdict: string }[] } = JSON.parse(readFileSync(file, "utf8"));
  return new Set(summary.steps?.filter(step => step.verdict === "PASS").map(step => step.name));
}

export function recordsComparisonPassed(passed: ReadonlySet<string>, record: string): boolean {
  const backend = /^results\/typescript\/([^/]+)\//.exec(record)?.[1];
  return backend ? passed.has(`typescript-${backend}`) : record.startsWith("tests/outcomes/") && passed.has("outcomes");
}

export function readMeasuredRecords(run: string, steps: readonly string[], files: readonly string[]): Map<string, string> {
  const passed = passedSteps(run), records = new Map<string, string>();
  for (const step of steps) {
    if (!passed.has(step)) continue;
    const directory = measuredDirectory(run, step);
    for (const record of files) {
      if (!measuredComparisonComplete(run, step, record)) continue;
      const file = join(directory, record);
      if (existsSync(file)) records.set(record, readFileSync(file, "utf8"));
    }
  }
  return records;
}
