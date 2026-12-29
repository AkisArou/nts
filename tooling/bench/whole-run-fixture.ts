// Tests build whole runs with their raw samples (`sealRun`), while comparisons
// and pages read what a record retains. These take either form through the one
// reduction, and publish into a folder of kept evidence inside the test's own
// tree. Tests only.
import { join } from "node:path";
import * as records from "./run-record.ts";
import type { Backend, Comparator, RetainedRow, RetainedRun, Row, RunRecord } from "./run-record.ts";
import type { BenchmarkGroup } from "./groups.ts";

type Run = RunRecord | RetainedRun;
const retained = (run: Run): RetainedRun => run.schemaVersion === 2 ? run : records.retainRun(run);
export const results = (runs: readonly Run[], current?: Run) => records.results(runs.map(retained), current && retained(current));
export const strippedResults = (runs: readonly Run[], current?: Run) => records.strippedResults(runs.map(retained), current && retained(current));
export const renderFull = (runs: readonly Run[], groups: readonly BenchmarkGroup[] = [], current?: Run): string =>
  records.renderFull(runs.map(retained), groups, current && retained(current));
export const ownBest = (run: Run, row: Row | RetainedRow, backend: Backend, comparator: Comparator, runs: readonly Run[]) =>
  records.ownBest(retained(run), "conditions" in row ? records.retainRow(row) : row, backend, comparator, runs.map(retained));
/** The folder of kept evidence `publishRun` uses in a test's tree. */
export const keptIn = (root: string): string => join(root, "target/kept-evidence");
export const publishRun = (root: string, run: Run, commitResults = true): string => records.publishRun(root, run, keptIn(root), commitResults);
