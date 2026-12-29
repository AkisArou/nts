import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { zstdCompressSync, zstdDecompressSync } from "node:zlib";
import { testEnvironment } from "../gate/test-environment.ts";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { testScratch } from "../gate/test-scratch.ts";
import { ROW_STAGE } from "./build-details.ts";
import { LAUNCH_COUNT, LAUNCH_PROTOCOL, LAUNCH_WARMUPS, launchCell, type Launch, type LaunchDetails } from "./launch-cell.ts";
import { peakRssCell } from "./peak-rss-cell.ts";
import { approvedRecordMigration } from "./record-migrations.ts";
import { evidencePath, prepareEvidence } from "./run-evidence.ts";
import { COLUMNS, COMPARATORS, POLICY, checkEvidence, checkRecords, publishRun, readRun, readRuns, renderFull, results, retainRun, sealRun,
  strippedResults, type Cell, type Json, type RetainedRun, type RunRecord } from "./run-record.ts";

const script = fileURLToPath(new URL("./run-record.ts", import.meta.url));
const pin = "a".repeat(40), digest = "b".repeat(64), output = "c".repeat(64), answer = output.slice(0, 16);
const launch = (wall: number, rss: number): Launch => ({ wallNanoseconds: wall, status: 0, signal: null, timedOut: false,
  userMicroseconds: 10, systemMicroseconds: 5, maxRssKib: rss, siblingTicks: 0, stdoutSha256: output });
const launches = (wall: number, rss: number): LaunchDetails => ({ protocol: LAUNCH_PROTOCOL, stdoutSha256: output, environmentSha256: digest,
  warmups: Array.from({ length: LAUNCH_WARMUPS }, () => launch(wall * 2, rss)),
  launches: Array.from({ length: LAUNCH_COUNT }, (_, index) => launch(wall + index, rss + index)) });
const launched = (wall: number, rss: number, extra: Record<string, Json> = {}): Cell => launchCell(launches(wall, rss), extra, "");
const product: Record<string, Json> = { argv: ["/product"], recipe: { tool: "app.cli", product: "executable", backend: "c", artifactSha256: digest, command: ["/compiler", "-O3", "/case.ts"] } };
const sized = (shipped: number, stripped: number): Cell => ({ ...launched(1000, 1000, product), executableSize: {
  protocol: "executable-file-bytes-v1", shipped: { path: "/product", bytes: shipped, sha256: digest }, stripped: { path: "/copy", bytes: stripped, sha256: output },
  clang: { path: "/llvm/clang", version: "clang version 23.1.5", sha256: digest }, strip: { path: "/llvm/llvm-strip", version: "LLVM version 23.1.5", sha256: digest },
  stripArguments: ["--strip-all", "/copy"], interpreter: null, needed: [], sharedLibraries: [], sharedLibraryBytes: 0, runtime: "static libc", strippedLaunch: launch(1000, 1000) } });
const timed = (nanoseconds: number): Cell => ({ status: "OK", nanoseconds, spread: 1.01, checksum: answer, verified: true, reason: null,
  details: { argv: ["/raw/command"], samples: [nanoseconds, nanoseconds + 1] } });
const absent = (reason: string): Cell => ({ status: "NOT_PROVIDED", nanoseconds: null, spread: null, checksum: null, verified: false, reason, details: { log: "raw log" } });
const cells = (cell: (column: string, index: number) => Cell) => Object.fromEntries(COLUMNS.map((column, index) => [column, cell(column, index)]));
const floor: Json = { launchFloor: { median: 300, launch: launches(300, 1400) as unknown as Json }, siblingTicks: 3 };

/** One run with a row of every kind, builds, refusals and raw samples. */
function whole(label = "one", at = "2027-02-01T12:00:00.000Z", scale = 1): RunRecord {
  const row = (name: string, rest: object) => ({ name, workloadIdentity: digest, eligibleForBest: true, conditions: null, verdicts: {}, ...rest });
  const rss = (input: number) => row("rss-" + input, { kind: "peak-rss", sized: { case: "trees", function: "work", input }, conditions: floor,
    cells: cells((column, index) => column === "ScriptC" ? { ...absent("refused | whole\nreason"), peakRss: null } : peakRssCell(launched(1000 * input + index, 2000 + index), column)) });
  const receipt = { version: 1, command: "/raw/command", args: ["-c"], status: 0, reason: null, unavailable: null, sampledAtBound: null,
    waited: { version: 1, cpu_measure: "wait4-rusage-v1", pid: 7, wall_s: 2, user_s: 1.5, sys_s: 0.25, exit: 0, signal: 0, exec_errno: 0 } };
  const killed = { ...receipt, status: 124, reason: "clang timed out", waited: null, unavailable: "killed", sampledAtBound: { pid: 9, cpu_s: 60 } };
  const rows = [
    row("loop", { conditions: { load: "raw load" }, cells: cells((column, index) => column === "Bun AOT" ? absent("no build") : timed(100 * scale + index)),
      builds: { version: 1, stages: [{ kind: "external", column: "nts C", phase: "clang", receipt }, { kind: "external", column: "nts LLVM", phase: "clang", receipt: killed },
        { kind: "thread", column: ROW_STAGE, phase: "capture", cpu_s: 0.5, basis: "getrusage-RUSAGE_THREAD-v1; shared checker CPU excluded", complete: true }] } }),
    row("startup-empty", { kind: "launch", conditions: floor, cells: cells((column, index) => column === "Java" ? absent("no JVM") : launched(500 + index, 1200 + index)) }),
    rss(10), rss(20),
    row("size-hello", { kind: "executable-size", conditions: { sizeOracle: launched(1000, 1000) as unknown as Json },
      cells: cells((column, index) => column === "node" ? { ...absent("no product"), executableSize: null } : sized(4000 + index, 3000 + index)) }),
  ];
  return sealRun({ schemaVersion: 1, id: `2027-02-01-${pin}-${label}`, startedAt: at, finishedAt: at, complete: true, inventory: rows.map((one) => one.name), columns: [...COLUMNS],
    sourceCommit: pin, compiler: { commit: pin, sha256: digest }, harness: { identity: digest, contract: "opaque-bit-input-v1", files: [{ path: "loop.ts", sha256: digest }] },
    machine: { identity: "host-core-4", conditions: { cpu: 4 } }, comparators: Object.fromEntries(COMPARATORS.map((name) => [name, { version: "1", commit: pin, sha256: digest, command: [name] }])),
    verdictPolicy: POLICY, provenance: { session: { kind: "test" } }, rows });
}
const files = (keep: string, run: { id: string }) => ({ evidence: join(keep, "nts-benchmarks", run.id + ".json.zst") });
const read = (path: string): RetainedRun => readRun(JSON.parse(readFileSync(path, "utf8")));
const sha256 = (path: string) => createHash("sha256").update(readFileSync(path)).digest("hex");
const fails = (found: ReturnType<typeof checkEvidence>, why: RegExp) => { assert.equal(found.state, "wrong"); assert.match((found as { why: string }).why, why); };

test("a published run is a small record and one compressed evidence file, and reads the same without the evidence", t => {
  const root = testScratch(t, "bench-evidence"), keep = join(root, "keep"), before = whole("before", "2027-01-31T12:00:00.000Z", 0.5), run = whole();
  publishRun(root, before, keep, false);
  const path = publishRun(root, run, keep, false), { evidence } = files(keep, run), text = readFileSync(path, "utf8");
  // The evidence is the whole sealed run, in the folder's index and its list of digests.
  assert.equal(zstdDecompressSync(readFileSync(evidence)).toString("utf8"), JSON.stringify(run, null, 2) + "\n");
  assert.deepEqual(read(path).evidence, { path: evidencePath(run.id), sha256: sha256(evidence) });
  assert.ok(readFileSync(join(keep, "SHA256SUMS"), "utf8").split("\n").includes(`${sha256(evidence)}  nts-benchmarks/${run.id}.json.zst`));
  const kept = `nts-scratch/keep/nts-benchmarks/${run.id}.json.zst`;
  assert.ok(readFileSync(join(keep, "index.tsv"), "utf8").split("\n").includes([kept, kept, sha256(evidence), `results/benchmarks/runs/${run.id}.json`].join("\t")));
  // The record holds no raw value, and is the reduction of the whole run.
  for (const raw of ["raw load", "raw log", "/raw/command", "wallNanoseconds\":500", "siblingTicks\":3"]) assert.ok(!text.includes(raw), raw);
  assert.deepEqual(read(path), retainRun(run, read(path).evidence));
  assert.equal(text.split("\n").filter((line) => line.startsWith('{"name":')).length, run.rows.length, "a row to a line");
  // Every reader works with the evidence gone, and says what the whole runs say.
  rmSync(keep, { recursive: true });
  const back = readRuns(root), wholes = [before, run].map((one) => retainRun(one)), page = readFileSync(join(root, "results/benchmarks/full.md"), "utf8");
  assert.deepEqual(results(back)!.rows.map((row) => row.backends), results(wholes)!.rows.map((row) => row.backends));
  assert.deepEqual(strippedResults(back)!.rows.map((row) => row.backends), strippedResults(wholes)!.rows.map((row) => row.backends));
  const named = `the run's evidence, \`${evidencePath(run.id)}\` (SHA-256 ${back[1]!.evidence!.sha256})`;
  assert.ok(page.includes(named));
  assert.equal(page.replace(named, "the run JSON"), renderFull(wholes));
  for (const part of ["1.750000 CPU s", "clang timed out", "60.000 CPU s sampled", "launch floor", "/bin/true peak RSS", "startup-empty, launch floor", "refused \\| whole reason", "**SLOWER THAN BEST**"])
    assert.ok(page.includes(part), part);
});

test("the evidence check names a changed sample, another run's evidence and an edited record, and never calls a missing file ok", t => {
  const root = testScratch(t, "bench-evidence-check"), keep = join(root, "keep"), run = whole(), other = whole("other");
  const path = publishRun(root, run, keep, false); publishRun(root, other, keep, false);
  const { evidence } = files(keep, run), bytes = readFileSync(evidence), record = read(path);
  assert.deepEqual(checkEvidence(record, keep), { state: "ok" });
  const replaced = (value: RunRecord) => { const packed = zstdCompressSync(JSON.stringify(value)); writeFileSync(evidence, packed); return { ...record, evidence: { path: record.evidence!.path, sha256: sha256(evidence) } }; };

  const sampled = structuredClone(run);
  (sampled.rows[0]!.cells["nts C"]!.details as { samples: number[] }).samples[0] = 99;
  replaced(sampled);
  fails(checkEvidence(record, keep), /has SHA-256 [0-9a-f]{64}, not the record's [0-9a-f]{64}/);
  // A record that also names the changed file's digest is caught by the samples themselves, where the value is derived from them.
  const relaunched = structuredClone(run);
  for (const one of (relaunched.rows[1]!.cells["nts C"]!.details as unknown as { launch: LaunchDetails }).launch.launches) one.wallNanoseconds += 50;
  fails(checkEvidence(replaced(relaunched), keep), /startup-empty\/nts C: launch value is not the median of its launches/);

  fails(checkEvidence(replaced(other), keep), new RegExp("the evidence is of run " + other.id));

  writeFileSync(evidence, bytes);
  const slower = structuredClone(run); slower.rows[0]!.cells["nts C"]!.nanoseconds = 140;
  const edited = retainRun(sealRun(slower), record.evidence);
  fails(checkEvidence(edited, keep), /the record differs from its evidence at run\.rows\.loop\.cells\.nts C\.nanoseconds/);

  rmSync(evidence);
  assert.deepEqual(checkEvidence(record, keep), { state: "not present" });
  const command = () => spawnSync(process.execPath, [script, "check-evidence", root, keep], { env: testEnvironment(), encoding: "utf8" });
  const missing = command();
  assert.equal(missing.status, 0, missing.stderr);
  assert.match(missing.stdout, new RegExp(`^${run.id}: not present$`, "m"));
  assert.match(missing.stdout, /^1 ok, 1 not present, 0 wrong in /m);
  writeFileSync(evidence, "not the evidence");
  const wrong = command();
  assert.equal(wrong.status, 1); assert.match(wrong.stdout, new RegExp(`^${run.id}: wrong: .*SHA-256`, "m"));
});

test("publication refuses a folder without room or that cannot be written, by name, and then writes no record", t => {
  const root = testScratch(t, "bench-evidence-room"), keep = join(root, "keep"), run = whole();
  const prepared = prepareEvidence(keep, run.id, JSON.stringify(run), () => 2 ** 20);
  assert.throws(prepared.store, (error: Error) => error.message.includes(`no room for the evidence of benchmark run ${run.id}`) && error.message.includes(keep));
  assert.deepEqual(readdirSync(join(keep, "nts-benchmarks")), []);
  assert.equal(existsSync(join(keep, "index.tsv")), false);
  rmSync(keep, { recursive: true }); writeFileSync(keep, "a file where the folder belongs");
  assert.throws(() => publishRun(root, run, keep, false), (error: Error) => error.message.includes(keep));
  assert.deepEqual(readdirSync(join(root, "results/benchmarks/runs")), []);
  assert.equal(existsSync(join(root, "results/benchmarks/full.md")), false);
});

test("publishing a run again changes nothing in either form, and other bytes for it are refused before anything is written", t => {
  const root = testScratch(t, "bench-evidence-again"), keep = join(root, "keep"), run = whole();
  const path = publishRun(root, run, keep, false), { evidence } = files(keep, run);
  const state = () => [path, evidence, join(keep, "index.tsv"), join(keep, "SHA256SUMS")].map((file) => sha256(file));
  const first = state();
  assert.equal(publishRun(root, run, keep, false), path);
  assert.equal(publishRun(root, read(path), keep, false), path);
  assert.deepEqual(state(), first);
  const changed = whole("one", run.startedAt!, 2);
  assert.throws(() => publishRun(root, changed, keep, false), /immutable run already exists with different bytes/);
  const bare = join(root, "bare"); mkdirSync(bare);
  assert.throws(() => publishRun(bare, changed, keep, false), /the evidence kept for benchmark run .* holds a different run/);
  assert.deepEqual(readdirSync(join(bare, "results/benchmarks/runs")), []);
  assert.deepEqual(state(), first);
  // Evidence left by a publication that stopped before its record is used, not written again.
  const kept = statSync(evidence).mtimeMs; rmSync(path); publishRun(root, run, keep, false);
  assert.deepEqual(state(), first); assert.equal(statSync(evidence).mtimeMs, kept);
  // A second tree takes the retained record, but only beside evidence that is ok.
  const second = join(root, "second"); mkdirSync(second);
  assert.equal(readFileSync(publishRun(second, read(path), keep, false), "utf8"), readFileSync(path, "utf8"));
  rmSync(evidence);
  const third = join(root, "third"); mkdirSync(third);
  assert.throws(() => publishRun(third, read(path), keep, false), /the evidence of .* is not present/);
  assert.equal(existsSync(join(third, "results/benchmarks/full.md")), false);
});

test("a whole run in the store is no record, and publishing it again does not hide it", t => {
  const root = testScratch(t, "bench-evidence-old"), keep = join(root, "keep"), run = whole(), path = join(root, "results/benchmarks/runs", run.id + ".json");
  mkdirSync(dirname(path), { recursive: true });
  const text = JSON.stringify(run, null, 2) + "\n"; writeFileSync(path, text);
  assert.throws(() => readRuns(root), /a published record names its evidence: /);
  assert.throws(() => publishRun(root, run, keep, false), /immutable run already exists with different bytes/);
  assert.equal(readFileSync(path, "utf8"), text); assert.equal(existsSync(keep), false);
});

test("a retained record's own mistakes are refused by name", t => {
  const root = testScratch(t, "bench-evidence-shape"), keep = join(root, "keep"), run = whole(), path = publishRun(root, run, keep, false);
  type Loose = { evidence: { path: string }; rows: { launchFloor?: unknown; builds: { stages: { receipt: { waited: unknown } }[] }; verdicts: Record<string, Record<string, { kind: string }>>; cells: Record<string, Record<string, unknown>> }[] };
  const broken = (edit: (record: Loose) => void) => { const record = JSON.parse(readFileSync(path, "utf8")) as Loose; edit(record); return () => readRun(record); };
  assert.throws(broken((record) => { record.evidence.path = evidencePath("2027-02-01-" + pin + "-other"); }), /evidence names another run's file/);
  assert.throws(broken((record) => { record.rows[0]!.cells["nts C"]!.details = null; }), /loop\/nts C: missing or unknown field/);
  assert.throws(broken((record) => { record.rows[0]!.launchFloor = { median: 1, peakRss: 1 }; }), /a launch floor belongs to launched rows only/);
  assert.throws(broken((record) => { record.rows[0]!.builds.stages[0]!.receipt.waited = null; }), /invalid retained build stage/);
  assert.throws(broken((record) => { record.rows[0]!.verdicts["nts C"]!.node!.kind = "WON"; }), /recorded verdict: loop/);
  assert.throws(broken((record) => { record.rows[2]!.cells["nts C"]!.peakRss = null; }), /a peak RSS belongs to a measured cell/);
  assert.throws(broken((record) => { record.rows[4]!.cells["nts C"]!.recipe = null; }), /a size and its recipe belong to a measured cell/);
});

test("the record check holds retained records without their evidence", t => {
  const root = testScratch(t, "bench-evidence-gate"), keep = join(root, "keep");
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: root, env: testEnvironment(), stdio: "pipe" });
  git("init", "-q"); git("config", "user.name", "evidence control"); git("config", "user.email", "test@example.invalid");
  writeFileSync(join(root, ".gitignore"), "target/\nkeep/\n"); git("add", ".gitignore"); git("commit", "-qm", "initial");
  publishRun(root, whole(), keep);
  rmSync(keep, { recursive: true });
  assert.deepEqual(checkRecords(root), { runs: 1, complete: 1 });
});

test("the migrations ledger leads from a run as published to its record now, and accepts no step on the way", () => {
  const run = "2026-11-24-d9941ea0f4e8-c3770a55231b4a27ad84b26fa0e3fdac", published = "0f1686a88596e0a7f455af54eba777c5c90fb96d", corrected = "b71eb78654d32ff19d7ca5bcffab1a9cb37d9390";
  const now = "6c9a453f224cc5e9644eca5fb3f7090871c0624d";
  assert.equal(approvedRecordMigration(run, published, now), true);
  assert.equal(approvedRecordMigration(run, published, corrected), false);
  assert.equal(approvedRecordMigration(run, now, published), false);
  assert.equal(approvedRecordMigration(run.replace("11-24", "11-25"), published, now), false);
});
