import { testUserManager, spawnTestUnit } from "../gate/test-unit.ts";
import {fixedMembersUnitCommand} from '../gate/test-cgroup-members.ts';
import {fixtureEnvironment} from "../gate/test-environment.ts";
import { copyModuleClosure } from "../gate/module-closure-fixture.ts";
// node --test tooling/full-check/bench.test.ts
//
// How the benchmarks unit asks for joint memory and CPU admission in its
// own tree, and what it keeps of a run: the record
// in nts-bench's results-only commit on verified, nothing else; and how that
// record is published on main, by main's own run-record.ts, as a results-only
// commit there.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { look, newJob, readOutcome } from "./background.ts";
import { admission, benchWithLock, FULL_MD, measureJob, publishAt, publishRecord, recoverLostBenchmark, resultsCommit, RUNS, slowerRows, type MeasureJob, type MeasureOutcome } from "./bench.ts";
import { Git } from "./git.ts";
import { checkoutIn, fakeGate, publishEveryRun, repository, stubBench } from "./repository-fixture.ts";
import { candidateEnvironmentFixture } from "./run-environment-fixture.ts";
import {hostEnvironment} from '../gate/host-environment.ts';
import { LOG_DIR, lineView } from "../gate/live-admission.ts";
import { gateEnvironment } from "../gate/canonical-environment.ts";
import { hostObservations } from "../gate/host-observations.ts";
import { ownMemory } from "../gate/test-memory.ts";
import { closeRunTemporary } from "../gate/run-temporary-lifetime.ts";
import { waitFor } from "../gate/test-wait.ts";
import { fixtureToolingSlice } from "../gate/tooling-slice-fixture.ts";
import { treeProcessFixture } from "../landing/tree-users-fixture.ts";
import { COLUMNS, COMPARATORS, parseRun, POLICY, sealRun, type Cell, type RunRecord } from "../bench/run-record.ts";
import { renderFull, results } from "../bench/whole-run-fixture.ts";
import { OWN_BEST_REGRESSION } from '../bench/own-best-marker.ts';
import { removable } from "../gate/run-temporary.ts";
import {assertMeasurementDrained, runSession, SESSION_JOURNAL, type SessionBudgetObservation} from './bench-session.ts';
import { digestOf, requireCoveredDepInfo, sourceDigest } from "../bench/source-identity.ts";

test('a partial session budget observation fails before accessing a live unit',async()=>{
  await assert.rejects(runSession('/unused','/unused','/unused','/unused','unused',500,'/unused',{} as SessionBudgetObservation),/session budget observation is incomplete/);
});

function scratch(t: TestContext, prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  t.after(() => { removable(dir); rmSync(dir, { recursive: true, force: true }); });
  return dir;
}

test("the session verifies Cargo's build checkout and refuses wrong or dirty sources", t => {
  const repo = repository(t), gate = fakeGate(repo);
  const entry = "tooling/bench/run-session.ts", source = "tooling/bench/src/main.rs";
  copyModuleClosure([entry], repo.dir);
  repo.git.run(["add", "--", "."]);
  const commit = repo.commit({
    "Cargo.lock": "lock\n",
    [source]: "fn main() {}\n",
    "tooling/cli/source-roots.txt": `nts: Cargo.lock\nnts-bench: Cargo.lock ${source}\npinned: third_party/node-source\n`,
  }, "verified benchmark sources");
  assert.equal(gate.run(commit, ["build"], "core").verdict, "green");
  assert.equal(gate.forLayout({ tree: repo.layout.bench, target: repo.layout.benchTarget }).run(commit, ["build"], "bench-build").verdict, "green");

  const run = join(repo.root, "benchmark-run"), binary = join(run, "nts-bench");
  mkdirSync(run);
  const copy = (target: string) => {
    for (const file of ["nts-bench", "nts-bench.d", "nts", "nts.d"])
      copyFileSync(join(target, "release", file), join(run, file));
  };
  const env = { ...fixtureEnvironment(t), NTS_BENCH_COMPARATOR_CACHE: join(repo.root, "comparators") };
  const tree = repo.layout.bench, digest = sourceDigest(tree, commit, "nts-bench");
  const begin = (named = digest) => spawnSync(process.execPath, [join(tree, entry), "begin", tree, binary, named],
    { cwd: tree, env, encoding: "utf8" });
  const refused = (named: string, reason: RegExp) => {
    const result = begin(named);
    assert.equal(result.status, 1, result.stdout + result.stderr);
    assert.match(result.stderr, reason);
  };

  copy(repo.layout.target); // Main's route built at this same commit in the core checkout.
  refused(digest, /dep-info names no Cargo\.lock/);
  copy(repo.layout.benchTarget);
  const accepted = begin();
  assert.equal(accepted.status, 0, accepted.stderr);
  assert.equal(JSON.parse(accepted.stdout).compiler.commit, commit);
  requireCoveredDepInfo(join(run, "nts"), "nts", tree, commit);

  const later = repo.commit({ [source]: "fn main() { println!(\"different commit\"); }\n" }, "other benchmark sources");
  const mismatch = new RegExp(`nts-bench was not built from ${commit.slice(0, 12)}'s sources`);
  refused(sourceDigest(repo.dir, later, "nts-bench"), mismatch);
  const dirty = Buffer.from("fn main() { println!(\"dirty build\"); }\n");
  const dirtyDigest = digestOf([{ path: "Cargo.lock", content: readFileSync(join(tree, "Cargo.lock")) }, { path: source, content: dirty }]);
  writeFileSync(join(tree, source), dirty);
  refused(dirtyDigest, /benchmark source tree is dirty: tooling\/bench\/src\/main\.rs/);
  writeFileSync(join(tree, source), "fn main() {}\n");
  refused(dirtyDigest, mismatch);
});

function inUnit(t: TestContext, root: string, body: (unit: string) => string) {
  const unit = `nts-test-bench-session-${randomUUID()}`, script = join(root, "unit.ts");
  writeFileSync(script, body(unit));
  const memory = ownMemory(join(root, "own-memory")), { slice } = fixtureToolingSlice(t);
  const NTS_MEASUREMENT_LOCK = join(root, "measurement.lock");
  const env = gateEnvironment(hostEnvironment(process.env), { run: join(root, "canonical"), standalone: true,
    owned: { ...memory, NTS_TOOLING_SLICE: slice, NTS_MEASUREMENT_LOCK } }).env;
  const setenv = Object.entries(env).filter((entry): entry is [string, string] => entry[1] !== undefined).map(([key, value]) => `--setenv=${key}=${value}`);
  t.after(() => { testUserManager("systemctl", ["stop", unit], { env:fixtureEnvironment(t) }); });
  const ran = spawnTestUnit([`--slice=${slice}`, `--unit=${unit}`, "--collect", "--wait", "--pipe", "--quiet",
    "--property=LimitCORE=0", "--property=CPUAffinity=0-3 6-31",
    ...setenv, ...fixedMembersUnitCommand([process.execPath, script])], { env:fixtureEnvironment(t) });
  assert.equal(ran.status, 0, ran.stdout + ran.stderr);
  return { ...memory, NTS_MEASUREMENT_LOCK };
}

test("the results-only commit on its base is the run's; anything else is named", t => {
  const repo = repository(t), run = scratch(t, "full-check-bench-");
  const verified = repo.commit({ "a.txt": "1\n" }, "verified");
  assert.deepEqual(resultsCommit(repo.git, verified), { none: "nts-bench committed no run record" });
  stubBench()(repo.dir, run);
  assert.deepEqual(resultsCommit(repo.git, verified), { commit: repo.git.run(["rev-parse", "HEAD"]) });

  const other = repo.commit({ "b.txt": "2\n" }, "an ordinary commit");
  assert.deepEqual(resultsCommit(repo.git, verified), { none: `the tree's HEAD ${other.slice(0, 12)} is not a results commit on ${verified.slice(0, 12)}` });
  stubBench({ stray: true })(repo.dir, run);
  assert.deepEqual(resultsCommit(repo.git, other), { none: "the results commit also changes stray.txt" });
});

test("rows full.md marks slower than their own ratio best are read by case", () => {
  const page = ["# Benchmark results", "| Case | nts C | nts C own best ratios |", "|---|---|---|",
    `|awfy-list|9.68 µs|node: 0.968×; best 0.900×; abc; [run](runs/x.json) **SLOWER THAN BEST**<br>${OWN_BEST_REGRESSION}|`, "|arrays|1.39 µs|node: outlier **SLOWER THAN BEST**|",
    "Prose that mentions **SLOWER THAN BEST** is not a row."].join("\n");
  assert.deepEqual(slowerRows(page), ["awfy-list"]);
});

test('the nightly reader consumes the real ratio model without absolute-time load alarms',()=>{
  const pin='a'.repeat(40),digest='b'.repeat(64);
  const make=(day:number,scale:number,ntsScale=1)=>sealRun({
    schemaVersion:1,id:`2026-11-0${day}-${pin}-ratio`,startedAt:`2026-11-0${day}T12:00:00Z`,finishedAt:`2026-11-0${day}T12:00:00Z`,complete:true,
    inventory:['ratio-case'],columns:[...COLUMNS],sourceCommit:pin,compiler:{commit:pin,sha256:digest},
    harness:{identity:digest,contract:'ratio-control',files:[{path:'loop.ts',sha256:digest}]},machine:{identity:'private-ratio-machine',conditions:{}},
    comparators:Object.fromEntries(COMPARATORS.map(name=>[name,{version:'1',commit:pin,sha256:digest,command:[name]}])),verdictPolicy:POLICY,provenance:null,
    rows:[{name:'ratio-case',workloadIdentity:digest,eligibleForBest:true,conditions:null,verdicts:{},cells:Object.fromEntries(COLUMNS.map(name=>[name,{
      status:'OK',nanoseconds:(name==='nts C'?80*ntsScale:100)*scale,spread:1,checksum:'4000000000000000',verified:true,reason:null,details:null,
    } satisfies Cell]))}],
  });
  const old=make(1,1),uniform=make(2,3),changed=make(2,3,1.5);
  assert.deepEqual(slowerRows(renderFull([old,uniform])),[]);
  const nodeOnly=make(2,1),nodeRow=nodeOnly.rows[0];assert.ok(nodeRow);
  const nodeCell=nodeRow.cells.node;assert.ok(nodeCell);nodeCell.nanoseconds!/=2;
  const outlier=renderFull([old,sealRun(nodeOnly)]);assert.ok(outlier.includes('**RATIO LOSS**'));
  assert.deepEqual(slowerRows(outlier),[],'a per-comparator detail marker cannot create a nightly row alarm');
  const page=renderFull([old,changed]);assert.deepEqual(slowerRows(page),['ratio-case']);assert.match(page,/node: .*\*\*SLOWER THAN BEST\*\*/);
  const partial = sealRun({
    ...make(2, 3, 0.9), complete: false, inventory: ["ratio-case", "unreached"],
    provenance: { session: { kind: "recovered", status: 143, end: "SIGTERM (exit 143)", unreached: ["unreached"] } },
  });
  const completePage = renderFull([old]);
  const partialPage = renderFull([old, partial]);
  assert.ok(partialPage.startsWith(completePage), "the newest complete table is byte-identical");
  assert.match(partialPage.slice(completePage.length), /Latest partial run[\s\S]*SIGTERM \(exit 143\)[\s\S]*1 of 2 workloads[\s\S]*Unreached workloads: unreached/);
  assert.match(renderFull([partial]), /No complete run has been retained[\s\S]*Latest partial run/);

  const next = make(3, 3, 1.5);
  const later = sealRun({ ...next, inventory: ["ratio-case", "unreached"], rows: [
    next.rows[0], { ...next.rows[0], name: "unreached" },
  ] });
  const prior = sealRun({ ...old, inventory: later.inventory, rows: [
    old.rows[0], { ...old.rows[0], name: "unreached" },
  ] });
  const withoutPartial = results([prior, later])!, withPartial = results([prior, partial, later])!;
  assert.equal(withPartial.rows[0]!.backends["nts C"].ownBest.node?.best.run, partial.id,
    "a recovered measurement can establish the ordinary own-best ratio");
  assert.deepEqual(withPartial.rows[1], withoutPartial.rows[1], "the unreached case keeps its complete history");
  assert.equal(renderFull([prior, partial, later]).includes("Latest partial run"), false, "the newer complete run supersedes the notice");
});

test("the session takes joint admission with its key and history; a refused payload keeps its log and reason", t => {
  const root = scratch(t, "full-check-lock-");
  const tree = join(root, "tree"), run = join(root, "run"), history = join(root, "target/gate-costs");
  for (const dir of [tree, run]) mkdirSync(dir);
  const binary = join(run, "nts-bench");
  writeFileSync(binary, [
    "#!/bin/sh",
    'test -f "$NTS_MEASUREMENT_LOCK/pid" || exit 2',
    'printf "%s\\n" "$@" > argv',
    'printf "%s\\n" "$NTS_MEMORY_PRIORITY" "${NTS_MACHINE_JOB:+inside a job}" "$NTS_GATE_COSTS_DIR" "$NTS_BENCH_CPUS" > memory',
    'printf "%s\\n" "${SYSTEMD_EXEC_PID-}" "${INVOCATION_ID-}" "${MANAGERPID-}" "$TMPDIR" > identity',
    'if [ -e refuse ]; then echo "not admitted: another program ran on CPU 5" >&2; exit 75; fi',
    'echo "nts-bench measured"',
    "",
  ].join("\n"), { mode: 0o755 });
  const memory = inUnit(t, root, unit => `import {benchWithLock} from ${JSON.stringify(import.meta.url.replace(/bench.test.ts$/, "bench.ts"))};
import {writeFileSync} from 'node:fs';
process.env.SYSTEMD_EXEC_PID = process.env.INVOCATION_ID = process.env.MANAGERPID = 'parent-unit-marker';
const bench = benchWithLock(${JSON.stringify(binary)}, ${JSON.stringify(history)}, ${JSON.stringify(unit)});
writeFileSync(${JSON.stringify(join(run, "first.json"))}, JSON.stringify(bench(${JSON.stringify(tree)}, ${JSON.stringify(run)})));
writeFileSync(${JSON.stringify(join(tree, "refuse"))}, '');
writeFileSync(${JSON.stringify(join(run, "second.json"))}, JSON.stringify(bench(${JSON.stringify(tree)}, ${JSON.stringify(run)})));
`);
  assert.deepEqual(JSON.parse(readFileSync(join(run, "first.json"), "utf8")), { admitted: true, status: 0, wrapperStatus: 0 });
  const argv = readFileSync(join(tree, "argv"), "utf8").split("\n").filter(Boolean);
  assert.deepEqual(argv, ["--root", tree, "--journal", join(run, SESSION_JOURNAL)]);
  assert.deepEqual(readFileSync(join(tree, "memory"), "utf8").split("\n").filter(Boolean), ["full-check", "inside a job", history, "4"]);
  assert.equal(lineView(memory.NTS_MEMORY_LEDGER).started.length, 0, "the session's start ends with it");
  assert.equal(existsSync(memory.NTS_MEASUREMENT_LOCK), false, "the mutex was released");
  const identity = readFileSync(join(tree, "identity"), "utf8").split("\n");
  assert.deepEqual(identity.slice(0, 3), ["", "", ""], "a canonical command never receives another unit's systemd metadata");
  assert.ok(identity[3]!.startsWith(root), "the command owns temporary storage under the run");
  assert.deepEqual(JSON.parse(readFileSync(join(run, "second.json"), "utf8")), { admitted: false, reason: "not admitted: another program ran on CPU 5" });
  assert.match(readFileSync(join(run, "bench.log"), "utf8"), /nts-bench measured[\s\S]*not admitted: another program ran on CPU 5/);
});

for (const ending of ["released", "lost supervisor"] as const) test(`waiting for the reserved core spends none of the session's budget (${ending})`, async t => {
  const root = scratch(t, "full-check-held-lock-"), tree = join(root, "tree"), run = join(root, "run");
  const lost = ending === "lost supervisor";
  const result = join(run, "outcome.json"), ran = join(run, "ran"), binary = join(run, "measure"), finish = join(run, "finish");
  for (const dir of [tree, run]) mkdirSync(dir);
  // The payload ends once the test has seen its budget start.
  writeFileSync(binary, `#!${process.execPath}
import {existsSync, watch, writeFileSync} from "node:fs";
await new Promise(resolve => {
  const observer = watch(${JSON.stringify(run)}, () => { if (existsSync(${JSON.stringify(finish)})) { observer.close(); resolve(); } });
  if (existsSync(${JSON.stringify(finish)})) { observer.close(); resolve(); }
});
writeFileSync(${JSON.stringify(ran)}, "measured");
`, { mode: 0o755 });
  inUnit(t, root, unit => `import assert from 'node:assert/strict';
import {existsSync,mkdirSync,readdirSync,rmSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {readMeasurementUnit,runSession} from ${JSON.stringify(new URL("./bench-session.ts", import.meta.url).href)};
import {waitFor} from ${JSON.stringify(new URL("../gate/test-wait.ts", import.meta.url).href)};
import {measurementQueue} from ${JSON.stringify(new URL("../gate/measurement-admission.ts", import.meta.url).href)};
const lock=process.env.NTS_MEASUREMENT_LOCK;
const tickets=measurementQueue(lock);
mkdirSync(lock);writeFileSync(join(lock,'pid'),String(process.pid));
let budgets=0,cancelled=false,ended=false;
const running=runSession(${JSON.stringify(tree)},${JSON.stringify(run)},${JSON.stringify(binary)},${JSON.stringify(join(root, "history"))},${JSON.stringify(unit)},500,${JSON.stringify(join(run, SESSION_JOURNAL))},
 {schedule(_expire,milliseconds){assert.equal(milliseconds,500);budgets++;return()=>{cancelled=true;};}}).then(result=>{ended=true;return result;});
await waitFor('the nightly session to queue behind the sitting',()=>existsSync(tickets)&&readdirSync(tickets).some(name=>name.endsWith('.json')));
assert.equal(ended,false);
assert.equal(budgets,0,'a waiting session has no budget running');
assert.equal(readMeasurementUnit(${JSON.stringify(run)}).budgetUntil,undefined);
${lost ? "process.exit(0);" : "rmSync(lock,{recursive:true});"}
await waitFor('the budget to start with the measurement',()=>budgets>0);
assert.ok(Number.isFinite(readMeasurementUnit(${JSON.stringify(run)}).budgetUntil));
writeFileSync(${JSON.stringify(finish)},'');
const outcome=await running;assert.deepEqual([budgets,cancelled],[1,true]);
assert.deepEqual(readdirSync(tickets),[]);
writeFileSync(${JSON.stringify(result)},JSON.stringify(outcome));
`);
  // The measurement's unit is bound to its supervisor's, and goes with it.
  if (lost) await waitFor("the waiting measurement to stop with its supervisor", () => {
    try { assertMeasurementDrained(run); return true; } catch { return false; }
  });
  assert.equal(existsSync(ran), !lost);
  if (lost) assert.equal(recoverLostBenchmark(tree, run), null, "a night that never held the core is started again");
  else assert.deepEqual(JSON.parse(readFileSync(result, "utf8")), { admitted: true, status: 0, wrapperStatus: 0 });
});

test("why a run was not admitted is the last refusal its log gives, the lock's or nts-bench's", () => {
  const waiting = "with-lock: waiting for CPUs 4-5 to run no other program and stay at least 90% idle on average for 45 s (limit 180 s)";
  assert.equal(admission(`${waiting}\nwith-lock: CPUs 4-5 did not become quiet; releasing the measurement lock without starting a run\n`),
    "with-lock: CPUs 4-5 did not become quiet; releasing the measurement lock without starting a run");
  assert.equal(admission(`${waiting}\nnot admitted: another program ran on CPU 5, its sibling, before this run started\n`),
    "not admitted: another program ran on CPU 5, its sibling, before this run started");
  assert.equal(admission(""), "exit 75, and the log says no more");
});

function measuredFrames(commit: string, headerOnly = false): string {
  const cases = ["control", "not-reached"];
  const metadata = { schemaVersion: 1, id: "2026-11-10-" + commit.slice(0, 12) + "-budget", startedAt: null, finishedAt: null,
    complete: false, inventory: cases, columns: [...COLUMNS], sourceCommit: commit, compiler: { commit, sha256: "b".repeat(64) },
    harness: { identity: "b".repeat(64), contract: "budget-control", files: [] }, machine: { identity: "private-budget-machine", conditions: {} },
    comparators: Object.fromEntries(COMPARATORS.map(c => [c, null])), verdictPolicy: POLICY, provenance: {} };
  const measurement = { ns_per_op: 100, checksum: "4000000000000000", spread: 1 };
  const observed = { shown: "control", workload: null, source_capture: null,
    results: [measurement, measurement, null, measurement, measurement, null],
    absences: { outcomes: {}, jvm: null, cpp: null }, node: measurement, bun: measurement };
  // A durable row already belongs to this run. The active case never returns;
  // the supplied budget event must stop its unit before publishing this prefix.
  // Header only: the producer has synced its header and no case has completed.
  const header = JSON.stringify({ version: 1, metadata, cases, requested: [], lanes: null }) + "\n";
  if (headerOnly) return header + '{"name":"control"';
  return header +
    JSON.stringify({ name: "control", measured: observed, failure: null, conditions: {}, spoiled: false, failed: [] }) + "\n" + '{"name":"not-reached"';
}

/** A header-only budget night: every case NOT_RUN for the budget, none measured. */
function assertAllNotRun(value: unknown, unreached: string[]): RunRecord {
  const night = parseRun(value);
  assert.equal(night.complete, false);
  assert.deepEqual(night.rows.map(row => row.name), unreached);
  for (const row of night.rows) for (const [column, cell] of Object.entries(row.cells)) {
    assert.equal(cell.status, "NOT_RUN", `${row.name} ${column}`);
    assert.match(cell.reason ?? "", /time budget/, `${row.name} ${column}`);
  }
  assert.deepEqual(night.provenance && typeof night.provenance === "object" && !Array.isArray(night.provenance)
    ? (night.provenance.session as { unreached?: unknown }).unreached : undefined, unreached);
  return night;
}

/** full.md, own-best and coverage read a budget-stopped night with no completed row as a notice, never a sitting. */
function assertBudgetNightLeavesReadersAlone(night: RunRecord) {
  const day = 86_400_000, at = Date.parse(night.finishedAt!);
  const pin = "a".repeat(40), digest = "b".repeat(64);
  const complete = (offset: number, scale: number) => {
    const stamp = new Date(at + offset * day).toISOString();
    return sealRun({
      schemaVersion: 1, id: `${stamp.slice(0, 10)}-${pin.slice(0, 12)}-${offset < 0 ? "prior" : "later"}`, startedAt: stamp, finishedAt: stamp,
      complete: true, inventory: night.inventory, columns: [...COLUMNS], sourceCommit: pin, compiler: { commit: pin, sha256: digest },
      harness: { identity: digest, contract: night.harness.contract, files: [] }, machine: { identity: night.machine.identity, conditions: {} },
      comparators: Object.fromEntries(COMPARATORS.map(name => [name, { version: "1", commit: pin, sha256: digest, command: [name] }])),
      verdictPolicy: POLICY, provenance: null,
      rows: night.inventory.map(name => ({ name, workloadIdentity: digest, eligibleForBest: true, conditions: null, verdicts: {},
        cells: Object.fromEntries(COLUMNS.map(column => [column, { status: "OK", nanoseconds: (column === "nts C" ? 80 * scale : 100), spread: 1,
          checksum: "4000000000000000", verified: true, reason: null, details: null } satisfies Cell])) })),
    });
  };
  const prior = complete(-1, 1), later = complete(1, 1.5);
  assert.ok(night.machine.identity && night.harness.contract, "the night is a candidate for the same own-best history");

  // The night is newest: the complete table is byte-identical, followed by its notice.
  const priorPage = renderFull([prior]), nightPage = renderFull([prior, night]);
  assert.ok(nightPage.startsWith(priorPage), "the newest complete table is unchanged");
  assert.match(nightPage.slice(priorPage.length),
    /Latest partial run[\s\S]*time budget exhausted[\s\S]*after measuring 0 of 2 workloads[\s\S]*Unreached workloads: control, not-reached/);
  assert.deepEqual(results([prior, night]), results([prior]), "the night is not the run full.md reads");
  assert.deepEqual(slowerRows(nightPage), []);

  // A later complete run: own-best still comes from the prior run, and its
  // regression and coverage are what they are without the night.
  const withNight = results([prior, night, later])!, without = results([prior, later])!;
  assert.deepEqual(withNight, without);
  assert.equal(withNight.run.id, later.id);
  for (const row of withNight.rows) assert.equal(row.backends["nts C"].ownBest.node?.best.run, prior.id);
  assert.deepEqual(withNight.coverage["nts C"], { established: 2, total: 2, verdict: "green" });
  const laterPage = renderFull([prior, night, later]);
  assert.equal(laterPage, renderFull([prior, later]));
  assert.deepEqual(slowerRows(laterPage), ["control", "not-reached"]);
}

for (const end of ["budget", "budget with stop failure", "budget before wrapper outcomes", "budget after the journal header",
  "budget after the journal header before wrapper outcomes", "signal", "OOM kill", "OOM followed by SIGTERM"] as const) test(`a session ended by ${end} publishes its durable prefix`, t => {
  const stopFails = end === "budget with stop failure", budget = end.startsWith("budget");
  const headerOnly = end.includes("journal header"), lostSupervisor = end.endsWith("before wrapper outcomes");
  // With no completed row, the budget-stopped night still seals every case as NOT_RUN.
  const unreached = headerOnly ? ["control", "not-reached"] : ["not-reached"];
  const oom = end.startsWith("OOM"), stopBySignal = end === "signal" || end === "OOM followed by SIGTERM";
  const repo = repository(t), run = scratch(t, "full-check-budget-");
  repo.git.run(["config", "user.name", "benchmark-test"]);
  repo.git.run(["config", "user.email", "benchmark@example.invalid"]);
  const commit = repo.commit({ "a.txt": "measured source\n" }, "verified");
  const journal = join(run, SESSION_JOURNAL), frames = join(run, "frames.jsonl"), outcome = join(run, "outcome.json"), history = join(run, "history");
  writeFileSync(frames, measuredFrames(commit, headerOnly));
  const binary = join(run, "blocked-bench"), ready=join(run,"ready");
  const marker = join(run, "stop-refused"), bin = join(run, "bin"), kill = join(run, "oom-ready");
  if (stopFails) {
    mkdirSync(bin);
    writeFileSync(join(bin, "systemctl"), `#!${process.execPath}
import {writeFileSync} from 'node:fs'; import {spawnSync} from 'node:child_process';
const args = process.argv.slice(2);
if (args[0] === '--user' && args[1] === 'stop' && args[2].startsWith('nts-bench-session-')) {
  writeFileSync(${JSON.stringify(marker)}, 'the stop failed'); console.error('deliberate stop failure'); process.exit(1);
}
process.exit(spawnSync('/usr/bin/systemctl', args, {stdio:'inherit'}).status ?? 1);
`, { mode: 0o755 });
  }
  const journalWriter = `import {copyFileSync, writeFileSync} from 'node:fs';
copyFileSync(${JSON.stringify(frames)}, process.argv[5], 1);
writeFileSync(${JSON.stringify(ready)},'ready');
`;
  if (stopFails || end === "OOM kill") {
    const wake = JSON.stringify(stopFails ? marker : kill);
    writeFileSync(binary, `#!${process.execPath}
${journalWriter}
import {watch, existsSync} from 'node:fs';
await new Promise(resolve => {
  const observer = watch(${JSON.stringify(run)}, () => { if (existsSync(${wake})) { observer.close(); resolve(); } });
  if (existsSync(${wake})) { observer.close(); resolve(); }
});
${end === "OOM kill" ? "process.kill(process.pid, 'SIGKILL');" : ""}
`, { mode: 0o755 });
  } else {
    writeFileSync(binary, `#!${process.execPath}
${journalWriter}
Atomics.wait(new Int32Array(new SharedArrayBuffer(4)),0,0);
`, { mode: 0o755 });
  }
  const sessionModule = new URL("./bench-session.ts", import.meta.url).href;
  const memory = inUnit(t, run, unit => `import {assertMeasurementDrained,runSession} from ${JSON.stringify(sessionModule)};
import {measureJob} from ${JSON.stringify(new URL("./bench.ts", import.meta.url).href)};
import {waitFor} from ${JSON.stringify(new URL("../gate/test-wait.ts", import.meta.url).href)};
import {testUserManager} from ${JSON.stringify(new URL("../gate/test-unit.ts", import.meta.url).href)};
import assert from 'node:assert/strict';
import {readFileSync,renameSync,readdirSync,watch,existsSync,writeFileSync} from 'node:fs';
let expire,cancelled=false;
const ready=new Promise(resolve=>{const observer=watch(${JSON.stringify(run)},()=>{if(existsSync(${JSON.stringify(ready)})){observer.close();resolve();}});if(existsSync(${JSON.stringify(ready)})){observer.close();resolve();}});
${stopFails ? `process.env.PATH = ${JSON.stringify(bin)} + ':' + process.env.PATH;` : ""}
const running = runSession(${JSON.stringify(repo.dir)}, ${JSON.stringify(run)}, ${JSON.stringify(binary)}, ${JSON.stringify(history)}, ${JSON.stringify(unit)}, 500, ${JSON.stringify(journal)},
  {schedule(callback,milliseconds){assert.equal(milliseconds,500);expire=callback;return()=>{cancelled=true;};}});
await Promise.race([ready,running]);
assert.ok(existsSync(${JSON.stringify(ready)}),'the payload must write its row before the session ends');
await waitFor('the budget to start with the measurement',()=>typeof expire==='function');
${oom ? `
const path=process.env.NTS_HOST_OBSERVATIONS, packet=JSON.parse(readFileSync(path,'utf8'));
packet.resident.defaultFiles['memory.events']=packet.resident.defaultFiles['memory.events'].replace('oom_kill 0','oom_kill 1');
writeFileSync(path+'.next',JSON.stringify(packet));renameSync(path+'.next',path);
` : ""}
${budget ? "expire();" : stopBySignal ? `
const unit = readdirSync(${JSON.stringify(run)}).find(name=>name.endsWith('.command.json')).replace('.command.json','');
const stopped = testUserManager('systemctl', ['stop', unit]);
assert.equal(stopped.status,0,stopped.stderr);
` : `writeFileSync(${JSON.stringify(kill)},'kill');`}
${lostSupervisor ? `assertMeasurementDrained(${JSON.stringify(run)}); process.exit(0);` : ""}
const attempt=await running;assert.equal(cancelled,true);
measureJob(${JSON.stringify(repo.dir)}, ${JSON.stringify({ commit, run, bench: binary, history, outcome })}, () => attempt);
`);
  if (lostSupervisor) {
    assert.equal(existsSync(outcome), false);
    const recovered = recoverLostBenchmark(repo.dir, run);
    assert.ok(recovered?.record, JSON.stringify(recovered));
    assert.equal(recovered.status, 143);
    assert.deepEqual(recovered.budget, { milliseconds: 500, unreached });
    const record = JSON.parse(readFileSync(recovered.record, "utf8"));
    if (headerOnly) assertAllNotRun(record, unreached);
    else {
      assert.equal(record.rows[0].cells.node.nanoseconds, 100);
      assert.equal(record.rows[1].cells.node.status, "NOT_RUN");
    }
    assert.match(record.provenance.session.end, /time budget exhausted .*SIGTERM/);
    return;
  }
  const saved = readOutcome<MeasureOutcome>(outcome)!;
  assert.deepEqual(saved.budget, budget ? { milliseconds: 500, unreached } : undefined);
  const status = stopFails ? 0 : budget || stopBySignal ? 143 : 137;
  assert.equal(saved.status, budget ? 124 : status);
  assert.equal(saved.payloadStatus, status);
  assert.equal(saved.oom, oom ? true : undefined);
  assert.deepEqual(JSON.parse(readFileSync(journal + ".exit.json", "utf8")), { status, oom });
  assert.equal(existsSync(marker), stopFails, "the control actually refused its stop before the child completed");
  assert.ok(saved.record, JSON.stringify(saved));
  const record = JSON.parse(readFileSync(saved.record!, "utf8"));
  assert.equal(record.complete, false);
  if (headerOnly) assertBudgetNightLeavesReadersAlone(assertAllNotRun(record, unreached));
  else assert.equal(record.rows[0].cells.node.nanoseconds, 100);
  assert.deepEqual(record.rows.map((row: { name: string }) => row.name), ["control", "not-reached"]);
  assert.equal(record.rows[1].cells.node.status, "NOT_RUN");
  assert.match(record.rows[1].cells.node.reason, budget ? /time budget/ : stopBySignal ? /SIGTERM/ : /SIGKILL/);
  assert.deepEqual(record.provenance.session.unreached, unreached);
  assert.equal(record.provenance.session.status, status);
  assert.match(record.provenance.session.end, budget ? /time budget/ : stopBySignal ? /SIGTERM/ : /SIGKILL/);
  if (oom) {
    assert.equal(record.provenance.session.oom, true);
    assert.match(record.provenance.session.end, /OOM kill/);
  }
  assert.equal(existsSync(memory.NTS_MEASUREMENT_LOCK), false, "the admitted session released its mutex");
  assert.equal(lineView(memory.NTS_MEMORY_LEDGER).started.length, 0);
  const ledger = join(memory.NTS_MEMORY_LEDGER, LOG_DIR);
  const starts = readdirSync(ledger).flatMap(name => readFileSync(join(ledger, name), "utf8").trim().split("\n"))
    .map(line => JSON.parse(line)).filter(row => row.kind === "start" && row.key === "bench-session");
  assert.equal(starts.length, 1, "the session never sought another admission");
  const job = newJob("owned-benchmark-test", outcome, new Date("2026-11-10T00:00:00Z"));
  const units = { running: () => false, start: () => { throw new Error("a completed budget must never restart"); } };
  assert.equal(look(job, units, new Date("2026-11-10T00:00:01Z")).state, "ended");
  assert.equal(look(job, units, new Date("2026-11-10T00:00:02Z")).state, "ended");
  assert.equal(job.starts, 1);
});

for (const layer of ["measurement driver", "session supervisor"] as const) test(`a ${layer} exit without a payload receipt keeps the prefix with unknown status`, t => {
  const repo = repository(t), run = scratch(t, "full-check-missing-payload-exit-");
  const commit = repo.commit({ "test.txt": "verified\n" }, "verified");
  const journal = join(run, SESSION_JOURNAL), history = join(run, "history");
  const job = { commit, run, bench: "/unused", history, outcome: join(run, "bench.outcome.json") };
  const frames = measuredFrames(commit);
  if (layer === "session supervisor") {
    measureJob(repo.dir, job, benchWithLock(job.bench, history, "test-unit", () => {
      writeFileSync(journal, frames);
      return 1;
    }));
  } else {
    const bin = join(run, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "systemd-run"), `#!${process.execPath}
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
const args = process.argv.slice(2);
assert.ok(args.includes("--measure"), "expected the benchmark measurement launch");
writeFileSync(${JSON.stringify(journal)}, ${JSON.stringify(frames)});
process.exitCode = 1;
`, { mode: 0o755 });
    inUnit(t, run, unit => `import { runSession } from ${JSON.stringify(new URL("./bench-session.ts", import.meta.url).href)};
import { measureJob } from ${JSON.stringify(new URL("./bench.ts", import.meta.url).href)};
process.env.PATH = ${JSON.stringify(bin)} + ":" + process.env.PATH;
const attempt = await runSession(${[repo.dir, run, job.bench, history, unit].map(value => JSON.stringify(value)).join(", ")});
measureJob(${JSON.stringify(repo.dir)}, ${JSON.stringify(job)}, () => attempt);
`);
  }
  const saved = readOutcome<MeasureOutcome>(job.outcome)!;
  assert.equal(saved.status, 1, "the only known exit is the wrapper's");
  assert.equal(saved.payloadStatus, null);
  assert.equal(existsSync(journal + ".exit.json"), false);
  assert.ok(saved.record);
  const record = JSON.parse(readFileSync(saved.record, "utf8"));
  assert.equal(record.rows[0].cells.node.nanoseconds, 100);
  assert.equal(record.provenance.session.status, null);
  assert.equal(record.provenance.session.end, "unknown exit status");
});

test("the unit's work keeps the run's record, as nts-bench committed it, in its run's folder, and writes its outcome last; or says why there is none", t => {
  const repo = repository(t), run = scratch(t, "full-check-measure-");
  const verified = repo.commit({ "a.txt": "1\n" }, "verified");
  const job = (outcome: string): MeasureJob => ({ commit: verified, run, bench: join(run, "nts-bench"), history: join(run, "costs"), outcome: join(run, outcome) });
  const outcome = (name: string) => { const { at: _at, ...rest } = readOutcome<MeasureOutcome>(join(run, name))!; return rest; };
  measureJob(repo.dir, job("refused.json"), () => ({ admitted: false, reason: "with-lock: pid 4242 is measuring; not starting another" }));
  assert.deepEqual(outcome("refused.json"), { version: 1, status: 75, admitted: false, reason: "with-lock: pid 4242 is measuring; not starting another" });
  measureJob(repo.dir, job("none.json"), () => ({ admitted: true, status: 1 }));
  assert.deepEqual(outcome("none.json"), { version: 1, status: 1, payloadStatus: 1, admitted: true, none: "nts-bench committed no run record" });
  const bench = stubBench();
  measureJob(repo.dir, job("kept.json"), (tree, at) => {
    assert.equal(existsSync(join(run, "kept.json")), false, "the outcome is the work's last act");
    return bench(tree, at);
  });
  const kept = outcome("kept.json"), committed = repo.git.run(["diff", "--name-only", verified, "HEAD", "--", RUNS]);
  assert.deepEqual(kept, { version: 1, status: 0, payloadStatus: 0, admitted: true, record: join(run, committed.slice(RUNS.length + 1)) });
  assert.equal(readFileSync(kept.record!, "utf8"), repo.git.output(["show", `HEAD:${committed}`]));
});

test("a record is published on main as a results-only commit there; once main has it, there is nothing to publish; anything else fails", t => {
  const repo = repository(t), run = scratch(t, "full-check-publish-");
  const main = repo.commit({ "a.txt": "1\n" }, "main");
  const tree = join(repo.root, "bench"), git = new Git(tree, repo.git.env), checkout = checkoutIn(repo, tree);
  const record = join(run, "2026-11-09-run.json"), log = join(run, "publish.log");
  writeFileSync(record, `${JSON.stringify({ slower: ["awfy-list"] })}\n`);
  const published = publishAt(git, main, checkout, at => publishEveryRun(at, record, log));
  assert.equal(published.kind, "committed", JSON.stringify(published));
  if (published.kind !== "committed") return;
  assert.equal(repo.git.run(["rev-parse", `${published.commit}^`]), main);
  assert.deepEqual(repo.git.run(["diff", "--name-only", main, published.commit]).split("\n"), [FULL_MD, `${RUNS}/2026-11-09-run.json`]);
  assert.deepEqual(slowerRows(repo.git.run(["show", `${published.commit}:${FULL_MD}`])), ["awfy-list"], "the page main's renderer made");
  // Landed: main has the record and its page, and publishing it again commits nothing.
  repo.git.run(["merge", "-q", "--ff-only", published.commit]);
  assert.deepEqual(publishAt(git, published.commit, checkout, at => publishEveryRun(at, record, log)), { kind: "none" });
  assert.deepEqual(publishAt(git, published.commit, checkout, () => ({ status: 1, output: "schema: no such column" })), { kind: "failed", why: "exited 1" });
  const stray = publishAt(git, published.commit, checkout, at => {
    writeFileSync(join(at, "stray.txt"), "x\n");
    new Git(at, repo.git.env).run(["add", "stray.txt"]);
    new Git(at, repo.git.env).run(["commit", "-q", "-m", "results: retain benchmark run x"]);
    return { status: 0, output: "" };
  });
  assert.deepEqual(stray, { kind: "failed", why: "the results commit also changes stray.txt" });
});

test("main's own run-record.ts publishes in the gate's canonical environment, with main's Node, in a temporary folder of its own", async t => {
  const repo = repository(t), tree = join(repo.root, "tree"), run = join(repo.root, "run");
  mkdirSync(join(tree, "tooling/bench"), { recursive: true });
  mkdirSync(run);
  candidateEnvironmentFixture(tree);
  // The fake publisher reports what it was given, then ends as the real one does, with the record's path.
  writeFileSync(join(tree, "tooling/bench/run-record.ts"), `import {existsSync} from "node:fs";
console.log(JSON.stringify({ canonical: !!process.env.NTS_GATE_ENV_CONTEXT, tmp: process.env.TMPDIR, there: existsSync(process.env.TMPDIR ?? ""), argv: process.argv.slice(2) }));
console.log(process.argv[3] + "/results/benchmarks/runs/x.json");
`);
  const record = join(run, "x.json"), env = { ...hostEnvironment(process.env), HOME: repo.root };
  const foreign = treeProcessFixture(t), unreadable = join(foreign.task, "cwd");
  // A malformed proc link supplies a deterministic readlink failure (EINVAL).
  rmSync(unreadable);
  writeFileSync(unreadable, "unreadable process cwd");
  const foreignObservations = ownMemory(join(run, "foreign-observations"), { processUsers: { kind: "proc", root: foreign.proc } });

  await t.test("an unreadable process outside the owned view leaves publication and cleanup green", () => {
    const log = join(run, "publish.log"), temporary = join(run, "publish", "tmp");
    const result = publishRecord(tree, record, log, {
      env: { ...env, ...foreignObservations },
      owned: ownMemory(join(run, "observations")),
    });
    assert.equal(result.status, 0, result.output);
    assert.deepEqual(JSON.parse(result.output.split("\n")[0]!), { canonical: true, tmp: temporary, there: true, argv: ["publish", tree, record, "commit"] });
    assert.equal(readFileSync(log, "utf8"), result.output, "its output is its log");
    assert.equal(existsSync(temporary), false, "its temporary folder goes after it");
    assert.deepEqual(publishRecord(join(repo.root, "nowhere"), record, log), { status: 2, output: "no tooling/bench/run-record.ts at main" });
  });

  const reader = treeProcessFixture(t), readerPath = join(reader.task, "fd/3");
  for (const { name, proc, release, reason } of [
    { name: "owned reader", proc: reader.proc, release: readerPath, reason: /process 42 owns fd\/3/ },
    { name: "owned unreadable process", proc: foreign.proc, release: unreadable, reason: /live unreadable tool process 42.*EINVAL/ },
  ]) await t.test(name + " keeps the run temporary", () => {
    const folder = join(run, name), publish = join(folder, "publish"), temporary = join(publish, "tmp");
    const owned = ownMemory(join(folder, "observations"), { processUsers: { kind: "proc", root: proc } });
    if (release === readerPath) symlinkSync(temporary, readerPath);
    try {
      const result = publishRecord(tree, record, join(folder, "publish.log"), { env, owned });
      assert.equal(result.status, 2, result.output);
      assert.match(result.output, reason);
      assert.equal(existsSync(temporary), true);
    } finally {
      rmSync(release);
      const receipt = existsSync(publish) && readdirSync(publish).find(name => /^temporary-owner-[a-f0-9-]+\.json$/.test(name));
      if (receipt) {
        const token = receipt.slice("temporary-owner-".length, -".json".length);
        closeRunTemporary(join(publish, receipt), token, repo.root, true, hostObservations(owned));
        const stopped = testUserManager("systemctl", ["stop", `nts-tmp${token.replaceAll("-", "")}.service`], { env: fixtureEnvironment(t) });
        assert.equal(stopped.status, 0, stopped.stdout + stopped.stderr);
      }
    }
  });
});
