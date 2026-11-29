import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { renameSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { testScratch } from "../gate/test-scratch.ts";
import { testEnvironment } from "../gate/test-environment.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { ToolingInstrumentError } from "../gate/step-result.ts";
import { COUNT_BACKENDS, writeSnapshots } from "../records/native-counts.ts";
import { chosenBase, comparisonLines, readBands, readBase, rowObservations } from "./native-counts.ts";

const DIGEST = "d".repeat(64);
const header = (digest = DIGEST) => JSON.stringify({ version: 1, status: "header", source_digest: digest });
const lines = (...rows: unknown[]) => [header(), ...rows.map(row => JSON.stringify(row))].join("\n") + "\n";

test("a row's structured counts become one observation per backend", () => {
  const counted = rowObservations(lines({ version: 1, row: "fib", status: "counted", cells: {
    "nts C": { instructions: 101_699_726, reps: 16 }, "nts LLVM": { absent: "refused" }, "C++": { absent: "not counted" } } }), "fib", DIGEST);
  assert.deepEqual(counted.get("c"), { kind: "counted", instructions: 101_699_726, reps: 16 });
  assert.deepEqual(counted.get("llvm"), { kind: "absent", reason: "refused" });
  for (const stage of ["row", "instrument"] as const) {
    const failed = rowObservations(lines({ version: 1, row: "fib", status: "failed", stage, reason: "why" }), "fib", DIGEST);
    assert.deepEqual([...failed.values()], COUNT_BACKENDS.map(() => ({ kind: "failed", stage, reason: "why" })));
  }
  assert.equal(rowObservations(lines({ version: 1, row: "launch-x", status: "launch" }), "launch-x", DIGEST).get("c")!.kind, "launch");
  // A reason is its first line: a compiler's whole diagnostic stays in the row's log.
  assert.deepEqual(rowObservations(lines({ version: 1, row: "fib", status: "failed", stage: "row", reason: "\nclang: error: x\n  389 | static ...\n" }), "fib", DIGEST).get("c"),
    { kind: "failed", stage: "row", reason: "clang: error: x" });
  // A run that stopped after its header names no result: the instrument's.
  assert.equal(rowObservations(lines(), "fib", DIGEST).get("llvm")!.kind, "missing");
});

test("counts from a binary built from other sources, or malformed, are refused", () => {
  assert.throws(() => rowObservations([header("e".repeat(64)), ""].join("\n"), "fib", DIGEST),
    (error: unknown) => error instanceof ToolingInstrumentError && /built from sources other than this commit's/.test(error.message));
  assert.throws(() => rowObservations(lines({ version: 1, row: "fib", status: "counted", cells: { "nts C": { instructions: 0, reps: 1 }, "nts LLVM": { absent: "x" } } }), "fib", DIGEST), /malformed nts C count/);
  assert.throws(() => rowObservations(lines({ version: 1, row: "fib", status: "counted", cells: {} }), "fib", DIGEST), /no nts C cell/);
  assert.throws(() => rowObservations("", "fib", DIGEST), /wrote no header/);
});

test("without a base the step holds by name; seeding is explicit", () => {
  assert.throws(() => chosenBase(undefined, {}), (error: unknown) => error instanceof ToolingInstrumentError && /no base supplied \(NTS_COUNT_BASE\)/.test(error.message));
  assert.equal(chosenBase(undefined, { NTS_COUNT_BASE: "seed" }), "seed");
  assert.equal(chosenBase("/store/x", { NTS_COUNT_BASE: "seed" }), "/store/x");
});

test("a base that names another revision, or holds a row measured off its history, is refused", t => {
  const root = testScratch(t, "native-counts-base"), env = testEnvironment();
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: root, env, encoding: "utf8" }).trim();
  git("init", "-q"); git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "one");
  const one = git("rev-parse", "HEAD");
  git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "two");
  const two = git("rev-parse", "HEAD");
  const store = join(root, "store"), row = (commit: string) => ({ path: "benchmarks/cases/fib", value: { source: "1".repeat(64), driver: "2".repeat(64), commit, instructions: 10, reps: 1 } });
  const write = (revision: string, measured: string) => writeSnapshots(store, COUNT_BACKENDS.map(backend => ({ metadata: { version: 1, backend, revision }, rows: [row(measured)] })),
    { version: 1, revision, base: null, verdict: "pass", backends: [], walls: { "benchmarks/cases/fib": 7 } });
  // A row measured at an ancestor of the base is its history.
  assert.deepEqual(readBase(write(two, one), root).walls, { "benchmarks/cases/fib": 7 });
  // A row measured at a descendant is not.
  assert.throws(() => readBase(write(one, two), root), /holds a row measured at .* which is not in its history/);
  // A snapshot whose name and contents disagree is a stale-commit base.
  renameSync(join(store, one), join(store, "f".repeat(40)));
  assert.throws(() => readBase(join(store, "f".repeat(40)), root), (error: unknown) => error instanceof ToolingInstrumentError && /cannot be read: .*was accepted at/.test(error.message));
  assert.throws(() => readBase(join(store, "0".repeat(40)), root), /cannot be read: .*c\.tsv is missing.*never a neighbour/);
});

test("the bands are count-bands.json's for each backend's column, and each kind of row has its line", () => {
  assert.deepEqual(readBands(JSON.stringify({ columns: [{ name: "nts C", band_basis_points: 1 }, { name: "nts LLVM", band_basis_points: 2 }] })), { c: 1, llvm: 2 });
  assert.throws(() => readBands(JSON.stringify({ columns: [{ name: "nts C", band_basis_points: 1 }] })), /no band for nts LLVM/);
  assert.deepEqual(comparisonLines({ backend: "llvm", rose: [{ path: "p", text: "1 -> 2" }], lost: [], held: [], dropped: [], pending: [{ path: "q", text: "new" }], invalidated: [], gone: [], unmeasured: [], unsteady: [], stuck: [], streaks: {}, kept: 0,
    snapshot: { metadata: { version: 1, backend: "llvm", revision: "a".repeat(40) }, rows: [] } }), ["nts LLVM ROSE past its band: p: 1 -> 2", "nts LLVM pending, recorded: q: new"]);
});
