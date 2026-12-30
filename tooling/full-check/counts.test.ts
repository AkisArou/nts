import assert from "node:assert/strict";
import { mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { testScratch } from "../gate/test-scratch.ts";
import { durableRecord } from "../gate/durable-record.ts";
import { COUNT_BACKENDS, SNAPSHOT_BENCH, storedRevisions, writeSnapshots, type CountSnapshot, type CountVerdict } from "../records/native-counts.ts";
import { acceptCounts, nativeCountsStatus, nativeCountsText, runCounts, snapshotOf, unusableBase } from "./counts.ts";

const A = "a".repeat(40), B = "b".repeat(40), C = "c".repeat(40), SOURCE = "1".repeat(64), DRIVER = "2".repeat(64);
const snapshots = (revision: string, rows = 1): CountSnapshot[] => COUNT_BACKENDS.map(backend => ({ metadata: { version: 1, backend, revision },
  rows: Array.from({ length: rows }, (_, i) => ({ path: `benchmarks/cases/row${i}`, value: { source: SOURCE, driver: DRIVER, commit: revision, instructions: 1000, reps: 10 } })) }));
const verdict = (revision: string, base: string | null, kind: CountVerdict["verdict"] = "pass", extra: Partial<CountVerdict["backends"][number]> = {}): CountVerdict => ({
  version: 1, revision, base, verdict: kind, walls: {},
  backends: COUNT_BACKENDS.map(backend => ({ backend, rose: [], lost: [], held: [], dropped: [], pending: [], invalidated: [], gone: [], unmeasured: [], unsteady: [], stuck: [], streaks: {}, kept: 0, ...extra })) });

test("a green run's snapshot is accepted into the store, which keeps only the snapshots it is told to", t => {
  const home = testScratch(t, "counts-accept"), layout = { counts: join(home, "counts") };
  writeSnapshots(layout.counts, snapshots(A), verdict(A, null));
  writeSnapshots(layout.counts, snapshots(B), verdict(B, A));
  const run = join(home, "run");
  const bench = join(home, SNAPSHOT_BENCH);
  writeFileSync(join(home, "producer"), "verified benchmark binary");
  symlinkSync("producer", bench);
  writeSnapshots(join(runCounts(run), "snapshot"), snapshots(C, 2), verdict(C, B), bench);
  assert.match(acceptCounts(layout, C, run, [B]), /accepted at cccccccccccc \(c 2, llvm 2 rows\); removed 1 older snapshot/);
  assert.deepEqual(storedRevisions(layout.counts), [B, C]);
  assert.equal(unusableBase(layout, C), null);
  rmSync(run, { recursive: true });
  rmSync(join(home, "producer"));
  assert.equal(readFileSync(join(snapshotOf(layout, C), SNAPSHOT_BENCH), "utf8"), "verified benchmark binary");
  assert.match(unusableBase(layout, A)!, /no snapshot accepted at aaaaaaaaaaaa/);
  // A run that left no snapshot (the step was red or held) accepts nothing.
  assert.match(acceptCounts(layout, A, join(home, "empty"), []), /left no snapshot/);
  // A snapshot whose verdict is not a green one of that commit is refused.
  const forged = join(home, "forged");
  writeSnapshots(join(runCounts(forged), "snapshot"), snapshots(A), verdict(A, null, "fail"));
  assert.throws(() => acceptCounts(layout, A, forged, []), /is not a green run's snapshot/);
});

test("the status names verified's snapshot, the last run's pending rows, and each red row with its band", t => {
  const home = testScratch(t, "counts-status"), layout = { counts: join(home, "counts") };
  writeSnapshots(layout.counts, snapshots(A, 3), verdict(A, null, "pass", { pending: [{ path: "benchmarks/cases/row0", text: "1000 per op, new" }] }));
  const run = join(home, "run"); mkdirSync(runCounts(run), { recursive: true });
  durableRecord(join(runCounts(run), "verdict.json"), verdict(B, A, "fail", {
    rose: [{ path: "benchmarks/cases/fib", text: "100 -> 103 per op (+300 bp, band 1 bp; base measured at aaaaaaaaaaaa)" }],
    held: [{ path: "benchmarks/cases/loop", text: "10 per op at aaaaaaaaaaaa; the count instrument failed: driver" }],
    pending: [{ path: "benchmarks/cases/new", text: "5 per op, new" }],
    unsteady: [{ path: "benchmarks/cases/symbol-keyed-map", text: "525322 -> 472071 per op, but its repeat counted 512042" }],
    stuck: [{ path: "benchmarks/cases/other", text: "unsteady for 3 mains: 10 -> 12 per op" }] }));
  const status = nativeCountsStatus(layout, A, run);
  assert.deepEqual(status.accepted, { revision: A, rows: { c: 3, llvm: 3 }, pending: 2, invalidated: 0 });
  assert.equal(status.last?.verdict, "fail");
  assert.equal(status.last?.red.length, 4, "a rise and a row unsteady for three mains, on each backend");
  const text = nativeCountsText(status).join("\n");
  assert.match(text, /^native counts: accepted at aaaaaaaaaaaa \(c 3, llvm 3 rows; 2 pending/);
  assert.match(text, /last run fail at bbbbbbbbbbbb against aaaaaaaaaaaa: 4 red, 2 held, 2 unsteady, 2 pending/);
  assert.match(text, /c benchmarks\/cases\/fib rose: 100 -> 103 per op \(\+300 bp, band 1 bp/);
  assert.match(text, /llvm benchmarks\/cases\/loop held: .*instrument failed/);
  assert.match(text, /c benchmarks\/cases\/symbol-keyed-map unsteady: .*its repeat counted/);
  assert.match(text, /llvm benchmarks\/cases\/other stuck: unsteady for 3 mains/);
  // Verified with nothing accepted says so, and that the next core seeds it.
  assert.match(nativeCountsText(nativeCountsStatus(layout, C, null))[0]!, /no usable snapshot \(no snapshot accepted at cccccccccccc\); the next core seeds it/);
  assert.equal(snapshotOf(layout, A), join(layout.counts, A));
});

test("a dropped approval alone appears as red in text and JSON", t => {
  const home = testScratch(t, "counts-dropped-approval");
  const run = join(home, "run");
  mkdirSync(runCounts(run), { recursive: true });
  const failed = verdict(B, A, "fail");
  failed.backends.find(one => one.backend === "llvm")!.droppedAcceptances = [{
    path: "benchmarks/cases/awfy-towers", text: "approval #1337; evidence core.log has SHA-256 other, expected original", cause: "evidence",
  }];
  durableRecord(join(runCounts(run), "verdict.json"), failed);
  const status = nativeCountsStatus({ counts: join(home, "counts") }, null, run);
  assert.deepEqual(status.last?.red, [{
    path: "llvm benchmarks/cases/awfy-towers",
    text: "dropped approval: approval #1337; evidence core.log has SHA-256 other, expected original",
  }]);
  const rendered = nativeCountsText(status).join("\n");
  assert.match(rendered, /last run fail .*: 1 red/);
  assert.match(rendered, /llvm benchmarks\/cases\/awfy-towers .*approval #1337; evidence core\.log/);
});
