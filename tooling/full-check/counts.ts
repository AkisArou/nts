// The full check's native-count snapshots (docs/workflow.md, "After landing:
// the full check", native counts). The `native-counts` core step compares
// each row's count at the measured commit with the snapshot accepted at
// `verified`, which the controller names as the step's base; a green core
// run's snapshot becomes the new verified's. The snapshots live in the full
// check's own storage, one directory per accepted revision
// (tooling/records/native-counts.ts), never in a commit: a commit describing
// the previous main would double main's commits and the landing queue.
import { existsSync, readFileSync } from "node:fs";
import { basename, join } from "node:path";
import { COUNT_BACKENDS, SNAPSHOT_BENCH, pruneSnapshots, readSnapshots, writeSnapshots, type CountLine, type CountVerdict } from "../records/native-counts.ts";
import type { Layout } from "./layout.ts";

/** The core step that counts, as all.sh names it. */
export const NATIVE_COUNTS = "native-counts";
/** Where a run of the step leaves its verdict and, green, the snapshot it would accept. */
export const runCounts = (run: string) => join(run, NATIVE_COUNTS);

/** An approval-bearing FAIL needs a count verdict that can distinguish policy evidence from the candidate. */
export function countApprovalFault(run: string, commit: string, base: string | undefined):
  { kind: "evidence"; reason: string; onlyEvidence: boolean } | { kind: "receipt"; reason: string } | undefined {
  const file = join(runCounts(run), "verdict.json");
  try {
    const verdict = JSON.parse(readFileSync(file, "utf8")) as CountVerdict;
    if (verdict.version !== 1 || verdict.verdict !== "fail" || verdict.revision !== commit || base === undefined ||
      verdict.base !== (base === "seed" ? null : basename(base)) ||
      verdict.backends.length !== COUNT_BACKENDS.length || COUNT_BACKENDS.some(backend => !verdict.backends.some(one => one.backend === backend)))
      throw new Error("verdict does not match the count run's failure, revision and comparison base");
    const dropped = verdict.backends.flatMap(one => (one.droppedAcceptances ?? [])
      .filter(drop => drop.cause === "evidence")
      .map(drop => `${one.backend} ${drop.path}: ${drop.text}`));
    if (verdict.backends.some(one => one.droppedAcceptances?.some(drop => drop.cause !== "identity" && drop.cause !== "count" && drop.cause !== "evidence")))
      throw new Error("verdict lists a dropped approval without a recognized cause");
    if (dropped.length) {
      const onlyEvidence = verdict.backends.every(one => !one.rose.length && !one.lost.length && !one.stuck.length &&
        !one.droppedAcceptances?.some(drop => drop.cause !== "evidence"));
      return { kind: "evidence", reason: dropped.join("; "), onlyEvidence };
    }
    return undefined;
  } catch (error) {
    return { kind: "receipt", reason: `cannot identify the approval-bearing count failure from ${file}: ${error instanceof Error ? error.message : String(error)}` };
  }
}

/** A revision's snapshot directory in the store. */
export const snapshotOf = (layout: Pick<Layout, "counts">, revision: string) => join(layout.counts, revision);

/** Why `revision`'s snapshot cannot serve as a base, or null when it can. */
export function unusableBase(layout: Pick<Layout, "counts">, revision: string): string | null {
  const directory = snapshotOf(layout, revision);
  if (!existsSync(directory)) return `no snapshot accepted at ${revision.slice(0, 12)}`;
  try { readSnapshots(directory); return null; }
  catch (error) { return `the snapshot at ${revision.slice(0, 12)} is unreadable: ${error instanceof Error ? error.message : String(error)}`; }
}

/**
 * Accept the snapshot a green run of the step left for `commit` into the
 * store, then keep only `keep`'s snapshots and this one. Returns what it did,
 * in a line; a run without the step's green snapshot accepts nothing.
 */
export function acceptCounts(layout: Pick<Layout, "counts">, commit: string, run: string, keep: readonly string[]): string {
  const candidate = join(runCounts(run), "snapshot", commit);
  if (!existsSync(candidate)) return `native counts: ${run} left no snapshot of ${commit.slice(0, 12)}; nothing accepted`;
  const read = readSnapshots(candidate);
  if (!read.verdict || read.verdict.verdict !== "pass" || read.verdict.revision !== commit) throw new Error(`native counts: ${candidate} is not a green run's snapshot of ${commit.slice(0, 12)}`);
  const bench = join(candidate, SNAPSHOT_BENCH);
  writeSnapshots(layout.counts, COUNT_BACKENDS.map(backend => read.snapshots.get(backend)!), read.verdict, existsSync(bench) ? bench : undefined);
  const removed = pruneSnapshots(layout.counts, new Set([commit, ...keep]));
  const rows = COUNT_BACKENDS.map(backend => `${backend} ${read.snapshots.get(backend)!.rows.length}`).join(", ");
  return `native counts accepted at ${commit.slice(0, 12)} (${rows} rows)${removed.length ? `; removed ${removed.length} older snapshot(s)` : ""}`;
}

/** What `--status` says of the counts: the snapshot verified compares with, and what the last core run's step found. */
export type NativeCountsStatus = {
  accepted: { revision: string; rows: Record<string, number>; pending: number; invalidated: number } | null;
  /** Why verified has no usable snapshot, when it has none. */
  missing: string | null;
  last: { run: string; revision: string; base: string | null; verdict: CountVerdict["verdict"]; pending: CountLine[]; red: CountLine[]; held: CountLine[]; unsteady: CountLine[] } | null;
};

const linesOf = (verdict: CountVerdict, kinds: readonly ("rose" | "lost" | "stuck" | "droppedAcceptances" | "held" | "unsteady" | "pending" | "invalidated")[]) =>
  verdict.backends.flatMap(one => kinds.flatMap(kind => (one[kind] ?? []).map(line => ({
    path: `${one.backend} ${line.path}`, text: `${kind === "droppedAcceptances" ? "dropped approval" : kind}: ${line.text}`,
  }))));

export function nativeCountsStatus(layout: Pick<Layout, "counts">, verified: string | null, lastCore: string | null): NativeCountsStatus {
  let accepted: NativeCountsStatus["accepted"] = null, missing: string | null = verified ? unusableBase(layout, verified) : "nothing verified yet";
  if (verified && !missing) {
    const read = readSnapshots(snapshotOf(layout, verified));
    accepted = { revision: verified, rows: Object.fromEntries([...read.snapshots].map(([backend, one]) => [backend, one.rows.length])),
      pending: read.verdict ? linesOf(read.verdict, ["pending"]).length : 0, invalidated: read.verdict ? linesOf(read.verdict, ["invalidated"]).length : 0 };
  }
  let last: NativeCountsStatus["last"] = null;
  const file = lastCore ? join(runCounts(lastCore), "verdict.json") : null;
  if (file && existsSync(file)) {
    try {
      const verdict = JSON.parse(readFileSync(file, "utf8")) as CountVerdict;
      last = { run: lastCore!, revision: verdict.revision, base: verdict.base, verdict: verdict.verdict,
        pending: linesOf(verdict, ["pending", "invalidated"]), red: linesOf(verdict, ["rose", "lost", "stuck", "droppedAcceptances"]), held: linesOf(verdict, ["held"]), unsteady: linesOf(verdict, ["unsteady"]) };
    } catch { /* A verdict being written, or one a stopped run cut: the next status reads it. */ }
  }
  return { accepted, missing, last };
}

/** The status's lines for the counts. */
export function nativeCountsText(s: NativeCountsStatus): string[] {
  const head = s.accepted
    ? `native counts: accepted at ${s.accepted.revision.slice(0, 12)} (${Object.entries(s.accepted.rows).map(([backend, n]) => `${backend} ${n}`).join(", ")} rows; ${s.accepted.pending} pending and ${s.accepted.invalidated} invalidated row(s) recorded there)`
    : `native counts: no usable snapshot (${s.missing}); the next core seeds it at verified`;
  if (!s.last) return [head];
  return [head, `  last run ${s.last.verdict} at ${s.last.revision.slice(0, 12)} against ${s.last.base?.slice(0, 12) ?? "no base (seeding)"}: ${s.last.red.length} red, ${s.last.held.length} held, ${s.last.unsteady.length} unsteady, ${s.last.pending.length} pending; ${s.last.run}`,
    ...[...s.last.red, ...s.last.held, ...s.last.unsteady].map(line => `    ${line.path} ${line.text}`)];
}
