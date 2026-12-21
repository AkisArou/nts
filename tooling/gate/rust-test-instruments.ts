import {readFileSync,readdirSync} from "node:fs";
import {join} from "node:path";

export const RUST_TEST_INSTRUMENTS = "NTS_RUST_TEST_INSTRUMENTS";

/**
 * libtest's panic exit also covers an instrument abort from bounded_run.rs.
 * The private reports name cases, so a failed assertion in the same binary
 * still counts. Accept a report only for a case in libtest's final failure
 * list, with a completed test summary and the corresponding panic exit.
 */
export function rustTestInstruments(directory: string, exit: number|null, output: string) {
  if (exit !== 101) return;
  const reports = readdirSync(directory);
  if (!reports.length) return;
  const result = /^failures:\r?\n((?: {4}\S+\r?\n)+)\r?\ntest result: FAILED\. \d+ passed; (\d+) failed;/m.exec(output);
  if (!result) return;
  const failed = new Set(result[1]!.trim().split(/\s+/));
  if (failed.size !== Number(result[2])) return;
  const cases = reports.filter(name => failed.has(name)).map(name => ({
    name,
    reason: readFileSync(join(directory, name), "utf8").trim(),
  })).filter(report => report.reason);
  return cases.length ? {cases, completedFailures: failed.size - cases.length} : undefined;
}
