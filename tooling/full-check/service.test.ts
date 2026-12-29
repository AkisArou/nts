import { testUnitPriority, testUserManager } from "../gate/test-unit.ts";
import { coverage, type OwnBestCoverage } from "../bench/own-best-coverage.ts";
import { COLUMNS, COMPARATORS, POLICY, parseRun, readRun, readRuns, sealRun, type Cell } from "../bench/run-record.ts";
import { recordOf, renderFull } from "../bench/whole-run-fixture.ts";
import {ACCEPTED_BASE} from '../gate/accepted-revision-data.ts';
import {suppliedHost} from '../gate/reject-live-test-effects.ts';
import {censusReport} from "./census-log-fixture.ts";
// node --test tooling/full-check/service.test.ts
//
// The loop over an observed repository, a remote ref and a stand-in
// gate (repository-fixture.ts): it takes the newest main, moves and pushes
// verified on a green core only, reverts the first red commit and submits the
// revert first, and records after a green run that listed pending cases, in a
// records unit beside the core (stand-in units): the rows land on main as it
// is once the unit ends, and a refused records commit is applied again on the
// newest main until it lands or its attempts run out.
import assert from "node:assert/strict";
import childProcess, { spawnSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import fs, {appendFileSync, existsSync, mkdirSync, readFileSync, rmSync, utimesSync, writeFileSync} from "node:fs";
import {syncBuiltinESMExports} from "node:module";
import {basename, dirname, join} from "node:path";
import {test, type TestContext} from "node:test";
import { gunzipSync } from "node:zlib";
import { fileInput } from "../gate/reader-inputs/main.ts";
import { BLOCKERS_RAW_LOG, blockerFixtureLog } from "../conformance/blocker-evidence.ts";
import {applyEveryRow, assertMessage, checkoutIn, fakeGate, publishEveryRun as publishFixtureRun, recording, repository as diskRepository, stubBench as fixtureBench, stubQueue, stubUnits, type FakeGate, type Repository, type StubQueue, type StubUnits} from "./repository-fixture.ts";
import {interopLog} from "./culprit-history-fixture.ts";
import {repository} from "./repository-observations-fixture.ts";
import {partsReceipt} from "./landing-verdict.ts";
import type { ObservedCommand } from "./filesystem-observations-fixture.ts";
import { CADENCE, STEADY_CADENCE, SPRINT_CADENCE } from "./schedule.ts";
const observedGit=(tree:string)=>new Git(tree,{});
const stubBench=(options?:Parameters<typeof fixtureBench>[0])=>fixtureBench(options,observedGit);
const publishEveryRun:Publisher=(tree,record,log)=>publishFixtureRun(tree,record,log,observedGit);
import type { Applier, Recorder } from "./records.ts";
import {BENCH_ASK_AGAIN_MS, fixForward, noteReds, BENCH_OUTCOME, BENCH_UNIT_LOG, admitHourlyCount, benchmarksUnit, controllerGates, countOnce, cycle, probe, rangeReachEach, toolingChains, toolingNamesOn, rangeReaches, fullCheckStatus, nightlyAt, parseOptions, partSteps, RECORDER_LOG, recordJob, recordPending, RECORDS_ATTEMPTS, RECORDS_OUTCOME, RECORDS_SILENCE_MS, RECORDS_UNIT_LOG, recordsUnit, recordsWallGuard, requestRecompose, runHourlyCount, statusText, TEST262_NEW_FAILS, waitForControllerCycle, type CountEffects, type Effects} from "./service.ts";
import {UPKEEP_OWNERS, upkeepOwner, type UpkeepEffects} from "./upkeep.ts";
import {aimedAt,countInstrumentAt,countInstrumentKey,countProbeKey,reachesAny,searchAsync,type Reach} from "./culprit.ts";
import {FULL_MD, measureJob, RUNS, type Bench, type Publisher} from "./bench.ts";
import { expireMeasurementBudget, readMeasurementUnit, recoverSession, SESSION_JOURNAL, SESSION_UNIT } from "./bench-session.ts";
import {CommandLifetime} from "../differential/command-entry/main.ts";
import { fileLockDeadline, lockFileSync } from "../differential/file-lock.ts";
import type {CandidateCommand} from "../landing/candidate-environment.ts";
import {DELTA_FILE, parseDelta, serializeDelta} from "../records/delta.ts";
import {oracleSourceDigests} from "../differential/oracle-source-digests.ts";
import {RECORDS_CHECKPOINT_ENV} from "../records/recorder-command.ts";
import {createRecorder, RECORDING_SUPERSEDED} from "../records/recorder-core.ts";
import {RECORD_FAMILIES, recordsCheckpoint} from "../records/record-pending.ts";
import {refreshLine} from "../records/pending.ts";
import {reopenIssue, scopedRevertPaths, type Gh} from "./revert.ts";
import {askBisect, emptyState, probeKey, readCount, readState, retainTaskHistory, withdrawBisect, writeState, newTask, type CountRecord, type Part, type RunRecord, type State} from "./state.ts";
import {BENCH_UNIT, lowPriority, recordsUnitName, UNIT_SLICE, unitText} from "./unit.ts";
import {rebaseOnto} from "../landing/git.ts";
import {Pool, pruneLines} from "../landing/pool.ts";
import {assertNoObservedProcessUsers} from "../landing/tree-users.ts";
import {treeProcessFixture} from "../landing/tree-users-fixture.ts";
import {composeReverts, Git, LANDING_SPAN, recordedRevertSpan, revertedBy, revertsIn, revertTree, type RevertSpan} from "./git.ts";
import {ToolingInstrumentError,DiskFullError,publishToolingFailure,readStepInstrument} from '../gate/step-result.ts';
import {DISK_CAPACITY,DiskCapacity} from '../gate/disk-capacity.ts';
import {censusFailureIdentity,interopFailureIdentity,measurementResult,newMeasurement,readFailureIdentities,readMeasuredRun,runMeasurementJob,TOOLING_RAW_LOG,verdictOf} from './measure.ts';
import type {StepResult} from './measure.ts';
import {durableBytes, durableRecord} from '../gate/durable-record.ts';
import { versionedRecord } from "../gate/state-file.ts";
import { fixtureContract } from "../gate/verdict-contract-fixture.ts";
import { failureIdentityFrame, type FailureRow } from "../gate/failure-identity.ts";
import { recordLandingFixture } from "../landing/verdict-fixture.ts";
import { measureWithLanding } from "./landing-verdict.ts";
import { answerOf, landingQueue, type LandingQueue } from "./queue.ts";
import { Queue, SERVICE_UNIT, liveQueueEffects, readLandedSpan, type QueueEffects } from "../landing/queue.ts";
import {admitLive, enterLine, leaveLine, lineDir, readLine, waiterOrder, type Waiter} from '../gate/live-admission.ts';
import {gateEnvironment} from "../gate/canonical-environment.ts";
import {hostObservations} from "../gate/host-observations.ts";
import { waitFor, waitForPublishedFile } from "../gate/test-wait.ts";
import { gateCpus, inheritedCpus } from "../gate/affinity.ts";
import { generatedJavaScript } from "../gate/generated-javascript.ts";
import { fixtureToolingSlice } from "../gate/tooling-slice-fixture.ts";
import { ownMemory } from "../gate/test-memory.ts";
import { fixtureEnvironment } from "../gate/test-environment.ts";
import { scratchRepo } from "../landing/scratch-repo.ts";
import { pinnedModuleChanges, readOutcome, systemdUnits, writeOutcome } from "./background.ts";
import { bisect } from "./bisect.ts";
import { layout as fullCheckLayout } from "./layout.ts";
import { CPU_WEIGHT, OOM_SCORE, OOM_SCORES, PRIORITIES, rankOfSlice, readOomScore, type Priority } from "../gate/ranks.ts";
import { MACHINE_DISK_RECLAIM, MEASUREMENT_PROGRESS, readMeasurementProgress } from "./measure-command.ts";
import {nativeCountsStatus,runCounts,snapshotOf} from './counts.ts';
import {cleanup} from './cleanup.ts';
import {readKeep} from './keep.ts';
import {COUNT_BACKENDS,compareCounts,emptyCountComparison,readSnapshots,storedRevisions,verdictOf as countVerdictOf,writeSnapshots,type CountVerdict} from '../records/native-counts.ts';

const originalRenameSync = fs.renameSync;

/** What keeps a run's folder: cleanup.ts asks whether the state names it. */
const stateNames = (state: State, run: string) => JSON.stringify(state).includes(basename(run));

type Harness = Effects & {
  lines: string[]; queue: StubQueue; submitted: StubQueue["submitted"]; withdrawn: string[]; told: { n: number; comment: string }[]; units: StubUnits;
  /** What the records units do in place of record-pending.ts (recordIn). */
  recorder: Recorder;
  /** What the benchmarks unit does in place of nts-bench (measureIn). */
  bench: Bench;
};

function harness(repo: Repository, gate: FakeGate, options: { reachEach?: Effects["reachEach"]; toolingReach?: Effects["toolingReach"]; now?: Date; recorder?: Recorder; applier?: Applier; queue?: StubQueue; units?: StubUnits; schedule?: Effects["schedule"]; idle?: boolean; memoryWaiter?: () => string | null; bench?: Bench; publisher?: Publisher; issue?: Effects["issue"]; landedTimes?: Effects["landedTimes"] } = {}): Harness {
  const lines: string[] = [], told: { n: number; comment: string }[] = [];
  const queue = options.queue ?? stubQueue();
  return {
    layout: repo.layout,
    git: repo.git,
    ...controllerGates(repo.layout, repo.dir, line => lines.push(line), null, paths =>
      paths.tree === repo.layout.tree && paths.target === repo.layout.target ? gate : gate.forLayout(paths)),
    queue,
    landedTimes: options.landedTimes ?? (() => new Map()),
    // Core controls own a waiting agent; wide/benchmark controls select idle explicitly.
    memoryWaiter: options.memoryWaiter ?? (() => options.idle ? null : "fixture agent memory request waits"),
    restartTarget: () => null,
    reaches: () => true,
    reachEach: options.reachEach ?? ((_base, _tip, commits) => commits.map(() => null)),
    toolingReach: options.toolingReach ?? (() => "all"),
    submitted: queue.submitted,
    withdrawn: queue.withdrawn,
    units: options.units ?? stubUnits(),
    node: () => process.execPath,
    recorder: options.recorder ?? (() => ({ status: 0, output: "" })),
    checkout: (tree, commit) => checkoutIn(repo, tree)(commit),
    applier: options.applier ?? applyEveryRow,
    bench: options.bench ?? stubBench(),
    publisher: options.publisher ?? publishEveryRun,
    pins: join(repo.root, "pins"),
    pinClock:{now:()=>0,wallNow:()=>options.now?.getTime()??Date.parse("2026-11-06T12:00:00Z")},
    push: commit => {
      const r = repo.git.try(["push", "-q", "origin", `${commit}:refs/heads/verified`]);
      return { ok: r.status === 0, line: r.status === 0 ? `pushed ${commit}` : r.stderr };
    },
    issue: (n, comment) => { told.push({ n, comment }); return options.issue?.(n, comment) ?? { ok: true, line: `issue #${n} is open again` }; },
    now: () => options.now ?? new Date(2026, 10, 6, 12, 0),
    log: line => lines.push(line),
    schedule: options.schedule ?? { nightly: "03:00", cadence: STEADY_CADENCE },
    lines,
    told,
  };
}

/** Only this private repository's commits use the supplied clock. */
function commitAt(repo: Repository, at: string, subject: string): string {
  repo.git.env.GIT_COMMITTER_DATE = at;
  repo.git.env.GIT_AUTHOR_DATE = at;
  return repo.commit({"a.txt": subject}, subject);
}

const TEST_MEASUREMENT = "nts-test-full-check-gate";
function detached(fx: Harness, code: string): Harness {
  fx.measurement = { unit: TEST_MEASUREMENT, code: () => code, source: () => fx.git.cwd, wait: () => new Promise(() => {}), diskReclaim: null };
  return fx;
}

/** Use the durable measurement route with a worker that finishes immediately. */
function measuredInline(fx: Harness, code: string): Harness {
  detached(fx, code);
  const start = fx.units.start.bind(fx.units);
  fx.units.start = spec => {
    const error = start(spec);
    if (!error && spec.name === TEST_MEASUREMENT) {
      const active = readState(fx.layout.state).measurement!;
      fx.units.finish(spec.name, () => runMeasurementJob(active, code, fx.gate));
    }
    return error;
  };
  return fx;
}

for (const moved of [false, true]) test(`a benchmark replacement accepted before a stop is adopted on ${moved ? "moved" : "unchanged"} main`, async t => {
  const { repo, fx, at, queue, entry, commit } = await heldBenchmarkFixture(t, moved ? undefined : diskRepository(t));
  const base = repo.commit({ "main.txt": "replacement base" }, "main before replacement");
  const ref = `refs/full-check/benchmarks/${commit.slice(0, 12)}`;
  const effect: LandingQueue = fx.queue, submit = effect.submit;
  const accepted = Promise.withResolvers<string>();
  effect.submit = (sha, options) => {
    submit(sha, options);
    accepted.resolve(sha);
    // The accepted entry is durable, but the stopped controller never receives the return.
    return new Promise(() => {});
  };
  const stopped = cycle(fx);
  const submitted = await Promise.race([accepted.promise, stopped.then(() => assert.fail("the queue never accepted the replacement"))]);
  const saved = readState(repo.layout.state).bench_publication?.prepared;
  assert.equal(queue.waiting().length, 1);
  assert.equal(queue.result(entry.id)?.state, "withdrawn");
  if (!moved) {
    assert.equal(repo.git.commit(ref), submitted);
    repo.git.run(["gc", "--prune=now"]);
    assert.equal(repo.git.commit(submitted), submitted, "the ref keeps the rendered commit through Git GC");
  }
  effect.submit = submit;
  if (moved) repo.commit({ "main.txt": "main moved" }, "main moved while stopped");
  const restarted = at(NIGHT), publish = restarted.publisher;
  let renders = 0;
  restarted.publisher = (...args) => { renders++; return publish(...args); };
  assert.equal(await cycle(restarted), "benchmarks");
  const final = benchmarkPublication(readState(repo.layout.state))!;
  assert.deepEqual(queue.waiting().map(item => item.sha), [submitted], `the accepted entry stays the only replacement (re-rendered ${renders} times)`);
  assert.deepEqual(saved, { commit: submitted, base, attempt: 2 });
  assert.deepEqual([final.submitted, final.base, final.attempts, renders], [submitted, base, 2, 0]);
  assert.equal(readState(repo.layout.state).bench_publication?.replacement, undefined);
  assert.equal(repo.git.commit(ref), submitted);
});

for (const fault of ["submission", "notification"] as const) test(`a controller interrupted after culprit ${fault} applies the recorded decision once`, async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits(), queue = stubQueue();
  const good = repo.commit({ "base.txt": "good\n" }, "good");
  const interrupted = Error(`controller interrupted after ${fault}`);
  const first = measuredInline(harness(repo, gate, { units, queue, issue: () => {
    if (fault === "notification") throw interrupted;
    return { ok: true, line: "fixture issue reopened" };
  } }), good);
  await cycle(first);
  const culprit = repo.commit({ "RED/tests": "" }, "broken\n\nFixes #42");
  const log = first.log;
  first.log = line => {
    log(line);
    if (fault === "submission" && /^revert .*: submitted /.test(line)) throw interrupted;
  };
  await assert.rejects(cycle(first), error => error === interrupted);

  const saved = readState(repo.layout.state);
  assert.equal(queue.submitted.length, 1);
  const revert = queue.submitted[0]!.commit;

  // A recomputed commit would now have a different identity.
  repo.git.env.GIT_COMMITTER_DATE = "2026-11-06T13:00:00Z";
  const restarted = detached(harness(repo, gate, { units, queue }), good);
  const measurements = gate.measured.length;
  await cycle(restarted);
  assert.equal(await cycle(restarted), "idle");
  const final = readState(repo.layout.state);
  assert.deepEqual(queue.submitted, [{ commit: revert, first: true }]);
  assert.equal(repo.git.commit(`refs/full-check/reverts/${culprit.slice(0, 12)}`), revert);
  assert.deepEqual([...first.told, ...restarted.told].map(row => row.n), [42]);
  assert.equal(saved.culprits[0]?.revertCommit ?? saved.culprits[0]?.reservation?.commit, revert);
  assert.equal(saved.core.last_run?.search?.result, `culprit ${culprit.slice(0, 12)}`);
  assert.equal(saved.searching, undefined);
  assert.equal(saved.culpritAction?.notice.inFlight, fault === "notification" ? 42 : undefined);
  assert.equal(gate.measured.length, measurements);
  assert.equal(final.culpritAction, undefined);
  assert.equal(final.tasks.some(task => task.line.includes("issue #42 was told and reopened")), fault === "notification");
});

test("a lost core unit records an interruption and the normal core retry measures afresh", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const original = repo.commit({"a.txt": "before"}, "before");
  repo.git.run(["update-ref", "refs/heads/verified", original]);
  const candidate = repo.commit({"a.txt": "candidate"}, "candidate");
  const now = new Date("2026-11-06T12:00:00Z");
  const fx = detached(harness(repo, gate, { units, now }), original);
  const abandoned = cycle(fx);
  await waitFor("the core unit to have started", () => units.running(TEST_MEASUREMENT));
  const active = readState(repo.layout.state).measurement!;
  units.stop(TEST_MEASUREMENT);
  const restarted = detached(harness(repo, gate, { units, now }), original);
  assert.equal(await cycle(restarted), "core");
  const wire = JSON.parse(readFileSync(repo.layout.state, "utf8")) as { core: { last_run: unknown } };
  assert.deepEqual(wire.core.last_run, {
    commit: candidate, run: dirname(active.job.outcome), at: now.toISOString(), verdict: "held", failed: [], interrupted: true,
    reason: "interrupted: measurement unit nts-test-full-check-gate is gone and wrote no outcome",
  });
  assert.equal(repo.git.commit("verified"), original);
  assert.equal(await cycle(restarted), "idle");
  assert.equal(units.specs.length, 1);

  const retry = detached(harness(repo, gate, { units, now: new Date(now.getTime() + 30 * 60_000) }), original);
  const retried = cycle(retry);
  await waitFor("the core retry to start", () => units.running(TEST_MEASUREMENT));
  const next = readState(repo.layout.state).measurement!;
  assert.notEqual(next.request.id, active.request.id);
  assert.equal(next.request.commit, candidate);
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(next, original, gate));
  assert.equal(await cycle(detached(harness(repo, gate, { units, now }), original)), "core");
  assert.equal(repo.git.commit("verified"), candidate);
  // The first controllers represent processes killed while waiting. Their
  // wait has no timer and cannot publish from its obsolete state snapshot.
  void abandoned;
  void retried;
});

for (const restart of [false, true]) test(`a ${restart ? "restarted" : "live"} controller adopts the measurement worker's failure diagnostic`, async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const verified = repo.commit({ "a.txt": "before" }, "before");
  repo.git.run(["update-ref", "refs/heads/verified", verified]);
  const candidate = repo.commit({ "a.txt": "candidate" }, "candidate");
  const now = new Date("2026-11-06T12:00:00Z"), resume = Promise.withResolvers<void>();
  const fx = detached(harness(repo, gate, { units, now }), verified);
  if (!restart) fx.measurement!.wait = () => resume.promise;
  const live = cycle(fx);
  await waitFor("the measurement unit to start", () => units.running(TEST_MEASUREMENT));
  const active = readState(repo.layout.state).measurement!;
  const failure = `measurement controller code ${candidate} does not match request ${verified}`;
  units.finish(TEST_MEASUREMENT, () => assert.throws(() => runMeasurementJob(active, candidate, gate), { message: failure }));
  resume.resolve();
  const result = await (restart ? cycle(detached(harness(repo, gate, { units, now }), verified)) : live);
  assert.equal(result, "core");
  const final = readState(repo.layout.state);
  assert.equal(final.core.last_run?.verdict, "held");
  assert.ok(final.core.last_run?.reason?.includes(failure), JSON.stringify(final.core.last_run));
  assert.deepEqual(final.core.last_run?.failed, []);
  assert.deepEqual(gate.measured, []);
  assert.equal(final.measurement, undefined);
  assert.equal(repo.git.commit("verified"), verified);
});

test("a restarted culprit search adopts its exact fresh probe without measuring main again", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const good = repo.commit({"a.txt": "green"}, "green");
  const red = repo.commit({"a.txt": "red then green"}, "red then green");
  repo.git.run(["update-ref", "refs/heads/verified", good]);
  const state = emptyState();
  state.core.last_green = { commit: good, run: "", at: "2026-11-06T10:00:00Z", verdict: "green", failed: [] };
  state.core.last_run = { commit: red, run: "", at: "2026-11-06T11:00:00Z", verdict: "red", failed: ["tests"],
    search: { result: "held: fixture", at: "2026-11-06T11:00:00Z" } };
  writeState(repo.layout.state, state);
  const now = new Date("2026-11-06T12:00:00Z");
  const abandoned = cycle(detached(harness(repo, gate, { units, now }), good));
  await waitFor("the culprit probe", () => units.running(TEST_MEASUREMENT));
  const active = readState(repo.layout.state).measurement!;
  assert.equal(active.request.label, "core-probe");
  assert.equal(active.request.commit, red);
  assert.equal(active.request.options.rank, "culprit-search");
  const restarted = detached(harness(repo, gate, { units, now }), good);
  assert.equal(await cycle(restarted), "idle");
  assert.equal(units.specs.length, 1);
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, good, gate));
  assert.equal(await cycle(restarted), "core");
  const finished = readState(repo.layout.state);
  assert.equal(finished.core.last_run?.search?.result, "flaky");
  assert.equal(finished.measurement, undefined);
  assert.equal(finished.searching, undefined);
  assert.equal(units.specs.length, 1);
  assert.equal(gate.measured.length, 1);
  void abandoned;
});

/**
 * The 12-04 sequence (#1366): a wide search opens at main1 and probes it in
 * its unit; controller code lands as main2 and the controller restarts while
 * the probe runs; the probe then finishes. `main2` is what that landing
 * writes, `owed` what the owed rules say it reaches ("throw": they cannot
 * say), and `recheckHangs` leaves the recheck at main2 running for a second
 * restart. Two red wide steps, as two of 12-04's seven.
 */
const MOVED_STEPS = ["integrity", "dex"];
async function restartedWideSearch(t: TestContext, options: { heldAtStart?: boolean; main2?: Record<string, string | null>; owed?: Reach | "throw"; live?: boolean; recheckHangs?: boolean } = {}) {
  const repo = repository(t), units = stubUnits(), now = new Date("2026-11-06T12:00:00Z");
  const gate = fakeGate(repo, { wide: MOVED_STEPS, all: ["build", "tests", ...MOVED_STEPS] });
  const first = repo.commit({ "a.txt": "first" }, "first");
  assert.equal(await cycle(measuredInline(harness(repo, gate), first)), "core");
  const parent = repo.commit({ "a.txt": "one" }, "one");
  const culprit = repo.commit({ "RED/integrity": "", "RED/dex": "" }, "breaks two wide steps\n\nFixes #101");
  repo.commit({ "a.txt": "three" }, "three");
  const red = repo.commit({ "a.txt": "four" }, "four");
  const main1 = repo.commit({ "b.txt": "main1", ...options.heldAtStart ? { "HELD/dex": "" } : {} }, "main1");
  let main2 = "";
  const reachEach: Effects["reachEach"] = (_base, _tip, commits) => {
    if (options.owed === "throw" && commits.includes(main2)) throw Error("fixture: no owed rule for c.txt");
    return commits.map(commit => commit === main2 && options.owed !== "throw" ? options.owed ?? { catalogue: MOVED_STEPS, reached: [] } : null);
  };
  const state = readState(repo.layout.state), redRun = join(repo.root, "red wide run");
  state.nightly = now.toISOString();
  state.wide.last_green = { commit: first, at: now.toISOString(), verdict: "green", failed: [], run: join(repo.root, "green wide run") };
  state.wide.last_run = { commit: red, at: now.toISOString(), verdict: "red", failed: MOVED_STEPS, run: redRun };
  state.searching = { part: "wide", commit: red, run: redRun, start: main1, probes: {} };
  writeState(repo.layout.state, state);
  const land = () => main2 = repo.commit({ "c.txt": "controller", ...options.main2 }, "controller code");
  const opening = detached(harness(repo, gate, { units, now, reachEach }), first);
  if (options.live) {
    // The control: the same controller sees its probes finish, main moving during the first.
    opening.measurement!.wait = async () => {
      const active = readState(repo.layout.state).measurement!;
      if (!main2) land();
      if (units.running(TEST_MEASUREMENT)) units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, first, gate));
    };
    await cycle(opening);
    return { repo, gate, fx: opening, culprit, parent, main1, main2, probes: wideProbes(gate) };
  }
  void cycle(opening);
  await waitFor("the starting wide probe", () => units.running(TEST_MEASUREMENT));
  const active = readState(repo.layout.state).measurement!;
  assert.equal(active.request.commit, main1);
  land();
  const restarted = detached(harness(repo, gate, { units, now, reachEach }), main2);
  assert.equal(await cycle(restarted), "idle", "the restarted controller adopts the running probe");
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, first, gate));
  if (options.recheckHangs) {
    // Every probe finishes at once but the recheck at main2, which is running when the controller restarts again.
    const hanging = detached(harness(repo, gate, { units, now, reachEach }), main2), start = units.start.bind(units);
    units.start = spec => {
      const error = start(spec), probe = readState(repo.layout.state).measurement!;
      if (!error && probe.request.commit !== main2) units.finish(spec.name, () => runMeasurementJob(probe, main2, gate));
      return error;
    };
    void cycle(hanging);
    await waitFor("the recheck at main2", () => units.running(TEST_MEASUREMENT) && readState(repo.layout.state).measurement?.request.commit === main2);
    units.start = start;
    const recheck = readState(repo.layout.state).measurement!;
    assert.equal(await cycle(detached(harness(repo, gate, { units, now, reachEach }), main2)), "idle");
    units.finish(TEST_MEASUREMENT, () => runMeasurementJob(recheck, main2, gate));
  }
  const fx = measuredInline(harness(repo, gate, { units, now, reachEach }), main2);
  for (let i = 0; i < 8 && readState(repo.layout.state).searching; i++) await cycle(fx);
  return { repo, gate, fx, culprit, parent, main1, main2, probes: wideProbes(gate) };
}
const wideProbes = (gate: FakeGate) => gate.measured.filter(row => row.label === "wide-probe").map(row => ({ commit: row.commit, steps: row.steps }));

/** The submitted revert's message and the culprit issue's comment: both carry the same audit. */
function movedAudit(f: Awaited<ReturnType<typeof restartedWideSearch>>) {
  assert.equal(f.fx.submitted.length, 1, f.fx.lines.join("\n"));
  const revert = f.fx.submitted[0]!.commit;
  assert.equal(f.repo.git.commit(`${revert}^`), f.main2, "the revert is composed on main as it is");
  const message = f.repo.git.run(["log", "-1", "--format=%B", revert]), comment = f.fx.told.map(row => row.comment).join("\n");
  assert.deepEqual(f.fx.told.map(row => row.n), [101]);
  const pair = new RegExp(`Main moved past the pin ${f.main1.slice(0, 12)} to ${f.main2.slice(0, 12)} during the search\\. The proof stands: ` +
    `red at ${f.culprit.slice(0, 12)} \\(probe \`?\\S+wide-probe-${f.culprit.slice(0, 12)}-\\d+\`?\\), green at its parent ${f.parent.slice(0, 12)} \\(probe \`?\\S+wide-probe-${f.parent.slice(0, 12)}-\\d+\`?\\)\\.`);
  assert.match(message, pair);
  assert.match(comment, pair);
  return { message, comment };
}

test("a wide probe running across a controller restart is adopted, and its culprit reverted on the moved main", async t => {
  const f = await restartedWideSearch(t);
  assert.deepEqual(f.probes.filter(row => row.commit === f.main2), [], "main2 reaches no failed step: nothing is measured there");
  assert.deepEqual(f.probes.filter(row => row.commit === f.main1).length, 1, "the adopted probe is the search's start");
  const saved = readState(f.repo.layout.state);
  assert.equal(saved.wide.last_run?.search?.result, `culprit ${f.culprit.slice(0, 12)}`);
  assert.deepEqual(saved.culprits.map(row => [row.commit, row.steps]), [[f.culprit, MOVED_STEPS]]);
  const { message, comment } = movedAudit(f);
  const none = `${f.main2.slice(0, 12)} reaches none of integrity, dex: the owed rules reach no step.`;
  assert.ok(message.includes(none), message);
  assert.ok(comment.includes(`- ${none}`), comment);
  assert.doesNotMatch(message, /checked again/);
});

test("an adopted starting probe with a step unmeasured decides the search as the live controller would", async t => {
  const live = await restartedWideSearch(t, { heldAtStart: true, live: true });
  const restarted = await restartedWideSearch(t, { heldAtStart: true });
  for (const f of [live, restarted]) {
    // dex waits for the next run (#1380); integrity, measured red beside it, is attributed.
    const saved = readState(f.repo.layout.state);
    assert.equal(saved.wide.last_run?.search?.result, `culprit ${f.culprit.slice(0, 12)}`, f.fx.lines.join("\n"));
    assert.deepEqual(saved.culprits.map(row => [row.commit, row.steps]), [[f.culprit, ["integrity"]]]);
    assert.ok(f.fx.lines.some(line => line.includes(`newest main ${f.main1.slice(0, 12)} could not be measured: no verdict for dex; dex waits for the next run`)), f.fx.lines.join("\n"));
    assert.ok(!f.fx.lines.some(line => /dex.*fixed forward|green when measured again: .*dex/.test(line)), "dex is neither fixed nor flaky");
    assert.deepEqual(f.probes[0], { commit: f.main1, steps: MOVED_STEPS });
    assert.ok(f.probes.slice(1).every(row => row.commit !== f.main2 && row.steps.join() === "integrity"), "only integrity is searched, and nothing at main2");
  }
  assert.equal(restarted.probes.length, live.probes.length, "the adopted start decides as the live controller would");
});

for (const arm of ["red", "green", "unknown reach", "restart during the recheck"] as const) test(`a landing past the pin rechecks only the failed steps it reaches: ${arm}`, async t => {
  const f = await restartedWideSearch(t, {
    owed: arm === "unknown reach" ? "throw" : { catalogue: MOVED_STEPS, reached: ["integrity"] },
    ...arm === "green" ? { main2: { "RED/integrity": null } } : {},
    recheckHangs: arm === "restart during the recheck",
  });
  const rechecked = arm === "unknown reach" ? MOVED_STEPS : ["integrity"];
  assert.deepEqual(f.probes.filter(row => row.commit === f.main2), [{ commit: f.main2, steps: rechecked }], "one recheck, of the reached steps only");
  const saved = readState(f.repo.layout.state);
  const standing = arm === "green" ? ["dex"] : MOVED_STEPS;
  assert.deepEqual(saved.culprits.map(row => [row.commit, row.steps]), [[f.culprit, standing]]);
  const { message, comment } = movedAudit(f);
  const recheck = /The failed steps those landings may reach, ([^,]+(?:, [^,]+)?), were checked again at \w+ \(probe `?(\S+?)`?\): (.*)\./.exec(message);
  assert.ok(recheck, message);
  assert.equal(recheck[1], rechecked.join(", "));
  assert.equal(recheck[3], rechecked.map(step => `${step} ${arm === "green" ? "green" : "red"}`).join(", "));
  assert.ok(comment.includes(`checked again at ${f.main2.slice(0, 12)} (probe \`${recheck[2]}\`)`), comment);
  const decided = `${f.main2.slice(0, 12)} ${arm === "unknown reach" ? "has an unknown reach, so it may reach" : "reaches"} ${rechecked.join(", ")}: decided by the recheck (probe ${recheck[2]}).`;
  assert.ok(message.includes(decided), message);
  if (arm === "green") {
    assert.ok(f.fx.lines.includes(`integrity fixed forward at ${f.main2.slice(0, 12)} (probe ${recheck[2]}). The next core checks main again`), f.fx.lines.join("\n"));
    assert.deepEqual(saved.wide.green_boundaries?.map(row => [row.commit, row.coverage]), [[f.main2, { integrity: null }]]);
  } else assert.equal(saved.wide.green_boundaries, undefined);
});

/**
 * Drive an open wide search with the controller restarted around every probe
 * (#1603): each probe is started by one controller and adopted, finished and
 * followed by the next, which runs the search again from its receipts.
 * `beforeAdopt` runs while a probe is in its unit (a landing, say). Returns
 * every controller's log lines and how many probes ran.
 */
async function searchAcrossRestarts(repo: Repository, gate: FakeGate, units: StubUnits, make: () => Harness,
  beforeAdopt: (active: NonNullable<State["measurement"]>) => void = () => {}): Promise<{ lines: string[]; ended: string; told: Harness["told"]; submitted: Harness["submitted"] }> {
  const controllers: Harness[] = [];
  const next = () => { const fx = make(); controllers.push(fx); return fx; };
  let ended: string | undefined;
  void cycle(next()).then(result => { ended = result; });
  for (let probes = 0; ; probes++) {
    assert.ok(probes < 30, "the search ends within a bounded number of probes");
    await waitFor("the next probe or the end of the search", () => ended !== undefined || units.running(TEST_MEASUREMENT));
    if (ended !== undefined) break;
    const active = readState(repo.layout.state).measurement!;
    beforeAdopt(active);
    const restarted = next();
    assert.equal(await cycle(restarted), "idle", "the restarted controller adopts the running probe");
    units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, active.request.controller, gate));
    void cycle(restarted).then(result => { ended = result; });
  }
  return { lines: controllers.flatMap(fx => fx.lines), ended: ended!, told: controllers.flatMap(fx => fx.told),
    submitted: controllers.flatMap(fx => fx.submitted) };
}

test("a search whose probes are INSTRUMENT for one step probes each commit once across restarts and ends as a range it never reverts", async t => {
  const repo = repository(t), units = stubUnits(), now = new Date("2026-11-06T12:00:00Z"), steps = ["dex"];
  const gate = fakeGate(repo, { wide: steps, all: ["build", "tests", ...steps] });
  const first = repo.commit({ "a.txt": "first" }, "first");
  assert.equal(await cycle(measuredInline(harness(repo, gate), first)), "core");
  // c1..c12: the step's instrument cannot measure c3..c8 (it breaks at c3, c9 mends it); c5 turns it red.
  const c: string[] = [];
  for (let i = 1; i <= 12; i++) c.push(repo.commit({ "a.txt": `c${i}`,
    ...i === 3 ? { "HELD/dex": "" } : {}, ...i === 9 ? { "HELD/dex": null } : {},
    ...i === 5 ? { "RED/dex": "" } : {} }, `c${i}${i === 5 ? "\n\nFixes #101" : ""}`));
  const tip = c[11]!, redRun = join(repo.root, "red wide run");
  const state = readState(repo.layout.state);
  state.nightly = now.toISOString();
  state.wide.last_green = { commit: first, at: now.toISOString(), verdict: "green", failed: [], run: join(repo.root, "green wide run") };
  state.wide.last_run = { commit: tip, at: now.toISOString(), verdict: "red", failed: steps, run: redRun };
  state.searching = { part: "wide", commit: tip, run: redRun, start: tip, probes: {} };
  writeState(repo.layout.state, state);
  const f = await searchAcrossRestarts(repo, gate, units, () => detached(harness(repo, gate, { units, now }), tip));
  const probed = wideProbes(gate).map(row => row.commit);
  assert.deepEqual([...new Set(probed)], probed, `each commit is probed once: ${probed.map(sha => `c${c.indexOf(sha) + 1}`).join(" ")}`);
  // The start, then the block's edges: c6 c3 (skipped), c9 (red), c1 c2 (green), c7 c8 (skipped).
  assert.deepEqual(probed.map(sha => `c${c.indexOf(sha) + 1}`), ["c12", "c6", "c3", "c9", "c1", "c7", "c2", "c8"]);
  const saved = readState(repo.layout.state), range = c.slice(2, 9).map(sha => sha.slice(0, 12)).join(" ");
  assert.equal(saved.searching, undefined, f.lines.join("\n"));
  assert.equal(saved.wide.last_run?.search?.result, `ambiguous: ${range}; unmeasured: dex: INSTRUMENT: held`);
  assert.ok(saved.tasks.some(row => row.line.includes(`${c.slice(2, 9).map(sha => sha.slice(0, 12)).join(", ")} turned dex red`) &&
    row.line.includes("4 of them could not be measured (dex: INSTRUMENT: held)")), JSON.stringify(saved.tasks));
  // A range is a finding for a person: nothing is reverted, submitted or reopened.
  assert.deepEqual(saved.culprits, []);
  assert.deepEqual(f.submitted, []);
  assert.deepEqual(f.told, []);
  assert.equal(saved.culpritAction, undefined);
});

test("a saved skip replays only under the contract it was measured under", async t => {
  const repo = repository(t), units = stubUnits(), now = new Date("2026-11-06T12:00:00Z"), steps = ["dex"];
  const gate = fakeGate(repo, { wide: steps, all: ["build", "tests", ...steps] });
  const first = repo.commit({ "a.txt": "first" }, "first");
  assert.equal(await cycle(measuredInline(harness(repo, gate), first)), "core");
  const held = repo.commit({ "HELD/dex": "" }, "the instrument cannot measure this");
  const tip = repo.commit({ "HELD/dex": null, "RED/dex": "" }, "red\n\nFixes #101");
  const redRun = join(repo.root, "red wide run");
  for (const contract of ["same", "other"] as const) {
    gate.measured.length = 0;
    const state = readState(repo.layout.state);
    state.nightly = now.toISOString();
    state.wide.last_green = { commit: first, at: now.toISOString(), verdict: "green", failed: [], run: join(repo.root, "green wide run") };
    state.wide.last_run = { commit: tip, at: now.toISOString(), verdict: "red", failed: steps, run: redRun };
    // The receipts an interrupted search kept: its red start, and a skip at `held` under a contract.
    const start = gate.run(tip, steps, "wide-probe");
    const skip = gate.run(held, steps, "wide-probe");
    const slot = `${JSON.stringify([held, [], steps, false, null])}:1`;
    const measuredUnder = JSON.stringify([held, [], null, steps, null, contract === "same" ? null : ["tooling/a.test.ts"]]);
    state.searching = { part: "wide", commit: tip, run: redRun, start: tip, probes: {
      [`${JSON.stringify([tip, [], steps, true, null])}:1`]: { base: tip, reverts: [], steps, verdict: "red", failed: steps, run: start.run },
      [slot]: { base: held, reverts: [], steps, verdict: "skip", failed: [], run: skip.run, reason: "dex: INSTRUMENT: held", contract: measuredUnder },
    } };
    writeState(repo.layout.state, state);
    gate.measured.length = 0;
    assert.equal(await cycle(measuredInline(harness(repo, gate, { units, now }), tip)), "wide");
    const again = wideProbes(gate).filter(row => row.commit === held);
    assert.equal(again.length, contract === "same" ? 0 : 1, `${contract} contract: ${JSON.stringify(wideProbes(gate))}`);
    const saved = readState(repo.layout.state);
    assert.match(saved.wide.last_run?.search?.result ?? "", /^ambiguous: /, contract);
  }
});

/**
 * A wide search pinned at main1 for two red steps (#1603): dex, and
 * integrity, which the same culprit broke. While it searches, `fix` lands as
 * main2, and the owed rules say main2 reaches the `reached` steps. The controller
 * restarts around every probe, the tip probe at main2 included.
 */
async function tipCheckedSearch(t: TestContext, fix: Record<string, string | null>, reached: string[]) {
  const repo = repository(t), units = stubUnits(), now = new Date("2026-11-06T12:00:00Z");
  const gate = fakeGate(repo, { wide: MOVED_STEPS, all: ["build", "tests", ...MOVED_STEPS] });
  const first = repo.commit({ "a.txt": "first" }, "first");
  assert.equal(await cycle(measuredInline(harness(repo, gate), first)), "core");
  const parent = repo.commit({ "a.txt": "one" }, "one");
  const culprit = repo.commit({ "RED/integrity": "", "RED/dex": "" }, "breaks two wide steps\n\nFixes #101");
  repo.commit({ "a.txt": "three" }, "three");
  const main1 = repo.commit({ "a.txt": "four" }, "four");
  let main2 = "";
  const reachEach: Effects["reachEach"] = (_base, _tip, commits) =>
    commits.map(commit => commit === main2 ? { catalogue: MOVED_STEPS, reached } : null);
  const state = readState(repo.layout.state), redRun = join(repo.root, "red wide run");
  state.nightly = now.toISOString();
  state.wide.last_green = { commit: first, at: now.toISOString(), verdict: "green", failed: [], run: join(repo.root, "green wide run") };
  // The red run began five hours ago: the wide minimum gap since the search's start has passed.
  state.wide.last_run = { commit: main1, at: new Date(now.getTime() - 5 * 3_600_000).toISOString(), verdict: "red", failed: MOVED_STEPS, run: redRun };
  state.searching = { part: "wide", commit: main1, run: redRun, start: main1, probes: {} };
  writeState(repo.layout.state, state);
  const before = readState(repo.layout.state).wide;
  const f = await searchAcrossRestarts(repo, gate, units, () => detached(harness(repo, gate, { units, now, reachEach }), main2 || main1), active => {
    // The fix lands while the first historical probe runs.
    if (!main2 && active.request.commit !== main1) main2 = repo.commit({ "c.txt": "fix", ...fix }, "fix forward");
  });
  return { repo, gate, f, culprit, parent, main1, main2, before, probes: wideProbes(gate) };
}

test("a step green at a newer tip leaves the wide search, and the search goes on for the others with its receipts", async t => {
  const s = await tipCheckedSearch(t, { "RED/dex": null }, ["dex"]);
  assert.deepEqual(s.probes.filter(row => row.commit === s.main2), [{ commit: s.main2, steps: ["dex"] }],
    "one tip probe, of the step main2 reaches, adopted across the restart in it");
  assert.deepEqual(s.probes.filter(row => row.commit === s.main1), [{ commit: s.main1, steps: MOVED_STEPS }], "the start is measured once");
  const after = s.probes.slice(s.probes.findIndex(row => row.commit === s.main2) + 1);
  assert.ok(after.length && after.every(row => row.steps.join() === "integrity"), `after the tip check only integrity is searched: ${JSON.stringify(s.probes)}`);
  const saved = readState(s.repo.layout.state);
  const tipRun = saved.wide.green_boundaries?.find(row => row.commit === s.main2)?.run;
  assert.ok(tipRun, JSON.stringify(saved.wide.green_boundaries));
  assert.ok(s.f.lines.includes(`dex fixed forward at ${s.main2.slice(0, 12)} (probe ${tipRun}). The next core checks main again`), s.f.lines.join("\n"));
  assert.ok(s.f.lines.includes(`tip check at ${s.main2.slice(0, 12)} (probe ${tipRun}): dex green`), s.f.lines.join("\n"));
  assert.equal(saved.wide.last_run?.search?.result, `culprit ${s.culprit.slice(0, 12)}; dex fixed forward at ${s.main2.slice(0, 12)} (probe ${tipRun})`);
  assert.deepEqual(saved.culprits.map(row => [row.commit, row.steps]), [[s.culprit, ["integrity"]]]);
  // A fix forward is a boundary for searches, never a green wide run: the next wide run measures dex as always.
  assert.deepEqual(saved.wide.last_green, s.before.last_green);
  assert.deepEqual({ ...saved.wide.last_run, search: undefined }, { ...s.before.last_run, search: undefined });
  assert.deepEqual(partSteps("wide", { all: ["build", "tests", ...MOVED_STEPS], wide: MOVED_STEPS }), MOVED_STEPS);
});

test("every red step green at a newer tip ends the wide search with no culprit", async t => {
  const s = await tipCheckedSearch(t, { "RED/dex": null, "RED/integrity": null }, MOVED_STEPS);
  const saved = readState(s.repo.layout.state);
  assert.equal(saved.searching, undefined);
  assert.deepEqual(s.probes.filter(row => row.commit === s.main2), [{ commit: s.main2, steps: MOVED_STEPS }]);
  assert.deepEqual(s.probes.map(row => row.commit), [s.main1, s.probes[1]!.commit, s.main2],
    "the start, the probe main2 landed during, then the tip check, which ends the search");
  const tipRun = saved.wide.green_boundaries?.find(row => row.commit === s.main2)?.run;
  assert.equal(saved.wide.last_run?.search?.result, MOVED_STEPS.map(step => `${step} fixed forward at ${s.main2.slice(0, 12)} (probe ${tipRun})`).join("; "));
  assert.deepEqual(saved.culprits, []);
  assert.deepEqual(s.f.submitted, []);
});

for (const mode of ["ordinary", "fresh", "held parent"] as const) test(`an interrupted probe is remeasured and retained through ${mode}`, async t => {
  const ordinary = mode === "ordinary";
  const repo = repository(t), steps = ["format"], gate = fakeGate(repo, { all: ["build", ...steps], wide: [] });
  const units = stubUnits(), queue = stubQueue();
  const options = { units, queue, reachEach: (_base: string, _tip: string, commits: string[]) =>
    commits.map(commit => commit === main ? { catalogue: steps, reached: [] } : null) };
  let main = "";
  const good = repo.commit({ "src.txt": "green" }, "green");
  assert.equal(await cycle(harness(repo, gate, options)), "core");
  const parent = ordinary ? repo.commit({ "src.txt": "still green" }, "green parent") : good;
  const culprit = repo.commit({ "RED/format": "broken", "LOG/format": failureIdentityFrame("format", [["path", "compiler/sample.ts"]]) }, "breaks the format\n\nFixes #101");
  const red = ordinary ? repo.commit({ "src.txt": "still red" }, "red core tip") : culprit;
  const measured = gate.run(red, ["build", ...steps], "core");
  assert.deepEqual(measured.failures, { format: ['["path","compiler/sample.ts"]'] });
  const state = readState(repo.layout.state), old = detached(harness(repo, gate, options), red);
  state.core.last_run = { commit: red, run: measured.run, at: old.now().toISOString(), verdict: "red", failed: steps };
  state.searching = { part: "core", commit: red, run: measured.run, start: red, probes: {} };
  writeState(repo.layout.state, state);

  const start = units.start.bind(units);
  if (ordinary) units.start = spec => {
    const error = start(spec);
    const active = readState(repo.layout.state).measurement!;
    if (!error && active.request.commit === red) units.finish(spec.name, () => runMeasurementJob(active, red, gate));
    return error;
  };
  const abandoned = cycle(old);
  await waitFor("the probe that will lose its worker to launch", () => units.running(TEST_MEASUREMENT));
  const active = readState(repo.layout.state).measurement!;
  assert.equal(active.request.commit, ordinary ? parent : red);
  assert.equal(active.request.options.reuseLanding, ordinary);
  assert.ok(typeof active.owner !== "string");
  const { slot } = active.owner;
  main = repo.commit({ "landing.txt": "unrelated" }, "advance main while the probe is active");
  units.finish(TEST_MEASUREMENT, () => {});
  units.start = start;

  const adopting = detached(harness(repo, gate, options), main);
  adopting.restartTarget = () => main;
  assert.equal(await cycle(adopting), "restart");
  const adopted = readState(repo.layout.state), interrupted = adopted.searching?.probes[slot];
  assert.equal(adopted.measurement, undefined);
  assert.ok(interrupted);
  assert.equal(interrupted.verdict, "skip");
  assert.match(interrupted.reason ?? "", /interrupted: .* is gone and wrote no outcome/);
  assert.equal(interrupted.run, dirname(active.job.outcome));
  assert.ok(stateNames(adopted, interrupted.run));

  const requests: { commit: string; steps: readonly string[]; reuseLanding: boolean | undefined }[] = [];
  let parentState: State | undefined;
  const run = gate.run.bind(gate);
  gate.run = (commit, requested, label, lastGreen, options) => {
    const observed = run(commit, requested, label, lastGreen, options);
    if (label === "core-probe") requests.push({ commit, steps: requested, reuseLanding: options?.reuseLanding });
    if (label === "core-probe" && commit === parent && options?.reuseLanding === false) {
      parentState = readState(repo.layout.state);
      if (mode === "held parent") {
        return { commit, run: observed.run, verdict: "held", steps: { "format": "HELD" }, reasons: { "format": "fixture parent hold" } };
      }
    }
    return observed;
  };
  const resumed = measuredInline(harness(repo, gate, options), main);
  assert.equal(await cycle(resumed), "core");
  assert.deepEqual(requests, [
    ordinary ? { commit: parent, steps, reuseLanding: true } : { commit: main, steps, reuseLanding: false },
    { commit: culprit, steps, reuseLanding: true },
    { commit: culprit, steps, reuseLanding: false }, { commit: parent, steps, reuseLanding: false },
  ]);
  assert.ok(parentState);
  assert.equal(parentState.version, 3);
  assert.equal(parentState.searching?.probes[slot]?.verdict, ordinary ? "green" : "red");
  assert.deepEqual(Object.values(parentState.searching?.probes ?? {}).filter(probe => probe.run === interrupted.run), [interrupted]);
  assert.ok(stateNames(parentState, interrupted.run));
  const finished = readState(repo.layout.state);
  if (ordinary) {
    assert.equal(finished.core.last_run?.search?.result, `culprit ${culprit.slice(0, 12)}`);
    assert.deepEqual(finished.culprits.map(row => row.commit), [culprit]);
    assert.equal(repo.git.commit(`${resumed.submitted[0]!.commit}^`), main);
  } else if (mode === "held parent") {
    const search = finished.core.last_run?.search;
    assert.match(search?.result ?? "", /^held: .* the parent of .* could not be measured: .*fixture parent hold/);
    assert.ok(search?.probe_runs?.includes(interrupted.run));
    assert.ok(stateNames(finished, interrupted.run));
    assert.deepEqual(finished.culprits, []);
    assert.deepEqual(resumed.submitted, []);
  } else {
    assert.deepEqual(finished.culprits.map(finding => finding.commit), [culprit]);
    assert.equal(resumed.submitted.length, 1);
    assert.equal(repo.git.run(["rev-parse", `${resumed.submitted[0]!.commit}^`]), main);
  }
  assert.equal(verified(repo), good);
  void abandoned;
});

test("a restarted controller consumes a tooling probe with malformed reuse evidence", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const commit = repo.commit({ "a.txt": "candidate" }, "candidate");
  const now = new Date("2026-11-06T12:00:00Z"), steps = ["tooling"];
  const active = newMeasurement(TEST_MEASUREMENT, repo.layout.runs, now, {
    controller: commit, commit, steps, label: "core-probe", options: { rank: "culprit-search", reuseLanding: true },
  });
  const state = emptyState();
  state.measurement = { ...active, owner: { slot: "fixture", base: commit, reverts: [], steps } };
  state.now = { doing: "probe", commit, since: now.toISOString() };
  writeState(repo.layout.state, state);
  writeOutcome(active.job.outcome, { status: 0, request: active.request, measurement: {
    commit, run: join(repo.layout.runs, "completed-probe"), steps: { tooling: "PASS" }, reasons: {}, verdict: "green", reused: {},
  } });
  const restarted = detached(harness(repo, gate, { units, now }), commit);
  restarted.restartTarget = () => commit;
  assert.equal(await cycle(restarted), "restart");
  const after = readState(repo.layout.state);
  assert.equal(after.measurement, undefined);
  assert.equal(after.now, undefined);
  assert.deepEqual(after.probes, []);
  assert.equal(await cycle(restarted), "restart");
  const diagnostics = restarted.lines.filter(line => line.includes(active.job.outcome));
  assert.deepEqual(diagnostics, [`probe at ${commit.slice(0, 12)} held: tooling: measurement unit ${TEST_MEASUREMENT} has malformed outcome ${active.job.outcome}: measurement.reused must be an array of passing step names`]);
  assert.deepEqual(gate.measured, []);
});

test("the production controller and measurement units use low priority at their rank", () => {
  const controller = unitText({
    node: "/usr/bin/node", layout: fullCheckLayout("/fixture"), schedule: { nightly: "03:00", cadence: STEADY_CADENCE }, env: {},
  }).split("\n");
  assert.ok(controller.includes(UNIT_SLICE));
  assert.deepEqual(controller.filter(property => /^(Nice|CPUWeight|OOMScoreAdjust)=/.test(property)), [
    "Nice=19", "CPUWeight=10", `OOMScoreAdjust=${OOM_SCORES.controller}`,
  ]);
  for (const rank of ["full-check", "culprit-search"] as const) {
    assert.deepEqual(lowPriority(undefined, rank).filter(property => /^(Nice|CPUWeight|OOMScoreAdjust)=/.test(property)), [
      "Nice=19", `CPUWeight=${CPU_WEIGHT[rank]}`, `OOMScoreAdjust=${OOM_SCORE[rank]}`,
    ]);
  }
});

test("readiness published between arming the watch and checking the file is observed", async t => {
  const dir = scratchRepo(t, "full-check-readiness").dir;
  const file = join(dir, "ready.json");
  const { watch, existsSync } = fs;
  let checkedPublication = false;
  const watched = t.mock.method(fs, "watch", (path: string) => {
    assert.equal(path, dir);
    assert.equal(existsSync(file), false);
    // Arm the real watch without forwarding its notifications to the waiter.
    const watcher = watch(path);
    durableRecord(file, { ready: true });
    return watcher;
  });
  const checked = t.mock.method(fs, "existsSync", (path: Parameters<typeof existsSync>[0]) => {
    const exists = existsSync(path);
    if (path === file && exists) checkedPublication = true;
    return exists;
  });
  syncBuiltinESMExports();
  try {
    const waiting = waitForPublishedFile("the readiness record", file, { timeoutMs: 1_000 });
    const checkedOnArm = checkedPublication;
    await waiting;
    assert.equal(checkedOnArm, true);
  } finally {
    watched.mock.restore();
    checked.mock.restore();
    syncBuiltinESMExports();
  }
});

for (const mode of ["adopt", "controller-owned", "external-stop"] as const) test({
  adopt: "a killed full-check controller leaves the promoted core running for its replacement to adopt",
  "controller-owned": "the old controller-owned measurement boundary loses the promoted core when the controller is killed",
  "external-stop": "a restarted full-check controller records an externally stopped measurement without blaming a step",
}[mode], async t => {
  const independent = mode !== "controller-owned";
  const repo = scratchRepo(t, "full-check-owner");
  const code = repo.git(["rev-parse", "HEAD"]);
  repo.git(["update-ref", "refs/heads/verified", code]);
  const candidate = repo.commit({ "candidate.txt": "first\n" }, "core candidate");
  const layout = fullCheckLayout(repo.dir);
  const { slice } = fixtureToolingSlice(t);
  const uid = randomUUID();
  const controller = `nts-test-1181-controller-${uid}`;
  const worker = `nts-test-1181-worker-${uid}`;
  const driver = join(repo.dir, "driver.mjs"), packet = join(repo.dir, "packet.json");
  const payloadScript = join(repo.dir, "payload.mjs");
  const go = join(repo.dir, "go"), ready = join(repo.dir, "ready.json"), done = join(repo.dir, "measured");
  const adopted = join(repo.dir, "adopted"), applied = join(repo.dir, "applied");
  const log = join(repo.dir, "controller.log");
  const env = { ...repo.env, NTS_TOOLING_SLICE: slice };
  const nice = testUnitPriority([]).map(option => option.slice("--property=".length));
  const affinity = gateCpus(inheritedCpus());
  // The enclosing fixture slice supplies CPU weight for both services.
  const fixtureUnitProperties = (rank: Priority) =>
    [...lowPriority(affinity, rank).filter(property => !/^(Nice|CPUWeight)=/.test(property)), ...nice];
  const properties = Object.fromEntries(PRIORITIES.map(rank => [rank, fixtureUnitProperties(rank)]));
  const units = systemdUnits(fixtureUnitProperties, env);
  const ctl = (verb: string, ...args: string[]) => testUserManager("systemctl", [verb, ...args], { env });
  const stop = (unit: string) => { ctl("stop", unit + ".service"); };
  t.after(() => { stop(controller); stop(worker); });
  const memory = ownMemory(join(repo.dir, "observations"));
  writeFileSync(packet, JSON.stringify({ go, ready, done, adopted, applied, log, layout, slice, code, candidate, worker, independent, mode, env, memory, properties, payloadScript }));
  writeFileSync(payloadScript, generatedJavaScript(`
import { runAsCommand } from ${JSON.stringify(new URL("../differential/command-entry/main.ts", import.meta.url).href)};
import { requireOwnUnit } from ${JSON.stringify(new URL("../gate/scopes/bound-slice.ts", import.meta.url).href)};
import { durableBytes, durableRecord } from ${JSON.stringify(new URL("../gate/durable-record.ts", import.meta.url).href)};
import { waitForPublishedFile } from ${JSON.stringify(new URL("../gate/test-wait.ts", import.meta.url).href)};
runAsCommand(import.meta.url, async () => {
  const [ready, go, done] = process.argv.slice(2);
  durableRecord(ready, { scope: requireOwnUnit() });
  await waitForPublishedFile("the fixture to release the measurement payload", go);
  durableBytes(done, "done");
});
`));
  writeFileSync(driver, generatedJavaScript(`
import { appendFileSync, mkdirSync, readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { runAsCommand } from ${JSON.stringify(new URL("../differential/command-entry/main.ts", import.meta.url).href)};
import { runMeasurementJob, readMeasuredRun } from ${JSON.stringify(new URL("./measure.ts", import.meta.url).href)};
import { Git } from ${JSON.stringify(new URL("./git.ts", import.meta.url).href)};
import { readState } from ${JSON.stringify(new URL("./state.ts", import.meta.url).href)};
import { systemdUnits } from ${JSON.stringify(new URL("./background.ts", import.meta.url).href)};
import { newToolingSlice } from ${JSON.stringify(new URL("../gate/tooling-slice.ts", import.meta.url).href)};
import { durableBytes, durableRecord } from ${JSON.stringify(new URL("../gate/durable-record.ts", import.meta.url).href)};
runAsCommand(import.meta.url, async () => {
  const [role, packet, requestFile] = process.argv.slice(2);
  const p = JSON.parse(readFileSync(packet, "utf8"));
  const script = fileURLToPath(import.meta.url);
  const { layout } = p;
  const run = join(layout.runs, "fixture-verdict");
  const gate = {
    steps: () => ({ all: ["tests"], wide: [] }),
    run(commit, steps, label, lastGreen, options) {
      mkdirSync(run, { recursive: true });
      appendFileSync(join(layout.home, "starts"), commit + "\\n");
      const slice = newToolingSlice(false, p.env, options.rank);
      mkdirSync(p.memory.NTS_GATE_COSTS_DIR, { recursive: true });
      const invoked = spawnSync(process.execPath, [
        fileURLToPath(new URL(${JSON.stringify(new URL("./measure-command.ts", import.meta.url).href)})),
        "60", "none", "none", run, slice, options.rank, "full-check-" + label, "--history=" + p.memory.NTS_GATE_COSTS_DIR,
        process.execPath, p.payloadScript, p.ready, p.go, p.done,
      ], { env: { ...p.env, ...p.memory }, stdio: "inherit" });
      if (invoked.status === 0) durableRecord(join(run, "summary.json"), {
        identities: { commit }, environment: { canonical: true }, steps: [{ name: "tests", verdict: "PASS" }],
      });
      return readMeasuredRun(run, commit, steps, invoked);
    },
  };
  if (role === "worker") {
    const { job } = readState(layout.state).measurement;
    runMeasurementJob({ job, request: JSON.parse(readFileSync(requestFile, "utf8")) }, p.code, gate);
    return;
  }
  const { cycle, fullCheckStatus, statusText, waitForControllerCycle } = await import(${JSON.stringify(new URL("./service.ts", import.meta.url).href)});
  const git = new Git(process.cwd(), p.env);
  const live = systemdUnits(rank => p.properties[rank], p.env);
  const units = { ...live, start(spec) {
    if (spec.name !== p.worker) throw Error("unexpected start: " + spec.name);
    return live.start({ ...spec, properties: ["RuntimeMaxSec=90"], command: [
      ...spec.command.slice(0, -3), process.execPath, script, "worker", packet, spec.command.at(-1),
    ] });
  } };
  const fx = {
    layout, git, gate, units, node: () => process.execPath,
    queue: { busy: () => null }, memoryWaiter: () => "fixture agent",
    now: () => new Date("2026-11-29T08:00:00Z"),
    landedTimes: () => new Map([[p.candidate, "2026-11-29T04:00:00Z"]]),
    restartTarget: () => role === "restart" ? p.candidate : null, schedule: { nightly: "03:00", cadence: ${JSON.stringify(STEADY_CADENCE)} },
    push: () => ({ ok: true, line: "fixture push" }), log: console.log,
    measurement: p.independent ? { unit: p.worker, code: () => p.code, source: () => git.cwd, wait: () => waitForControllerCycle(20), diskReclaim: null } : undefined,
  };
  let did = await cycle(fx);
  if (role === "restart") {
    if (p.mode === "external-stop") {
      const state = readState(layout.state);
      console.log(statusText(fullCheckStatus(state, {
        main: p.candidate, verified: p.code, unverified: null, landedAt: () => "", controller: null, count: null, now: fx.now(),
      })));
      durableBytes(p.applied, did);
      return;
    }
    if (did !== "idle") throw Error("the in-flight unit must take precedence over new work: " + did);
    durableRecord(p.adopted, readState(layout.state).measurement);
    while (did === "idle") {
      await waitForControllerCycle(20);
      did = await cycle(fx);
    }
    durableBytes(p.applied, did);
  }
});
`));
  const launch = (role: string) => {
    const error = units.start({ name: controller, cwd: repo.root, command: [process.execPath, driver, role, packet], log,
      properties: ["RuntimeMaxSec=90", "KillMode=control-group"] });
    assert.equal(error, null);
  };
  const until = (what: string, file: string) =>
    waitForPublishedFile(what, file, { timeoutMs: 30_000, stopped: () => units.running(controller) ? undefined : readFileSync(log, "utf8") });
  launch("initial");
  await until("the core payload to reach its measurement scope", ready);
  const payload = JSON.parse(readFileSync(ready, "utf8")) as { scope: string };
  const run = join(layout.runs, "fixture-verdict");
  const progress = () => readMeasurementProgress(run);
  await until("the measurement supervisor to publish live progress", join(run, MEASUREMENT_PROGRESS));
  assert.equal(progress()?.live, true);
  assert.equal(progress()?.rank, "culprit-search");
  const pidOf = (unit: string) => ctl("show", unit + ".service", "--property=MainPID", "--value").stdout.trim();
  const enclosing = rankOfSlice(slice);
  assert.ok(enclosing, slice);
  assert.equal(readOomScore(Number(pidOf(controller))), OOM_SCORE[enclosing]);
  const active = readState(layout.state).measurement;
  const pid = () => pidOf(worker);
  const workerPid = independent ? pid() : undefined;
  if (independent) {
    assert.equal(active?.request.options.rank, "culprit-search");
    assert.ok(Number(workerPid) > 0);
    assert.equal(readOomScore(Number(workerPid)), OOM_SCORE[enclosing]);
  }
  const killed = ctl("kill", "--kill-whom=main", "--signal=SIGKILL", controller + ".service");
  assert.equal(killed.status, 0, killed.stderr);
  await waitFor("the killed controller to be gone", () => !units.running(controller), { timeoutMs: 30_000 });
  if (!independent) {
    await waitFor("the old boundary to stop the measurement scope", () =>
      ctl("show", payload.scope, "--property=ActiveState", "--value").stdout.trim() === "inactive", { timeoutMs: 30_000 });
    assert.equal(existsSync(done), false);
    assert.equal(readState(layout.state).core.last_run, undefined);
    assert.equal(repo.git(["rev-parse", "verified"]), code);
    return;
  }

  assert.equal(pid(), workerPid);
  assert.equal(ctl("show", payload.scope, "--property=ActiveState", "--value").stdout.trim(), "active");
  assert.equal(existsSync(active!.job.outcome), false);
  if (mode === "external-stop") {
    const measuredSlice = progress()!.group.split("/").at(-1)!;
    const stopped = ctl("stop", measuredSlice);
    assert.equal(stopped.status, 0, stopped.stderr);
    await waitFor("the measurement unit to publish its interrupted outcome", () => !units.running(worker), { timeoutMs: 30_000 });
    assert.equal(existsSync(active!.job.outcome), true, "the worker recorded the result of stopping the slice");
    assert.equal(ctl("show", payload.scope, "--property=ActiveState", "--value").stdout.trim(), "inactive");
    launch("restart");
    await waitFor("the restarted controller to record the interruption", () => existsSync(applied), { timeoutMs: 30_000 });
    const final = readState(layout.state);
    assert.equal(readFileSync(applied, "utf8"), "core");
    assert.equal(final.core.last_run?.verdict, "held", JSON.stringify(final.core.last_run));
    assert.equal(final.core.last_run?.interrupted, true);
    const reason = `measurement slice ${measuredSlice} stopped before the measurement finished`;
    assert.equal(final.core.last_run?.reason, `interrupted: ${reason}`);
    assert.deepEqual(final.core.last_run?.failed, []);
    assert.equal(final.measurement, undefined);
    assert.equal(existsSync(done), false);
    assert.equal(repo.git(["rev-parse", "verified"]), code);
    const output = readFileSync(log, "utf8");
    assert.ok(output.includes(`core: last interrupted: ${reason}`), output);
    assert.doesNotMatch(output, /tests:|core held|could not stop/);
    return;
  }
  const newer = repo.commit({ "candidate.txt": "second\n" }, "new main during adopted core");
  launch("restart");
  await until("the restarted controller to adopt the live unit", adopted);
  assert.deepEqual(JSON.parse(readFileSync(adopted, "utf8")), active);
  assert.equal(pid(), workerPid);
  assert.equal(repo.git(["rev-parse", "verified"]), code);
  assert.equal(readFileSync(join(layout.home, "starts"), "utf8").trim(), candidate);

  durableBytes(go, "finish the original core");
  await waitFor("the restarted controller to apply the original verdict", () => existsSync(applied), { timeoutMs: 30_000 });
  assert.equal(readFileSync(applied, "utf8"), "core");
  assert.equal(existsSync(done), true);
  assert.equal(repo.git(["rev-parse", "verified"]), candidate);
  assert.equal(repo.git(["rev-parse", "main"]), newer);
  const final = readState(layout.state);
  assert.equal(final.core.last_run?.commit, candidate);
  assert.equal(final.core.last_run?.verdict, "green");
  assert.equal(final.measurement, undefined);
});

test("core promotes an outstanding change only beyond two hours; the ledger orders landing, stale core, agent", async t => {
  for (const offset of [-1, 0, 1]) {
    const repo = repository(t), gate = fakeGate(repo);
    const first = commitAt(repo, "2026-01-01T00:00:00Z", "old verified");
    repo.git.run(["update-ref", "refs/heads/verified", first]);
    const oldest = commitAt(repo, "2026-11-06T10:00:00Z", "oldest unverified");
    const candidate = commitAt(repo, "2026-11-06T11:00:00Z", "newer candidate");
    const fx = harness(repo, gate, {now: new Date(Date.parse("2026-11-06T12:00:00Z") + offset),
      landedTimes: () => new Map([[oldest, "2026-11-06T10:00:00Z"], [candidate, "2026-11-06T11:00:00Z"]])});
    assert.equal(await cycle(fx), "core");
    const core = gate.measured.at(-1)!;
    assert.equal(core.commit, candidate);
    assert.equal(core.rank, offset > 0 ? "culprit-search" : "full-check", `boundary offset ${offset} ms`);
    const promoted = fx.lines.filter(line => line.includes("takes culprit-search rank"));
    assert.equal(promoted.length, offset > 0 ? 1 : 0);
    if (offset > 0) {
      assert.match(promoted[0]!, /7200 s since landing 2026-11-06T10:00:00Z, beyond 7200 s/);
      assert.ok(promoted[0]!.includes(first.slice(0, 12)) && promoted[0]!.includes(oldest.slice(0, 12)));
    }
    // The actual rank supplied at launch orders the machine's line. The
    // agent arrived first, and the landing last; neither arrival changes rank.
    const waiter = (id: string, rank: Waiter["rank"], arrived: number): Waiter => ({ id, rank, arrived, pid: 1, boot: "b", start: "1", what: id });
    const line = [waiter("agent", "agent", 1), waiter("core", core.rank, 2), waiter("landing", "landing", 3)];
    assert.deepEqual([...line].sort(waiterOrder).map(row => row.id), offset > 0 ? ["landing", "core", "agent"] : ["landing", "agent", "core"]);
  }
});

test("a stale core precedes owed daytime and nightly wide, which follows the new verified", async t => {
  for (const nightly of [false, true]) {
    const repo = repository(t), gate = fakeGate(repo), now = new Date(2026, 10, 6, 12);
    const first = repo.commit({"a.txt": "verified"}, "verified");
    const fx = harness(repo, gate, {now, idle: true});
    assert.equal(await cycle(fx), "core");
    const candidate = repo.commit({"a.txt": "new main"}, "catch up");
    fx.landedTimes = () => new Map([[candidate, new Date(now.getTime() - 7_200_001).toISOString()]]);
    if (nightly) {
      const state = readState(repo.layout.state);
      state.wide.last_run = {commit: first, at: new Date(2026, 10, 6, 2).toISOString(), run: "previous wide", verdict: "green", failed: []};
      state.nightly = state.wide.last_run.at;
      writeState(repo.layout.state, state);
      // Even past the nightly idle deadline, the stale core goes first.
      fx.memoryWaiter = () => "fixture agent waits";
    }
    const origin = readState(repo.layout.state).wide;
    const run = gate.run;
    gate.run = (...args) => {
      if (args[2] === "core") {
        const state = readState(repo.layout.state);
        assert.equal(state.wide.waiting, `wide owed, waiting for core ${candidate} (stale-verified rank)`);
        assert.equal(state.wide.postponed_for_verified, first);
        assert.deepEqual(state.wide.last_run, origin.last_run, "postponement consumes no wide start");
        assert.equal(state.wide.since, origin.since);
      }
      return run(...args);
    };
    assert.equal(await cycle(fx), "core");
    assert.equal(verified(repo), candidate);
    assert.equal(readState(repo.layout.state).wide.postponed_for_verified, undefined);
    // A new harness reads the persisted schedule and original nightly deadline.
    const restarted = harness(repo, gate, {now, idle: true, landedTimes: fx.landedTimes, memoryWaiter: fx.memoryWaiter});
    assert.equal(await cycle(restarted), "wide");
    assert.deepEqual(gate.measured.slice(-2).map(row => [row.label, row.commit, row.rank]),
      [["core", candidate, "culprit-search"], ["wide", candidate, "full-check"]]);
    if (nightly) assert.ok(restarted.lines.some(line => line.includes("nightly wide idle deadline passed")));
  }
});

test("wide keeps its slot at the stale boundary and without usable advancing landing evidence", async t => {
  for (const mode of ["fresh", "boundary", "missing", "invalid", "current", "unrelated"] as const) {
    const repo = repository(t), gate = fakeGate(repo), now = new Date(2026, 10, 6, 12);
    const first = repo.commit({"a.txt": "verified"}, "verified");
    const fx = harness(repo, gate, {now, idle: true});
    assert.equal(await cycle(fx), "core");
    const candidate = repo.commit({"a.txt": "main"}, "main");
    const landed = mode === "invalid" ? "not a time" : new Date(now.getTime() - (mode === "fresh" ? 1 : mode === "boundary" ? 7_200_000 : 7_200_001)).toISOString();
    fx.landedTimes = () => mode === "missing" ? new Map() : new Map([[candidate, landed]]);
    if (mode === "current") repo.git.run(["update-ref", "refs/heads/verified", candidate]);
    if (mode === "unrelated") repo.git.run(["update-ref", "refs/heads/verified", repo.git.run(["commit-tree", `${first}^{tree}`, "-m", "unrelated"])]);
    assert.equal(await cycle(fx), "wide", mode);
    assert.equal(gate.measured.at(-1)!.rank, "full-check");
    assert.equal(readState(repo.layout.state).wide.postponed_for_verified, undefined);
  }
});

function oweNightlyWide(repo: Repository, verified: string): State {
  const state = readState(repo.layout.state);
  state.nightly = new Date(2026, 10, 6, 2).toISOString();
  state.wide.last_run = { commit: verified, at: state.nightly, run: "previous wide", verdict: "green", failed: [] };
  return state;
}

async function nightlyCoreSearch(t: TestContext, mode: "flaky" | "fixed-forward" | "fresh" | "red again" | "held",
  now = new Date(2026, 10, 6, 5, 1)) {
  const repo = repository(t);
  const gate = fakeGate(repo, { all: ["build", "benches", "integrity"], wide: ["integrity"] });
  const memoryWaiter = () => "fixture agent waits";
  const first = repo.commit({ "a.txt": "verified" }, "verified");
  const fx = harness(repo, gate, { now: mode === "fresh" ? new Date(now.getTime() - 120_000) : now, memoryWaiter });
  assert.equal(await cycle(fx), "core");

  const red = repo.commit(mode === "fixed-forward" ? { "RED/benches": "broken" } : { "a.txt": "candidate" }, "candidate");
  const age = (mode === "fresh" ? 1 : 3) * 3_600_000;
  const landedTimes = () => new Map([[red, new Date(now.getTime() - age).toISOString()]]);
  fx.landedTimes = landedTimes;
  writeState(repo.layout.state, oweNightlyWide(repo, first));

  let target = red, fullRuns = 0;
  const run = gate.run;
  gate.run = (commit, steps, label, ...rest) => {
    const observed = run(commit, steps, label, ...rest);
    if (commit !== red || label !== "core" || observed.verdict === "interrupted") return observed;
    ++fullRuns;
    if (mode === "fixed-forward" && fullRuns === 1) target = repo.commit({ "RED/benches": null }, "fix benches forward");
    if (fullRuns === 1 || mode === "red again") return { ...observed, verdict: "red", steps: { ...observed.steps, benches: "FAIL" } };
    if (mode === "held") return { ...observed, verdict: "held", steps: { ...observed.steps, benches: "HELD" }, reasons: { benches: "fixture hold" } };
    return observed;
  };
  assert.equal(await cycle(fx), "core");
  assert.equal(verified(repo), first, "a green probe of benches cannot verify the full core");
  assert.deepEqual(gate.measured.slice(-1).map(({ label, commit, steps }) => ({ label, commit, steps })),
    [{ label: "core-probe", commit: target, steps: ["benches"] }]);
  return { repo, gate, first, red, target, now, options: { now, memoryWaiter, landedTimes } };
}

test("nightly wide follows a stale core confirmation at newest main", async t => {
  for (const mode of ["flaky", "fixed-forward", "fresh", "moved", "red again", "held"] as const) await t.test(mode, async t => {
    const { repo, gate, first, red, target, now, options } = await nightlyCoreSearch(t, mode === "moved" ? "flaky" : mode);
    const saved = readState(repo.layout.state);
    if (mode !== "fresh") assert.equal(saved.wide.postponed_for_verified, first, "the red core already used the ordinary postponement");
    const main = mode === "moved" ? repo.commit({ "a.txt": "new main" }, "main moves before confirmation") : target;
    const restarted = harness(repo, gate, options);
    const before = gate.measured.length;
    const status = fullCheckStatus(saved, { main, verified: first, unverified: null, landedAt: () => "", controller: null, count: null, now });
    assert.equal(await cycle(restarted), mode === "fresh" ? "wide" : "core");
    const pending = { commit: target, reason: mode === "fixed-forward" ? "fixed-forward" : "flaky" };
    assert.deepEqual(status.core.confirmation, pending);
    assert.ok(statusText(status).includes(`confirmation pending after ${pending.reason} search at ${target}`));
    if (mode !== "fresh") assert.ok(restarted.lines.some(line => line.startsWith(`core first: confirming ${pending.reason} search at ${target}`)));
    const green = mode !== "red again" && mode !== "held";
    assert.equal(verified(repo), mode !== "fresh" && green ? main : first);
    assert.equal(await cycle(restarted), mode === "fresh" ? "core" : "wide");
    assert.equal(verified(repo), green ? main : first);
    const runs = gate.measured.slice(before).filter(row => row.label !== "core-probe");
    const core = { label: "core", commit: main, steps: ["build", "benches"], rank: mode === "fresh" ? "full-check" : "culprit-search" };
    const wide = { label: "wide", commit: mode !== "fresh" && green ? main : first, steps: ["integrity"], rank: "full-check" };
    assert.deepEqual(runs, mode === "fresh" ? [wide, core] : [core, wide]);
    assert.ok(restarted.lines.some(line => line.includes("nightly wide idle deadline passed")));
    const final = readState(repo.layout.state);
    assert.equal(final.core.confirmation, undefined);
    assert.equal(final.core.confirmation_attempted, main);
    assert.equal(final.wide.postponed_by_confirmation, undefined);
    if (mode === "red again") {
      assert.equal(final.core.last_run?.search?.result, "flaky");
      await cycle(restarted);
      assert.equal(gate.measured.filter(row => row.commit === red && row.label === "core").length, 2);
    }
  });
});

test("a handoff before the core confirmation request leaves its priority available", async t => {
  for (const point of ["part preparation", "worker preparation"] as const) await t.test(point, async t => {
    const { repo, gate, first, target, options } = await nightlyCoreSearch(t, "flaky");
    const units = stubUnits();
    const outgoing = detached(harness(repo, gate, { ...options, units }), first);
    let handingOff = false;
    outgoing.restartTarget = () => handingOff ? target : null;
    if (point === "part preparation") {
      const stepList = outgoing.gate.steps;
      outgoing.gate = { ...outgoing.gate, steps: commit => {
        handingOff = true;
        return stepList(commit);
      } };
    } else {
      const worker = outgoing.measurement!;
      const source = worker.source;
      worker.source = commit => {
        handingOff = true;
        return source(commit);
      };
    }
    assert.equal(await cycle(outgoing), "restart");
    const saved = readState(repo.layout.state);
    assert.equal(saved.measurement, undefined);
    assert.equal(units.specs.length, 0);
    assert.deepEqual(saved.core.confirmation, { commit: target, reason: "flaky" });
    assert.equal(saved.wide.postponed_for_verified, first);

    const restarted = measuredInline(harness(repo, gate, { ...options, units }), target);
    assert.equal(await cycle(restarted), "core");
    assert.equal(saved.wide.postponed_by_confirmation, undefined);
    assert.equal(verified(repo), target);
    assert.equal(await cycle(restarted), "wide");
    assert.deepEqual(gate.measured.slice(-2).map(row => [row.label, row.commit]), [["core", target], ["wide", target]]);
  });
});

test("a confirmation held during preparation saves the owed wide turn with its outcome", async t => {
  const { repo, gate, first, target, options } = await nightlyCoreSearch(t, "flaky");
  const fx = harness(repo, gate, options);
  const stepList = fx.gate.steps;
  fx.gate = { ...fx.gate, steps: commit => commit === target ? { all: [], wide: [] } : stepList(commit) };
  assert.equal(await cycle(fx), "core");
  const saved = readState(repo.layout.state);
  assert.equal(saved.measurement, undefined);
  assert.equal(saved.core.last_run?.verdict, "held");
  assert.equal(saved.core.confirmation, undefined);
  assert.equal(saved.wide.postponed_for_verified, first);
  assert.equal(saved.wide.postponed_by_confirmation, true);
  assert.equal(await cycle(harness(repo, gate, options)), "wide");
  assert.equal(gate.measured.at(-1)?.commit, first);
  assert.equal(verified(repo), first);
});

test("a restarted controller adopts the in-flight nightly core confirmation once", async t => {
  const { repo, gate, first, target, options } = await nightlyCoreSearch(t, "flaky");
  const units = stubUnits();
  const waiting = cycle(detached(harness(repo, gate, { ...options, units }), first));
  await waitFor("the confirmation unit to start", () => units.running(TEST_MEASUREMENT));
  const saved = readState(repo.layout.state);
  const active = saved.measurement!;
  assert.equal(active.owner, "core");
  assert.equal(active.request.commit, target);
  assert.equal(saved.wide.postponed_for_verified, first);
  assert.equal(saved.wide.postponed_by_confirmation, true);
  const restarted = detached(harness(repo, gate, { ...options, units }), first);
  assert.equal(await cycle(restarted), "idle");
  assert.equal(verified(repo), first);
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, first, gate));
  assert.equal(await cycle(restarted), "core");
  assert.equal(verified(repo), target);
  assert.equal(readState(repo.layout.state).core.confirmation, undefined);
  assert.equal(readState(repo.layout.state).wide.postponed_by_confirmation, undefined);
  assert.equal(units.specs.length, 1);
  assert.equal(await cycle(harness(repo, gate, options)), "wide");
  assert.equal(gate.measured.at(-1)?.commit, target);
  void waiting;
});

test("a red core confirmation gives nightly wide its turn after a green probe at moving main", async t => {
  for (const waiting of [false, true]) await t.test(waiting ? "waiting for the nightly deadline" : "already eligible", async t => {
    const deadlinePassed = new Date(2026, 10, 6, 5, 1);
    let now = waiting ? new Date(2026, 10, 6, 4, 59) : deadlinePassed;
    const { repo, gate, first, target, options } = await nightlyCoreSearch(t, "red again", now);
    const before = readState(repo.layout.state);
    assert.equal(before.wide.postponed_for_verified, waiting ? undefined : first);
    if (waiting) assert.equal(before.wide.waiting, options.memoryWaiter());

    const run = gate.run;
    let latest = "";
    gate.run = (commit, steps, label, ...rest) => {
      const result = run(commit, steps, label, ...rest);
      if (commit === target && label === "core") {
        assert.equal(result.verdict, "red");
        latest = repo.commit({ "a.txt": "new main" }, "fix benches during the full confirmation");
        now = deadlinePassed;
      }
      return result;
    };
    const confirming = harness(repo, gate, options);
    confirming.now = () => now;
    assert.equal(await cycle(confirming), "core");
    assert.ok(latest);
    assert.equal(verified(repo), first);
    const saved = readState(repo.layout.state);
    assert.equal(saved.core.confirmation_attempted, target);
    assert.ok(saved.core.last_run?.search?.result.includes(`benches fixed forward at ${latest.slice(0, 12)}`));
    assert.deepEqual(saved.wide.last_run, before.wide.last_run);

    const restarted = harness(repo, gate, { ...options, now });
    assert.equal(await cycle(restarted), "wide");
    assert.equal(saved.wide.postponed_for_verified, first);
    assert.equal(gate.measured.at(-1)?.commit, first);
    assert.ok(restarted.lines.some(line => line.includes("nightly wide idle deadline passed")));
    assert.equal(verified(repo), first);
    assert.equal(await cycle(restarted), "core");
    assert.equal(gate.measured.at(-1)?.commit, latest);
    assert.equal(verified(repo), latest);
  });
});

test("a later core confirmation leaves wide its reserved turn when the nightly deadline passes", async t => {
  for (const mode of ["core ends after the deadline", "core ends before the deadline", "wide holds at the deadline"] as const) await t.test(mode, async t => {
    let now = new Date(2026, 10, 6, 4, 45);
    const { repo, gate, first, target, options } = await nightlyCoreSearch(t, "red again", now);
    const deadline = new Date(2026, 10, 6, 5, 0);
    const deadlinePassed = new Date(2026, 10, 6, 5, 1);
    const beforeDeadline = mode !== "core ends after the deadline";
    const ordinaryEnd = beforeDeadline ? new Date(2026, 10, 6, 4, 55) : deadlinePassed;
    const run = gate.run;
    let latest = "";
    gate.run = (commit, steps, label, ...rest) => {
      const observed = run(commit, steps, label, ...rest);
      if (label !== "core" || observed.verdict === "interrupted") return observed;
      if (commit === target) {
        assert.equal(observed.verdict, "red");
        latest = repo.commit({ "a.txt": "new main" }, "main moves during the first confirmation");
        now = new Date(2026, 10, 6, 4, 50);
      } else if (commit === latest && now < ordinaryEnd) {
        now = ordinaryEnd;
        return { ...observed, verdict: "red", steps: { ...observed.steps, benches: "FAIL" } };
      } else if (commit === latest && now < deadline) {
        now = deadlinePassed;
      }
      return observed;
    };
    const fx = harness(repo, gate, options);
    fx.now = () => now;
    assert.equal(await cycle(fx), "core");
    assert.ok(latest);
    const afterFirst = readState(repo.layout.state);
    assert.equal(afterFirst.wide.waiting, options.memoryWaiter());
    assert.equal(afterFirst.wide.postponed_for_verified, first);
    assert.equal(afterFirst.core.confirmation, undefined);
    assert.ok(afterFirst.core.last_run?.search?.result.includes(`benches fixed forward at ${latest.slice(0, 12)}`));

    // Wide still waits at 04:50, so the ordinary core at the newer main can run.
    assert.equal(await cycle(fx), "core");
    const beforeWide = readState(repo.layout.state);
    const confirmation = { commit: latest, reason: "flaky" };
    assert.deepEqual(beforeWide.core.confirmation, confirmation);
    assert.equal(verified(repo), first);

    const restarted = harness(repo, gate, { ...options, now });
    restarted.now = () => now;
    if (beforeDeadline) {
      const measurements = gate.measured.length;
      assert.equal(await cycle(restarted), "idle");
      assert.equal(gate.measured.length, measurements);
      assert.deepEqual(readState(repo.layout.state).core.confirmation, confirmation);
      now = deadline;
    }
    if (mode === "wide holds at the deadline") {
      const stepList = restarted.gate.steps;
      restarted.gate = { ...restarted.gate, steps: commit => commit === first ? { all: [], wide: [] } : stepList(commit) };
    }
    assert.equal(await cycle(restarted), "wide");
    assert.equal(beforeWide.wide.postponed_by_confirmation, true);
    assert.ok(restarted.lines.some(line => line.includes("nightly wide idle deadline passed")));
    const afterWide = readState(repo.layout.state);
    assert.equal(afterWide.wide.last_run?.commit, first);
    assert.equal(afterWide.wide.last_run?.at, now.toISOString());
    assert.equal(afterWide.wide.last_run?.verdict, mode === "wide holds at the deadline" ? "held" : "green");
    assert.deepEqual(afterWide.core.confirmation, confirmation);
    assert.equal(afterWide.wide.postponed_for_verified, undefined);
    assert.equal(afterWide.wide.postponed_by_confirmation, undefined);
    assert.equal(await cycle(restarted), "core");
    assert.equal(verified(repo), latest);
  });
});

test("nightly core confirmation requires a completed green probe covering the original failures", async t => {
  for (const mode of ["whole benches", "filtered red", "narrowed tooling", "all failed tooling files"] as const) await t.test(mode, async t => {
    const repo = repository(t), now = new Date(2026, 10, 6, 5, 1);
    const tooling = mode === "narrowed tooling" || mode === "all failed tooling files";
    const step = tooling ? "tooling" : "benches";
    const mayConfirm = mode === "whole benches" || mode === "all failed tooling files";
    const gate = fakeGate(repo, { all: ["build", step, "integrity"], wide: ["integrity"] });
    const memoryWaiter = () => "fixture agent waits";
    const options = { now, memoryWaiter };
    const fx = harness(repo, gate, options);
    const first = repo.commit({ "a.txt": "verified", ...(tooling ? testFiles : {}) }, "verified");
    assert.equal(await cycle(fx), "core");

    const firstFailure = ["runtime", "first"] as const;
    const standing = repo.commit({ "a.txt": "first failure" }, "standing culprit for the first failure");
    const logPath = tooling ? "LOG/tooling-raw" : "LOG/benches";
    const log = tooling ? toolingRaw(["a", "b"]) : failureIdentityFrame("benches", [firstFailure, ["runtime", "second"]]);
    const red = repo.commit({ [`RED/${step}`]: "broken", [logPath]: log }, "reports both failures");
    const state = oweNightlyWide(repo, first);
    if (mode !== "all failed tooling files") state.culprits.push({ commit: standing, part: "core", steps: [step], run: "seed",
      found_at: now.toISOString(), found_on: standing, revert: null, failures: { [step]: tooling ? files("a") : [JSON.stringify(firstFailure)] } });
    writeState(repo.layout.state, state);
    fx.landedTimes = () => new Map([[standing, new Date(now.getTime() - 3 * 3_600_000).toISOString()]]);

    let latest = "";
    const run = gate.run;
    gate.run = (commit, steps, label, ...rest) => {
      const observed = run(commit, steps, label, ...rest);
      if (commit === red && label === "core") {
        latest = repo.commit(mode === "filtered red" ? { "LOG/benches": failureIdentityFrame("benches", [firstFailure]) }
          : { [`RED/${step}`]: null }, "the additional failure no longer reproduces");
      }
      return observed;
    };
    assert.equal(await cycle(fx), "core");
    assert.equal(verified(repo), first);
    const saved = readState(repo.layout.state);
    assert.equal(saved.wide.postponed_for_verified, first);
    assert.ok(saved.core.last_run?.search?.result.includes(`${step} fixed forward at ${latest.slice(0, 12)}`));
    assert.deepEqual(gate.measured.at(-1), { label: "core-probe", commit: latest, steps: [step], rank: "culprit-search",
      ...(tooling ? { tooling: mode === "narrowed tooling" ? files("b") : files("a", "b") } : {}) });

    const restarted = harness(repo, gate, { ...options, landedTimes: fx.landedTimes });
    assert.equal(await cycle(restarted), mayConfirm ? "core" : "wide");
    assert.deepEqual(saved.core.confirmation, mayConfirm ? { commit: latest, reason: "fixed-forward" } : undefined);
    assert.equal(verified(repo), mayConfirm ? latest : first);
    if (mayConfirm) assert.equal(await cycle(restarted), "wide");
    assert.equal(gate.measured.at(-1)?.commit, mayConfirm ? latest : first);
  });
});

test("three red stale cores with moving main give the owed wide its turn after the first, across restart", async t => {
  const repo = repository(t), gate = fakeGate(repo), now = new Date(2026, 10, 6, 12);
  const first = repo.commit({"a.txt": "verified"}, "verified");
  const fx = harness(repo, gate, {now, idle: true});
  assert.equal(await cycle(fx), "core");
  const bad = repo.commit({"RED/typescript-c": "red"}, "red core");
  fx.landedTimes = () => new Map([[bad, new Date(now.getTime() - 10_800_000).toISOString()]]);
  assert.equal(await cycle(fx), "core");
  assert.equal(readState(repo.layout.state).core.last_run?.verdict, "red");
  assert.equal(readState(repo.layout.state).wide.postponed_for_verified, first);
  assert.ok(gate.measured.some(row => row.label === "core-probe" && row.rank === "culprit-search"));
  repo.commit({"a.txt": "second red main"}, "second red main");
  const restarted = harness(repo, gate, {now, idle: true, landedTimes: fx.landedTimes});
  assert.equal(await cycle(restarted), "wide", "persisted displacement prevents another core taking this slot");
  assert.equal(gate.measured.at(-1)!.commit, first);
  assert.equal(readState(repo.layout.state).wide.postponed_for_verified, undefined);
  assert.equal(await cycle(restarted), "core");
  repo.commit({"a.txt": "third red main"}, "third red main");
  assert.equal(await cycle(restarted), "core");
  assert.deepEqual(gate.measured.filter(row => row.label === "core" || row.label === "wide").map(row => row.label),
    ["core", "core", "wide", "core", "core"]);
  assert.equal(verified(repo), first);
});

test("restart ignores a displacement for an older verified and runs wide on the new verified", async t => {
  const repo = repository(t), gate = fakeGate(repo), now = new Date(2026, 10, 6, 12);
  const first = repo.commit({"a.txt": "verified"}, "verified");
  const fx = harness(repo, gate, {now, idle: true});
  assert.equal(await cycle(fx), "core");
  const next = repo.commit({"a.txt": "new verified"}, "new verified");
  repo.git.run(["update-ref", "refs/heads/verified", next]);
  const state = readState(repo.layout.state);
  state.wide.postponed_for_verified = first;
  state.wide.postponed_by_confirmation = true;
  writeState(repo.layout.state, state);
  const run = gate.run;
  gate.run = (...args) => {
    const { wide } = readState(repo.layout.state);
    assert.equal(wide.postponed_for_verified, undefined);
    assert.equal(wide.postponed_by_confirmation, undefined);
    return run(...args);
  };
  assert.equal(await cycle(harness(repo, gate, {now, idle: true})), "wide");
  assert.equal(gate.measured.at(-1)!.commit, next);
});

test("a stale core already tried or held inside its retry interval leaves wide first", async t => {
  for (const verdict of ["red", "held"] as const) {
    const repo = repository(t), gate = fakeGate(repo), now = new Date(2026, 10, 6, 12);
    const first = repo.commit({"a.txt": "verified"}, "verified");
    repo.git.run(["update-ref", "refs/heads/verified", first]);
    const candidate = repo.commit({"a.txt": "main"}, "main");
    const state = readState(repo.layout.state);
    state.core.last_run = {commit: candidate, at: now.toISOString(), run: "previous core", verdict, failed: []};
    writeState(repo.layout.state, state);
    const fx = harness(repo, gate, {now, idle: true, landedTimes: () => new Map([[candidate, new Date(now.getTime() - 10_800_000).toISOString()]])});
    assert.equal(await cycle(fx), "wide");
  }
});

test("an in-flight wide finishes when main becomes stale before the next core", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  let now = new Date(2026, 10, 6, 12), candidate = "";
  const first = repo.commit({"a.txt": "verified"}, "verified");
  const fx = harness(repo, gate, {idle: true});
  fx.now = () => now;
  assert.equal(await cycle(fx), "core");
  const run = gate.run;
  gate.run = (...args) => {
    if (args[2] === "wide") {
      candidate = repo.commit({"a.txt": "new main"}, "main arrives during wide");
      const landed = now.toISOString();
      fx.landedTimes = () => new Map([[candidate, landed]]);
      now = new Date(now.getTime() + 10_800_000);
      assert.equal(readState(repo.layout.state).now?.doing, "wide");
    }
    return run(...args);
  };
  assert.equal(await cycle(fx), "wide");
  assert.equal(readState(repo.layout.state).wide.last_run?.commit, first);
  assert.equal(readState(repo.layout.state).wide.last_run?.verdict, "green");
  assert.equal(await cycle(fx), "core");
  assert.equal(gate.measured.at(-1)!.commit, candidate);
  assert.equal(gate.measured.at(-1)!.rank, "culprit-search");
});

test("a green stale-verified catch-up returns the next fresh core and wide to full-check rank", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  const first = commitAt(repo, "2026-01-01T00:00:00Z", "old verified");
  repo.git.run(["update-ref", "refs/heads/verified", first]);
  const catchup = commitAt(repo, "2026-11-06T09:00:00Z", "catch up");
  const landed = new Map([[catchup, "2026-11-06T09:00:00Z"]]);
  const fx = harness(repo, gate, {now: new Date("2026-11-06T12:00:00Z"), landedTimes: () => landed});
  assert.equal(await cycle(fx), "core");
  assert.equal(repo.git.commit("refs/heads/verified"), catchup);
  const fresh = commitAt(repo, "2026-11-06T11:59:00Z", "fresh main");
  landed.set(fresh, "2026-11-06T11:59:00Z");
  assert.equal(await cycle(fx), "core");
  assert.equal(repo.git.commit("refs/heads/verified"), fresh);
  fx.memoryWaiter = () => null;
  assert.equal(await cycle(fx), "wide");
  assert.deepEqual(gate.measured.map(row => [row.label, row.rank]), [["core", "culprit-search"], ["core", "full-check"], ["wide", "full-check"]]);
});

test("fresh work after a quiet spell, current, absent and non-ancestor verified keep full-check rank", async t => {
  for (const mode of ["fresh", "current", "absent", "unrelated"] as const) {
    const repo = repository(t), gate = fakeGate(repo);
    const first = commitAt(repo, "2026-01-01T00:00:00Z", "old history");
    const candidate = commitAt(repo, mode === "fresh" ? "2026-11-06T11:59:00Z" : "2026-11-06T09:00:00Z", "candidate");
    if (mode !== "absent") {
      const verified = mode === "current" ? candidate : mode === "unrelated"
        ? repo.git.run(["commit-tree", `${first}^{tree}`, "-m", "unrelated verified"]) : first;
      repo.git.run(["update-ref", "refs/heads/verified", verified]);
    }
    const fx = harness(repo, gate, {now: new Date("2026-11-06T12:00:00Z"),
      landedTimes: () => new Map([[candidate, "2026-11-06T11:59:00Z"]])});
    assert.equal(await cycle(fx), "core");
    assert.equal(gate.measured.at(-1)?.rank, "full-check", mode);
    assert.ok(!fx.lines.some(line => line.includes("takes culprit-search rank")), mode);
  }
});

test("a branch committed three hours ago but landing now keeps full-check rank", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  const first = commitAt(repo, "2026-01-01T00:00:00Z", "old verified");
  repo.git.run(["update-ref", "refs/heads/verified", first]);
  const candidate = commitAt(repo, "2026-11-06T09:00:00Z", "old branch landing now");
  const fx = harness(repo, gate, {now: new Date("2026-11-06T12:00:00Z"),
    landedTimes: () => new Map([[candidate, "2026-11-06T12:00:00Z"]])});
  assert.equal(await cycle(fx), "core");
  assert.equal(gate.measured.at(-1)?.rank, "full-check");
  assert.ok(!fx.lines.some(line => line.includes("takes culprit-search rank")));
});

test("missing or invalid landing evidence is named and retains full-check rank", async t => {
  for (const landedAt of [undefined, "not a landing time"]) {
    const repo = repository(t), gate = fakeGate(repo);
    const first = commitAt(repo, "2026-01-01T00:00:00Z", "old verified");
    repo.git.run(["update-ref", "refs/heads/verified", first]);
    const candidate = commitAt(repo, "2026-11-06T09:00:00Z", "old branch without landing evidence");
    const fx = harness(repo, gate, {now: new Date("2026-11-06T12:00:00Z"),
      landedTimes: () => landedAt === undefined ? new Map() : new Map([[candidate, landedAt]])});
    assert.equal(await cycle(fx), "core");
    assert.equal(gate.measured.at(-1)?.rank, "full-check");
    const why = landedAt === undefined ? "no landing record" : "invalid landing time";
    assert.ok(fx.lines.some(line => line.includes(why) && line.includes(candidate)));
  }
});

test('disk-full core results hold without a culprit and retry normally after owned room returns',async t=>{
  const repo=repository(t),commit=repo.commit({'a.txt':'unchanged product'},'records only'),gate=fakeGate(repo),now=new Date('2026-11-06T12:00:00Z');
  let freeBytes=39*2**30;
  const host=suppliedHost({disk:()=>({freeBytes,freeInodes:100,mount:"/"})});
  const capacity=new DiskCapacity({env:{[DISK_CAPACITY]:join(repo.root,'disk-capacity.json')},host,pool:null});
  const ordinary=gate.run.bind(gate);
  gate.steps=()=>({all:['tests','dex'],wide:[]});
  gate.run=(...args)=>{
    const measurement=ordinary(...args);
    assert(measurement.verdict !== "interrupted");
    // A step that met a full disk: its own error was ENOSPC.
    if(capacity.reading(join(repo.root,'target')).admitted)return measurement;
    {
      const error=new DiskFullError(Object.assign(Error('ENOSPC: no space left on device, write'),{code:'ENOSPC'}));
      const steps=args[1].map(name=>{
        const file=join(measurement.run,name+'.instrument.json');
        publishToolingFailure(error,{NTS_GATE_STEP:name,NTS_GATE_STEP_ATTEMPT:'core',NTS_GATE_STEP_RESULT:file});
        return {name,verdict:'INSTRUMENT',reason:error.message,instrument:readStepInstrument(file,name,'core')};
      });
      durableRecord(join(measurement.run,'summary.json'),{identities:{commit:args[0]},environment:{canonical:true},steps});
      return readMeasuredRun(measurement.run,args[0],args[1],{status:1,signal:null});
    }
  };
  const fx=harness(repo,gate,{now});await cycle(fx);
  const held=readState(repo.layout.state);
  assert.equal(held.core.last_run?.verdict,'held');assert.deepEqual(held.culprits,[]);assert.deepEqual(fx.submitted,[]);assert.deepEqual(fx.told,[]);
  assert.ok(fx.lines.some(line=>line.includes('disk full (ENOSPC)')));assert.ok(!fx.lines.some(line=>line.includes('culprit search')));
  freeBytes=100*2**30;now.setMinutes(now.getMinutes()+31);
  await cycle(fx);
  assert.equal(readState(repo.layout.state).core.last_run?.verdict,'green');assert.equal(repo.git.commit('refs/heads/verified'),commit);
  assert.deepEqual(gate.measured.map(row=>row.label),['core','core']);assert.deepEqual(fx.submitted,[]);
});

test("a gate report failure holds the core and supplies no cached probe verdict", async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["rustfmt"], wide: [] });
  const verified = repo.commit({ "a.txt": "verified" }, "verified");
  repo.git.run(["update-ref", "refs/heads/verified", verified]);
  const commit = repo.commit({ "a.txt": "candidate" }, "candidate");
  const interrupted = "gate report: could not write summary.tsv: ENOSPC: no space left on device";
  const reason = `the run was interrupted: ${interrupted}`;
  const ordinary = gate.run.bind(gate);
  gate.run = (...args) => {
    const { run } = ordinary(...args);
    durableRecord(join(run, "summary.json"), { verdict: "red", interrupted,
      identities: { commit: args[0] }, environment: { canonical: true }, steps: args[1].map(name => ({ name, verdict: "PASS" })) });
    return readMeasuredRun(run, args[0], args[1], { status: 1, signal: null });
  };
  const fx = measuredInline(harness(repo, gate), commit);
  assert.equal(await cycle(fx), "core");
  const state = readState(repo.layout.state);
  assert.equal(state.core.last_run?.verdict, "held");
  assert.equal(state.core.last_run?.reason, reason);
  assert.equal(repo.git.commit("refs/heads/verified"), verified);
  assert.equal(state.searching, undefined);
  const result = await probe(fx, state, "core").measure(commit, [], ["rustfmt"], false);
  assert.equal(result.verdict, "held");
  assert.equal(result.reason, reason);
  assert.deepEqual(state.probes, []);
});

/**
 * The part's records unit ends, having done what its command line says: the
 * records job its tree's own code runs (service.ts --record), with the
 * harness's recorder in place of record-pending.ts.
 */
function recordIn(fx: Harness, part: Part = "core"): void {
  fx.units.finish(recordsUnitName(part), spec => {
    const job = parseOptions(spec.command.slice(2)).record;
    assert.ok(job, spec.command.join(" "));
    recordJob(spec.cwd, job, fx.recorder, fx.now);
  });
}

/**
 * Harnesses that stand for one machine at different times, as controllers
 * that restart find it: one landing queue, one set of units, one nts-bench.
 */
function machine(repo: Repository, gate: FakeGate, shared: { bench?: Bench; publisher?: Publisher } = {}): (now: Date, options?: { bench?: Bench; schedule?: Effects["schedule"] }) => Harness {
  const units = stubUnits(), queue = stubQueue();
  return (now, options = {}) => harness(repo, gate, { now, units, queue, idle: true, schedule: options.schedule, bench: options.bench ?? shared.bench, publisher: shared.publisher });
}

/**
 * The benchmarks unit ends, having done what its command line says: the
 * measurement its tree's own code runs (service.ts --benchmarks), with the
 * harness's nts-bench.
 */
function measureIn(fx: Harness): void {
  fx.units.finish(BENCH_UNIT, spec => {
    const job = parseOptions(spec.command.slice(2)).benchmarks;
    assert.ok(job, spec.command.join(" "));
    measureJob(spec.cwd, job, fx.bench);
    const { at: _at, version: _version, ...result } = readOutcome(job.outcome)!;
    writeOutcome(job.outcome, result, fx.now());
  });
}

/** Recover the exact persisted state at a simulated process death, even if JS unwinds a finally block. */
async function controllerSaves(t: TestContext, fx: Harness, stopAfter?: number | ((saved: State, previous?: State) => boolean)): Promise<State[]> {
  const saves: State[] = [], stopped = Error("controller stopped after a state save");
  if (stopAfter === undefined) {
    t.after(() => assert.equal(fs.renameSync, originalRenameSync, "the checkpoint and filesystem fixture restore renameSync"));
  }
  let checkpoint: string | undefined;
  const rename = fs.renameSync;
  fs.renameSync = (from, to) => {
    rename(from, to);
    if (to !== fx.layout.state || checkpoint !== undefined) return;
    const previous = saves.at(-1), saved = readState(fx.layout.state);
    saves.push(saved);
    if (typeof stopAfter === "function" ? stopAfter(saved, previous) : saves.length === stopAfter) {
      checkpoint = readFileSync(fx.layout.state, "utf8");
      throw stopped;
    }
  };
  syncBuiltinESMExports();
  try { await cycle(fx); }
  catch (error) { if (error !== stopped) throw error; }
  finally {
    fs.renameSync = rename;
    syncBuiltinESMExports();
  }
  if (stopAfter !== undefined) {
    if (typeof stopAfter === "number") assert.equal(saves.length, stopAfter, "the interruption reached the selected state save");
    assert.ok(checkpoint, "the state writer reached the rename hook");
    writeFileSync(fx.layout.state, checkpoint);
  }
  return saves;
}

/** The part's records unit ends, and the next cycle applies what it recorded on main and submits it. */
async function recordAndApply(fx: Harness, part: Part = "core"): Promise<void> {
  recordIn(fx, part);
  assert.equal(await cycle(fx), "records", fx.lines.join("\n"));
}

const remoteVerified = (repo: Repository) => repo.git.run(["ls-remote", "origin", "refs/heads/verified"]).split("\t")[0] || null;
const verified = (repo: Repository) => repo.git.commit("refs/heads/verified");

test("controller housekeeping leaves aged run folders to the hourly cleanup", async t => {
  const repo = repository(t), commit = repo.commit({"a.txt":"1\n"},"first");
  const fx = harness(repo, fakeGate(repo));
  const run = join(repo.layout.runs,"aged-run");
  mkdirSync(run,{recursive:true});
  const log=join(run,"run.log");
  writeFileSync(log,"old\n");
  const old = new Date(fx.now().getTime()-4*86_400_000);
  utimesSync(log,old,old);utimesSync(run,old,old);
  assert.equal(await cycle(fx),"core");
  assert.equal(readFileSync(log,"utf8"),"old\n");
  assert.equal(verified(repo),commit);
});

test('benchmark ownership blocks wide work beyond the nightly idle deadline and releases it on completion',async t=>{
  for(const recorded of [false,true]){
    const repo=repository(t),first=repo.commit({'a.txt':'first'},'first'),gate=fakeGate(repo);
    const now=new Date('2026-11-06T12:00:00Z'),fx=harness(repo,gate,{now,idle:true});await cycle(fx);
    const state=readState(repo.layout.state);state.wide.since='2026-11-05T00:00:00Z';state.nightly=new Date(2026,10,5,4).toISOString(); // The preceding slot was answered; this control has no skipped benchmark night.
    const unit=recorded?'fixture-retained-bench':BENCH_UNIT;
    assert.equal(fx.units.start({name:unit,cwd:repo.root,command:['fixture benchmark'],log:join(repo.root,'bench.log')}),null);
    if(recorded)state.benchmarks_due={since:'2026-11-05T00:00:00Z',until:'2026-11-07T03:00:00Z',measuring:{commit:first,run:join(repo.root,'measuring'),at:now.toISOString(),job:{unit,outcome:join(repo.root,'bench.outcome.json'),at:now.toISOString(),starts:1}}};
    writeState(repo.layout.state,state);const before=gate.measured.length;
    assert.equal(await cycle(fx),'idle');assert.equal(gate.measured.length,before);
    assert.ok(readState(repo.layout.state).wide.waiting?.includes(unit));assert.equal(readState(repo.layout.state).core.waiting,undefined);
    fx.units.stop(unit);const released=readState(repo.layout.state);delete released.benchmarks_due;writeState(repo.layout.state,released);
    assert.equal(await cycle(fx),'wide');assert.ok(gate.measured.length>before);
  }
});

test('core and its probes continue while benchmarks hold wide work',async t=>{
  for(const route of ['core','probe'] as const){
    const repo=repository(t),gate=fakeGate(repo),fx=harness(repo,gate,{now:new Date('2026-11-06T12:00:00Z'),idle:true});
    repo.commit({'a.txt':'first'},'first');await cycle(fx);const latest=repo.commit({'a.txt':'new'},'new main');
    const state=readState(repo.layout.state);state.wide.since='2026-11-05T00:00:00Z';state.nightly='2026-11-05T00:00:00Z';
    if(route==='probe')state.core.last_run={commit:latest,run:'',verdict:'red',at:'2026-11-06T10:00:00Z',failed:['tests'],search:{result:'held control',at:'2026-11-06T10:00:00Z'}};
    writeState(repo.layout.state,state);
    assert.equal(fx.units.start({name:BENCH_UNIT,cwd:repo.root,command:['fixture benchmark'],log:join(repo.root,'bench.log')}),null);
    const before=gate.measured.length;assert.equal(await cycle(fx),'core');
    assert.ok(gate.measured.slice(before).some(row=>row.commit===latest&&row.label===(route==='core'?'core':'core-probe')));
    assert.ok(!gate.measured.slice(before).some(row=>row.label.startsWith('wide')));assert.ok(fx.units.running(BENCH_UNIT));
  }
});

test('an existing wide culprit retry waits for benchmarks and resumes after they leave',async t=>{
  const repo=repository(t),gate=fakeGate(repo),now=new Date('2026-11-06T12:00:00Z'),fx=harness(repo,gate,{now});
  const first=repo.commit({'a.txt':'first'},'first');await cycle(fx);
  const second=repo.commit({'a.txt':'second'},'second');await cycle(fx);
  const state=readState(repo.layout.state);
  state.wide.last_green={commit:first,run:'old-green',verdict:'green',at:now.toISOString(),failed:[]};
  state.wide.last_run={commit:second,run:'old-red',verdict:'red',at:now.toISOString(),failed:['integrity'],search:{result:'held control',at:'2026-11-06T10:00:00Z'}};
  writeState(repo.layout.state,state);
  assert.equal(fx.units.start({name:BENCH_UNIT,cwd:repo.root,command:['fixture benchmark'],log:join(repo.root,'bench.log')}),null);
  const before=gate.measured.length;assert.equal(await cycle(fx),'idle');assert.equal(gate.measured.length,before);
  fx.units.stop(BENCH_UNIT);assert.equal(await cycle(fx),'wide');
  assert.ok(gate.measured.slice(before).some(row=>row.label==='wide-probe'));
  assert.ok(gate.measured.slice(before).every(row=>row.label!=='wide-probe'||row.rank==='culprit-search'),'a wide search probes at the culprit search\'s rank too');
});

test('an unreadable benchmark unit refuses measurement by name',async t=>{
  const repo=repository(t),gate=fakeGate(repo);repo.commit({'a.txt':'first'},'first');
  const fx=harness(repo,gate,{idle:true}),running=fx.units.running;
  fx.units.running=name=>{if(name===BENCH_UNIT)throw Error('supplied manager failure');return running(name);};
  await assert.rejects(cycle(fx),error=>error instanceof ToolingInstrumentError&&error.kind==='tooling-setup'&&error.message.includes('cannot observe nightly benchmark unit')&&error.message.includes('supplied manager failure'));
  assert.equal(gate.measured.length,0);
});

test('completed records are applied while a benchmark unit is active',async t=>{
  const repo=repository(t),gate=fakeGate(repo),fx=harness(repo,gate,{recorder:newCase()});
  repo.commit(NEW_CASE,'new case');await cycle(fx);
  assert.equal(fx.units.start({name:BENCH_UNIT,cwd:repo.root,command:['fixture benchmark'],log:join(repo.root,'bench.log')}),null);
  const measured=gate.measured.length;recordIn(fx);
  assert.equal(await cycle(fx),'records');assert.equal(gate.measured.length,measured);
  assert.ok(readState(repo.layout.state).core.records?.submitted);
});

test("the core runs on the newest main, and verified moves and is pushed on green only", async t => {
  const repo = repository(t);
  const first = repo.commit({ "a.txt": "1\n" }, "first");
  const gate = fakeGate(repo);
  const fx = harness(repo, gate);

  assert.equal(await cycle(fx), "core");
  assert.deepEqual(gate.measured.map(m => m.commit), [first]);
  assert.deepEqual(gate.measured[0]!.steps, ["build", "tests", "typescript-c"], "the core is every step but the wide ones");
  assert.equal(verified(repo), first);
  assert.equal(remoteVerified(repo), first);

  repo.commit({ "a.txt": "2\n" }, "second");
  const third = repo.commit({ "a.txt": "3\n" }, "third");
  assert.equal(await cycle(fx), "core");
  assert.equal(gate.measured.at(-1)!.commit, third, "the newest main, not every commit");
  assert.equal(verified(repo), third);
  assert.equal(remoteVerified(repo), third);

  // Nothing new on main: no run, and the count is its own timer's.
  assert.equal(await cycle(fx), "idle");
  assert.equal(gate.measured.length, 2);

  // A step that could not finish holds: verified stays.
  const held = repo.commit({ "HELD/tests": "" }, "held");
  assert.equal(await cycle(fx), "core");
  assert.equal(readState(repo.layout.state).core.last_run?.verdict, "held");
  assert.equal(verified(repo), third);

  // A red run moves nothing either.
  repo.commit({ "HELD/tests": null, "RED/typescript-c": "" }, "red");
  await cycle(fx);
  assert.equal(verified(repo), third);
  assert.equal(remoteVerified(repo), third);
  assert.ok(gate.measured.some(m => m.commit === held));
});

/** After a green commit: a -> b (breaks typescript-c) -> c -> d. */
const redHistoryParent = (repo: Repository, commit: string) => repo.git.run(["rev-parse", `${commit}^`]);

for (const mode of ["partial ceiling", "partial ceiling at tip", "named partial coverage", "fixture-path prefix order", "named failures", "aimed named failures",
  "unreadable parent", "parent over ceiling", "unmapped step", "changed shard at tip"] as const) {
  test(`a core records culprit uses its proof rows for ${mode}`, async t => {
    const repo = diskRepository(t);
    const aimed = mode === "aimed named failures";
    const coverage = mode === "named partial coverage";
    const named = aimed || coverage || mode === "named failures";
    const branches = aimed ? ["llvm"] : ["llvm", "llvm-rc", "jvm"];
    const gate = fakeGate(repo, { all: branches, wide: [] });
    const [firstFixture, secondFixture] = mode === "fixture-path prefix order"
      ? ["a-bound-function", "a-bound-function-evaluates-its-declared-argument"]
      : ["normalize-canonical", "normalize-forms"];
    const [canonical, forms, other] = [firstFixture, secondFixture, "a-namespace-ambient"].map(
      name => `results/oracle-counts/tests/programs/${name}.json`) as [string, string, string];
    const memory = "results/memory-census/array-copying-methods.json";
    const arrays = "results/oracle-counts/tests/programs/arrays.json";
    const standingRow = ["disagrees", "tests/programs/arrays", "llvm"] as const;
    const shown = (commit: string, path: string) => repo.git.try(["show", `${commit}:${path}`]);
    const run = gate.run.bind(gate);
    gate.run = (...args) => {
      const observed = run(...args);
      assert(observed.verdict !== "interrupted");
      const [commit, steps] = args;
      const newlyPartial = [
        ...(shown(commit, canonical).status === 0 ? [firstFixture] : []),
        ...(!aimed && /^updated\n/.test(shown(commit, forms).stdout) ? [secondFixture] : []),
      ];
      const partial = ["existing-partial", ...newlyPartial];
      for (const step of steps) {
        const failures: FailureRow[] = coverage
          ? newlyPartial.filter(name => name === secondFixture)
            .map(name => ["partial-coverage", `tests/programs/${name}`, step === "llvm-rc" ? "llvm" : step, "runtime_declined", "8"] as const)
          : newlyPartial.map(name => ["disagrees", `tests/programs/${name}`, step] as const);
        if (aimed && shown(commit, arrays).status === 0) failures.push(standingRow);
        const red = named ? failures.length > 0 : partial.length > 2;
        const detail = `  ${partial.length} compared only part of their cases:\n` +
          partial.map(name => `    ${name}  7 runtime declines, 51 of 58 compared\n`).join("");
        const log = step === "jvm" && mode === "unmapped step" ? "no fixture evidence\n"
          : red && named ? detail + failureIdentityFrame(step, failures)
          : red ? detail + `  ^ ${partial.length} example(s) compared only part of their cases, ceiling is 2\n`
          : mode === "unreadable parent" ? "  2 compared only part of their cases:\n"
          : mode === "parent over ceiling" ? "  3 compared only part of their cases:\n    a  partial\n    b  partial\n    c  partial\n"
          : detail;
        writeFileSync(join(observed.run, `${step}.log`), log);
        observed.steps[step] = red ? "FAIL" : "PASS";
        if (red) observed.reasons[step] = "exit 1";
      }
      return { ...observed, verdict: verdictOf(observed.steps), failures: readFailureIdentities(observed.run, steps) };
    };
    const { queue, landing, submitted } = culpritQueueFixture(repo, () => new Date("2026-11-06T12:00:00Z"));
    const controller = () => ({ ...harness(repo, gate), queue: landing });
    const good = repo.commit({ [forms]: "previous\n", [memory]: "stale\n",
      [`tests/programs/${secondFixture}/src/main.ts`]: "export const forms = 1;\n",
      [`tests/programs/${firstFixture}/src/main.ts`]: "export const canonical = 1;\n" }, "green\n\nFixes #490");
    const fx = controller();
    assert.equal(await cycle(fx), "core");
    if (aimed) {
      const standing = repo.commit({ [arrays]: "standing\n" }, "existing array regression");
      const state = readState(repo.layout.state);
      state.culprits.push({ commit: standing, part: "core", steps: ["llvm"], run: "standing red",
        found_at: fx.now().toISOString(), revert: null, failures: { llvm: [JSON.stringify(standingRow)] } });
      writeState(repo.layout.state, state);
    }
    const culprit = repo.commit({ [canonical]: "added\n", [forms]: "updated\n", [other]: "unrelated\n", [memory]: "current\n" },
      `records: pending and accepted rows\n\nRecords-measured-at: ${good}`);
    const tip = aimed || mode === "partial ceiling at tip" ? culprit : repo.commit({ "later.txt": "more main\n",
      ...(mode === "changed shard at tip" ? {[forms]: "updated\nnewer content\n"} : {}) }, "main advances");
    assert.equal(await cycle(fx), "core");
    const message = (commit: string) => repo.git.run(["log", "-1", "--format=%B", commit]);
    const paths = (base: string, commit: string) => repo.git.run(["diff", "--name-only", base, commit]).split("\n");
    const expected = aimed ? [canonical] : named && !coverage ? [canonical, forms] : [forms];
    const whole = [memory, other, canonical, forms].sort();
    if (mode === "unreadable parent" || mode === "parent over ceiling" || mode === "unmapped step" || mode === "changed shard at tip") {
      assert.deepEqual(queue.waiting(), []);
      assert.equal(submitted.length, 0);
      const state = readState(repo.layout.state);
      const reason = state.culprits.find(row => row.commit === culprit)?.reason ?? "";
      assert.match(reason, /records revert held:/);
      assert.match(reason, mode === "unmapped step" ? /jvm: no complete fixture failure report.*jvm\.log/
        : mode === "changed shard at tip" ? /main changed.*normalize-forms\.json.*proof/
        : /llvm: parent partial report unreadable or above the ceiling.*llvm\.log/);
      assert.equal(state.withheld_records, undefined);
      return;
    }
    const first = queue.waiting()[0]!;
    assert.equal(submitted.length, 1, fx.lines.join("\n"));

    const assertScope = (base: string, revert: string) => {
      assert.deepEqual(paths(base, revert), expected);
      if (named && !coverage) assert.notEqual(shown(revert, canonical).status, 0, "an added shard returns to pending");
      else assert.equal(shown(revert, canonical).stdout, "added\n", coverage ? "the accounted partial keeps its shard" : "the earlier fixture takes the available room");
      assert.equal(shown(revert, forms).stdout, aimed ? "updated\n" : "previous\n");
      assert.equal(shown(revert, other).stdout, "unrelated\n");
      assert.equal(shown(revert, memory).stdout, "current\n");
    };
    assertScope(tip, first.sha);
    assert.deepEqual(scopedRevertPaths(message(first.sha)), expected);
    assert.ok(message(first.sha).includes(`${expected[0]} (${branches.join(", ")})`));
    assert.equal(fx.told.length, expected.length);
    assert.deepEqual(fx.told.map(({n}) => n), expected.map(() => 490));
    const state = readState(repo.layout.state);
    const reports = state.tasks.filter(({line}) => line.includes("withheld oracle row"));
    assert.equal(reports.length, expected.length, "each withheld shard has its own coordinator task");
    for (const [index, path] of expected.entries()) {
      assert.ok(fx.told[index]?.comment.includes(path));
      assert.match(fx.told[index]!.comment, /\.log/);
      const hold = state.withheld_records?.find(row => row.shard === path);
      assert.ok(hold, `the hold is recorded for ${path}`);
      assert.equal(hold.notice, "sent");
      const report = reports.find(one => one.id === hold.task);
      assert.ok(report, `the task ID is recorded for ${path}`);
      assert.ok(report.line.includes(`withheld oracle row for ${hold.fixture} (${path}) under owner issue #490`), report.line);
      assert.ok(fx.lines.includes(`TASK for an issue: ${report.line}`));
      const bound = named ? "named fixture failure" : "3 partials, ceiling 2";
      for (const step of branches) {
        const target = step === "llvm-rc" ? "llvm-rc on llvm" : step;
        const proof: string | undefined = hold.failures.find(one => one.step === step)?.evidence;
        assert.ok(proof?.endsWith(`/${step}.log`));
        assert.ok(report.line.includes(`${target} (${bound}), ${proof}`), report.line);
      }
    }
    if (mode === "named failures") {
      const restarted = controller();
      await cycle(restarted);
      assert.deepEqual(restarted.told, []);
      assert.ok(!restarted.lines.some(line => line.includes("TASK for an issue:") && line.includes("withheld oracle row")));
      assert.deepEqual(readState(repo.layout.state).tasks.filter(({line}) => line.includes("withheld oracle row")), reports);
    }
    if (aimed) {
      assert.equal(shown(first.sha, arrays).stdout, "standing\n");
      assert.deepEqual(readState(repo.layout.state).culprits.find(c => c.commit === culprit)?.failures,
        { llvm: [JSON.stringify(["disagrees", "tests/programs/normalize-canonical", "llvm"])] });
    }
    const control = composeReverts(repo.git, tip, [culprit], () => "whole inverse");
    assert("commit" in control);
    assert.deepEqual(paths(tip, control.commit), whole);
    assert.equal(shown(control.commit, memory).stdout, "stale\n");

    if (mode !== "partial ceiling") return;
    queue.answer(queue.take()!, { state: "held", message: "retry required" });
    const advanced = repo.commit({ "later.txt": "still more main\n" }, "advance after hold");
    const restarted = controller();
    await cycle(restarted);
    assert.deepEqual(restarted.told, [], "the same withheld row is never notified again after a restart");
    const replacement = queue.waiting()[0]!;
    assert.notEqual(replacement.sha, first.sha);
    assertScope(advanced, replacement.sha);
    assert.deepEqual(scopedRevertPaths(message(replacement.sha)), expected);

    const observed = await probe(restarted, readState(repo.layout.state), "core").measure(tip, [culprit], branches, true);
    assert.equal(observed.verdict, "green");
    assertScope(tip, gate.measured.at(-1)!.commit);
    const landed = revertsIn(repo.git, [culprit, replacement.sha]);
    const replay = await probe(controller(), emptyState(), "core", false, landed).measure(tip, [culprit], branches, true);
    assert.equal(replay.verdict, "green");
    assertScope(tip, gate.measured.at(-1)!.commit);

    const conflict = repo.commit({ [forms]: "newer update\n" }, "main updated a selected shard");
    const blocked = await probe(controller(), emptyState(), "core", false, landed).measure(conflict, [culprit], branches, true);
    assert.equal(blocked.verdict, "blocked");
    assert.equal(blocked.blockedBy, culprit);
  });
}

function redHistory(repo: Repository) {
  const a = repo.commit({ "a.txt": "a\n" }, "a: harmless");
  const b = repo.commit({ "RED/typescript-c": "", "b.txt": "b\n" }, "b: breaks typescript-c");
  const c = repo.commit({ "c.txt": "c\n" }, "c: harmless");
  const d = repo.commit({ "d.txt": "d\n" }, "d: harmless");
  return { a, b, c, d };
}

test("a red core is searched, and the first red commit's revert is made on main and submitted first", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const fx = harness(repo, gate);
  const good = repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  assert.equal(verified(repo), good);
  const { b, d } = redHistory(repo);

  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.equal(state.core.last_run?.verdict, "red");
  assert.deepEqual(state.core.last_run?.failed, ["typescript-c"]);
  assert.equal(verified(repo), good, "a red core does not move verified");
  assert.deepEqual(state.culprits.map(c => c.commit), [b]);
  const revert = state.culprits[0]!.revertCommit!;
  assert.ok(revert);
  assert.deepEqual(fx.submitted, [{ commit: revert, first: true }], "the revert goes to the queue first");
  assert.equal(repo.git.run(["rev-parse", `${revert}^`]), d, "made on the newest main");
  assert.equal(repo.git.commit(`refs/full-check/reverts/${b.slice(0, 12)}`), revert, "kept reachable until it lands");
  assertMessage(repo.git, revert, /^Revert "b: breaks typescript-c"/, new RegExp(`This reverts commit ${b}\\.`), /typescript-c/, new RegExp(`Full-check-run: ${state.core.last_run!.run}`));
  assert.equal(repo.git.run(["ls-tree", "-r", "--name-only", revert, "--", "RED/"]), "", "the revert takes the culprit's change out");
  assert.ok(fx.lines.some(line => line.startsWith("TASK for an issue: - Land ") && line.includes(b.slice(0, 12)) && line.includes("typescript-c")), fx.lines.join("\n"));
  // Newest main as-is (the tip, so its confirmation too), two bisection
  // probes for four candidates, and the proof: the culprit and its parent.
  const searched = gate.measured.filter(m => m.label === "core-probe").length;
  assert.equal(searched, 5, `probes: ${searched}`);
  // Each probe outranks agents' work, below a landing; these within-bound core runs keep full-check rank.
  assert.deepEqual([...new Set(gate.measured.filter(m => m.label === "core-probe").map(m => m.rank))], ["culprit-search"], "every probe at the culprit search's rank");
  assert.deepEqual([...new Set(gate.measured.filter(m => m.label === "core").map(m => m.rank))], ["full-check"], "the core's own runs at the full check's");
  assert.ok(!gate.measured.some(m => m.label === "core-probe" && m.commit === good), "no control at the last green commit");
  assert.ok(gate.measured.filter(m => m.label === "core-probe" && m.commit === redHistoryParent(repo, b)).length >= 1, "the culprit's first parent proves it");

  // Main moves on while the revert waits in the queue: the red is explained
  // by the pending revert, and nothing is submitted twice.
  const e = repo.commit({ "e.txt": "e\n" }, "e: harmless");
  await cycle(fx);
  assert.equal(fx.submitted.length, 1);
  assert.ok(fx.lines.some(line => line.includes(`red at ${e.slice(0, 12)} is explained`)), fx.lines.join("\n"));

  // The revert lands (rebased onto main by the landing check): green again,
  // verified moves, and the ref that kept the revert goes.
  repo.git.run(["cherry-pick", revert]);
  const landed = repo.git.run(["rev-parse", "HEAD"]);
  await cycle(fx);
  assert.equal(verified(repo), landed);
  assert.equal(repo.git.commit(`refs/full-check/reverts/${b.slice(0, 12)}`), null);
});

test("bisect, called on its own with the same line and probes, measures what the controller measured and names the same culprit", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const fx = harness(repo, gate);
  const good = repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  const { b, d } = redHistory(repo);
  await cycle(fx);
  assert.deepEqual(readState(repo.layout.state).culprits.map(c => c.commit), [b]);
  const probed = (from: number) => gate.measured.slice(from).filter(m => m.label === "core-probe").map(m => [m.commit, m.steps]);
  const controller = probed(0), before = gate.measured.length;
  // A state with no cached probe or culprit: every probe is measured again.
  const state = { ...readState(repo.layout.state), probes: [], culprits: [] };
  delete state.searching;
  const probes = probe(fx, state, "core");
  const result = await bisect({ good, red: d, steps: ["typescript-c"], pending: [] },
    (base, reverts, steps, fresh) => probes.measure(base, reverts, steps, fresh),
    { git: repo.git, reaches: fx.reaches, reach: (base, commits) => fx.reachEach(base, commits.at(-1)!, commits) });
  assert.equal(result.kind, "culprit");
  assert.equal(result.kind === "culprit" && result.commit, b);
  assert.deepEqual(probed(before), controller);
});

/** A wide step's culprit on a verified line, which no core run sees: only a request searches it. */
async function wideRedLine(t: TestContext) {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate);
  const good = repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  const a = repo.commit({ "a.txt": "a\n" }, "a: harmless");
  const b = repo.commit({ "RED/integrity": "", "b.txt": "b\n" }, "b: breaks integrity");
  const c = repo.commit({ "c.txt": "c\n" }, "c: harmless");
  const d = repo.commit({ "d.txt": "d\n" }, "d: harmless");
  await cycle(fx);
  assert.equal(verified(repo), d, "the core does not run the wide step");
  const ask = (revert?: true) => askBisect(repo.layout.state, { steps: ["integrity"], green: good, red: d, ...(revert ? { revert } : {}) }, new Date());
  const wideProbes = () => gate.measured.filter(m => m.label === "wide-probe").map(m => m.commit);
  return { repo, gate, fx, good, a, b, c, d, ask, wideProbes };
}

test("a requested search is one request however often it is asked, names its culprit, and reverts it when asked to", async t => {
  const { repo, fx, b, d, ask } = await wideRedLine(t);
  const request = ask(true);
  assert.equal(ask().key, request.key, "asking again returns the request already asked");
  assert.equal(readState(repo.layout.state).bisects?.length, 1);
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.equal(state.bisects?.[0]?.result, `culprit ${b}`);
  assert.equal(state.searching, undefined, "an answered request leaves no open search");
  assert.deepEqual(state.culprits.map(c => c.commit), [b]);
  const revert = state.culprits[0]!.revertCommit!;
  assert.equal(repo.git.run(["rev-parse", `${revert}^`]), d, "the revert is made on main");
  assert.deepEqual(fx.submitted, [{ commit: revert, first: true }]);
  assert.equal(state.bisects?.[0]?.reverted, `reverted on main ${d.slice(0, 12)}`);
  assert.equal(ask().result, `culprit ${b}`, "asking again prints the answer");
});

test("asking again with --revert reverts the culprit already found, without a new search", async t => {
  const { repo, fx, b, ask, wideProbes } = await wideRedLine(t);
  ask();
  await cycle(fx);
  assert.equal(readState(repo.layout.state).bisects?.[0]?.result, `culprit ${b}`);
  assert.deepEqual(fx.submitted, [], "a request without --revert reverts nothing");
  const searched = wideProbes().length;
  assert.equal(ask(true).revert, true, "the request takes the revert on");
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.deepEqual(state.culprits.map(c => c.commit), [b]);
  assert.equal(fx.submitted.length, 1);
  assert.equal(wideProbes().length, searched, "the proved culprit is reverted as it was found");
});

test("a request that could not measure is tried again when asked again; a found answer stays", async t => {
  const { repo, fx, b, ask } = await wideRedLine(t);
  repo.commit({ "HELD/integrity": "" }, "e: integrity cannot be measured");
  await cycle(fx);
  const request = ask();
  await cycle(fx);
  assert.match(readState(repo.layout.state).bisects?.[0]?.result ?? "", /^could not measure: /);
  repo.commit({ "HELD/integrity": null }, "f: integrity measures again");
  await cycle(fx);
  assert.equal(ask().result, undefined, "asking again starts a new attempt");
  await cycle(fx);
  assert.equal(readState(repo.layout.state).bisects?.[0]?.result, `culprit ${b}`);
  assert.equal(ask().key, request.key);
  assert.equal(ask().result, `culprit ${b}`, "a culprit is not searched again");
});

test("an answered request goes with the task history of its age; an open one stays", async t => {
  const { repo, fx, good, a, ask } = await wideRedLine(t);
  ask();
  await cycle(fx);
  const open = askBisect(repo.layout.state, { steps: ["integrity"], green: good, red: a }, new Date());
  const state = readState(repo.layout.state);
  retainTaskHistory(state, new Date(Date.parse(state.bisects![0]!.at!) + 400 * 24 * 3_600_000));
  writeState(repo.layout.state, state);
  assert.deepEqual(readState(repo.layout.state).bisects?.map(request => request.key), [open.key]);
});

test("a requested search ends with a named result when the red commit passes or the green one fails", async t => {
  const { repo, fx, good, a } = await wideRedLine(t);
  const result = (key: string) => readState(repo.layout.state).bisects?.find(request => request.key === key)?.result;
  const passes = askBisect(repo.layout.state, { steps: ["integrity"], green: good, red: a }, new Date());
  await cycle(fx);
  assert.equal(result(passes.key), `not reproduced: ${a.slice(0, 12)} passes`);
  const e = repo.commit({ "RED/integrity.e": "" }, "e: breaks integrity again");
  const fails = askBisect(repo.layout.state, { steps: ["integrity"], green: e, red: repo.commit({ "f.txt": "f\n" }, "f") }, new Date());
  for (let turn = 0; turn < 3 && !result(fails.key); turn++) await cycle(fx);
  assert.equal(result(fails.key), `not reproduced: ${e.slice(0, 12)} fails`);
});

test("a requested search lets a due core run between two probes, resumes from its receipts, and is withdrawn by command", async t => {
  const { repo, gate, fx, a, b, d, ask, wideProbes } = await wideRedLine(t);
  const run = gate.run.bind(gate);
  let landed = "";
  gate.run = (commit, steps, label, ...rest) => {
    const result = run(commit, steps, label, ...rest);
    if (label === "wide-probe" && wideProbes().length === 2 && !landed) landed = repo.commit({ "e.txt": "e\n" }, "e: lands mid-search");
    return result;
  };
  const request = ask();
  assert.equal(await cycle(fx), "wide");
  let state = readState(repo.layout.state);
  assert.equal(state.searching?.request, request.key, "the search yields with its receipts kept");
  assert.equal(Object.keys(state.searching!.probes).filter(slot => !slot.startsWith("run:")).length, 2);
  assert.equal(await cycle(fx), "core", "the core at the new main goes first");
  assert.equal(verified(repo), landed);
  await cycle(fx);
  state = readState(repo.layout.state);
  assert.equal(state.bisects?.[0]?.result, `culprit ${b}`);
  // The same probes as a search never interrupted: the start at d and the
  // first bisection step at b are not measured again; b and its parent a are
  // measured afresh only as the proof.
  assert.deepEqual(wideProbes(), [d, b, a, b, a]);
  // Withdrawn mid-search: the next probe boundary ends it, and nothing is answered.
  const again = askBisect(repo.layout.state, { steps: ["integrity"], green: b, red: landed }, new Date());
  gate.run = (commit, steps, label, ...rest) => {
    const result = run(commit, steps, label, ...rest);
    if (label === "wide-probe") withdrawBisect(repo.layout.state, again.key);
    return result;
  };
  await cycle(fx);
  await cycle(fx);
  state = readState(repo.layout.state);
  assert.equal(state.bisects?.some(r => r.key === again.key), false);
  assert.equal(state.searching, undefined);
});

test("a red wide step is noted with the search that finds it, kept in place while it stays red, and new only when a name is", t => {
  const repo = repository(t), state = emptyState();
  let clock = 0, runs = 0;
  const fx = { layout: repo.layout, now: () => new Date(Date.UTC(2026, 11, 29, 0, clock++)) };
  state.wide.last_green = { commit: "0".repeat(40), run: "", verdict: "green", at: "", failed: [] };
  const run = (commit: string, ...names: string[]): RunRecord => {
    const dir = join(repo.layout.runs, `wide-${++runs}`);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "integrity.log"), names.map(name => `  COMPLETED FAILURE: listing "${name}": broken\n`).join(""));
    return { commit, run: dir, verdict: names.length ? "red" : "green", at: "", failed: names.length ? ["integrity"] : [] };
  };
  const note = (commit: string, ...names: string[]) => (noteReds(fx, state, "wide", run(commit, ...names), ["integrity", "interop"]), state.reds);
  const [first] = note("a".repeat(40), "x", "y")!;
  assert.deepEqual(first, { step: "integrity", at: "a".repeat(40), run: join(repo.layout.runs, "wide-1"), green: "0".repeat(40),
    failing: [JSON.stringify(["listing", "x"]), JSON.stringify(["listing", "y"])], count: 2,
    seen: [JSON.stringify(["listing", "x"]), JSON.stringify(["listing", "y"])], news: "2026-12-29T00:00:00.000Z",
    command: `node tooling/full-check/bisect.ts --step integrity --green ${"0".repeat(40)} --red ${"a".repeat(40)}` });
  const news = first!.news;
  rmSync(join(repo.layout.runs, "wide-1"), { recursive: true });
  const fewer = note("b".repeat(40), "x")!;
  assert.equal(fewer.length, 1, "updated in place");
  assert.equal(fewer[0]!.news, news, "a name gone wakes nobody");
  assert.equal(fewer[0]!.at, "b".repeat(40));
  assert.match(fewer[0]!.command, new RegExp(`--green ${"0".repeat(40)} `), "the search still starts from the last green commit");
  assert.equal(note("c".repeat(40), "x", "y")![0]!.news, news, "a name seen before, its run gone, wakes nobody");
  assert.notEqual(note("c".repeat(40), "x", "z")![0]!.news, news, "a new name wakes the watcher");
  assert.deepEqual(note("d".repeat(40)), [], "a green run of the step clears it");
});

test("a fix landed during the red run is recorded before any search or issue reopening", async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate);
  const good = repo.commit({ "src.txt": "base" }, "good");
  await cycle(fx);
  const bad = repo.commit({ "RED/typescript-c": "" }, "breaks compiler\n\nFixes #740");
  let fixed = "";
  const run = gate.run.bind(gate);
  gate.run = (commit, steps, label, ...rest) => {
    const result = run(commit, steps, label, ...rest);
    if (commit === bad && label === "core") fixed = repo.commit({ "RED/typescript-c": null }, "fix forward");
    return result;
  };
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.equal(state.core.last_run?.commit, bad);
  assert.match(state.core.last_run?.search?.result ?? "", new RegExp("fixed forward at " + fixed.slice(0,12) + ".*probe"));
  assert.deepEqual(fx.submitted, []);
  assert.deepEqual(fx.told, []);
  assert.deepEqual(state.culprits, []);
  const probes = gate.measured.filter(m => m.label === "core-probe");
  assert.deepEqual(probes.map(m => [m.commit,m.steps]), [[fixed,["typescript-c"]]]);
  assert.equal(verified(repo), good, "a step probe is not a complete core verdict");
  await cycle(fx);
  assert.equal(gate.measured.at(-1)?.commit, fixed);
  assert.equal(verified(repo), fixed, "the next core verifies newest main");
});

test("a fix forward landing during bisection prevents the revert", async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate);
  const good = repo.commit({ "src.txt": "base" }, "good");
  await cycle(fx);
  const bad = repo.commit({ "RED/tests": "" }, "breaks tests\n\nFixes #101");
  repo.commit({ "unrelated.txt": "before search" }, "pinned tip");
  let fixed = "";
  const run = gate.run.bind(gate);
  gate.run = (commit, steps, label, ...rest) => {
    const result = run(commit, steps, label, ...rest);
    if (commit === bad && label === "core-probe" && !fixed) fixed = repo.commit({ "RED/tests": null }, "fix tests forward");
    return result;
  };

  assert.equal(await cycle(fx), "core");
  const state = readState(repo.layout.state);
  assert.ok(fixed);
  assert.match(state.core.last_run?.search?.result ?? "", new RegExp(`^tests fixed forward at ${fixed.slice(0, 12)}`));
  assert.deepEqual(state.culprits, []);
  assert.deepEqual(fx.submitted, []);
  assert.deepEqual(fx.told, []);
  assert.deepEqual(gate.measured.filter(m => m.commit === fixed).map(m => [m.label, m.steps]), [["core-probe", ["tests"]]]);
  assert.equal(verified(repo), good);

  const before = gate.measured.length;
  assert.equal(await cycle(fx), "core");
  assert.deepEqual(gate.measured.slice(before).map(m => [m.label, m.commit]), [["core", fixed]]);
  assert.equal(verified(repo), fixed);
  assert.deepEqual(readState(repo.layout.state).culprits, []);
});

test("a range reaches a step by the landing's table, and one that is not forward or a step the table lacks is never carried", t => {
  const repo = diskRepository(t);
  const base = repo.commit({ "src.txt": "base" }, "base"), docs = repo.commit({ "docs/a.md": "a" }, "docs");
  const code = repo.commit({ "compiler/a.rs": "a" }, "code"), unplaced = repo.commit({ "new-folder/a": "a" }, "unplaced");
  assert.equal(rangeReaches(repo.git, base, docs, ["tests"]), false);
  assert.equal(rangeReaches(repo.git, base, docs, ["unknown"]), true);
  assert.equal(rangeReaches(repo.git, base, code, ["tests"]), true);
  assert.equal(rangeReaches(repo.git, base, code, ["dex"]), true, "wide steps are reached too");
  assert.equal(rangeReaches(repo.git, code, unplaced, ["dex"]), true);
  assert.equal(rangeReaches(repo.git, code, docs, ["tests"]), true, "not forward");
});

test("each commit reaches by its own change, and names the tooling test files it owes", t => {
  const repo = diskRepository(t);
  repo.commit({ "tooling/bench/a.test.ts": "", "tooling/tasks/b.test.ts": "" }, "base");
  const docs = repo.commit({ "docs/a.md": "a" }, "docs"), bench = repo.commit({ "tooling/bench/a.ts": "a" }, "bench");
  const gate = repo.commit({ "tooling/gate/a.ts": "a" }, "gate");
  const reach = rangeReachEach(repo.git, gate, [docs, bench, gate]);
  assert.deepEqual(reach.map(one => reachesAny(one, ["tooling"], ["tooling/bench/a.test.ts"])), [false, true, true]);
  assert.deepEqual(reach.map(one => reachesAny(one, ["tooling"], ["tooling/tasks/b.test.ts"])), [false, false, true]);
  assert.deepEqual(reach.map(one => one?.tooling), [undefined, ["tooling/bench/a.test.ts"], null]);
});

test("one culprit does not hide another: a reverted culprit is taken out of the commits before its revert", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const fx = harness(repo, gate);
  const good = repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  const a = repo.commit({ "RED/tests": "" }, "a: breaks tests");
  repo.commit({ "b.txt": "b\n" }, "b: harmless");
  const c = repo.commit({ "RED/tests.again": "" }, "c: breaks tests again");
  repo.commit({ "d.txt": "d\n" }, "d: harmless");
  await cycle(fx);
  assert.deepEqual(readState(repo.layout.state).culprits.map(x => x.commit), [a], "the first red commit first");

  // a's revert lands; tests is still red, now because of c, which a hid.
  repo.git.run(["cherry-pick", fx.submitted[0]!.commit]);
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.equal(state.core.last_green?.commit, good);
  assert.deepEqual(state.culprits.map(x => x.commit), [c], "the landed revert clears a's record");
  assert.equal(fx.submitted.length, 2);
  assert.ok(gate.measured.some(m => m.label === "core-probe" && repo.git.run(["log", "-1", "--format=%s", m.commit]).startsWith("full check: ")),
    "candidates before the revert are measured with a taken out");
});

test("a red that does not repeat is reported as flaky and nothing is reverted", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo, { flaky: ["tests"] });
  const fx = harness(repo, gate);
  // The first run is the flaky one: give the search a green run to start from.
  const gateOk = fakeGate(repo);
  const ok = harness(repo, gateOk);
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(ok);
  repo.commit({ "x.txt": "x\n" }, "x");
  await cycle(fx);
  assert.equal(fx.submitted.length, 0);
  assert.equal(readState(repo.layout.state).culprits.length, 0);
  assert.ok(fx.lines.some(line => line.includes("TASK") && line.includes("flaky")), fx.lines.join("\n"));
});

test("a search that could not finish is taken up again half an hour later, keeping what it measured", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  let clock = new Date(2026, 10, 6, 12, 0);
  const fx = harness(repo, gate);
  fx.now = () => clock;
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  const { b } = redHistory(repo);
  // The tip's second measurement cannot finish (memory, say): the search holds.
  const run = gate.run.bind(gate);
  let calls = 0;
  gate.run = (commit, steps, label) => {
    const m = run(commit, steps, label);
    assert(m.verdict !== "interrupted");
    if (++calls !== 2) return m;
    const held = Object.fromEntries(steps.map(step => [step, "HELD" as const]));
    return { ...m, steps: held, reasons: Object.fromEntries(steps.map(step => [step, "INSTRUMENT: memory"])), verdict: "held" };
  };
  await cycle(fx);
  assert.match(readState(repo.layout.state).core.last_run?.search?.result ?? "", /^held: newest main .* could not be measured/);
  assert.equal(fx.submitted.length, 0);
  clock = new Date(clock.getTime() + 10 * 60_000);
  assert.equal(await cycle(fx), "idle", "not yet");
  clock = new Date(clock.getTime() + 25 * 60_000);
  assert.equal(await cycle(fx), "core");
  const state = readState(repo.layout.state);
  assert.equal(state.core.last_run?.search?.result, `culprit ${b.slice(0, 12)}`);
  assert.equal(fx.submitted.length, 1);
});

test("a red with no green run to search from is a task, not a revert", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const fx = harness(repo, gate);
  repo.commit({ "RED/build": "" }, "broken from the start");
  await cycle(fx);
  assert.equal(fx.submitted.length, 0);
  assert.ok(fx.lines.some(line => line.includes("TASK") && line.includes("no green run to search from")));
});

for (const mode of ["stationary", "conflict after advance", "applies after advance", "already reverted"] as const) {
  test(`revert applicability uses current main (${mode})`, async t => {
    const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate);
    repo.commit({ "src.txt": "base\n" }, "good");
    await cycle(fx);
    const culprit = repo.commit({ "RED/tests": "", "src.txt": "one\n" }, "culprit\n\nFixes #101");
    const pinned = repo.commit({ "pinned.txt": "tip", "src.txt": mode === "conflict after advance" || mode === "already reverted" ? "one\n" : "two\n" }, "pinned tip");
    let latest = pinned;
    const run = gate.run.bind(gate);
    gate.run = (commit, steps, label, ...rest) => {
      const result = run(commit, steps, label, ...rest);
      if (mode !== "stationary" && commit === pinned && label === "core-probe" && latest === pinned) {
        latest = mode === "already reverted"
          ? repo.commit({ "src.txt": "base\n", "RED/tests": null }, `Manual revert\n\nThis reverts commit ${culprit}.`)
          : repo.commit({ "src.txt": mode === "applies after advance" ? "one\n" : "two\n" }, "edit the culprit's source");
      }
      return result;
    };

    assert.equal(await cycle(fx), "core");
    const state = readState(repo.layout.state);
    if (mode === "already reverted") {
      assert.match(state.core.last_run?.search?.result ?? "", /already reverted on main/);
      assert.deepEqual(state.culprits, []);
      assert.deepEqual(fx.told, []);
      assert.deepEqual(fx.submitted, []);
      return;
    }
    assert.deepEqual(state.culprits.map(c => c.commit), [culprit]);
    assert.deepEqual(fx.told.map(notice => notice.n), [101]);
    if (mode === "applies after advance") {
      assert.equal(fx.submitted.length, 1);
      const revert = fx.submitted[0]!.commit;
      assert.equal(repo.git.commit(`${revert}^`), latest);
      assert.equal(repo.git.output(["show", `${revert}:src.txt`]), "base\n");
    } else {
      assert.equal(fx.submitted.length, 0);
      assert.equal(state.culprits[0]!.found_on, latest);
      assert.match(fx.told[0]!.comment, /revert does not apply on main .*fix it forward/);
      assert.ok(fx.told[0]!.comment.includes(`lands after ${latest.slice(0, 12)}`));
    }
  });
}

test("a landing at the conflict publication boundary can make the proved inverse apply", async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate);
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  const culprit = repo.commit({ "RED/tests": "broken", "src.txt": "one\n" }, "culprit\n\nFixes #101");
  repo.commit({ "src.txt": "two\n" }, "the inverse conflicts here");
  let latest = "", publications = 0;
  fx.queue.withPublicationLock = publish => {
    publications++;
    latest = repo.commit({ "src.txt": "one\n" }, "the inverse applies again");
    assert.deepEqual(readState(repo.layout.state).culprits, []);
    return publish();
  };

  assert.equal(await cycle(fx), "core");
  assert.equal(publications, 1);
  assert.equal(fx.submitted.length, 1);
  assert.equal(repo.git.commit(`${fx.submitted[0]!.commit}^`), latest);
  assert.equal(readState(repo.layout.state).culprits[0]?.commit, culprit);
  assert.equal(fx.told.length, 1);
  assert.match(fx.told[0]!.comment, /queued first/);
});

test("a proved reach miss keeps its original task as main advances and the revert lands", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  let culprit = "";
  const fx = harness(repo, gate, { reachEach: (_good, _tip, commits) =>
    commits.map(commit => ({ catalogue: ["tests"], reached: commit === culprit ? [] : ["tests"] })),
  });
  const good = repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  culprit = repo.commit({ "RED/tests": "", "src.txt": "one\n" }, "undeclared reader\n\nFixes #101");
  const pinned = repo.commit({ "src.txt": "two\n" }, "builds on it");
  let latest = pinned;
  const landings = ["three", "one"];
  const run = gate.run.bind(gate);
  gate.run = (commit, steps, label, ...rest) => {
    const result = run(commit, steps, label, ...rest);
    if (commit === latest && label === "core-probe" && landings.length) {
      const source = landings.shift()!;
      latest = repo.commit({ "src.txt": `${source}\n` }, `change src to ${source} without fixing the tests`);
    }
    return result;
  };

  assert.equal(await cycle(fx), "core");
  const held = readState(repo.layout.state), red = held.core.last_run!;
  assert.notEqual(latest, pinned);
  assert.equal(red.commit, pinned);
  assert.equal(red.search?.result, `culprit ${culprit.slice(0, 12)}`);
  assert.equal(verified(repo), good);
  assert.deepEqual(landings, []);
  assert.equal(held.tasks.length, 1);
  const selection = held.tasks[0]!;
  assert.ok(selection.line.includes(`${culprit} reaches none of tests`));
  assert.ok(selection.line.includes(`(${red.run})`));
  assert.deepEqual(held.culprits.map(c => c.commit), [culprit]);
  assert.deepEqual(fx.told.map(notice => notice.n), [101]);
  assert.equal(fx.submitted.length, 1);
  const revert = fx.submitted[0]!.commit;
  assert.equal(repo.git.commit(`${revert}^`), latest);

  repo.git.run(["cherry-pick", revert]);
  assert.equal(await cycle(fx), "core");
  assert.equal(verified(repo), repo.git.commit("refs/heads/main"));
  const finished = readState(repo.layout.state);
  assert.equal(finished.core.last_run?.verdict, "green");
  assert.deepEqual(finished.tasks, [selection]);
});

test("a fixed-forward culprit is on no line, and a red in another step is still searched", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  // The fixture's waiting agent holds wide, so that part is never green
  // after the first culprit and it stays pending.
  const fx = harness(repo, gate, { now: new Date(2026, 10, 6, 2, 0) });
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  const first = repo.commit({ "RED/tests": "", "src.txt": "changed by the culprit\n" }, "culprit");
  repo.commit({ "src.txt": "changed again on top\n" }, "builds on it");
  await cycle(fx);
  assert.deepEqual(readState(repo.layout.state).culprits.map(c => [c.commit, c.revert]), [[first, null]]);
  // Fixed forward rather than reverted, and before any green run another
  // commit breaks another step: the first culprit, whose revert cannot be
  // made, is on no line, so nothing blocks, and the second is found.
  repo.commit({ "RED/tests": null }, "fixed forward");
  const second = repo.commit({ "RED/typescript-c": "" }, "breaks typescript-c");
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.deepEqual(state.culprits.map(c => c.commit), [first, second]);
  assert.ok(gate.measured.filter(m => m.label === "core-probe").every(m => !repo.git.subject(m.commit).startsWith("full check:")), "no line takes the first culprit out");
  assert.ok(!fx.lines.some(line => line.startsWith("culprit search held") || line.startsWith("culprit search stopped")), fx.lines.join("\n"));
});

test("a step a fixed-forward culprit broke is awaited with no probe, until a commit naming its issue lands", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const fx = harness(repo, gate, { now: new Date(2026, 10, 6, 2, 0) });
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  const first = repo.commit({ "RED/tests": "", "src.txt": "changed by the culprit\n" }, "culprit\n\nPart of #872");
  repo.commit({ "src.txt": "changed again on top\n" }, "builds on it\n\nPart of #872");
  await cycle(fx);
  assert.deepEqual(readState(repo.layout.state).culprits.map(c => [c.commit, c.revert]), [[first, null]]);
  assert.equal(fx.told.filter(t => t.n === 872).length, 1, "its issue is told once");
  // Main moves on, still red in the same step: awaited, nothing measured.
  repo.commit({ "e.txt": "e\n" }, "unrelated");
  const before = gate.measured.filter(m => m.label === "core-probe").length;
  await cycle(fx);
  assert.equal(gate.measured.filter(m => m.label === "core-probe").length, before, "no probe while the fix forward is awaited");
  assert.ok(fx.lines.some(line => line.includes(`awaiting the fix forward of ${first.slice(0, 12)} on tests`)), fx.lines.join("\n"));
  assert.equal(fx.told.filter(t => t.n === 872).length, 1, "and its issue is not told again");
  // A commit naming the issue lands but does not fix it: the wait ends, and
  // the search finds the culprit again, truthfully.
  repo.commit({ "f.txt": "f\n" }, "a partial fix\n\nPart of #872");
  await cycle(fx);
  assert.ok(fx.lines.some(line => line.includes(`${first.slice(0, 12)} is fixed forward by`)), fx.lines.join("\n"));
  assert.ok(gate.measured.filter(m => m.label === "core-probe").length > before, "searched again");
  assert.deepEqual(readState(repo.layout.state).culprits.map(c => [c.commit, c.revert]), [[first, null]]);
});

for (const mode of ["same case", "added case", "linked fix", "linked fix after new failure", "legacy fix", "issue link", "different culprit"] as const) {
  test(`the core searches blockers by case while a fix forward is awaited (${mode})`, async t => {
    const repo = diskRepository(t), steps = ["blockers"];
    const gate = fakeGate(repo, { all: steps, wide: [] });
    const old = "a-position-field-published-to-c", other = "a-null-constant-with-a-skipped-initializer";
    const broken = (name: string) => `RED/blockers.${name}`;
    const run = gate.run.bind(gate);
    gate.run = (commit, requested, ...rest) => {
      const observed = run(commit, requested, ...rest);
      if (requested.includes("blockers")) {
        const red = new Set(repo.git.run(["ls-tree", "-r", "--name-only", commit, "--", "RED/"]).split("\n"));
        writeFileSync(join(observed.run, BLOCKERS_RAW_LOG), blockerFixtureLog([
          [old, red.has(broken(old)) ? "REGRESSED" : "guard ok"],
          [other, red.has(broken(other)) ? "CHANGED" : "reproduces"],
        ]));
      }
      return observed;
    };
    const fx = harness(repo, gate);
    const green = repo.commit({ "src.txt": "base\n" }, "green");
    await cycle(fx);
    const culprit = repo.commit({ [broken(old)]: "", "src.txt": "culprit\n" }, "break first case\n\nFixes #872");
    const foundOn = repo.commit({ "src.txt": "dependent\n" }, "builds on the culprit");
    const proof = gate.run(culprit, steps, "saved-proof");
    const state = readState(repo.layout.state);
    state.probes.push({ key: probeKey(culprit, []), step: "blockers", verdict: "red", run: proof.run, at: BEFORE.toISOString() });
    state.culprits.push({ commit: culprit, part: "core", steps, run: proof.run, found_at: BEFORE.toISOString(), revert: null, found_on: foundOn });
    writeState(repo.layout.state, state);

    const linkedFix = () => repo.commit({ [broken(old)]: null }, `fix first case\n\nFixes #873\n\nFix-forward-of: ${culprit}`);
    const fix = mode === "linked fix" ? linkedFix() : undefined;
    let second: string | undefined;
    if (mode === "added case" || mode === "legacy fix" || mode.startsWith("linked fix")) {
      second = repo.commit({ [broken(other)]: "" }, "break second case");
    }
    if (mode === "linked fix after new failure") linkedFix();
    if (mode === "legacy fix") repo.commit({ [broken(old)]: null }, "fix first case\n\nFixes #873");
    if (mode === "issue link") repo.commit({}, "partial fix\n\nFixes #872");
    if (mode === "different culprit") repo.commit({}, `another fix\n\nFix forward from ${culprit}.\n\nFix-forward-of: ${green}`);

    await cycle(fx);
    const saved = readState(repo.layout.state);
    const probes = gate.measured.filter(call => call.label === "core-probe");
    if (mode === "same case" || mode === "different culprit") {
      assert.deepEqual(probes, []);
      assert.equal(saved.core.last_run?.search?.result, `awaiting the fix forward of ${culprit.slice(0, 12)}`);
      return;
    }
    const expected = mode === "issue link" ? culprit : second!;
    assert.match(saved.core.last_run?.search?.result ?? "", new RegExp(`^culprit ${expected.slice(0, 12)}`));
    assert.deepEqual(saved.culprits.map(row => row.commit), mode === "added case" ? [culprit, expected] : [expected]);
    assert.deepEqual(saved.culprits.at(-1)?.failures, { blockers: [mode === "issue link" ? old : other] });
    if (fix) {
      assert.ok(probes.some(call => call.commit === fix), "the fix was measured green for the new case");
      assert.ok(probes.every(call => repo.git.isAncestor(fix, call.commit)), fx.lines.join("\n"));
      assert.ok(fx.lines.some(line => line.includes("(Fix-forward-of)")), fx.lines.join("\n"));
    }
  });
}

test("a pending revert that does not apply to an older candidate stops the search there", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const fx = harness(repo, gate, { now: new Date(2026, 10, 6, 2, 0) });
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  // The first culprit's revert applies on main, and is pending in the queue.
  const first = repo.commit({ "RED/tests": "", "x.txt": "one\n" }, "breaks tests");
  repo.commit({ "x.txt": "two\n" }, "edits the culprit's file");
  repo.commit({ "x.txt": "one\n" }, "edits it back, so the revert applies on main again");
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.deepEqual(state.culprits.map(c => c.commit), [first]);
  assert.ok(state.culprits[0]!.revert, "its revert applies on main");
  // A second step breaks while that revert waits: its line at the commit
  // between them cannot take the first out, and the search stops there.
  repo.commit({ "RED/typescript-c": "" }, "breaks typescript-c");
  await cycle(fx);
  assert.ok(fx.lines.some(line => line.startsWith("culprit search stopped:") && line.includes(`nothing is measured around ${first.slice(0, 12)}`)), fx.lines.join("\n"));
  assert.equal(readState(repo.layout.state).culprits.length, 1, "nothing named around it");
  // Its revert still applies on main, so a person is told, once.
  const told = (lines: string[]) => lines.filter(line => line.startsWith("TASK for an issue:") && line.includes(`cannot take ${first.slice(0, 12)} out at`));
  assert.equal(told(fx.lines).length, 1, fx.lines.join("\n"));
  assert.equal(readState(repo.layout.state).culprits[0]!.revert, state.culprits[0]!.revert, "its revert stays queued");
  repo.commit({ "e.txt": "e\n" }, "main moves on");
  await cycle(fx);
  assert.equal(told(fx.lines).length, 1, "not told again while the line is open");
});

test("a queued revert that stops applying on main is withdrawn, its culprit fixed forward, and a new red in another step still found", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const ranges: string[] = [];
  const fx = harness(repo, gate, { now: new Date(2026, 10, 6, 2, 0), reachEach: (_base, tip, commits) => { ranges.push(tip); return commits.map(() => null); } });
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  const first = repo.commit({ "RED/tests": "", "x.txt": "one\n" }, "breaks tests\n\nPart of #872");
  await cycle(fx);
  const revert = readState(repo.layout.state).culprits[0]!.revertCommit!;
  assert.ok(revert, "its revert applies on main and is queued");
  // The landing check refuses it, and main moves onto the culprit's file.
  repo.commit({ "x.txt": "two\n" }, "edits the culprit's file");
  const second = repo.commit({ "RED/typescript-c": "" }, "breaks typescript-c");
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.deepEqual(fx.withdrawn, [revert], "the revert that can never land is withdrawn");
  assert.deepEqual(state.culprits.map(c => [c.commit, c.revert === null]), [[first, true], [second, false]]);
  assert.equal(state.culprits[0]!.found_on, repo.git.commit("refs/heads/main"));
  assert.equal(repo.git.commit(`refs/full-check/reverts/${first.slice(0, 12)}`), null, "its ref goes with it");
  const standDowns = fx.told.filter(t => t.n === 872 && /no longer applies on main/.test(t.comment));
  assert.equal(standDowns.length, 1, "its issue is told once, to fix it forward");
  assert.ok(fx.lines.some(line => line.includes(`awaiting the fix forward of ${first.slice(0, 12)} on tests`)), fx.lines.join("\n"));
  assert.ok(!fx.lines.some(line => line.startsWith("TASK for an issue:") && line.includes("cannot take")), "no blocked task: the search went on");
  assert.equal(ranges.filter(tip => tip === second).length, 1, "one reach selection for the red run, its stand-down search and every step set included");
});

test("a controller interrupted after withdrawing a culprit's revert finishes standing it down and continues the search", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits(), queue = stubQueue();
  const good = repo.commit({ "src.txt": "base\n" }, "good");
  const fx = measuredInline(harness(repo, gate, { units, queue }), good);
  await cycle(fx);
  const first = repo.commit({ "RED/tests": "", "x.txt": "one\n" }, "breaks tests\n\nPart of #872");
  await cycle(fx);
  const revert = readState(repo.layout.state).culprits[0]!.revertCommit!;
  repo.commit({ "x.txt": "two\n" }, "edits the culprit's file");
  const second = repo.commit({ "RED/typescript-c": "" }, "breaks typescript-c");

  const interrupted = Error("controller interrupted after withdrawal"), log = fx.log;
  fx.log = line => {
    log(line);
    if (line.startsWith("the revert ") && line.includes("withdrawal withdrawn")) throw interrupted;
  };
  await assert.rejects(cycle(fx), error => error === interrupted);
  const saved = readState(repo.layout.state);
  assert.equal(saved.culprits[0]?.revert, null);
  assert.equal(saved.searching?.commit, second);
  assert.deepEqual(queue.withdrawn, [revert]);

  const restarted = detached(harness(repo, gate, { units, queue }), good);
  assert.equal(await cycle(restarted), "core");
  const final = readState(repo.layout.state);
  assert.deepEqual(queue.withdrawn, [revert]);
  assert.deepEqual(final.culprits.map(c => [c.commit, c.revert === null]), [[first, true], [second, false]]);
  assert.deepEqual(restarted.told.map(row => row.n), [872]);
  assert.match(restarted.told[0]!.comment, /no longer applies on main/);
  assert.equal(final.culpritAction, undefined);
});

function culpritQueueFixture(repo: Repository, now: () => Date, effects: Partial<Pick<QueueEffects, "remove" | "record">> = {}) {
  let sequence = 0;
  const queue = new Queue(join(repo.root, "culprit-landings"), {
    ...liveQueueEffects, ...effects, exists: path => existsSync(path), now: () => now().toISOString(),
    uuid: () => (++sequence).toString(16).padStart(8, "0"),
  });
  const submitted: string[] = [];
  const landing: LandingQueue = {
    submit(commit, options) {
      const enqueue = () => queue.submitOnce(commit, options);
      if (options.withEnqueue ? options.withEnqueue(enqueue) : enqueue()) submitted.push(commit);
    },
    withdraw: (commit, options) => queue.withdraw(commit, options),
    answer: (commit, options) => answerOf(queue, commit, options),
    withPublicationLock: write => queue.withPublicationLock(write),
    busy: () => queue.waiting().length ? "a fixture landing is queued" : null,
  };
  return { queue, submitted, landing };
}

async function observeQueuedNotice(fx: Effects, culprit: string) {
  const stop = Error("stop after queueing the inverse and before reopening its issues");
  const log = fx.log;
  fx.log = line => {
    if (/^revert .*: submitted /.test(line)) throw stop;
    log(line);
  };
  try { await assert.rejects(cycle(fx), error => error === stop); }
  finally { fx.log = log; }
  const reserved = readState(fx.layout.state).culprits.find(row => row.commit === culprit)?.reservation;
  assert.ok(reserved, "the notice is persisted before any issue is contacted");
  return reserved;
}

for (const span of [false, true]) test(span ? "a landing span reopens both named issues once in span order"
  : "a single inverse reopens exactly the culprit's issue", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  const now = new Date("2026-11-06T12:00:00Z");
  const { queue, landing } = culpritQueueFixture(repo, () => now);
  const calls: string[][] = [];
  const issue: Effects["issue"] = (n, comment) => reopenIssue(args => {
    calls.push([...args]);
    return { status: 0, stderr: "" };
  }, n, comment);
  const fx = { ...harness(repo, gate, { now, issue }), queue: landing,
    landedSpan: (sha: string) => readLandedSpan(sha, queue.home) };
  const good = repo.commit({ source: "good\n" }, "green");
  await cycle(fx);
  const culprit = repo.commit({ source: "red\n", "RED/tests": "" }, span ? "culprit\n\nPart of #91" : "culprit\n\nFixes #91");
  const tip = span ? repo.commit({ source: "edits the culprit\n" }, "last\n\nCloses: #17\n\nResolves #91") : culprit;
  queue.submit(tip);
  queue.answer(queue.take()!, { state: "landed", message: "landed", base: good, tip, commits: span ? [culprit, tip] : [culprit] });
  const saved = await observeQueuedNotice(fx, culprit);
  const issues = span ? [91, 17] : [91];
  assert.deepEqual(saved.notice.issues, issues);
  assert.equal(calls.length, 0);
  await cycle(fx);
  await cycle(fx);
  assert.deepEqual(calls.map(args => args.slice(0, 3)),
    issues.flatMap(n => [["issue", "comment", String(n)], ["issue", "reopen", String(n)]]));
  assert.deepEqual(fx.told.map(row => row.n), issues);
  if (span) {
    assert.ok(saved.notice.comment.includes(tip.slice(0, 12)));
    assert.ok(saved.notice.task.includes(tip.slice(0, 12)));
  }
});

function heldSpanRetry(repo: Repository, main: string, saved: string, culprit: string) {
  const now = new Date("2026-11-06T12:00:00Z");
  const { queue, landing } = culpritQueueFixture(repo, () => now);
  const entry = queue.submit(saved, { first: true, by: "full-check" });
  queue.answer(queue.take()!, { state: "held", message: "retry required" });
  const fx = { ...harness(repo, fakeGate(repo), { now }), queue: landing };
  const state = emptyState(), run = "fixture-red-run", at = now.toISOString();
  state.culprits.push({ commit: culprit, part: "core", steps: ["tests"], run, found_at: at, revert: entry.id, revertCommit: saved });
  state.core.last_run = { commit: main, run, verdict: "held", at, failed: [] };
  writeState(repo.layout.state, state);
  return { fx, queue, entry };
}

function spanRetryMessage({ parent, tip, commits }: RevertSpan): string {
  return ["Revert a landing span", "", ...commits.map(sha => `This reverts commit ${sha}.`), "",
    LANDING_SPAN + parent + " " + tip, "Full-check-run: fixture-red-run", "Full-check-step: tests"].join("\n");
}

async function assertSpanAncestryRetry(repo: Repository, main: string, saved: string, span: RevertSpan): Promise<string> {
  const { git } = repo, culprit = span.commits[0]!;
  const { fx, queue, entry } = heldSpanRetry(repo, main, saved, culprit);
  const run = git.try.bind(git);
  let faults = 0;
  git.try = (args, input) => {
    if (args.join(" ") === `merge-base --is-ancestor ${span.tip} ${main}`) {
      faults++;
      return { status: 128, stdout: "", stderr: "unable to read ancestry" };
    }
    return run(args, input);
  };
  try { await cycle(fx); }
  finally { git.try = run; }
  assert.equal(faults, 1);
  assert.match(fx.lines.at(-1)!, /revert reconciliation held: git merge-base --is-ancestor .*exit 128: unable to read ancestry/);
  assert.equal(queue.result(entry.id)?.state, "held");
  const held = readState(repo.layout.state);
  assert.equal(held.heldCulpritAction, undefined);
  assert.equal(held.culprits[0]?.revertCommit, saved);
  assert.deepEqual(queue.waiting(), []);
  assert.deepEqual(fx.told, []);

  await cycle(fx);
  const [replacement] = queue.waiting();
  assert.ok(replacement, fx.lines.join("\n"));
  assert.equal(queue.result(entry.id)?.state, "withdrawn");
  assert.equal(git.firstParent(replacement.sha), main);
  assert.deepEqual(recordedRevertSpan(git.run(["log", "-1", "--format=%B", replacement.sha])), span);
  assert.equal(readState(repo.layout.state).culprits[0]?.revertCommit, replacement.sha);
  return replacement.sha;
}

test("a held span survives a Git ancestry failure and retries the same span once Git recovers", async t => {
  const repo = diskRepository(t);
  const parent = repo.commit({ source: "good\n" }, "base");
  const culprit = repo.commit({ source: "red\n" }, "culprit");
  const tip = repo.commit({ source: "edits the culprit\n" }, "same landing");
  const span = { parent, tip, commits: [culprit, tip] };
  const saved = composeReverts(repo.git, tip, [culprit], () => spanRetryMessage(span), undefined, new Map([[culprit, span]]));
  assert.ok("commit" in saved);
  const main = repo.commit({ later: "unrelated\n" }, "later landing");
  const replacement = await assertSpanAncestryRetry(repo, main, saved.commit, span);
  assert.equal(repo.git.run(["show", `${replacement}:source`]), "good");
  assert.equal(repo.git.run(["show", `${replacement}:later`]), "unrelated");
});

test("a held span that skips another landing is withdrawn and stays fix-forward", async t => {
  const repo = diskRepository(t);
  const parent = repo.commit({ source: "good\n" }, "base");
  const culprit = repo.commit({ source: "red\n" }, "culprit\n\nFixes #42");
  const other = repo.commit({ other: "another landing\n" }, "another landing");
  const tip = repo.commit({ source: "edits the culprit\n" }, "later");
  const span = { parent, tip, commits: [culprit, tip] };
  const saved = repo.git.run(["commit-tree", `${tip}^{tree}`, "-p", tip, "-F", "-"], spanRetryMessage(span));
  const main = repo.commit({ later: "unrelated\n" }, "advance main");
  const { fx, queue, entry } = heldSpanRetry(repo, main, saved, culprit);
  queue.submit(other);
  queue.answer(queue.take()!, { state: "landed", message: "landed", base: culprit, tip: other, commits: [other] });
  await cycle(fx);
  assert.equal(queue.result(entry.id)?.state, "withdrawn");
  assert.deepEqual(queue.waiting(), []);
  const state = readState(repo.layout.state);
  assert.equal(state.culprits[0]?.revert, null);
  assert.match(state.culprits[0]?.reason ?? "", /is not contiguous on/);
  assert.match(fx.told[0]?.comment ?? "", /fix .*forward/i);
});

async function culpritLandingFixture(t: TestContext, effects: Partial<Pick<QueueEffects, "remove" | "record">> = {}, stopAfterSubmit?: Error, repo: Repository = repository(t)) {
  const gate = fakeGate(repo);
  let now = new Date("2026-11-06T12:00:00Z");
  const { queue, submitted, landing } = culpritQueueFixture(repo, () => now, effects);
  const good = repo.commit({ "x.txt": "original\n" }, "good");
  const fx = { ...measuredInline(harness(repo, gate), good), queue: landing, now: () => now };
  await cycle(fx);
  const culprit = repo.commit({ "RED/tests": "", "x.txt": "changed\n" }, "culprit\n\nFixes #42");
  if (stopAfterSubmit) {
    const log = fx.log;
    fx.log = line => {
      if (/^revert .*: submitted /.test(line)) throw stopAfterSubmit;
      log(line);
    };
    await assert.rejects(cycle(fx), error => error === stopAfterSubmit);
    fx.log = log;
  } else await cycle(fx);
  const revert = queue.waiting()[0]!;
  assert.equal(submitted.length, 1);
  const hold = () => queue.answer(queue.take()!, { state: "held", message: "tooling-types FAIL" });
  return { repo, fx, queue, culprit, revert, submitted, hold, advance: (minutes: number) => {
    now = new Date(now.getTime() + minutes * 60_000);
  } };
}

test("the full check queues a landing span and replays its recorded inverse in probes and retries", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  let now = new Date("2026-11-06T12:00:00Z");
  const { queue, landing } = culpritQueueFixture(repo, () => now);
  const good = repo.commit({ "x.txt": "original\n" }, "good");
  const fx = { ...measuredInline(harness(repo, gate), good), queue: landing, now: () => now,
    landedSpan: (sha: string) => readLandedSpan(sha, queue.home) };
  await cycle(fx);
  const first = repo.commit({ "x.txt": "first\n" }, "first in landing");
  const culprit = repo.commit({ "RED/tests": "", "x.txt": "red\n" }, "culprit\n\nFixes #42");
  const last = repo.commit({ "x.txt": "builds on red\n" }, "last in landing");
  queue.submit(last);
  queue.answer(queue.take()!, { state: "landed", message: "landed", base: good, tip: last, commits: [first, culprit, last] });
  await cycle(fx);
  const [entry] = queue.waiting();
  assert.ok(entry, [...fx.lines, ...fx.told.map(row => row.comment)].join("\n"));
  const spanOf = (sha: string) => recordedRevertSpan(repo.git.run(["log", "-1", "--format=%B", sha]));
  assert.deepEqual(spanOf(entry.sha), { parent: first, tip: last, commits: [culprit, last] });
  assert.deepEqual(fx.told.map(row => row.n), [42]);
  assert.match(fx.told[0]!.comment, /covers the landing span/);
  const assertInverse = (sha: string) => assert.equal(repo.git.run(["show", `${sha}:x.txt`]), "first");
  assertInverse(entry.sha);

  const pending = probe(fx, readState(repo.layout.state), "core");
  assert.equal((await pending.measure(culprit, [culprit], ["tests"], true)).verdict, "green");
  assertInverse(gate.measured.at(-1)!.commit);
  assert.equal((await pending.measure(last, [culprit, last], ["tests"], true)).verdict, "green");
  assertInverse(gate.measured.at(-1)!.commit);

  queue.answer(queue.take()!, { state: "held", message: "retry required" });
  const main = repo.commit({ "later.txt": "another landing\n" }, "advance after hold");
  now = new Date(now.getTime() + 60_000);
  const run = repo.git.try.bind(repo.git);
  let failedRead = false;
  repo.git.try = (args, input) => {
    if (!failedRead && args[0] === "log" && args.at(-1) === entry.sha) {
      failedRead = true;
      return { status: 128, stdout: "", stderr: "unable to read saved commit" };
    }
    return run(args, input);
  };
  await cycle(fx);
  assert.ok(failedRead);
  assert.equal(queue.result(entry.id)?.state, "held");
  assert.equal(readState(repo.layout.state).heldCulpritAction, undefined);
  assert.deepEqual(fx.told.map(row => row.n), [42]);
  assert.match(fx.lines.at(-1)!, /revert reconciliation held: cannot read saved revert .* unable to read saved commit/);

  await cycle(fx);
  const [replacement] = queue.waiting();
  assert.ok(replacement, [...fx.lines, ...fx.told.map(row => row.comment)].join("\n"));
  assert.notEqual(replacement.sha, entry.sha);
  assert.deepEqual(spanOf(replacement.sha), { parent: first, tip: last, commits: [culprit, last] });
  assertInverse(replacement.sha);
  assert.equal(repo.git.commit(`${replacement.sha}^1`), main);
  const landed = revertsIn(repo.git, [culprit, last, replacement.sha]);
  const historical = probe(fx, emptyState(), "core", false, landed);
  assert.equal((await historical.measure(last, [last], ["tests"], true)).verdict, "green");
  assertInverse(gate.measured.at(-1)!.commit);
});

async function pendingSpanSearch(t: TestContext, toolingFailure: boolean) {
  const repo = repository(t), steps = ["build", "tests", "typescript-c"];
  const gate = toolingFilesGate(repo, fakeGate(repo, { all: steps, wide: [] }));
  const reach = new Map<string, string[]>();
  const { queue, landing, submitted } = culpritQueueFixture(repo, () => new Date("2026-11-06T12:00:00Z"));
  const fx = { ...harness(repo, gate, { reachEach: (_base, _tip, commits) =>
    commits.map(commit => ({ catalogue: steps, reached: reach.get(commit) ?? [] })) }),
    queue: landing, landedSpan: (sha: string) => readLandedSpan(sha, queue.home) };
  const good = repo.commit({ "x.txt": "original\n", "tooling/a.test.ts": "green\n" }, "green");
  await cycle(fx);
  const a = repo.commit({ "x.txt": "red\n", "RED/tests": "" }, "A broke Rust\n\nFixes #42");
  const b = repo.commit({ "x.txt": "builds on A\n", "tooling/a.test.ts": toolingFailure ? "BROKEN\n" : "another green test\n" },
    "B followed A and edited deferred tooling\n\nFixes #43");
  reach.set(a, ["tests"]);
  reach.set(b, ["tests", "tooling"]);
  queue.submit(b);
  queue.answer(queue.take()!, { state: "landed", message: "landed", base: good, tip: b, commits: [a, b] });
  await cycle(fx);
  assert.equal(submitted.length, 1, fx.lines.join("\n"));
  const revert = submitted[0]!;
  assert.deepEqual(recordedRevertSpan(repo.git.run(["log", "-1", "--format=%B", revert]))?.commits, [a, b]);
  const fixedRust = repo.commit({ "RED/tests": null }, "a later landing fixes Rust");
  reach.set(fixedRust, ["tests"]);
  steps.push("tooling");
  return { repo, fx, queue, submitted, revert, reach };
}

test("a pending span takes out a deferred tooling failure reached only by its later member", async t => {
  const { repo, fx, submitted, revert } = await pendingSpanSearch(t, true);
  await cycle(fx);
  assert.deepEqual(submitted, [revert]);
  assert.deepEqual(fx.told.map(row => row.n), [42, 43]);
  assert.match(readState(repo.layout.state).core.last_run?.search?.result ?? "", /explained by pending reverts/);
});

test("an unrelated later commit remains attributable while a span waits", async t => {
  const { repo, fx, submitted, reach } = await pendingSpanSearch(t, false);
  const c = repo.commit({ "RED/typescript-c": "" }, "C broke a separate step\n\nFixes #44");
  reach.set(c, ["typescript-c"]);
  await cycle(fx);
  assert.equal(submitted.length, 2, fx.lines.join("\n"));
  assert.match(repo.git.run(["log", "-1", "--format=%B", submitted[1]!]), new RegExp(`This reverts commit ${c}\\.`));
  assert.deepEqual(fx.told.map(row => row.n), [42, 43, 44]);
});

test("a failed saved-message read holds the applicability check for a waiting landing span", async t => {
  const { repo, fx, queue, submitted, revert } = await pendingSpanSearch(t, true);
  repo.commit({ "x.txt": "an unrelated edit to the same line\n" }, "another landing");
  const run = repo.git.try.bind(repo.git);
  let reads = 0;
  repo.git.try = (args, input) => {
    // The first read finds the members for the probe, the second is on current main.
    if (args[0] === "log" && args.at(-1) === revert && ++reads === 2)
      return { status: 128, stdout: "", stderr: "unable to read saved commit" };
    return run(args, input);
  };
  await cycle(fx);
  assert.equal(reads, 2, fx.lines.join("\n"));
  assert.deepEqual(queue.waiting().map(entry => entry.sha), [revert]);
  assert.deepEqual(submitted, [revert]);
  assert.deepEqual(fx.told.map(row => row.n), [42, 43]);
  assert.match(readState(repo.layout.state).core.last_run?.search?.result ?? "", /^held: cannot read saved revert .* unable to read saved commit/);
});

test("a git execution failure holds the finding without looking for a broader inverse", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  let spanReads = 0, inverseAttempts = 0;
  const good = repo.commit({ "x.txt": "clean\n" }, "green");
  const fx = { ...harness(repo, gate), landedSpan: () => { spanReads++; return [a, b]; } };
  await cycle(fx);
  const a = repo.commit({ "x.txt": "red\n", "RED/tests": "" }, "culprit\n\nFixes #42");
  const b = repo.commit({ "x.txt": "builds on red\n" }, "later in same landing");
  const run = repo.git.try.bind(repo.git);
  repo.git.try = (args, input) => {
    if (args[0] !== "merge-tree" || inverseAttempts++) return run(args, input);
    return { status: 128, stdout: "", stderr: "unable to write object: No space left on device" };
  };
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.equal(inverseAttempts, 1);
  assert.equal(spanReads, 0);
  assert.deepEqual(state.culprits, []);
  assert.deepEqual(fx.submitted, []);
  assert.deepEqual(fx.told, []);
  assert.equal(verified(repo), good);
  assert.match(state.core.last_run?.search?.result ?? "", /^held: git merge-tree: exit 128: unable to write object/);
});

test("a declined queued-conflict stand-down leaves the search blocked", async t => {
  const { repo, fx, queue, culprit, revert, submitted } = await culpritLandingFixture(t);
  repo.commit({ "x.txt": "changed again\n", "RED/typescript-c": "" }, "conflict and another red step");
  const run = repo.git.try.bind(repo.git);
  let foreign: string | undefined;
  repo.git.try = (args, input) => {
    if (!foreign && fx.lines.at(-1)?.startsWith("culprit search stopped:") &&
        args[0] === "log" && args.includes("--format=%B") && args.at(-1) === culprit)
      foreign = queue.submit(revert.sha).id;
    return run(args, input);
  };
  const before = fx.lines.length;
  await cycle(fx);
  assert.ok(foreign, "a duplicate arrived while preparing the stand-down notice");
  const saved = readState(repo.layout.state);
  assert.match(saved.core.last_run?.search?.result ?? "", /^blocked:/);
  assert.equal(fx.lines.slice(before).filter(line => line.startsWith("culprit search over ")).length, 1);
  assert.deepEqual(saved.culprits.map(row => row.revert), [revert.id]);
  assert.deepEqual(queue.waiting().map(entry => entry.id), [revert.id, foreign]);
  assert.deepEqual(submitted, [revert.sha]);
  assert.equal(fx.told.length, 1);
});

test("a held then externally withdrawn culprit revert stands down and tells its issue once", async t => {
  const { repo, fx, queue, culprit, revert, submitted, hold, advance } = await culpritLandingFixture(t);
  const held = hold();
  assert.deepEqual(fx.queue.answer(revert.sha), { state: "held", at: held.at, message: held.message,
    hold: { id: held.id, answerNonce: held.answerNonce } });
  advance(1);
  assert.equal(queue.withdraw(revert.id), "withdrawn");
  const receipt = queue.result(revert.id)!;
  await cycle(fx);
  repo.commit({ "unrelated.txt": "unrelated\n" }, "main advances");
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.deepEqual(state.culprits.map(c => [c.commit, c.revert]), [[culprit, null]]);
  assert.deepEqual(submitted, [revert.sha], "an external withdrawal never authorizes a replacement");
  const notice = fx.told.filter(row => row.comment.includes("was withdrawn at"));
  assert.equal(notice.length, 1);
  assert.equal(notice[0]!.n, 42);
  const status = fullCheckStatus(state, { main: repo.git.commit("HEAD")!, verified: verified(repo), unverified: null,
    landedAt: () => "", controller: null, count: null, now: fx.now() });
  const recorded = status.culprits[0]!;
  assert.equal(recorded.commit, culprit);
  assert.ok(recorded.reason);
  assert.ok(recorded.reason.includes(revert.sha));
  assert.ok(recorded.reason.includes(receipt.at));
  assert.ok(statusText(status).includes(recorded.reason));
  assert.ok(fx.lines.some(line => line.includes(`awaiting the fix forward of ${culprit.slice(0, 12)} on tests`)));
});

test("a foreign entry arriving during terminal notice preparation keeps the culprit pending", async t => {
  const { repo, fx, queue, culprit, revert, submitted, hold } = await culpritLandingFixture(t);
  hold();
  assert.equal(queue.withdraw(revert.id), "withdrawn");
  const run = repo.git.try.bind(repo.git);
  let foreign: string | undefined;
  repo.git.try = (args, input) => {
    if (!foreign && args[0] === "log" && args.includes("--format=%B") && args.at(-1) === culprit)
      foreign = queue.submit(revert.sha).id;
    return run(args, input);
  };
  await cycle(fx);
  assert.ok(foreign);
  assert.equal(readState(repo.layout.state).culprits[0]?.revert, revert.id);
  assert.equal(queue.answerFor(foreign), "waiting");
  assert.deepEqual(submitted, [revert.sha]);
  assert.equal(fx.told.length, 1, "the terminal decision has not been published");
  assert.equal(queue.withdraw(foreign), "withdrawn");
  await cycle(fx);
  assert.equal(readState(repo.layout.state).culprits[0]?.revert, null);
  assert.equal(fx.told.filter(row => row.comment.includes("was withdrawn at")).length, 1);
});

test("repeated ordinary held culprit reverts wait before retrying on unchanged main", async t => {
  const { repo, fx, queue, culprit, revert, submitted, hold, advance } = await culpritLandingFixture(t);
  hold();
  await cycle(fx);
  const replacement = queue.waiting()[0]!;
  assert.equal(queue.result(revert.id)?.state, "withdrawn");
  assert.notEqual(replacement.sha, revert.sha);
  assert.equal(repo.git.commit(`${replacement.sha}^1`), culprit);
  assert.equal(readState(repo.layout.state).culprits[0]?.revert, replacement.id);
  hold();
  await cycle(fx);
  assert.deepEqual(submitted, [revert.sha, replacement.sha], "the second hold starts the retry interval");
  assert.match(readState(repo.layout.state).culprits[0]!.reason!, /was held at/);
  advance(31);
  await cycle(fx);
  const retried = queue.waiting()[0]!;
  assert.equal(repo.git.commit(`${retried.sha}^1`), culprit);
  assert.deepEqual(submitted, [revert.sha, replacement.sha, retried.sha]);
  hold();
  const main = repo.commit({ "unrelated.txt": "unrelated\n" }, "new main");
  await cycle(fx);
  const next = queue.waiting()[0]!;
  assert.equal(repo.git.commit(`${next.sha}^1`), main);
  assert.deepEqual(submitted, [revert.sha, replacement.sha, retried.sha, next.sha]);
  assert.equal(readState(repo.layout.state).culprits[0]?.reason, undefined);
});

test("a held culprit revert that conflicts on current main stands down even when core is held", async t => {
  const { repo, fx, queue, culprit, revert, submitted, hold } = await culpritLandingFixture(t);
  hold();
  const main = repo.commit({ "x.txt": "changed again\n", "HELD/tests": "" }, "builds on the culprit");
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.equal(state.core.last_run?.verdict, "held");
  assert.deepEqual(state.culprits.map(c => [c.commit, c.revert, c.found_on]), [[culprit, null, main]]);
  assert.equal(queue.result(revert.id)?.state, "withdrawn");
  assert.deepEqual(submitted, [revert.sha]);
  assert.equal(fx.told.filter(row => row.n === 42 && row.comment.includes("no longer applies on main")).length, 1);
});

test("recovery recomposes a held revert when the conflict's pin has moved", async t => {
  const { repo, fx, queue, revert, submitted, hold } = await culpritLandingFixture(t);
  hold();
  repo.commit({ "x.txt": "changed again\n" }, "builds on the culprit");
  const withdraw = fx.queue.withdraw, interrupted = Error("stopped after the conflicting hold was withdrawn");
  fx.queue.withdraw = (entry, options) => {
    assert.equal(withdraw(entry, options), "withdrawn");
    throw interrupted;
  };
  await assert.rejects(cycle(fx), error => error === interrupted);
  assert.ok("conflict" in readState(repo.layout.state).heldCulpritAction!.next);
  assert.equal(queue.result(revert.id)?.state, "withdrawn");
  const main = repo.commit({ "x.txt": "changed\n" }, "takes out the conflicting edit only");
  fx.queue.withdraw = withdraw;
  await cycle(fx);
  const replacement = queue.waiting()[0];
  assert.ok(replacement, "a conflict at the old pin does not stand the culprit down");
  assert.equal(repo.git.commit(`${replacement.sha}^1`), main);
  assert.deepEqual(submitted, [revert.sha, replacement.sha]);
  assert.equal(fx.told.filter(row => row.comment.includes("no longer applies on main")).length, 0);
});

test("an operator recomposes a refused culprit revert on newest main, and it verifies as a culprit revert", async t => {
  const { repo, fx, queue, culprit, revert, submitted } = await culpritLandingFixture(t);
  const ask = () => requestRecompose(repo.layout, repo.git, fx.queue, revert.sha, fx.now());
  assert.throws(ask, /is still queued/);
  queue.answer(queue.take()!, { state: "refused", message: "red: records FAIL" });
  await cycle(fx);
  const stood = readState(repo.layout.state).culprits[0]!;
  assert.equal(stood.revert, null, "a refused revert stands its culprit down");
  assert.equal(stood.revertCommit, undefined);
  const main = repo.commit({ "later.txt": "another landing\n" }, "main advances");
  assert.match(ask(), new RegExp(`requested: the controller recomposes revert ${revert.sha} of ${culprit} \\(landing answer refused\\)`));
  assert.match(ask(), /already waits for the controller/);
  await cycle(fx);
  assert.equal(existsSync(repo.layout.recompose), false, "the controller took the request");
  const replacement = queue.waiting()[0]!;
  assert.deepEqual(submitted, [revert.sha, replacement.sha]);
  assert.equal(repo.git.commit(`${replacement.sha}^1`), main);
  const message = repo.git.run(["log", "-1", "--format=%B", replacement.sha]);
  assert.match(message, new RegExp(`^Full-check-replaces-revert: ${revert.sha}$`, "m"));
  const held = readState(repo.layout.state).culprits[0]!;
  assert.equal(held.revertCommit, replacement.sha);
  assert.ok(fx.told.some(row => row.n === 42 && row.comment.includes(`recomposed revert ${revert.sha}`) && row.comment.includes(replacement.sha)), fx.told.map(row => row.comment).join("\n"));
  // What the landing verifies (count-driver-identity.ts fullCheckCulpritRevert): its trailers, and main's tree with the culprit's diff reversed.
  assert.match(message, /^Full-check-run: \S/m);
  assert.match(message, /^Full-check-step: \S/m);
  assert.deepEqual(revertedBy(message), [culprit]);
  assert.deepEqual(revertTree(repo.git, main, { parent: repo.git.firstParent(culprit)!, tip: culprit }),
    { tree: repo.git.run(["rev-parse", `${replacement.sha}^{tree}`]), conflict: false });
  assert.throws(() => requestRecompose(repo.layout, repo.git, fx.queue, replacement.sha, fx.now()), /is still queued/);
});

test("a refused revert the controller has not stood down yet is recomposed in place of its stand-down", async t => {
  const { repo, fx, queue, revert, submitted } = await culpritLandingFixture(t);
  queue.answer(queue.take()!, { state: "refused", message: "red: records FAIL" });
  const main = repo.commit({ "later.txt": "another landing\n" }, "main advances");
  requestRecompose(repo.layout, repo.git, fx.queue, revert.sha, fx.now());
  await cycle(fx);
  const replacement = queue.waiting()[0]!;
  assert.deepEqual(submitted, [revert.sha, replacement.sha]);
  assert.equal(repo.git.commit(`${replacement.sha}^1`), main);
  assert.equal(readState(repo.layout.state).culprits[0]?.revertCommit, replacement.sha);
  assert.equal(fx.told.filter(row => row.comment.includes("forward")).length, 0, "nothing tells the issue to fix it forward");
});

test("a recompose is refused for a landed or held revert and for a culprit fixed forward", async t => {
  await t.test("landed", async t => {
    const { repo, fx, queue, revert } = await culpritLandingFixture(t);
    repo.git.run(["cherry-pick", revert.sha]);
    queue.answer(queue.take()!, { state: "landed", message: "landed", tip: repo.git.commit("HEAD")! });
    assert.throws(() => requestRecompose(repo.layout, repo.git, fx.queue, revert.sha, fx.now()), new RegExp(`revert ${revert.sha.slice(0, 12)} landed`));
  });
  await t.test("held", async t => {
    const { repo, fx, revert, hold } = await culpritLandingFixture(t);
    hold();
    assert.throws(() => requestRecompose(repo.layout, repo.git, fx.queue, revert.sha, fx.now()), /recomposes a held revert itself/);
  });
  await t.test("fixed forward, at the request and again when the controller takes it", async t => {
    const { repo, fx, queue, culprit, revert, submitted } = await culpritLandingFixture(t);
    queue.answer(queue.take()!, { state: "refused", message: "red: records FAIL" });
    await cycle(fx);
    requestRecompose(repo.layout, repo.git, fx.queue, revert.sha, fx.now());
    const fix = repo.commit({ "x.txt": "fixed\n" }, "fix the culprit\n\nPart of #42");
    assert.throws(() => requestRecompose(repo.layout, repo.git, fx.queue, revert.sha, fx.now()), new RegExp(`fixed forward by ${fix.slice(0, 12)}`));
    await cycle(fx);
    assert.equal(existsSync(repo.layout.recompose), false);
    assert.deepEqual(submitted, [revert.sha], "nothing is recomposed or submitted");
    const tasks = readState(repo.layout.state).tasks.map(task => task.line);
    assert.ok(tasks.some(line => line === `- The requested recompose of revert ${revert.sha} was refused: culprit ${culprit.slice(0, 12)} is fixed forward by ${fix.slice(0, 12)}.`), tasks.join("\n"));
  });
});

test("a live foreign attempt keeps the culprit pending and neither entry is withdrawn", async t => {
  const { repo, fx, queue, revert, submitted, hold, advance } = await culpritLandingFixture(t);
  const owned = hold();
  advance(1);
  const other = queue.submit(revert.sha);
  const otherHold = hold();
  assert.equal(otherHold.id, other.id);
  await cycle(fx);
  assert.deepEqual(queue.result(revert.id), owned);
  assert.deepEqual(queue.result(other.id), otherHold);
  assert.equal(readState(repo.layout.state).culprits[0]?.revert, revert.id);
  assert.deepEqual(submitted, [revert.sha]);
  queue.retry(other.id);
  const checking = queue.take()!;
  await cycle(fx);
  assert.equal(queue.withdrawRequested(other.id), false);
  repo.git.run(["cherry-pick", revert.sha]);
  const landed = queue.answer(checking, { state: "landed", message: "landed", tip: repo.git.commit("HEAD")! });
  await cycle(fx);
  assert.deepEqual(readState(repo.layout.state).culprits, []);
  assert.deepEqual(queue.result(other.id), landed);
  assert.deepEqual(submitted, [revert.sha]);
});

test("a recorded held withdrawal finishes unlinking its entry after main advances", async t => {
  const interrupted = Error("stopped after writing the result and before unlinking the hold");
  let stopAt: string | undefined;
  const { repo, fx, queue, revert, submitted, hold } = await culpritLandingFixture(t, {
    remove(path, lock) {
      if (path === stopAt) {
        stopAt = undefined;
        throw interrupted;
      }
      liveQueueEffects.remove(path, lock);
    },
  });
  const held = hold();
  stopAt = join(queue.home, "held", `${revert.id}.json`);
  await assert.rejects(cycle(fx), error => error === interrupted);
  const receipt = queue.result(revert.id);
  assert.equal(receipt?.withdrawnHold, held.answerNonce);
  assert.deepEqual(queue.held().map(entry => entry.id), [revert.id]);
  const main = repo.commit({ "unrelated.txt": "unrelated\n" }, "main advances");
  await cycle(fx);
  assert.deepEqual(queue.held(), []);
  assert.deepEqual(queue.result(revert.id), receipt);
  const replacement = queue.waiting()[0]!;
  assert.equal(repo.git.commit(`${replacement.sha}^1`), main);
  assert.deepEqual(submitted, [revert.sha, replacement.sha]);
});

test("a second held culprit leaves the first journal intact and submits past a blocked reservation", async t => {
  const { repo, fx, queue, revert, hold } = await culpritLandingFixture(t);
  const second = repo.commit({ "RED/typescript-c": "" }, "a second culprit");
  await cycle(fx);
  assert.equal(readState(repo.layout.state).culprits[1]?.commit, second);
  const held = [hold(), hold()];
  const other = held.find(answer => answer.id !== revert.id)!;
  const withdraw = fx.queue.withdraw;
  fx.queue.withdraw = (entry, options) => {
    const outcome = withdraw(entry, options);
    if (entry === revert.id && outcome === "withdrawn") repo.commit({ "tick": "new main" }, "main moved");
    return outcome;
  };
  await cycle(fx);
  assert.equal(readState(repo.layout.state).heldCulpritAction?.hold.id, revert.id);
  assert.equal(queue.result(revert.id)?.state, "withdrawn");
  assert.deepEqual(queue.result(other.id), other);
  fx.queue.withdraw = withdraw;
  const submit = fx.queue.submit;
  let blocked: { id: string; foreign: string } | undefined;
  fx.queue.submit = (sha, options) => {
    if (!blocked) {
      const attempt = queue.submit(sha);
      blocked = { id: options.id!, foreign: attempt.id };
      assert.equal(hold().id, attempt.id);
    }
    return submit(sha, options);
  };
  await cycle(fx);
  const saved = readState(repo.layout.state);
  assert.equal(saved.heldCulpritAction, undefined);
  assert.equal(queue.result(other.id)?.state, "withdrawn");
  assert.ok(blocked);
  assert.equal(saved.culprits[0]?.reservation?.id, blocked.id);
  assert.equal(queue.answerFor(blocked.id), null);
  assert.equal(queue.result(blocked.foreign)?.state, "held");
  assert.equal(queue.waiting().length, 1, "the second reservation reached the queue");
  assert.equal(queue.waiting()[0]?.id, saved.culprits[1]?.revert);
  assert.equal(queue.withdraw(blocked.foreign), "withdrawn");
  await cycle(fx);
  assert.equal(queue.waiting()[0]?.id, blocked.id);
  assert.equal(queue.waiting().length, 2);
});

test("a main move just before the queue lock leaves the hold intact", async t => {
  const { repo, fx, queue, revert, hold, submitted } = await culpritLandingFixture(t);
  const before = hold(), withdraw = fx.queue.withdraw;
  fx.queue.withdraw = (entry, options) => {
    repo.commit({ "x.txt": "changed again\n", "HELD/tests": "" }, "main moved before the queue lock");
    return withdraw(entry, options);
  };
  await cycle(fx);
  assert.deepEqual(queue.result(revert.id), before);
  assert.deepEqual(submitted, [revert.sha]);
});

test("a main move while preparing the issue notice leaves the owned withdrawal journal intact", async t => {
  const { repo, fx, queue, culprit, revert, hold, submitted } = await culpritLandingFixture(t);
  const held = hold(), run = repo.git.try.bind(repo.git);
  let newTip: string | undefined;
  repo.git.try = (args, input) => {
    if (!newTip && args[0] === "log" && args.at(-1) === culprit && queue.result(revert.id)?.state === "withdrawn") {
      assert.equal(queue.result(revert.id)?.withdrawnHold, held.answerNonce);
      newTip = repo.commit({ "x.txt": "changed again\n" }, "main moved while reading the culprit");
    }
    return run(args, input);
  };
  await cycle(fx);
  assert.ok(newTip);
  const interrupted = readState(repo.layout.state);
  assert.equal(interrupted.heldCulpritAction?.hold.id, revert.id);
  assert.deepEqual(submitted, [revert.sha]);
  await cycle(fx);
  const final = readState(repo.layout.state);
  assert.equal(final.culprits[0]?.found_on, newTip);
  assert.equal(final.culprits[0]?.revert, null);
  assert.deepEqual(submitted, [revert.sha]);
});

test("a legacy culprit with only a revert SHA stands down without touching a matching entry", async t => {
  const { repo, fx, queue, revert, submitted, hold } = await culpritLandingFixture(t);
  const receipt = hold(), legacy = readState(repo.layout.state);
  legacy.culprits[0]!.revert = revert.sha;
  delete legacy.culprits[0]!.revertCommit;
  writeState(repo.layout.state, legacy);
  await cycle(fx);
  assert.equal(readState(repo.layout.state).culprits[0]?.revert, revert.sha);
  assert.deepEqual(queue.result(revert.id), receipt);
  assert.equal(queue.withdraw(revert.id), "withdrawn");
  const withdrawn = queue.result(revert.id);
  await cycle(fx);
  await cycle(fx);
  const culprit = readState(repo.layout.state).culprits[0]!;
  assert.equal(culprit.revert, null);
  assert.ok(culprit.reason?.includes("legacy record has no owned landing entry"));
  assert.deepEqual(queue.result(revert.id), withdrawn);
  assert.deepEqual(submitted, [revert.sha]);
  assert.equal(fx.told.filter(row => row.comment.includes("legacy record has no owned landing entry")).length, 1);
});

const wideCulpritSteps = ["compile-time", "compile-time-rc", "integrity-runtime"];

function wideFixtureSummary(run: string, commit: string, steps: { name: string; verdict: string; accepted?: boolean }[]): void {
  writeFileSync(join(run, "summary.json"), JSON.stringify({ identities: { commit }, environment: { canonical: true }, steps }));
}

for (const outcome of ["all pass", "one still red", "accepted skip", "older revision"] as const) {
  test(`wide step recovery for a standing culprit (${outcome})`, async t => {
    const repo = repository(t);
    const other = "integrity", wide = [...wideCulpritSteps, other];
    const gate = fakeGate(repo, { all: ["build", ...wide], wide });
    const fx = harness(repo, gate, { idle: true });
    const good = repo.commit({ "src.txt": "green" }, "last green wide");
    const culprit = repo.commit(Object.fromEntries(wideCulpritSteps.map(step => [`RED/${step}`, "broken"])), "wide culprit\n\nFixes #893");
    const standing = wideCulpritSteps[2]!;
    const tip = repo.commit({
      "RED/compile-time": null, "RED/compile-time-rc": null,
      ...(outcome === "one still red" ? {} : { [`RED/${standing}`]: null }),
      ...(outcome === "all pass" ? { [`RED/${other}`]: "unrelated failure" } : {}),
    }, "later revision");
    const measured = outcome === "older revision" ? good : tip;
    repo.git.run(["update-ref", "refs/heads/verified", measured]);
    const state = oweNightlyWide(repo, good);
    state.wide.last_green = state.wide.last_run;
    const failures = Object.fromEntries(wideCulpritSteps.map(step => [step, [`${step} failure`]]));
    state.culprits.push({ commit: culprit, part: "wide", steps: [...wideCulpritSteps], failures,
      run: "old-red", found_at: fx.now().toISOString(), found_on: culprit, revert: null });
    writeState(repo.layout.state, state);
    const run = gate.run;
    gate.run = (...args) => {
      const m = run(...args);
      if (m.verdict === "interrupted" || args[2] !== "wide") return m;
      const steps = Object.entries(m.steps).map(([name, verdict]) => outcome === "accepted skip" && name === standing
        ? { name, verdict: "SKIPPED", accepted: true } : { name, verdict });
      wideFixtureSummary(m.run, m.commit, steps);
      return readMeasuredRun(m.run, m.commit, args[1], { status: 0, signal: null });
    };

    assert.equal(await cycle(fx), "wide");
    const after = readState(repo.layout.state);
    assert.equal(after.wide.last_run?.verdict, outcome === "all pass" || outcome === "one still red" ? "red" : "green");
    const recovered = outcome === "older revision" ? [] : outcome === "all pass" ? wideCulpritSteps : wideCulpritSteps.slice(0, 2);
    assert.deepEqual(fx.lines.filter(line => line.includes("no longer awaits")).map(line => /no longer awaits (.+?):/.exec(line)?.[1]), recovered);
    const remaining = after.culprits.find(row => row.commit === culprit);
    if (outcome === "all pass") {
      assert.equal(remaining, undefined);
      assert.ok(gate.measured.some(row => row.label === "wide-probe" && row.steps.includes(other)));
    } else if (outcome === "older revision") {
      assert.deepEqual(remaining?.steps, wideCulpritSteps);
    } else {
      assert.deepEqual(remaining?.steps, [standing]);
      assert.deepEqual(remaining?.failures, { [standing]: failures[standing] });
    }
    if (outcome === "one still red") {
      assert.equal(after.wide.last_run?.search?.result, `awaiting the fix forward of ${culprit.slice(0, 12)}`);
      assert.deepEqual(fx.lines.filter(line => line.includes("awaiting the fix forward")),
        [`awaiting the fix forward of ${culprit.slice(0, 12)} on ${standing}: not searched`]);
      assert.ok(!gate.measured.some(row => row.label === "wide-probe"));
    }

    if (outcome === "one still red" || outcome === "all pass") {
      const later = repo.commit({ "RED/compile-time": "new failure", [`RED/${other}`]: null }, "a recovered step fails again");
      repo.git.run(["update-ref", "refs/heads/verified", later]);
      const laterFx = harness(repo, gate, { idle: true, now: new Date(fx.now().getTime() + 5 * 3_600_000) });
      assert.equal(await cycle(laterFx), "wide");
      const regressed = readState(repo.layout.state);
      assert.equal(regressed.wide.last_run?.search?.result, `culprit ${later.slice(0, 12)}`);
      assert.deepEqual(regressed.culprits.find(row => row.commit === later)?.steps, ["compile-time"]);
      assert.deepEqual(regressed.culprits.find(row => row.commit === culprit)?.steps, outcome === "one still red" ? [standing] : undefined);
      assert.equal(laterFx.submitted.length, 1);
      assert.match(repo.git.run(["log", "-1", "--format=%B", laterFx.submitted[0]!.commit]), new RegExp(`This reverts commit ${later}\\.`));
    }
    assert.ok(!fx.told.some(row => row.n === 893));
  });
}

test("wide step recovery clears the #893 legacy withdrawn revert without a fix-forward notice", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  const fx = harness(repo, gate, { now: new Date("2026-12-05T09:53:59Z") });
  const good = repo.commit({ "src.txt": "green" }, "last green wide");
  const culprit = repo.commit({ "src.txt": "broken" }, "wide culprit\n\nFixes #893");
  const revert = repo.git.run(["commit-tree", `${good}^{tree}`, "-p", culprit, "-m", `This reverts commit ${culprit}.`]);
  fx.queue.submit(revert);
  assert.equal(fx.queue.withdraw(revert), "withdrawn");
  fx.queue.answers.set(revert, { state: "withdrawn", at: "2026-12-05T09:00:00Z", message: "withdrawn" });
  const tip = repo.commit({ "src.txt": "fixed" }, "all three wide steps recover");
  repo.git.run(["update-ref", "refs/heads/verified", tip]);
  const run = join(repo.layout.runs, "wide-legacy");
  mkdirSync(run, { recursive: true });
  wideFixtureSummary(run, tip, [...wideCulpritSteps.map(name => ({ name, verdict: "PASS" })), { name: "integrity", verdict: "FAIL" }]);
  const state = readState(repo.layout.state);
  state.core.last_run = { commit: tip, run: "green-core", verdict: "green", failed: [], at: "2026-12-05T08:00:00Z" };
  state.wide.last_run = { commit: tip, run, verdict: "red", failed: ["integrity"],
    at: "2026-12-05T08:57:47Z", ended_at: "2026-12-05T09:53:57Z" };
  state.culprits.push({ commit: culprit, part: "wide", steps: [...wideCulpritSteps], run: "old-red",
    found_at: "2026-12-04T10:00:00Z", revert });
  writeState(repo.layout.state, state);

  assert.equal(await cycle(fx), "idle");
  const after = readState(repo.layout.state);
  assert.deepEqual(after.culprits, []);
  assert.deepEqual(fx.told, []);
  assert.deepEqual(after.tasks, []);
  assert.deepEqual(fx.withdrawn, [revert]);
  assert.deepEqual(gate.measured, []);
});

for (const format of ["owned", "legacy"] as const) {
  test(`wide step recovery narrows the notice when a live ${format} revert is withdrawn during measurement`, async t => {
    const repo = repository(t), steps = ["compile-time", "integrity-runtime"];
    const gate = fakeGate(repo, { all: ["build", ...steps], wide: steps });
    const good = repo.commit({ "src.txt": "green" }, "last green wide");
    const culprit = repo.commit({ "RED/compile-time": "broken", "RED/integrity-runtime": "broken" }, "wide culprit\n\nFixes #893");
    const revert = repo.git.run(["commit-tree", `${good}^{tree}`, "-p", culprit, "-m", `This reverts commit ${culprit}.`]);
    const tip = repo.commit({ "RED/compile-time": null }, "compile-time recovers");
    const fx = measuredInline(harness(repo, gate, { idle: true }), tip);
    const entry = format === "owned" ? randomUUID() : revert;
    fx.queue.submit(revert, format === "owned" ? { id: entry } : undefined);
    repo.git.run(["update-ref", "refs/heads/verified", tip]);
    const state = oweNightlyWide(repo, good);
    state.wide.last_green = state.wide.last_run;
    state.culprits.push({ commit: culprit, part: "wide", steps, run: "old-red", found_at: fx.now().toISOString(),
      revert: entry, ...(format === "owned" ? { revertCommit: revert } : {}) });
    writeState(repo.layout.state, state);
    const run = gate.run;
    gate.run = (...args) => {
      const m = run(...args);
      if (args[2] !== "wide" || m.verdict === "interrupted") return m;
      assert.equal(readState(repo.layout.state).measurement?.owner, "wide");
      assert.equal(fx.queue.answer(entry), "waiting");
      assert.equal(fx.queue.withdraw(entry), "withdrawn");
      fx.queue.answers.set(revert, { state: "withdrawn", at: fx.now().toISOString(), message: "withdrawn during wide" });
      wideFixtureSummary(m.run, m.commit, Object.entries(m.steps).map(([name, verdict]) => ({ name, verdict })));
      return m;
    };

    assert.equal(await cycle(fx), "wide");
    const after = readState(repo.layout.state);
    assert.deepEqual(after.culprits.map(row => [row.commit, row.revert, row.steps]), [[culprit, null, ["integrity-runtime"]]]);
    assert.equal(after.wide.last_run?.search?.result, `awaiting the fix forward of ${culprit.slice(0, 12)}`);
    assert.deepEqual(fx.told.map(row => row.n), [893]);
    assert.equal(fx.told[0]?.comment.split("The full check awaits a fix for ").at(-1), "integrity-runtime.");
  });
}

for (const stop of ["held", "interrupted"] as const) {
  test(`wide step recovery uses the latest completed result after a ${stop} attempt`, async t => {
    const repo = repository(t), other = "dex", wide = [...wideCulpritSteps, other];
    const gate = fakeGate(repo, { all: ["build", ...wide], wide });
    const queue = stubQueue();
    queue.busy = () => null;
    const good = repo.commit({ "src.txt": "green" }, "last green wide");
    const culprit = repo.commit({ "src.txt": "broken" }, "wide culprit\n\nFixes #893");
    const revert = repo.git.run(["commit-tree", `${good}^{tree}`, "-p", culprit, "-m", `This reverts commit ${culprit}.`]);
    queue.submit(revert);
    const completed = repo.commit({ "src.txt": "fixed", [`RED/${other}`]: "unrelated failure" }, "all three culprit steps recover");
    repo.git.run(["update-ref", "refs/heads/verified", completed]);
    const first = measuredInline(harness(repo, gate, { queue, idle: true }), completed);
    const state = oweNightlyWide(repo, good);
    state.culprits.push({ commit: culprit, part: "wide", steps: [...wideCulpritSteps], run: "old-red",
      found_at: first.now().toISOString(), revert });
    writeState(repo.layout.state, state);
    const runGate = gate.run;
    gate.run = (...args) => {
      const m = runGate(...args);
      if (args[2] !== "wide" || m.verdict === "interrupted") return m;
      if (m.commit === completed) {
        wideFixtureSummary(m.run, m.commit, Object.entries(m.steps).map(([name, verdict]) => ({ name, verdict })));
        return m;
      }
      assert.equal(readState(repo.layout.state).measurement?.owner, "wide");
      assert.equal(queue.withdraw(revert), "withdrawn");
      queue.answers.set(revert, { state: "withdrawn", at: first.now().toISOString(), message: "withdrawn during next wide" });
      return { ...m, verdict: stop, reason: "fixture attempt stopped" };
    };

    assert.equal(await cycle(first), "wide");
    const after = readState(repo.layout.state);
    assert.equal(after.wide.last_run?.verdict, "red");
    assert.equal(after.culprits[0]?.revert, revert);
    assert.deepEqual(first.told, []);
    const next = repo.commit({ [`RED/${other}`]: null }, "new wide pin");
    repo.git.run(["update-ref", "refs/heads/verified", next]);
    const later = measuredInline(harness(repo, gate, { queue, idle: true, now: new Date(first.now().getTime() + 5 * 3_600_000) }), next);
    after.core.last_run = { commit: next, run: "green-core", verdict: "green", failed: [], at: later.now().toISOString() };
    // The interrupted arm also exercises upgrading from state with only last_run.
    if (stop === "interrupted") delete after.wide.last_completed;
    writeState(repo.layout.state, after);
    assert.equal(await cycle(later), "wide");
    const held = readState(repo.layout.state);
    assert.equal(held.wide.last_run?.verdict, "held");
    assert.deepEqual(held.wide.last_completed, { commit: completed, run: after.wide.last_run?.run,
      coverage: Object.fromEntries(wideCulpritSteps.map(step => [step, null])) });
    await cycle(later);
    assert.deepEqual(readState(repo.layout.state).culprits, []);
    assert.deepEqual(later.told, []);
  });
}

for (const outcome of ["skipped", "ok"] as const) {
  for (const route of ["standing", "legacy", "owned"] as const) {
    test(`wide step recovery uses interop project evidence for a ${route} culprit (${outcome})`, async t => {
      const repo = repository(t), other = "dex", wide = ["interop", other];
      const gate = fakeGate(repo, { all: ["build", ...wide], wide });
      const good = repo.commit({ "src.txt": "green" }, "last green wide");
      const project = "winui-hello", target = JSON.stringify(["failed", project]);
      const java = "java-from-ts", javaTarget = JSON.stringify(["failed", java]);
      const culprit = repo.commit({ "RED/interop": "broken", "LOG/interop": interopLog({ [project]: "failed", [java]: "failed" }) },
        "breaks interop projects\n\nFixes #893");
      const count = outcome === "ok" ? "  2 built and ran, 1 skipped:\n" : "  1 built and ran, 2 skipped:\n";
      const tip = repo.commit({ "RED/interop": null, "LOG/interop": interopLog({ [project]: outcome, [java]: "ok", "windows-hello": "skipped" }) + count,
        ...(route === "owned" ? {} : { [`RED/${other}`]: "unrelated failure" }) }, "aggregate interop PASS");
      repo.git.run(["update-ref", "refs/heads/verified", tip]);
      const fx = harness(repo, gate, { idle: route !== "legacy" });
      const revert = repo.git.run(["commit-tree", `${good}^{tree}`, "-p", culprit, "-m", `This reverts commit ${culprit}.`]);
      const entry = `${revert.slice(0, 12)}-12345678`;
      if (route === "owned") fx.queue.submit(revert, { id: entry });
      if (route === "legacy") fx.queue.answers.set(revert, { state: "withdrawn", at: fx.now().toISOString(), message: "withdrawn" });
      const state = oweNightlyWide(repo, good);
      state.wide.last_green = state.wide.last_run;
      state.culprits.push({ commit: culprit, part: "wide", steps: ["interop"], failures: { interop: [target, javaTarget] },
        run: "old-red", found_at: fx.now().toISOString(), revert: route === "standing" ? null : route === "legacy" ? revert : entry,
        ...(route === "owned" ? { revertCommit: revert } : {}) });
      const run = gate.run;
      gate.run = (...args) => {
        const m = run(...args);
        if (args[2] !== "wide" || m.verdict === "interrupted") return m;
        wideFixtureSummary(m.run, m.commit, Object.entries(m.steps).map(([name, verdict]) => ({ name, verdict })));
        return m;
      };
      if (route === "legacy") {
        const measured = gate.run(tip, wide, "wide");
        state.wide.last_run = { commit: tip, run: measured.run, verdict: "red", failed: [other], at: fx.now().toISOString() };
        state.core.last_run = { commit: tip, run: "green-core", verdict: "green", failed: [], at: fx.now().toISOString() };
        state.nightly = fx.now().toISOString();
      }
      writeState(repo.layout.state, state);

      assert.equal(await cycle(fx), route === "legacy" ? "idle" : "wide");
      const after = readState(repo.layout.state);
      const remaining = after.culprits.find(row => row.commit === culprit);
      const subjects = (after.wide.green_boundaries ?? []).flatMap(boundary => {
        assert.ok(boundary.coverage.interop !== null, "an aggregate interop pass never proves unmeasured projects");
        return boundary.coverage.interop ?? [];
      });
      if (outcome === "skipped") {
        assert.deepEqual(remaining?.steps, ["interop"]);
        assert.deepEqual(remaining?.failures?.interop, [target]);
        assert.deepEqual(subjects, [javaTarget]);
        assert.equal(remaining?.revert, route === "owned" ? entry : null);
      } else {
        assert.equal(remaining, undefined);
        assert.deepEqual([...new Set(subjects)].sort(), [javaTarget, target].sort());
      }
      if (route === "legacy" && outcome === "skipped") {
        assert.deepEqual(fx.told.map(row => row.n), [893]);
        assert.match(fx.told[0]!.comment, /awaits a fix for interop\./);
      } else assert.ok(!fx.told.some(row => row.n === 893));
      if (route === "owned") {
        assert.deepEqual(fx.withdrawn, outcome === "ok" ? [revert] : []);
        assert.equal(after.wide.last_green?.commit, tip);
        assert.equal(after.wide.search_base, good);
      }
      if (route === "standing") {
        const later = repo.commit({ "RED/interop": "winui failure", [`RED/${other}`]: null,
          "LOG/interop": interopLog({ [project]: "failed", [java]: "ok" }) }, "winui fails when Windows is back");
        repo.git.run(["update-ref", "refs/heads/verified", later]);
        const laterFx = harness(repo, gate, { idle: true, now: new Date(fx.now().getTime() + 5 * 3_600_000) });
        assert.equal(await cycle(laterFx), "wide");
        const searched = readState(repo.layout.state).wide.last_run?.search?.result;
        if (outcome === "skipped") {
          assert.equal(searched, `awaiting the fix forward of ${culprit.slice(0, 12)}`);
          assert.deepEqual(laterFx.submitted, []);
        } else {
          assert.equal(searched, `culprit ${later.slice(0, 12)}`);
          assert.deepEqual(readState(repo.layout.state).culprits.find(row => row.commit === later)?.failures?.interop, [target]);
        }
      }
    });
  }
}

for (const route of ["standing", "legacy"] as const) {
  for (const outcome of ["ok", "skipped"] as const) {
    test(`wide step recovery for an identity-less ${route} interop culprit (${outcome})`, async t => {
      const repo = repository(t), wide = ["interop"];
      const gate = fakeGate(repo, { all: ["build", ...wide], wide });
      const fx = harness(repo, gate, { idle: true });
      const good = repo.commit({ "src.txt": "green" }, "last green wide");
      const noIdentity = interopLog({ "java-from-ts": "ok", "winui-hello": "no-verdict" });
      assert.equal(interopFailureIdentity(noIdentity), undefined);
      const culprit = repo.commit({ "RED/interop": "no verdict", "LOG/interop": noIdentity }, "interop lane ends without a verdict\n\nFixes #893");
      repo.git.run(["update-ref", "refs/heads/verified", culprit]);
      const state = oweNightlyWide(repo, good);
      state.wide.last_green = state.wide.last_run;
      state.nightly = fx.now().toISOString();
      state.core.last_run = { commit: culprit, run: "green-core", verdict: "green", failed: [], at: fx.now().toISOString() };
      writeState(repo.layout.state, state);
      const run = gate.run;
      gate.run = (...args) => {
        const m = run(...args);
        if (args[2] === "wide" && m.verdict !== "interrupted") {
          wideFixtureSummary(m.run, m.commit, Object.entries(m.steps).map(([name, verdict]) => ({ name, verdict })));
        }
        return m;
      };

      assert.equal(await cycle(fx), "wide");
      const found = readState(repo.layout.state);
      assert.equal(found.wide.last_run?.search?.result, `culprit ${culprit.slice(0, 12)}`);
      const finding = found.culprits[0]!;
      assert.equal(finding.failures?.interop, undefined);
      const entry = finding.revert!, revert = finding.revertCommit!;
      assert.equal(fx.queue.answer(entry), "waiting");
      const withdraw = () => {
        assert.equal(fx.queue.withdraw(entry), "withdrawn");
        fx.queue.answers.set(revert, { state: "withdrawn", at: fx.now().toISOString(), message: "withdrawn" });
      };
      if (route === "standing") {
        withdraw();
        await cycle(fx);
        assert.equal(readState(repo.layout.state).culprits[0]?.revert, null);
      } else {
        finding.revert = revert;
        delete finding.revertCommit;
        writeState(repo.layout.state, found);
        fx.queue.busy = () => null;
      }

      const passingLog = interopLog({ "java-from-ts": "ok", "winui-hello": outcome }) +
        (outcome === "ok" ? "  2 built and ran, 0 skipped\n" : "  1 built and ran, 1 skipped:\n");
      const recovery = repo.commit({ "RED/interop": null, "LOG/interop": passingLog }, "aggregate interop recovers");
      repo.git.run(["update-ref", "refs/heads/verified", recovery]);
      const recoveredFx = harness(repo, gate, { queue: fx.queue, idle: true, now: new Date(fx.now().getTime() + 5 * 3_600_000) });
      const beforeRecovery = readState(repo.layout.state);
      beforeRecovery.core.last_run = { commit: recovery, run: "green-core", verdict: "green", failed: [], at: recoveredFx.now().toISOString() };
      writeState(repo.layout.state, beforeRecovery);
      assert.equal(await cycle(recoveredFx), "wide", recoveredFx.lines.join("\n"));
      if (route === "legacy") {
        assert.equal(readState(repo.layout.state).culprits[0]?.revert, revert);
        withdraw();
        await cycle(recoveredFx);
      }
      const recovered = readState(repo.layout.state);
      assert.equal(recovered.wide.last_completed?.full_interop, outcome === "ok" ? true : undefined);
      const remaining = recovered.culprits.find(row => row.commit === culprit);
      assert.deepEqual(remaining?.steps, outcome === "ok" ? undefined : ["interop"]);
      if (remaining) assert.equal(remaining.revert, null);
      assert.deepEqual(recoveredFx.told.map(row => row.n), route === "legacy" && outcome === "skipped" ? [893] : []);

      const later = repo.commit({ "RED/interop": "winui failure", "LOG/interop": interopLog({ "java-from-ts": "ok", "winui-hello": "failed" }) },
        "WinUI fails with a project identity");
      repo.git.run(["update-ref", "refs/heads/verified", later]);
      const laterFx = harness(repo, gate, { queue: fx.queue, idle: true, now: new Date(recoveredFx.now().getTime() + 5 * 3_600_000) });
      recovered.core.last_run = { commit: later, run: "green-core", verdict: "green", failed: [], at: laterFx.now().toISOString() };
      writeState(repo.layout.state, recovered);
      const submissionsBefore = fx.submitted.length;
      assert.equal(await cycle(laterFx), "wide", laterFx.lines.join("\n"));
      const after = readState(repo.layout.state);
      if (outcome === "ok") {
        assert.equal(after.wide.last_run?.search?.result, `culprit ${later.slice(0, 12)}`);
        assert.deepEqual(after.culprits.find(row => row.commit === later)?.failures?.interop, [JSON.stringify(["failed", "winui-hello"])]);
        assert.equal(laterFx.submitted.length, submissionsBefore + 1);
        assert.match(repo.git.run(["log", "-1", "--format=%B", laterFx.submitted.at(-1)!.commit]), new RegExp(`This reverts commit ${later}\\.`));
      } else {
        assert.equal(after.wide.last_run?.search?.result, `awaiting the fix forward of ${culprit.slice(0, 12)}`);
        assert.equal(laterFx.submitted.length, submissionsBefore);
      }
    });
  }
}

for (const boundary of ["full green", "full interop on red", "partial green", "partial red", "partial green with another regression"] as const) {
  test(`wide step recovery searches an identity-less interop failure after ${boundary}`, async t => {
    const repo = repository(t), other = "dex", wide = ["interop", other];
    const gate = fakeGate(repo, { all: ["build", ...wide], wide });
    const fx = harness(repo, gate, { idle: true });
    const good = repo.commit({ "src.txt": "green" }, "last green wide");
    const older = repo.commit({ "RED/interop": "broken", "LOG/interop": interopLog({ "java-from-ts": "failed" }) }, "older Java failure");
    const full = boundary === "full green" || boundary === "full interop on red";
    const red = boundary === "partial red" || boundary === "full interop on red";
    const passingLog = interopLog({ "java-from-ts": "ok", "winui-hello": full ? "ok" : "skipped" }) +
      (full ? "  2 built and ran, 0 skipped\n" : "  1 built and ran, 1 skipped:\n");
    const recovery = repo.commit({ "RED/interop": null, "LOG/interop": passingLog,
      ...(red ? { [`RED/${other}`]: "unrelated failure" } : {}) }, "aggregate interop recovers");
    repo.git.run(["update-ref", "refs/heads/verified", recovery]);
    const state = oweNightlyWide(repo, good);
    state.wide.last_green = state.wide.last_run;
    if (red) state.culprits.push({ commit: older, part: "wide", steps: ["interop"],
      failures: { interop: [JSON.stringify(["failed", "java-from-ts"])] }, run: "old-red", found_at: fx.now().toISOString(), revert: null });
    writeState(repo.layout.state, state);
    const run = gate.run;
    gate.run = (...args) => {
      const m = run(...args);
      if (args[2] === "wide" && m.verdict !== "interrupted") {
        wideFixtureSummary(m.run, m.commit, Object.entries(m.steps).map(([name, verdict]) => ({ name, verdict })));
      }
      return m;
    };
    assert.equal(await cycle(fx), "wide");
    const after = readState(repo.layout.state);
    assert.equal(after.wide.last_green?.commit, red ? good : recovery);
    if (red) assert.deepEqual(after.wide.green_boundaries?.find(row => row.commit === recovery)?.coverage.interop,
      full ? null : [JSON.stringify(["failed", "java-from-ts"])]);

    const noIdentity = interopLog({ "java-from-ts": "ok", "winui-hello": "no-verdict" });
    assert.equal(interopFailureIdentity(noIdentity), undefined);
    const mixed = boundary === "partial green with another regression";
    const later = repo.commit({ "RED/interop": "no verdict", "LOG/interop": noIdentity,
      [`RED/${other}`]: mixed ? "new unrelated failure" : null }, "a later interop lane ends without a verdict");
    repo.git.run(["update-ref", "refs/heads/verified", later]);
    const laterFx = harness(repo, gate, { idle: true, now: new Date(fx.now().getTime() + 5 * 3_600_000) });
    assert.equal(await cycle(laterFx), "wide");
    const result = readState(repo.layout.state);
    if (full || mixed) {
      assert.equal(result.wide.last_run?.search?.result, `culprit ${later.slice(0, 12)}`);
      assert.deepEqual(result.culprits.find(row => row.commit === later)?.steps, [full ? "interop" : other]);
      assert.equal(laterFx.submitted.length, 1);
      assert.match(repo.git.run(["log", "-1", "--format=%B", laterFx.submitted[0]!.commit]), new RegExp(`This reverts commit ${later}\\.`));
    } else {
      assert.match(result.wide.last_run?.search?.result ?? "", /^held: interop has no failure identity/);
      assert.deepEqual(laterFx.submitted, []);
    }
    if (!full) assert.ok(laterFx.lines.some(line => line.includes("culprit search held for interop")));
  });
}

test("an interrupted held revert replacement submits the journaled commit once", async t => {
  const { repo, fx, queue, revert, submitted, hold } = await culpritLandingFixture(t);
  hold();
  const run = repo.git.run.bind(repo.git), interrupted = Error("controller stopped before submitting the replacement");
  repo.git.run = (args, input) => {
    if (args[0] === "update-ref" && args[1]?.startsWith("refs/full-check/reverts/")) throw interrupted;
    return run(args, input);
  };
  await assert.rejects(cycle(fx), error => error === interrupted);
  repo.git.run = run;
  const saved = readState(repo.layout.state), pending = saved.culprits[0]!;
  const reservation = pending.reservation!;
  assert.ok(reservation);
  assert.equal(pending.revert, null, "the older controller sees no pending revert before enqueue");
  assert.equal(saved.culpritAction, undefined, "there is no legacy submit action");
  assert.equal(queue.answerFor(reservation.id), null);
  assert.equal(queue.result(revert.id)?.state, "withdrawn");
  assert.deepEqual(submitted, [revert.sha]);
  await cycle(fx);
  await cycle(fx);
  assert.deepEqual(submitted, [revert.sha, reservation.commit]);
  assert.deepEqual(queue.waiting().map(entry => [entry.id, entry.sha]), [[reservation.id, reservation.commit]]);
  assert.equal(readState(repo.layout.state).culpritAction, undefined);
});

test("a stop after making the reserved ID visible but before enqueue recovers once", async t => {
  let failEnqueue = false;
  const { repo, fx, queue, revert, submitted, hold } = await culpritLandingFixture(t, {
    record(path, value, lock) {
      if (failEnqueue && basename(dirname(path)) === "queue") {
        failEnqueue = false;
        throw Error("stopped after the controller state write");
      }
      liveQueueEffects.record(path, value, lock);
    },
  });
  hold();
  failEnqueue = true;
  await assert.rejects(cycle(fx), /stopped after the controller state write/);
  const saved = readState(repo.layout.state).culprits[0]!;
  const reservation = saved.reservation!;
  assert.ok(reservation);
  assert.equal(saved.revert, reservation.id);
  assert.equal(queue.answerFor(reservation.id), null);
  assert.deepEqual(submitted, [revert.sha]);
  await cycle(fx);
  await cycle(fx);
  assert.deepEqual(queue.waiting().map(entry => entry.id), [reservation.id]);
  assert.deepEqual(submitted, [revert.sha, reservation.commit]);
});

for (const stateWriteFails of [false, true]) test(
  stateWriteFails ? "a failed enqueue state write publishes nothing and releases both locks" :
    "task acknowledgement completes while the landing startup probe waits",
  async t => {
    const { repo, fx, queue, hold } = await culpritLandingFixture(t, {}, undefined, diskRepository(t));
    const home = join(repo.root, "answer-home");
    const stateFile = fullCheckLayout(join(home, ".cache")).state;
    const state = readState(repo.layout.state);
    const task = newTask(state, fx.now().toISOString(), "- a task to answer during enqueue");
    state.tasks.push(task);
    writeState(stateFile, state);
    fx.layout = { ...fx.layout, state: stateFile };
    const env = fixtureEnvironment(t, { HOME: home });
    const acknowledge = () => spawnSync(process.execPath, [new URL("./service.ts", import.meta.url).pathname,
      "--answer", task.id, "--reason", "answered independently"], {
      env, encoding: "utf8",
    });

    hold();
    let response: ReturnType<typeof acknowledge> | undefined;
    const spawn = childProcess.spawnSync;
    const manager = t.mock.method(childProcess, "spawnSync", (command: string, args: string[], options: object) => {
      if (command === "systemd-run") {
        assert.deepEqual(args, ["--version"]);
        return { status: 0, stdout: "", stderr: "", signal: null };
      }
      if (command !== "systemctl") return spawn(command, args, options);
      assert.equal(queue.waiting().length, 1, "the entry is runnable before the startup probe");
      response = acknowledge();
      return { status: 0, stdout: "active", stderr: "", signal: null };
    });
    syncBuiltinESMExports();
    t.after(() => { manager.mock.restore(); syncBuiltinESMExports(); });

    const submit = landingQueue({ home: queue.home, root: repo.dir }).submit;
    fx.queue.submit = submit;
    if (stateWriteFails) {
      // Interrupt the durable owner write, after the reservation and the hold
      // withdrawal are already recorded.
      const rename = fs.renameSync;
      fx.queue.submit = (sha, options) => {
        fs.renameSync = (from, to) => {
          if (to === stateFile) throw Error("cannot publish enqueue state");
          rename(from, to);
        };
        syncBuiltinESMExports();
        try { return submit(sha, options); }
        finally { fs.renameSync = rename; syncBuiltinESMExports(); }
      };
      await assert.rejects(cycle(fx), /cannot publish enqueue state/);
      assert.equal(response, undefined, "startup was never reached");
      const reservation = readState(stateFile).culprits[0]?.reservation;
      assert.ok(reservation);
      assert.equal(queue.answerFor(reservation.id), null);
      const answered = acknowledge();
      assert.equal(answered.status, 0, answered.stderr);
      fx.queue.submit = submit;
    }

    await cycle(fx);
    assert.ok(response);
    assert.equal(response.status, 0, response.stderr || response.stdout || "task acknowledgement failed during the startup probe");
    assert.match(response.stdout, new RegExp(`^answered ${task.id}:`));
    assert.equal(readState(stateFile).tasks.find(row => row.id === task.id)?.answer?.reason, "answered independently");
    assert.deepEqual(queue.waiting().map(entry => entry.id), [readState(stateFile).culprits[0]?.revert]);
  },
);

for (const timing of ["before", "during"] as const) test(`a foreign replacement SHA arriving ${timing} replay postpones enqueue`, async t => {
  const { repo, fx, queue, revert, submitted, hold } = await culpritLandingFixture(t);
  hold();
  const run = repo.git.run.bind(repo.git), interrupted = Error("stopped before the replacement enqueue");
  repo.git.run = (args, input) => {
    if (args[0] === "update-ref" && args[1]?.startsWith("refs/full-check/reverts/")) throw interrupted;
    return run(args, input);
  };
  await assert.rejects(cycle(fx), error => error === interrupted);
  repo.git.run = run;
  const { id, commit } = readState(repo.layout.state).culprits[0]!.reservation!;
  const submit = fx.queue.submit;
  let foreign = timing === "before" ? queue.submit(commit).id : undefined;
  fx.queue.submit = (sha, options) => {
    if (!foreign) foreign = queue.submit(sha).id;
    return submit(sha, options);
  };
  await cycle(fx);
  assert.ok(foreign);
  assert.deepEqual(queue.waiting().map(entry => entry.id), [foreign]);
  assert.equal(queue.answerFor(id), null);
  assert.equal(readState(repo.layout.state).culprits[0]?.reservation?.id, id);
  assert.deepEqual(submitted, [revert.sha]);
  assert.equal(queue.withdraw(foreign), "withdrawn");
  await cycle(fx);
  await cycle(fx);
  assert.deepEqual(queue.waiting().map(entry => entry.id), [id]);
  assert.deepEqual(submitted, [revert.sha, commit]);
});

test("a stop after a reserved submit replays the same landing entry", async t => {
  const { repo, fx, queue, revert, submitted, hold } = await culpritLandingFixture(t);
  hold();
  const log = fx.log, interrupted = Error("stopped after the replacement was accepted");
  fx.log = line => {
    if (/^revert .*: submitted /.test(line)) throw interrupted;
    log(line);
  };
  await assert.rejects(cycle(fx), error => error === interrupted);
  const accepted = queue.waiting()[0]!, saved = readState(repo.layout.state).culprits[0]!;
  assert.equal(saved.revert, accepted.id);
  assert.equal(saved.reservation?.id, accepted.id);
  assert.equal(saved.reservation?.commit, accepted.sha);
  fx.log = log;
  await cycle(fx);
  await cycle(fx);
  assert.deepEqual(queue.waiting().map(entry => entry.id), [accepted.id]);
  assert.deepEqual(submitted, [revert.sha, accepted.sha]);
});

function finishGreenCore(repo: Repository, fx: Effects & { units: StubUnits }, green: string): void {
  const active = newMeasurement(TEST_MEASUREMENT, repo.layout.runs, fx.now(), {
    commit: green, controller: fx.measurement!.code(), label: "core", steps: ["tests"], options: { rank: "full-check" },
  });
  const state = readState(repo.layout.state);
  state.measurement = { ...active, owner: "core" };
  writeState(repo.layout.state, state);
  assert.equal(fx.units.start({ name: TEST_MEASUREMENT, cwd: repo.root, command: ["green core"], log: join(repo.root, "green.log") }), null);
}

for (const place of ["queued", "held"] as const) test(`green clearance withdraws the accepted ${place} ID even if submit replay was interrupted`, async t => {
  const stopped = Error("controller stopped after the initial revert was accepted");
  const { repo, fx, queue, culprit, revert, submitted, hold } = await culpritLandingFixture(t, {}, stopped);
  if (place === "held") hold();
  const pending = readState(repo.layout.state).culprits[0]!;
  assert.equal(pending.revert, revert.id, "the accepted entry is visible to the v3 clearance reader");
  assert.equal(pending.reservation?.id, revert.id);
  const green = repo.commit({ "RED/tests": null }, "fixed forward with the culprit still present");
  assert.ok(repo.git.isAncestor(culprit, green));
  finishGreenCore(repo, fx, green);
  await cycle(fx);
  assert.equal(queue.result(revert.id)?.state, "withdrawn");
  assert.deepEqual(readState(repo.layout.state).culprits, []);
  assert.deepEqual(submitted, [revert.sha]);
});

test("a reserved revert that lands before replay still tells its issue", async t => {
  const stopped = Error("controller stopped after the initial revert was accepted");
  const { repo, fx, queue, revert, submitted } = await culpritLandingFixture(t, {}, stopped);
  assert.equal(fx.told.length, 0);
  repo.git.run(["cherry-pick", revert.sha]);
  const landed = queue.answer(queue.take()!, { state: "landed", message: "landed", tip: repo.git.commit("HEAD")! });
  await cycle(fx);
  await cycle(fx);
  assert.deepEqual(fx.told.map(row => row.n), [42]);
  assert.deepEqual(queue.result(revert.id), landed);
  assert.deepEqual(readState(repo.layout.state).culprits, []);
  assert.deepEqual(submitted, [revert.sha]);
});

for (const clearance of ["adopted green core", "queue reconciliation"] as const) {
  for (const evidence of ["landing receipt", "main ancestry"] as const) {
    test(`${clearance} clears a landed revert from ${evidence}`, async t => {
      const { repo, fx, queue, culprit, revert, submitted } = await culpritLandingFixture(t);
      repo.commit({ "tick": "advanced main" }, "main advances before landing");
      repo.git.run(["cherry-pick", revert.sha]);
      const landed = repo.git.commit("HEAD")!;
      assert.notEqual(landed, revert.sha, "the landed SHA differs from the submitted SHA");
      const green = repo.commit({ "later.txt": "later" }, "a later green tip");
      assert.ok(repo.git.isAncestor(landed, green));
      if (evidence === "landing receipt") {
        queue.answer(queue.take()!, { state: "landed", message: "landed", tip: green, commits: [landed, green] });
        const run = repo.git.try.bind(repo.git);
        repo.git.try = (args, input) => args[0] === "log" && args.includes("--grep") && args.includes(`This reverts commit ${culprit}.`)
          ? { status: 0, stdout: "", stderr: "" } : run(args, input);
      }
      if (clearance === "adopted green core") finishGreenCore(repo, fx, green);
      const withdrawn: string[] = [], withdraw = fx.queue.withdraw;
      fx.queue.withdraw = (id, options) => { withdrawn.push(id); return withdraw(id, options); };

      await cycle(fx);
      const saved = readState(repo.layout.state);
      const line = `${culprit.slice(0, 12)} reverted by ${landed.slice(0, 12)}`;
      assert.deepEqual(withdrawn, [], fx.lines.join("\n"));
      assert.ok(fx.lines.includes(line), fx.lines.join("\n"));
      assert.ok(!fx.lines.some(row => row.includes(`${culprit.slice(0, 12)} is no culprit`)));
      assert.deepEqual(saved.culprits, []);
      assert.equal(repo.git.commit(`refs/full-check/reverts/${culprit.slice(0, 12)}`), null);
      assert.equal(saved.core.last_green?.commit, green);
      assert.deepEqual(submitted, [revert.sha]);
      const status = fullCheckStatus(saved, { main: green, verified: verified(repo), unverified: [], landedAt: () => "",
        controller: null, count: null, now: fx.now() });
      assert.deepEqual(status.core.last_reverted, { culprit, revert: landed });
      assert.ok(statusText(status).includes(line));
    });
  }
}

for (const timing of ["before clearance", "during withdrawal"] as const) {
  test(`an adopted green pin preserves a revert published ${timing} with a delayed receipt`, async t => {
    const { repo, fx, queue, culprit, revert, submitted } = await culpritLandingFixture(t);
    const green = repo.commit({ "RED/tests": null }, "fixed forward, but the revert still applies");
    finishGreenCore(repo, fx, green);
    const checking = queue.take()!;
    let landed: string | undefined;
    const publish = () => {
      assert.deepEqual(queue.publish(checking.id, () => {
        repo.git.run(["cherry-pick", revert.sha]);
        landed = repo.git.commit("HEAD")!;
        return { ok: true };
      }), { withdrawn: false, result: { ok: true } });
      assert.equal(queue.answerFor(revert.id), "waiting", "push and cleanup have delayed the landing receipt");
    };
    if (timing === "before clearance") publish();
    const withdraw = fx.queue.withdraw, withdrawals: string[] = [];
    fx.queue.withdraw = (entry, options) => {
      if (timing === "during withdrawal") publish();
      const result = withdraw(entry, options);
      withdrawals.push(result);
      return result;
    };
    assert.equal(await cycle(fx), "core");
    assert.ok(landed && !repo.git.isAncestor(landed, green), "the finished green pin predates the landing");
    const saved = readState(repo.layout.state);
    if (timing === "before clearance") {
      assert.deepEqual(withdrawals, [], fx.lines.join("\n"));
      assert.deepEqual(saved.core.last_reverted, { culprit, revert: landed });
    } else {
      assert.deepEqual(withdrawals, ["too-late"]);
      assert.equal(saved.culprits[0]?.revert, revert.id, "the exact entry remains owned until reconciliation");
      assert.equal(saved.culpritAction, undefined);
      assert.equal(saved.core.last_reverted, undefined);
    }
    queue.answer(checking, { state: "landed", message: "landed", tip: landed, commits: [landed] });
    await cycle(fx);
    const final = readState(repo.layout.state);
    assert.deepEqual(final.core.last_reverted, { culprit, revert: landed });
    assert.deepEqual(final.culprits, []);
    assert.deepEqual(submitted, [revert.sha]);
    assert.ok(!fx.lines.some(line => line.includes(`${culprit.slice(0, 12)} is no culprit`)), fx.lines.join("\n"));
  });
}

test("an equivalent fix forward yields an already landed receipt with no revert commit", async t => {
  const { repo, fx, queue, culprit, revert, submitted } = await culpritLandingFixture(t, {}, undefined, diskRepository(t));
  repo.commit({ "RED/tests": null, "x.txt": "original\n" }, "fix forward with the equivalent patch");
  const tip = repo.commit({ "later.txt": "later\n" }, "unrelated commit");
  assert.equal(repo.git.run(["cherry", tip, revert.sha]), `- ${revert.sha}`);
  queue.answer(queue.take()!, { state: "landed", message: "already on main", base: tip, tip, commits: [] });
  const withdraw = fx.queue.withdraw, withdrawals: string[] = [];
  fx.queue.withdraw = (entry, options) => { withdrawals.push(entry); return withdraw(entry, options); };

  await cycle(fx);
  const saved = readState(repo.layout.state);
  assert.equal(saved.core.last_reverted, undefined, "the unrelated tip cannot be reported as a revert");
  assert.deepEqual(saved.culprits, []);
  assert.deepEqual(withdrawals, []);
  assert.deepEqual(submitted, [revert.sha]);
  assert.ok(fx.lines.includes(`${culprit.slice(0, 12)} already fixed on main, no revert commit`), fx.lines.join("\n"));
});

test("handoff replays the verified controller's saved v3 submit journal once with its notice", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  const good = repo.commit({ "x.txt": "original\n" }, "good");
  const fx = measuredInline(harness(repo, gate), good);
  await cycle(fx);
  const culprit = repo.commit({ "RED/tests": "", "x.txt": "changed\n" }, "culprit\n\nFixes #42");
  await controllerSaves(t, fx, saved => saved.core.last_run?.search?.result === `culprit ${culprit.slice(0, 12)}`);
  const saved = readState(repo.layout.state), row = saved.culprits[0]!;
  const { commit: revert, notice } = row.reservation!;
  // The verified writer saves this v3 shape at recordCulpritSearch, before enqueue.
  delete row.reservation;
  row.revert = revert;
  saved.culpritAction = { culprit, queue: { kind: "submit", revert }, notice };
  writeState(repo.layout.state, saved);
  assert.deepEqual(fx.submitted, []);

  await cycle(fx);
  await cycle(fx);
  const final = readState(repo.layout.state);
  assert.deepEqual(fx.submitted, [{ commit: revert, first: true }]);
  assert.ok(final.culprits[0]?.revert?.startsWith(`${revert.slice(0, 12)}-`));
  assert.equal(final.culprits[0]?.revertCommit, revert);
  assert.equal(final.culpritAction, undefined);
  assert.deepEqual(fx.told, [{ n: 42, comment: notice.comment }]);
});

for (const withdrawal of ["owned", "external"] as const) test(`recovery after ${withdrawal} withdrawal of a held culprit revert uses the receipt`, async t => {
  const { repo, fx, queue, revert, submitted, hold } = await culpritLandingFixture(t);
  const held = hold(), withdraw = fx.queue.withdraw, interrupted = Error("controller stopped after withdrawal");
  fx.queue.withdraw = (commit, options) => {
    assert.equal(withdraw(commit, withdrawal === "owned" ? options : undefined), "withdrawn");
    throw interrupted;
  };
  await assert.rejects(cycle(fx), error => error === interrupted);
  const saved = readState(repo.layout.state);
  assert.equal(saved.culprits[0]?.revert, revert.id);
  const next = saved.heldCulpritAction?.next;
  assert.ok(next && "commit" in next, "the exact replacement is saved before withdrawal");
  assert.equal(queue.result(revert.id)?.withdrawnHold, withdrawal === "owned" ? held.answerNonce : undefined);
  fx.queue.withdraw = withdraw;
  await cycle(fx);
  await cycle(fx);
  const final = readState(repo.layout.state);
  assert.equal(final.heldCulpritAction, undefined);
  assert.deepEqual(submitted, withdrawal === "owned" ? [revert.sha, next.commit] : [revert.sha]);
  assert.equal(final.culprits[0]?.revertCommit, withdrawal === "owned" ? next.commit : undefined);
  assert.equal(fx.told.filter(row => row.comment.startsWith("Fix ")).length, withdrawal === "owned" ? 0 : 1);
});

test("a manual retry can take a held culprit revert while its replacement is composed", async t => {
  const { repo, fx, queue, revert, submitted, hold } = await culpritLandingFixture(t);
  const held = hold(), run = repo.git.try.bind(repo.git);
  let raced = false;
  repo.git.try = (args, input) => {
    if (args[0] === "merge-tree" && !raced) {
      raced = true;
      assert.equal(queue.retry(held.id).id, held.id);
      assert.equal(queue.take()?.id, held.id);
    }
    return run(args, input);
  };
  await cycle(fx);
  assert.ok(raced);
  assert.equal(queue.checking()?.id, held.id);
  assert.equal(queue.withdrawRequested(held.id), false, "the stale hold must not cancel the active check");
  assert.equal(queue.withdrawalMarker(held.id), undefined);
  assert.equal(readState(repo.layout.state).culprits[0]?.revert, revert.id);
  assert.equal(readState(repo.layout.state).heldCulpritAction, undefined);
  assert.deepEqual(submitted, [revert.sha]);
});

for (const stop of ["before", "after"] as const) test(`a green part clears its culprit when stopped ${stop} withdrawing the revert`, async t => {
  const { repo, fx, queue, revert, submitted } = await culpritLandingFixture(t);
  const withdraw = fx.queue.withdraw, interrupted = Error("controller stopped during green clearance");
  fx.queue.withdraw = (commit, options) => {
    if (stop === "after") withdraw(commit, options);
    throw interrupted;
  };
  const green = repo.commit({ "RED/tests": null }, "fixed forward");
  await assert.rejects(cycle(fx), error => error === interrupted);
  const saved = readState(repo.layout.state);
  assert.equal(saved.core.last_green?.commit, green);
  const cleared = saved.culprits.find(c => c.commit === saved.culpritAction?.culprit);
  assert.ok(cleared, "the v3 action still has a culprit for the verified fallback");
  assert.equal(cleared.cleared, true);
  assert.equal(cleared.revert, null);
  assert.equal(cleared.found_on, green);
  assert.deepEqual(cleared.steps, []);
  assert.deepEqual(saved.culpritAction?.queue, { kind: "withdraw", revert: revert.id, commit: revert.sha });
  assert.equal(fx.queue.answer(revert.sha) === "waiting", stop === "before");
  fx.queue.withdraw = withdraw;
  await cycle(fx);
  await cycle(fx);
  assert.equal(queue.result(revert.id)?.state, "withdrawn");
  assert.equal(readState(repo.layout.state).culpritAction, undefined);
  assert.deepEqual(readState(repo.layout.state).culprits, []);
  assert.equal(verified(repo), green);
  assert.deepEqual(submitted, [revert.sha], "green clearance never revives the withdrawn revert");
  assert.deepEqual(fx.told.map(row => row.n), [42], "only the original finding was announced");
});

const toolingRaw = (failed: string[]) => [
  "tooling files: 3 in 3.0 s; their walls sum to 3.0 s, 1.0 running at once on average, of 3 at most",
  ...["a", "b", "c"].map(name => `tooling file     1.0 s from      0.0 s  tooling/${name}.test.ts${failed.includes(name) ? " (failed)" : ""}`),
  "",
].join("\n");
const files = (...names: string[]) => names.map(name => `tooling/${name}.test.ts`);
/** The test files toolingRaw names, so a probe's narrowed list has them at every commit. */
const testFiles = Object.fromEntries(files("a", "b", "c").map(file => [file, "test\n"]));

for (const mode of ["live", "result ready", "receipt saved", "re-red"] as const) {
  test(`an all-green probe fixes the saved red at its pin with moving main (${mode})`, async t => {
    const repo = repository(t), steps = ["tests", "tooling"], core = ["build", ...steps];
    const gate = fakeGate(repo, { all: core, wide: [] }), units = stubUnits();
    const good = repo.commit(testFiles, "green");
    const initial = harness(repo, gate, { units });
    await cycle(initial);
    const broke = { "RED/tests": "tests broke", "RED/tooling": "tooling broke", "LOG/tooling-raw": toolingRaw(["a"]) };
    const red = repo.commit(broke, "red");
    const run = gate.run(red, core, "core").run;
    const pinned = repo.commit({ "RED/tests": null, "RED/tooling": null }, "fixed");
    const state = readState(repo.layout.state), at = initial.now().toISOString();
    state.core.last_run = { commit: red, run, at, verdict: "red", failed: steps };
    state.searching = { part: "core", commit: red, run, start: pinned, probes: {} };
    writeState(repo.layout.state, state);
    gate.measured.length = 0;

    const live = mode === "live" || mode === "re-red";
    const old = detached(harness(repo, gate, { units }), pinned);
    let latest: string | null = null, receipt = "";
    if (!live) old.restartTarget = () => latest;
    const start = units.start.bind(units);
    units.start = spec => {
      const error = start(spec);
      assert.equal(error, null);
      const active = readState(repo.layout.state).measurement!;
      if (!latest) {
        assert.equal(active.request.commit, pinned);
        assert.equal(active.request.label, "core-probe");
        latest = repo.commit(mode === "re-red" ? broke : { "landed.txt": "new" }, "advance main during the probe");
      }
      if (live) {
        units.finish(spec.name, () => runMeasurementJob(active, active.request.controller, gate));
        if (active.request.commit === pinned) receipt = measurementResult(active, units, old.now())!.run;
      }
      return error;
    };

    assert.equal(await cycle(old), live ? "core" : "restart");
    assert.ok(latest);
    let finisher = old;
    if (!live) {
      const active = readState(repo.layout.state).measurement!;
      units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, pinned, gate));
      receipt = measurementResult(active, units, old.now())!.run;
      if (mode === "receipt saved") {
        const adopting = detached(harness(repo, gate, { units }), latest);
        adopting.restartTarget = () => latest;
        assert.equal(await cycle(adopting), "restart");
        const saved = readState(repo.layout.state);
        assert.equal(saved.measurement, undefined);
        assert.ok(typeof active.owner !== "string");
        assert.equal(saved.searching?.probes[active.owner.slot]?.run, receipt);
        assert.equal(saved.core.last_run?.search, undefined);
      }
      units.start = start;
      finisher = measuredInline(harness(repo, gate, { units }), latest);
      assert.equal(await cycle(finisher), "core");
    }

    assert.ok(receipt);
    const saved = readState(repo.layout.state);
    const decision = `tests, tooling fixed forward at ${pinned.slice(0, 12)} (probe ${receipt})`;
    assert.equal(saved.core.last_run?.commit, red);
    assert.equal(saved.core.last_run?.search?.result, decision);
    assert.ok(statusText(fullCheckStatus(saved, { main: latest, verified: good, unverified: null, landedAt: () => at, controller: null, count: null, now: finisher.now() })).includes(decision));
    assert.equal(saved.searching, undefined);
    assert.deepEqual(finisher.submitted, []);
    assert.deepEqual(gate.measured.map(m => [m.label, m.commit, m.steps]), [["core-probe", pinned, steps]]);
    assert.equal(verified(repo), good);

    assert.equal(await cycle(finisher), "core");
    assert.deepEqual(gate.measured.slice(0, 2).map(m => [m.label, m.commit, m.steps]), [
      ["core-probe", pinned, steps], ["core", latest, core],
    ]);
    const checked = readState(repo.layout.state).core.last_run;
    assert.equal(checked?.commit, latest);
    assert.equal(checked?.verdict, mode === "re-red" ? "red" : "green");
    assert.equal(verified(repo), mode === "re-red" ? good : latest);
  });
}

for (const partial of [false, true]) {
  test(`a ${partial ? "partly green" : "still-red"} pinned probe preserves its findings when main moves`, async t => {
    const repo = repository(t), steps = partial ? ["tooling", "tests"] : ["tooling"];
    const core = ["build", ...steps], gate = fakeGate(repo, { all: core, wide: [] }), units = stubUnits();
    const fx = harness(repo, gate, { units });
    const good = repo.commit(testFiles, "green");
    await cycle(fx);
    const bad = repo.commit({ "RED/tooling": "broke a", "LOG/tooling-raw": toolingRaw(["a"]),
      ...(partial ? { "RED/tests": "also broke tests" } : {}) }, "red");
    const run = gate.run(bad, core, "core").run;
    const pinned = repo.commit(partial ? { "RED/tests": null } : { "src.txt": "still red" }, "start on main");
    const state = readState(repo.layout.state);
    state.core.last_run = { commit: bad, run, at: fx.now().toISOString(), verdict: "red", failed: steps };
    state.searching = { part: "core", commit: bad, run, start: pinned, probes: {} };
    writeState(repo.layout.state, state);
    gate.measured.length = 0;
    const start = units.start.bind(units);
    let latest: string | undefined;
    units.start = spec => {
      const error = start(spec);
      if (!latest) latest = repo.commit({ "landed.txt": "new" }, "advance main during the probe");
      return error;
    };

    assert.equal(await cycle(measuredInline(fx, pinned)), "core");
    assert.ok(latest);
    const probes = gate.measured;
    assert.deepEqual(probes.map(p => [p.label, p.commit, p.steps]), [
      ["core-probe", pinned, steps], ["core-probe", bad, ["tooling"]],
      ["core-probe", bad, ["tooling"]], ["core-probe", good, ["tooling"]], ["core-probe", latest, ["tooling"]],
    ]);
    const finished = readState(repo.layout.state), result = finished.core.last_run?.search?.result;
    assert.ok(result);
    assert.ok(result.startsWith(`culprit ${bad.slice(0, 12)}`), result);
    if (partial) assert.ok(result.includes(`tests fixed forward at ${pinned.slice(0, 12)}`), result);
    assert.deepEqual(finished.culprits.map(c => c.commit), [bad]);
    assert.equal(repo.git.commit(`${fx.submitted[0]!.commit}^`), latest);
    assert.equal(verified(repo), good);
  });
}

for (const fixed of [true, false]) test(`a resumed tooling search probes newest main first (${fixed ? "fixed forward" : "still red"})`, async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["build", "tooling"], wide: [] });
  const initial = harness(repo, gate);
  const good = repo.commit(testFiles, "green");
  await cycle(initial);
  const parent = repo.commit({ "src.txt": "still green" }, "green parent");
  const culprit = repo.commit({ "RED/tooling": "broken", "LOG/tooling-raw": toolingRaw(["a"]) }, "break a\n\nFixes #101");
  const red = repo.commit({ "src.txt": "still red" }, "red core tip");
  const measured = gate.run(red, ["build", "tooling"], "core");
  const state = readState(repo.layout.state), at = initial.now().toISOString();
  state.core.last_run = { commit: red, run: measured.run, at, verdict: "red", failed: ["tooling"] };
  state.searching = { part: "core", commit: red, run: measured.run, start: red, probes: {} };
  writeState(repo.layout.state, state);
  const main = repo.commit(fixed ? { "RED/tooling": null } : { "landing.txt": "unrelated" }, "new main");
  const fx = measuredInline(harness(repo, gate), main);

  assert.equal(await cycle(fx), "core");
  const finished = readState(repo.layout.state), probes = gate.measured.filter(m => m.label === "core-probe");
  assert.equal(finished.searching, undefined);
  assert.equal(verified(repo), good);
  if (fixed) {
    assert.equal(probes.length, 1, `newest main's green ends the search before bisection; probes: ${probes.map(p => p.commit.slice(0, 12)).join(", ")}; reverts submitted: ${fx.submitted.length}`);
    assert.deepEqual(finished.culprits, []);
    assert.deepEqual(fx.submitted, []);
    assert.deepEqual(fx.told, []);
    const decision = `tooling fixed forward at ${main.slice(0, 12)}`;
    assert.ok(fx.lines.some(line => line.includes(decision)));
    assert.ok(statusText(fullCheckStatus(finished, { main, verified: good, unverified: null, landedAt: () => at, controller: null, count: null, now: fx.now() })).includes(decision));
    assert.equal(await cycle(fx), "core");
    assert.equal(verified(repo), main);
    assert.deepEqual(gate.measured.at(-1)?.steps, ["build", "tooling"]);
  } else {
    assert.ok(probes.some(p => p.commit === culprit));
    assert.ok(probes.some(p => p.commit === parent));
    assert.deepEqual(finished.culprits.map(finding => finding.commit), [culprit]);
    assert.equal(fx.submitted.length, 1);
    assert.equal(repo.git.run(["rev-parse", `${fx.submitted[0]!.commit}^`]), main);
  }
  assert.deepEqual(probes[0], { commit: main, label: "core-probe", steps: ["tooling"], tooling: files("a"), rank: "culprit-search" });
});

test("every probe runs only the red run's failed tooling files, and narrowed verdicts are cached apart from whole-step ones", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo, { all: ["build", "tests", "tooling"] });
  const fx = harness(repo, gate);
  repo.commit({ "src.txt": "base\n", ...testFiles }, "good");
  await cycle(fx);
  const a = repo.commit({ "a.txt": "a\n" }, "a: harmless");
  const b = repo.commit({ "RED/tooling": "", "LOG/tooling-raw": toolingRaw(["a", "b"]) }, "b: breaks two tooling tests");
  repo.commit({ "c.txt": "c\n" }, "c: harmless");
  repo.commit({ "d.txt": "d\n" }, "d: harmless");
  // A whole-step verdict cached for a, red, must not answer for a narrowed probe.
  const seeded = readState(repo.layout.state);
  seeded.probes.push({ key: a, step: "tooling", verdict: "red", run: "whole-step", at: new Date(2026, 10, 6).toISOString() });
  writeState(repo.layout.state, seeded);
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.deepEqual(state.culprits.map(c => c.commit), [b], "the whole-step red of a was not reused");
  const probes = gate.measured.filter(m => m.label === "core-probe" && m.steps.includes("tooling"));
  assert.ok(probes.length >= 3, `${probes.length} probes`);
  assert.ok(probes.every(m => JSON.stringify(m.tooling) === JSON.stringify(files("a", "b"))), JSON.stringify(probes.map(m => m.tooling)));
  assert.ok(!gate.measured.some(m => m.label === "core" && m.tooling), "the core run itself runs every file");
  const narrowed = `tooling:${files("a", "b").join(",")}`;
  assert.ok(state.probes.filter(p => p.step === "tooling" && p.run !== "whole-step").every(p => p.key.endsWith(narrowed)), JSON.stringify(state.probes));
  assert.deepEqual(state.culprits[0]!.failures, { tooling: files("a", "b") });
  assert.ok(fx.lines.some(line => line === `tooling: the probes run only 2 test file(s): ${files("a", "b").join(" ")}`), fx.lines.join("\n"));

  repo.commit({ "landing.txt": "new controller\n" }, "unrelated landing");
  const restarted = harness(repo, gate);
  const measure = (names: string[]) => probe(restarted, readState(repo.layout.state), "core").measure(a, [], ["tooling"], false,
    () => names.map(file => ({ file, before: file, events: [] })));
  const started = gate.measured.length;
  assert.equal((await measure(files("a", "b"))).verdict, "green");
  assert.equal(gate.measured.length, started, "the new controller reuses the candidate's narrowed tooling verdict");
  assert.equal((await measure(files("a"))).verdict, "green");
  assert.equal(gate.measured.length, started + 1, "a different selection measures again");
});

test("a mixed cached probe reads blockers subjects from the blockers step's run", async t => {
  const repo = repository(t), steps = ["tooling", "blockers"], gate = fakeGate(repo, { all: steps, wide: [] });
  const commit = repo.commit({ "RED/blockers": "one changed fixture" }, "candidate");
  const [target, skipped] = ["a-namespace-ambient-ordinary-keys-require-matching-suppliers", "export-alias-identity"];
  const tooling = gate.run(commit, ["tooling"], "core-probe"), blockers = gate.run(commit, ["blockers"], "core-probe");
  assert.equal(tooling.verdict, "green");
  assert.equal(blockers.verdict, "red");
  writeFileSync(join(blockers.run, "blockers-fixtures.log"), `  CHANGED     ${target}: refuses differently\n` +
    `  NO OUTPUT   ${skipped}: emit-c wrote no program.c\n  2 fixture(s), 0 as expected, 2 needing a person\n`);
  const state = emptyState();
  state.probes.push({ key: commit, step: "tooling", verdict: "green", run: tooling.run, at: BEFORE.toISOString() },
    { key: commit, step: "blockers", verdict: "red", run: blockers.run, at: BEFORE.toISOString() });
  writeState(repo.layout.state, state);
  const result = await probe(harness(repo, gate), readState(repo.layout.state), "core", true).measure(commit, [], steps, false);
  assert.equal(result.run, tooling.run, "the union's representative run need not own blockers");
  assert.deepEqual(result.failures?.blockers, [target]);
  assert.deepEqual(result.unmeasuredSubjects?.blockers, [skipped]);
  assert.equal(aimedAt(result, { blockers: [target] }).verdict, "red");
  assert.equal(aimedAt(result, { blockers: [skipped] }).verdict, "skip");
  assert.equal(gate.measured.length, 2, "the combined hit reuses both runs");
});

/**
 * The stand-in gate with a tooling runner over the commit's own test files,
 * as the real collector runs them: of the listed files (every one when none
 * is listed) it runs those the commit has, and one fails when it says BROKEN.
 * A listed file the commit lacks is not run.
 */
function toolingFilesGate(repo: Repository, base: FakeGate, afterCore?: () => void): FakeGate {
  return { ...base, run(commit, steps, label, lastGreen, options) {
    const m = base.run(commit, steps, label, lastGreen, options);
    assert(m.verdict !== "interrupted");
    if (label === "core" && afterCore) afterCore();
    if (!steps.includes("tooling")) return m;
    const present = repo.git.run(["ls-tree", "-r", "--name-only", commit, "--", "tooling/"]).split("\n").filter(Boolean);
    const ran = (options?.tooling ?? present).filter(file => present.includes(file));
    const broken = ran.filter(file => repo.git.run(["show", `${commit}:${file}`]).includes("BROKEN"));
    writeFileSync(join(m.run, TOOLING_RAW_LOG), [`tooling files: ${ran.length} in 1.0 s; their walls sum to 1.0 s, 1.0 running at once on average, of 3 at most`,
      ...ran.map(file => `tooling file     1.0 s from      0.0 s  ${file}${broken.includes(file) ? " (failed)" : ""}`), ""].join("\n"));
    const results: Record<string, StepResult> = { ...m.steps, tooling: broken.length ? "FAIL" : "PASS" };
    const reasons = { ...m.reasons };
    if (broken.length) reasons.tooling = "exit 1"; else delete reasons.tooling;
    const failures = readFailureIdentities(m.run, steps.filter(step => results[step] === "FAIL"));
    const { failures: _old, ...rest } = m;
    return { ...rest, steps: results, reasons, verdict: verdictOf(results), ...(Object.keys(failures).length ? { failures } : {}) };
  } };
}

for (const fixes of [false, true]) test(`the fix-forward probe uses the proved tooling file (${fixes ? "fixed" : "still red"})`, async t => {
  const repo = repository(t), steps = ["tests", "tooling"];
  const [a, b] = ["tooling/a.test.ts", "tooling/b.test.ts"];
  const gate = toolingFilesGate(repo, fakeGate(repo, { all: steps, wide: [] }));
  const fx = harness(repo, gate, { reachEach: (_base, _tip, commits) =>
    commits.map(() => ({ catalogue: steps, reached: ["tooling"], tooling: [a, b] })) });
  repo.commit({ [a]: "works\n", [b]: "works\n" }, "good");
  await cycle(fx);
  const culprit = repo.commit({ [a]: "BROKEN\n" }, "break a");
  let latest = "";
  const run = gate.run.bind(gate);
  gate.run = (commit, requested, label, green, options) => {
    const observed = run(commit, requested, label, green, options);
    if (!latest && commit === culprit && label === "core-probe") {
      latest = repo.commit({ ...(fixes ? { [a]: "works\n" } : {}), [b]: "BROKEN\n" }, "another tooling landing");
    }
    return observed;
  };
  await cycle(fx);
  assert.deepEqual(gate.measured.filter(probe => probe.commit === latest).map(probe => [probe.steps, probe.tooling]), [[['tooling'], [a]]]);
  assert.equal(fx.submitted.length, fixes ? 0 : 1);
  if (fixes) assert.match(readState(repo.layout.state).core.last_run?.search?.result ?? "", /^tooling fixed forward/);
});

for (const mode of ["unrelated CHANGED", "unrelated NO OUTPUT", "target NO OUTPUT", "missing identity"] as const) test(`an edit to a failed blocker is checked even when declared reach misses it (${mode})`, async t => {
  const repo = diskRepository(t), steps = ["tests", "blockers"], gate = fakeGate(repo, { all: steps, wide: [] });
  let latest = "";
  const fx = harness(repo, gate, { reachEach: (_base, _tip, commits) =>
    commits.map(commit => ({ catalogue: steps, reached: commit === latest ? [] : ["blockers"] })) });
  const file = "tests/refusals/a/src.ts";
  repo.commit({ [file]: "good\n" }, "good");
  await cycle(fx);
  const culprit = repo.commit({ "RED/blockers": "one red fixture", [file]: "bad\n" }, "break a");
  const run = gate.run.bind(gate);
  gate.run = (commit, requested, label, ...rest) => {
    const observed = run(commit, requested, label, ...rest);
    if (observed.verdict === "red") {
      const failures = commit !== latest ? "  CHANGED     a: refuses differently\n  CHANGED     c: refuses differently\n"
        : mode === "unrelated CHANGED" ? "  CHANGED     b: refuses differently\n"
        : mode === "unrelated NO OUTPUT" ? "  NO OUTPUT   export-alias-identity: emit-c wrote no program.c\n"
        : mode === "target NO OUTPUT" ? "  NO OUTPUT   a: emit-c wrote no program.c\n" : "";
      const other = "  FIXED       d: no longer refuses\n  FIXED       e: no longer refuses\n  DID NOT LINK    f: emitted C does not link\n";
      const unexpected = commit === latest ? 4 : 5;
      writeFileSync(join(observed.run, "blockers-fixtures.log"), `${failures}${other}  6 fixture(s), ${6 - unexpected} as expected, ${unexpected} needing a person\n`);
    }
    if (!latest && commit === culprit && label === "core-probe") {
      latest = repo.commit({ [file]: "good\n", "tests/refusals/b/src.ts": "bad\n" }, "fix a, break b");
    }
    return observed;
  };
  await cycle(fx);
  assert.deepEqual(gate.measured.filter(probe => probe.commit === latest).map(probe => probe.steps), [["blockers"]]);
  if (mode.startsWith("unrelated")) {
    assert.match(readState(repo.layout.state).core.last_run?.search?.result ?? "", /^blockers fixed forward/);
    assert.deepEqual(fx.submitted, []);
  } else {
    assert.equal(fx.submitted.length, 1);
    assert.ok(fx.lines.some(line => line.includes("using the historical proof")));
  }
});

for (const mixed of [false, true]) test(`a green recheck bounds only its measured tooling subject across controller restart (${mixed ? "mixed" : "single"})`, async t => {
  const repo = repository(t), steps = ["tooling"], gate = toolingFilesGate(repo, fakeGate(repo, { all: steps, wide: [] }));
  const [a, b] = ["tooling/a.test.ts", "tooling/b.test.ts"];
  const gateRun = gate.run.bind(gate), fx = harness(repo, gate);
  const good = repo.commit({ [a]: "works\n", [b]: "works\n" }, "good");
  await cycle(fx);
  const culprit = repo.commit({ [a]: "BROKEN\n" }, "break a");
  const other = mixed ? repo.commit({ [b]: "BROKEN\n" }, "break b") : null;
  const pinned = repo.commit({ "pinned.txt": "tip" }, "red tip");
  let fixed = "", latest = "", greenRun = "";
  gate.run = (commit, requested, label, green, options) => {
    const observed = gateRun(commit, requested, label, green, options);
    if (label === "core-probe" && commit === culprit && options?.reuseLanding === false && !fixed) {
      fixed = repo.commit({ [a]: "works\n" }, "fix a");
    } else if (label === "core-probe" && commit === fixed && !latest) {
      greenRun = observed.run;
      latest = repo.commit({ [a]: "BROKEN\n" }, "new regression in a");
    }
    return observed;
  };
  assert.equal(await cycle(fx), "core");
  assert.ok(fixed && latest);
  assert.deepEqual(fx.submitted, []);
  const saved = readState(repo.layout.state);
  assert.equal(saved.core.last_run?.commit, pinned);
  assert.equal(saved.core.last_green?.commit, good);
  assert.deepEqual(saved.core.green_boundaries, [{ commit: fixed, run: greenRun, coverage: { tooling: [a] } }]);
  assert.ok(stateNames(saved, greenRun));
  assert.equal(verified(repo), good);

  const restarted = harness(repo, gate, { queue: fx.queue });
  const before = gate.measured.length;
  assert.equal(await cycle(restarted), "core");
  assert.deepEqual(readState(repo.layout.state).culprits.map(row => row.commit), [other ?? latest]);
  if (!mixed) assert.ok(!gate.measured.slice(before).some(row => row.commit === culprit || row.commit === pinned));
  assert.equal(restarted.submitted.length, 1);
  repo.git.run(["cherry-pick", restarted.submitted[0]!.commit]);
  assert.equal(await cycle(restarted), "core");
  if (mixed) {
    assert.equal(restarted.submitted.length, 2);
    assert.deepEqual(readState(repo.layout.state).culprits.map(row => row.commit), [latest]);
    repo.git.run(["cherry-pick", restarted.submitted[1]!.commit]);
    assert.equal(await cycle(restarted), "core");
  }
  assert.equal(verified(repo), repo.git.commit("HEAD"));
  assert.equal(readState(repo.layout.state).core.green_boundaries, undefined);
});

test("a covered tooling file's instrument hold stays outside historical measurement", async t => {
  const repo = repository(t), steps = ["tooling"], gate = toolingFilesGate(repo, fakeGate(repo, { all: steps, wide: [] }));
  const [covered, active] = ["tooling/full-check/service.test.ts", "tooling/full-check/culprit.test.ts"];
  const fx = harness(repo, gate);
  repo.commit({ [covered]: "works\n", [active]: "works\n" }, "good");
  await cycle(fx);
  repo.commit({ [covered]: "BROKEN\n" }, "first regression");
  const parent = repo.commit({ "unrelated.txt": "parent" }, "a parent with a file-local hold");
  const culprit = repo.commit({ [active]: "BROKEN\n" }, "break the uncovered file");
  const fixed = repo.commit({ [covered]: "works\n" }, "fix the covered test");
  const measured = gate.run(fixed, steps, "core-probe", undefined, { tooling: [covered] });
  assert.equal(measured.verdict, "green");
  const state = readState(repo.layout.state);
  state.core.green_boundaries = [{ commit: fixed, run: measured.run, coverage: { tooling: [covered] } }];
  writeState(repo.layout.state, state);
  repo.commit({ [covered]: "BROKEN\n" }, "regress the covered file again");
  const run = gate.run.bind(gate), parentRequests: { files: readonly string[] | undefined; fresh: boolean }[] = [];
  gate.run = (commit, requested, label, green, options) => {
    const observed = run(commit, requested, label, green, options);
    if (label !== "core-probe" || commit !== parent) return observed;
    parentRequests.push({ files: options?.tooling, fresh: options?.reuseLanding === false });
    return options?.tooling?.includes(covered) ? { commit, run: observed.run, verdict: "held",
      steps: { tooling: "HELD" }, reasons: { tooling: "file-local user-manager hold" }, reason: "file-local user-manager hold" } : observed;
  };
  assert.equal(await cycle(fx), "core");
  assert.deepEqual(readState(repo.layout.state).culprits.map(row => row.commit), [culprit]);
  assert.ok(parentRequests.some(row => row.fresh), "the uncovered file is proved green afresh at the parent");
  assert.ok(parentRequests.every(row => row.files?.length === 1 && row.files[0] === active));
});

test("a fresh tooling receipt for one active file cannot answer a full-selection request", async t => {
  const repo = repository(t), steps = ["tooling"], gate = fakeGate(repo, { all: steps, wide: [] });
  const [a, b] = ["tooling/a.test.ts", "tooling/b.test.ts"];
  const commit = repo.commit({ [a]: "a", [b]: "b" }, "candidate");
  const state = emptyState();
  state.searching = { part: "core", commit, run: "red", start: commit, probes: {} };
  const chains = () => [a, b].map(file => ({ file, before: file, events: [] }));
  const fx = harness(repo, gate);
  const narrow = await probe(fx, state, "core").measure(commit, [], steps, true, chains, [a]);
  assert.deepEqual(narrow.greenCoverage?.tooling, [a]);
  const saved = readState(repo.layout.state);
  assert.deepEqual(Object.values(saved.searching!.probes).map(receipt => receipt.greenCoverage?.tooling), [[a]]);
  const restarted = probe(fx, saved, "core");
  assert.equal((await restarted.measure(commit, [], steps, true, chains, [a])).run, narrow.run);
  assert.equal(restarted.initialReceipt(commit, steps), undefined);
  const full = await restarted.measure(commit, [], steps, true, chains);
  assert.deepEqual(full.greenCoverage?.tooling, [a, b]);
  assert.notEqual(full.run, narrow.run);
  assert.deepEqual(gate.measured.map(row => row.tooling), [[a], [a, b]]);
});

/**
 * A red tooling test b, broken by p and then moved (and, in `after`, edited
 * or moved again), searched with each commit owing the test files its own
 * change reaches under the names it had then.
 */
async function movedRedFile(t: TestContext, history: "moved" | "moved and rewritten" | "moved twice" | "moved on main after the red run") {
  const repo = repository(t);
  let landing: (() => void) | undefined;
  const gate = toolingFilesGate(repo, fakeGate(repo, { all: ["build", "tests", "tooling"] }), () => { const land = landing; landing = undefined; land?.(); });
  const reachOf: Record<string, string[]> = {};
  const fx = harness(repo, gate, { reachEach: (_base, _tip, commits) => commits.map(commit => reachOf[commit]
    ? { reached: ["tooling"], catalogue: ["build", "tests", "tooling"], tooling: reachOf[commit]! } : { reached: ["build"], catalogue: ["build", "tests", "tooling"] }) });
  const body = (state: string, tests = 12) => `import test from "node:test";\n// the b tests\n${Array.from({ length: tests }, (_, k) => `test("b ${state} ${k}", () => {});`).join("\n")}\n// ${state}\n`;
  const [first, second, last] = ["tooling/x/b.test.ts", "tooling/y/b.test.ts", "tooling/z/b.test.ts"];
  repo.commit({ "src.txt": "base\n", [first]: body("works"), "tooling/a.test.ts": "a\n" }, "good");
  await cycle(fx);
  repo.commit({ "c1.txt": "1\n" }, "c1: harmless");
  let p: string, moves: string[];
  if (history === "moved twice") {
    const r1 = repo.commit({ [first]: null, [second]: body("works") }, "r1: moves b");
    reachOf[r1] = [second];
    p = repo.commit({ [second]: body("BROKEN") }, "p: breaks b");
    reachOf[p] = [second];
    const r2 = repo.commit({ [second]: null, [last]: body("BROKEN") }, "r2: moves b again");
    reachOf[r2] = [last];
    moves = [r1, r2];
  } else if (history === "moved on main after the red run") {
    p = repo.commit({ [first]: body("BROKEN") }, "p: breaks b");
    reachOf[p] = [first];
    moves = [];
    // The move lands on main after the core run at p went red, before its search.
    landing = () => { reachOf[repo.commit({ [first]: null, "tooling/w/b.test.ts": body("BROKEN") }, "w: moves b on main")] = ["tooling/w/b.test.ts"]; };
  } else {
    p = repo.commit({ [first]: body("BROKEN") }, "p: breaks b");
    reachOf[p] = [first];
    repo.commit({ "c3.txt": "3\n" }, "c3: harmless");
    const r = repo.commit({ [first]: null, [second]: body("BROKEN") }, "r: moves b");
    reachOf[r] = [second];
    moves = [r];
    if (history === "moved and rewritten") {
      // Most of b rewritten: no longer a rename across the whole range.
      const e = repo.commit({ [second]: body("BROKEN, partly fixed", 30) }, "e: rewrites b");
      reachOf[e] = [second];
    }
  }
  if (history !== "moved on main after the red run") repo.commit({ "c6.txt": "6\n" }, "c6: harmless");
  await cycle(fx);
  const red = history === "moved twice" ? last : history === "moved on main after the red run" ? first : second;
  const state = readState(repo.layout.state);
  assert.deepEqual(state.culprits.map(c => c.commit), [p], `${history}: the commit that broke b, not ${moves.length > 1 ? "one" : "the one"} that moved it`);
  assert.deepEqual(state.culprits[0]!.failures, { tooling: [red] }, "the failure under the red run's name");
  const probes = gate.measured.filter(m => m.label === "core-probe");
  const atP = history === "moved twice" ? second : first;
  assert.ok(probes.some(m => m.commit === p && JSON.stringify(m.tooling) === JSON.stringify([atP])), JSON.stringify(probes.map(m => [m.commit.slice(0, 7), m.tooling])));
  assert.ok(probes.every(m => !m.steps.includes("tooling") || m.tooling), "every tooling probe is narrowed");
  assert.ok(!fx.lines.some(line => line.includes("Selection missed a reach")), "p is kept by the name its owed file had, so no selection defect is reported");
  const names = history === "moved on main after the red run" ? ["tooling/w/b.test.ts"] : [first, ...history === "moved twice" ? [second] : []];
  assert.ok(fx.lines.includes(`tooling: the red files had other names since ${state.core.last_green!.commit.slice(0, 12)}: ${names.join(" ")}`), fx.lines.join("\n"));
  if (history === "moved on main after the red run") {
    const main = repo.git.run(["rev-parse", "refs/heads/main"]);
    assert.ok(probes.some(m => m.commit === main && JSON.stringify(m.tooling) === JSON.stringify(["tooling/w/b.test.ts"])), "newest main runs b under the name main gave it");
    assert.ok(!fx.lines.some(line => line.includes("fixed forward at")), "the move on main is no fix forward");
  }
}

test("a red tooling file moved since it broke is followed to its older name: the commit that broke it is found, not the move", t => movedRedFile(t, "moved"));
test("a red tooling file moved and then rewritten is followed through the commit that moved it", t => movedRedFile(t, "moved and rewritten"));
test("a red tooling file moved twice, broken between the moves, is followed through both", t => movedRedFile(t, "moved twice"));
test("a red tooling file moved on main after the red run is followed to newest main, which is not taken for a fix forward", t => movedRedFile(t, "moved on main after the red run"));

test("a red tooling file that existed on a line but has none of its names there is unmeasured, never green", t => {
  const repo = repository(t);
  const good = repo.commit({ "tooling/b.test.ts": "b\n" }, "good");
  const red = repo.commit({ "tooling/b.test.ts": "BROKEN\n" }, "red");
  const chains = toolingChains(repo.git, good, red, red, ["tooling/b.test.ts"]);
  // A line off the walk's line, where b is gone: the walk never saw that.
  const elsewhere = repo.git.run(["commit-tree", "-p", red, "-m", "elsewhere", repo.git.run(["mktree"], "")]);
  const on = toolingNamesOn(repo.git, chains, elsewhere);
  assert.deepEqual([on.named.size, on.added, on.unmeasured.length], [0, [], 1]);
  assert.match(on.unmeasured[0]!, /tooling\/b\.test\.ts has none of its names/);
  const added = toolingChains(repo.git, good, repo.commit({ "tooling/n.test.ts": "BROKEN\n" }, "adds n"), repo.git.run(["rev-parse", "HEAD"]), ["tooling/n.test.ts"]);
  assert.deepEqual(toolingNamesOn(repo.git, added, red).added, ["tooling/n.test.ts"], "a file the range added after the line is not red there");
});

/**
 * C1 adds a red tooling test, is proved and its revert queued; main moves on
 * and is red again before the revert lands: with a harmless commit, or with
 * C2 breaking a second test file.
 */
async function pendingAdder(t: TestContext, then: "harmless" | "a second culprit") {
  const repo = repository(t);
  const gate = toolingFilesGate(repo, fakeGate(repo, { all: ["build", "tests", "tooling"] }));
  const fx = harness(repo, gate);
  repo.commit({ "src.txt": "base\n", "tooling/a.test.ts": "a\n" }, "good");
  await cycle(fx);
  const c1 = repo.commit({ "tooling/n.test.ts": "BROKEN from the start\n" }, "c1: adds a red test");
  repo.commit({ "c2.txt": "2\n" }, "harmless");
  await cycle(fx);
  assert.deepEqual(readState(repo.layout.state).culprits.map(c => c.commit), [c1]);
  assert.ok(readState(repo.layout.state).culprits[0]!.revert, "c1's revert is pending");
  const c2 = then === "harmless" ? repo.commit({ "e.txt": "e\n" }, "e: harmless") : repo.commit({ "tooling/a.test.ts": "BROKEN\n" }, "c2: breaks a");
  repo.commit({ "f.txt": "f\n" }, "f: harmless");
  const tip = repo.git.run(["rev-parse", "HEAD"]);
  await cycle(fx);
  assert.ok(!fx.lines.some(line => line.includes("the tip could not be measured again")), fx.lines.join("\n"));
  assert.ok(!fx.lines.some(line => line.includes("has none of its names")), "c1's own revert explains n's absence");
  if (then === "harmless") assert.ok(fx.lines.some(line => line.includes(`red at ${tip.slice(0, 12)} is explained`)), fx.lines.join("\n"));
  else {
    const culprits = readState(repo.layout.state).culprits;
    assert.deepEqual(culprits.map(c => c.commit), [c1, c2], "a's breaker is found while c1's revert is pending");
    assert.deepEqual(culprits[1]!.failures, { tooling: ["tooling/a.test.ts"] });
  }
}

test("a red tooling file a pending culprit added is not red on a line that reverts it: the red is explained", t => pendingAdder(t, "harmless"));
test("a red tooling file a pending culprit added does not stop the search for another red file", t => pendingAdder(t, "a second culprit"));

test("toolingNamesOn: a line that reverts the commit adding a red file has it as added, not unmeasured", t => {
  const repo = repository(t);
  const good = repo.commit({ "tooling/a.test.ts": "a\n" }, "good");
  const c1 = repo.commit({ "tooling/t.test.ts": "BROKEN\n" }, "c1: adds t");
  const tip = repo.commit({ "x.txt": "x\n" }, "tip");
  const chains = toolingChains(repo.git, good, tip, tip, ["tooling/t.test.ts"]);
  const line = repo.git.run(["commit-tree", "-p", tip, "-m", "tip without c1", repo.git.run(["rev-parse", `${good}^{tree}`])]);
  assert.deepEqual(toolingNamesOn(repo.git, chains, line, [c1]), { named: new Map(), added: ["tooling/t.test.ts"], unmeasured: [] });
  assert.equal(toolingNamesOn(repo.git, chains, line).unmeasured.length, 1, "without the line's reverts the absence is unexplained");
});

test("a red tooling file a later commit added is not red before it, and is found at the commit that added it", async t => {
  const repo = repository(t);
  const gate = toolingFilesGate(repo, fakeGate(repo, { all: ["build", "tests", "tooling"] }));
  const fx = harness(repo, gate);
  repo.commit({ "src.txt": "base\n", "tooling/a.test.ts": "a\n" }, "good");
  await cycle(fx);
  repo.commit({ "c1.txt": "1\n" }, "c1: harmless");
  const n = repo.commit({ "tooling/n.test.ts": "BROKEN from the start\n" }, "n: adds a red test");
  repo.commit({ "c3.txt": "3\n" }, "c3: harmless");
  await cycle(fx);
  assert.deepEqual(readState(repo.layout.state).culprits.map(c => c.commit), [n]);
  const before = gate.measured.filter(m => m.label === "core-probe" && m.commit !== n && m.steps.includes("tooling") && !repo.git.ok(["merge-base", "--is-ancestor", n, m.commit]));
  assert.deepEqual(before, [], "a line without the file runs no tooling probe");
});

test("an aimed search runs only the tooling files beyond a standing culprit's own", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo, { all: ["build", "tests", "tooling"] });
  const fx = harness(repo, gate);
  repo.commit({ "src.txt": "base\n", ...testFiles }, "good");
  await cycle(fx);
  const x = repo.commit({ "RED/tooling": "", "LOG/tooling-raw": toolingRaw(["a"]) }, "x: breaks a\n\nPart of #900");
  repo.commit({ "m.txt": "m\n" }, "m: harmless");
  const y = repo.commit({ "LOG/tooling-raw": toolingRaw(["a", "b"]) }, "y: breaks b too");
  repo.commit({ "z.txt": "z\n" }, "z: harmless");
  // x stands, fixed forward on its own failure, a.
  const seeded = readState(repo.layout.state);
  seeded.culprits.push({ commit: x, part: "core", steps: ["tooling"], run: "seed", found_at: new Date(2026, 10, 6).toISOString(), revert: null, failures: { tooling: files("a") }, found_on: x });
  writeState(repo.layout.state, seeded);
  await cycle(fx);
  assert.deepEqual(readState(repo.layout.state).culprits.map(c => c.commit), [x, y]);
  const probes = gate.measured.filter(m => m.label === "core-probe");
  assert.ok(probes.length && probes.every(m => JSON.stringify(m.tooling) === JSON.stringify(files("b"))), JSON.stringify(probes.map(m => m.tooling)));
});

test("the recorded tooling red narrows every probe to the worker-memory failure", async t => {
  const bytes = gunzipSync(readFileSync(fileInput(new URL("./fixtures/tooling-red-1377.raw.log.gz", import.meta.url))));
  assert.equal(createHash("sha256").update(bytes).digest("hex"), "37202208a4e875e83d5a3e4cb1c0cef72321cb235ea7eb6cbff1f91ea1d0e61a");
  const raw = bytes.toString("utf8"), failed = "tooling/census/worker-memory.test.ts", interrupted = "tooling/gate/owed.test.mjs";
  const identity = (log: string) => readFailureIdentities("red", ["tooling"], path => path === join("red", TOOLING_RAW_LOG) ? log : null);
  assert.deepEqual(identity(raw), { tooling: [failed] });
  const withoutPressure = raw.replace(/^PressureError: resident case .*\/tooling\/gate\/owed\.test\.mjs completed beside system-pressure; .*\n/m, "");
  assert.notEqual(withoutPressure, raw);
  assert.deepEqual(identity(withoutPressure), { tooling: [failed, interrupted] });

  const repo = repository(t);
  const gate = fakeGate(repo, { all: ["build", "tests", "tooling"] });
  const fx = harness(repo, gate);
  repo.commit({ [failed]: "pass\n", [interrupted]: "pass\n", "tooling/gate/unicode-version.test.ts": "todo\n" }, "good");
  await cycle(fx);
  const red = repo.commit({ [failed]: "fail\n", "RED/tooling": "", "LOG/tooling-raw": raw }, "worker-memory fails");
  repo.commit({ "unrelated.txt": "unchanged tests\n" }, "unrelated");
  await cycle(fx);
  const probes = gate.measured.filter(m => m.label === "core-probe" && m.steps.includes("tooling"));
  assert.ok(probes.length > 0);
  assert.deepEqual(probes.map(m => m.tooling), probes.map(() => [failed]));
  assert.deepEqual(readState(repo.layout.state).culprits.map(c => c.commit), [red]);
});

test("a red tooling run that names no failed file runs the whole step in its probes, and says so", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo, { all: ["build", "tests", "tooling"] });
  const fx = harness(repo, gate);
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  const b = repo.commit({ "RED/tooling": "" }, "b: breaks tooling, with no times report");
  repo.commit({ "c.txt": "c\n" }, "c: harmless");
  await cycle(fx);
  assert.deepEqual(readState(repo.layout.state).culprits.map(c => c.commit), [b]);
  assert.ok(gate.measured.filter(m => m.label === "core-probe").every(m => m.tooling === undefined));
  assert.ok(fx.lines.some(line => line.includes("names no failed test file in tooling-tests.raw.log; the probes run the whole step")), fx.lines.join("\n"));
});

test("a records run that adds test262 fail rows names them in a task line, with their full list beside the run", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const record = "results/test262/c/language.tsv", fail = "test/language/expressions/class/a.js", pass = "test/language/statements/for/b.js";
  const recorder: Recorder = (tree, _pin, run) => {
    const rows = [
      { kind: "test262", record, case: fail, key: fail, before: null, after: `${fail}\tfail\tuncaught Test262Error: #1`, sources: "0".repeat(64) },
      { kind: "test262", record, case: pass, key: pass, before: null, after: `${pass}\tpass\t`, sources: "0".repeat(64) },
    ];
    mkdirSync(join(tree, dirname(record)), { recursive: true });
    writeFileSync(join(tree, record), `# a test262 record\n${rows.map(row => row.after).join("\n")}\n`);
    writeFileSync(join(run, DELTA_FILE), serializeDelta({ version: 1, commit: null, headers: {}, rows }));
    return { status: 0, output: "" };
  };
  const fx = harness(repo, gate, { recorder });
  const commit = repo.commit({ "LOG/typescript-c": `  pending: ${fail} is not recorded in ${record} yet: fail: uncaught Test262Error: #1\n` }, "a case runs now");
  assert.equal(await cycle(fx), "core");
  await recordAndApply(fx);
  const state = readState(repo.layout.state), list = join(state.core.last_green!.run, TEST262_NEW_FAILS);
  const line = `- test262 records at ${commit.slice(0, 12)} added 1 fail row(s), cases that run now and fail, any of which may be a refusal turned wrong: `
    + `${record}: test/language/expressions 1. The full list is ${list}.`;
  assert.ok(fx.lines.includes(`TASK for an issue: ${line}`), fx.lines.join("\n"));
  assert.ok(state.tasks.some(task => task.line === line), "the task line is kept in the full check's status");
  assert.equal(readFileSync(list, "utf8"), `${record}\t${fail}\tuncaught Test262Error: #1\n`, "the full list names the one fail row, not the new pass");
});

test("a compiler-only change starts native observation refresh with zero pending or accepted rows",async t=>{
  const repo=repository(t),record="results/memory-census/tree-teardown.json",producer="compiler/core/src/hir/memory/build.rs";
  repo.commit({[producer]:"before\n",[record]:'{"home":"frame"}\n',"LOG/records":refreshLine("memory-census","tree-teardown",record)+"\n"},"current observation");
  const commit=repo.commit({[producer]:"after\n"},"change only the stage-2 producer");
  assert.deepEqual(repo.git.run(["diff","--name-only",`${commit}^`,commit]).split("\n"),[producer]);
  const gate=fakeGate(repo,{all:["build","tests","records"],wide:[]});let nativeRuns=0;
  const recorder=recording({[record]:'{"home":"heap"}\n'},(_tree,pin)=>{nativeRuns++;assert.ok(existsSync(pin));return {status:0,output:"native observation rederived\n"};});
  const fx=harness(repo,gate,{recorder});
  assert.equal(await cycle(fx),"core");
  assert.deepEqual(readState(repo.layout.state).core.last_green?.listed,{pending:0,accepted:0,refresh:1});
  assert.ok(fx.units.running(recordsUnitName("core")),"refresh-only logs start the records unit");
  await recordAndApply(fx);assert.equal(nativeRuns,1);
  const submitted=readState(repo.layout.state).core.records?.submitted;assert.ok(submitted);
  assert.equal(repo.git.run(["show",`${submitted}:${record}`]),'{"home":"heap"}');
  assert.ok(fx.lines.some(line=>line.includes("0 pending case(s) and 0 accepted change(s) and 1 native refresh request(s)")));
});

test("a green run that listed pending cases records them, commits exactly the records on main and submits the commit", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const recorder = recording({ "results/oracle-counts/tests/programs/new-case.json": "{\"cases\": 3}\n" }, (tree, pin, run, part) => {
    assert.equal(part, "core", "the core's green run records the core's kinds");
    assert.ok(existsSync(pin), "the recorder runs with the run's pin");
    writeFileSync(join(tree, "scratch-output.txt"), "not a record\n");
    writeFileSync(join(run, RECORDER_LOG), "record-pending: 1 row(s) recorded\n");
    return { status: 0, output: "" };
  });
  const fx = harness(repo, gate, { recorder });
  const commit = repo.commit({ "LOG/typescript-c": "  pending: tests/programs/new-case is not recorded in results/oracle-counts/tests/programs/new-case.json yet\n" }, "a new case");
  assert.equal(await cycle(fx), "core");
  assert.ok(fx.units.running(recordsUnitName("core")), "the core's green run starts the core's records unit");
  assert.equal(readState(repo.layout.state).core.records?.submitted, null, "nothing lands before it ends");
  assert.equal(readState(repo.layout.state).core.records?.outcome, "recording");
  await recordAndApply(fx);
  const state = readState(repo.layout.state);
  assert.equal(state.core.records?.outcome, "submitted");
  assert.equal(state.core.last_green?.commit, commit);
  assert.deepEqual(state.core.last_green?.listed, { pending: 1, accepted: 0 }, "the green run keeps what its checks listed");
  assert.equal(state.core.records?.commit, commit);
  assert.equal(state.wide.records, undefined, "the wide part records only after its own green run");
  const records = state.core.records!.submitted!;
  assert.ok(records, state.core.records?.result);
  assert.deepEqual(fx.submitted, [{ commit: records, first: false }]);
  assert.equal(repo.git.run(["rev-parse", `${records}^`]), commit);
  assert.deepEqual(repo.git.run(["diff", "--name-only", commit, records]).split("\n"), ["results/oracle-counts/tests/programs/new-case.json"], "only what the recorder wrote under the records");
  assertMessage(repo.git, records, /^records: the pending and accepted rows at /, /--apply\nmerged their delta case by case on main /, /1 row\(s\) applied, 0 already recorded, 0 skipped/);
  assert.ok(fx.lines.some(line => line.includes("TASK") && line.includes("scratch-output.txt")), "what it wrote elsewhere is named");
  assert.deepEqual([state.core.records?.delta, state.core.records?.attempts, state.core.records?.base, state.core.records?.settled],
    [join(state.core.last_green!.run, DELTA_FILE), 1, commit, undefined], "the delta, kept in the run's folder, is followed until it lands");
  const pin = join(repo.root, "pins", commit.slice(0, 12));
  assert.equal(JSON.parse(readFileSync(join(pin, "provenance.json"), "utf8")).sha, commit);

  // The same verified commit is never recorded twice.
  await cycle(fx);
  assert.equal(fx.submitted.length, 1);

  // The landing check lands it, rebased: its ref goes.
  const ref = `refs/full-check/records/${commit.slice(0, 12)}`;
  assert.equal(repo.git.commit(ref), records);
  repo.commit({ "unrelated.txt": "x\n" }, "another landing");
  repo.git.run(["cherry-pick", records]);
  await cycle(fx);
  assert.equal(repo.git.commit(ref), null);
});

const NEW_CASE = { "LOG/typescript-c": "  pending: tests/programs/new-case is not recorded in results/oracle-counts/tests/programs/new-case.json yet\n" };
const newCase = () => recording({ "results/oracle-counts/tests/programs/new-case.json": "{\"cases\": 3}\n" });
const answer = (state: "landed" | "refused" | "held" | "withdrawn", message: string, tip?: string) => ({ state, at: "2026-11-06T12:00:00.000Z", message, ...(tip ? { tip } : {}) });

for (const mode of ["same source", "only withheld", "source changed", "generator changed", "owner fix", "fix after measurement",
  "owner fix reverted before measurement", "owner fix reverted after measurement", "owner fix restored", "owner inverse names its issue",
  "source reverted during landing", "owner fix reverted during landing", "owner fix abbreviated inverse during landing", "eligible shard skipped at apply"] as const) {
  test(`records apply after restart with an oracle hold: ${mode}`, async t => {
    const repo = diskRepository(t), gate = fakeGate(repo), units = stubUnits();
    const fixture = "tests/programs/withheld", source = `${fixture}/src/main.ts`;
    const shard = `results/oracle-counts/${fixture}.json`, generator = "results/oracle-counts/_generator.json";
    const good = "results/memory-census/independent.json", at = "2026-11-06T12:00:00.000Z";
    const original = "export const value = 1;\n";
    const culprit = repo.commit({[source]: original, [generator]: "first\n"}, "original source");
    const digest = (commit: string) => oracleSourceDigests(repo.git.cwd, [fixture], {commit, env: repo.git.env}).get(fixture)!;
    const recorder: Recorder = (_tree, _pin, run, _part, commit) => {
      const rows = [{kind: "oracle-counts", record: shard, case: fixture, key: fixture, before: null, after: "{\"new provenance\":true}\n", sources: digest(commit)}];
      if (mode !== "only withheld") rows.push({kind: "memory-census", record: good, case: "independent", key: "independent", before: null, after: "{}\n", sources: "0".repeat(64)});
      writeFileSync(join(run, DELTA_FILE), serializeDelta({version: 1, commit, rows, headers: {}}));
      return {status: 0, output: ""};
    };
    const now = new Date("2026-11-06T12:02:00.000Z");
    const fix = () => repo.commit({"compiler-source.txt": "repair\n"}, "fix compiled comparison\n\nFixes #490");
    const onlyInverse = mode === "owner inverse names its issue";
    const abbreviatedReplay = mode === "owner fix abbreviated inverse during landing";
    const ownerFix = mode === "owner fix" || mode.startsWith("owner fix reverted") || mode === "owner fix restored" ||
      onlyInverse || abbreviatedReplay ? fix() : null;
    const abbreviatedInverse = (target: string) => repo.commit({"compiler-source.txt": null},
      `Revert compiled comparison\n\nThis reverts commit ${target.slice(0, 10)} to restore compiler outcomes.\n\nPart of #490`);
    const state = readState(repo.layout.state);
    const evidence = join(repo.layout.runs, "proof", "llvm.log");
    const foundOn = onlyInverse ? ownerFix! : culprit;
    state.withheld_records = [{fixture, shard, sources: digest(culprit), culprit, found_on: foundOn, at, issue: 490, notice: "sent",
      failures: [{step: "llvm", backend: "llvm", evidence, ceiling: {observed: 24, limit: 23}}]}];
    writeState(repo.layout.state, state);
    if (onlyInverse) abbreviatedInverse(ownerFix!);
    if (mode === "owner fix reverted before measurement") repo.git.run(["revert", "--no-edit", ownerFix!]);
    if (mode === "owner fix restored") {
      abbreviatedInverse(ownerFix!);
      repo.git.run(["revert", "--no-edit", "HEAD"]);
    }
    const changedSource = mode === "source changed" || mode === "source reverted during landing" || mode === "eligible shard skipped at apply";
    const measured = repo.commit({...NEW_CASE,
      ...(changedSource ? {[source]: "export const value = 2;\n"} : {}),
      ...(mode === "generator changed" ? {[generator]: "second\n"} : {}),
    }, "later source");
    const fx = harness(repo, gate, {recorder, units, now});
    assert.equal(await cycle(fx), "core");
    if (mode === "fix after measurement") fix();
    if (mode === "owner fix reverted after measurement") repo.git.run(["revert", "--no-edit", ownerFix!]);
    const applier: Applier | undefined = mode === "eligible shard skipped at apply" ? (tree, input, log) => {
      const delta = parseDelta(readFileSync(input, "utf8"));
      const remaining = join(dirname(log), "skip-shard.json");
      writeFileSync(remaining, serializeDelta({...delta, rows: delta.rows.filter(row => row.record !== shard)}));
      return applyEveryRow(tree, remaining, log);
    } : undefined;
    const restarted = harness(repo, gate, {recorder, units, now, applier});
    await recordAndApply(restarted);
    assert.deepEqual(restarted.told, [], "a sent notice is not repeated");
    const after = readState(repo.layout.state), records = after.core.records!;
    const ownerFixEligible = mode === "owner fix" || mode === "owner fix restored" || mode === "owner fix reverted during landing" || abbreviatedReplay;
    const eligible = changedSource || mode === "generator changed" || ownerFixEligible;
    assert.equal(records.commit, measured);
    assert.equal(after.withheld_records?.length, 1, "local apply leaves the original hold in state");
    assert.match(readFileSync(records.delta!, "utf8"), /new provenance/, "the recorder's original delta still contains the row");
    if (!eligible) {
      const log = readFileSync(join(dirname(records.delta!), "record-pending.apply-1.log"), "utf8");
      assert.ok(log.includes(`Withheld ${fixture} (${shard}), owner issue #490`), log);
      assert.ok(log.includes(evidence), log);
      const status = fullCheckStatus(after, {main: measured, verified: measured, unverified: [], landedAt: () => at, controller: null, count: null, now});
      assert.deepEqual(status.withheld_records, [{...state.withheld_records[0], age_s: 120}]);
      assert.match(statusText(status), /withheld tests\/programs\/withheld .*owner issue #490, 2 min ago.*llvm \(24 partials, ceiling 23\)/);
    }
    if (mode === "only withheld") {
      assert.equal(records.outcome, "nothing");
      assert.equal(records.submitted, null);
    } else {
      assert.ok(records.submitted, records.result);
      const wroteShard = eligible && mode !== "eligible shard skipped at apply";
      assert.equal(repo.git.try(["show", `${records.submitted}:${shard}`]).status === 0, wroteShard);
      assert.equal(repo.git.run(["show", `${records.submitted}:${good}`]), "{}");
      const git = {root: repo.dir, env: repo.git.env};
      const sourceReverted = mode === "source reverted during landing";
      const fixReverted = mode === "owner fix reverted during landing" || abbreviatedReplay;
      if (sourceReverted) repo.commit({[source]: original}, `Revert fixture edit\n\nThis reverts commit ${measured}.`);
      if (fixReverted) {
        const beforeInverse = rebaseOnto(git, measured, records.submitted);
        assert.ok("tip" in beforeInverse);
        assert.equal(beforeInverse.tip, records.submitted, "the owner fix still qualifies when submitted");
        if (abbreviatedReplay) abbreviatedInverse(ownerFix!);
        else repo.git.run(["revert", "--no-edit", ownerFix!]);
        assert.equal(digest("HEAD"), digest(measured), "the compiler-only inverse leaves the oracle identity unchanged");
      }
      const base = repo.git.run(["rev-parse", "refs/heads/main"]);
      const replay = rebaseOnto(git, base, records.submitted);
      assert.ok("tip" in replay, JSON.stringify(replay));
      if (sourceReverted || fixReverted) assert.deepEqual(replay.leftPending, [fixture]);
      if (fixReverted) {
        assert.deepEqual(replay.missingOwnerFixes, {[fixture]: 490});
        assert.match(repo.git.run(["log", "-1", "--format=%B", replay.tip]), /Oracle-left-pending: tests\/programs\/withheld \(owner fix for #490 no longer qualifies/);
      }
      repo.git.run(["merge", "--ff-only", "-q", replay.tip]);
      restarted.queue.answers.set(records.submitted, {...answer("landed", "LANDED", replay.tip), commits: [replay.tip]});
      const settled = harness(repo, gate, {recorder, units, now, queue: restarted.queue});
      await cycle(settled);
      const landedShard = wroteShard && !sourceReverted && !fixReverted;
      assert.equal(repo.git.try(["show", `refs/heads/main:${shard}`]).status === 0, landedShard);
      assert.equal(repo.git.run(["show", `refs/heads/main:${good}`]), "{}");
      assert.equal(readState(repo.layout.state).withheld_records?.length, landedShard ? 0 : 1);
      if (sourceReverted || fixReverted) {
        assert.ok(units.running(recordsUnitName("core")), "the next green core records the original identity again");
        await recordAndApply(settled);
        const again = readState(repo.layout.state).core.records!;
        assert.equal(again.submitted, null, "the old shard cannot be submitted again");
        assert.match(again.result, /1 withheld/);
      }
    }
  });
}

for (const outcome of ["landed", "withdrawn", "waiting"] as const) {
  test(`a green core refreshes its previous records landing after the run: ${outcome}`, async t => {
    const repo = repository(t), gate = fakeGate(repo);
    const fx = harness(repo, gate, { recorder: newCase() });
    const first = repo.commit(NEW_CASE, "the first pending case");
    assert.equal(await cycle(fx), "core");
    await recordAndApply(fx);
    const previous = readState(repo.layout.state).core.records!;
    assert.equal(fx.queue.answer(previous.submitted!), "waiting");
    const next = repo.commit({ "later.txt": "another change\n" }, "another green core owes rows");
    const run = gate.run.bind(gate);
    gate.run = (commit, steps, label, ...rest) => {
      assert.equal(fx.queue.answer(previous.submitted!), "waiting", "the cycle saw it waiting before the core");
      if (outcome !== "waiting") fx.queue.answers.set(previous.submitted!, answer(outcome, "answered while the core ran", previous.submitted!));
      return run(commit, steps, label, ...rest);
    };
    assert.equal(await cycle(fx), "core");
    const current = readState(repo.layout.state).core.records!;
    if (outcome === "waiting") {
      assert.equal(current.commit, first);
      assert.equal(current.submitted, previous.submitted);
      assert.equal(current.settled, undefined);
      assert.equal(fx.units.specs.length, 1, "a waiting delta still prevents duplicate recording");
      assert.ok(!fx.units.running(recordsUnitName("core")));
    } else {
      assert.ok(fx.lines.some(line => line.includes(`records ${previous.submitted!.slice(0, 12)}`) && line.includes(outcome === "landed" ? "landed as" : "withdrawn:")), fx.lines.join("\n"));
      assert.equal(current.commit, next, "the new rows record in the cycle whose core observed the answer");
      assert.equal(current.outcome, "recording");
      assert.equal(fx.units.specs.length, 2);
      assert.ok(fx.units.running(recordsUnitName("core")));
    }
  });
}

test("rows recorded at a commit land as a records commit on main as it is when they are applied", async t => {
  const repo = repository(t);
  let landed = "";
  // A records run takes hours, and main moves on while it runs, in the same records.
  const recorder = recording({ "results/oracle-counts/tests/programs/new-case.json": "{\"cases\": 3}\n" }, () => {
    landed = repo.commit({ "results/oracle-counts/tests/programs/other.json": "{\"cases\": 1}\n", "elsewhere.txt": "x\n" }, "landed while the records ran");
    return { status: 0, output: "" };
  });
  const fx = harness(repo, fakeGate(repo), { recorder });
  const commit = repo.commit(NEW_CASE, "a new case");
  assert.equal(await cycle(fx), "core");
  await recordAndApply(fx);
  const records = readState(repo.layout.state).core.records!;
  assert.equal(records.commit, commit);
  assert.equal(repo.git.run(["rev-parse", `${records.submitted}^`]), landed, "its parent is main, not the commit its rows were recorded at");
  assert.deepEqual(repo.git.run(["diff", "--name-only", landed, records.submitted!]).split("\n"), ["results/oracle-counts/tests/programs/new-case.json"]);
  assert.deepEqual([records.base, records.attempts], [landed, 1]);
});

test("a records commit the landing check refused is applied again on the newest main and submitted; a landed one is settled", async t => {
  const repo = repository(t);
  const fx = harness(repo, fakeGate(repo), { recorder: newCase() });
  const commit = repo.commit(NEW_CASE, "a new case");
  assert.equal(await cycle(fx), "core");
  await recordAndApply(fx);
  const first = readState(repo.layout.state).core.records!.submitted!;
  // Refused as 4815f13f5 was, for a conflict with a commit that landed first.
  fx.queue.answers.set(first, answer("refused", `${first.slice(0, 12)} conflicts with main in results/benchmarks/c/outcomes.tsv`));
  assert.equal(await cycle(fx), "idle", "on the main it was made on, the same rows would be refused the same way");
  assert.equal(fx.submitted.length, 1);
  assert.equal(readState(repo.layout.state).core.records!.outcome, "failed", "refused, it is out of the queue, waiting to be applied again");
  const moved = repo.commit({ "elsewhere.txt": "x\n" }, "main moves on");
  assert.equal(await cycle(fx), "records", "applied again first, before the core takes the new main");
  const again = readState(repo.layout.state).core.records!;
  assert.deepEqual([again.attempts, again.base, again.answer, again.settled, again.outcome], [2, moved, undefined, undefined, "submitted"]);
  assert.equal(repo.git.run(["rev-parse", `${again.submitted}^`]), moved, "made on the newest main");
  assert.deepEqual(fx.submitted.map(one => one.commit), [first, again.submitted]);
  assert.equal(repo.git.commit(`refs/full-check/records/${commit.slice(0, 12)}`), again.submitted, "kept reachable until it lands");
  assert.ok(fx.lines.some(line => line.includes(`refused: ${first.slice(0, 12)} conflicts with main`) && line.includes(`applied again on main ${moved.slice(0, 12)}`)), fx.lines.join("\n"));
  // While those rows wait, the core's next green run does not record them a second time.
  assert.equal(await cycle(fx), "core");
  assert.equal(fx.submitted.length, 2);
  assert.ok(fx.lines.some(line => line.includes(`the core rows recorded at ${commit.slice(0, 12)} still wait for the landing check`)), fx.lines.join("\n"));
  fx.queue.answers.set(again.submitted!, answer("landed", "LANDED", "f".repeat(40)));
  await cycle(fx);
  const landed = readState(repo.layout.state).core.records!;
  assert.deepEqual([landed.result, landed.answer?.state, typeof landed.settled, landed.outcome], ["landed as ffffffffffff", "landed", "string", "landed"]);
  // Settled, nothing more is followed; the next green run that lists cases records them.
  repo.commit({ "later.txt": "x\n" }, "later");
  assert.equal(await cycle(fx), "core");
  await recordAndApply(fx);
  assert.equal(fx.submitted.length, 3);
  assert.equal(readState(repo.layout.state).core.records!.attempts, 1);
});

test("a held records commit is withdrawn and replaced; past its attempts, a records commit is a task and its rows stay pending", async t => {
  const repo = repository(t);
  const fx = harness(repo, fakeGate(repo), { recorder: newCase() });
  const commit = repo.commit(NEW_CASE, "a new case");
  await cycle(fx);
  await recordAndApply(fx);
  const first = readState(repo.layout.state).core.records!.submitted!;
  fx.queue.answers.set(first, answer("held", "held: the check could not finish"));
  assert.equal(await cycle(fx), "records", "a held one is applied again at once");
  assert.deepEqual(fx.withdrawn, [first], "withdrawn first, so a retry by hand cannot land it behind its replacement");
  for (let attempt = 2; attempt < RECORDS_ATTEMPTS; attempt++) {
    fx.queue.answers.set(readState(repo.layout.state).core.records!.submitted!, answer("refused", "red: tooling FAIL"));
    repo.commit({ [`moved-${attempt}.txt`]: "x\n" }, `main moves on ${attempt}`);
    assert.equal(await cycle(fx), "records");
  }
  const last = readState(repo.layout.state).core.records!;
  assert.equal(last.attempts, RECORDS_ATTEMPTS);
  fx.queue.answers.set(last.submitted!, answer("refused", "red: tooling FAIL"));
  repo.commit({ "moved-last.txt": "x\n" }, "main moves on again");
  // What the records are as the core starts, before its green run records anew.
  const run = fx.gate.run.bind(fx.gate);
  let atCore: string | undefined;
  fx.gate.run = (at, steps, label) => { atCore ??= readState(repo.layout.state).core.records?.outcome; return run(at, steps, label); };
  assert.equal(await cycle(fx), "core", "not applied again: the core takes the new main");
  assert.equal(atCore, "given-up");
  const given = readState(repo.layout.state);
  assert.ok(given.tasks.some(one => one.line === `- The full check's core records of ${commit.slice(0, 12)} did not land: refused: red: tooling FAIL; `
    + `not applied again: ${RECORDS_ATTEMPTS} attempt(s) made. Their rows stay pending for the next records run; see ${dirname(last.delta!)}.`), JSON.stringify(given.tasks));
  // Settled, its cases are recorded anew by the core's green run on the new main.
  assert.equal(given.core.records!.commit, repo.git.commit("refs/heads/main"));
  await recordAndApply(fx);
  assert.equal(fx.submitted.length, RECORDS_ATTEMPTS + 1);
  assert.equal(readState(repo.layout.state).core.records!.attempts, 1);
});

test("an attempt that failed waits for main to move, and a records commit the queue lost is submitted again at once", async t => {
  const repo = repository(t);
  let fail = true;
  const applier: Applier = (tree, delta, log) => {
    if (!fail) return applyEveryRow(tree, delta, log);
    writeFileSync(log, "record-pending --apply: a broken main\n");
    return { status: 1, output: "record-pending --apply: a broken main\n" };
  };
  const fx = harness(repo, fakeGate(repo), { recorder: newCase(), applier });
  repo.commit(NEW_CASE, "a new case");
  assert.equal(await cycle(fx), "core");
  await recordAndApply(fx);
  let records = readState(repo.layout.state).core.records!;
  assert.match(records.result, /^record-pending\.ts --apply exited 1 on main [0-9a-f]{12} \(attempt 1\); see .*record-pending\.apply-1\.log$/);
  assert.deepEqual([records.submitted, records.settled, fx.submitted.length, records.outcome], [null, undefined, 0, "failed"]);
  fail = false;
  assert.equal(await cycle(fx), "idle", "the same main would fail the same way");
  repo.commit({ "elsewhere.txt": "x\n" }, "main moves on");
  assert.equal(await cycle(fx), "records");
  records = readState(repo.layout.state).core.records!;
  assert.deepEqual([records.attempts, fx.submitted.map(one => one.commit)], [2, [records.submitted]]);
  // The landing queue loses it (its state cleared by hand, say).
  fx.submitted.length = 0;
  assert.equal(await cycle(fx), "records", "on the same main, at once");
  assert.ok(fx.lines.some(line => line.includes("the landing queue has no record of it")), fx.lines.join("\n"));
  assert.equal(readState(repo.layout.state).core.records!.attempts, 3);
});

test("a recorder that leaves records and no delta lands nothing, and is a task", async t => {
  const repo = repository(t);
  const recorder: Recorder = tree => { mkdirSync(join(tree, "results"), { recursive: true }); writeFileSync(join(tree, "results/a.tsv"), "row\n"); return { status: 0, output: "" }; };
  const fx = harness(repo, fakeGate(repo), { recorder });
  repo.commit(NEW_CASE, "a new case");
  await cycle(fx);
  recordIn(fx);
  assert.equal(await cycle(fx), "idle", "nothing to apply: the cycle goes on");
  const state = readState(repo.layout.state);
  assert.deepEqual([state.core.records?.result, state.core.records?.outcome, state.core.records?.delta, fx.submitted.length], ["wrote 1 record file(s) and no delta", "failed", undefined, 0]);
  assert.ok(state.tasks.some(one => one.line.includes("wrote records and no delta")), JSON.stringify(state.tasks));
});

test("the core runs on each new main while a records unit records, and the rows land on the newest main once it ends", async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate, { recorder: newCase() });
  const commit = repo.commit(NEW_CASE, "a new case");
  assert.equal(await cycle(fx), "core");
  const unit = recordsUnitName("core");
  assert.ok(fx.units.running(unit));
  const second = repo.commit({ "b.txt": "b\n" }, "lands while the records run");
  assert.equal(await cycle(fx), "core", "the core takes the new main at once");
  const third = repo.commit({ "c.txt": "c\n" }, "and another");
  assert.equal(await cycle(fx), "core");
  assert.deepEqual(gate.measured.filter(m => m.label === "core").map(m => m.commit), [commit, second, third]);
  assert.equal(verified(repo), third);
  assert.equal(fx.units.specs.length, 1, "the later green runs record nothing while the unit records");
  assert.ok(fx.lines.some(line => line.includes(`the core rows at ${commit.slice(0, 12)} are still being recorded in ${unit}`)), fx.lines.join("\n"));
  assert.equal(await cycle(fx), "idle", "nothing else is due while it records");
  // The unit recorded in the core's records tree at the run's commit, on that tree's own code, while the gate's tree moved on.
  const spec = fx.units.specs[0]!;
  assert.deepEqual([spec.cwd, spec.command.slice(1, 3)], [repo.layout.records.core, [join(repo.layout.records.core, "tooling/full-check/service.ts"), "--record=core"]]);
  assert.equal(new Git(repo.layout.records.core, repo.git.env).commit("HEAD"), commit);
  assert.equal(new Git(repo.layout.tree, repo.git.env).commit("HEAD"), third);
  await recordAndApply(fx);
  const records = readState(repo.layout.state).core.records!;
  assert.equal(records.commit, commit, "recorded at the run's commit");
  assert.equal(repo.git.run(["rev-parse", `${records.submitted}^`]), third, "applied on the newest main, in the records tree");
  assert.equal(new Git(repo.layout.records.core, repo.git.env).commit("HEAD"), records.submitted);
  assert.equal(typeof records.job?.ended, "string", "its outcome was read");
});

test("a controller that restarts while a records unit records adopts it by name, and starts no second one", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  repo.commit(NEW_CASE, "a new case");
  assert.equal(await cycle(harness(repo, gate, { recorder: newCase(), units })), "core");
  const { job, run } = readState(repo.layout.state).core.records!;
  assert.deepEqual(job, { unit: recordsUnitName("core"), outcome: join(run!, RECORDS_OUTCOME), at: job!.at, starts: 1, guard: {hours: 8, fallback: true} }, "the state names the unit, its outcome and its wall budget");
  // The controller stops and a new one starts on its state; the unit runs on.
  const after = harness(repo, gate, { recorder: newCase(), units });
  assert.equal(await cycle(after), "idle");
  const moved = repo.commit({ "b.txt": "b\n" }, "lands while the records run");
  assert.equal(await cycle(after), "core");
  assert.equal(units.specs.length, 1, "no second records unit");
  // It ends while no controller runs: the next one reads its outcome and lands its rows.
  recordIn(after);
  const next = harness(repo, gate, { units });
  assert.equal(await cycle(next), "records");
  assert.equal(next.submitted.length, 1);
  assert.equal(repo.git.run(["rev-parse", `${next.submitted[0]!.commit}^`]), moved);
});

function recordsDuration(runs: string, name: string, startedAt: string, endedAt: string, status = 0, summary?: string): string {
  const run = join(runs, name);
  writeOutcome(join(run, RECORDS_OUTCOME), { status, files: [], refused: [], startedAt }, new Date(endedAt));
  if (summary) writeFileSync(join(run, RECORDER_LOG), summary + "\n");
  return run;
}

test("the records wall guard keeps its measured budget without ratcheting past the ceiling", t => {
  const { layout } = repository(t);
  assert.deepEqual(recordsWallGuard(layout.runs), { hours: 8, fallback: true });
  const started = "2026-11-06T00:00:00Z";
  const summary = "record-pending: 301 row(s) recorded, 1 problem(s); nothing is committed";
  recordsDuration(layout.runs, "core-interrupted", started, "2026-11-06T23:00:00Z", 1);
  const held = recordsDuration(layout.runs, "core-held", started, "2026-11-06T23:00:00Z", 1, summary);
  durableRecord(join(held, "record-pending.disposition.json"), { outcome: "held", reason: "controller requested a stop while the unit was exiting" });
  assert.deepEqual(recordsWallGuard(layout.runs), { hours: 8, fallback: true }, "held and interrupted runs do not supply durations");
  recordsDuration(layout.runs, "core-short", started, "2026-11-06T01:30:00Z", 1, summary);
  assert.deepEqual(recordsWallGuard(layout.runs), { hours: 8, fallback: false }, "a completed run with family errors counts, with the original calibration retained");
  recordsDuration(layout.runs, "near-limit", started, "2026-11-06T07:30:00Z");
  assert.deepEqual(recordsWallGuard(layout.runs), { hours: 8, fallback: false }, "finishing near the deadline cannot extend it");
  recordsDuration(layout.runs, "wide-old-over-limit", started, "2026-11-06T09:01:00Z", 1, summary);
  assert.deepEqual(recordsWallGuard(layout.runs), { hours: 8, fallback: false });
});

test("silent records are stopped by name while a gate is active, with their rows pending", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const start = new Date("2026-11-06T12:00:00Z");
  const fx = harness(repo, gate, { units, now: start });
  const commit = repo.commit(NEW_CASE, "a pending case");
  await cycle(fx);
  const original = readState(repo.layout.state).core.records!;
  const log = join(original.run!, RECORDER_LOG);
  writeFileSync(log, "a family started\n");
  utimesSync(log, start, start);
  writeFileSync(join(original.run!, DELTA_FILE), "partial delta must stay unpublished\n");
  assert.equal(await cycle(fx), "idle");
  const tip = repo.commit({ "main.txt": "moved\n" }, "new main");
  finishGreenCore(repo, detached(fx, tip), tip);
  assert.ok(units.running(TEST_MEASUREMENT));
  const deadline = new Date(+start + RECORDS_SILENCE_MS);
  utimesSync(log, deadline, deadline);
  const stopped: string[] = [], stop = units.stop.bind(units);
  units.stop = name => { stopped.push(name); stop(name); };
  const later = harness(repo, gate, { units, now: deadline });
  assert.equal(await cycle(later), "idle");
  assert.deepEqual(stopped, [recordsUnitName("core")], "touching the log without adding bytes does not renew the silence deadline");
  assert.equal(await cycle(later), "idle");
  const settled = readState(repo.layout.state);
  assert.deepEqual([settled.core.records?.commit, settled.core.records?.outcome, settled.core.records?.job?.starts], [commit, "held", 1]);
  assert.match(settled.core.records!.result, /no growth in record-pending\.log for 60 min/);
  assert.ok(settled.tasks.some(task => task.line.includes("Their rows stay pending")));
  assert.deepEqual(settled.core.last_green?.listed, { pending: 1, accepted: 0 });
  assert.equal(later.submitted.length, 0);
  assert.equal(units.specs.filter(spec => spec.name === recordsUnitName("core")).length, 1);
});

for (const systemdExpired of [false, true]) test(`growing records survive the silence window and are held at the measured wall bound (${systemdExpired ? "unit already expired" : "named stop"})`, async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const start = new Date("2026-11-06T12:00:00Z");
  recordsDuration(repo.layout.runs, "core-previous", "2026-11-06T08:00:00Z", "2026-11-06T09:30:00Z");
  const fx = harness(repo, gate, { units, now: start });
  repo.commit(NEW_CASE, "a pending case");
  await cycle(fx);
  const records = readState(repo.layout.state).core.records!;
  const spec = units.specs.find(one => one.name === recordsUnitName("core"))!;
  assert.deepEqual(spec.properties?.map(setting => setting.split("=")), [["RuntimeMaxSec", "8h"]]);
  const log = join(records.run!, RECORDER_LOG);
  const unit = recordsUnitName("core");
  for (const elapsed of [0.5, 1.5, 3.5, 7.5, 8].map(hours => hours * RECORDS_SILENCE_MS)) {
    const now = new Date(+start + elapsed);
    appendFileSync(log, "a case finished\n");
    utimesSync(log, now, now);
    const later = harness(repo, gate, { units, now });
    if (systemdExpired && elapsed === 8 * RECORDS_SILENCE_MS) units.stop(unit);
    await cycle(later);
    if (elapsed < 8 * RECORDS_SILENCE_MS) assert.ok(units.running(unit), "recent log growth renews the silence budget");
    else {
      assert.equal(units.running(unit), false);
      await cycle(later);
      const held = readState(repo.layout.state).core.records!;
      assert.equal(held.outcome, "held");
      assert.match(held.result, /wall bound of 8 h reached/);
      assert.equal(held.job?.starts, 1);
      assert.equal(later.submitted.length, 0);
    }
  }
});

test("records state without guard fields loads and adopts the current wall guard", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const start = new Date("2026-11-06T12:00:00Z");
  const fx = harness(repo, gate, { units, now: start });
  repo.commit(NEW_CASE, "a pending case");
  await cycle(fx);
  const before = readState(repo.layout.state);
  delete before.core.records!.job!.guard;
  writeState(repo.layout.state, before);
  assert.equal(readState(repo.layout.state).core.records?.restartAt, undefined);
  assert.equal(readState(repo.layout.state).core.records?.job?.guard, undefined);
  const later = harness(repo, gate, { units, now: new Date(+start + 23 * RECORDS_SILENCE_MS) });
  await cycle(later);
  await cycle(later);
  const held = readState(repo.layout.state).core.records!;
  assert.equal(held.outcome, "held");
  assert.match(held.result, /wall bound of 8 h reached \(fallback with no retained completed records durations\)/);
});

for (const scenario of ["expired with a partial delta", "adopted without a guard", "timely but observed late"] as const) test(`a records receipt ${scenario} is judged at completion time`, async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const start = new Date("2026-11-06T09:00:00Z");
  const fx = harness(repo, gate, { units, now: start });
  repo.commit(NEW_CASE, "a pending case");
  await cycle(fx);
  const owned = readState(repo.layout.state), records = owned.core.records!;
  if (scenario === "adopted without a guard") {
    delete records.job!.guard;
    writeState(repo.layout.state, owned);
  }
  const timely = scenario === "timely but observed late";
  const completed = new Date(+start + (timely ? 7.5 : 8.5) * RECORDS_SILENCE_MS);
  units.finish(recordsUnitName("core"), spec => {
    const job = parseOptions(spec.command.slice(2)).record!;
    newCase()(spec.cwd, job.pin, job.run, job.part, job.commit);
    // At expiry an interrupted child can yield a nonzero receipt and leave a valid partial delta.
    // Before rollout a unit without RuntimeMaxSec could reach its normal summary after that deadline.
    if (scenario === "adopted without a guard") writeFileSync(join(job.run, RECORDER_LOG), "record-pending: 1 row(s) recorded; nothing is committed\n");
    writeOutcome(job.outcome, { status: scenario === "expired with a partial delta" ? 1 : 0, files: [], refused: [], startedAt: start.toISOString() }, completed);
  });
  const after = harness(repo, gate, { units, now: new Date(+start + 9 * RECORDS_SILENCE_MS) });
  await cycle(after);
  const settled = readState(repo.layout.state).core.records!;
  assert.equal(settled.outcome, timely ? "submitted" : "held");
  assert.equal(after.submitted.length, timely ? 1 : 0);
  assert.equal(settled.job?.starts, 1);
  if (!timely) {
    assert.match(settled.result, /wall bound of 8 h reached/);
    assert.ok(existsSync(join(records.run!, DELTA_FILE)), "the held delta remains evidence and its rows stay pending");
  }
});

test("a vanished records unit is held when the manager query crosses the wall deadline", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const start = new Date("2026-11-06T09:00:00Z");
  const fx = harness(repo, gate, { units, now: start });
  repo.commit(NEW_CASE, "a pending case");
  await cycle(fx);
  const unit = recordsUnitName("core"), deadline = +start + 8 * RECORDS_SILENCE_MS;
  let observed = new Date(deadline - 1);
  const running = units.running.bind(units);
  units.running = name => {
    if (name === unit && running(name)) {
      units.stop(unit);
      observed = new Date(deadline + 1);
    }
    return running(name);
  };
  const after = harness(repo, gate, { units });
  after.now = () => observed;
  await cycle(after);
  const held = readState(repo.layout.state).core.records!;
  assert.equal(held.outcome, "held");
  assert.match(held.result, /wall bound of 8 h reached/);
  assert.equal(held.job?.starts, 1);
  assert.equal(units.specs.filter(spec => spec.name === unit).length, 1);
  assert.equal(after.submitted.length, 0);
});

test("the first ordinary records unit loss survives a controller restart and polling past the wall deadline", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const start = new Date("2026-11-06T09:00:00Z"), deadline = +start + 8 * RECORDS_SILENCE_MS;
  const original = harness(repo, gate, { units, now: start });
  const commit = repo.commit(NEW_CASE, "a pending case");
  await cycle(original);
  const tip = repo.commit({ "main.txt": "moved\n" }, "new main");
  const monitor = detached(harness(repo, gate, { units, now: new Date(deadline - 5000) }), tip);
  finishGreenCore(repo, monitor, tip);
  const unit = recordsUnitName("core"), run = readState(repo.layout.state).core.records!.run!;
  const log = join(run, RECORDER_LOG), lastGrowth = new Date(deadline - 10_000);
  writeFileSync(log, "a family completed\n");
  utimesSync(log, lastGrowth, lastGrowth);
  units.stop(unit);
  assert.equal(await cycle(monitor), "idle");
  const lost = readState(repo.layout.state);
  assert.equal(lost.core.records?.job?.guard?.lost?.at, deadline - 5000);

  const adopted = detached(harness(repo, gate, { units, now: new Date(deadline) }), tip);
  assert.equal(await cycle(adopted), "idle");
  assert.equal(readState(repo.layout.state).core.records?.outcome, "recording");
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(lost.measurement!, tip, gate));
  assert.equal(await cycle(adopted), "core");
  assert.equal(await cycle(adopted), "idle");
  const retried = readState(repo.layout.state).core.records!;
  assert.deepEqual([retried.commit, retried.outcome, retried.job?.starts], [commit, "recording", 2]);
  assert.equal(retried.job?.guard?.lost, undefined, "the retry owns a fresh observation");
  assert.ok(units.running(unit));
});

const RECORDER_CONFIG = "tooling/gate/tsconfig.tooling-types.json";
const ADDED_BINDING = "runtime/node/crypto/bindings.node.mjs";
const OTHER_MODULE = "runtime/node/crypto/other.node.mjs";
const ADDED_PROJECT_ROOT = "tooling/bench/compile-feed-yield.test.ts";
const EXCLUDED_PROJECT_ROOT = "tooling/bench/excluded.test.ts";
const OUTSIDE_PROJECT_ROOT = "docs/compile-feed-yield.test.ts";
const OLD_PROJECT_ROOT = "tooling/bench/retired.test.ts";
// The crypto binding added in 96e7a02f7c began with these two local imports and Node's crypto.
const BINDING_SOURCE = 'import "../internal/bindings.node.mjs";\nimport "../stream/bindings.node.mjs";\nimport crypto from "node:crypto";\nexport default crypto;\n';
const RECORDER_FIXTURE = {
  "tooling/records/record-pending.ts": 'import "./lib.ts";\n',
  "tooling/records/lib.ts": 'import "./recipe.ts";\nimport {fileInput,moduleMembers,projectConfig} from "../gate/reader-inputs/main.ts";\nfileInput(new URL("../gate/tsconfig.tooling-types.json", import.meta.url));\nmoduleMembers(new URL("../../runtime/node/", import.meta.url), "bindings.node.mjs");\nprojectConfig(new URL("../tsconfig.json", import.meta.url), "type-check");\n',
  "tooling/records/recipe.ts": "export {};\n",
  "tooling/gate/reader-inputs/main.ts": "export const fileInput = (url: URL) => url;\nexport const moduleMembers = (url: URL, member: string) => ({url, member});\nexport const projectConfig = (url: URL, role: string) => ({url, role});\n",
  [RECORDER_CONFIG]: "{}\n",
  "tooling/tsconfig.json": '{"extends":"../tsconfig.base.json","include":["**/*.ts","**/*.mjs"],"exclude":["**/node_modules/**","bench/excluded.test.ts"]}\n',
  "tsconfig.base.json": '{"compilerOptions":{"types":[],"allowJs":true,"checkJs":true,"noEmit":true}}\n',
  [OLD_PROJECT_ROOT]: "export {};\n",
  "runtime/node/internal/bindings.node.mjs": "export {};\n",
  "runtime/node/stream/bindings.node.mjs": "export {};\n",
};

for (const scenario of ["transitive module", "green raced the boundary", "declared bytes", "added binding", "added project root"] as const) test(`records yield at a declared tooling change and resume on a matching green pin (${scenario})`, async t => {
  const repo = diskRepository(t), gate = fakeGate(repo);
  const entry = "tooling/records/record-pending.ts";
  const changed: Record<string, string> = scenario === "declared bytes" ? { [RECORDER_CONFIG]: '{"compilerOptions":{}}\n' }
    : scenario === "added binding" ? { [ADDED_BINDING]: BINDING_SOURCE }
    : scenario === "added project root" ? { [ADDED_PROJECT_ROOT]: "export {};\n" }
    : { "tooling/records/recipe.ts": "export const fixed = true;\n" };
  const racing = scenario === "green raced the boundary";
  const old = repo.commit({ ...NEW_CASE, ...RECORDER_FIXTURE }, "old recorder");
  let main = "";
  const fx = harness(repo, gate, { recorder(tree, pin, run, part, measured) {
    assert.equal(measured, old);
    const git = new Git(tree, repo.git.env);
    const checkpoint = recordsCheckpoint(git, entry);
    if (scenario !== "added project root") {
      for (const unrelated of [EXCLUDED_PROJECT_ROOT, OUTSIDE_PROJECT_ROOT, OTHER_MODULE]) {
        repo.commit({ [unrelated]: "export {};\n" }, "an unmatched source lands");
        assert.equal(checkpoint(), true, `${unrelated} is outside the declared file populations`);
      }
    }
    const family = RECORD_FAMILIES["oracle-counts"].family;
    const recorder = createRecorder({
      first: { steps: [], part, family: { ...family, pending() {
        newCase()(tree, pin, run, part, measured);
        main = repo.commit(changed, "declared recorder input changed");
        return [];
      }, refresh: undefined } },
      second: { steps: [], part, family: { ...family, pending() { assert.fail("stale recorder entered the next family"); } } },
    }, undefined, { checkpoint });
    const status = recorder.recordPending(tree, ["first", "second"]);
    assert.equal(status, RECORDING_SUPERSEDED);
    return { status, output: "" };
  } });
  assert.equal(await cycle(fx), "core");
  const unit = recordsUnitName("core");
  if (racing) {
    // Let the newer green finish after the boundary is reached but while the
    // old unit still owns its tree and before the controller sees its receipt.
    const spec = fx.units.specs[0]!;
    recordJob(spec.cwd, parseOptions(spec.command.slice(2)).record!, fx.recorder, fx.now);
    assert.equal(await cycle(fx), "core");
    assert.equal(verified(repo), main);
    assert.equal(fx.units.specs.length, 1);
    fx.units.finish(unit, () => {});
  } else recordIn(fx);
  assert.equal(await cycle(fx), "core");
  const current = readState(repo.layout.state).core.records!;
  assert.equal(current.commit, main);
  assert.equal(current.outcome, "recording");
  assert.equal(JSON.parse(readFileSync(join(dirname(current.pin!), "provenance.json"), "utf8")).sha, main);
  assert.equal(fx.submitted.length, 0, "the stale run's partial delta was never applied");
  assert.equal(gate.measured.filter(run => run.commit === main && run.label === "core").length, racing ? 2 : 1);
});

for (const changed of [RECORDER_CONFIG, ADDED_BINDING, OTHER_MODULE, ADDED_PROJECT_ROOT, EXCLUDED_PROJECT_ROOT, OUTSIDE_PROJECT_ROOT, OLD_PROJECT_ROOT]) test(`an adopted recorder's terminal delta after main changes ${changed}`, async t => {
  const repo = diskRepository(t), gate = fakeGate(repo), units = stubUnits();
  const entry = "tooling/records/record-pending.ts";
  const old = repo.commit({ ...NEW_CASE, ...RECORDER_FIXTURE }, "old recorder");
  const before = harness(repo, gate, { units, recorder: newCase() });
  assert.equal(await cycle(before), "core");
  const legacy = readState(repo.layout.state);
  delete legacy.core.records!.job!.guard;
  writeState(repo.layout.state, legacy);
  const body = changed === RECORDER_CONFIG ? '{"compilerOptions":{}}\n' : changed === OLD_PROJECT_ROOT ? null
    : changed === ADDED_BINDING || changed === OTHER_MODULE ? BINDING_SOURCE : "export {};\n";
  const main = repo.commit({ [changed]: body }, "new main");
  recordIn(before);
  const after = detached(harness(repo, gate, { units }), main);
  after.recordsToolingChanged = (tree, measured, tip) => pinnedModuleChanges(new Git(tree, repo.git.env), measured, entry)(tip)?.path;
  if ([OTHER_MODULE, EXCLUDED_PROJECT_ROOT, OUTSIDE_PROJECT_ROOT].includes(changed)) {
    assert.equal(await cycle(after), "records");
    const records = readState(repo.layout.state).core.records!;
    assert.equal(records.outcome, "submitted");
    assert.equal(records.commit, old);
    assert.equal(repo.git.run(["rev-parse", `${records.submitted}^`]), main);
    return;
  }
  const abandoned = cycle(after);
  await waitFor("the fresh main proof to start", () => units.running(TEST_MEASUREMENT));
  const pending = readState(repo.layout.state);
  assert.deepEqual([pending.core.records?.commit, pending.core.records?.outcome, pending.core.records?.restartAt], [old, "stale", main]);
  assert.ok(pending.core.records!.result.includes(`${changed} changed`));
  assert.equal(after.submitted.length, 0);
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(pending.measurement!, main, after.gate));
  assert.equal(await cycle(after), "core");
  const restarted = readState(repo.layout.state).core.records!;
  assert.equal(restarted.commit, main);
  assert.equal(restarted.outcome, "recording");
  void abandoned;
});

test("a records unit gone without an outcome is started once more in a tree set up afresh, and then it is a task", async t => {
  const repo = repository(t), fx = harness(repo, fakeGate(repo), { recorder: newCase() });
  const commit = repo.commit(NEW_CASE, "a new case");
  assert.equal(await cycle(fx), "core");
  const unit = recordsUnitName("core"), run = readState(repo.layout.state).core.records!.run!;
  // Stopped by hand part way: it wrote a record and the delta of the kinds it finished, and no outcome.
  mkdirSync(join(repo.layout.records.core, "results"), { recursive: true });
  writeFileSync(join(repo.layout.records.core, "results/half.tsv"), "half\n");
  writeFileSync(join(run, DELTA_FILE), "{}\n");
  fx.units.stop(unit);
  assert.equal(await cycle(fx), "idle");
  assert.equal(fx.units.specs.length, 2, "started once more");
  assert.deepEqual([existsSync(join(run, DELTA_FILE)), existsSync(join(repo.layout.records.core, "results/half.tsv"))], [false, false], "what the stopped one wrote is gone");
  const again = readState(repo.layout.state).core.records!;
  assert.deepEqual([again.job!.starts, again.outcome], [2, "recording"]);
  assert.match(again.result, /^recording in nts-full-check-records-core since \S+, started again$/);
  // Gone again: given up, its rows pending for the next records run.
  fx.units.stop(unit);
  assert.equal(await cycle(fx), "idle");
  assert.equal(fx.units.specs.length, 2, "never a third time");
  const given = readState(repo.layout.state);
  assert.deepEqual([typeof given.core.records!.settled, given.core.records!.outcome], ["string", "given-up"]);
  assert.ok(given.tasks.some(one => one.line === `- The full check's core records at ${commit.slice(0, 12)} did not finish: ${unit} is gone and wrote no outcome, `
    + `started 2 time(s); see ${join(run, RECORDS_UNIT_LOG)}. Their rows stay pending for the next records run.`), JSON.stringify(given.tasks));
  repo.commit({ "later.txt": "x\n" }, "later");
  assert.equal(await cycle(fx), "core");
  assert.equal(fx.units.specs.length, 3, "the next green run records them anew");
  await recordAndApply(fx);
  assert.equal(fx.submitted.length, 1);
});

test("a records run that recorded nothing, or whose rows main has already, is nothing; one the landing check withdraws is withdrawn", async t => {
  const repo = repository(t);
  const nothing = harness(repo, fakeGate(repo), { recorder: recording({}) });
  repo.commit(NEW_CASE, "a new case");
  assert.equal(await cycle(nothing), "core");
  recordIn(nothing);
  assert.equal(await cycle(nothing), "idle");
  assert.deepEqual([readState(repo.layout.state).core.records!.result, readState(repo.layout.state).core.records!.outcome], ["recorded nothing", "nothing"]);
  // Rows main has already: applied there, they leave nothing to commit.
  const there = harness(repo, fakeGate(repo), { recorder: newCase(), applier: (_tree, _delta, log) => { writeFileSync(log, "record-pending --apply: 0 row(s) applied, 1 already recorded, 0 skipped\n"); return { status: 0, output: "record-pending --apply: 0 row(s) applied, 1 already recorded, 0 skipped\n" }; } });
  repo.commit({ "b.txt": "b\n" }, "two");
  assert.equal(await cycle(there), "core");
  await recordAndApply(there);
  const already = readState(repo.layout.state).core.records!;
  assert.deepEqual([already.outcome, typeof already.settled], ["nothing", "string"]);
  assert.match(already.result, /^nothing left to commit on main/);
  // Submitted, then withdrawn by the landing check.
  const withdrawn = harness(repo, fakeGate(repo), { recorder: newCase() });
  repo.commit({ "c.txt": "c\n" }, "three");
  assert.equal(await cycle(withdrawn), "core");
  await recordAndApply(withdrawn);
  const submitted = readState(repo.layout.state).core.records!.submitted!;
  withdrawn.queue.answers.set(submitted, answer("withdrawn", "withdrawn before it was checked"));
  await cycle(withdrawn);
  const ended = readState(repo.layout.state).core.records!;
  assert.deepEqual([ended.outcome, ended.result, typeof ended.settled], ["withdrawn", "withdrawn: withdrawn before it was checked", "string"]);
});

test("a records unit that does not start is started once more, then given up", async t => {
  const repo = repository(t), units = stubUnits(), fx = harness(repo, fakeGate(repo), { recorder: newCase(), units });
  units.start = spec => { units.specs.push(spec); return "systemd-run exited 1: Failed to start transient service unit"; };
  repo.commit(NEW_CASE, "a new case");
  assert.equal(await cycle(fx), "core");
  assert.match(readState(repo.layout.state).core.records!.result, /^nts-full-check-records-core did not start: systemd-run exited 1/);
  assert.equal(readState(repo.layout.state).core.records!.outcome, "recording", "still the controller's to start once more");
  assert.equal(await cycle(fx), "idle");
  assert.equal(await cycle(fx), "idle");
  assert.equal(units.specs.length, 2);
  assert.equal(readState(repo.layout.state).core.records!.outcome, "given-up");
  assert.ok(readState(repo.layout.state).tasks.some(one => one.line.includes("did not finish: nts-full-check-records-core is gone and wrote no outcome, started 2 time(s)")));
});

test("a records unit's command is the job its own tree's service.ts parses, and its outcome, written last, says what the recorder wrote", t => {
  const repo = repository(t);
  const commit = repo.commit({ "results/a.tsv": "a\n" }, "recorded here");
  checkoutIn(repo, repo.layout.records.wide)(commit);
  const run = join(repo.root, "run");
  mkdirSync(run);
  const spec = recordsUnit(repo.layout, "wide", { commit, run, pin: "/pins/x/nts" }, "/node", 6);
  const outcome = join(run, RECORDS_OUTCOME), tree = repo.layout.records.wide;
  const { properties, ...launch } = spec;
  assert.deepEqual(properties?.map(setting => setting.split("=")), [["RuntimeMaxSec", "6h"]]);
  assert.deepEqual(launch, { name: "nts-full-check-records-wide", cwd: tree, log: join(run, RECORDS_UNIT_LOG),
    command: ["/node", join(tree, "tooling/full-check/service.ts"), "--record=wide", `--commit=${commit}`, `--run=${run}`, "--pin=/pins/x/nts", `--outcome=${outcome}`] });
  const job = parseOptions(spec.command.slice(2)).record!;
  assert.deepEqual(job, { part: "wide", commit, run, pin: "/pins/x/nts", outcome });
  recordJob(tree, job, (dir, pin, at, part) => {
    assert.deepEqual([dir, pin, at, part], [tree, "/pins/x/nts", run, "wide"]);
    assert.equal(existsSync(outcome), false, "the outcome is the work's last act");
    writeFileSync(join(dir, "results/a.tsv"), "a\nb\n");
    writeFileSync(join(dir, "stray.txt"), "x\n");
    return { status: 3, output: "" };
  });
  const written = JSON.parse(readFileSync(outcome, "utf8"));
  assert.deepEqual([written.version, written.status, written.files, written.refused], [1, 3, ["results/a.tsv"], ["stray.txt"]]);
  assert.throws(() => parseOptions(["--record=core", `--commit=${commit}`]), /--record takes --commit, --run, --pin and --outcome/);
  assert.throws(() => parseOptions(["--record=core", "--commit=abc"]), /--commit takes a full commit name/);
  assert.throws(() => parseOptions(["--run=relative/run"]), /--run takes an absolute path/);
  assert.throws(() => parseOptions(["--count", "--once"]), /each a command of its own/);
  assert.throws(() => parseOptions(["--count-upkeep", "pool", "--count"]), /each a command of its own/);
  assert.deepEqual([parseOptions(["--count"]).count, parseOptions(["--count-survey"]).count, parseOptions(["--count-upkeep", "pool"]).count,
    parseOptions(["--count-wait"]).count, parseOptions(["--count-maintenance"]).count, parseOptions([]).count],
  ["legacy", "survey", "upkeep", "wait", "maintenance", null]);
  assert.deepEqual(parseOptions(["--count-upkeep", "cleanup"]).upkeep, { owner: "cleanup" });
  assert.deepEqual(parseOptions(["--count-upkeep", "all"]).upkeep, { owner: "all" });
  assert.equal(parseOptions(["--count"]).upkeep, null);
  assert.throws(() => parseOptions(["--count-upkeep"]), /--count-upkeep takes one owner: node-cache, cleanup, pool, count, or all/);
  assert.throws(() => parseOptions(["--count-upkeep", "everything"]), /takes one owner/);
  assert.equal(parseOptions(["--nightly", commit]).nightly, commit);
  assert.throws(() => parseOptions(["--nightly", "main"]), /--nightly takes a full commit name/);
  assert.throws(() => parseOptions(["--nightly", commit, "--once"]), /each a command of its own/);
});

test("the wide steps follow verified when idle, without waiting for a clock slot", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const morning = harness(repo, gate, { now: new Date(2026, 10, 6, 9, 0), schedule: { nightly: "03:00", cadence: STEADY_CADENCE } });
  const first = repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(morning); // 03:00 was due, nothing verified yet: the core runs
  assert.equal(verified(repo), first);
  repo.commit({ "a.txt": "2\n" }, "on main, not verified yet");
  const later = harness(repo, gate, { now: new Date(2026, 10, 6, 10, 30), idle: true, schedule: { nightly: "03:00", cadence: STEADY_CADENCE } });
  assert.equal(await cycle(later), "wide");
  assert.deepEqual(gate.measured.at(-1), { commit: first, steps: ["integrity"], label: "wide", rank: "full-check" });
  assert.equal(readState(repo.layout.state).wide.last_green?.commit, first);
  assert.equal(await cycle(later), "core", "the slot is answered; the core takes main");
});

test('a wide run crossing the nightly slot records its end and starts benchmarks without repeating',async t=>{
  const repo=repository(t),gate=fakeGate(repo),units=stubUnits();
  const start=new Date(2026,10,6,2,48),end=new Date(2026,10,6,3,29);
  let now=start;
  const fx=harness(repo,gate,{units,idle:true});fx.now=()=>now;
  const run=gate.run;
  gate.run=(...args)=>{const result=run(...args);if(args[2]==='wide')now=end;return result;};
  const commit=repo.commit({'a.txt':'verified\n'},'verified');
  assert.equal(await cycle(fx),'core');
  assert.equal(await cycle(fx),'wide');
  const last=readState(repo.layout.state).wide.last_run!;
  assert.deepEqual({commit:last.commit,at:last.at,ended_at:last.ended_at,verdict:last.verdict},
    {commit,at:start.toISOString(),ended_at:end.toISOString(),verdict:'green'});
  assert.equal(await cycle(fx),'benchmarks');
  assert.equal(gate.measured.filter(row=>row.label==='wide').length,1);
  assert.equal(units.specs.at(-1)!.name,BENCH_UNIT);
});

test('a held straddling wide leaves one rerun owed and a held post-slot rerun then answers the night',async t=>{
  const repo=repository(t),gate=fakeGate(repo),units=stubUnits();
  const start=new Date(2026,10,6,2,48),end=new Date(2026,10,6,3,29);
  let now=start;
  const fx=harness(repo,gate,{units,idle:true});fx.now=()=>now;
  const run=gate.run;
  gate.run=(...args)=>{const result=run(...args);if(args[2]==='wide')now=end;return result;};
  repo.commit({'HELD/integrity':'held\n'},'held wide');
  assert.equal(await cycle(fx),'core');
  assert.equal(await cycle(fx),'wide');
  const last=readState(repo.layout.state).wide.last_run!;
  assert.deepEqual({at:last.at,ended_at:last.ended_at,verdict:last.verdict},
    {at:start.toISOString(),ended_at:end.toISOString(),verdict:'held'});
  assert.equal(await cycle(fx),'wide','held work cannot let benchmarks skip the nightly attempt');
  assert.equal(gate.measured.filter(row=>row.label==='wide').length,2);
  assert.equal(units.specs.length,0);
  assert.equal(await cycle(fx),'benchmarks','the second held result cannot cause a third wide attempt');
  assert.equal(gate.measured.filter(row=>row.label==='wide').length,2);
  assert.equal(units.specs.at(-1)!.name,BENCH_UNIT);
});

const BEFORE = new Date(2026, 10, 6, 23, 0), NIGHT = new Date(2026, 10, 7, 3, 30), NEXT_NIGHT = new Date(2026, 10, 8, 3, 30);
const SLOT_START = new Date(2026, 10, 7, 3), SLOT_END = new Date(2026, 10, 8, 3);
const MINUTE = 60_000;

async function benchmarkSaveFixture(t: TestContext, bench?: Bench, repo: Repository = repository(t), publisher?: Publisher) {
  const gate = fakeGate(repo), at = machine(repo, gate, { bench, publisher });
  const commit = repo.commit({ "a.txt": "verified" }, "verified");
  assert.equal(await cycle(at(BEFORE)), "core");
  const fx = at(NIGHT);
  assert.equal(await cycle(fx), "wide");
  assert.equal(await cycle(fx), "benchmarks");
  const measuring = readState(repo.layout.state).benchmarks_due!.measuring!;
  return { repo, gate, at, fx, commit, measuring };
}

const benchmarkPublication = (state: State) => state.bench_publication ?? state.bench;

async function heldBenchmarkFixture(t: TestContext, disk?: Repository) {
  const gitOf = (tree: string) => new Git(tree, disk?.git.env);
  const fixture = await benchmarkSaveFixture(t, disk ? fixtureBench({}, gitOf) : undefined, disk,
    disk ? (tree, record, log) => publishFixtureRun(tree, record, log, gitOf) : undefined);
  const { repo, fx } = fixture;
  const queue = new Queue(join(repo.root, "benchmark-landings"), { ...liveQueueEffects, now: () => NIGHT.toISOString() });
  const trackSubmit = fx.queue.submit;
  fx.queue.submit = (sha, options) => {
    if (options?.once && !queue.submitOnce(sha, options)) return null;
    if (!options?.once) queue.submit(sha, options);
    return trackSubmit(sha, options);
  };
  fx.queue.answer = sha => answerOf(queue, sha);
  fx.queue.busy = () => {
    const active = queue.checking() ?? queue.waiting()[0];
    return active ? `fixture landing ${active.id} is active` : null;
  };
  fx.queue.withdraw = (sha, options?: { once?: boolean }) => {
    const result = queue.withdraw(sha, options);
    assert.ok(result === "withdrawn" || result === "unknown");
    return result;
  };
  measureIn(fx);
  assert.equal(await cycle(fx), "benchmarks");
  const publication = benchmarkPublication(readState(repo.layout.state))!;
  const entry = queue.take();
  assert.ok(entry);
  assert.equal(entry.sha, publication.submitted);
  queue.answer(entry, { state: "held", message: "fixture could not finish" });
  return { ...fixture, queue, entry, publication };
}

/** A private queue using the service's adapter, with an idle user manager supplied as an observation. */
async function benchmarkLandingFixture(t: TestContext, startFails = (_attempt: number) => false) {
  const repo = repository(t), fixture = await benchmarkSaveFixture(t, undefined, repo);
  const home = join(repo.root, "benchmark-landings"), queue = new Queue(home);
  const adapter = landingQueue({ root: repo.dir, home });
  const starts: string[][] = [];
  let unitState = "inactive";
  const serviceExited = () => { unitState = "inactive"; };
  const observations: Record<string, ObservedCommand> = {
    git: (_command, argv, { cwd }) => {
      assert.equal(cwd, repo.dir);
      assert.deepEqual(argv.slice(0, -1), ["--no-optional-locks", "rev-parse", "--verify", "--end-of-options"]);
      return { ...repo.git.try(argv.slice(1)), signal: null };
    },
    systemctl: (_command, argv) => {
      assert.deepEqual(argv, ["--user", "show", "--property=ActiveState", "--value", `${SERVICE_UNIT}.service`]);
      return { status: 0, signal: null, stdout: unitState, stderr: "" };
    },
    "systemd-run": (_command, argv) => {
      if (argv[0] !== "--version") {
        assert.ok(argv.includes(`--unit=${SERVICE_UNIT}`) && argv.includes(`--working-directory=${repo.dir}`));
        starts.push([...argv]);
        if (startFails(starts.length))
          return { status: 1, signal: null, stdout: "", stderr: "Failed to start transient service unit: Connection reset by peer" };
        assert.equal(unitState, "inactive");
        unitState = "activating";
      }
      return { status: 0, signal: null, stdout: "", stderr: "" };
    },
  };
  for (const [command, observe] of Object.entries(observations)) repo.commands.set(command, observe);
  const fx = fixture.fx;
  Object.assign(fx.queue, adapter);
  measureIn(fx);
  const record = readOutcome<{ record: string }>(fixture.measuring.job!.outcome)?.record;
  assert.ok(record);
  return { ...fixture, queue, adapter, starts, serviceExited, record };
}

test("the full check polls an accepted benchmark after a failed landing-service start", async t => {
  let clock = NIGHT;
  t.mock.method(liveQueueEffects, "now", () => clock.toISOString());
  const { fx, at, repo, queue, starts } = await benchmarkLandingFixture(t, attempt => attempt === 1);
  assert.equal(await cycle(fx), "benchmarks");
  const entry = queue.waiting()[0]!;
  assert.equal(benchmarkPublication(readState(repo.layout.state))?.submitted, entry.sha);
  assert.doesNotMatch(benchmarkPublication(readState(repo.layout.state))!.result, /could not start nts-landing-check/);
  assert.equal(starts.length, 1);
  const next = new Date(NIGHT.getTime() + 5_000);
  clock = next;
  await cycle(at(next));
  assert.equal(starts.length, 2, "polling starts the same entry without submitting again");
  assert.deepEqual(queue.waiting().map(e => e.id), [entry.id]);
  queue.answer(queue.take()!, { state: "landed", message: "landed" });
  await cycle(at(next));
  assert.equal(benchmarkPublication(readState(repo.layout.state))?.outcome, "landed");
  assert.equal(starts.length, 2);
});

for (const path of ["busy", "answer"] as const) test(`the full check's ${path} poll wakes a disk-held landing without blocking wide`, async t => {
  let clock = NIGHT;
  t.mock.method(liveQueueEffects, "now", () => clock.toISOString());
  const { fx, at, repo, adapter, queue, starts, serviceExited } = await benchmarkLandingFixture(t, attempt => attempt === 2);
  assert.equal(await cycle(fx), "benchmarks");
  const entry = queue.take()!;
  const diskHeld = queue.answer(entry, { state: "held", message: "waiting for disk capacity",
    diskHold: { target: repo.layout.target, freeBytes: 1, floorBytes: 2, mount: repo.root } });
  serviceExited();
  assert.equal(starts.length, 1);
  assert.equal(queue.checking(), null);
  assert.deepEqual(queue.waiting(), []);

  const poll = () => path === "busy" ? adapter.busy() : adapter.answer(entry.sha);
  const expected = path === "busy" ? null : "waiting";
  const first = poll();
  assert.equal(starts.length, 2, "the only disk-held entry still needs the service");
  assert.equal(first, expected);
  clock = new Date(NIGHT.getTime() + 5_000);
  assert.equal(poll(), expected);
  assert.equal(starts.length, 3, "the next poll starts the unit after the failure");
  assert.equal(adapter.busy(), null, "automatic disk retry leaves wide work unblocked");
  await cycle(at(clock));
  assert.equal(queue.held()[0]?.id, entry.id, "the controller leaves the disk-held publication with the queue");
  assert.equal(queue.retryDiskReady(entry.id, diskHeld.answerNonce!)?.id, entry.id);
  assert.equal(queue.take()?.id, entry.id);
  queue.answer(entry, { state: "landed", message: "landed after capacity returned" });
  await cycle(at(clock));
  assert.equal(benchmarkPublication(readState(repo.layout.state))?.outcome, "landed");
  assert.equal(starts.length, 3);
});

test("the full check leaves a disk-held publication queued if capacity returns during its answer scan", async t => {
  const { fx, repo, queue } = await benchmarkLandingFixture(t);
  assert.equal(await cycle(fx), "benchmarks");
  const entry = queue.take()!;
  const diskHeld = queue.answer(entry, { state: "held", message: "waiting for disk capacity",
    diskHold: { target: repo.layout.target, freeBytes: 1, floorBytes: 2, mount: repo.root } });
  const answer = fx.queue.answer, files = liveQueueEffects.files;
  const requeue = () => assert.equal(queue.retryDiskReady(entry.id, diskHeld.answerNonce!)?.id, entry.id);
  let raced = false, writerWaited = false;
  let observed: ReturnType<LandingQueue["answer"]> | undefined;
  fx.queue.answer = commit => {
    if (commit !== entry.sha || raced) return answer(commit);
    const scan = t.mock.method(liveQueueEffects, "files", (path: string) => {
      const listed = files(path);
      if (!raced && path === join(queue.home, "queue")) {
        assert.deepEqual(listed, []);
        raced = true;
        // A peer opens a separate descriptor after the reader sees the empty list.
        const key = join(queue.home, "queue-state");
        const peer = lockFileSync(`${key}.lock`, key, fileLockDeadline());
        if (peer) {
          peer.release();
          requeue();
        } else writerWaited = true;
      }
      return listed;
    });
    try { return observed = answer(commit); }
    finally {
      scan.mock.restore();
      if (writerWaited) requeue();
    }
  };
  await cycle(fx);
  assert.ok(raced);
  assert.equal(queue.result(entry.id)?.state, "held", "the controller did not withdraw the requeued ID");
  assert.equal(writerWaited, true, "the reader and the automatic requeue share the queue lock");
  assert.equal(observed, "waiting");
  assert.deepEqual(queue.waiting().map(item => item.id), [entry.id]);
  assert.equal(benchmarkPublication(readState(repo.layout.state))?.attempts, 1);
  queue.answer(queue.take()!, { state: "landed", message: "landed after capacity returned" });
  await cycle(fx);
  assert.equal(benchmarkPublication(readState(repo.layout.state))?.outcome, "landed");
});

test("the full check moves on when an interrupted withdrawal leaves only the previous disk answer", async t => {
  const { fx, repo, adapter, queue } = await benchmarkLandingFixture(t);
  assert.equal(await cycle(fx), "benchmarks");
  const entry = queue.take()!;
  const diskHeld = queue.answer(entry, { state: "held", message: "waiting for disk capacity",
    diskHold: { target: repo.layout.target, freeBytes: 1, floorBytes: 2, mount: repo.root } });
  assert.equal(queue.retryDiskReady(entry.id, diskHeld.answerNonce!)?.id, entry.id);

  const open = fs.openSync, temporary = join(queue.home, "results", `${entry.id}.json.`);
  try {
    fs.openSync = (path, flags, mode) => {
      if (flags === "wx" && typeof path === "string" && path.startsWith(temporary))
        throw Object.assign(Error("ENOSPC: fixture withdrawal answer"), { code: "ENOSPC" });
      return open(path, flags, mode);
    };
    syncBuiltinESMExports();
    assert.throws(() => queue.withdraw(entry.id), /ENOSPC: fixture withdrawal answer/);
  } finally {
    fs.openSync = open;
    syncBuiltinESMExports();
  }

  assert.equal(queue.find(entry.id), null);
  assert.deepEqual(queue.result(entry.id), diskHeld);
  assert.deepEqual(adapter.answer(entry.sha), { state: "held", at: diskHeld.at, message: diskHeld.message });
  await cycle(fx);
  const publication = benchmarkPublication(readState(repo.layout.state))!;
  assert.notEqual(publication.submitted, entry.sha);
  assert.equal(publication.attempts, 2);
});

for (const moved of [false, true]) test(`the first benchmark publication accepted before a stop is adopted on ${moved ? "moved" : "unchanged"} main`, async t => {
  const { repo, fx, at, queue, adapter, starts, commit } = await benchmarkLandingFixture(t);
  const accepted = Promise.withResolvers<string>();
  const effect: LandingQueue = fx.queue;
  effect.submit = (sha, options) => {
    adapter.submit(sha, options);
    accepted.resolve(sha);
    // Enqueue and service startup finished, but the controller stopped before it could save the result.
    return new Promise(() => {});
  };
  const stopped = cycle(fx);
  const submitted = await Promise.race([accepted.promise, stopped.then(() => assert.fail("the queue never accepted the first publication"))]);
  const saved = readState(repo.layout.state);
  assert.deepEqual([queue.waiting().length, starts.length], [1, 1]);
  effect.submit = adapter.submit;
  if (moved) repo.commit({ "main.txt": "new main" }, "main moved while stopped");
  const restarted = at(NIGHT), publish = restarted.publisher;
  let renders = 0;
  restarted.publisher = (...args) => { renders++; return publish(...args); };
  await cycle(restarted);
  const final = benchmarkPublication(readState(repo.layout.state))!;
  t.diagnostic(JSON.stringify({ waiting: queue.waiting().map(entry => entry.sha), submitted: final.submitted, attempt: final.attempts,
    starts: starts.length, renders }));
  assert.deepEqual(queue.waiting().map(entry => entry.sha), [submitted]);
  assert.deepEqual([final.submitted, final.base, final.attempts, renders], [submitted, commit, 1, 0]);
  assert.deepEqual(saved.bench_publication?.prepared, { commit: submitted, base: commit, attempt: 1 });
  assert.equal(readState(repo.layout.state).bench_publication?.prepared, undefined);
  assert.equal(starts.length, 1, "recovery observes the activating unit for the accepted row");
  queue.answer(queue.take()!, { state: "landed", message: "landed" });
  await cycle(restarted);
  await cycle(restarted);
  assert.equal(benchmarkPublication(readState(repo.layout.state))?.outcome, "landed");
  assert.equal(starts.length, 1, "settlement and later ticks leave the service alone");
});

test("replaying a replacement accepted before service startup wakes the idle queue", async t => {
  const { repo, fx, at, queue, starts, serviceExited } = await benchmarkLandingFixture(t);
  assert.equal(await cycle(fx), "benchmarks");
  const first = queue.take()!;
  queue.answer(first, { state: "held", message: "fixture landing was held and the service drained" });
  serviceExited();
  assert.equal(starts.length, 1);
  const submitOnce = Queue.prototype.submitOnce;
  let checkpoint: string | undefined;
  const hook = t.mock.method(Queue.prototype, "submitOnce", function (this: Queue, ...args: Parameters<typeof submitOnce>) {
    if (checkpoint === undefined) {
      submitOnce.call(this, ...args);
      checkpoint = readFileSync(repo.layout.state, "utf8");
    }
    throw Error("controller stopped after queue acceptance, before ensuring the service");
  });
  try { await cycle(fx); }
  finally { hook.mock.restore(); }
  assert.ok(checkpoint, "the interruption reached the queue transaction");
  writeFileSync(repo.layout.state, checkpoint);
  const waiting = queue.waiting()[0]!;
  assert.ok(waiting && waiting.sha !== first.sha);
  assert.deepEqual([queue.waiting().length, starts.length], [1, 1], "the stopped replacement never reached service startup");
  const restarted = at(NIGHT);
  assert.equal(await cycle(restarted), "benchmarks");
  await cycle(restarted);
  assert.deepEqual(queue.waiting().map(entry => entry.id), [waiting.id]);
  assert.equal(benchmarkPublication(readState(repo.layout.state))?.submitted, waiting.sha);
  assert.equal(starts.length, 2, "restart starts the idle landing service exactly once");
  queue.answer(queue.take()!, { state: "landed", message: "landed" });
  await cycle(restarted);
  assert.equal(benchmarkPublication(readState(repo.layout.state))?.outcome, "landed");
  assert.equal(starts.length, 2);
});

test("a completed benchmark survives a controller stop at every state save", async t => {
  const trial = await benchmarkLandingFixture(t), saves = await controllerSaves(t, trial.fx);
  assert.equal(saves.length, 7, "the state writer reached every first-publication save");
  assert.deepEqual([trial.queue.waiting().length, trial.starts.length], [1, 1]);
  t.diagnostic(`restarting at ${saves.length} completion and publication saves through the landing adapter`);
  for (let stop = 1; stop <= saves.length; stop++) {
    const { repo, gate, fx, at, queue, starts, commit, measuring, record } = await benchmarkLandingFixture(t);
    const saved = (await controllerSaves(t, fx, stop)).at(-1)!;
    const owners = Number(saved.benchmarks_due?.measuring?.job?.outcome === measuring.job!.outcome)
      + Number(benchmarkPublication(saved)?.record === record);
    const restarted = at(NIGHT), publish = restarted.publisher;
    let renders = 0;
    restarted.publisher = (...args) => { renders++; return publish(...args); };
    await cycle(restarted);
    const builds = gate.measured.filter(row => row.label === "bench-build" && row.commit === commit).length;
    assert.deepEqual({ owners, submissions: queue.waiting().length, builds }, { owners: 1, submissions: 1, builds: 1 }, `after save ${stop} of ${saves.length}`);
    const final = benchmarkPublication(readState(repo.layout.state))!;
    const entry = queue.take()!;
    assert.equal(final.record, record);
    assert.deepEqual([final.attempts, final.submitted, starts.length], [1, entry.sha, 1]);
    if (saved.bench_publication?.prepared) {
      assert.deepEqual([renders, final.submitted], [0, saved.bench_publication.prepared.commit]);
    }
    queue.answer(entry, { state: "landed", message: "landed" });
    await cycle(restarted);
    assert.equal(benchmarkPublication(readState(repo.layout.state))?.outcome, "landed");
    assert.equal(starts.length, 1);
  }
});

test("benchmark replacement after a held answer survives every state save", async t => {
  const trial = await heldBenchmarkFixture(t);
  const saves = await controllerSaves(t, trial.fx);
  assert.ok(saves.length >= 6, `observed ${saves.length} held replacement saves`);
  assert.equal(trial.fx.queue.submitted.length, 2);
  const observed = [];
  for (let stop = 1; stop <= saves.length; stop++) {
    const { repo, gate, at, fx, queue, entry, publication } = await heldBenchmarkFixture(t);
    const saved = (await controllerSaves(t, fx, stop)).at(-1)!;
    const before = queue.result(entry.id)?.state;
    const intent = saved.bench_publication?.replacement;
    const restarted = at(NIGHT), publish = restarted.publisher;
    let renders = 0;
    restarted.publisher = (...args) => { renders++; return publish(...args); };
    await cycle(restarted);
    const final = benchmarkPublication(readState(repo.layout.state))!;
    if (saved.bench_publication?.prepared) {
      assert.equal(renders, 0, "the prepared commit is submitted without rendering again");
      assert.equal(final.submitted, saved.bench_publication.prepared.commit);
    }
    assert.equal(final.record, publication.record);
    assert.equal(gate.measured.filter(row => row.label === "bench-build").length, 1);
    observed.push({ stop, before, intent: intent && { submitted: intent.submitted === entry.sha, attempt: intent.attempt },
      outcome: final.outcome, attempt: final.attempts, submissions: fx.queue.submitted.length });
    if (final.attempts === 2 && final.outcome === "submitted") {
      assert.equal(queue.result(entry.id)?.state, "withdrawn");
      assert.deepEqual(queue.waiting().map(item => item.sha), [final.submitted]);
      assert.equal(readState(repo.layout.state).bench_publication?.replacement, undefined);
    }
  }
  t.diagnostic(JSON.stringify(observed));
  assert.deepEqual(observed.filter(row => row.outcome !== "submitted" || row.attempt !== 2 || row.submissions !== 2), []);
  assert.ok(observed.some(row => row.before === "held" && row.intent?.submitted && row.intent.attempt === 2), "the held entry and reserved attempt were saved before withdrawal");
  assert.ok(observed.some(row => row.before === "withdrawn" && row.intent?.submitted), "the intent still owns the withdrawn entry during rendering");
});

for (const verdict of ["landed", "withdrawn"] as const) test(`a ${verdict} benchmark replacement releases its publication ref`, async t => {
  const { repo, fx, queue, entry, commit } = await heldBenchmarkFixture(t);
  const ref = `refs/full-check/benchmarks/${commit.slice(0, 12)}`;
  assert.equal(await cycle(fx), "benchmarks");
  const replacement = queue.take();
  assert.ok(replacement);
  assert.notEqual(replacement.sha, entry.sha);
  assert.equal(repo.git.run(["rev-parse", `${replacement.sha}^{tree}`]), repo.git.run(["rev-parse", `${entry.sha}^{tree}`]), "the attempt trailer leaves the rendered tree identical on the same main");
  assert.match(repo.git.run(["log", "-1", "--format=%B", replacement.sha]), /Benchmark-Publication-Attempt: 2/);
  assert.equal(repo.git.commit(ref), replacement.sha, "the one publication ref replaces its previous target");
  queue.answer(replacement, { state: verdict, message: verdict });
  await cycle(fx);
  assert.equal(readState(repo.layout.state).bench_publication?.outcome, verdict);
  assert.equal(repo.git.commit(ref), null, "terminal publication releases the ref");
});

test("failed held replacements stop at the attempt limit and release the next benchmark", async t => {
  const { repo, at, gate, commit } = await heldBenchmarkFixture(t);
  const ref = `refs/full-check/benchmarks/${commit.slice(0, 12)}`;
  let renders = 0;
  for (let attempt = 0; attempt < 5; attempt++) {
    repo.commit({ "main.txt": String(attempt) }, "advancing main");
    const fx = at(NIGHT);
    fx.publisher = () => { renders++; return { status: 1, output: "fixture renderer failed" }; };
    await cycle(fx);
  }
  const beforeNext = at(new Date(SLOT_END.getTime() - MINUTE)), main = repo.git.commit("refs/heads/main");
  beforeNext.publisher = () => { renders++; return { status: 1, output: "fixture renderer failed" }; };
  for (let cycleNumber = 0; cycleNumber < 4 && verified(repo) !== main; cycleNumber++) await cycle(beforeNext);
  assert.equal(verified(repo), main, "the next night has a new verified commit");
  const next = at(NEXT_NIGHT);
  for (let cycleNumber = 0; cycleNumber < 4 && !next.units.running(BENCH_UNIT); cycleNumber++) await cycle(next);
  const state = readState(repo.layout.state), bench = state.bench_publication!;
  const reports = state.tasks.filter(report => report.line.includes("The nightly benchmark run") && report.line.includes("3 attempt(s) made")).length;
  const result = { renders, attempts: bench.attempts, outcome: bench.outcome, reports, builds: gate.measured.filter(row => row.label === "bench-build").length };
  assert.deepEqual(result, { renders: 2, attempts: 3, outcome: "given-up", reports: 1, builds: 2 }, next.lines.join("\n"));
  assert.ok(bench.settled);
  assert.equal(bench.replacement, undefined);
  assert.equal(repo.git.commit(ref), null);
});

test("a failed enqueue replays the adapter once and counts if the queue stays unreadable", async t => {
  const { repo, fx, at, entry } = await heldBenchmarkFixture(t);
  const answer = fx.queue.answer;
  const submissions: [string, boolean | undefined][] = [];
  fx.queue.answer = sha => {
    assert.equal(sha, entry.sha, "enqueue and replay read candidate identity through the adapter");
    return answer(sha);
  };
  fx.queue.submit = (sha, options) => {
    submissions.push([sha, options?.once]);
    throw Error("fixture queue is unreadable during enqueue");
  };
  assert.equal(await cycle(fx), "benchmarks");
  const failed = readState(repo.layout.state).bench_publication!;
  assert.deepEqual([failed.attempts, failed.outcome, submissions.length], [2, "failed", 2]);
  assert.deepEqual(submissions, [[submissions[0]![0], true], [submissions[0]![0], true]]);
  assert.match(failed.result, /fixture queue is unreadable during enqueue/);
  await cycle(at(NIGHT));
  assert.equal(submissions.length, 2);
});

test("an external withdrawal never resumes a replacement intent for another submission", async t => {
  const { repo, fx, queue, entry } = await heldBenchmarkFixture(t);
  const state = readState(repo.layout.state);
  const different = repo.commit({ "a.txt": "other submission" }, "other submission");
  state.bench_publication!.replacement = { submitted: different, attempt: 2 };
  writeState(repo.layout.state, state);
  assert.equal(queue.withdraw(entry.id), "withdrawn");
  await cycle(fx);
  const settled = readState(repo.layout.state).bench_publication!;
  assert.equal(settled.outcome, "withdrawn");
  assert.equal(settled.attempts, 1);
  assert.equal(settled.replacement, undefined);
  assert.equal(fx.queue.submitted.length, 1);
});

for (const failing of ["render", "submit"] as const) test(`a failed replacement ${failing} counts once and waits for new main`, async t => {
  const { repo, at, fx, queue, entry, commit } = await heldBenchmarkFixture(t);
  const submit = fx.queue.submit, failed = "fixture replacement failure";
  let failures = 0;
  const failedCalls = failing === "submit" ? 2 : 1;
  if (failing === "render") fx.publisher = () => { failures++; return { status: 1, output: failed }; };
  else fx.queue.submit = () => { failures++; throw Error(failed); };
  assert.equal(await cycle(fx), "benchmarks");
  const first = readState(repo.layout.state).bench_publication!;
  assert.deepEqual([first.submitted, first.attempts, first.outcome], [entry.sha, 2, "failed"]);
  assert.deepEqual(first.replacement, { submitted: entry.sha, attempt: 3, failed_on: commit });
  assert.equal(queue.result(entry.id)?.state, "withdrawn");
  assert.match(first.result, /Waiting for main to move before retrying attempt 3/);
  assert.ok(first.result.includes(commit.slice(0, 12)));
  assert.equal(failures, failedCalls);

  const restarted = at(NIGHT);
  const publish = restarted.publisher;
  restarted.publisher = (...args) => { failures++; return publish(...args); };
  await cycle(restarted);
  assert.equal(failures, failedCalls, "restart on the failed main makes no new attempt");
  assert.deepEqual(readState(repo.layout.state).bench_publication, first);
  assert.equal(fx.queue.submitted.length, 1);

  fx.queue.submit = submit;
  const newest = repo.commit({ "a.txt": "new main" }, "new main");
  assert.equal(await cycle(at(NIGHT)), "benchmarks");
  const replacement = readState(repo.layout.state).bench_publication!;
  assert.deepEqual([replacement.outcome, replacement.attempts, replacement.base], ["submitted", 3, newest]);
  assert.equal(replacement.replacement, undefined);
  assert.equal(fx.queue.submitted.length, 2);
  assert.deepEqual(queue.waiting().map(item => item.sha), [replacement.submitted]);
});

for (const outcome of ["cooldown", "no-record", "interrupted"] as const) test(`a benchmark ${outcome} survives a controller stop at every state save`, async t => {
  async function setup() {
    const bench = stubBench(outcome === "cooldown" ? { refuse: ["fixture admission refusal"] } : { noRecord: true });
    const fixture = await benchmarkSaveFixture(t, bench);
    if (outcome === "interrupted") {
      fixture.fx.units.stop(BENCH_UNIT);
      await cycle(fixture.fx);
      assert.equal(fixture.fx.units.running(BENCH_UNIT), true);
      fixture.fx.units.stop(BENCH_UNIT);
    } else measureIn(fixture.fx);
    return fixture;
  }
  const trial = await setup(), count = (await controllerSaves(t, trial.fx)).length;
  assert.ok(count >= 3, `observed ${count} ${outcome} saves`);
  t.diagnostic(`restarting at ${count} ${outcome} saves`);
  for (let stop = 1; stop <= count; stop++) {
    const { repo, gate, at, fx, measuring } = await setup();
    const saved = (await controllerSaves(t, fx, stop)).at(-1)!;
    if (!saved.benchmarks_due?.measuring) {
      if (outcome === "cooldown") assert.equal(saved.benchmarks_due?.asked, NIGHT.toISOString());
      else assert.equal(saved.tasks.filter(report => report.line.includes(measuring.run)).length, 1);
    }
    await cycle(at(NIGHT));
    const final = readState(repo.layout.state);
    if (outcome === "cooldown") {
      assert.equal(final.benchmarks_due?.asked, NIGHT.toISOString());
      assert.equal(final.benchmarks_due?.measuring, undefined);
    } else {
      assert.equal(final.bench?.outcome, outcome);
      assert.equal(final.tasks.filter(report => report.line.includes(measuring.run)).length, 1);
    }
    assert.equal(gate.measured.filter(row => row.label === "bench-build").length, 1);
    assert.equal(fx.queue.submitted.length, 0);
  }
});

for (const transition of ["rollover", "settlement", "retry", "adoption"] as const) test(`benchmark ${transition} survives a controller stop at every state save`, async t => {
  async function setup() {
    const fixture = await benchmarkSaveFixture(t), { repo, fx, commit, at } = fixture;
    measureIn(fx);
    assert.equal(await cycle(fx), "benchmarks");
    const state = readState(repo.layout.state), publication = state.bench_publication!;
    const newest = transition === "retry" || transition === "adoption" ? repo.commit({ "a.txt": "new main" }, "new main") : commit;
    const now = transition === "rollover" ? SLOT_END : NIGHT;
    const next = at(now);
    if (transition === "rollover") {
      state.benchmarks_due = { since: state.nightly!, until: SLOT_END.toISOString() };
      writeState(repo.layout.state, state);
    } else if (transition === "settlement" || transition === "retry") {
      const verdict = transition === "settlement" ? "landed" : "refused";
      fx.queue.answers.set(publication.submitted!, answer(verdict, verdict));
    } else {
      const active = newMeasurement(TEST_MEASUREMENT, repo.layout.runs, BEFORE, {
        commit: newest, controller: commit, label: "core-probe", steps: ["tests"], options: { rank: "culprit-search" },
      });
      state.measurement = { ...active, owner: { slot: "running probe", base: newest, reverts: [], steps: ["tests"] } };
      state.searching = { part: "core", commit: newest, run: "red core", start: newest, probes: {} };
      state.now = { doing: "benchmarks", commit, since: NIGHT.toISOString() };
      const { bench_publication: _publication, ...legacy } = state;
      writeFileSync(repo.layout.state, JSON.stringify({ ...legacy, version: 2, bench: publication }));
      assert.equal(next.units.start({ name: TEST_MEASUREMENT, cwd: repo.root, command: ["retained probe"], log: join(repo.root, "probe.log") }), null);
    }
    return { ...fixture, next, now, newest, publication, state };
  }
  const trial = await setup(), count = (await controllerSaves(t, trial.next)).length;
  const minimum = { rollover: 4, settlement: 3, retry: 6, adoption: 1 }[transition];
  assert.ok(count >= minimum, `observed ${count} ${transition} saves`);
  t.diagnostic(`restarting at ${count} ${transition} saves`);
  for (let stop = 1; stop <= count; stop++) {
    const { repo, gate, at, next, now, newest, publication, state } = await setup();
    const saved = (await controllerSaves(t, next, stop)).at(-1)!;
    assert.equal(saved.bench_publication?.record, publication.record, `record owner at save ${stop} of ${count}`);
    assert.equal(saved.benchmarks_due?.measuring, undefined);
    if (transition === "rollover" && saved.nightly === now.toISOString()) {
      assert.equal(saved.bench?.outcome, "not-run");
      assert.ok(saved.benchmarks_due && Date.parse(saved.benchmarks_due.until) > now.getTime(), "the rollover save includes the new slot");
    }
    await cycle(at(now));
    const final = readState(repo.layout.state);
    assert.equal(final.bench_publication?.record, publication.record);
    assert.equal(gate.measured.filter(row => row.label === "bench-build").length, 1);
    assert.equal(next.queue.submitted.length, transition === "retry" ? 2 : 1, `after save ${stop} of ${count}`);
    assert.equal(final.bench_publication.submitted, next.queue.submitted.at(-1)?.commit);
    if (transition === "rollover") assert.ok(final.benchmarks_due && Date.parse(final.benchmarks_due.until) > now.getTime());
    if (transition === "settlement") assert.equal(final.bench_publication.outcome, "landed");
    if (transition === "retry") assert.deepEqual([final.bench_publication.attempts, final.bench_publication.base], [2, newest]);
    if (transition === "adoption") {
      assert.deepEqual(final.measurement, state.measurement);
      assert.deepEqual(final.now, { doing: "probe", commit: newest, since: BEFORE.toISOString() });
      assert.equal(final.version, 3);
    }
  }
});

test("a stopped controller can spend a benchmark retry recorded before dispatch", async t => {
  async function setup() {
    const fixture = await benchmarkSaveFixture(t);
    fixture.fx.units.stop(BENCH_UNIT);
    return fixture;
  }
  const trial = await setup(), saves = await controllerSaves(t, trial.fx);
  const retry = saves.findIndex(state => state.benchmarks_due?.measuring?.job?.starts === 2) + 1;
  assert.ok(retry >= 3, "the save hook sees the durable retry intent");
  const { repo, gate, at, fx } = await setup();
  await controllerSaves(t, fx, retry);
  assert.equal(fx.units.running(BENCH_UNIT), false, "the unit has not been dispatched at the cutoff");
  assert.equal(await cycle(at(NIGHT)), "benchmarks");
  assert.equal(readState(repo.layout.state).bench?.outcome, "interrupted");
  t.diagnostic(`retry intent saved at checkpoint ${retry} without dispatch. Restart records interrupted.`);
  assert.equal(gate.measured.filter(row => row.label === "bench-build").length, 1);
  assert.equal(fx.units.specs.filter(spec => spec.name === BENCH_UNIT).length, 1);
});

test("wide follows the latest verified at the gap boundary, without delaying core inside the gap", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  const at = (hour: number) => harness(repo, gate, { now: new Date(2026, 10, 6, hour, 17), idle: true });
  const first = repo.commit({ "a.txt": "1\n" }, "first");
  assert.equal(await cycle(at(9)), "core");
  assert.equal(await cycle(at(9)), "wide");
  const second = repo.commit({ "a.txt": "2\n" }, "second");
  assert.equal(await cycle(at(10)), "core");
  assert.equal(verified(repo), second);
  assert.equal(await cycle(at(12)), "idle");
  assert.match(readState(repo.layout.state).wide.waiting!, /minimum wide gap/);
  assert.equal(await cycle(at(13)), "wide");
  assert.deepEqual(gate.measured.filter(row => row.label === "wide").map(row => row.commit), [first, second]);
  assert.equal(readState(repo.layout.state).wide.waiting, undefined);
  assert.equal(await cycle(at(14)), "idle");
  assert.equal(readState(repo.layout.state).benchmarks_due, undefined, "daytime wide does not request benchmarks");
});

test("queued landings and memory waiters leave the wide start owed until the machine is idle", async t => {
  const repo = repository(t), gate = fakeGate(repo), queue = stubQueue();
  let waiting: string | null = "agent memory request waits: fixture proof";
  const at = () => harness(repo, gate, { queue, idle: true, memoryWaiter: () => waiting });
  const commit = repo.commit({ "a.txt": "1\n" }, "first");
  assert.equal(await cycle(at()), "core");
  queue.submit(commit);
  assert.equal(await cycle(at()), "idle");
  assert.equal(readState(repo.layout.state).wide.waiting, "a fixture landing is queued");
  queue.answers.set(commit, { state: "landed", at: at().now().toISOString(), message: "landed" });
  assert.equal(await cycle(at()), "idle");
  assert.equal(readState(repo.layout.state).wide.waiting, waiting);
  assert.equal(readState(repo.layout.state).wide.last_run, undefined);
  waiting = null;
  assert.equal(await cycle(at()), "wide");
  assert.equal(gate.measured.filter(row => row.label === "wide").length, 1);
});

test("nightly wide repeats unchanged verified inside the gap and blocks a new benchmark until idle", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits(), queue = stubQueue();
  let waiting: string | null = null;
  const at = (now: Date) => harness(repo, gate, { now, units, queue, idle: true, memoryWaiter: () => waiting });
  repo.commit({ "a.txt": "1\n" }, "first");
  assert.equal(await cycle(at(BEFORE)), "core");
  assert.equal(await cycle(at(new Date(2026, 10, 7, 2, 59))), "wide");
  waiting = "agent memory request waits: fixture proof";
  assert.equal(await cycle(at(NIGHT)), "idle");
  assert.equal(units.specs.length, 0, "nightly benchmark cannot skip its wide attempt");
  assert.match(readState(repo.layout.state).benchmarks_due!.waiting!, /nightly wide run waits/);
  waiting = null;
  assert.equal(await cycle(at(NIGHT)), "wide");
  assert.equal(gate.measured.filter(row => row.label === "wide").length, 2);
  assert.equal(await cycle(at(NIGHT)), "benchmarks");
  assert.equal(units.specs.at(-1)!.name, BENCH_UNIT);
});

test("a busy night enters normal wide admission at its deadline, while daytime remains idle-only", async t => {
  const repo = repository(t), gate = fakeGate(repo), queue = stubQueue(), units = stubUnits();
  const at = (now: Date) => harness(repo, gate, { now, queue, units, memoryWaiter: () => "agent memory request waits" });
  const first = repo.commit({ "a.txt": "1\n" }, "first");
  assert.equal(await cycle(at(BEFORE)), "core");
  queue.submit(first);
  assert.equal(await cycle(at(NIGHT)), "idle");
  const origin = readState(repo.layout.state).wide.since;
  const deadline = at(new Date(2026, 10, 7, 5));
  assert.equal(await cycle(deadline), "wide", "a restarted controller keeps the original night's deadline");
  assert.equal(readState(repo.layout.state).wide.since, origin);
  assert.ok(deadline.lines.some(line => line.includes("nightly wide idle deadline passed") && line.includes("full-check priority")));
  assert.equal(gate.measured.at(-1)!.label, "wide", "uses the normal full-check measurement path");
  repo.commit({ "a.txt": "2\n" }, "second");
  const daytime = at(new Date(2026, 10, 7, 12));
  assert.equal(await cycle(daytime), "core");
  assert.equal(await cycle(daytime), "benchmarks", "the fulfilled night's existing benchmark request still proceeds");
  assert.equal(await cycle(daytime), "idle");
  assert.equal(readState(repo.layout.state).wide.last_run!.commit, first);
});

test("a benchmark session's budget answers the night once, with or without a retained record", async t => {
  for (const kept of [true, false]) {
    const repo = repository(t), gate = fakeGate(repo), measured = stubBench();
    let attempts = 0;
    const bench: Bench = (tree, run) => {
      attempts++;
      const result = kept ? measured(tree, run) : { admitted: true as const, status: 124 };
      assert.ok(result.admitted);
      return { ...result, status: 124, budget: { milliseconds: 10, unreached: ["never-started"] } };
    };
    const at = machine(repo, gate, { bench });
    repo.commit({ "a.txt": "verified\n" }, "verified");
    await cycle(at(BEFORE));
    const night = at(NIGHT);
    await cycle(night);
    await cycle(night);
    measureIn(night);
    assert.equal(await cycle(night), "benchmarks");
    const state = readState(repo.layout.state);
    assert.equal(state.benchmarks_due, undefined);
    assert.deepEqual(state.bench!.budget, { milliseconds: 10, unreached: ["never-started"] });
    assert.ok(night.lines.some(line => line.includes("session time budget exhausted; unreached: never-started")));
    assert.equal(Boolean(state.bench_publication?.record), kept);
    await cycle(night);
    assert.equal(attempts, 1, "a budget is an outcome, so the controller never repeats that session");
  }
});

test("the nightly slot makes the benchmarks due; nts-bench measures verified in a unit and a tree of its own, and its record is published on the newest main", async t => {
  const repo = repository(t), gate = fakeGate(repo), bench = stubBench(), at = machine(repo, gate, { bench });
  const first = repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(at(BEFORE)); // the 22:00 slot finds nothing verified; the core verifies main
  assert.equal(verified(repo), first);
  const night = at(NIGHT);
  assert.equal(await cycle(night), "wide");
  assert.equal(bench.calls.length, 0, "the slot makes the benchmarks due; it does not run them");
  const coreBinary = join(repo.layout.target, "release/nts-bench");
  const originalDepInfo = readFileSync(coreBinary + ".d", "utf8");
  assert.equal(originalDepInfo, `${coreBinary}: ${join(repo.layout.tree, "Cargo.lock")}\n`);
  assert.equal(await cycle(night), "benchmarks", "built at verified, and its unit started");
  assert.deepEqual(gate.measured.map(m => `${m.label} ${m.steps.join(" ")}`).slice(-2), ["wide integrity", "bench-build build"], "nts-bench is built from the commit it measures");
  const starting = readState(repo.layout.state), measuring = starting.benchmarks_due?.measuring;
  assert.ok(measuring, starting.bench_publication?.result ?? "the benchmark did not start");
  assert.equal(measuring.commit, first);
  assert.ok(night.units.running(BENCH_UNIT));
  assert.equal(readFileSync(join(measuring.run, "nts-bench"), "utf8"), `nts-bench at ${first}\n`, "with the run's own copy of that build, which the next core run cannot build over");
  assert.equal(readFileSync(join(measuring.run, "nts"), "utf8"), `compiler at ${first}\n`, "and the nts its launch rows build with, from the same build");
  for (const binary of ["nts", "nts-bench"]) {
    const built = join(repo.layout.benchTarget, "release", binary);
    const depInfo = readFileSync(built + ".d", "utf8");
    assert.equal(depInfo, `${built}: ${join(repo.layout.bench, "Cargo.lock")}\n`);
    assert.equal(readFileSync(join(measuring.run, binary + ".d"), "utf8"), depInfo);
  }
  assert.equal(readFileSync(coreBinary + ".d", "utf8"), originalDepInfo, "the bench build leaves the core target alone");
  assert.equal(new Git(repo.layout.bench, repo.git.env).commit("HEAD"), first, "in the bench tree, at verified");
  // Main moves on while it measures.
  const moved = repo.commit({ "b.txt": "2\n" }, "lands while it measures");
  measureIn(night);
  assert.deepEqual(bench.calls, [repo.layout.bench]);
  assert.equal(await cycle(night), "benchmarks", "the night has its answer, and its record is published");
  const state = readState(repo.layout.state), results = state.bench_publication!.submitted!;
  assert.equal(state.benchmarks_due, undefined);
  assert.deepEqual([existsSync(join(measuring.run, "nts-bench")), existsSync(join(measuring.run, "nts")), existsSync(join(measuring.run, "nts.d")), existsSync(state.bench_publication!.record!), existsSync(join(measuring.run, BENCH_OUTCOME))], [false, false, false, true, true],
    "its copies of nts-bench and nts go once the unit ended; its record and outcome stay with its logs");
  assert.deepEqual([state.bench_publication?.commit, state.bench_publication?.measured, state.bench_publication?.outcome, state.bench_publication?.attempts, state.bench_publication?.base], [first, true, "submitted", 1, moved]);
  assert.deepEqual(night.submitted, [{ commit: results, first: false }]);
  assert.equal(repo.git.run(["rev-parse", `${results}^`]), moved, "published on the newest main, not on verified");
  assert.deepEqual(repo.git.run(["diff", "--name-only", moved, results]).split("\n"), [FULL_MD, `${RUNS}/${basename(state.bench_publication!.record!)}`]);
  assert.equal(readFileSync(state.bench_publication!.record!, "utf8"), repo.git.output(["show", `${results}:${RUNS}/${basename(state.bench_publication!.record!)}`]), "the record as nts-bench kept it");
  assertMessage(repo.git, results, /^results: retain benchmark run /);
  assert.equal(repo.git.commit(`refs/full-check/benchmarks/${first.slice(0, 12)}`), results, "kept reachable until it lands");
  assert.equal(state.bench_publication?.coverage, null, "the stand-in publication does not contain a typed benchmark record");
  // It lands; the next night, verified unchanged, measures nothing again.
  night.queue.answers.set(results, answer("landed", "LANDED", "f".repeat(40)));
  const next = at(NEXT_NIGHT);
  await cycle(next);
  assert.deepEqual([readState(repo.layout.state).bench_publication?.result, readState(repo.layout.state).bench_publication?.outcome, readState(repo.layout.state).bench_publication?.measured], ["landed as ffffffffffff", "landed", true]);
  assert.equal(bench.calls.length, 1);
  assert.ok(next.lines.some(line => line.includes("already measured")), next.lines.join("\n"));
});

function timedBenchmark(commit: string, day: string, timings: Record<string, number | Partial<Record<string, number>>>,
  inventory = Object.keys(timings), end?: { status: number | null; end: string; unreached: string[] }) {
  const digest = "b".repeat(64), date = `2026-11-${day}`;
  return sealRun({
    schemaVersion: 1, id: `${date}-${commit.slice(0, 12)}-test`, startedAt: `${date}T01:00:00Z`, finishedAt: `${date}T02:00:00Z`,
    complete: !end, inventory, columns: [...COLUMNS], sourceCommit: commit, compiler: { commit, sha256: digest },
    harness: { identity: digest, contract: "coverage-control", files: [] }, machine: { identity: "fixture", conditions: {} },
    comparators: Object.fromEntries(COMPARATORS.map(column => [column, { version: "1", commit, sha256: digest, command: [column] }])),
    verdictPolicy: POLICY, provenance: end ? { session: { kind: "recovered", ...end } } : {},
    rows: Object.entries(timings).map(([name, timing]) => ({
      name, workloadIdentity: createHash("sha256").update(name).digest("hex"), eligibleForBest: true, conditions: null, verdicts: {},
      cells: Object.fromEntries(COLUMNS.map(column => {
        const nanoseconds = typeof timing === "number" ? (column === "nts C" ? timing : 100) : timing[column];
        const cell: Cell = nanoseconds === undefined
          ? { status: "NOT_RUN", nanoseconds: null, spread: null, checksum: null, verified: false, reason: "fixture", details: null }
          : { status: "OK", nanoseconds, spread: 1, checksum: "4000000000000000", verified: true, reason: null, details: null };
        return [column, cell];
      })),
    })),
  });
}

const publishTimedBenchmark: Publisher = (tree, record, log) => {
  const git = observedGit(tree), path = `${RUNS}/${basename(record)}`;
  mkdirSync(join(tree, RUNS), { recursive: true });
  writeFileSync(join(tree, path), JSON.stringify(recordOf(parseRun(JSON.parse(readFileSync(record, "utf8"))))));
  writeFileSync(join(tree, FULL_MD), renderFull(readRuns(tree)));
  git.run(["add", "--", path, FULL_MD]);
  git.run(["commit", "-q", "-m", `results: retain benchmark run ${basename(record, ".json")}`, "--", path, FULL_MD]);
  writeFileSync(log, `${join(tree, path)}\n`);
  return { status: 0, output: `${join(tree, path)}\n` };
};

test("a night by hand first publishes the night left over, then measures the commit it is given and follows its record until it lands", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate, { publisher: publishTimedBenchmark });
  const left = repo.commit({ "a.txt": "verified\n" }, "verified");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  await cycle(night); await cycle(night);
  // The controller stops, and then the benchmarks unit, after one of its two rows.
  const { run } = readState(repo.layout.state).benchmarks_due!.measuring!;
  const { rows: _rows, ...metadata } = timedBenchmark(left, "07", { first: 100, second: 100 });
  const timing = { ns_per_op: 100, checksum: "4000000000000000", spread: 1 };
  const row = { name: "first", measured: { shown: "first", results: [timing, timing, null, timing, timing, null], absences: { outcomes: {} }, node: timing },
    failure: null, conditions: {}, spoiled: false, failed: [] };
  writeFileSync(join(run, SESSION_JOURNAL), [{ version: 1, metadata, cases: ["first", "second"], requested: [], lanes: null }, row]
    .map(line => JSON.stringify(line) + "\n").join(""));
  night.units.stop(BENCH_UNIT);

  const asked = repo.commit({ "a.txt": "asked for\n" }, "a commit nothing verified");
  const published: string[] = [];
  const hand = at(NIGHT, { bench: (_tree, folder) => {
    const partial = timedBenchmark(asked, "08", { first: 100 });
    const record = join(folder, partial.id + ".json");
    writeFileSync(record, JSON.stringify(partial));
    return { admitted: true, status: 0, record };
  } });
  hand.schedule = { nightly: "03:00", cadence: SPRINT_CADENCE }; // by hand, whatever the cadence
  const done = await nightlyAt(hand, asked, async () => {
    const state = readState(repo.layout.state), publication = state.bench_publication;
    if (state.benchmarks_due?.measuring) return measureIn(hand);
    assert.ok(publication?.submitted, "it waits only for a measurement or a landing");
    published.push(publication.commit);
    hand.queue.answers.set(publication.submitted, answer("landed", "LANDED", publication.submitted));
  });
  assert.equal(done, true);
  assert.deepEqual(published, [left, asked]);
  const state = readState(repo.layout.state);
  assert.equal(state.benchmarks_due, undefined);
  assert.deepEqual([state.bench?.commit, state.bench_publication?.outcome], [asked, "landed"]);
  const first = hand.submitted[0]!.commit;
  const record = readRun(JSON.parse(repo.git.output(["show", `${first}:${RUNS}/${metadata.id}.json`])));
  assert.deepEqual(record.rows.map(entry => [entry.name, entry.cells.node?.status]), [["first", "OK"], ["second", "NOT_RUN"]]);
});

test("publishing a partial night uses its named record and keeps the complete table", async t => {
  const repo = repository(t), gate = fakeGate(repo), source = "a".repeat(40);
  const baseline = timedBenchmark(source, "05", { measured: 100, unreached: 100 });
  const complete = timedBenchmark(source, "06", { measured: 100, unreached: 200 });
  const partial = timedBenchmark(source, "07", { measured: 200 }, complete.inventory,
    { status: 143, end: "SIGTERM (exit 143)", unreached: ["unreached"] });
  const history = [baseline, complete].map(recordOf), oldPage = renderFull(history);
  repo.commit({
    [`${RUNS}/${baseline.id}.json`]: JSON.stringify(history[0]),
    [`${RUNS}/${complete.id}.json`]: JSON.stringify(history[1]),
    [FULL_MD]: oldPage,
  }, "complete benchmark history");
  const at = machine(repo, gate, { publisher: publishTimedBenchmark, bench: (_tree, run) => {
    const record = join(run, partial.id + ".json");
    writeFileSync(record, JSON.stringify(partial));
    return { admitted: true, status: 143, record };
  } });
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  await cycle(night); await cycle(night); measureIn(night);
  assert.equal(await cycle(night), "benchmarks");
  const state = readState(repo.layout.state), publication = state.bench_publication!;
  assert.deepEqual(publication.slower, ["measured"]);
  assert.deepEqual(Object.values(publication.coverage!), Array.from({ length: 3 }, () => coverage(1, 1)));
  const page = repo.git.output(["show", `${publication.submitted}:${FULL_MD}`]);
  assert.ok(page.startsWith(oldPage));
  assert.match(page.slice(oldPage.length), /Latest partial run[\s\S]*Unreached workloads: unreached/);
  assert.ok(night.lines.some(line => line.includes("slower than their own best") && line.includes(": measured (")));
  assert.ok(!night.lines.some(line => line.includes("slower than their own best") && line.includes(": unreached (")));
});

for (const { sealed, exitStatus, tornCopy } of [
  { sealed: true, exitStatus: null },
  { sealed: true, exitStatus: null, tornCopy: true },
  { sealed: false, exitStatus: null },
  { sealed: false, exitStatus: 143 },
]) test(`a lost benchmark unit recovers before checkout (sealed: ${sealed}, exit: ${exitStatus}, torn copy: ${Boolean(tornCopy)})`, async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate, { publisher: publishTimedBenchmark });
  const commit = repo.commit({ "a.txt": "verified\n" }, "verified");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  await cycle(night); await cycle(night);
  const { run } = readState(repo.layout.state).benchmarks_due!.measuring!;
  const complete = timedBenchmark(commit, "07", { first: 100, second: 100 });
  const { rows: _rows, ...metadata } = complete;
  const journal = join(run, SESSION_JOURNAL), local = join(repo.layout.bench, RUNS, complete.id + ".json");
  const observation = { ns_per_op: 100, checksum: "4000000000000000", spread: 1 };
  const frame = (name: string) => JSON.stringify({
    name, measured: { shown: name, workload: null, source_capture: null, results: [observation, observation, null, observation, observation, null],
      absences: { outcomes: {}, jvm: null, cpp: null }, node: observation, bun: observation },
    failure: null, conditions: {}, spoiled: false, failed: [],
  });
  writeFileSync(journal, [
    JSON.stringify({ version: 1, metadata, cases: complete.inventory, requested: [], lanes: null }),
    ...(sealed ? complete.inventory : ["first"]).map(frame), "",
  ].join("\n"));
  if (exitStatus !== null) writeFileSync(journal + ".exit.json", JSON.stringify({ status: exitStatus, oom: true }));
  const bytes = JSON.stringify(complete, null, 2) + "\n";
  if (sealed) {
    mkdirSync(dirname(local), { recursive: true });
    writeFileSync(local, bytes);
  }
  if (tornCopy) writeFileSync(join(run, complete.id + ".json"), bytes.slice(0, 128));
  night.units.stop(BENCH_UNIT);
  const restarted = at(NIGHT), checkout = restarted.checkout;
  let cleaned = false;
  restarted.checkout = (tree, revision) => {
    if (tree === repo.layout.bench && sealed) {
      assert.equal(readFileSync(join(run, complete.id + ".json"), "utf8"), bytes, "bytes survive before any checkout can discard the source");
      assert.ok(existsSync(local));
      checkout(tree, revision);
      assert.equal(existsSync(local), false, "the controller's normal clean removes the untracked ordinary JSON");
      cleaned = true;
    } else checkout(tree, revision);
  };
  assert.equal(await cycle(restarted), "benchmarks");
  const state = readState(repo.layout.state), publication = state.bench_publication;
  assert.equal(restarted.units.specs.filter(spec => spec.name === BENCH_UNIT).length, 1, "the attempt with a journal is never started again");
  assert.equal(cleaned, sealed);
  assert.ok(publication, JSON.stringify(state.bench));
  assert.equal(publication.exitStatus, exitStatus);
  assert.equal(publication.oom, exitStatus === null ? undefined : true);
  const kept = readFileSync(publication.record, "utf8"), record = parseRun(JSON.parse(kept));
  assert.equal(record.complete, sealed);
  if (sealed) assert.equal(kept, bytes);
  else {
    assert.deepEqual(record.rows.map(row => [row.name, row.cells.node?.status]), [["first", "OK"], ["second", "NOT_RUN"]]);
    assert.match(renderFull([record]), /after measuring 1 of 2 workloads/);
    assert.match(renderFull([record]), exitStatus === null ? /unknown exit status/ : /OOM kill, SIGTERM \(exit 143\)/);
    assert.equal(JSON.parse(kept).provenance.session.status, exitStatus);
  }
  const status = fullCheckStatus(state, { main: null, verified: null, unverified: null, landedAt: () => "", controller: null, count: null, now: NIGHT });
  assert.match(statusText(status), exitStatus === null ? /unknown nts-bench exit status/ : /OOM kill, nts-bench exited 143/);
});

for (const ending of ["sealed", "prefix", "no journal", "wrapper prefix", "supervisor prefix", "supervisor no journal"] as const)
test(`a named benchmark stop after budget survives controller restart (${ending})`, async t => {
  const supervisorExpired = ending.startsWith("supervisor");
  const noJournal = ending.endsWith("no journal"), lostReply = ending === "prefix" || ending === "no journal";
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate, { publisher: publishTimedBenchmark });
  const commit = repo.commit({ "a.txt": "verified\n" }, "verified");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  await cycle(night); await cycle(night);
  const { run, job } = readState(repo.layout.state).benchmarks_due!.measuring!;
  const unit = "nts-bench-session-11111111-2222-4333-8444-555555555555", stops: string[] = [];
  const budgetMs = 60_000;
  writeFileSync(join(run, SESSION_UNIT), JSON.stringify({ unit, budgetMs, budgetUntil: +NIGHT + budgetMs }));
  const realRunning = night.units.running;
  let phase: "deactivating" | "unobservable" | "gone" = "deactivating";
  night.units.running = name => {
    if (name !== unit) return realRunning(name);
    if (phase === "unobservable") throw Error("fixture manager unavailable");
    return phase === "deactivating";
  };
  if (ending !== "wrapper prefix") night.units.stop(BENCH_UNIT);

  const complete = timedBenchmark(commit, "07", { first: 100, second: 100 });
  const { rows: _rows, ...metadata } = complete;
  const journal = join(run, SESSION_JOURNAL), sealed = join(repo.layout.bench, RUNS, complete.id + ".json");
  const payload = (name: string) => JSON.stringify({ name, measured: null, failure: null, conditions: {}, spoiled: false, failed: [] }) + "\n";
  const prefix = JSON.stringify({ version: 1, metadata, cases: complete.inventory, requested: [], lanes: null }) + "\n" + payload("first");
  if (!noJournal) writeFileSync(journal, prefix);
  const recovered = join(run, complete.id + ".json");
  const bytes = JSON.stringify(complete, null, 2) + "\n";
  const detect = (milliseconds: number) => {
    const fx = at(new Date(+NIGHT + milliseconds));
    fx.stopBenchmarkUnit = name => {
      assert.equal(readMeasurementUnit(run)?.budgetExpired, true, "the budget decision is durable before stop");
      assert.equal(readState(repo.layout.state).benchmarks_due?.nestedDrain?.stopRequested, undefined);
      stops.push(name);
      if (lostReply) {
        phase = "gone";
        throw new Error("the unit drained before the stop reply");
      }
    };
    const checkout = fx.checkout;
    fx.checkout = (tree, revision) => {
      if (tree === repo.layout.bench) {
        assert.equal(phase, "gone", "the bench tree belongs to the deactivating measurement");
        if (ending === "sealed") assert.equal(readFileSync(recovered, "utf8"), readFileSync(sealed, "utf8"));
      }
      checkout(tree, revision);
    };
    return fx;
  };
  const statusAt = (ms: number) => statusText(fullCheckStatus(readState(repo.layout.state), {
    main: null, verified: null, unverified: null, landedAt: () => "", controller: null, count: null, now: new Date(+NIGHT + ms),
  }));
  if (ending !== "wrapper prefix" && !supervisorExpired) {
    await cycle(detect(0));
    assert.match(statusAt(0), new RegExp(`waiting for benchmark measurement ${unit} to drain \\(for 0 s\\)`));
    assert.equal(existsSync(recovered), false);
    assert.equal(existsSync(join(run, "nts-bench")), true);
    assert.equal(readState(repo.layout.state).bench_publication, undefined);
    phase = "unobservable";
    await cycle(detect(2_000));
    assert.match(statusAt(2_000), new RegExp(`cannot observe benchmark measurement ${unit}.*for 2 s`));
    assert.deepEqual(stops, []);
  }

  if (supervisorExpired) {
    expireMeasurementBudget(run, readMeasurementUnit(run)!);
    assert.equal(readState(repo.layout.state).benchmarks_due?.nestedDrain, undefined);
  } else {
    phase = "deactivating";
    await cycle(detect(66_000));
    if (!lostReply) await cycle(detect(67_000));
    assert.deepEqual(stops, [unit], "only the overdue nested unit is stopped");
    assert.match(statusAt(67_000), lostReply ? /drained before the stop reply/ : /stop requested after the session budget/);
    assert.equal(readState(repo.layout.state).tasks.filter(entry => entry.line.includes(unit) && entry.line.includes("exceeded")).length, 1);
    assert.equal(readState(repo.layout.state).benchmarks_due?.nestedDrain?.stopRequested, lostReply ? undefined : true);
  }
  assert.equal(readMeasurementUnit(run)?.budgetExpired, true);
  assert.equal(existsSync(recovered), false);

  phase = "gone";
  if (ending === "sealed") {
    writeFileSync(journal, prefix + payload("second"));
    writeFileSync(journal + ".exit.json", JSON.stringify({ status: 0, oom: false }));
    mkdirSync(dirname(sealed), { recursive: true });
    writeFileSync(sealed, bytes);
  } else if (ending === "wrapper prefix") {
    await cycle(detect(68_000));
    assert.match(statusAt(68_000), /drained after its budget expired; waiting for nts-full-check-bench/);
    assert.equal(readMeasurementUnit(run)?.budgetExpired, true);
    assert.equal(recoverSession(repo.layout.bench, journal, { status: 143 }).record, recovered);
    writeOutcome(job!.outcome, { status: 1, payloadStatus: 143, admitted: true, record: recovered });
    night.units.stop(BENCH_UNIT);
  }
  const restarted = detect(69_000);
  assert.equal(await cycle(restarted), "benchmarks");
  assert.deepEqual(stops, supervisorExpired ? [] : [unit]);
  assert.equal(restarted.units.specs.filter(spec => spec.name === BENCH_UNIT).length, 1, "a budget stop never starts the session again");
  const state = readState(repo.layout.state);
  assert.equal(state.benchmarks_due, undefined);
  const unreached = ending.endsWith("prefix") ? ["second"] : [];
  const exitStatus = ending === "sealed" ? 0 : ending === "wrapper prefix" ? 143 : null;
  assert.deepEqual(state.bench?.budget, { milliseconds: budgetMs, unreached });
  assert.equal(state.bench?.exitStatus, exitStatus);
  if (noJournal) {
    assert.equal(state.bench?.outcome, "not-run");
    assert.match(state.bench!.result, /session time budget exhausted before the measurement opened its journal/);
    assert.equal(state.bench_publication, undefined);
  } else {
    assert.equal(state.bench?.outcome, "record");
    const saved = readFileSync(state.bench_publication!.record, "utf8");
    if (ending === "sealed") assert.equal(saved, bytes);
    else {
      const record = parseRun(JSON.parse(saved));
      assert.equal(record.complete, false);
      assert.deepEqual(record.rows.map(row => row.name), ["first", "second"]);
      assert.equal(record.rows[1]!.cells.node?.status, "NOT_RUN");
      assert.deepEqual(JSON.parse(saved).provenance.session, {
        kind: "recovered", status: exitStatus, budgetMs,
        end: `session time budget exhausted (${exitStatus === null ? "unknown exit status" : "SIGTERM (exit 143)"})`, unreached,
      });
    }
  }
});

test("a controller that restarts while nts-bench measures adopts its unit by name, and the core runs beside it; a unit gone without an outcome is started once more, then the night is given up", async t => {
  const repo = repository(t), gate = fakeGate(repo), bench = stubBench(), at = machine(repo, gate, { bench });
  const first = repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(at(BEFORE));
  assert.equal(await cycle(at(NIGHT)), "wide");
  assert.equal(await cycle(at(NIGHT)), "benchmarks");
  const { job, run } = readState(repo.layout.state).benchmarks_due!.measuring!;
  assert.deepEqual(job, { unit: BENCH_UNIT, outcome: join(run, BENCH_OUTCOME), at: job!.at, starts: 1 }, "the state names the unit and its outcome");
  // A controller that restarts finds it measuring, and runs the core on the newest main beside it.
  const after = at(new Date(2026, 10, 7, 4, 0)), moved = repo.commit({ "b.txt": "2\n" }, "lands while it measures");
  assert.equal(await cycle(after), "core");
  assert.equal(gate.measured.at(-1)!.commit, moved);
  assert.equal(verified(repo), moved);
  assert.equal(new Git(repo.layout.bench, repo.git.env).commit("HEAD"), first, "a live session keeps the checkout that built it");
  assert.equal(after.units.specs.length, 1, "no second benchmarks unit");
  assert.equal(await cycle(after), "idle", "nothing holds it, and nothing waits for it");
  // Stopped by hand part way: gone, with no outcome. Started once more, in its tree set up afresh.
  writeFileSync(join(repo.layout.bench, "half-run.txt"), "x\n");
  after.units.stop(BENCH_UNIT);
  assert.equal(await cycle(after), "idle");
  assert.equal(after.units.specs.length, 2, "started once more");
  assert.equal(existsSync(join(repo.layout.bench, "half-run.txt")), false);
  assert.equal(new Git(repo.layout.bench, repo.git.env).commit("HEAD"), first, "at the commit it measures, not the newest verified");
  assert.equal(readState(repo.layout.state).benchmarks_due!.measuring!.job!.starts, 2);
  // Gone again: the night is given up as a task.
  after.units.stop(BENCH_UNIT);
  assert.equal(await cycle(after), "benchmarks");
  assert.equal(after.units.specs.length, 2, "never a third time");
  const given = readState(repo.layout.state);
  assert.equal(given.benchmarks_due, undefined);
  assert.deepEqual([given.bench?.outcome, given.bench?.measured], ["interrupted", false]);
  assert.ok(given.tasks.some(one => one.line === `- The nightly benchmarks at ${first.slice(0, 12)} did not finish: ${BENCH_UNIT} is gone and wrote no outcome, `
    + `started 2 time(s); see ${join(run, BENCH_UNIT_LOG)}. The next nightly slot measures again.`), JSON.stringify(given.tasks));
  assert.equal(bench.calls.length, 0);
});

test("a refused results commit is published again on the newest main, a held one at once; past its attempts it is a task", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate, { bench: stubBench() });
  const first = repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  await cycle(night);
  await cycle(night);
  measureIn(night);
  assert.equal(await cycle(night), "benchmarks");
  const published = readState(repo.layout.state).bench_publication!.submitted!;
  night.queue.answers.set(published, answer("refused", `${published.slice(0, 12)} conflicts with main in ${FULL_MD}`));
  assert.equal(await cycle(night), "idle", "on the main it was published on, it would be refused the same way");
  assert.equal(readState(repo.layout.state).bench_publication!.outcome, "failed");
  const moved = repo.commit({ "elsewhere.txt": "x\n" }, "main moves on");
  assert.equal(await cycle(night), "benchmarks", "published again first, before the core takes the new main");
  const again = readState(repo.layout.state).bench_publication!;
  assert.deepEqual([again.attempts, again.base, again.answer, again.settled, again.outcome], [2, moved, undefined, undefined, "submitted"]);
  assert.equal(repo.git.run(["rev-parse", `${again.submitted}^`]), moved, "on the newest main");
  assert.equal(repo.git.commit(`refs/full-check/benchmarks/${first.slice(0, 12)}`), again.submitted);
  assert.ok(night.lines.some(line => line.includes(`refused: ${published.slice(0, 12)} conflicts with main`) && line.includes(`its record is published again on main ${moved.slice(0, 12)}`)), night.lines.join("\n"));
  night.queue.answers.set(again.submitted!, answer("held", "held: the check could not finish"));
  assert.equal(await cycle(night), "benchmarks", "a held one is published again at once");
  assert.deepEqual(night.withdrawn, [again.submitted], "withdrawn first, so it never lands behind its replacement");
  const third = readState(repo.layout.state).bench_publication!;
  assert.equal(third.attempts, RECORDS_ATTEMPTS);
  night.queue.answers.set(third.submitted!, answer("refused", "red: records FAIL"));
  repo.commit({ "later.txt": "x\n" }, "main moves on again");
  assert.equal(await cycle(night), "core", "not published again: the core takes the new main");
  const given = readState(repo.layout.state);
  assert.deepEqual([typeof given.bench_publication?.settled, given.bench_publication?.outcome], ["string", "given-up"]);
  assert.ok(given.tasks.some(one => one.line === `- The nightly benchmark run at ${first.slice(0, 12)} did not land: refused: red: records FAIL; not published again: ${RECORDS_ATTEMPTS} attempt(s) made. `
    + `Its record ${third.record} is kept with its run's logs; publish it on main with tooling/bench/run-record.ts publish.`), JSON.stringify(given.tasks));
  assert.equal(night.submitted.length, RECORDS_ATTEMPTS);
});

test("a publication that fails is made again once main moves, and a record main has already leaves nothing to publish", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits(), queue = stubQueue(), bench = stubBench();
  let publisher: Publisher = (_tree, _record, log) => { writeFileSync(log, "schema: no such column\n"); return { status: 1, output: "schema: no such column\n" }; };
  const at = (now: Date) => harness(repo, gate, { now, units, queue, bench, idle: true, publisher: (tree, record, log) => publisher(tree, record, log) });
  repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  await cycle(night);
  await cycle(night);
  measureIn(night);
  assert.equal(await cycle(night), "benchmarks");
  const failed = readState(repo.layout.state).bench_publication!;
  assert.deepEqual([failed.outcome, failed.submitted, failed.attempts], ["failed", null, 1]);
  assert.match(failed.result, /^run-record\.ts publish exited 1 on main [0-9a-f]{12} \(attempt 1\); see /);
  // main moves; main already has the record and its page, as a hand publication would leave it.
  publisher = (tree, record, log) => { writeFileSync(log, `${join(tree, RUNS, basename(record))}\n`); return { status: 0, output: "" }; };
  repo.commit({ "b.txt": "2\n" }, "main moves on");
  assert.equal(await cycle(night), "benchmarks");
  const nothing = readState(repo.layout.state).bench_publication!;
  assert.deepEqual([nothing.outcome, typeof nothing.settled, nothing.attempts], ["nothing", "string", 2]);
  assert.match(nothing.result, /^nothing left to publish on main/);
});

test("one night's run is in flight at a time: a night due while the last run waits to land measures once it lands", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate, { bench: stubBench() });
  repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  await cycle(night);
  await cycle(night);
  measureIn(night);
  assert.equal(await cycle(night), "benchmarks");
  const published = readState(repo.layout.state).bench_publication!.submitted!;
  // It waits in the landing queue past the next night, and verified moves meanwhile.
  const second = repo.commit({ "b.txt": "2\n" }, "two");
  assert.equal(await cycle(night), "core");
  assert.equal(verified(repo), second);
  const next = at(NEXT_NIGHT);
  assert.equal(await cycle(next), "idle", "a queued results landing holds the nightly wide start");
  assert.equal(next.units.specs.length, 1);
  assert.match(readState(repo.layout.state).benchmarks_due!.waiting!, /^the nightly wide run waits: a fixture landing is queued$/);
  next.queue.answers.set(published, answer("landed", "LANDED", "e".repeat(40)));
  assert.equal(await cycle(next), "wide", "landed, the nightly wide attempt runs first");
  assert.equal(await cycle(next), "benchmarks", "then the night measures");
  assert.equal(next.units.specs.length, 2);
  assert.equal(readState(repo.layout.state).benchmarks_due!.measuring!.commit, second);
});

test("a nightly slot that comes while a night's run measures does not replace it, and is answered once it ends", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate, { bench: stubBench() });
  const first = repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  await cycle(night);
  await cycle(night);
  const answered = readState(repo.layout.state).nightly;
  const next = at(NEXT_NIGHT);
  assert.equal(await cycle(next), "idle", "the next nightly wide attempt waits for the existing benchmark unit");
  const still = readState(repo.layout.state);
  assert.deepEqual([still.nightly, still.benchmarks_due?.measuring?.commit], [answered, first], "the run measures on, and the slot waits for it");
  assert.ok(!next.lines.some(line => line.includes("replaced the night")), next.lines.join("\n"));
  measureIn(next);
  assert.equal(await cycle(next), "benchmarks");
  assert.equal(await cycle(next), "idle", "the completed benchmark's newly queued record still holds the wide start");
  assert.match(readState(repo.layout.state).wide.waiting!,/a fixture landing is queued/);
  assert.ok(next.lines.some(line => line.includes(`already measured verified ${first.slice(0, 12)}`)), next.lines.join("\n"));
  assert.notEqual(readState(repo.layout.state).nightly, answered, "answered once the run ended");
});

test("only a run that kept a record counts as measured: one that kept none ends the night as a task, and the next night measures the same verified", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate);
  const first = repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(at(BEFORE));
  const night = at(NIGHT, { bench: stubBench({ noRecord: true }) });
  assert.equal(await cycle(night), "wide");
  assert.equal(await cycle(night), "benchmarks");
  measureIn(night);
  assert.equal(await cycle(night), "benchmarks", "the night has its answer");
  const ended = readState(repo.layout.state);
  assert.equal(ended.bench?.outcome, "no-record");
  assert.equal(ended.bench?.measured, false);
  assert.match(ended.bench!.result, /^nts-bench exited 1: nts-bench committed no run record$/);
  assert.equal(ended.benchmarks_due, undefined);
  assert.ok(ended.tasks.some(one => one.line.includes("kept no run record")), JSON.stringify(ended.tasks));
  const bench = stubBench(), next = at(NEXT_NIGHT, { bench });
  assert.equal(await cycle(next), "benchmarks", "the missed night orders benchmarks before wide");
  measureIn(next);
  assert.equal(await cycle(next), "benchmarks");
  assert.equal(bench.calls.length, 1);
  assert.deepEqual([readState(repo.layout.state).bench?.commit, readState(repo.layout.state).bench?.measured], [first, true]);
});

test("an attempt not admitted keeps its logs and reason and leaves the benchmarks due, asked again later; a night that never ran is replaced by the next and says what held it", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  const refusal = "with-lock: pid 4242 is measuring; not starting another";
  const bench = stubBench({ refuse: [refusal, refusal] }), at = machine(repo, gate, { bench });
  const first = repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  assert.equal(await cycle(night), "wide");
  assert.equal(await cycle(night), "benchmarks");
  const refusedRun = readState(repo.layout.state).benchmarks_due!.measuring!.run;
  measureIn(night);
  assert.equal(await cycle(night), "idle", "not admitted, the cycle goes on");
  const waiting = readState(repo.layout.state);
  assert.equal(bench.calls.length, 1);
  assert.deepEqual([waiting.benchmarks_due?.waiting, waiting.benchmarks_due?.measuring], [`not admitted: ${refusal}; see ${refusedRun}`, undefined]);
  assert.equal(waiting.bench, undefined, "an attempt that started nothing ends nothing");
  assert.ok(existsSync(join(refusedRun, BENCH_OUTCOME)), "the refusal outcome survives");
  assert.equal(await cycle(night), "idle", "and it is not asked again at once");
  assert.equal(night.units.specs.length, 1);
  const later = at(new Date(NIGHT.getTime() + BENCH_ASK_AGAIN_MS));
  assert.equal(await cycle(later), "benchmarks", "asked again later");
  measureIn(later);
  assert.equal(await cycle(later), "idle");
  assert.equal(bench.calls.length, 2);
  // The next nightly slot comes first: it replaces the night, saying what held it, and measures.
  const next = at(NEXT_NIGHT);
  assert.equal(await cycle(next), "benchmarks", "a missed night precedes nightly wide");
  assert.ok(next.lines.some(line => line.includes(`not run: not admitted: ${refusal}; see `) && line.includes("the nightly slot at") && line.includes("replaced the night")), next.lines.join("\n"));
  measureIn(next);
  assert.equal(await cycle(next), "benchmarks");
  const measured = readState(repo.layout.state);
  assert.deepEqual([measured.bench_publication?.outcome, measured.bench_publication?.commit, measured.bench_publication?.measured], ["submitted", first, true], "measured, and its record submitted");
});

for (const route of ["core", "nightly-wide", "stale-core"] as const) test(`ordinary ${route} work keeps its order before a held culprit retry`, async t => {
  const repo = repository(t), gate = fakeGate(repo);
  let now = new Date(2026, 10, 6, 12);
  const fx = harness(repo, gate, { idle: true }); fx.now = () => now;
  const first = repo.commit({ "a.txt": "verified" }, "verified");
  await cycle(fx);
  const red = repo.commit({ "a.txt": "previous candidate" }, "previous candidate");
  const main = repo.commit({ "a.txt": "new candidate" }, "new main");
  if (route !== "core") now = new Date(2026, 10, 7, route === "stale-core" ? 6 : 3, 30);
  const state = readState(repo.layout.state);
  state.nightly = now.toISOString(); // No benchmark night is due in this control.
  state.wide.last_run = { commit: first, at: new Date(2026, 10, 6, 11).toISOString(), verdict: "green", failed: [], run: "previous wide" };
  const held = { commit: red, at: new Date(2026, 10, 6, 10).toISOString(), verdict: "red" as const, failed: [route === "nightly-wide" ? "integrity" : "tests"], run: "held red",
    search: { result: "held control", at: new Date(2026, 10, 6, 10).toISOString() } };
  if (route === "nightly-wide") {
    state.wide.last_green = state.wide.last_run;
    state.wide.last_run = held;
  } else state.core.last_run = held;
  if (route === "stale-core") fx.landedTimes = () => new Map([[red, new Date(now.getTime() - 7_200_001).toISOString()], [main, now.toISOString()]]);
  state.now = { doing: "records", commit: first, since: state.nightly }; // Left by an earlier controller, not an active outer operation.
  writeState(repo.layout.state, state);
  const before = gate.measured.length;
  const part = route === "nightly-wide" ? "wide" : "core";
  assert.equal(await cycle(fx), part);
  assert.deepEqual(gate.measured.slice(before)[0], { commit: part === "wide" ? first : main,
    steps: part === "wide" ? ["integrity"] : ["build", "tests", "typescript-c"], label: part,
    rank: route === "stale-core" ? "culprit-search" : "full-check" });
  assert.equal(readState(repo.layout.state).benchmarks_overdue, undefined);
  assert.equal(readState(repo.layout.state).now, undefined, "a completed top-level operation clears a stopped controller's old status");
});

for (const blocker of ["held-search", "cooldown", "publication"] as const) test(`completed records are followed before the ${blocker} wait`, async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate, { recorder: newCase() });
  const first = repo.commit(NEW_CASE, "rows to record");
  await cycle(fx);
  recordIn(fx);
  const state = readState(repo.layout.state), now = fx.now();
  state.nightly = now.toISOString();
  if (blocker === "held-search") {
    const red = repo.commit({ "a.txt": "old candidate" }, "old candidate");
    state.core.last_run = { commit: red, at: now.toISOString(), verdict: "red", failed: ["tests"], run: "red",
      search: { result: "held control", at: new Date(now.getTime() - 3_600_000).toISOString() } };
  } else {
    state.benchmarks_overdue = true;
    state.benchmarks_due = { since: now.toISOString(), until: new Date(now.getTime() + 86_400_000).toISOString(),
      ...(blocker === "cooldown" ? { asked: now.toISOString(), waiting: "the prior admission refusal" } : {}) };
    if (blocker === "publication") {
      const submitted = "b".repeat(40); fx.queue.submit(submitted);
      state.bench_publication = { commit: first, at: now.toISOString(), run: repo.root, result: "queued", measured: true, record: join(repo.root, "record.json"), submitted };
    }
  }
  writeState(repo.layout.state, state);
  const before = gate.measured.length;
  assert.equal(await cycle(fx), "records");
  assert.ok(readState(repo.layout.state).core.records!.submitted);
  assert.equal(gate.measured.length, before, "following completed records starts no core, wide or culprit measurement");
});

test("an overdue night waiting for a prior publication lets core and records start", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate);
  const first = repo.commit({ "a.txt": "first" }, "first verified");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  await cycle(night); await cycle(night); measureIn(night); await cycle(night);
  repo.commit({ "a.txt": "new verified" }, "new verified while the record waits");
  assert.equal(await cycle(night), "core");
  const newest = repo.commit(NEW_CASE, "more main work while the benchmark still waits to land");
  const afterOutage = at(new Date(2026, 10, 9, 4));
  assert.equal(await cycle(afterOutage), "core");
  assert.equal(verified(repo), newest);
  const waiting = readState(repo.layout.state);
  assert.equal(waiting.benchmarks_overdue, true);
  assert.equal(waiting.benchmarks_due!.waiting, `the run at ${first.slice(0, 12)} still waits to land (${waiting.bench_publication!.result})`);
  assert.deepEqual(afterOutage.units.specs.map(spec => spec.name), [BENCH_UNIT, recordsUnitName("core")]);
});

test("a measured night answered before dawn detects the following skipped slot", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate);
  repo.commit({ "a.txt": "first" }, "first verified");
  await cycle(at(new Date(2026, 10, 8, 1)));
  const late = at(new Date(2026, 10, 9, 1)); // Answers Nov 8's 03:00 slot.
  assert.equal(await cycle(late), "benchmarks", "only two hours remain, so the benchmark goes first");
  measureIn(late); assert.equal(await cycle(late), "benchmarks");
  late.queue.answers.set(readState(repo.layout.state).bench_publication!.submitted!, answer("landed", "landed"));
  assert.equal(await cycle(late), "wide", "wide runs once the benchmark has finished");
  const nextVerified = repo.commit({ "a.txt": "second" }, "verified before the outage");
  assert.equal(await cycle(late), "core");
  repo.commit({ "a.txt": "unchecked" }, "main moves during the outage");
  const afterOutage = at(new Date(2026, 10, 10, 4)); // Nov 9's slot was skipped.
  const before = gate.measured.length;
  assert.equal(await cycle(afterOutage), "benchmarks");
  assert.equal(readState(repo.layout.state).benchmarks_overdue, true);
  assert.deepEqual(gate.measured.slice(before).map(row => [row.label, row.commit]), [["bench-build", nextVerified]]);
});

test("startup before dawn retains its first skipped nightly slot", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate);
  const first = repo.commit({ "a.txt": "first" }, "first verified");
  await cycle(at(new Date(2026, 10, 8, 1)));
  repo.commit({ "a.txt": "unchecked" }, "main keeps moving");
  const afterOutage = at(new Date(2026, 10, 9, 4));
  assert.equal(await cycle(afterOutage), "benchmarks");
  assert.equal(readState(repo.layout.state).benchmarks_overdue, true);
  assert.equal(readState(repo.layout.state).benchmarks_due!.measuring!.commit, first);
});

for (const prior of ['unmeasured', 'measured', 'explicit-false'] as const) test(`restart adopts a legacy due night with ${prior} prior state`, async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits();
  const setup = harness(repo, gate, { now: BEFORE, units }); // Supplied waiter keeps daytime wide out of setup.
  const first = repo.commit({ 'a.txt': 'first' }, 'first verified');
  assert.equal(await cycle(setup), 'core');
  const newest = repo.commit({ 'a.txt': 'newest verified' }, 'newest verified');
  assert.equal(await cycle(setup), 'core');
  repo.commit({ 'a.txt': 'unchecked main' }, 'main keeps moving');
  const state = readState(repo.layout.state);
  state.nightly = NIGHT.toISOString(); // The current slot was already answered by the older controller.
  state.benchmarks_due = { since: state.nightly, until: NEXT_NIGHT.toISOString() };
  state.bench = { commit: first, at: new Date(2026, 10, 6, 3, 30).toISOString(), run: '', result: 'the prior night ended', submitted: null, measured: prior === 'measured' };
  delete state.benchmarks_overdue;
  if (prior === 'explicit-false') state.benchmarks_overdue = false;
  writeFileSync(repo.layout.state, JSON.stringify(state)); // Exactly the old on-disk shape; no reader adoption before restart.
  if (prior !== 'explicit-false') assert.equal(Object.hasOwn(JSON.parse(readFileSync(repo.layout.state, 'utf8')), 'benchmarks_overdue'), false);
  const restarted = harness(repo, gate, { now: NIGHT, units, idle: true });
  const before = gate.measured.length;
  assert.equal(await cycle(restarted), prior === 'unmeasured' ? 'benchmarks' : 'wide');
  assert.deepEqual(gate.measured.slice(before).map(row => [row.label, row.commit]), [[prior === 'unmeasured' ? 'bench-build' : 'wide', newest]]);
  const persisted = JSON.parse(readFileSync(repo.layout.state, 'utf8'));
  assert.equal(persisted.benchmarks_overdue, prior === 'unmeasured' ? true : prior === 'explicit-false' ? false : undefined);
  assert.equal(units.running(BENCH_UNIT), prior === 'unmeasured');
});

test("overdue benchmarks start at the second slot despite moving main, then stale core keeps its rank beside them", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate);
  repo.commit({ "a.txt": "first" }, "verified");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  await cycle(night); // First night's wide.
  let newest = "";
  for (let index = 0; index < 3; index++) {
    newest = repo.commit({ "a.txt": String(index) }, "main keeps moving");
    assert.equal(await cycle(night), "core");
  }
  const unchecked = repo.commit({ "a.txt": "unchecked" }, "new main at the second slot");
  const next = at(NEXT_NIGHT);
  const before = gate.measured.length;
  assert.equal(await cycle(next), "benchmarks");
  assert.deepEqual(gate.measured.slice(before).map(row => [row.label, row.commit, row.rank]), [["bench-build", newest, "full-check"]]);
  assert.equal(readState(repo.layout.state).benchmarks_overdue, true);
  assert.equal(readState(repo.layout.state).benchmarks_due!.measuring!.commit, newest);
  // A restarted controller reads the barrier and adopts the unit. It does not
  // wait for measurement completion before launching a stale-verified core.
  const restarted = at(NEXT_NIGHT);
  restarted.landedTimes = () => new Map([[unchecked, new Date(NEXT_NIGHT.getTime() - 7_200_001).toISOString()]]);
  assert.equal(await cycle(restarted), "core");
  assert.equal(gate.measured.at(-1)!.rank, "culprit-search");
  assert.equal(next.units.specs.length, 1);
  measureIn(restarted);
  assert.equal(await cycle(restarted), "benchmarks");
  assert.equal(readState(repo.layout.state).benchmarks_overdue, undefined, "only a measured record clears the barrier");
});

test("continuous landings through a whole slot still publish", async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate);
  let now = BEFORE;
  fx.now = () => now;
  const previous = repo.commit({ "a.txt": "previous" }, "previous benchmark commit");
  const first = repo.commit({ "a.txt": "first" }, "first verified of this slot");
  assert.equal(await cycle(fx), "core");
  const state = readState(repo.layout.state), previousRun = join(repo.layout.runs, "previous-benchmark");
  const duration = 50 * MINUTE, builtAt = new Date(BEFORE.getTime() - 12 * 60 * MINUTE);
  mkdirSync(previousRun, { recursive: true });
  writeOutcome(join(previousRun, BENCH_OUTCOME), { status: 0 }, new Date(builtAt.getTime() + duration));
  state.bench = { commit: previous, at: builtAt.toISOString(), run: previousRun, result: "landed", measured: true,
    settled: BEFORE.toISOString(), submitted: null };
  state.wide.last_run = { commit: first, at: SLOT_START.toISOString(), run: "nightly wide", verdict: "green", failed: [] };
  writeState(repo.layout.state, state);

  let started: { at: number; commit: string } | undefined, publishedAt: number | undefined;
  for (let time = SLOT_START.getTime(); time < SLOT_END.getTime(); time += 20 * MINUTE) {
    now = new Date(time);
    repo.commit({ "a.txt": now.toISOString() }, "the next main landing");
    if (started && time >= started.at + duration && fx.units.running(BENCH_UNIT)) measureIn(fx);
    const newestVerified = verified(repo);
    await cycle(fx);
    const current = readState(repo.layout.state);
    if (!started && current.benchmarks_due?.measuring) {
      assert.equal(current.benchmarks_due.measuring.commit, newestVerified);
      started = { at: time, commit: current.benchmarks_due.measuring.commit };
    }
    const publication = current.bench_publication ?? current.bench;
    if (!publishedAt && publication?.submitted) {
      assert.equal(publication.commit, started?.commit);
      assert.equal(publication.measured, true);
      assert.equal(publication.outcome, "submitted");
      const completedAt = readOutcome(join(publication.run, BENCH_OUTCOME))?.at;
      assert.equal(completedAt, now.toISOString());
      assert.ok(Date.parse(completedAt) < SLOT_END.getTime(), "the retained outcome completed within the slot");
      publishedAt = time;
      fx.queue.answers.set(publication.submitted, answer("landed", "landed"));
    }
  }
  now = SLOT_END;
  repo.commit({ "a.txt": "next slot" }, "main moves when the slot ends");
  await cycle(fx);
  assert.ok(publishedAt && publishedAt < SLOT_END.getTime(), fx.lines.slice(-18).join("\n"));
  assert.equal(started?.at, SLOT_END.getTime() - (50 + 90) * MINUTE, "the history excludes the long publication wait");
  assert.ok(fx.lines.some(line => line.includes(`deadline ${SLOT_END.toISOString()}, expected duration 50.0 min (measured run at ${previous.slice(0, 12)}`)));
  assert.ok(!fx.lines.some(line => line.includes("replaced the night")));
});

test("deadline benchmarks start ahead of a stale-verified core, which keeps its admission rank", async t => {
  const repo = repository(t), gate = fakeGate(repo);
  const at = machine(repo, gate);
  const first = repo.commit({ "a.txt": "verified" }, "verified");
  assert.equal(await cycle(at(BEFORE)), "core");
  const main = repo.commit({ "a.txt": "next" }, "next main");
  const now = new Date(SLOT_END.getTime() - 4 * 60 * MINUTE), fx = at(now);
  fx.landedTimes = () => new Map([[main, new Date(now.getTime() - 3 * 60 * MINUTE).toISOString()]]);
  assert.equal(await cycle(fx), "benchmarks");
  assert.deepEqual(gate.measured.at(-1), { commit: first, steps: ["build"], label: "bench-build", rank: "full-check" });
  assert.equal(await cycle(fx), "core");
  assert.equal(gate.measured.at(-1)?.rank, "culprit-search");
});

test("a deadline benchmark in retry cooldown lets core and records start", async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate, { now: BEFORE });
  const first = repo.commit({ "a.txt": "verified" }, "verified");
  assert.equal(await cycle(fx), "core");
  const now = new Date(SLOT_END.getTime() - 3 * 60 * MINUTE);
  fx.now = () => now;
  const state = readState(repo.layout.state);
  state.nightly = SLOT_START.toISOString();
  state.wide.last_run = { commit: first, at: state.nightly, verdict: "green", failed: [], run: "nightly wide" };
  state.benchmarks_due = { since: state.nightly, until: SLOT_END.toISOString(), asked: now.toISOString(), waiting: "benchmark admission was refused" };
  writeState(repo.layout.state, state);
  const newest = repo.commit(NEW_CASE, "main changes before the retry");
  assert.equal(await cycle(fx), "core");
  assert.equal(verified(repo), newest);
  assert.deepEqual(fx.units.specs.map(spec => spec.name), [recordsUnitName("core")]);
  assert.equal(readState(repo.layout.state).benchmarks_due?.waiting, "benchmark admission was refused");
});

test("a landing queued during a held deadline build keeps daytime wide waiting", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate);
  const previous = repo.commit({ "a.txt": "previous" }, "previous wide");
  const first = repo.commit({ "a.txt": "verified" }, "newer verified");
  assert.equal(await cycle(at(BEFORE)), "core");
  const state = readState(repo.layout.state);
  state.nightly = SLOT_START.toISOString();
  state.wide.last_run = { commit: previous, at: state.nightly, verdict: "green", failed: [], run: "previous wide" };
  state.benchmarks_due = { since: state.nightly, until: SLOT_END.toISOString() };
  writeState(repo.layout.state, state);
  const fx = at(new Date(SLOT_END.getTime() - 3 * 60 * MINUTE));
  let builds = 0;
  fx.buildBench = commit => {
    assert.equal(commit, first);
    assert.equal(fx.queue.busy(), null);
    fx.queue.submit(previous);
    builds++;
    return { commit, run: "held build", steps: { build: "HELD" }, reasons: { build: "fixture hold" }, verdict: "held" };
  };
  assert.equal(await cycle(fx), "idle");
  assert.equal(builds, 1);
  assert.ok(!gate.measured.some(row => row.label === "wide"));
  assert.equal(readState(repo.layout.state).wide.waiting, "a fixture landing is queued");
});

test("a held deadline build crossing 03:00 gives the next benchmark its overdue turn before wide", async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate, { idle: true });
  let now = BEFORE;
  fx.now = () => now;
  const commit = repo.commit({ "a.txt": "verified" }, "verified");
  assert.equal(await cycle(fx), "core");
  const state = readState(repo.layout.state);
  state.nightly = SLOT_START.toISOString();
  state.wide.last_run = { commit, at: state.nightly, verdict: "green", failed: [], run: "previous wide" };
  state.benchmarks_due = { since: state.nightly, until: SLOT_END.toISOString() };
  writeState(repo.layout.state, state);

  now = new Date(SLOT_END.getTime() - MINUTE);
  const build = fx.buildBench;
  let attempts = 0;
  fx.buildBench = candidate => {
    if (++attempts > 1) return build(candidate);
    now = new Date(SLOT_END.getTime() + MINUTE);
    return { commit: candidate, run: "straddling build", steps: { build: "HELD" }, reasons: { build: "fixture hold" }, verdict: "held" };
  };
  assert.equal(await cycle(fx), "benchmarks");
  assert.equal(attempts, 2);
  assert.ok(!gate.measured.some(row => row.label === "wide"));
  const rolled = readState(repo.layout.state);
  assert.equal(rolled.benchmarks_overdue, true);
  assert.equal(rolled.benchmarks_due?.measuring?.at, now.toISOString());
  assert.ok(fx.lines.some(line => line.includes("fixture hold") && line.includes(`slot at ${SLOT_END.toISOString()} replaced the night`)));
});

test("a due red-core retry submits its ranked probe before the deadline benchmark build", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate);
  const first = repo.commit({ "a.txt": "verified" }, "verified");
  assert.equal(await cycle(at(BEFORE)), "core");
  const { d: red } = redHistory(repo);
  repo.commit({ "later.txt": "next" }, "newer main");
  const state = readState(repo.layout.state);
  state.core.last_run = { commit: red, at: BEFORE.toISOString(), verdict: "red", failed: ["typescript-c"], run: "red core",
    search: { result: "held control", at: BEFORE.toISOString() } };
  writeState(repo.layout.state, state);
  const fx = detached(at(new Date(SLOT_END.getTime() - 4 * 60 * MINUTE)), first);
  const build = fx.buildBench;
  fx.buildBench = commit => {
    const active = readState(repo.layout.state).measurement;
    assert.equal(active?.request.label, "core-probe");
    assert.equal(active.request.options.rank, "culprit-search");
    assert.equal(fx.units.running(TEST_MEASUREMENT), true, "the ranked probe may enter admission while the build waits");
    return build(commit);
  };
  fx.measurement!.wait = async () => {
    const pending = readState(repo.layout.state);
    assert.equal(pending.now?.doing, "probe", "the benchmark build restores the active probe's status");
    fx.units.finish(TEST_MEASUREMENT, () => runMeasurementJob(pending.measurement!, first, gate));
  };
  assert.equal(await cycle(fx), "core");
  assert.equal(readState(repo.layout.state).benchmarks_due?.measuring?.commit, first);
  assert.ok(gate.measured.some(row => row.label === "core-probe" && row.rank === "culprit-search"));
  assert.equal(gate.measured.filter(row => row.label === "core").length, 1, "the retry gets the controller's next core decision");
});

test("the durable probe owns active status during benchmark build and publication and after restart", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate);
  const first = repo.commit({ "a.txt": "verified" }, "verified");
  assert.equal(await cycle(at(BEFORE)), "core");
  const red = repo.commit({ "RED/tests": "" }, "red core");
  const now = new Date(SLOT_END.getTime() - 3 * 60 * MINUTE), started = new Date(now.getTime() - MINUTE);
  const fx = at(now);
  const active = newMeasurement(TEST_MEASUREMENT, repo.layout.runs, started, {
    commit: red, controller: first, label: "core-probe", steps: ["tests"], options: { rank: "culprit-search" },
  });
  const state = readState(repo.layout.state);
  state.measurement = { ...active, owner: { slot: "running probe", base: red, reverts: [], steps: ["tests"] } };
  state.searching = { part: "core", commit: red, run: "red core", start: red, probes: {} };
  state.now = { doing: "benchmarks", commit: first, since: now.toISOString() };
  writeState(repo.layout.state, state);
  assert.equal(fx.units.start({ name: TEST_MEASUREMENT, cwd: repo.root, command: ["retained probe"], log: join(repo.root, "probe.log") }), null);

  const expected = { doing: "probe", commit: red, since: started.toISOString() };
  const observed = (snapshot: typeof state) => fullCheckStatus(snapshot, {
    main: red, verified: first, unverified: [red], landedAt: () => started.toISOString(),
    controller: { pid: 42, alive: true }, count: null, now,
  }).now;
  assert.deepEqual(observed(state), { ...expected, seconds: 60 }, "a stale status from the old controller cannot hide the retained probe");
  function assertProbeStatus() {
    const snapshot = readState(repo.layout.state);
    assert.deepEqual(snapshot.now, expected);
    assert.deepEqual(observed(snapshot), { ...expected, seconds: 60 });
  }
  const build = fx.buildBench, publish = fx.publisher;
  let built = false, published = false;
  fx.buildBench = commit => { assertProbeStatus(); built = true; return build(commit); };
  fx.publisher = (...args) => { assertProbeStatus(); published = true; return publish(...args); };
  assert.equal(await cycle(fx), "idle");
  assert.ok(built);
  measureIn(fx);
  assert.equal(await cycle(fx), "idle");
  assert.ok(published);
  assertProbeStatus();
});

for (const verdict of ["landed", "withdrawn", "refused", "waiting"] as const) test(`a ${verdict} benchmark publication during an active core probe`, async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate, { now: BEFORE });
  const previous = repo.commit({ "a.txt": "previous" }, "previous benchmark commit");
  const first = repo.commit({ "a.txt": "verified" }, "newer verified");
  assert.equal(await cycle(fx), "core");
  const red = repo.commit({ "RED/tests": "" }, "red core under investigation");
  let now = new Date(SLOT_END.getTime() - 3 * 60 * MINUTE);
  fx.now = () => now;
  const active = newMeasurement(TEST_MEASUREMENT, repo.layout.runs, now, {
    commit: red, controller: first, label: "core-probe", steps: ["tests"], options: { rank: "culprit-search" },
  });
  const state = readState(repo.layout.state);
  state.nightly = SLOT_START.toISOString();
  state.benchmarks_due = { since: state.nightly, until: SLOT_END.toISOString() };
  state.measurement = { ...active, owner: { slot: "running probe", base: red, reverts: [], steps: ["tests"] } };
  state.searching = { part: "core", commit: red, run: "red core", start: red, probes: {} };
  const submitted = "b".repeat(40), run = join(repo.layout.runs, "previous-benchmark");
  mkdirSync(run, { recursive: true });
  const record = join(run, "previous.json");
  writeFileSync(record, "{}\n");
  writeOutcome(join(run, BENCH_OUTCOME), { status: 0 }, BEFORE);
  const previousBench = { commit: previous, at: new Date(BEFORE.getTime() - 3 * 60 * MINUTE).toISOString(), run, record,
    result: "previous benchmark submitted", outcome: "submitted" as const, submitted, attempts: 1, base: first, measured: true };
  writeFileSync(repo.layout.state, JSON.stringify({ ...state, version: 2, bench: previousBench }));
  fx.queue.submit(submitted);
  assert.equal(fx.units.start({ name: TEST_MEASUREMENT, cwd: repo.root, command: ["retained probe"], log: join(repo.root, "probe.log") }), null);

  let reads = 0, unreadable: "missing" | "throws" | null = null;
  const answerOf = fx.queue.answer, readsPerTick: number[] = [];
  fx.queue.answer = commit => {
    assert.equal(commit, submitted);
    reads++;
    if (unreadable === "throws") throw Error("fixture queue answer could not be read");
    return unreadable === "missing" ? null : answerOf(commit);
  };
  async function tick() {
    const before = reads;
    assert.equal(await cycle(fx), "idle");
    readsPerTick.push(reads - before);
    const current = readState(repo.layout.state);
    assert.deepEqual(current.measurement, state.measurement, "the probe SHA, request, job start and rank stay with the same receipt");
    assert.equal(fx.units.running(TEST_MEASUREMENT), true);
    return current;
  }
  for (const observation of ["waiting", "refused", "missing", "throws"] as const) {
    if (observation === "refused") fx.queue.answers.set(submitted, answer("refused", "fixture refused"));
    if (observation === "missing" || observation === "throws") unreadable = observation;
    const current = await tick();
    assert.deepEqual(current.bench_publication ?? current.bench, previousBench, `the previous record stays submitted when the answer is ${observation}`);
    assert.equal(fx.units.running(BENCH_UNIT), false);
    assert.ok(!gate.measured.some(row => row.label === "bench-build"));
    assert.deepEqual(fx.queue.submitted.map(item => item.commit), [submitted]);
    now = new Date(now.getTime() + 10 * MINUTE);
  }

  unreadable = null;
  if (verdict === "waiting") fx.queue.answers.delete(submitted);
  else fx.queue.answers.set(submitted, answer(verdict, `fixture previous submission was ${verdict}`));
  if (verdict !== "withdrawn") now = SLOT_END;
  const next = await tick();
  assert.deepEqual(fx.queue.submitted.map(item => item.commit), [submitted]);
  if (verdict === "refused" || verdict === "waiting") {
    assert.deepEqual(next.bench_publication ?? next.bench, previousBench, "rollover preserves the submitted record and its retry history");
    assert.equal(next.bench?.outcome, "not-run");
    assert.ok(next.benchmarks_due && Date.parse(next.benchmarks_due.until) > now.getTime());
    assert.ok(!gate.measured.some(row => row.label === "bench-build"));
    assert.equal(fx.units.running(BENCH_UNIT), false);
    assert.deepEqual(readsPerTick, [1, 1, 1, 1, 1]);
    if (verdict === "waiting") fx.queue.answers.set(submitted, answer("refused", "fixture refused after rollover"));
    fx.units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, first, gate));
    assert.equal(await cycle(fx), "benchmarks", "publication retries once the probe ends");
    const retried = readState(repo.layout.state);
    assert.equal(retried.measurement, undefined);
    assert.equal(retried.bench?.outcome, "not-run");
    assert.deepEqual([retried.bench_publication?.record, retried.bench_publication?.base, retried.bench_publication?.attempts], [record, red, 2]);
    assert.equal(retried.bench_publication?.outcome, "submitted");
    assert.equal(fx.queue.submitted.length, 2);
    assert.equal(fx.queue.submitted.at(-1)?.commit, retried.bench_publication.submitted);
    return;
  }
  if (!next.benchmarks_due?.measuring) {
    now = SLOT_END;
    await tick();
  }
  assert.ok(next.benchmarks_due?.measuring, `queue reads: ${reads}, benchmark builds: ${gate.measured.filter(row => row.label === "bench-build").length}\n${fx.lines.join("\n")}`);
  assert.equal(next.bench_publication?.outcome, verdict);
  if (verdict === "landed") assert.equal(next.bench?.outcome, "not-run");
  assert.equal(next.benchmarks_due.measuring.commit, first);
  assert.equal(next.benchmarks_due.measuring.at, now.toISOString());
  now = new Date(now.getTime() + 60 * MINUTE);
  measureIn(fx);
  const published = await tick();
  assert.equal(published.bench_publication?.outcome, "submitted");
  assert.equal(published.bench_publication?.commit, first);
  assert.equal(readOutcome(join(published.bench_publication.run, BENCH_OUTCOME))?.at, now.toISOString());
  assert.ok(now.getTime() < Date.parse(next.benchmarks_due.until));
  assert.deepEqual(readsPerTick, [1, 1, 1, 1, 1, 0]);
});

test("a lost benchmark keeps its retry until a retained wide search finishes", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate);
  const setup = harness(repo, gate, { now: BEFORE });
  const green = repo.commit({ "a.txt": "green" }, "green wide");
  assert.equal(await cycle(setup), "core");
  const red = repo.commit({ "RED/integrity": "" }, "red wide");
  assert.equal(await cycle(setup), "core");
  const now = new Date(SLOT_END.getTime() - 4 * 60 * MINUTE), before = at(now);
  assert.equal(await cycle(before), "benchmarks");
  const state = readState(repo.layout.state), original = state.benchmarks_due!.measuring!;
  const redRun = "red wide run";
  state.wide.last_green = { commit: green, at: BEFORE.toISOString(), verdict: "green", failed: [], run: "green wide run" };
  state.wide.last_run = { commit: red, at: SLOT_START.toISOString(), verdict: "red", failed: ["integrity"], run: redRun };
  state.searching = { part: "wide", commit: red, run: redRun, start: red, probes: {} };
  writeState(repo.layout.state, state);
  before.units.stop(BENCH_UNIT);

  const restarted = measuredInline(at(now), green);
  restarted.buildBench = () => assert.fail("the retry must use the original benchmark build");
  assert.equal(await cycle(restarted), "wide");
  assert.ok(gate.measured.some(row => row.label === "wide-probe" && row.rank === "culprit-search"));
  const after = readState(repo.layout.state);
  assert.equal(after.searching, undefined);
  assert.deepEqual(after.benchmarks_due?.measuring, original);
  assert.equal(restarted.units.running(BENCH_UNIT), false);
  assert.equal(restarted.units.specs.filter(spec => spec.name === BENCH_UNIT).length, 1);

  await cycle(restarted);
  const retry = readState(repo.layout.state).benchmarks_due?.measuring;
  assert.equal(retry?.job?.starts, 2);
  assert.equal(retry?.job?.outcome, original.job?.outcome);
  assert.equal(restarted.units.running(BENCH_UNIT), true);
  measureIn(restarted);
  assert.equal(await cycle(restarted), "benchmarks");
  assert.equal(readState(repo.layout.state).bench_publication?.outcome, "submitted");
  assert.equal(restarted.units.specs.filter(spec => spec.name === BENCH_UNIT).length, 2);
});

test("back-to-back culprit probes through the deadline window still let benchmarks start and publish", async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate);
  let now = BEFORE;
  fx.now = () => now;
  const first = repo.commit({ "a.txt": "verified" }, "verified");
  assert.equal(await cycle(fx), "core");
  redHistory(repo);
  const state = readState(repo.layout.state), previousRun = join(repo.layout.runs, "invalid-benchmark-history");
  mkdirSync(previousRun, { recursive: true });
  writeOutcome(join(previousRun, BENCH_OUTCOME), { status: 0, at: "invalid timestamp" }, BEFORE);
  state.bench = { commit: first, at: BEFORE.toISOString(), run: previousRun, result: "landed", measured: true,
    settled: BEFORE.toISOString(), submitted: null };
  state.nightly = SLOT_START.toISOString();
  state.benchmarks_due = { since: state.nightly, until: SLOT_END.toISOString() };
  state.wide.last_run = { commit: first, at: state.nightly, verdict: "green", failed: [], run: "nightly wide" };
  writeState(repo.layout.state, state);

  const urgent = SLOT_END.getTime() - (3 * 60 + 90) * MINUTE;
  now = new Date(urgent - 20 * MINUTE);
  let probes = 0;
  detached(fx, first);
  fx.measurement!.wait = async () => {
    const active = readState(repo.layout.state).measurement!;
    if (active.request.label === "core-probe") {
      probes++;
      if (probes === 1) assert.equal(fx.units.running(BENCH_UNIT), false);
      if (probes === 2) {
        assert.equal(fx.units.running(BENCH_UNIT), true, "the benchmark starts beside the first in-window probe");
        assert.equal(readState(repo.layout.state).benchmarks_due?.measuring?.at, new Date(urgent).toISOString());
      }
      if (probes === 3) measureIn(fx);
      if (probes === 4) {
        const bench = readState(repo.layout.state).bench_publication;
        assert.equal(bench?.measured, true);
        assert.equal(bench?.outcome, "submitted", "the record publishes while the search is still probing");
      }
      now = new Date(now.getTime() + (probes === 1 ? 20 : 60) * MINUTE);
    }
    fx.units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, first, gate));
  };
  assert.equal(await cycle(fx), "core");
  assert.ok(probes >= 4);
  assert.ok(now < SLOT_END);
  assert.ok(fx.lines.some(line => line.includes(`deadline ${SLOT_END.toISOString()}, expected duration 180.0 min (three-hour fallback: invalid build start or outcome timestamp`)));
});

test("a core crossing the second slot starts overdue benchmarks before its records unit", async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits(), queue = stubQueue();
  let now = BEFORE;
  const fx = harness(repo, gate, { units, queue, idle: true });
  fx.now = () => now;
  repo.commit({ "a.txt": "verified" }, "verified");
  await cycle(fx);
  now = NIGHT;
  await cycle(fx); // First night's wide, benchmarks still due.
  const next = repo.commit(NEW_CASE, "pending rows in the straddling core");
  const run = gate.run;
  gate.run = (...args) => { const result = run(...args); if (args[2] === "core") now = NEXT_NIGHT; return result; };
  const start = units.start;
  units.start = spec => {
    if (spec.name === recordsUnitName("core")) assert.equal(readState(repo.layout.state).now?.doing, "records", "nested benchmark status restores the records start");
    return start(spec);
  };
  assert.equal(await cycle(fx), "core");
  assert.deepEqual(units.specs.map(spec => spec.name), [BENCH_UNIT, recordsUnitName("core")]);
  assert.equal(readState(repo.layout.state).benchmarks_due!.measuring!.commit, next);
  assert.equal(readFileSync(readState(repo.layout.state).core.records!.pin!, "utf8"), `compiler at ${next}\n`, "pin survives the benchmark build");
});

test("a held measurement lock keeps one overdue night in its unit until release within the night", async t => {
  const repo = repository(t), gate = fakeGate(repo), bench = stubBench(), at = machine(repo, gate, { bench });
  repo.commit({ "a.txt": "verified" }, "verified");
  await cycle(at(BEFORE));
  await cycle(at(NIGHT));
  const next = at(NEXT_NIGHT);
  assert.equal(await cycle(next), "benchmarks", "the second slot starts the queued measurement before wide");
  const due = readState(repo.layout.state).benchmarks_due!;
  // Unit remains alive behind the sitting; release is structural, not a timer.
  const restarted = at(new Date(NEXT_NIGHT.getTime() + BENCH_ASK_AGAIN_MS));
  assert.equal(await cycle(restarted), "idle");
  assert.equal(bench.calls.length, 0);
  assert.equal(restarted.units.specs.length, 1, "one queued attempt, no re-asking");
  assert.deepEqual(readState(repo.layout.state).benchmarks_due, due);
  measureIn(restarted); // The sitting releases the lock, the unit measures.
  assert.equal(await cycle(restarted), "benchmarks");
  assert.equal(bench.calls.length, 1);
  assert.equal(readState(repo.layout.state).bench!.measured, true);
  assert.equal(readState(repo.layout.state).benchmarks_due, undefined);
});

for (const kind of ["refused", "no-record", "interrupted", "budget"] as const) test(`overdue state survives ${kind} and restart until a measured record`, async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate);
  repo.commit({ "a.txt": "verified" }, "verified");
  await cycle(at(BEFORE));
  await cycle(at(NIGHT));
  const failed: Bench = kind === "budget" ? () => ({ admitted: false, reason: "session time budget exhausted before the measurement opened its journal", budget: { milliseconds: 10, unreached: [] } })
    : kind === "refused" ? () => ({ admitted: false, reason: "private refusal" }) : stubBench({ noRecord: true });
  const next = at(NEXT_NIGHT, { bench: failed });
  assert.equal(await cycle(next), "benchmarks");
  if (kind === "interrupted") {
    next.units.stop(BENCH_UNIT); await cycle(next); next.units.stop(BENCH_UNIT);
  } else measureIn(next);
  await cycle(next);
  assert.equal(readState(repo.layout.state).benchmarks_overdue, true);
  if (kind === "budget") assert.match(readState(repo.layout.state).bench!.result, /time budget exhausted before the measurement/);
  const later = at(new Date(2026, 10, 9, 3, 30));
  assert.equal(await cycle(later), "benchmarks");
  measureIn(later);
  assert.equal(await cycle(later), "benchmarks");
  assert.equal(readState(repo.layout.state).benchmarks_overdue, undefined);
});

test("a nightly slot the controller first reaches hours later still makes the benchmarks due", async t => {
  const repo = repository(t), gate = fakeGate(repo), bench = stubBench(), at = machine(repo, gate, { bench });
  const first = repo.commit({ "a.txt": "1\n" }, "verified one");
  assert.equal(await cycle(at(BEFORE)), "core");
  // Busy from before 03:00 until 10:30 (a culprit search, say): one missed night is still due.
  const late = at(new Date(2026, 10, 7, 10, 30));
  assert.equal(await cycle(late), "wide");
  assert.ok(readState(repo.layout.state).benchmarks_due, "the 03:00 night is due all the same");
  assert.equal(await cycle(late), "benchmarks");
  measureIn(late);
  assert.equal(await cycle(late), "benchmarks");
  assert.equal(readState(repo.layout.state).bench?.commit, first);
  assert.equal(bench.calls.length, 1);
});

test("under the sprint cadence a missed or overdue night is not made up in the daytime, and the next slot measures", async t => {
  for (const saved of ["missed", "due"]) {
    const repo = repository(t), gate = fakeGate(repo), bench = stubBench(), at = machine(repo, gate, { bench });
    const schedule = { nightly: "03:00", cadence: SPRINT_CADENCE };
    const first = repo.commit({ "a.txt": "1\n" }, "verified one");
    assert.equal(await cycle(at(BEFORE, { schedule })), "core");
    if (saved === "due") {
      // A service stopped in the night leaves its night due, and overdue.
      const state = readState(repo.layout.state);
      state.nightly = NIGHT.toISOString();
      state.benchmarks_due = { since: state.nightly, until: NEXT_NIGHT.toISOString() };
      state.benchmarks_overdue = true;
      writeState(repo.layout.state, state);
    }
    const day = at(new Date(2026, 10, 7, 10, 0), { schedule });
    for (let i = 0; i < 3; i++) assert.equal(await cycle(day), "idle", saved);
    assert.equal(day.units.specs.length, 0, "no benchmark in the daytime");
    const passed = readState(repo.layout.state);
    assert.equal(passed.benchmarks_due, undefined);
    assert.equal(day.lines.filter(line => /not made up in the daytime|the hours they may start in/.test(line)).length, 1, "said once");
    const night = at(NEXT_NIGHT, { schedule });
    assert.equal(await cycle(night), "benchmarks", saved);
    assert.equal(night.units.specs.length, 1);
    assert.equal(readState(repo.layout.state).benchmarks_due?.measuring?.commit, first);
  }
});

test("under the sprint cadence a stopped benchmark is started once more in the night, past a saved wide search, and given up in the daytime", async t => {
  for (const [hour, again] of [[4, true], [10, false]] as const) {
    const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate, { bench: stubBench() });
    const schedule = { nightly: "03:00", cadence: SPRINT_CADENCE };
    repo.commit({ "a.txt": "1\n" }, "verified one");
    await cycle(at(BEFORE, { schedule }));
    assert.equal(await cycle(at(NIGHT, { schedule })), "benchmarks");
    const state = readState(repo.layout.state);
    state.searching = { part: "wide", commit: "a".repeat(40), run: "/run", probes: {} };
    writeState(repo.layout.state, state);
    const later = at(new Date(2026, 10, 7, hour, 0), { schedule });
    later.units.stop(BENCH_UNIT);
    await cycle(later);
    assert.equal(later.units.specs.length, again ? 2 : 1);
    const after = readState(repo.layout.state);
    if (again) assert.equal(after.benchmarks_due?.measuring?.job?.starts, 2);
    else {
      assert.equal(after.benchmarks_due, undefined);
      assert.equal(after.bench?.outcome, "interrupted");
    }
  }
});

test("on a quiet day benchmarks wait for the core, then measure the newest verified", async t => {
  const repo = repository(t), gate = fakeGate(repo), bench = stubBench(), at = machine(repo, gate, { bench });
  repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(at(BEFORE));
  const night = at(NIGHT);
  assert.equal(await cycle(night), "wide");
  const second = repo.commit({ "a.txt": "2\n" }, "landed while the benchmarks wait");
  assert.equal(await cycle(night), "core");
  assert.equal(night.units.specs.length, 0);
  assert.equal(verified(repo), second);
  assert.equal(await cycle(night), "benchmarks");
  measureIn(night);
  await cycle(night);
  assert.equal(readState(repo.layout.state).bench?.commit, second);
});

test("an attempt from before the benchmarks ran in a unit, which a stopped controller cut short, is tried again in a unit", async t => {
  const repo = repository(t), gate = fakeGate(repo), at = machine(repo, gate, { bench: stubBench() });
  const first = repo.commit({ "a.txt": "1\n" }, "verified one");
  await cycle(at(BEFORE));
  const state = readState(repo.layout.state);
  state.nightly = NIGHT.toISOString();
  state.wide.last_run = { commit: first, run: "/previous-wide", at: NIGHT.toISOString(), ended_at:NIGHT.toISOString(), verdict: "green", failed: [] };
  state.benchmarks_due = { since: NIGHT.toISOString(), until: NEXT_NIGHT.toISOString(), measuring: { commit: first, at: NIGHT.toISOString(), run: join(repo.layout.runs, "bench-old") }, interrupted: 1 } as never;
  writeFileSync(repo.layout.state, JSON.stringify(state));
  const after = at(new Date(2026, 10, 7, 4, 0));
  assert.equal(await cycle(after), "benchmarks", "tried again, in a unit");
  assert.ok(after.lines.some(line => line.includes(`the attempt from ${NIGHT.toISOString()} was cut short by a stopped controller, and is tried again`)), after.lines.join("\n"));
  assert.equal(readState(repo.layout.state).benchmarks_due!.measuring!.job!.unit, BENCH_UNIT);
});

test("the benchmarks unit's command is the job its own tree's service.ts parses, with a hang guard, and the session's history is the gate target's", t => {
  const repo = repository(t), run = join(repo.root, "run"), commit = "a".repeat(40), tree = repo.layout.bench;
  const spec = benchmarksUnit(repo.layout, { commit, run }, "/node");
  const job = { commit, run, bench: join(run, "nts-bench"), history: join(repo.layout.target, "gate-costs"), outcome: join(run, BENCH_OUTCOME) };
  assert.deepEqual(spec, { name: "nts-full-check-bench", cwd: tree, log: join(run, BENCH_UNIT_LOG), properties: ["RuntimeMaxSec=32h"],
    command: ["/node", join(tree, "tooling/full-check/service.ts"), "--benchmarks", `--commit=${commit}`, `--run=${run}`, `--bench=${job.bench}`, `--history=${job.history}`, `--outcome=${job.outcome}`] });
  assert.deepEqual(parseOptions(spec.command.slice(2)).benchmarks, job);
  assert.throws(() => parseOptions(["--benchmarks", `--commit=${commit}`]), /--benchmarks takes --commit, --run, --bench, --history and --outcome, all of them/);
  assert.throws(() => parseOptions([...spec.command.slice(2), "--pin=/pins/x/nts"]), /--pin is not --benchmarks's/);
  assert.throws(() => parseOptions(["--benchmarks", "--record=core", ...spec.command.slice(3)]), /each a command of its own/);
  assert.throws(() => parseOptions(["--bench=/x"]), /--bench are for --record or --benchmarks/);
});

/** The hourly count's effects over the scratch repository's layout: a green machine, an empty cache, unless a test says otherwise. */
function counting(repo: Pick<Repository, "layout">, options: Partial<CountEffects & UpkeepEffects> = {}): CountEffects & UpkeepEffects & { lines: string[] } {
  const lines: string[] = [];
  return {
    count: () => ({ verdict: "PASS", red: [], notes: [], stoppable: [] }),
    stopSlices: () => [],
    prunePool: () => [],
    cleanup: () => ({lines:[],removed:[],complete:true}),
    pruneNodeCache: () => ({root:"private fixture",state:"missing",removed:0,removedBytes:0,kept:0,keptBytes:0,changed:0,skipped:0,errors:[]}),
    file: repo.layout.count,
    now: () => new Date(2026, 10, 6, 12, 0),
    log: line => lines.push(line),
    ...options,
    lines,
  };
}

for (const legacy of [false, true]) test(legacy
  ? "the old hourly admission order leaves the landed tree and stale output while an agent waits"
  : "hourly upkeep resets and reclaims while the count waits, and keeps an in-use tree", async t => {
  const s = scratchRepo(t, "hourly-pool-admission");
  const worker = treeProcessFixture(t);
  const wallNow = Date.UTC(2026, 11, 5, 14, 0, 8), clock = join(s.dir, "clock");
  writeFileSync(clock, "0");
  const { env } = gateEnvironment(s.env, { run: join(s.dir, "run"), owned: ownMemory(join(s.dir, "memory"), {
    wallClock: { kind: "fixed", now: wallNow }, clock: { kind: "file", file: clock },
    processUsers: { kind: "proc", root: worker.proc },
  }) });
  const dir = lineDir(env), host = hostObservations(env);
  const agent = enterLine(dir, { id: "agent", rank: "agent", arrived: 0, what: "an agent build",
    pid: 41, boot: "private-boot", start: "1" });
  t.after(() => leaveLine(agent));

  const gitEnv: NodeJS.ProcessEnv = { ...s.env, [DISK_CAPACITY]: env[DISK_CAPACITY] };
  const p = new Pool(join(s.dir, "pool"), { root: s.root, env: gitEnv }, () => {}, {
    host, remote: null,
    users: tree => {
      const observed = host.processUsers([tree]);
      assert.deepEqual(observed.unreadable, []);
      return observed.users;
    },
    reclamation: { services: [], ownership: (tree, target) => assertNoObservedProcessUsers(host.processUsers([tree, target])) },
  });
  s.commit({ ".gitignore": "target/\n", "Cargo.toml": "[workspace]\n[profile.nts-dev]\ndebug=0\n" }, "build policy");
  gitEnv.GIT_COMMITTER_DATE = `@${wallNow / 1_000 - 4 * 86_400} +0000`;
  p.init(3);
  const idle = p.take("14240"), busy = p.take("14241");
  const stale = p.trees().find(tree => tree.state === "free")!;
  const target = join(stale.path, "target"), artifact = join(target, "release", "artifact");
  mkdirSync(dirname(artifact), { recursive: true });
  writeFileSync(join(target, "CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55\n");
  writeFileSync(artifact, Buffer.alloc(4096, 1));
  gitEnv.GIT_COMMITTER_DATE = s.env.GIT_COMMITTER_DATE = `@${wallNow / 1_000} +0000`;
  const landed = s.commit({ "task.txt": "task output\n" }, "task commit", idle.path);
  s.git(["merge", "--ff-only", "14240"]);
  const main = s.commit({ "landed.txt": "newest main\n" }, "advanced main");
  fs.symlinkSync(join(busy.path, "README.md"), join(worker.task, "fd", "3"));
  const leftover = join(idle.path, "leftover.txt");
  writeFileSync(leftover, "present at landing");
  assert.equal(p.release("14240", landed).state, "kept");
  assert.equal(p.release("14241", busy.head).state, "kept");
  rmSync(leftover);
  assert.ok(existsSync(artifact));

  let surveys = 0, releases = 0;
  const fx = counting({ layout: fullCheckLayout(s.dir) }, {
    prunePool: () => pruneLines(p.prune({ now: host.wallNow(), log: line => fx.log(line) })),
    count: () => {
      surveys++;
      return { verdict: "PASS", red: [], notes: [], stoppable: [] };
    },
  });
  const upkeep = () => assert.deepEqual(UPKEEP_OWNERS.map(owner => upkeepOwner(owner, fx)), [true, true, true]);
  const cancelled = Error("fixture ends the count wait");
  const admit = () => admitHourlyCount(env, fx.log, async (request, options) => {
    assert.equal(request.key, "full-check-count");
    assert.ok(options?.env);
    assert.equal(options.env.NTS_MEMORY_PRIORITY, "full-check");
    assert.equal(options.signal, undefined, "the unit owns the deadline");
    const start = await admitLive({
      rank: "full-check", what: request.what, dir: lineDir(options.env), host, report: options.report,
      self: { pid: 43, boot: "private-boot", start: "1" }, alive: () => true,
      wait: async () => {
        assert.deepEqual(readLine(dir, () => true).map(row => row.rank), ["agent", "full-check"]);
        assert.equal(surveys, 0);
        assert.equal(s.git(["rev-parse", "--abbrev-ref", "HEAD"], idle.path), legacy ? "14240" : "HEAD");
        assert.equal(s.git(["rev-parse", "HEAD"], idle.path), legacy ? landed : main);
        assert.equal(s.git(["for-each-ref", "--format=%(refname:short)", "refs/heads/14240"]), legacy ? "14240" : "");
        assert.equal(existsSync(target), legacy);
        assert.equal(existsSync(artifact), legacy);
        assert.equal(s.git(["rev-parse", "--abbrev-ref", "HEAD"], busy.path), "14241");
        assert.equal(p.landed().get("14241"), busy.head);
        if (legacy) throw cancelled;
        assert.deepEqual(p.capacity.trash(), [], "reclamation drained the detached payload");
        // The Dec 5 16:00 run was admitted after 1,297 seconds.
        writeFileSync(clock, "1297000");
        leaveLine(agent);
      },
    });
    assert.equal(start.waitedMs, 1_297_000);
    return { id: start.id, inherited: false, env: {}, release: () => { releases++; }, closed: Promise.resolve() };
  });
  if (legacy) {
    await assert.rejects(admit().then(upkeep), error => error === cancelled);
    assert.deepEqual(readLine(dir, () => true).map(row => row.rank), ["agent"]);
  } else {
    assert.equal((await runHourlyCount(fx, upkeep, admit)).verdict, "PASS");
    assert.deepEqual(readLine(dir, () => true), []);
    assert.equal(surveys, 1);
    assert.equal(releases, 1);
    assert.match(fx.lines.join("\n"), /pool: reset tree .*14240 landed/);
    assert.match(fx.lines.join("\n"), /pool: kept tree .*14241: pid 42 worker .*open file/);
    assert.match(fx.lines.join("\n"), /disk: removed .*free-build-output/);
    assert.ok(fx.lines.includes("upkeep: PASS"));
    assert.match(fx.lines.join("\n"), /starts after 1297 s/);
  }
  assert.match(fx.lines.join("\n"), /first an agent build \(agent\)/);
});

test("the hourly count reports its failure separately after successful, failed or timed-out upkeep", async t => {
  for (const problem of [null, "failed", "timed out"]) {
    const order: string[] = [];
    const fx = counting(repository(t), { count: () => {
      order.push("survey");
      throw Error("survey failed");
    } });
    const result = await runHourlyCount(fx, () => {
      order.push("upkeep");
      if (problem) throw Error(problem);
    }, async () => {
      order.push("admission");
      return {
        release: () => { order.push("release"); },
        get closed() { order.push("drain"); return Promise.resolve(); },
      };
    });
    assert.deepEqual(order, ["upkeep", "admission", "survey", "release", "drain"]);
    assert.equal(result.verdict, "INSTRUMENT");
    assert.deepEqual(result.lines, ["not counted: survey failed"]);
    assert.equal(fx.lines[0], problem ? `upkeep: INSTRUMENT -- ${problem}` : "upkeep: PASS");
    assert.equal(fx.lines[1], "count: INSTRUMENT -- 0 red line(s)");
  }
});

test("the hourly count runs the pool's upkeep first and writes what it found to its own file", async t => {
  const repo = repository(t);
  const order: string[] = [];
  let fail = false;
  const fx = counting(repo, {
    prunePool: () => { order.push("pool"); if (fail) throw new Error("the pool's lock is held"); return ["pool: removed tree 3, free and idle 4d 2h"]; },
    count: () => { order.push("count"); return { verdict: "FAIL", red: ["branch x (on the machine): named by no open issue"], notes: ["not counted: GitHub's branches"], stoppable: [] }; },
  });
  const counted = { at: fx.now().toISOString(), verdict: "FAIL", lines: ["branch x (on the machine): named by no open issue", "not counted: GitHub's branches"] };
  const run = () => runHourlyCount(fx, () => {
    if (!upkeepOwner("pool", fx)) throw Error("upkeep failed");
  }, async () => ({ release() {}, closed: Promise.resolve() }));
  assert.deepEqual(await run(), counted);
  assert.deepEqual(order, ["pool", "count"]);
  assert.ok(fx.lines.includes("pool: removed tree 3, free and idle 4d 2h"), fx.lines.join("\n"));
  assert.deepEqual(readCount(repo.layout.count), counted, "the count's own file, in the shape the status gives it");
  assert.equal(existsSync(repo.layout.state), false, "and nothing of the controller's");
  fail = true;
  await run();
  assert.ok(fx.lines.includes("pool: upkeep failed: the pool's lock is held"), fx.lines.join("\n"));
  assert.deepEqual(order, ["pool", "count", "pool", "count"], "and the count still ran");
});

test("the count runs while a part runs, writing nothing of the controller's, and names the pin a records unit records with", async t => {
  const repo = repository(t), gate = fakeGate(repo), fx = harness(repo, gate, { recorder: newCase() });
  const commit = repo.commit(NEW_CASE, "a new case");
  const run = gate.run.bind(gate), counted: CountRecord[] = [];
  gate.run = (at, steps, label) => {
    const before = readFileSync(repo.layout.state, "utf8");
    counted.push(countOnce(counting(repo)).record);
    assert.equal(readFileSync(repo.layout.state, "utf8"), before, "the controller is its state's only writer");
    return run(at, steps, label);
  };
  assert.equal(await cycle(fx), "core");
  assert.equal(counted.length, 1, "it counted while the core ran: it waits for no cycle");
  assert.deepEqual(readCount(repo.layout.count), counted[0]);
  // While the core's records unit records, the count keeps its pin, whatever main and verified are by then.
  const pin = readState(repo.layout.state).core.records!.pin!;
  assert.equal(basename(dirname(pin)), commit.slice(0, 12), "the state names the pin while the unit records, so cleanup keeps it");
  await recordAndApply(fx);
});

test("the parts' steps come from the measured commit's lists", () => {
  const lists = { all: ["build", "tests", "integrity", "profile"], wide: ["integrity", "profile", "gone"] };
  assert.deepEqual(partSteps("core", lists), ["build", "tests"]);
  assert.deepEqual(partSteps("wide", lists), ["integrity", "profile"]);
});

test("the command line sets the schedule", () => {
  assert.deepEqual(parseOptions(["--wide-at=16:00,10:00", "--nightly-at=02:30"]).schedule, { nightly: "02:30", cadence: CADENCE });
  assert.deepEqual(parseOptions(["--bench-wait=240"]).ignored, ["--bench-wait=240"], "a unit written before the benchmarks stayed due until the next nightly slot still starts");
  assert.deepEqual(parseOptions([]).ignored, []);
  assert.deepEqual(parseOptions(["--wide-at=16:00,10:00"]).ignored, ["--wide-at=16:00,10:00"], "old installed units start without restoring clock slots");
  assert.throws(() => parseOptions(["--wide-at=25:00"]), /not a time of day/);
  assert.throws(() => parseOptions(["--bogus"]), /unknown argument/);
});

test("the stand-in tree is a worktree of the scratch repository", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const commit = repo.commit({ "a.txt": "1\n" }, "one");
  gate.run(commit, ["tests"], "check");
  assert.equal(new Git(repo.layout.tree, repo.git.env).run(["rev-parse", "HEAD"]), commit);
});


test("cache upkeep reports warnings independently of the count's verdict", t => {
  const repo = repository(t);
  let calls = 0;
  const fx = counting(repo, { pruneNodeCache: () => {
    calls++;
    return {root:"private fixture",state:"warning",removed:2,removedBytes:17,kept:1,keptBytes:9,changed:0,skipped:0,errors:["private cache control"]};
  } });
  assert.equal(upkeepOwner("node-cache", fx), false);
  assert.equal(countOnce(fx).record.verdict, "PASS");
  assert.equal(calls, 1);
  assert.ok(fx.lines.some(line => line.includes("removed 2 entries / 17 bytes")));
  assert.ok(fx.lines.some(line => line.includes("private cache control")));
  fx.pruneNodeCache = () => { calls++; throw new Error("unreadable private cache"); };
  assert.equal(upkeepOwner("node-cache", fx), false);
  assert.equal(countOnce(fx).record.verdict, "PASS");
  assert.equal(calls, 2);
  assert.equal(readCount(repo.layout.count)?.verdict, "PASS");
  assert.ok(fx.lines.some(line => line.includes("unreadable private cache")));
});

for (const part of ["core", "wide"] as const) test(`main moving during ${part} preparation hands off before launching the gate`, async t => {
  const repo = repository(t), first = repo.commit({"a.txt": "1"}, "one"), second = repo.commit({"a.txt": "2"}, "two");
  repo.git.run(["branch", "verified", first]);
  repo.git.run(["update-ref", "refs/heads/main", first]);
  const gate = fakeGate(repo), fx = harness(repo, gate, {idle: part === "wide"});
  if (part === "wide") {
    const state = emptyState();
    state.core.last_run = {commit: first, at: fx.now().toISOString(), run: "", verdict: "green", failed: []};
    writeState(repo.layout.state, state);
  }
  fx.restartTarget = () => repo.git.commit("main") === second ? second : null;
  const steps = gate.steps;
  gate.steps = commit => { repo.git.run(["update-ref", "refs/heads/main", second]); return steps(commit); };
  assert.equal(await cycle(fx), "restart");
  assert.deepEqual(gate.measured, []);
  assert.equal(readState(repo.layout.state)[part].last_run, undefined);
  assert.equal(readState(repo.layout.state).now, undefined);
});

test("a main switch adopts the existing measurement from its original code tree", async t => {
  const repo = repository(t), first = repo.commit({"a.txt": "1"}, "one"), second = repo.commit({"a.txt": "2"}, "two");
  repo.git.run(["update-ref", "refs/heads/main", first]);
  const gate = fakeGate(repo), units = stubUnits();
  const old = detached(harness(repo, gate, {units}), first);
  old.measurement!.source = commit => { assert.equal(commit, first); return repo.layout.measurementCode; };
  old.restartTarget = () => repo.git.commit("main") === second ? second : null;
  const start = units.start.bind(units);
  units.start = spec => {
    const result = start(spec);
    assert.equal(spec.cwd, repo.layout.measurementCode);
    assert.ok(spec.command.includes(join(repo.layout.measurementCode, "tooling/full-check/measure.ts")));
    assert.ok(spec.command.includes(repo.layout.measurementCode + ".lock"));
    repo.git.run(["update-ref", "refs/heads/main", second]);
    return result;
  };
  assert.equal(await cycle(old), "restart");
  const active = readState(repo.layout.state).measurement!;
  assert.equal(active.request.controller, first);
  const next = detached(harness(repo, gate, {units}), second);
  assert.equal(await cycle(next), "idle");
  assert.deepEqual(readState(repo.layout.state).measurement, active);
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, first, gate));
  assert.equal(await cycle(next), "core");
  assert.equal(readState(repo.layout.state).core.last_green?.commit, first);
  assert.equal(units.specs.length, 1);
});

for (const interrupt of ["initial", "historical"]) test(`a red core's culprit search replays its ${interrupt} probe after a main switch`, async t => {
  const repo = repository(t), gate = fakeGate(repo), units = stubUnits(), queue = stubQueue();
  const good = repo.commit({"src.txt": "good"}, "good");
  assert.equal(await cycle(harness(repo, gate, {units, queue})), "core");
  repo.commit({"src.txt": "still good"}, "green parent");
  const red = repo.commit({"RED/tests": ""}, "makes tests red");
  let moved: string | null = null, held: ReturnType<typeof readState>["measurement"], reachCalls = 0, probes = 0;
  const options = {units, queue, reachEach: (_good: string, tip: string, commits: string[]) => {
    if (tip === red) reachCalls++;
    return commits.map(commit => commit === moved ? { catalogue: ["tests"], reached: [] } : null);
  }};
  const old = detached(harness(repo, gate, options), red);
  old.restartTarget = () => moved;
  const start = units.start.bind(units);
  units.start = spec => {
    const error = start(spec);
    assert.equal(error, null);
    const active = readState(repo.layout.state).measurement!;
    if (typeof active.owner !== "string" && ++probes === (interrupt === "initial" ? 1 : 2)) {
      held = active;
      moved = repo.commit({"unrelated.txt": "another landing"}, "moves main during the first probe");
    } else units.finish(spec.name, () => runMeasurementJob(active, active.request.controller, gate));
    return null;
  };

  assert.equal(await cycle(old), "restart");
  assert.ok(held);
  if (interrupt === "initial") assert.equal(held.request.commit, red);
  else assert.ok(reachCalls > 0, "the outgoing controller selected range reach before the handoff");
  assert.equal(held.request.controller, red);
  assert.equal(readState(repo.layout.state).searching?.start, red);
  const next = detached(harness(repo, gate, options), moved!);
  assert.equal(await cycle(next), "idle");
  assert.deepEqual(readState(repo.layout.state).measurement, held);
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(held!, red, gate));
  assert.equal(await cycle(next), "core");
  const state = readState(repo.layout.state);
  assert.equal(state.core.last_run?.search?.result, `culprit ${red.slice(0, 12)}`);
  assert.equal(state.searching, undefined);
  assert.equal(reachCalls, 1);
  assert.ok(next.lines.some(line => line.includes(`valid through ${red.slice(0, 12)}; probe`)));
  assert.equal(gate.measured.filter(row => row.label === "core-probe" && row.commit === moved).length, 0);
  assert.equal(gate.measured.filter(row => row.label === "core-probe" && row.commit === red).length, 1);
  assert.equal(state.core.last_green?.commit, good);
  assert.equal(repo.git.commit(`${next.submitted[0]!.commit}^`), moved);
});

test("a culprit its own part is green after is cleared and its waiting revert withdrawn, though the other part was never green", async t => {
  const repo = repository(t);
  const fx = harness(repo, fakeGate(repo));
  repo.commit({ "src.txt": "base\n", "RED/integrity": "" }, "good, with the wide steps red from the start");
  await cycle(fx);
  const b = repo.commit({ "RED/tests": "", "b.txt": "b\n" }, "b: breaks tests");
  await cycle(fx);
  const revert = readState(repo.layout.state).culprits.find(c => c.commit === b)?.revertCommit;
  assert.ok(revert, fx.lines.join("\n"));
  assert.deepEqual(fx.submitted, [{ commit: revert, first: true }]);
  // Fixed forward while the revert waits: the core is green with b in.
  const fixed = repo.commit({ "RED/tests": null }, "fix tests forward");
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.equal(state.core.last_green?.commit, fixed);
  assert.equal(state.wide.last_green, undefined, "the wide steps have never been green");
  assert.deepEqual(state.culprits, []);
  assert.deepEqual(fx.withdrawn, [revert], "landing the revert would take out a commit the core is green with");
  assert.ok(fx.lines.some(line => line === `${b.slice(0, 12)} is no culprit: core was green after it at ${fixed.slice(0, 12)}; its revert ${revert.slice(0, 12)} is withdrawn`), fx.lines.join("\n"));
});

type ObservedRepo=ReturnType<typeof repository>;
function recorderNode(repo:ObservedRepo,version:string,execute:(request:CandidateCommand,output:(text:string)=>void)=>number){
  const installations=join(repo.root,"installed");
  const node=join(installations,version,"bin/node");
  const launches:CandidateCommand[]=[];
  repo.commands.set(node,(_node,args,options)=>{
    if(args[0]==="--version")return {status:0,stdout:"v"+version+"\n",stderr:"",signal:null};
    assert.match(args[0]!,/\/candidate-environment\.ts$/);
    const request=JSON.parse(options.input!) as CandidateCommand&{node:string};
    assert.equal(request.node,node);
    assert.equal(options.cwd,request.tree);
    assert.equal(options.env?.NTS_GATE_ENV_CONTEXT,undefined,"the candidate receives a fresh launcher");
    const output=options.stdio?.[1];
    assert.equal(typeof output,"number","output is the already acquired log descriptor");
    assert.equal(output,options.stdio?.[2]);
    launches.push(request);
    const status=execute(request,line=>writeFileSync(output as number,line));
    return {status,stdout:"",stderr:"",signal:null,output:[null,null,null,JSON.stringify({signal:null,error:null})]};
  });
  return {launches,options:{nodeInstallations:installations,env:{HOME:repo.root,NTS_GATE_ENV_CONTEXT:"enclosing launcher"}}};
}
function recorderTree(tree:string,version:string):void{
  mkdirSync(join(tree,"tooling/records"),{recursive:true});
  writeFileSync(join(tree,".tool-versions"),"nodejs "+version+"\n");
  writeFileSync(join(tree,"tooling/records/record-pending.ts"),"observed recorder entry");
}

test("the recorder runs in the gate's canonical environment, in a temporary folder its run owns", t => {
  const repo=repository(t),tree=join(repo.root,"tree"),run=join(repo.root,"run");
  const commit='a'.repeat(40);
  recorderTree(tree,"99.1.0");mkdirSync(run);
  const launch=recorderNode(repo,"99.1.0",(request,output)=>{
    assert.equal(request.run,join(run,"records"));
    assert.equal(request.discardTemporary,true,"the records command gives its temporary to the candidate owner");
    assert.deepEqual(request.owned,{NTS_BIN:"pin",NTS_CHECKERS:"1",NTS_MEMORY_PRIORITY:"full-check",[ACCEPTED_BASE]:commit,[RECORDS_CHECKPOINT_ENV]:"1"});
    const temporary=join(request.run,"tmp");
    mkdirSync(temporary,{recursive:true});
    output(JSON.stringify({canonical:true,tmp:temporary,there:existsSync(temporary),bin:request.owned.NTS_BIN,argv:request.command.slice(2)}));
    rmSync(temporary,{recursive:true});
    return 0;
  });
  const result=recordPending(tree,"pin",run,"core",commit,launch.options);
  assert.equal(result.status,0,result.output);
  assert.deepEqual(JSON.parse(readFileSync(join(run,RECORDER_LOG),"utf8")),{canonical:true,tmp:join(run,"records","tmp"),there:true,bin:"pin",argv:["--after","core",run]});
  assert.equal(existsSync(join(run,"records","tmp")),false);
  assert.equal(launch.launches.length,1);
});

test("the recorder's output reaches the run's log while it runs, so no buffer bounds it", t => {
  const repo=repository(t),tree=join(repo.root,"tree"),run=join(repo.root,"run"),log=join(run,RECORDER_LOG);
  recorderTree(tree,"99.1.0");mkdirSync(run);
  writeFileSync(join(run,"records.log"),"the records step's log\n");
  const launch=recorderNode(repo,"99.1.0",(_request,output)=>{
    output("first line\n");
    assert.equal(readFileSync(log,"utf8"),"first line\n","the child's fd reaches the log before it exits");
    output("first line\nstreamed\n");
    return 3;
  });
  const result=recordPending(tree,"pin",run,"core",'a'.repeat(40),launch.options);
  assert.equal(result.status,3,readFileSync(log,"utf8"));
  assert.equal(readFileSync(log,"utf8"),"first line\nstreamed\n");
  assert.equal(result.output,"first line\nstreamed\n","the result carries the log's tail");
  assert.equal(readFileSync(join(run,"records.log"),"utf8"),"the records step's log\n");
});

test('each records run uses its candidate Node and environment and closes its resolution session',t=>{
  for(const [version,status] of [["99.1.0",0],["99.2.0",1]] as const){
    const repo=repository(t),tree=join(repo.root,"tree"),run=join(repo.root,"run");
    recorderTree(tree,version);mkdirSync(run);
    const calls:string[]=[];
    const launch=recorderNode(repo,version,(request,output)=>{
      assert.equal(request.tree,tree,"the candidate owns environment resolution");
      assert.equal(request.owned.NTS_BIN,"private-pin");
      assert.equal(request.discardTemporary,true);
      calls.push("open resolution","dispatch");
      output(JSON.stringify({version,node:request.command[0],bin:request.owned.NTS_BIN}));
      calls.push("close resolution","discard temporary");
      return status;
    });
    const result=recordPending(tree,"private-pin",run,"core",'a'.repeat(40),launch.options);
    assert.equal(result.status,status,result.output);
    const value=JSON.parse(result.output);
    assert.equal(value.version,version);assert.equal(value.node,join(repo.root,"installed",version,"bin/node"));
    assert.equal(value.bin,"private-pin");
    assert.deepEqual(calls,["open resolution","dispatch","close resolution","discard temporary"]);
  }
});

test('records use the newly verified environment, in the records tree at the verified commit',async t=>{
  const repo=repository(t);
  const commit=repo.commit({".tool-versions":"nodejs 99.2.0\n","tooling/records/record-pending.ts":"candidate recorder",
    "tooling/gate/canonical-environment.ts":"new-verified","LOG/tests":"pending: private-case is not recorded in results/fresh.tsv yet\n"},"new verified environment");
  const launch=recorderNode(repo,"99.2.0",(request,output)=>{
    assert.equal(readFileSync(join(request.tree,"tooling/gate/canonical-environment.ts"),"utf8"),"new-verified");
    assert.equal(request.owned[ACCEPTED_BASE],commit);
    const run=request.command[4]!;
    recording({"results/fresh.tsv":"fresh row\n"})(request.tree,request.owned.NTS_BIN!,run,"core",commit);
    output("from the newly verified candidate");
    return 0;
  });
  const fx=harness(repo,fakeGate(repo),{recorder:(tree,pin,run,part,measured)=>{
    assert.equal(repo.git.commit("verified"),commit,"verified moves before recording");
    assert.equal(tree,repo.layout.records.core,"the records unit records in the core's records tree");
    assert.equal(new Git(tree,repo.git.env).commit("HEAD"),commit,"recordAt uses that exact tree");
    return recordPending(tree,pin,run,part,measured,launch.options);
  }});
  await cycle(fx);
  await recordAndApply(fx);
  assert.equal(launch.launches.length,1);
  assert.equal(readState(repo.layout.state).core.records?.commit,commit);
  assert.equal(fx.submitted.length,1,"the resulting records are submitted");
});

test("the hourly count stops what it found stoppable, then counts again", t => {
  const repo = repository(t);
  const slice = { unit: "ntscensusleftp2xbbbb.slice", why: "empty and bound to no active unit" };
  let counted = 0;
  const stopped: string[][] = [];
  const fx = counting(repo, {
    count: () => counted++ === 0
      ? { verdict: "FAIL", red: ["~/.cache/nts-messages: 1 folder(s) left"], notes: [], stoppable: [slice] }
      : { verdict: "PASS", red: [], notes: [], stoppable: [] },
    stopSlices: stoppable => { stopped.push(stoppable.map(one => one.unit)); return [`stopped ${slice.unit}: ${slice.why}`]; },
  });
  assert.equal(countOnce(fx).record.verdict, "PASS");
  assert.deepEqual(stopped, [[slice.unit]]);
  assert.ok(fx.lines.includes(`stopped ${slice.unit}: ${slice.why}`), fx.lines.join("\n"));
  assert.equal(counted, 2, "what is left is counted after the stop");
  assert.equal(readCount(repo.layout.count)?.verdict, "PASS");
});

test("a culprit that names its issue reopens it, with the red steps, their logs and the revert; one that names none, or one gh cannot tell, is a task line", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const fx = harness(repo, gate);
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  repo.commit({ "a.txt": "a\n" }, "a: harmless");
  const b = repo.commit({ "RED/typescript-c": "", "b.txt": "b\n" }, "b: breaks typescript-c\n\nFixes #42");
  await cycle(fx);
  const state = readState(repo.layout.state);
  const revert = state.culprits[0]!.revertCommit!;
  assert.equal(state.culprits[0]!.commit, b);
  assert.deepEqual(fx.told.map(one => one.n), [42]);
  const comment = fx.told[0]!.comment, run = state.core.last_run!.run;
  assert.match(comment, new RegExp(`^The full check found that ${b.slice(0, 12)} \\("b: breaks typescript-c"\\) turned typescript-c red in its core run`));
  assert.ok(comment.includes(`\`${run}/typescript-c.log\``), comment);
  assert.ok(comment.includes(`Its revert, ${revert.slice(0, 12)}, is queued first`), comment);
  assert.ok(fx.lines.includes("issue #42 is open again"), fx.lines.join("\n"));
  assert.ok(!fx.lines.some(line => line.startsWith("TASK")), "the reopened issue is the task");

  // gh cannot tell the issue: the task line is kept, and says why.
  const failing = repository(t), down = harness(failing, fakeGate(failing), { issue: n => ({ ok: false, line: `issue #${n} was not told: no network` }) });
  failing.commit({ "src.txt": "base\n" }, "good");
  await cycle(down);
  failing.commit({ "RED/typescript-c": "" }, "breaks it\n\nPart of #7");
  await cycle(down);
  assert.deepEqual(down.told.map(one => one.n), [7]);
  assert.ok(down.lines.includes("issue #7 was not told: no network"));
  assert.ok(down.lines.some(line => line.startsWith("TASK for an issue: - Land ")), down.lines.join("\n"));
});

test("an issue is told before it is reopened, and a failure of either is said", () => {
  const calls: { args: readonly string[]; input?: string }[] = [];
  const gh = (fail?: string): Gh => (args, input) => { calls.push({ args, input }); return args[1] === fail ? { status: 1, stderr: `${fail} refused` } : { status: 0, stderr: "" }; };
  assert.deepEqual(reopenIssue(gh(), 42, "what went red"), { ok: true, line: "issue #42 is open again, with the red steps, their logs and the revert" });
  assert.deepEqual(calls, [{ args: ["issue", "comment", "42", "--body-file", "-"], input: "what went red" }, { args: ["issue", "reopen", "42"], input: undefined }]);
  calls.length = 0;
  assert.deepEqual(reopenIssue(gh("comment"), 42, "x"), { ok: false, line: "issue #42 was not told: comment refused" });
  assert.equal(calls.length, 1, "an issue that was not told is not reopened");
  assert.deepEqual(reopenIssue(gh("reopen"), 42, "x"), { ok: false, line: "issue #42 was told, but not reopened: reopen refused" });
});

test("the state says what the controller is doing while a part runs, and nothing once it ends", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const seen: unknown[] = [];
  const run = gate.run.bind(gate);
  gate.run = (commit, steps, label) => { seen.push(readState(repo.layout.state).now); return run(commit, steps, label); };
  const fx = harness(repo, gate);
  const commit = repo.commit({ "a.txt": "1\n" }, "first");
  assert.equal(await cycle(fx), "core");
  assert.deepEqual(seen, [{ doing: "core", commit, since: fx.now().toISOString() }]);
  assert.equal(readState(repo.layout.state).now, undefined);
});

test("the status model: what a live controller does, how far verified is behind and since when, numbers as numbers", () => {
  const state = { ...readState("/nonexistent"), now: { doing: "records" as const, commit: "c".repeat(40), since: "2026-11-09T10:00:00.000Z" }, pushed: "v".repeat(40),
    benchmarks_due: { since: "2026-11-09T03:00:05.000Z", until: "2026-11-10T03:00:00.000Z", waiting: `the core on main ${"m".repeat(12)} goes first` }, nightly: "2026-11-09T03:00:05.000Z" };
  state.core.last_green = { commit: "v".repeat(40), run: "/runs/core", verdict: "green", at: "2026-11-09T09:00:00.000Z", failed: [], listed: { pending: 3, accepted: 1 } };
  const count = { at: "2026-11-09T10:00:03.000Z", verdict: "FAIL", lines: ["branch x (on the machine): named by no open issue and not in docs/plan.md"] };
  const lightCount = { at: "2026-11-09T10:50:00.000Z", verdict: "PASS", lines: [] };
  const inputs = {
    main: "m".repeat(40), verified: "v".repeat(40), unverified: ["a".repeat(40), "m".repeat(40)],
    landedAt: (commit: string) => commit.startsWith("a") ? "2026-11-09T10:30:00.000Z" : "2026-11-09T10:50:00.000Z",
    controller: { pid: 42, alive: true }, count, lightCount, now: new Date("2026-11-09T11:00:00.000Z"),
  };
  const s = fullCheckStatus(state, inputs);
  assert.equal(s.version, 2);
  assert.equal(s.kind, "full-check");
  assert.deepEqual(s.now, { ...state.now, seconds: 3600 });
  assert.deepEqual(s.behind, { commits: 2, oldest_landed_at: "2026-11-09T10:30:00.000Z", delay_s: 1800 });
  assert.deepEqual(s.core.records, { listed: { pending: 3, accepted: 1 }, last: null });
  const records = { ...state, core: { ...state.core, records: { commit: "r".repeat(40), at: "2026-11-09T09:30:00.000Z", submitted: "s".repeat(40), result: "landed as ssssssssssss", outcome: "landed" as const } },
    bench: { commit: "v".repeat(40), at: "2026-11-09T03:40:00.000Z", run: "/runs/bench", result: "run record x published on main mmmmmmmmmmmm (attempt 1): queued", submitted: "q".repeat(40), measured: true, outcome: "submitted" as const } };
  const typed = fullCheckStatus(records, inputs);
  assert.deepEqual([typed.core.records.last?.outcome, typed.benchmarks.last?.outcome], ["landed", "submitted"], "the status JSON carries each typed outcome");
  assert.match(statusText(typed), /^records: core 3 pending and 1 accepted listed; last rrrrrrrrrrrr landed: landed as ssssssssssss$/m);
  assert.match(statusText(typed), /^benchmarks: vvvvvvvvvvvv at 2026-11-09T03:40:00\.000Z: submitted: run record x published/m);
  assert.deepEqual(s.wide.records, { listed: null, last: null });
  assert.deepEqual(s.verified, { commit: "v".repeat(40), pushed: "v".repeat(40) });
  assert.equal(fullCheckStatus(state, { ...inputs, controller: { pid: 42, alive: false } }).now, null, "a stopped controller is doing nothing");
  assert.equal(fullCheckStatus(state, { ...inputs, verified: null, unverified: null }).behind, null);
  assert.deepEqual(fullCheckStatus(state, { ...inputs, unverified: [] }).behind, { commits: 0, oldest_landed_at: null, delay_s: null });
  const text = statusText(s);
  assert.match(text, /^controller: running \(pid 42\); records at cccccccccccc for 60 min$/m);
  assert.match(text, /^verified vvvvvvvvvvvv: 2 commit\(s\) behind main, the oldest landed 30 min ago$/m);
  assert.match(text, /^records: core 3 pending and 1 accepted listed; last none\n {9}wide none listed; last none$/m);
  assert.equal(s.benchmarks.slot, "2026-11-09T03:00:05.000Z");
  assert.match(text, /^benchmarks: none; due until 2026-11-10T03:00:00\.000Z, waiting: the core on main m{12} goes first$/m);
  const measuring = { ...state, benchmarks_due: { ...state.benchmarks_due, measuring: { commit: "v".repeat(40), at: "2026-11-09T03:40:00.000Z", run: "/runs/bench",
    job: { unit: "nts-full-check-bench", outcome: "/runs/bench/bench.outcome.json", at: "2026-11-09T03:40:00.000Z", starts: 1 } } } };
  assert.match(statusText(fullCheckStatus(measuring, inputs)), /^benchmarks: none; due until 2026-11-10T03:00:00\.000Z, measuring from 2026-11-09T03:40:00\.000Z in nts-full-check-bench$/m,
    "a run that measures says in which unit");
  assert.deepEqual(s.count, { ...count, age_s: 3597 });
  assert.deepEqual(s.light_count, { ...lightCount, age_s: 600 });
  assert.match(text, /^hourly count: PASS at 2026-11-09T10:50:00\.000Z, 0 line\(s\), 10 min ago$/m);
  assert.match(text, /^count: FAIL at 2026-11-09T10:00:03\.000Z, 1 line\(s\), 60 min ago\n {2}branch x \(on the machine\): named by no open issue/m);
  assert.equal(fullCheckStatus(state, { ...inputs, count: null }).count, null, "before the first count");
  assert.deepEqual(parseOptions(["--status", "--json"]).json, true);
  assert.throws(() => parseOptions(["--json"]), /--json is for --status/);
});

test('open task ids stay in status while their answers stay in state history',()=>{
  const state=readState('/nonexistent'),open=newTask(state,'2020-01-01T00:00:00.000Z','- an old open task');
  const done=newTask(state,'2026-11-13T00:00:00.000Z','- an answered task');done.answer={issue:592,at:'2026-11-13T01:00:00.000Z'};
  state.tasks=[open,done];
  const status=fullCheckStatus(state,{main:null,verified:null,unverified:null,landedAt:()=>'',controller:null,count:null,now:new Date('2026-11-13T02:00:00.000Z')});
  assert.deepEqual(status.tasks,[open]);
  assert.match(statusText(status),new RegExp(open.id+' 2020-01-01'));
  assert.ok(!statusText(status).includes(done.id));
  assert.equal(state.tasks.length,2);
});

test('an unanswered task survives more than fifty newer reports and another core task',async t=>{
  const repo=repository(t),state=readState(repo.layout.state),old=newTask(state,'2020-01-01T00:00:00.000Z','- the unanswered original');
  state.tasks.push(old);
  for(let index=0;index<75;index++)state.tasks.push(newTask(state,'2026-11-06T01:00:00.000Z',`- report ${index}`));
  writeState(repo.layout.state,state);
  repo.commit({'RED/tests':'red\n'},'a core with no green predecessor');
  await cycle(harness(repo,fakeGate(repo)));
  const current=readState(repo.layout.state);
  assert.ok(current.tasks.some(task=>task.id===old.id));
  assert.equal(current.tasks.length,77);
});

test('task acknowledgement arguments are complete and exclusive',()=>{
  const id='a'.repeat(16);
  assert.deepEqual(parseOptions(['--answer',id,'--issue','592']).answer,{id,answer:{issue:592}});
  assert.deepEqual(parseOptions([`--answer=${id}`,'--reason=fixed forward']).answer,{id,answer:{reason:'fixed forward'}});
  for(const args of [['--answer',id],['--issue','592'],['--answer',id,'--issue','0'],['--answer',id,'--reason',' '],['--answer',id,'--issue','592','--reason','both'],['--answer',id,'--issue','592','--status'],['--answer',id,'--answer',id,'--issue','592']])assert.throws(()=>parseOptions(args));
});

test("each part records after its own green run: the wide kinds after the wide run, at the commit the core recorded too", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo);
  const parts: string[] = [];
  const recorder: Recorder = (tree, pin, run, part, commit) => {
    parts.push(part);
    writeFileSync(join(run, RECORDER_LOG), "recorded\n");
    return recording({ [`results/records/${part}.tsv`]: "row\n" })(tree, pin, run, part, commit);
  };
  const schedule = { nightly: "03:00", cadence: STEADY_CADENCE }, queue = stubQueue();
  const units = stubUnits(), morning = harness(repo, gate, { now: new Date(2026, 10, 6, 9, 0), schedule, recorder, queue, units });
  const first = repo.commit({
    "LOG/typescript-c": "  pending: tests/typescript/a.ts is not recorded in results/typescript/c/cases.tsv yet\n",
    "LOG/integrity": "  pending: tests/programs/b is not recorded in results/dex/outcomes.tsv yet\n",
  }, "each part lists a case of its own");
  assert.equal(await cycle(morning), "core");
  // The core's records unit still records when wide becomes eligible: each part owns its unit and tree.
  const coreLog = join(readState(repo.layout.state).core.records!.run!, RECORDER_LOG);
  const progress = new Date(2026, 10, 6, 10, 0);
  writeFileSync(coreLog, "a core record finished\n");
  utimesSync(coreLog, progress, progress);
  const later = harness(repo, gate, { now: new Date(2026, 10, 6, 10, 30), idle: true, schedule, recorder, queue, units });
  assert.equal(await cycle(later), "wide");
  assert.ok(units.running(recordsUnitName("core")) && units.running(recordsUnitName("wide")), "the two parts' records units run at once");
  assert.deepEqual(units.specs.map(spec => spec.cwd), [repo.layout.records.core, repo.layout.records.wide]);
  await recordAndApply(later, "wide");
  await recordAndApply(later, "core");
  assert.deepEqual(parts, ["wide", "core"], "the wide run is not skipped because the core already records this commit");
  const state = readState(repo.layout.state);
  assert.equal(state.core.records?.commit, first);
  assert.equal(state.wide.records?.commit, first);
  assert.deepEqual(state.wide.last_green?.listed, { pending: 1, accepted: 0 });
  assert.equal(queue.submitted.length, 2, "one records commit for each part");
});

test("a state written before each part kept its records reads them as the core's, and one with the cycle's count reads without it", t => {
  const repo = repository(t);
  mkdirSync(dirname(repo.layout.state), { recursive: true });
  writeFileSync(repo.layout.state, JSON.stringify({ version: 1, core: {}, wide: { slot: "2026-11-09T10:00:00.000Z" }, culprits: [], probes: [], tasks: [],
    records: { commit: "c".repeat(40), at: "2026-11-09T11:38:29.560Z", submitted: null, result: "recorded nothing" },
    count: { at: "2026-11-09T10:51:58.846Z", verdict: "FAIL", lines: ["stale"] } }));
  const state = readState(repo.layout.state);
  assert.equal(state.core.records?.commit, "c".repeat(40));
  assert.equal((state as { records?: unknown }).records, undefined);
  assert.equal(state.wide.records, undefined);
  assert.equal((state.wide as { slot?: unknown }).slot, undefined, "obsolete slots cannot postpone verified-triggered work");
  assert.equal((state as { count?: unknown }).count, undefined, "the count's own file says what it found");
});

test("a records run the controller recorded synchronously before units, cut short, holds nothing: the next green run records anew", async t => {
  const repo = repository(t);
  mkdirSync(dirname(repo.layout.state), { recursive: true });
  // As a controller stopped part way through recording in its own process leaves it: no unit, no delta.
  writeFileSync(repo.layout.state, JSON.stringify({ version: 1, core: { records: { commit: "c".repeat(40), at: "2026-11-09T18:14:00.000Z", submitted: null, result: "recording" } },
    wide: {}, culprits: [], probes: [], tasks: [] }));
  const fx = harness(repo, fakeGate(repo), { recorder: newCase() });
  const commit = repo.commit(NEW_CASE, "a new case");
  assert.equal(await cycle(fx), "core");
  assert.equal(readState(repo.layout.state).core.records?.commit, commit);
  assert.ok(fx.units.running(recordsUnitName("core")));
});

/** Real receipt validation around the existing deterministic gate fixture. */
function receiptGate(repo: Repository, gate = fakeGate(repo)) {
  const original = gate.run.bind(gate), home = join(repo.root, "landing-verdicts");
  const files = {
    mkdir: mkdirSync, write: writeFileSync, read: readFileSync,
    record: versionedRecord, timestamp: () => "2026-11-06T12:00:00.000Z",
  };
  const calls: { commit: string; steps: string[]; label: string; reuse: boolean; blockers?: readonly string[] }[] = [];
  let observations = 0;
  const record = (commit: string, steps: string[]) => recordLandingFixture(home, commit,
    repo.git.run(["rev-parse", `${commit}^{tree}`]), steps, { files });
  gate.run = (commit, steps, label, lastGreen, options) => {
    calls.push({ commit, steps: [...steps], label, reuse: options?.reuseLanding === true, ...(options?.blockers ? { blockers: options.blockers } : {}) });
    const measure = (execute: readonly string[]) => {
      const result = original(commit, execute, label, lastGreen);
      writeFileSync(join(result.run, "summary.json"), JSON.stringify({
        identities: { commit }, environment: { canonical: true }, requested: execute,
        verdict: result.verdict, steps: execute.map(name => ({ name, verdict: result.steps[name], cpu: 1, wall: 1 })),
      }));
      return result;
    };
    if (!options?.reuseLanding) return measure(steps);
    return measureWithLanding({
      home, commit, requested: steps, blockers: options.blockers, contract: fixtureContract(), lastGreen,
      tree: repo.git.run(["rev-parse", `${commit}^{tree}`]),
      evidenceRun: join(repo.layout.runs, "evidence-" + ++observations), log: () => {}, measure,
      verdictStore: files,
    });
  };
  return { gate, record, calls };
}

test("a named blockers search measures an identity-free landing PASS and proves the next regression", async t => {
  const repo = repository(t), steps = ["blockers"];
  const alias = "export-alias-identity", cascade = "cascade-with-no-root";
  const file = (name: string) => `RED/blockers.${name}`;
  const gate = fakeGate(repo, { all: steps, wide: [] }), run = gate.run.bind(gate);
  gate.run = (commit, requested, ...rest) => {
    const observation = run(commit, requested, ...rest);
    if (requested.includes("blockers")) {
      const broken = new Set(repo.git.run(["ls-tree", "-r", "--name-only", commit, "--", "RED/"]).split("\n"));
      const names = [alias, cascade], red = names.filter(name => broken.has(file(name)));
      const rows = names.map(name => red.includes(name) ? `  CHANGED     ${name}: refuses differently` : `  reproduces  ${name}`);
      writeFileSync(join(observation.run, "blockers-fixtures.log"),
        [...rows, `  2 fixture(s), ${2 - red.length} as expected, ${red.length} needing a person\n`].join("\n"));
    }
    return observation;
  };
  const f = receiptGate(repo, gate), fx = harness(repo, gate);
  repo.commit({ "base.txt": "good\n" }, "green");
  await cycle(fx);
  repo.commit({ [file(alias)]: "first\n" }, "C breaks export-alias-identity");
  const parent = repo.commit({ "parent.txt": "P\n" }, "P has a landing PASS without fixture evidence");
  const culprit = repo.commit({ [file(cascade)]: "broken\n" }, "E breaks cascade-with-no-root");
  const fixed = repo.commit({ [file(alias)]: null }, "B fixes only export-alias-identity");
  const boundary = gate.run(fixed, steps, "core-probe").run;
  const state = readState(repo.layout.state);
  state.core.green_boundaries = [{ commit: fixed, run: boundary, coverage: { blockers: [alias] } }];
  writeState(repo.layout.state, state);
  repo.commit({ [file(alias)]: "again\n" }, "D regresses export-alias-identity");
  assert.equal(f.record(parent, steps).steps[0]!.blockerFixtures, undefined);

  assert.equal(await cycle(fx), "core");
  assert.deepEqual(f.calls.filter(call => call.label === "core-probe" && call.commit === parent && call.reuse)
    .map(call => call.blockers), [[cascade]]);
  const finished = readState(repo.layout.state);
  assert.deepEqual(finished.culprits.map(row => [row.commit, row.failures]), [[culprit, { blockers: [cascade] }]],
    finished.core.last_run?.search?.result ?? "no search result");
  assert.equal(gate.measured.filter(call => call.label === "core-probe" && call.commit === parent).length, 2,
    "P executes for bisection and again for the fresh parent proof");
  assert.equal(fx.submitted.length, 1);
});

test("the controller reuses exact landing passes in core and still executes the whole wide part", async t => {
  const repo = repository(t), first = repo.commit({ "a.txt": "first\n" }, "first");
  const f = receiptGate(repo);
  f.record(first, ["build", "tests", "integrity"]);
  const morning = harness(repo, f.gate, { now: new Date(2026, 10, 6, 9, 0) });
  assert.equal(await cycle(morning), "core");
  assert.deepEqual(f.gate.measured[0]!.steps, ["build", "typescript-c"]);
  assert.equal(verified(repo), first);
  const later = harness(repo, f.gate, { now: new Date(2026, 10, 6, 10, 30), idle: true });
  assert.equal(await cycle(later), "wide");
  assert.deepEqual(f.gate.measured.at(-1)!.steps, ["integrity"]);
  assert.equal(f.calls.at(-1)!.reuse, false);
});

test("a new controller without a matching checked-tip receipt executes the complete core", async t => {
  const repo = repository(t), first = repo.commit({ "a.txt": "first\n" }, "first"), f = receiptGate(repo);
  f.record(first, ["build", "tests"]);
  assert.equal(await cycle(harness(repo, f.gate)), "core");
  const next = repo.commit({ "a.txt": "next\n" }, "a different checked tree");
  assert.equal(await cycle(harness(repo, f.gate)), "core");
  assert.equal(f.gate.measured.at(-1)!.commit, next);
  assert.deepEqual(f.gate.measured.at(-1)!.steps, ["build", "tests", "typescript-c"]);
  assert.equal(verified(repo), next);
});

test("culprit search consumes reused passes as the measured commit's observation and confirms failures freshly", async t => {
  const repo = repository(t), good = repo.commit({ "src.txt": "base\n" }, "good"), f = receiptGate(repo);
  f.record(good, ["build", "tests", "typescript-c"]);
  const fx = harness(repo, f.gate);
  await cycle(fx);
  const { a, b, c, d } = redHistory(repo);
  f.record(a, ["build", "tests", "typescript-c"]);
  for (const commit of [b, c, d]) f.record(commit, ["build", "tests"]);
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.deepEqual(state.culprits.map(finding => finding.commit), [b]);
  assert.equal(verified(repo), good);
  assert.ok(f.calls.some(call => call.label === "core-probe" && call.commit === a && call.reuse));
  assert.equal(f.gate.measured.filter(call => call.label === "core-probe" && call.commit === a).length, 1, "a's reused pass served bisection; only the proof measures it, fresh");
  assert.ok(f.calls.some(call => call.label === "core-probe" && call.commit === d && !call.reuse));
  assert.ok(f.calls.some(call => call.label === "core-probe" && call.commit === a && !call.reuse), "the proof's parent, fresh");
  assert.ok(f.calls.some(call => call.label === "core-probe" && call.commit === b && !call.reuse));
  assert.equal(state.probes.filter(probe => probe.key.includes(a) && probe.step === "typescript-c").length, 1, "only the proof's own fresh measurement is cached, never the reused pass");
  const e = repo.commit({ "e.txt": "e\n" }, "while the revert waits");
  f.record(e, ["build", "tests"]);
  await cycle(harness(repo, f.gate, { queue: fx.queue }));
  assert.equal(readState(repo.layout.state).culprits.length, 1);
  assert.ok(f.calls.some(call => call.label === "core-probe" &&
    repo.git.subject(call.commit).startsWith("full check: ") && call.commit !== e));
});


test('controller cycle and error naps drain on a named unit stop',async t=>{
  repository(t);
  for(const milliseconds of [60_000,5*60_000]){
    const reports:string[]=[],closed:string[]=[];
    const lifetime=new CommandLifetime({arm:()=>()=>{},report:line=>reports.push(line),exit:()=>assert.fail("runaway drain")});
    lifetime.register("controller test receipt",{close:()=>{closed.push("closed");}});
    let armed=false,continued=false;
    const waiting=waitForControllerCycle(milliseconds,{
      wait:(_callback,bound)=>{assert.equal(bound,milliseconds);armed=true;return ()=>{armed=false;};},
      register:lifetime.register.bind(lifetime),
    });
    void waiting.then(()=>{continued=true;});
    assert.equal(armed,true);
    assert.equal(await lifetime.close(0,{kind:"signal",signal:"SIGTERM"}),143);
    assert.deepEqual(closed,["closed"]);
    assert.equal(armed,false,"shutdown clears the scheduled wait");
    assert.equal(continued,false,"shutdown cannot start another cycle");
    assert.deepEqual(reports,[]);
  }
});

test("two advances that used to repeat the same core culprit search now submit one revert and unblock verified", async t => {
  const historicalRequests = async (mode: "stationary" | "unrelated" | "twice") => {
    const repo = repository(t), core = ["build", "tests"], gate = fakeGate(repo, { all: core, wide: [] });
    let checked = "", latest = "";
    const fx = harness(repo, gate, { now: BEFORE, reachEach: (_base, _tip, commits) =>
      commits.map(commit => commit === checked && mode === "unrelated" ? { catalogue: core, reached: ["build"] } : null) });
    const good = repo.commit({ "src.txt": "base" }, "good");
    await cycle(fx);
    const candidates = Array.from({ length: 8 }, (_, index) => repo.commit(
      index === 2 ? { "RED/tests": "" } : { "src.txt": String(index) },
      index === 2 ? "breaks tests\n\nFixes #101" : `candidate ${index}`));
    const culprit = candidates[2]!, pinned = candidates.at(-1)!;
    const run = gate.run.bind(gate);
    const requests: { index: number; steps: string[]; fresh: boolean }[] = [];
    const followups: [string, string[]][] = [];
    gate.run = (commit, steps, label, lastGreen, options) => {
      const observed = run(commit, steps, label, lastGreen, options);
      if (label !== "core-probe") return observed;
      const index = candidates.indexOf(commit), fresh = options?.reuseLanding === false;
      if (index >= 0) requests.push({ index, steps: [...steps], fresh });
      else followups.push([commit, [...steps]]);
      const proof = commit === culprit && fresh;
      if (mode !== "stationary" && !checked && proof) {
        checked = repo.commit({ "later.txt": "first landing" }, "advance main during the fresh proof");
        if (mode === "unrelated") latest = checked;
      } else if (mode === "twice" && checked && !latest && (commit === checked || proof)) {
        // The old controller hits the second advance during its second search for C.
        latest = repo.commit({ "later.txt": "second landing" }, "advance main again");
      }
      return observed;
    };

    assert.equal(await cycle(fx), "core");
    if (mode === "twice" && !latest) assert.equal(await cycle(fx), "core");
    assert.equal(verified(repo), good);
    assert.deepEqual(followups, mode === "twice" ? [[checked, ["tests"]]] : []);
    const state = readState(repo.layout.state);
    assert.deepEqual(state.culprits.map(finding => finding.commit), [culprit]);
    assert.equal(state.core.last_run?.commit, pinned);
    assert.equal(state.culprits[0]!.run, state.core.last_run?.run);
    assert.equal(fx.submitted.length, 1);
    const revert = fx.submitted[0]!.commit;
    assert.equal(repo.git.commit(`${revert}^`), latest || pinned);
    assert.deepEqual(fx.told.map(notice => notice.n), [101]);

    repo.git.run(["cherry-pick", revert]);
    assert.equal(await cycle(fx), "core");
    assert.equal(verified(repo), repo.git.commit("refs/heads/main"));
    assert.equal(fx.submitted.length, 1);
    return requests;
  };
  const stationary = await historicalRequests("stationary");
  for (const index of [1, 2]) assert.equal(stationary.filter(probe => probe.index === index && probe.fresh).length, 1);
  assert.deepEqual(await historicalRequests("twice"), stationary);
  assert.deepEqual(await historicalRequests("unrelated"), stationary);
});

for (const handoff of [false, true]) test(`a held fix-forward check uses the completed proof (${handoff ? "adopted" : "inline"})`, async t => {
  const repo = repository(t), steps = ["tests"], gate = fakeGate(repo, { all: steps, wide: [] });
  const units = stubUnits(), queue = stubQueue(), options = { units, queue };
  const good = repo.commit({ "src.txt": "good" }, "good");
  await cycle(harness(repo, gate, options));
  const parent = repo.commit({ "src.txt": "still good" }, "green parent");
  const culprit = repo.commit({ "RED/tests": "broken" }, "break tests");
  const pinned = repo.commit({ "next.txt": "unchanged tests" }, "red tip");
  let checked = "", latest = "";
  const run = gate.run.bind(gate);
  gate.run = (commit, requested, label, green, probeOptions) => {
    const observed = run(commit, requested, label, green, probeOptions);
    if (label === "core-probe" && commit === parent && probeOptions?.reuseLanding === false && !checked) {
      checked = repo.commit({ "landed.txt": "one" }, "land during the parent proof");
    }
    if (label === "core-probe" && commit === checked) {
      return { commit, run: observed.run, verdict: "held", steps: { tests: "HELD" }, reasons: { tests: "instrument hold" }, reason: "instrument hold" };
    }
    return observed;
  };
  const fx = detached(harness(repo, gate, options), pinned);
  const start = units.start.bind(units);
  fx.restartTarget = () => latest || null;
  units.start = spec => {
    const error = start(spec);
    assert.equal(error, null);
    const active = readState(repo.layout.state).measurement!;
    if (handoff && active.request.commit === checked) {
      latest = repo.commit({ "landed.txt": "two" }, "land while the recheck runs");
    } else units.finish(spec.name, () => runMeasurementJob(active, pinned, gate));
    return null;
  };
  let finisher = fx;
  assert.equal(await cycle(fx), handoff ? "restart" : "core");
  if (handoff) {
    const active = readState(repo.layout.state).measurement!;
    assert.equal(active.request.commit, checked);
    units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, pinned, gate));
    units.start = start;
    finisher = measuredInline(harness(repo, gate, options), latest);
    const before = gate.measured.length;
    assert.equal(await cycle(finisher), "core");
    assert.equal(gate.measured.length, before, "adopt the held recheck alongside the historical proof receipts");
  }
  assert.ok(finisher.lines.some(line => line.includes("using the historical proof")));
  const state = readState(repo.layout.state);
  assert.equal(state.core.last_run?.search?.result, `culprit ${culprit.slice(0, 12)}`);
  assert.equal(gate.measured.filter(row => row.label === "core-probe" && row.commit === checked).length, 1);
  assert.equal(queue.submitted.length, 1);
  const revert = queue.submitted[0]!.commit;
  assert.equal(repo.git.commit(`${revert}^`), latest || checked);
  assert.equal(verified(repo), good);
  repo.git.run(["cherry-pick", revert]);
  assert.equal(await cycle(measuredInline(harness(repo, gate, { queue }), repo.git.commit("HEAD")!)), "core");
  assert.equal(verified(repo), repo.git.commit("HEAD"));
});

test("a flaky confirmation reports only the steps measured again on the original tip", async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["tests", "clippy"], wide: [] }), fx = harness(repo, gate);
  repo.commit({ "src.txt": "good" }, "good");
  await cycle(fx);
  const red = repo.commit({ "RED/tests": "broken", "RED/clippy": "broken" }, "both steps go red");
  let latest = "";
  const run = gate.run.bind(gate);
  gate.run = (commit, steps, label, ...rest) => {
    const observed = run(commit, steps, label, ...rest);
    if (commit === red && label === "core") {
      latest = repo.commit({ "RED/tests": null }, "fix tests forward");
    }
    if (commit === red && label === "core-probe") {
      return { commit, run: observed.run, verdict: "green", steps: { "clippy": "PASS" }, reasons: {} };
    }
    return observed;
  };

  assert.equal(await cycle(fx), "core");
  const state = readState(repo.layout.state);
  assert.deepEqual(gate.measured.filter(p => p.label === "core-probe").map(p => [p.commit, p.steps]),
    [[latest, ["tests", "clippy"]], [red, ["clippy"]]]);
  assert.match(state.core.last_run?.search?.result ?? "", /^flaky; tests fixed forward at /);
  assert.deepEqual(state.tasks.map(task => task.line.split(" went red once")[0]), ["- clippy"]);
  assert.deepEqual(fx.submitted, []);
});

test("initial range findings keep the actual searched tip, count, run and missing-identity explanation together", async t => {
  for (const identified of [true, false]) {
    const repo = repository(t), gate = fakeGate(repo, {all: ["build", "tests"], wide: []}), fx = harness(repo, gate);
    repo.commit({"src.txt": "good"}, "good"); await cycle(fx);
    const filtered = censusReport(["test/case-x.js: pass -> no-verdict (crash)"]);
    assert.ok(censusFailureIdentity(filtered));
    const bad = repo.commit({"RED/tests": "", "LOG/tests": identified ? filtered : "no case detail\n"}, "breaks tests\n\nFixes #101");
    let latest = "", originalRun = "", latestRun = "";
    const run = gate.run.bind(gate);
    gate.run = (commit, steps, label, ...rest) => {
      const m = run(commit, steps, label, ...rest);
      if (label === "core" && commit === bad && !latest) {
        originalRun = m.run; latest = repo.commit({"other.txt": "main advanced"}, "advance");
      }
      if (label === "core-probe" && commit === latest) latestRun = m.run;
      return {...m, failures: readFailureIdentities(m.run, Object.keys(m.steps).filter(step => m.steps[step] === "FAIL"))};
    };
    await cycle(fx);
    const culprit = readState(repo.layout.state).culprits[0]!;
    assert.equal(culprit.commit, bad); assert.ok(culprit.revertCommit);
    assert.equal(culprit.run, identified ? latestRun : originalRun);
    const body = repo.git.run(["log", "-1", "--format=%B", culprit.revertCommit]);
    assert.ok(body.includes(`run was red at ${(identified ? latest : bad).slice(0, 12)}`), body);
    assert.ok(body.includes(`Among the ${identified ? 2 : 1}\ncommit(s)`), body);
    const note = "no failure identity for tests: range not extended";
    if (!identified) {
      assert.ok(fx.lines.some(line => line.includes(note)));
      assert.ok(body.includes(note)); assert.ok(fx.told[0]!.comment.includes(note));
    } else assert.ok(!body.includes(note));
  }
});

test("a newer main on another case confirms the original red and holds without reverting it", async t => {
  const repo = repository(t), gate = fakeGate(repo, {all: ["build", "tests"], wide: []}), fx = harness(repo, gate);
  repo.commit({"src.txt": "good"}, "good"); await cycle(fx);
  const x = censusReport(["test/case-x.js: pass -> no-verdict (crash)"]);
  const y = censusReport(["test/case-y.js: pass -> no-verdict (crash)"]);
  const bad = repo.commit({"RED/tests": "", "LOG/tests": x}, "break X\n\nFixes #101");
  const run = gate.run.bind(gate); let advanced = false;
  gate.run = (commit, steps, label, ...rest) => {
    const m = run(commit, steps, label, ...rest);
    if (label === "core" && commit === bad && !advanced) { advanced = true; repo.commit({"LOG/tests": y}, "different case"); }
    return {...m, failures: readFailureIdentities(m.run, Object.keys(m.steps).filter(step => m.steps[step] === "FAIL"))};
  };
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.equal(state.culprits.length, 0); assert.equal(fx.submitted.length, 0);
  assert.ok(gate.measured.some(p => p.label === "core-probe" && p.commit === bad));
  assert.match(state.core.last_run?.search?.result ?? "", /old .*case-x.*current .*case-y/);
});


test("nightly own-best coverage collapse is red even with no slower rows and survives controller restart", async t => {
  for (const counts of [
    { "nts C": coverage(0, 100), "nts LLVM": coverage(79, 100), "nts JVM": coverage(0, 0) },
    { "nts C": coverage(80, 100), "nts LLVM": coverage(100, 100), "nts JVM": coverage(4, 5) },
    null,
  ] satisfies (OwnBestCoverage | null)[]) {
    const repo = repository(t), gate = fakeGate(repo), source = "a".repeat(40);
    const current: Record<string, Partial<Record<string, number>>> = {}, history: typeof current = { unused: {} };
    for (const [backend, row] of Object.entries(counts ?? {})) {
      for (let index = 0; index < row.total; index++) {
        const name = `${backend}-${index}`, cells = { [backend]: 100, node: 100 };
        current[name] = cells;
        if (index < row.established) history[name] = cells;
      }
    }
    const prior = timedBenchmark(source, "06", history);
    repo.commit({ [`${RUNS}/${prior.id}.json`]: JSON.stringify(prior) }, "coverage history");
    const at = machine(repo, gate, { bench: counts ? (_tree, run) => {
      const currentRun = timedBenchmark(source, "07", current);
      const record = join(run, currentRun.id + ".json");
      writeFileSync(record, JSON.stringify(currentRun));
      return { admitted: true, status: 0, record };
    } : stubBench() });
    await cycle(at(BEFORE));
    const night = at(NIGHT);
    await cycle(night); await cycle(night); measureIn(night); await cycle(night);
    const state = readState(repo.layout.state);
    assert.deepEqual(state.bench_publication?.slower, counts ? [] : undefined);
    assert.deepEqual(state.bench_publication?.coverage ?? null, counts);
    const shouldAlarm = counts === null || Object.values(counts).some(c => c.verdict !== "green");
    assert.equal(night.lines.some(line => line.includes("RED benchmark own-best coverage")), shouldAlarm);
    assert.equal(night.lines.some(line => line.includes("unreadable run record")), counts === null);
    // The route machineStatus takes: the night's recorded coverage, from state alone.
    const status = fullCheckStatus(state, { main: null, verified: null, unverified: null, landedAt: () => "", controller: null, count: null, now: NIGHT });
    assert.deepEqual(status.benchmarks.coverage, counts);
    assert.match(statusText(status), counts ? /own-best coverage .*nts C \d+\/\d+ (green|red); nts LLVM \d+\/\d+ (green|red); nts JVM \d+\/\d+ (green|unavailable)/ : /own-best coverage .*unavailable/);
    await cycle(night);
    assert.equal(readState(repo.layout.state).tasks.filter(task => task.line.includes("RED benchmark own-best coverage")).length, shouldAlarm ? 1 : 0);
  }
});

test("a saved benchmark status from before exit receipts reads unchanged", t => {
  const repo = repository(t), saved = emptyState();
  saved.bench = { commit: "a".repeat(40), at: NIGHT.toISOString(), run: "/run", result: "old night", measured: true, submitted: null };
  saved.benchmarks_due = { since: NIGHT.toISOString(), until: NEXT_NIGHT.toISOString(), waiting: "old wait" };
  mkdirSync(dirname(repo.layout.state), { recursive: true });
  writeFileSync(repo.layout.state, JSON.stringify(saved));
  const restored = readState(repo.layout.state);
  assert.deepEqual(restored.bench, saved.bench);
  assert.deepEqual(restored.benchmarks_due, saved.benchmarks_due);
  const status = fullCheckStatus(restored, { main: null, verified: null, unverified: null, landedAt: () => "", controller: null, count: null, now: NIGHT });
  assert.ok(!Object.hasOwn(status.benchmarks.last!, "exitStatus"));
  assert.doesNotMatch(statusText(status), /nts-bench exit status|OOM kill/);
});

test("status says when the last night predates its coverage reading", () => {
  const state = emptyState();
  state.bench = { commit: "a".repeat(40), at: NIGHT.toISOString(), run: "/run", result: "old night", measured: true, submitted: null };
  const status = fullCheckStatus(state, { main: null, verified: null, unverified: null, landedAt: () => "", controller: null, count: null, now: NIGHT });
  assert.equal(status.benchmarks.coverage, null);
  assert.match(statusText(status), /own-best coverage \(minimum 80%\): not recorded for the last night/);
  state.bench.coverage = null;
  assert.match(statusText(fullCheckStatus(state, { main: null, verified: null, unverified: null, landedAt: () => "", controller: null, count: null, now: NIGHT })), /own-best coverage \(minimum 80%\): unavailable/);
});

test("benchmark status JSON preserves the ordinary night and adds the separate publication", () => {
  const publication = { commit: "a".repeat(40), at: NIGHT.toISOString(), run: "/run", record: "/run/bench.json",
    result: "record submitted", submitted: "b".repeat(40), measured: true, outcome: "submitted" as const, slower: ["row"] };
  const inputs = { main: null, verified: null, unverified: null, landedAt: () => "", controller: null, count: null, now: NIGHT };
  const previous = fullCheckStatus({ ...emptyState(), bench: publication }, inputs);
  const current = fullCheckStatus({ ...emptyState(), bench_publication: publication,
    bench: { commit: publication.commit, at: publication.at, run: publication.run, measured: true, outcome: "record", submitted: null, result: "measured" } }, inputs);
  const ordinary = { last: publication, slower: ["row"], coverage: null, due: null, slot: null };
  assert.deepEqual(JSON.parse(JSON.stringify(previous.benchmarks)), { ...ordinary, publication: null });
  assert.deepEqual(JSON.parse(JSON.stringify(current.benchmarks)), { ...ordinary, publication });
  assert.deepEqual(Object.keys(current), Object.keys(previous));
  assert.deepEqual(Object.keys(current.benchmarks).filter(key => key !== "publication"), Object.keys(ordinary));
});

test("native counts: the first core seeds its own snapshot, and each green core's snapshot becomes verified's base", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo, { all: ["build", "native-counts"], wide: [] });
  const fx = harness(repo, gate);
  const first = repo.commit({ "src.txt": "first\n" }, "first");
  await cycle(fx);
  // Nothing is verified: no base to compare with, so the core seeds explicitly.
  assert.deepEqual(gate.measured.map(m => [m.label, m.commit, m.countBase]), [["core", first, "seed"]]);
  assert.equal(verified(repo), first);
  assert.deepEqual(storedRevisions(repo.layout.counts), [first]);
  const second = repo.commit({ "src.txt": "second\n" }, "second");
  await cycle(fx);
  assert.deepEqual(gate.measured.at(-1), { commit: second, steps: ["build", "native-counts"], label: "core", rank: "full-check", countBase: snapshotOf(repo.layout, first) });
  assert.deepEqual(storedRevisions(repo.layout.counts), [first, second].sort(), "verified's and the one before it");
  const third = repo.commit({ "src.txt": "third\n" }, "third");
  await cycle(fx);
  assert.deepEqual(storedRevisions(repo.layout.counts), [second, third].sort(), "older snapshots go");
  assert.equal(readSnapshots(snapshotOf(repo.layout, third)).revision, third);
});

test("native counts: a verified with no usable snapshot is measured again and seeded first, never compared with a neighbour", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo, { all: ["build", "native-counts"], wide: [] });
  const fx = harness(repo, gate);
  const first = repo.commit({ "src.txt": "first\n" }, "first");
  repo.git.run(["update-ref", "refs/heads/verified", first]);
  const next = repo.commit({ "src.txt": "next\n" }, "next");
  await cycle(fx);
  assert.deepEqual(gate.measured.map(m => [m.label, m.commit, m.steps.join(" "), m.countBase]),
    [["count-seed", first, "native-counts", "seed"], ["core", next, "build native-counts", snapshotOf(repo.layout, first)]]);
  assert.ok(fx.lines.some(line => line.includes(`no snapshot accepted at ${first.slice(0, 12)}; measuring verified`)), fx.lines.join("\n"));
  assert.deepEqual(storedRevisions(repo.layout.counts), [first, next].sort());
  // A corrupt snapshot is the same as none: verified is measured again.
  writeFileSync(join(snapshotOf(repo.layout, next), "c.tsv"), "not a record\n");
  const after = repo.commit({ "src.txt": "after\n" }, "after");
  await cycle(fx);
  assert.deepEqual(gate.measured.slice(-2).map(m => [m.label, m.commit, m.countBase]),
    [["count-seed", next, "seed"], ["core", after, snapshotOf(repo.layout, next)]]);
});

test("native counts: a seeding in the gate unit is adopted after a restart, accepted, and then the core compares with it", async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["build", "native-counts"], wide: [] }), units = stubUnits();
  const first = repo.commit({ "src.txt": "first\n" }, "first");
  repo.git.run(["update-ref", "refs/heads/verified", first]);
  const next = repo.commit({ "src.txt": "next\n" }, "next");
  const now = new Date("2026-11-06T12:00:00Z");
  const abandoned = cycle(detached(harness(repo, gate, { units, now }), first));
  await waitFor("the seeding unit to have started", () => units.running(TEST_MEASUREMENT));
  const seeding = readState(repo.layout.state).measurement!;
  assert.equal(seeding.owner, "count-seed");
  assert.deepEqual([seeding.request.commit, seeding.request.steps, seeding.request.options.countBase], [first, ["native-counts"], "seed"]);
  const restarted = detached(harness(repo, gate, { units, now }), first);
  assert.equal(await cycle(restarted), "idle", "a running seeding is waited for, never started beside");
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(seeding, first, gate));
  assert.equal(await cycle(restarted), "core");
  assert.deepEqual(storedRevisions(repo.layout.counts), [first]);
  assert.equal(readState(repo.layout.state).measurement, undefined);
  const core = cycle(restarted);
  await waitFor("the core unit to have started", () => units.running(TEST_MEASUREMENT));
  const measuring = readState(repo.layout.state).measurement!;
  assert.deepEqual([measuring.owner, measuring.request.commit, measuring.request.options.countBase], ["core", next, snapshotOf(repo.layout, first)]);
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(measuring, first, gate));
  assert.equal(await cycle(detached(harness(repo, gate, { units, now }), first)), "core");
  assert.equal(verified(repo), next);
  assert.deepEqual(storedRevisions(repo.layout.counts), [first, next].sort());
  // The waiting controllers stand for processes killed while waiting.
  void abandoned;
  void core;
});

const countDriverPath = "tooling/bench/count-driver.ts";
const importedCountPath = "tooling/bench/count-comparison.ts";
const countInstrumentFiles = {
  "tooling/bench/native-counts.ts": "import './count-comparison.ts';\n",
  [countDriverPath]: "export const driver = 1;\n",
  [importedCountPath]: "export const comparison = 1;\n",
  "tooling/gate/build.ts": "export const recipe = 1;\n",
};
const countKeyAt = (repo: Repository, controller: string) => countInstrumentKey(countInstrumentAt(repo.git, controller, repo.dir));
const compileOutcomes = (text: string) => Object.fromEntries(["c", "jvm", "llvm"].map(backend => [`results/benchmarks/${backend}/outcomes.tsv`, text]));

for (const changed of [null, countDriverPath, importedCountPath]) {
  test(changed ? `native count handoff uses current main when ${changed} changes` : "native count search resumes after controller restarts after a compile-outcomes update", async t => {
    const repo = diskRepository(t), gate = fakeGate(repo, { all: ["native-counts"], wide: [] });
    const good = repo.commit({ ...countInstrumentFiles, ...compileOutcomes("original compile outcomes\n") }, "green");
    const left = repo.commit({ "left.txt": "green\n" }, "still green");
    const bad = repo.commit({ "RED/native-counts": "rose\n" }, "first red\n\nFixes #9");
    repo.commit({ "right.txt": "red\n" }, "still red");
    const tip = repo.commit({ "tip.txt": "red\n" }, "red tip");
    repo.git.run(["update-ref", "refs/heads/verified", good]);
    writeSnapshots(repo.layout.counts, COUNT_BACKENDS.map(backend => emptyCountComparison(backend, good).snapshot),
      { version: 1, revision: good, base: null, verdict: "pass", backends: [], walls: {} });
    const state = emptyState();
    const at = "2026-11-06T11:00:00Z";
    state.core.last_green = { commit: good, run: "green", at, verdict: "green", failed: [] };
    state.core.last_run = { commit: tip, run: "red", at, verdict: "red", failed: ["native-counts"],
      search: { result: "held: fixture", at } };
    const pinned = changed ? repo.commit({ "RED/native-counts": null }, "fixed counts") : tip;
    if (changed) state.searching = { part: "core", commit: tip, run: "red", start: pinned, probes: {} };
    writeState(repo.layout.state, state);

    const stopAfterProbe = async (now: string, units?: StubUnits) => {
      const fx = measuredInline(harness(repo, gate, { now: new Date(now), units }), repo.git.run(["rev-parse", "HEAD"]));
      const started = gate.measured.length;
      fx.restartTarget = () => gate.measured.length > started ? "controller handoff" : null;
      assert.equal(await cycle(fx), "restart");
    };
    const units = stubUnits();
    const initial = cycle(detached(harness(repo, gate, { units, now: new Date("2026-11-06T12:00:00Z") }), pinned));
    await waitFor("the initial count probe to start", () => units.running(TEST_MEASUREMENT));
    const active = readState(repo.layout.state).measurement!;
    assert.equal(active.request.commit, pinned);
    const next = repo.commit(changed ? { [changed]: "export const revised = 2;\n" } : compileOutcomes("updated compile outcomes\n"), "new controller during probe");
    units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, pinned, gate));
    void initial;

    if (changed) {
      const adopting = measuredInline(harness(repo, gate, { units }), next);
      assert.equal(await cycle(adopting), "core");
      assert.deepEqual(gate.measured.map(m => [m.label, m.commit, m.countController]), [
        ["core-probe", pinned, pinned], ["core-probe", next, next],
      ]);
      assert.match(readState(repo.layout.state).core.last_run?.search?.result ?? "", new RegExp(`native-counts fixed forward at ${next.slice(0, 12)}`));
      assert.equal(verified(repo), good);
      return;
    }

    await stopAfterProbe("2026-11-06T12:25:00Z", units);
    const newest = repo.commit({ "another.txt": "landed\n" }, "next controller");
    await stopAfterProbe("2026-11-06T12:50:00Z");
    assert.deepEqual(gate.measured.map(m => [m.commit, m.countController]), [[tip, tip], [bad, next], [left, newest]],
      "completed counts survive both restarts while the instrument matches");
    const cached = await probe(harness(repo, gate), readState(repo.layout.state), "core").measure(tip, [], ["native-counts"], false);
    assert.equal(cached.verdict, "red");
    assert.equal(gate.measured.length, 3, "the per-step verdict also survives the compile-outcomes update");

    assert.equal(await cycle(measuredInline(harness(repo, gate, { now: new Date("2026-11-06T12:51:00Z") }), newest)), "core");
    const finished = readState(repo.layout.state);
    assert.equal(finished.core.last_run?.search?.result, `culprit ${bad.slice(0, 12)}`);
    assert.deepEqual(finished.culprits.map(c => c.commit), [bad]);
    assert.equal(repo.git.commit(`${finished.culprits[0]!.revertCommit}^`), newest);
    assert.deepEqual(gate.measured.slice(-3).map(m => [m.commit, m.countController]), [[bad, newest], [left, newest], [newest, newest]]);
  });
}

test("native counts: a red count reds the core, accepts nothing, and every probe compares with verified's snapshot", async t => {
  const repo = diskRepository(t);
  const gate = fakeGate(repo, { all: ["build", "native-counts"], wide: [] });
  const fx = harness(repo, gate);
  const good = repo.commit({ ...countInstrumentFiles, "src.txt": "good\n" }, "good");
  await cycle(fx);
  const bad = repo.commit({ "RED/native-counts": "rose\n" }, "a count rises\n\nFixes #9");
  const controller = repo.commit({ "x.txt": "x\n" }, "harmless");
  const old = readState(repo.layout.state);
  const base = snapshotOf(repo.layout, good);
  const fingerprint = readSnapshots(base).fingerprint;
  old.probes.push({ key: `${probeKey(bad, [])} counts:${base}`, step: "native-counts", verdict: "green",
    run: "old-instrument", at: fx.now().toISOString() });
  writeState(repo.layout.state, old);
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.equal(state.core.last_run?.verdict, "red");
  assert.deepEqual(state.core.last_run?.failed, ["native-counts"]);
  assert.equal(verified(repo), good);
  assert.deepEqual(storedRevisions(repo.layout.counts), [good], "a red run's snapshot is never accepted");
  assert.deepEqual(state.culprits.map(c => c.commit), [bad]);
  const probes = gate.measured.filter(m => m.label === "core-probe");
  assert.ok(probes.length > 0);
  assert.ok(probes.some(m => m.commit === bad), "the old cached green is not evidence");
  assert.deepEqual([...new Set(probes.map(m => m.countBase))], [base]);
  assert.deepEqual([...new Set(probes.map(m => m.countController))], [controller]);
  assert.ok(state.probes.filter(p => p.step === "native-counts" && p.run !== "old-instrument")
    .every(p => p.key.endsWith(` counts:${countProbeKey(countKeyAt(repo, controller), fingerprint)}`)), JSON.stringify(state.probes));
});

test("replacing a verified snapshot invalidates disk and interrupted-search probes at the same revision", async t => {
  const repo = diskRepository(t), gate = fakeGate(repo, { all: ["build", "native-counts"], wide: [] });
  const fx = harness(repo, gate);
  const good = repo.commit({ ...countInstrumentFiles, "src.txt": "good\n" }, "good");
  await cycle(fx);
  const bad = repo.commit({ "RED/native-counts": "rose\n" }, "a count rises\n\nFixes #9");
  const controller = repo.commit({ "x.txt": "same controller\n" }, "tip");
  const base = snapshotOf(repo.layout, good);
  const seed = (reps: number) => writeSnapshots(repo.layout.counts, COUNT_BACKENDS.map(backend => ({
    metadata: { version: 1, backend, revision: good },
    rows: [{ path: "benchmarks/cases/event-state", value: { source: "a".repeat(64), driver: "b".repeat(64),
      commit: good, instructions: 10 * reps, reps } }],
  })), { version: 1, revision: good, base: null, verdict: "pass", backends: [], walls: {} });
  assert.equal(seed(3), base);
  const old = readSnapshots(base).fingerprint;
  const recorded = gate.run(controller, ["native-counts"], "core");
  const state = readState(repo.layout.state);
  const steps = ["native-counts"], at = fx.now().toISOString();
  state.core.last_run = { commit: controller, run: recorded.run, verdict: "red", failed: steps, at };
  const oldKey = countProbeKey(countKeyAt(repo, controller), old);
  state.probes.push({ key: `${probeKey(bad, [])} counts:${oldKey}`, step: "native-counts",
    verdict: "green", run: "pre-reseed-cache", at });
  const oldSlot = JSON.stringify([controller, [], steps, true, oldKey]) + ":1";
  state.searching = { part: "core", commit: controller, run: recorded.run, start: controller,
    probes: { [oldSlot]: { base: controller, reverts: [], steps, verdict: "green", failed: [], run: "pre-reseed-resume" } } };
  writeState(repo.layout.state, state);
  assert.equal(seed(7), base);
  assert.notEqual(readSnapshots(base).fingerprint, old);

  assert.equal(await cycle(fx), "core");
  const probes = gate.measured.filter(m => m.label === "core-probe");
  assert.ok(probes.some(m => m.commit === controller), "the interrupted-search proof is measured again");
  assert.ok(probes.some(m => m.commit === bad), "the old disk cache verdict is measured again");
  assert.deepEqual(readState(repo.layout.state).culprits.map(c => c.commit), [bad]);
});

const acceptanceFile = "tooling/records/native-count-acceptances.json";
const countSteps = ["native-counts"];
const sha256 = (text: string) => createHash("sha256").update(text).digest("hex");
const towersEvidence = "two measurements at 657,380\n";
const towersApproval = {
  path: "benchmarks/cases/awfy-towers", backend: "llvm" as const, perOp: 657_380, source: "b".repeat(64), driver: "c".repeat(64),
  commit: "a".repeat(40), evidence: "~/.cache/nts-scratch/1337/core.log", sha256: sha256(towersEvidence), decision: "towers decision", issue: 1337,
};
const towersIdentity = { source: towersApproval.source, driver: towersApproval.driver };
const approvalPolicy = (...acceptances: typeof towersApproval[]) => JSON.stringify({ version: 1, acceptances });
const approvalFingerprint = (...entries: typeof towersApproval[]) => sha256(JSON.stringify(entries.map(entry => sha256(JSON.stringify(entry))).sort()));

function countReuseFixture(t: TestContext, policy: string, all = countSteps) {
  const repo = diskRepository(t);
  const gate = fakeGate(repo, { all, wide: [] });
  const good = repo.commit({ ...countInstrumentFiles, "src.txt": "good\n", [`${towersApproval.path}/case.ts`]: "export const work = () => 1;\n" }, "good");
  repo.git.run(["update-ref", "refs/heads/verified", good]);
  writeSnapshots(repo.layout.counts, COUNT_BACKENDS.map(backend => ({ metadata: { version: 1, backend, revision: good }, rows: [] })),
    { version: 1, revision: good, base: null, verdict: "pass", backends: [], walls: {} });
  const controller = repo.commit({ [acceptanceFile]: policy }, "controller policy");
  const evidence = join(repo.dir, "count-evidence.log");
  writeFileSync(evidence, towersEvidence);
  const fx = harness(repo, gate);
  fx.readCountEvidence = path => {
    assert.equal(path, towersApproval.evidence);
    return readFileSync(evidence);
  };
  const state = emptyState();
  const snapshot = readSnapshots(snapshotOf(repo.layout, good)).fingerprint;
  const instrument = countKeyAt(repo, controller);
  const reply = { base: good, reverts: [], steps: countSteps, verdict: "green" as const, failed: [], run: "recorded-green" };
  const remember = (fresh: boolean, approvals?: string) => {
    const key = countProbeKey(instrument, snapshot, approvals);
    if (fresh) {
      const slot = JSON.stringify([good, [], countSteps, true, key]) + ":1";
      state.searching = { part: "core", commit: controller, start: controller, run: "previous", probes: { [slot]: reply } };
    } else state.probes.push({ key: `${probeKey(good, [])} counts:${key}`, step: "native-counts", verdict: "green",
      run: reply.run, at: fx.now().toISOString() });
  };
  return { repo, gate, fx, state, good, evidence, remember, controller, instrument, snapshot, measured: gate.measured, measure: (fresh: boolean) => probe(fx, state, "core").measure(good, [], countSteps, fresh) };
}

for (const fresh of [false, true]) {
  test(`native count ${fresh ? "resume" : "cache"} rechecks approval evidence before returning green`, async t => {
    const f = countReuseFixture(t, approvalPolicy(towersApproval));
    f.remember(fresh, approvalFingerprint(towersApproval));
    assert.equal((await f.measure(fresh)).run, "recorded-green");
    writeFileSync(f.evidence, "altered\n");
    const changed = await f.measure(fresh);
    assert.equal(changed.verdict, "held");
    assert.deepEqual(changed.failed, []);
    assert.match(changed.reason!, /approval #1337 .*has SHA-256/);
    rmSync(f.evidence);
    const missing = await f.measure(fresh);
    assert.equal(missing.verdict, "held");
    assert.match(missing.reason!, /approval #1337 .*cannot read evidence/);
    assert.equal(f.measured.length, 0);
  });
}

test("native count probes key even an unrelated approval edit and preserve the empty-policy key", async t => {
  const unrelated = { ...towersApproval, path: "benchmarks/cases/other" };
  const changed = { ...unrelated, perOp: 123 };
  const f = countReuseFixture(t, approvalPolicy(towersApproval, changed));
  f.remember(false, approvalFingerprint(towersApproval, unrelated));
  assert.notEqual((await f.measure(false)).run, "recorded-green");
  assert.equal(f.measured.length, 1);
  const empty = countReuseFixture(t, approvalPolicy());
  assert.equal(countProbeKey(empty.instrument, empty.snapshot), JSON.stringify([empty.instrument, empty.snapshot]));
  empty.remember(false);
  assert.equal((await empty.measure(false)).run, "recorded-green");
  assert.equal(empty.measured.length, 0);
});

test("native count probes refuse a malformed pinned approval record without reusing green", async t => {
  const f = countReuseFixture(t, JSON.stringify({ version: 2, acceptances: [] }));
  f.remember(false);
  for (const fresh of [false, true]) {
    const result = await f.measure(fresh);
    assert.equal(result.verdict, "held");
    assert.match(result.reason!, /native-count-acceptances\.json: unsupported acceptance version/);
  }
  assert.equal(f.measured.length, 0);
});

type CountFixture = ReturnType<typeof countReuseFixture>;
type CountRun = ReturnType<Effects["gate"]["run"]>;

function writeProbeCountVerdict(run: CountRun, base: string, comparisons: ReturnType<typeof compareCounts>[]) {
  const directory = runCounts(run.run);
  mkdirSync(directory, { recursive: true });
  const verdict: CountVerdict = {
    version: 1, revision: run.commit, base, verdict: countVerdictOf(comparisons),
    backends: comparisons.map(({ snapshot: _, ...backend }) => backend), walls: {},
  };
  durableRecord(join(directory, "verdict.json"), verdict);
  return verdict;
}

function failCountWithAlteredEvidence(f: CountFixture, m: CountRun): CountRun {
  writeFileSync(f.evidence, "altered after controller preflight\n");
  const llvm = compareCounts({ backend: "llvm", base: null, revision: m.commit, band: 1,
    identities: new Map([[towersApproval.path, towersIdentity]]), observations: new Map(),
    acceptances: [towersApproval], readEvidence: f.fx.readCountEvidence });
  writeProbeCountVerdict(m, f.good, [emptyCountComparison("c", m.commit), llvm]);
  writeFileSync(f.evidence, towersEvidence);
  return { commit: m.commit, run: m.run, verdict: "red", steps: { "native-counts": "FAIL" }, reasons: { "native-counts": "exit 1" } };
}

for (const fresh of [false, true]) {
  test(`native count ${fresh ? "resume" : "cache"} measures again after runner evidence is restored`, async t => {
    const f = countReuseFixture(t, approvalPolicy(towersApproval));
    seedRedCountSearch(f, f.controller);
    f.state.searching = { part: "core", commit: f.controller, run: f.state.core.last_run!.run, probes: {} };
    const run = f.fx.gate.run;
    f.fx.gate.run = (...args) => {
      const m = run(...args);
      return f.measured.length === 1 ? failCountWithAlteredEvidence(f, m) : m;
    };
    const failed = await f.measure(fresh);
    assert.equal((await f.measure(fresh)).verdict, "green", "the red from damaged evidence is not replayed");
    assert.equal(failed.verdict, "held");
    assert.deepEqual(failed.failed, []);
    assert.match(failed.reason!, /approval #1337 .*has SHA-256/);
    assert.equal(f.measured.length, 2);
    assert.ok(f.state.probes.every(p => p.verdict === "green"));
    assert.equal(f.state.searching, undefined);
  });
}

function seedRedCountSearch(f: CountFixture, tip: string) {
  const at = f.fx.now().toISOString();
  f.state.core.last_green = { commit: f.good, run: join(f.repo.layout.runs, "initial-green"), verdict: "green", failed: [], at };
  f.state.core.last_run = { commit: tip, run: join(f.repo.layout.runs, "initial-red"), verdict: "red", failed: countSteps, at,
    search: { result: "held: starting the fixture search", at: new Date(f.fx.now().getTime() - 3_600_000).toISOString() } };
  writeState(f.repo.layout.state, f.state);
}

test("a handoff replays a pinned start whose native counts were held, and searches its measured red as the live search would", async t => {
  const steps = ["tooling", "native-counts"];
  const f = countReuseFixture(t, approvalPolicy(), ["build", ...steps]);
  const { repo, gate } = f;
  const { units, now } = f.fx;
  const red = repo.commit({ ...testFiles, "RED/tooling": "broke a", "LOG/tooling-raw": toolingRaw(["a"]),
    "RED/native-counts": "rose" }, "red core");
  const run = gate.run(red, steps, "core").run, at = now().toISOString();
  f.state.core.last_green = { commit: f.good, run: "initial-green", verdict: "green", at, failed: [] };
  f.state.core.last_run = { commit: red, run, verdict: "red", at, failed: steps };
  const pinned = repo.commit({ "HELD/native-counts": "fixture hold" }, "pin with counts held");
  f.state.searching = { part: "core", commit: red, run, start: pinned, probes: {} };
  writeState(repo.layout.state, f.state);
  f.measured.length = 0;

  const outgoing = detached(f.fx, pinned);
  const pending = cycle(outgoing);
  await waitFor("the mixed probe unit to start", () => units.running(TEST_MEASUREMENT));
  const active = readState(repo.layout.state).measurement!;
  assert.equal(active.request.commit, pinned);
  assert.ok(typeof active.owner !== "string");
  const main = repo.commit({ "RED/tooling": null, "RED/native-counts": null, "HELD/native-counts": null }, "fixed during the probe");
  units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, pinned, gate));

  const adopting = detached(harness(repo, gate, { units }), main);
  adopting.restartTarget = () => main;
  assert.equal(await cycle(adopting), "restart");
  const saved = readState(repo.layout.state).searching?.probes[active.owner.slot];
  assert.equal(saved?.verdict, "red");
  assert.deepEqual(saved?.failed, ["tooling"]);
  assert.deepEqual(saved?.unmeasured, ["native-counts"]);

  const resumed = measuredInline(harness(repo, gate, { units }), main);
  assert.equal(await cycle(resumed), "core");
  // The adopted start decides: tooling, measured red beside the held counts, is searched and proved at red,
  // then rechecked at main, which fixed it; native-counts waits for the next run (#1380).
  assert.deepEqual(f.measured.map(m => [m.label, m.commit, m.steps]), [["core-probe", pinned, steps], ["core-probe", red, ["tooling"]],
    ["core-probe", red, ["tooling"]], ["core-probe", main, ["tooling"]]]);
  assert.match(readState(repo.layout.state).core.last_run?.search?.result ?? "", new RegExp(`^tooling fixed forward at ${main.slice(0, 12)} \\(probe \\S+core-probe-${main.slice(0, 12)}-\\d+\\)$`));
  assert.ok(resumed.lines.includes(`culprit search: newest main ${pinned.slice(0, 12)} could not be measured: no verdict for native-counts; native-counts waits for the next run`), resumed.lines.join("\n"));
  assert.deepEqual(readState(repo.layout.state).culprits, []);
  // The full core on current main owns the newer tip, where the fix landed.
  assert.equal(await cycle(measuredInline(harness(repo, gate, { units, now: new Date(Date.parse(at) + 31 * 60_000) }), main)), "core");
  assert.deepEqual(f.measured.slice(4).map(m => [m.label, m.commit]), [["core", main]]);
  assert.equal(verified(repo), main);
  void pending;
});

function loseEvidenceAfterCountRise(f: CountFixture) {
  const run = f.fx.gate.run;
  f.fx.gate.run = (...args) => {
    const m = run(...args);
    if (f.measured.length === 1) {
      const llvm = emptyCountComparison("llvm", m.commit);
      llvm.rose.push({ path: towersApproval.path, text: "runner measured a rise" });
      writeProbeCountVerdict(m, f.good, [emptyCountComparison("c", m.commit), llvm]);
      rmSync(f.evidence);
      return m;
    }
    return { commit: m.commit, run: m.run, verdict: "green", steps: { "native-counts": "PASS" }, reasons: {} };
  };
}

test("native count evidence lost mid-search holds with status and no builds until restoration", async t => {
  const f = countReuseFixture(t, approvalPolicy(towersApproval));
  f.repo.commit({ "src.txt": "middle\n" }, "unrelated middle");
  const tip = f.repo.commit({ "RED/native-counts": "rose\n" }, "count tip");
  seedRedCountSearch(f, tip);
  loseEvidenceAfterCountRise(f);
  assert.equal(await cycle(f.fx), "core");
  const held = readState(f.repo.layout.state);
  const reason = new RegExp(`native-counts approval policy at ${f.controller}: .*approval #1337 .*cannot read evidence .*1337/core\\.log`);
  assert.match(held.core.last_run!.search!.result, reason);
  const status = fullCheckStatus(held, { main: tip, verified: f.good, unverified: null, landedAt: () => "", controller: null, count: null, now: f.fx.now() });
  assert.match(statusText(status), /culprit search held: native-counts approval policy .*approval #1337 .*cannot read evidence .*1337\/core\.log/);
  assert.match(status.core.last_run!.search!.result, reason);
  assert.deepEqual(held.culprits, []);
  assert.deepEqual(f.fx.submitted, []);
  assert.equal(verified(f.repo), f.good);
  const countsAndBuilds = () => [f.measured.length, f.measured.filter(run => run.steps.includes("native-counts")).length];
  assert.deepEqual(countsAndBuilds(), [1, 1], "the search stops before measuring the candidate or its parent");
  const readEvidence = f.fx.readCountEvidence!;
  let rereads = 0;
  f.fx.readCountEvidence = path => { rereads++; return readEvidence(path); };
  for (let cycleNumber = 0; cycleNumber < 3; cycleNumber++) assert.equal(await cycle(f.fx), "idle");
  assert.equal(rereads, 3);
  assert.deepEqual(countsAndBuilds(), [1, 1]);
  writeFileSync(f.evidence, "altered\n");
  assert.equal(await cycle(f.fx), "idle");
  assert.match(readState(f.repo.layout.state).core.last_run!.search!.result, /approval #1337 .*1337\/core\.log has SHA-256/);
  assert.deepEqual(countsAndBuilds(), [1, 1]);
  writeFileSync(f.evidence, towersEvidence);
  assert.equal(await cycle(f.fx), "core", "validation resumes without waiting for the ordinary held-search interval");
  assert.deepEqual(countsAndBuilds(), [2, 2]);
  assert.deepEqual(readState(f.repo.layout.state).culprits, []);
  assert.deepEqual(f.fx.submitted, []);
});

test("native count policy failure cannot be certified by a green parent after restoration", async t => {
  const f = countReuseFixture(t, approvalPolicy(towersApproval));
  const tip = f.repo.commit({ "RED/native-counts": "rose\n" }, "count tip");
  const candidates = [f.controller, tip], reverted = new Map<string, string>();
  loseEvidenceAfterCountRise(f);
  const { measure: measured } = probe(f.fx, f.state, "core");
  const result = await searchAsync({ good: f.good, start: tip, candidates, steps: countSteps, pending: [], reverted },
    (base, reverts, steps, fresh) => {
      if (base === f.good) writeFileSync(f.evidence, towersEvidence);
      return measured(base, reverts, steps, fresh);
    }, { commit: () => tip, reaches: () => true, range: () => ({ candidates, reverted }), reach: (_, commits) => commits.map(() => null) });
  assert.equal(result.kind, "held", JSON.stringify(result));
  assert.match(result.reason, /approval #1337 .*cannot read evidence/);
  assert.deepEqual(result.probes.map(p => p.base), [tip, f.controller]);
  assert.equal(f.measured.length, 1, "the search never reaches the parent that could be green");
});

for (const moved of [false, true]) test(`native count evidence loss in an adopted runner ${moved ? "leaves an advanced main to the narrowed search" : "holds at the current pin"}`, async t => {
  const f = countReuseFixture(t, approvalPolicy(towersApproval), ["build", ...countSteps]);
  const tip = f.repo.commit({ "RED/native-counts": "rose\n" }, "count tip");
  seedRedCountSearch(f, tip);
  const fx = detached(f.fx, tip);
  const pending = cycle(fx);
  await waitFor("the count probe unit to start", () => fx.units.running(TEST_MEASUREMENT));
  const active = readState(f.repo.layout.state).measurement!;
  assert.equal(active.request.commit, tip);
  assert.ok(typeof active.owner !== "string");
  const previous = { base: f.good, reverts: [], steps: countSteps, verdict: "green" as const, failed: [], run: join(f.repo.layout.runs, "previous-probe") };
  let latest = tip;
  if (moved) {
    const searching = readState(f.repo.layout.state);
    searching.searching!.probes.previous = previous;
    writeState(f.repo.layout.state, searching);
    latest = f.repo.commit({ [`${towersApproval.path}/case.ts`]: null, "RED/native-counts": null }, "remove the case and fix the count red");
  }
  const run = fx.gate.run;
  fx.gate.run = (...args) => {
    const observed = run(...args);
    return observed.commit === tip ? failCountWithAlteredEvidence(f, observed) : observed;
  };
  fx.units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, tip, fx.gate));
  if (moved) {
    rmSync(f.evidence);
    fx.restartTarget = () => latest;
    assert.equal(await cycle(fx), "restart");
    const adopted = readState(f.repo.layout.state);
    assert.equal(adopted.measurement, undefined);
    assert.equal(adopted.searching?.start, tip);
    assert.deepEqual(adopted.searching?.probes.previous, previous);
    assert.equal(adopted.searching?.probes[active.owner.slot]?.verdict, "held");
    assert.deepEqual(adopted.probes, [], "the failed worker has no cached count verdict");

    const next = measuredInline(harness(f.repo, f.gate, { units: fx.units, queue: fx.queue }), latest);
    next.readCountEvidence = fx.readCountEvidence;
    assert.equal(await cycle(next), "core");
    assert.deepEqual(f.measured.map(p => [p.label, p.commit, p.steps]), [["core-probe", tip, countSteps], ["core-probe", latest, countSteps]]);
    const finished = readState(f.repo.layout.state);
    assert.match(finished.core.last_run!.search!.result, new RegExp(`native-counts fixed forward at ${latest.slice(0, 12)}`));
    assert.equal(finished.searching, undefined);
    assert.deepEqual(finished.culprits, []);
    assert.deepEqual(next.submitted, []);
    assert.equal(verified(f.repo), f.good);
    assert.equal(await cycle(next), "core");
    assert.deepEqual(f.measured.slice(2).map(p => [p.label, p.commit, p.steps]), [["core", latest, ["build", ...countSteps]]]);
    assert.equal(verified(f.repo), latest);
    return;
  }
  assert.equal(await cycle(fx), "core");
  const held = readState(f.repo.layout.state);
  assert.equal(held.measurement, undefined);
  assert.equal(held.searching, undefined);
  assert.match(held.core.last_run!.search!.result, /held: native-counts approval policy .*approval #1337 .*1337\/core\.log has SHA-256/);
  assert.equal(held.core.last_run!.search!.probe_runs?.length, 1, "the failed worker's log is retained");
  assert.deepEqual(held.probes, []);
  assert.deepEqual(held.culprits, []);
  assert.deepEqual(fx.submitted, []);
  assert.equal(f.measured.length, 1);
  void pending;
});

test("a native count runner without a verdict uses the ordinary held-search backoff", async t => {
  const f = countReuseFixture(t, approvalPolicy(towersApproval));
  const tip = f.repo.commit({ "RED/native-counts": "rose\n" }, "count tip");
  seedRedCountSearch(f, tip);
  assert.equal(await cycle(f.fx), "core");
  const held = readState(f.repo.layout.state);
  assert.match(held.core.last_run!.search!.result, /held: native-counts probe at .*cannot identify the approval-bearing count failure/);
  assert.deepEqual(held.probes, []);
  assert.deepEqual(held.culprits, []);
  assert.equal(await cycle(f.fx), "idle");
  assert.equal(f.measured.length, 1);
});

test("native count preflight checks approval evidence only for cases in the composed candidate", async t => {
  const f = countReuseFixture(t, approvalPolicy(towersApproval));
  const file = `${towersApproval.path}/case.ts`;
  const historical = f.repo.commit({ [file]: null }, "candidate without towers");
  const fx = measuredInline(f.fx, f.controller);
  const pinnedSource = join(f.repo.root, "measurement-source");
  checkoutIn(f.repo, pinnedSource)(f.controller);
  fx.measurement!.source = () => pinnedSource;
  const { measure } = probe(fx, f.state, "core");
  rmSync(f.evidence);
  const withRestoredCase = await measure(historical, [historical], countSteps, true);
  assert.equal(withRestoredCase.verdict, "held");
  assert.match(withRestoredCase.reason!, /approval #1337 .*cannot read evidence/);
  assert.equal(f.measured.length, 0);
  assert.equal((await measure(historical, [], countSteps, true)).verdict, "green");
  assert.deepEqual(f.measured.map(run => run.commit), [historical]);
});

test("native count evidence from an uninterrupted held probe is retained without replay", async t => {
  const f = countReuseFixture(t, approvalPolicy(towersApproval));
  const tip = f.repo.commit({ "RED/native-counts": "rise\n" }, "count tip");
  seedRedCountSearch(f, tip);
  const run = f.fx.gate.run;
  const observed: string[] = [];
  f.fx.gate.run = (...args) => {
    const m = failCountWithAlteredEvidence(f, run(...args));
    observed.push(m.run);
    return m;
  };
  assert.equal(await cycle(f.fx), "core");
  assert.equal(observed.length, 1);
  const held = readState(f.repo.layout.state);
  assert.match(held.core.last_run!.search!.result, /held: native-counts approval policy .*approval #1337/);
  assert.deepEqual(held.core.last_run!.search!.probe_runs, observed);
  assert.ok(stateNames(held, observed[0]!));
  assert.deepEqual(held.probes, []);
  assert.equal(held.searching, undefined);
});

test("a stop when a held count probe is consumed keeps its evidence past the runs' age", async t => {
  const f = countReuseFixture(t, approvalPolicy(towersApproval));
  const tip = f.repo.commit({ "RED/native-counts": "rise\n" }, "count tip");
  seedRedCountSearch(f, tip);
  const fx = measuredInline(f.fx, tip), run = fx.gate.run;
  const observed: string[] = [];
  fx.gate.run = (...args) => {
    const measured = failCountWithAlteredEvidence(f, run(...args));
    rmSync(f.evidence);
    observed.push(measured.run);
    return measured;
  };
  await controllerSaves(t, fx, (saved, previous) => !!previous?.measurement && !saved.measurement);
  assert.equal(observed.length, 1);
  const retained = observed[0]!, paths = f.repo.layout;
  const persisted = () => readState(paths.state);
  const assertRetained = () => {
    const state = persisted();
    assert.equal(state.measurement, undefined);
    assert.equal(state.searching, undefined);
    assert.deepEqual(state.probes, []);
    assert.deepEqual(state.core.last_run?.search?.probe_runs, [retained]);
    assert.ok(stateNames(state, retained));
  };
  assertRetained();
  assert.equal(await cycle(fx), "idle");
  assert.match(persisted().core.last_run!.search!.result, /approval #1337 .*cannot read evidence/);
  assert.deepEqual(fx.submitted, []);
  assert.equal(observed.length, 1, "the restart takes no new measurement");
  assertRetained();

  mkdirSync(join(paths.runs, "later"));
  fs.symlinkSync("later", join(paths.runs, "latest"));
  // Four days on, past the runs' three: only the state's name keeps the run.
  const now = fs.lstatSync(retained).ctimeMs + 4 * 86_400_000, runs = { "nts-full-check/runs": readKeep()["nts-full-check/runs"]! };
  const aged = (fullCheck: () => string) => cleanup(dirname(paths.home), runs,
    { issues: () => new Map(), citations: () => new Map(), copied: () => new Set(), worktrees: () => [], assertUnused: () => {}, fullCheck }, now, true).removed.map(row => row.path);
  assert.ok(aged(() => "").includes(retained), "the run is old enough to go");
  assert.ok(!aged(() => readFileSync(paths.state, "utf8")).includes(retained));
  assert.ok(existsSync(retained));
});

const fullCountCore = ["build", "tooling", "native-counts"];

function seedApprovalCore(f: CountFixture) {
  const was = emptyCountComparison("llvm", f.good).snapshot;
  was.rows.push({ path: towersApproval.path, value: {
    ...towersIdentity, commit: f.good, instructions: 653_277, reps: 1,
  } });
  writeSnapshots(f.repo.layout.counts, [emptyCountComparison("c", f.good).snapshot, was],
    { version: 1, revision: f.good, base: null, verdict: "pass", backends: [], walls: {} });
  f.state.core.last_green = { commit: f.good, run: "initial-green", verdict: "green", at: f.fx.now().toISOString(), failed: [] };
  writeState(f.repo.layout.state, f.state);
  rmSync(f.evidence);
  return was;
}

function approvalCoreRun(f: CountFixture, m: CountRun, base: ReturnType<typeof seedApprovalCore>, mixed?: "step" | "rise"): CountRun {
  // 657,446 is the first count past the 1 bp band above 657,380.
  const count = { kind: "counted" as const, instructions: mixed === "rise" ? 657_446 : 657_380, reps: 1 };
  const observations = new Map([[towersApproval.path, count]]);
  const llvm = compareCounts({ backend: "llvm", base, revision: m.commit, band: 1,
    identities: new Map([[towersApproval.path, towersIdentity]]), observations, repeats: observations,
    acceptances: [towersApproval], readEvidence: f.fx.readCountEvidence });
  const c = emptyCountComparison("c", m.commit);
  const verdict = writeProbeCountVerdict(m, f.good, [c, llvm]);
  if (verdict.verdict === "pass") writeSnapshots(join(runCounts(m.run), "snapshot"), [c.snapshot, llvm.snapshot], verdict);
  const steps = { ...m.steps, "native-counts": verdict.verdict === "pass" ? "PASS" as const : "FAIL" as const,
    ...(mixed === "step" ? { tooling: "FAIL" as const } : {}) };
  return { commit: m.commit, run: m.run, steps, reasons: {}, verdict: verdictOf(steps) };
}

for (const next of ["green", "red"] as const) {
  test(`native count evidence recovery retries a full core on the same tip and clears its marker on ${next}`, async t => {
    const f = countReuseFixture(t, approvalPolicy(towersApproval), fullCountCore);
    const base = seedApprovalCore(f), run = f.fx.gate.run;
    let restored = false;
    f.fx.gate.run = (...args) => {
      const m = run(...args);
      if (args[2] === "core-probe") {
        assert.equal(readState(f.repo.layout.state).core.last_run?.approval_evidence_retry, undefined,
          "the next red core is published without the old retry marker before its search");
        return { commit: m.commit, run: m.run, verdict: "held", steps: { tooling: "HELD" }, reasons: { tooling: "fixture hold" } };
      }
      return approvalCoreRun(f, m, base, restored && next === "red" ? "step" : undefined);
    };
    measuredInline(f.fx, f.good);
    assert.equal(await cycle(f.fx), "core");
    const red = readState(f.repo.layout.state).core.last_run!;
    assert.equal(red.verdict, "red");
    assert.deepEqual(red.failed, countSteps);
    assert.equal(red.approval_evidence_retry, true);
    assert.match(red.reason!, /approval #1337 .*cannot read evidence .*1337\/core\.log/);
    assert.equal(red.search, undefined);
    assert.match(nativeCountsStatus(f.repo.layout, f.good, red.run).last!.red[0]!.text, /approval #1337/);
    assert.equal(verified(f.repo), f.good);
    assert.deepEqual(f.measured.map(m => m.label), ["core"]);
    const readEvidence = f.fx.readCountEvidence!;
    let reads = 0;
    f.fx.readCountEvidence = path => { reads++; return readEvidence(path); };
    const restarted = { ...f.fx };
    for (let cycleNumber = 1; cycleNumber <= 3; cycleNumber++) {
      assert.equal(await cycle(restarted), "idle");
      assert.equal(reads, cycleNumber);
      assert.deepEqual(f.measured.map(m => [m.label, m.steps]), [["core", fullCountCore]]);
    }

    writeFileSync(f.evidence, towersEvidence);
    restored = true;
    assert.equal(await cycle(restarted), "core");
    const final = readState(f.repo.layout.state).core.last_run!;
    assert.equal(final.commit, f.controller);
    assert.equal(final.verdict, next);
    assert.equal(final.approval_evidence_retry, undefined);
    assert.deepEqual(f.measured.filter(m => m.label === "core").map(m => [m.commit, m.steps]),
      [[f.controller, fullCountCore], [f.controller, fullCountCore]]);
    if (next === "green") {
      assert.equal(verified(f.repo), f.controller);
      const accepted = readSnapshots(snapshotOf(f.repo.layout, f.controller));
      assert.equal(accepted.snapshots.get("llvm")!.rows[0]!.value.instructions, 657_380);
      assert.equal(await cycle(f.fx), "idle");
    } else {
      assert.equal(verified(f.repo), f.good);
      assert.deepEqual(final.failed, ["tooling"]);
      assert.ok(final.search?.result.startsWith("held:"));
    }
  });
}

for (const mixed of ["step", "rise"] as const) {
  test(`native count approval evidence alongside a real ${mixed} failure still starts a culprit search`, async t => {
    const f = countReuseFixture(t, approvalPolicy(towersApproval), fullCountCore);
    const base = seedApprovalCore(f);
    const run = f.fx.gate.run;
    f.fx.gate.run = (...args) => approvalCoreRun(f, run(...args), base, mixed);
    assert.equal(await cycle(f.fx), "core");
    const red = readState(f.repo.layout.state).core.last_run!;
    assert.equal(red.verdict, "red");
    assert.equal(red.approval_evidence_retry, undefined);
    assert.match(red.search!.result, /held: native-counts approval policy .*approval #1337/);
    assert.ok(f.fx.lines.some(line => line.startsWith("culprit search over ")));
    assert.deepEqual(f.measured.map(m => m.label), ["core"], "the search preflight holds before any probe");
  });
}

// #1395: a wide culprit search yields, at its probe boundaries, to work that
// restores a stale verified, and resumes from its kept probes afterwards.
type YieldFixture = { repo: Repository; gate: FakeGate; fx: Harness; red: string; next: string;
  clock: { now: Date }; landed: Map<string, string>; rows: () => { commit: string; label: string; rank: string }[] };

/**
 * Verified and the core at `red`; the wide run red there (RED/integrity added
 * at its second commit) with its search opened and not yet probed; `next`
 * landed on main `age` ms ago (undefined: no landing record).
 */
async function yieldFixture(t: TestContext, age: number | undefined): Promise<YieldFixture> {
  const repo = repository(t), gate = fakeGate(repo);
  const clock = { now: new Date("2026-11-06T12:00:00Z") };
  const landed = new Map<string, string>();
  const first = repo.commit({ "a.txt": "first" }, "first");
  const fx = measuredInline(harness(repo, gate, { landedTimes: () => landed }), first);
  fx.now = () => clock.now;
  assert.equal(await cycle(fx), "core");
  repo.commit({ "a.txt": "one" }, "one");
  repo.commit({ "RED/integrity": "" }, "breaks integrity");
  repo.commit({ "a.txt": "three" }, "three");
  const red = repo.commit({ "a.txt": "four" }, "four");
  assert.equal(await cycle(fx), "core");
  assert.equal(verified(repo), red);
  const state = readState(repo.layout.state), redRun = join(repo.root, "red wide run");
  state.nightly = clock.now.toISOString(); // No benchmark night is due in these controls.
  state.wide.last_green = { commit: first, at: clock.now.toISOString(), verdict: "green", failed: [], run: join(repo.root, "green wide run") };
  state.wide.last_run = { commit: red, at: clock.now.toISOString(), verdict: "red", failed: ["integrity"], run: redRun };
  state.searching = { part: "wide", commit: red, run: redRun, start: red, probes: {} };
  writeState(repo.layout.state, state);
  const next = repo.commit({ "b.txt": "next" }, "next main");
  if (age !== undefined) landed.set(next, new Date(clock.now.getTime() - age).toISOString());
  const before = gate.measured.length;
  return { repo, gate, fx, red, next, clock, landed,
    rows: () => gate.measured.slice(before).map(({ commit, label, rank }) => ({ commit, label, rank })) };
}

/** Call `then` once, right after the `n`th measurement of `label` started (and, inline, finished). */
function afterMeasured(f: Pick<YieldFixture, "fx" | "gate">, label: string, n: number, then: () => void): void {
  const start = f.fx.units.start.bind(f.fx.units);
  let done = false;
  f.fx.units.start = spec => {
    const error = start(spec);
    if (!done && f.gate.measured.filter(row => row.label === label).length === n) { done = true; then(); }
    return error;
  };
}

/** Cycles until the wide search has ended, at most `limit`. */
async function untilSearchEnds(f: YieldFixture, limit = 8): Promise<string[]> {
  const did: string[] = [];
  for (let i = 0; i < limit && readState(f.repo.layout.state).searching; i++) did.push(await cycle(f.fx));
  assert.equal(readState(f.repo.layout.state).searching, undefined, `the search ends within ${limit} cycles: ${did.join(" ")}`);
  return did;
}

const HOUR_MS = 3_600_000, STALE_MS = 2 * HOUR_MS;
const probesOf = (rows: ReturnType<YieldFixture["rows"]>) => rows.filter(row => row.label === "wide-probe").map(row => row.commit);

const BENCH_START_DEADLINE = SLOT_END.getTime() - (3 * 60 + 90) * MINUTE;
type BenchmarkYieldFixture = YieldFixture & { units: StubUnits };

async function benchmarkYieldFixture(t: TestContext): Promise<BenchmarkYieldFixture> {
  const f = await yieldFixture(t, undefined);
  const units = stubUnits();
  f.fx.units = { ...units };
  measuredInline(f.fx, f.red);
  f.clock.now = new Date(BENCH_START_DEADLINE - MINUTE);
  const state = readState(f.repo.layout.state);
  state.nightly = SLOT_START.toISOString();
  state.benchmarks_due = { since: state.nightly, until: SLOT_END.toISOString() };
  writeState(f.repo.layout.state, state);
  return { ...f, units };
}

function restartWideController(f: BenchmarkYieldFixture, bench?: Bench): Harness {
  const fx = measuredInline(harness(f.repo, f.gate, { units: { ...f.units }, queue: f.fx.queue, bench, landedTimes: () => f.landed }), f.red);
  fx.now = () => f.clock.now;
  return fx;
}

async function startWideProbeAndHandoff(f: BenchmarkYieldFixture) {
  f.fx.units = { ...f.units };
  detached(f.fx, f.red);
  let handoff = false;
  f.fx.restartTarget = () => handoff ? f.next : null;
  f.fx.measurement!.wait = async () => { handoff = true; };
  assert.equal(await cycle(f.fx), "restart");
  const active = readState(f.repo.layout.state).measurement!;
  assert.equal(active.request.label, "wide-probe", "before the deadline the wide search takes the machine");
  assert.equal(f.fx.units.running(BENCH_UNIT), false);
  return active;
}

function wideYieldStatus(f: YieldFixture) {
  return fullCheckStatus(readState(f.repo.layout.state), {
    main: f.next, verified: verified(f.repo), unverified: [], landedAt: () => f.clock.now.toISOString(),
    controller: { pid: 42, alive: true }, count: null, now: f.clock.now,
  });
}

test("a live wide probe carries its deadline benchmark across the nightly slot and a controller restart", async t => {
  const control = await benchmarkYieldFixture(t);
  await untilSearchEnds(control);
  const expected = probesOf(control.rows());
  assert.ok(expected.length > 1, "the pre-deadline search completes several probes without a benchmark");
  assert.ok(control.rows().every(row => row.label === "wide-probe"));

  const f = await benchmarkYieldFixture(t);
  const active = await startWideProbeAndHandoff(f);
  const threshold = restartWideController(f);
  f.clock.now = new Date(BENCH_START_DEADLINE);
  assert.equal(await cycle(threshold), "idle");
  f.clock.now = SLOT_END;
  const rolledOver = restartWideController(f);
  assert.equal(await cycle(rolledOver), "idle");
  const pending = wideYieldStatus(f);
  assert.equal(pending.benchmarks.due?.until, SLOT_END.toISOString(),
    `the deadline night must survive the probe; last outcome: ${pending.benchmarks.last?.result ?? "none"}`);
  const benchmarkWait = `nightly benchmarks due until ${SLOT_END.toISOString()} wait for the probe boundary of the wide culprit search at ${f.red.slice(0, 12)}`;
  assert.equal(pending.benchmarks.due?.waiting, benchmarkWait);
  assert.ok(statusText(pending).includes(benchmarkWait));
  assert.ok(threshold.lines.includes(benchmarkWait));
  assert.deepEqual(readState(f.repo.layout.state).measurement, active);
  assert.ok(rolledOver.units.running(TEST_MEASUREMENT));
  assert.equal(rolledOver.units.running(BENCH_UNIT), false, "the in-flight probe keeps running alone");

  const build = rolledOver.buildBench;
  rolledOver.buildBench = commit => {
    assert.equal(rolledOver.units.running(TEST_MEASUREMENT), false, "the probe releases the gate before the benchmark build");
    return build(commit);
  };
  rolledOver.units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, f.red, rolledOver.gate));
  assert.equal(await cycle(rolledOver), "benchmarks", "the adopted probe's boundary starts the carried night");
  assert.deepEqual(probesOf(f.rows()), expected.slice(0, 1));
  const kept = readState(f.repo.layout.state).searching!.probes;
  assert.equal(Object.keys(kept).length, 1);
  assert.equal(rolledOver.units.running(TEST_MEASUREMENT), false);
  assert.equal(rolledOver.units.running(BENCH_UNIT), true);

  const measuring = restartWideController(f);
  const wideWait = `wide culprit search at ${f.red.slice(0, 12)} yielded at its probe boundary and waits for nightly benchmarks due until ${SLOT_END.toISOString()}; its probes are kept`;
  const running = wideYieldStatus(f);
  assert.equal(running.wide.waiting, wideWait);
  assert.ok(statusText(running).includes(wideWait));
  assert.ok(rolledOver.lines.includes(wideWait));
  assert.equal(running.benchmarks.due?.waiting, undefined, "measurement clears the expired probe wait from JSON");
  assert.equal(await cycle(measuring), "idle", "a restarted controller leaves wide waiting while the benchmark unit runs");
  const blocked = `benchmark measurement: ${BENCH_UNIT} blocks wide work`;
  assert.equal(readState(f.repo.layout.state).wide.waiting, blocked, "the poll records the benchmark exclusion");
  assert.deepEqual(readState(f.repo.layout.state).searching?.probes, kept);
  measureIn(measuring);
  assert.equal(await cycle(measuring), "benchmarks");
  assert.equal(readState(f.repo.layout.state).bench_publication?.outcome, "submitted");
  let resumed: ReturnType<typeof wideYieldStatus> | undefined;
  const run = measuring.gate.run;
  measuring.gate.run = (...args) => {
    if (args[2] === "wide-probe") resumed ??= wideYieldStatus(f);
    return run(...args);
  };
  await untilSearchEnds({ ...f, fx: measuring });
  assert.ok(resumed);
  assert.equal(resumed.now?.doing, "probe");
  assert.equal(resumed.benchmarks.due, null);
  assert.equal(resumed.wide.waiting, null, "the resumed probe clears the saved wait from JSON");
  assert.ok(!statusText(resumed).includes(blocked), "the active probe's text status clears the saved wait");
  assert.deepEqual(probesOf(f.rows()), expected, "the resumed search does not remeasure a kept probe");
  assert.equal(measuring.units.specs.filter(spec => spec.name === BENCH_UNIT).length, 1);
});

for (const completed of [false, true]) test(`a landed benchmark publication frees a night at rollover with an ${completed ? "ended" : "active"} wide probe`, async t => {
  const f = await benchmarkYieldFixture(t);
  const active = await startWideProbeAndHandoff(f);
  const fx = restartWideController(f);
  const state = readState(f.repo.layout.state);
  const previous = state.wide.last_green!.commit;
  const run = join(f.repo.layout.runs, "previous-benchmark"), submitted = "b".repeat(40);
  mkdirSync(run, { recursive: true });
  const record = join(run, "previous.json");
  writeFileSync(record, "{}\n");
  writeOutcome(join(run, BENCH_OUTCOME), { status: 0 }, BEFORE);
  state.bench = state.bench_publication = { commit: previous, at: new Date(+BEFORE - 3 * HOUR_MS).toISOString(), run, record,
    result: "previous benchmark submitted", outcome: "submitted", submitted, attempts: 1, base: f.red, measured: true };
  fx.queue.submit(submitted);
  writeState(f.repo.layout.state, state);

  f.clock.now = new Date(BENCH_START_DEADLINE);
  assert.equal(await cycle(fx), "idle");
  assert.equal(wideYieldStatus(f).benchmarks.due?.wideSearch, undefined, "the unsettled publication still holds the start");
  fx.queue.answers.set(submitted, answer("landed", "fixture landed before rollover"));
  f.clock.now = SLOT_END;
  const finish = () => fx.units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, f.red, fx.gate));
  if (completed) finish();
  else {
    assert.equal(await cycle(fx), "idle");
    assert.equal(wideYieldStatus(f).benchmarks.publication?.outcome, "landed");
    assert.equal(fx.units.running(BENCH_UNIT), false);
    finish();
  }
  const turn = await cycle(fx);
  const after = wideYieldStatus(f);
  assert.equal(after.benchmarks.due?.until, SLOT_END.toISOString(), "the landed publication frees the original night at rollover");
  assert.equal(turn, "benchmarks");
  assert.equal(after.benchmarks.publication?.outcome, "landed");
  assert.equal(after.benchmarks.due?.measuring?.commit, f.red);
  assert.equal(probesOf(f.rows()).length, 1, "the benchmark starts before the next wide probe");
});

test("a wide probe still active at the second rollover replaces the carried benchmark night", async t => {
  const second = new Date(SLOT_END.getFullYear(), SLOT_END.getMonth(), SLOT_END.getDate() + 1, 3);
  for (const stop of ["before", "after"] as const) {
    const f = await benchmarkYieldFixture(t);
    const active = await startWideProbeAndHandoff(f);
    const fx = restartWideController(f);
    f.clock.now = SLOT_END;
    assert.equal(await cycle(fx), "idle");
    assert.equal(wideYieldStatus(f).benchmarks.due?.until, SLOT_END.toISOString());
    f.clock.now = second;
    // The cycle's opening save still owns the old night. The next decision
    // that saves the replacement must also give it the current boundary.
    const saves = await controllerSaves(t, fx, stop === "before" ? 1 : saved => saved.benchmarks_due?.since === second.toISOString());
    const saved = saves.at(-1)!;
    assert.deepEqual(saved.measurement, active);
    assert.equal(saved.benchmarks_due?.since, (stop === "before" ? SLOT_START : second).toISOString());

    const restarted = restartWideController(f);
    assert.equal(await cycle(restarted), "idle");
    const replaced = wideYieldStatus(f);
    assert.equal(replaced.benchmarks.last?.outcome, "not-run");
    assert.ok(replaced.benchmarks.last?.result.includes(`due until ${SLOT_END.toISOString()}`));
    assert.ok(replaced.benchmarks.last?.result.includes(`slot at ${second.toISOString()} replaced the night`));
    assert.ok(statusText(replaced).includes(replaced.benchmarks.last!.result));
    assert.ok([...fx.lines, ...restarted.lines].some(line => line.includes(replaced.benchmarks.last!.result)));
    assert.equal(replaced.benchmarks.due?.since, second.toISOString());
    assert.notEqual(replaced.benchmarks.due?.until, SLOT_END.toISOString());
    assert.equal(restarted.units.running(BENCH_UNIT), false);

    restarted.units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, f.red, restarted.gate));
    assert.equal(await cycle(restarted), "benchmarks", `the benchmark gets the boundary after a stop ${stop} the replacement save`);
    assert.equal(saved.benchmarks_due?.wideSearch, f.red, "the durable night already owns the boundary at the stop");
    assert.ok(saved.benchmarks_due?.waiting?.includes(saved.benchmarks_due.until), "the same save names that night's deadline");
    assert.equal(probesOf(f.rows()).length, 1);
    assert.equal(wideYieldStatus(f).benchmarks.due?.since, second.toISOString());
    measureIn(restarted);
    assert.equal(await cycle(restarted), "benchmarks");
    await untilSearchEnds({ ...f, fx: restarted });
    assert.equal(restarted.units.specs.filter(spec => spec.name === BENCH_UNIT).length, 1, "there is only one start after the probe");
  }
});

for (const outcome of ["exits 1", "build is held"] as const) test(`a wide search resumes its kept probes when the deadline benchmark ${outcome}`, async t => {
  const control = await benchmarkYieldFixture(t);
  await untilSearchEnds(control);
  const f = await benchmarkYieldFixture(t);
  afterMeasured(f, "wide-probe", 1, () => { f.clock.now = SLOT_END; });
  assert.equal(await cycle(f.fx), "wide", "the deadline yields at the boundary");
  const yielded = readState(f.repo.layout.state), kept = yielded.searching!.probes;
  assert.equal(yielded.benchmarks_due?.waiting, undefined, "the completed probe's receipt clears its wait reason");
  assert.equal(Object.keys(kept).length, 1);
  assert.ok(f.fx.lines.some(line => line.includes("yields at its probe boundary: nightly benchmarks go first")));

  const fx = restartWideController(f, stubBench({ noRecord: true }));
  if (outcome === "exits 1") {
    assert.equal(await cycle(fx), "benchmarks", "the yielded turn survives a restart at the boundary");
    assert.deepEqual(readState(f.repo.layout.state).searching?.probes, kept);
    measureIn(fx);
    assert.equal(await cycle(fx), "benchmarks");
    assert.equal(wideYieldStatus(f).benchmarks.last?.exitStatus, 1);
  } else {
    fx.buildBench = commit => ({ commit, run: "held build", steps: { build: "HELD" }, reasons: { build: "fixture hold" }, verdict: "held" });
    assert.equal(await cycle(fx), "wide", "a held attempt lets wide resume immediately");
    assert.match(wideYieldStatus(f).benchmarks.due?.waiting ?? "", /fixture hold/);
  }
  await untilSearchEnds({ ...f, fx });
  assert.deepEqual(probesOf(f.rows()), probesOf(control.rows()), "the resumed search measures only the remaining probes");
  assert.equal(fx.units.specs.filter(spec => spec.name === BENCH_UNIT).length, outcome === "exits 1" ? 1 : 0);
});

test("a stale core due at the same wide probe boundary goes first, then the benchmark, then the next wide probe", async t => {
  const f = await benchmarkYieldFixture(t);
  f.landed.set(f.next, new Date(BENCH_START_DEADLINE - STALE_MS - 1).toISOString());
  afterMeasured(f, "wide-probe", 1, () => { f.clock.now = new Date(BENCH_START_DEADLINE); });
  assert.equal(await cycle(f.fx), "wide");
  const kept = readState(f.repo.layout.state).searching!.probes;
  assert.equal(Object.keys(kept).length, 1);
  assert.equal(await cycle(f.fx), "core");
  assert.equal(await cycle(f.fx), "benchmarks");
  assert.deepEqual(f.rows().map(row => [row.label, row.rank]), [
    ["wide-probe", "culprit-search"], ["core", "culprit-search"], ["bench-build", "full-check"],
  ]);
  assert.equal(wideYieldStatus(f).benchmarks.due?.measuring?.commit, f.next, "the benchmark uses the verified commit the core just advanced");
  assert.deepEqual(readState(f.repo.layout.state).searching?.probes, kept);
  measureIn(f.fx);
  assert.equal(await cycle(f.fx), "benchmarks");
  await untilSearchEnds(f);
  assert.equal(f.rows()[3]?.label, "wide-probe");
});

test("an overdue benchmark cannot take the ranked core's turn through a records retry", async t => {
  const f = await benchmarkYieldFixture(t);
  const active = await startWideProbeAndHandoff(f);
  const fx = restartWideController(f);
  f.landed.set(f.next, new Date(BENCH_START_DEADLINE - STALE_MS - 1).toISOString());
  const state = readState(f.repo.layout.state), unit = recordsUnitName("core");
  const run = state.core.last_green!.run, at = f.clock.now.toISOString();
  state.core.records = { run, at, commit: f.red, pin: join(f.repo.root, "pin"), submitted: null,
    result: "recording", outcome: "recording", job: { unit, at, outcome: join(run, RECORDS_OUTCOME), starts: 1 } };
  state.benchmarks_overdue = true;
  writeState(f.repo.layout.state, state);

  f.clock.now = new Date(BENCH_START_DEADLINE);
  fx.units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, f.red, fx.gate));
  assert.equal(await cycle(fx), "core");
  const after = readState(f.repo.layout.state);
  assert.equal(after.core.records?.job?.starts, 2);
  assert.equal(fx.units.running(unit), true);
  assert.deepEqual(f.rows().map(row => row.label), ["wide-probe", "core"], "the records retry leaves the ranked core the first turn");
  assert.equal(fx.units.running(BENCH_UNIT), false);
  assert.equal(await cycle(fx), "benchmarks");
  assert.equal(wideYieldStatus(f).benchmarks.due?.measuring?.commit, f.next);
  assert.deepEqual(readState(f.repo.layout.state).searching?.probes, after.searching?.probes);
});

test("a wide search yields at its next probe boundary to a stale core, then resumes at the same candidate", async t => {
  // Control: the landing stays an hour old, so the search runs through.
  const control = await yieldFixture(t, HOUR_MS);
  await untilSearchEnds(control);
  const expected = probesOf(control.rows());
  assert.ok(expected.length >= 2, `the control search takes several probes: ${expected.join(" ")}`);
  const rows = control.rows();
  assert.ok(rows.slice(0, rows.findLastIndex(row => row.label === "wide-probe")).every(row => row.label === "wide-probe"), "a fresh landing never interrupts the search");

  // The same search, but the landing passes two hours during its first probe.
  const f = await yieldFixture(t, HOUR_MS);
  afterMeasured(f, "wide-probe", 1, () => { f.clock.now = new Date(f.clock.now.getTime() + HOUR_MS + 1); });
  assert.equal(await cycle(f.fx), "wide");
  assert.deepEqual(probesOf(f.rows()), expected.slice(0, 1), "the probe that ran is not stopped, and the next one does not start");
  const kept = readState(f.repo.layout.state).searching!;
  assert.equal(Object.keys(kept.probes).length, 1, "the yielded search keeps its probe");
  assert.ok(f.fx.lines.some(line => line.startsWith(`wide culprit search at ${f.red.slice(0, 12)} yields at its probe boundary: core at ${f.next.slice(0, 12)} takes culprit-search rank: verified ${f.red.slice(0, 12)} leaves ${f.next.slice(0, 12)} unverified on main for 7200 s`)),
    f.fx.lines.join("\n"));

  assert.equal(await cycle(f.fx), "core");
  assert.deepEqual(f.rows().at(-1), { commit: f.next, label: "core", rank: "culprit-search" });
  assert.equal(verified(f.repo), f.next);
  assert.deepEqual(readState(f.repo.layout.state).searching?.probes, kept.probes);

  await untilSearchEnds(f);
  assert.deepEqual(probesOf(f.rows()), expected, "it resumes at the same candidate, measuring no probe twice");
  assert.deepEqual(f.rows().filter(row => row.label === "core").map(row => row.commit), [f.next]);
});

test("a wide search that yielded does not yield again while main advances fresh, and yields once more when stale again", async t => {
  const control = await yieldFixture(t, HOUR_MS);
  await untilSearchEnds(control);
  const expected = probesOf(control.rows());
  assert.ok(expected.length >= 3, `the control search takes at least three probes: ${expected.join(" ")}`);

  const f = await yieldFixture(t, STALE_MS + 1);
  let newer = "";
  // During the yielded core, another change lands on main.
  afterMeasured(f, "core", 3, () => {
    newer = f.repo.commit({ "c.txt": "newer" }, "newer main");
    f.landed.set(newer, f.clock.now.toISOString());
  });
  assert.equal(await cycle(f.fx), "core", "a yield already due at the search's entry runs the core before any probe");
  assert.deepEqual(f.rows(), [{ commit: f.next, label: "core", rank: "culprit-search" }]);
  assert.equal(verified(f.repo), f.next);
  assert.ok(newer);

  // The green core reset the staleness: the newer landing is fresh, so the search goes on.
  assert.equal(await cycle(f.fx), "wide");
  // The resumed search pins its first probe at the current main, then takes the control's path.
  assert.deepEqual(probesOf(f.rows()), [newer, ...expected.slice(1)], "the search ran through to its end without yielding again");
  assert.deepEqual(f.rows().filter(row => row.label === "core").map(row => row.commit), [f.next]);
  assert.equal(await cycle(f.fx), "core");
  assert.deepEqual(f.rows().at(-1), { commit: newer, label: "core", rank: "full-check" });

  // Again, with the newer landing passing two hours during the search's second probe.
  const g = await yieldFixture(t, STALE_MS + 1);
  let later = "";
  afterMeasured(g, "core", 3, () => {
    later = g.repo.commit({ "c.txt": "later" }, "later main");
    g.landed.set(later, g.clock.now.toISOString());
  });
  afterMeasured(g, "wide-probe", 2, () => { g.clock.now = new Date(g.clock.now.getTime() + STALE_MS + 1); });
  assert.equal(await cycle(g.fx), "core");
  assert.equal(await cycle(g.fx), "wide");
  assert.deepEqual(probesOf(g.rows()), [later, ...expected.slice(1, 2)]);
  assert.equal(await cycle(g.fx), "core");
  assert.deepEqual(g.rows().at(-1), { commit: later, label: "core", rank: "culprit-search" });
  await untilSearchEnds(g);
  assert.deepEqual(probesOf(g.rows()), [later, ...expected.slice(1)], "after each yield it resumes where it stopped");
  assert.deepEqual(g.rows().filter(row => row.label === "core").map(row => row.commit), [g.next, later], "one core per stale spell");
});

test("a wide search yields exactly when the owed core takes the stale-verified rank", async t => {
  for (const [name, age] of [["no landing record", undefined], ["one hour", HOUR_MS], ["exactly two hours", STALE_MS], ["two hours and a millisecond", STALE_MS + 1], ["three hours", 3 * HOUR_MS]] as const) {
    // The rank the same core gets with no search open.
    const alone = await yieldFixture(t, age);
    const state = readState(alone.repo.layout.state);
    delete state.searching;
    state.wide.last_run = state.wide.last_green;
    writeState(alone.repo.layout.state, state);
    const f = await yieldFixture(t, age);
    for (const arm of [alone, f]) {
      const tip = arm.repo.commit({ "c.txt": "more work" }, "fresh tip");
      arm.landed.set(tip, arm.clock.now.toISOString());
    }
    assert.equal(await cycle(alone.fx), "core");
    const rank = alone.rows()[0]?.rank;
    assert.ok(rank);

    const did = await cycle(f.fx);
    const yielded = f.rows()[0]?.label === "core";
    assert.equal(yielded, rank === "culprit-search", `${name}, ${did}: ${JSON.stringify(f.rows())}`);
    assert.equal(yielded, age !== undefined && age > STALE_MS);
    if (yielded) assert.equal(f.rows()[0]!.rank, "culprit-search");
    else assert.equal(f.rows()[0]?.label, "wide-probe");
  }
});

function holdCoreSearch(f: YieldFixture, age: number): void {
  const state = readState(f.repo.layout.state);
  state.core.last_run = { commit: f.next, at: f.clock.now.toISOString(), verdict: "red", failed: ["tests"], run: join(f.repo.root, "red core run"),
    search: { result: "held control", at: new Date(f.clock.now.getTime() - age).toISOString() } };
  writeState(f.repo.layout.state, state);
}

test("a held core culprit search due for retry displaces a wide search, which resumes with its probes", async t => {
  const control = await yieldFixture(t, undefined);
  await untilSearchEnds(control);
  const expected = probesOf(control.rows());

  const f = await yieldFixture(t, undefined);
  holdCoreSearch(f, 20 * 60_000);
  afterMeasured(f, "wide-probe", 1, () => { f.clock.now = new Date(f.clock.now.getTime() + 15 * 60_000); });
  assert.equal(await cycle(f.fx), "wide");
  assert.deepEqual(probesOf(f.rows()), expected.slice(0, 1));
  assert.ok(f.fx.lines.some(line => line.includes(`yields at its probe boundary: the held core culprit search at ${f.next.slice(0, 12)} is due for its retry (held control)`)), f.fx.lines.join("\n"));
  const kept = readState(f.repo.layout.state).searching!;
  const keptRun = Object.values(kept.probes)[0]!.run;
  let retained = false;
  afterMeasured(f, "core-probe", 1, () => {
    const during = readState(f.repo.layout.state);
    assert.equal(during.searching?.displaced?.commit, f.red);
    retained = stateNames(during, keptRun);
  });

  // The core search runs; it finds no culprit (its tests pass at main) and ends.
  assert.equal(await cycle(f.fx), "core");
  assert.ok(retained, "the displaced search's probe runs are retained");
  const coreProbes = f.rows().filter(row => row.label === "core-probe");
  assert.ok(coreProbes.length >= 1, JSON.stringify(f.rows()));
  assert.ok(f.fx.lines.some(line => line.startsWith(`core culprit search at ${f.next.slice(0, 12)} displaces the wide culprit search at ${f.red.slice(0, 12)}`)));
  assert.ok(f.fx.lines.some(line => line === `the wide culprit search at ${f.red.slice(0, 12)} resumes with its 1 kept probe(s)`));
  const restored = readState(f.repo.layout.state);
  assert.equal(restored.searching?.part, "wide");
  assert.equal(restored.searching?.displaced, undefined);
  assert.deepEqual(restored.searching?.probes, kept.probes);
  assert.ok(restored.core.last_run?.search && !restored.core.last_run.search.result.startsWith("held"));

  await untilSearchEnds(f);
  assert.deepEqual(probesOf(f.rows()), expected, "the wide search resumes where it stopped");
});

test("a wide search yields to stale main before retrying an older held core search", async t => {
  const f = await yieldFixture(t, HOUR_MS);
  holdCoreSearch(f, 20 * 60_000);
  const main = f.repo.commit({ "c.txt": "newer" }, "main advances beyond the held core");
  f.landed.set(main, f.clock.now.toISOString());
  afterMeasured(f, "wide-probe", 1, () => { f.clock.now = new Date(f.clock.now.getTime() + HOUR_MS + 1); });

  assert.equal(await cycle(f.fx), "wide");
  assert.equal(probesOf(f.rows()).length, 1, "both core choices become due during the probe");
  assert.equal(await cycle(f.fx), "core");
  assert.deepEqual(f.rows().slice(1), [{ commit: main, label: "core", rank: "culprit-search" }]);
  assert.equal(verified(f.repo), main);
});

test("a core probe hold settles the core search once and preserves the restored wide search", async t => {
  const f = await yieldFixture(t, undefined);
  holdCoreSearch(f, 20 * 60_000);
  afterMeasured(f, "wide-probe", 1, () => { f.clock.now = new Date(f.clock.now.getTime() + 15 * 60_000); });
  assert.equal(await cycle(f.fx), "wide");
  const wide = readState(f.repo.layout.state).searching;
  assert.ok(wide?.part === "wide", "the wide search pauses for the due core retry");
  const kept = wide.probes;
  assert.equal(Object.keys(kept).length, 1);
  const run = f.fx.gate.run;
  let heldRun: string | undefined;
  f.fx.gate.run = (...args) => {
    const result = run(...args);
    if (args[2] !== "core-probe") return result;
    heldRun = result.run;
    return { ...result, verdict: "held", reason: "fixture core probe hold" };
  };
  assert.equal(await cycle(f.fx), "core");
  assert.ok(heldRun);
  const saved = readState(f.repo.layout.state);
  assert.equal(saved.core.last_run?.search?.result, "held: fixture core probe hold");
  assert.equal(saved.searching?.part, "wide", "settling the core again must leave the restored search open");
  assert.deepEqual(saved.core.last_run?.search?.probe_runs, [heldRun]);
  assert.deepEqual(saved.searching?.probes, kept);
  await untilSearchEnds(f);
});

test("a stale core confirmation at the last measured main takes its turn before wide", async t => {
  const f = await yieldFixture(t, STALE_MS + 1);
  const state = readState(f.repo.layout.state);
  state.core.last_run = { commit: f.next, at: f.clock.now.toISOString(), verdict: "red", failed: ["tests"],
    run: join(f.repo.root, "red core run"), search: { result: "flaky", at: f.clock.now.toISOString() } };
  state.core.confirmation = { commit: f.next, reason: "flaky" };
  writeState(f.repo.layout.state, state);

  assert.equal(await cycle(f.fx), "core");
  assert.deepEqual(f.rows(), [{ commit: f.next, label: "core", rank: "culprit-search" }]);
  assert.equal(verified(f.repo), f.next);
  assert.equal(readState(f.repo.layout.state).core.confirmation, undefined);
  await untilSearchEnds(f);
});

test("a core culprit search displaces wide and never yields to a stale core", async t => {
  for (const old of [false, true]) {
    const f = await yieldFixture(t, STALE_MS + 1);
    const broken = f.repo.commit({ "RED/tests": "" }, "breaks tests");
    afterMeasured(f, "core", 3, () => { f.repo.commit({ "c.txt": "newer" }, "newer main"); });
    assert.equal(await cycle(f.fx), "core");
    const after = readState(f.repo.layout.state);
    assert.equal(after.core.last_run?.verdict, "red");
    assert.deepEqual(f.rows()[0], { commit: broken, label: "core", rank: "culprit-search" });
    const probes = f.rows().slice(1);
    assert.ok(probes.length > 0 && probes.every(row => row.label === "core-probe"), JSON.stringify(f.rows()));
    assert.equal(after.searching?.part, "wide", "the displaced wide search is restored when the core search ends");
    assert.equal(after.searching?.commit, f.red);
    if (!old) continue;
    // An older controller ignores `displaced`: its core search ends with no search open, and the wide red unsearched.
    delete after.searching;
    writeState(f.repo.layout.state, after);
    assert.equal(after.wide.last_run?.search, undefined);
    // Main is fixed forward; the core goes green, verified advances, and the wide run comes due again.
    f.repo.commit({ "RED/tests": null }, "fix tests");
    f.fx.memoryWaiter = () => null;
    f.fx.queue.busy = () => null;
    f.clock.now = new Date(f.clock.now.getTime() + 5 * HOUR_MS); // past the minimum gap since the last wide run
    for (let i = 0; i < 6 && !f.rows().some(row => row.label === "wide"); i++) await cycle(f.fx);
    assert.ok(f.rows().some(row => row.label === "wide"), JSON.stringify(f.rows()));
    const state = readState(f.repo.layout.state);
    assert.equal(state.wide.last_run?.verdict, "red");
    assert.notEqual(state.wide.last_run?.commit, f.red);
    assert.ok(state.searching?.part === "wide" || state.wide.last_run?.search, "the next wide red starts a new search");
  }
});

test("with wide work off the core runs past a wide search that holds the next turn, the search is kept, and no wide run starts", async t => {
  for (const wideOff of [true, false]) {
    const f = await yieldFixture(t, STALE_MS + 1);
    const state = readState(f.repo.layout.state);
    const search = state.searching;
    assert.ok(search?.part === "wide");
    search.probeNext = true;
    writeState(f.repo.layout.state, state);
    f.fx.memoryWaiter = () => null;
    f.fx.queue.busy = () => null;
    if (wideOff) f.fx.schedule = { ...f.fx.schedule, cadence: { ...f.fx.schedule.cadence, wideOff } };

    if (!wideOff) {
      await cycle(f.fx);
      assert.equal(f.rows()[0]?.label, "wide-probe", "the control: the search takes its turn first");
      continue;
    }
    assert.equal(await cycle(f.fx), "core");
    assert.equal(verified(f.repo), f.next);
    f.clock.now = new Date(f.clock.now.getTime() + 48 * HOUR_MS); // past the wide gap and two nightly slots
    for (let i = 0; i < 4; i++) await cycle(f.fx);
    assert.deepEqual(f.rows().filter(row => row.label.startsWith("wide")), []);
    const after = readState(f.repo.layout.state);
    assert.deepEqual(after.searching, search, "the search is kept with its probes and its turn");
    assert.equal(after.wide.waiting, "off under this cadence");
  }
});

test("a restarted wide search gets one probe per turn even when each core leaves stale main", async t => {
  const f = await yieldFixture(t, STALE_MS + 1);
  const landDuringCore = () => {
    const next = f.repo.commit({ "c.txt": f.clock.now.toISOString() }, "main advances during core");
    f.landed.set(next, f.clock.now.toISOString());
    f.clock.now = new Date(f.clock.now.getTime() + STALE_MS + 1);
  };
  afterMeasured(f, "core", 3, landDuringCore);
  await controllerSaves(t, f.fx, (saved, previous) => !!previous?.measurement && !saved.measurement);
  const pending = readState(f.repo.layout.state).searching;
  assert.equal(pending?.part === "wide" && pending.probeNext, true);
  assert.equal(verified(f.repo), f.next);
  const firstAdvanced = f.repo.git.commit("refs/heads/main")!;
  f.fx = measuredInline(harness(f.repo, f.gate, { landedTimes: () => f.landed }), firstAdvanced);
  f.fx.now = () => f.clock.now;
  afterMeasured(f, "core", 4, landDuringCore);

  assert.equal(await cycle(f.fx), "wide");
  assert.deepEqual(probesOf(f.rows()), [firstAdvanced], "the restarted controller allows exactly one probe");
  let saved = readState(f.repo.layout.state).searching!;
  assert.equal(Object.keys(saved.probes).length, 1);
  assert.equal(saved.part === "wide" && saved.probeNext, undefined);
  assert.equal(await cycle(f.fx), "core");
  assert.deepEqual(f.rows().at(-1), { commit: firstAdvanced, label: "core", rank: "culprit-search" });
  assert.equal(await cycle(f.fx), "wide");
  assert.equal(probesOf(f.rows()).length, 2, "another stale core still leaves time for the next probe");
  saved = readState(f.repo.layout.state).searching!;
  assert.equal(Object.keys(saved.probes).length, 2, "replay retained the probe taken before main advanced");
});

test("a stale core runs beside the deadline benchmark that blocks a reserved wide probe", async t => {
  const f = await yieldFixture(t, STALE_MS + 1);
  const red = f.repo.commit({ "RED/tests": "" }, "red core");
  const state = readState(f.repo.layout.state);
  state.benchmarks_due = { since: f.clock.now.toISOString(), until: new Date(f.clock.now.getTime() + HOUR_MS).toISOString() };
  writeState(f.repo.layout.state, state);

  const fx = detached(harness(f.repo, f.gate, { landedTimes: () => f.landed }), f.red);
  fx.now = () => f.clock.now;
  const build = fx.buildBench;
  fx.buildBench = commit => {
    assert.equal(readState(f.repo.layout.state).measurement?.request.label, "core-probe");
    assert.ok(fx.units.running(TEST_MEASUREMENT), "the deadline build starts beside a core probe");
    return build(commit);
  };
  let main = "";
  fx.measurement!.wait = async () => {
    const active = readState(f.repo.layout.state).measurement!;
    fx.units.finish(TEST_MEASUREMENT, () => runMeasurementJob(active, f.red, fx.gate));
    if (active.request.label === "core" && active.request.commit === red) {
      main = f.repo.commit({ "RED/tests": null }, "main fixes the core forward");
      f.landed.set(main, f.clock.now.toISOString());
    }
  };

  assert.equal(await cycle(fx), "core");
  assert.ok(main);
  assert.ok(fx.units.running(BENCH_UNIT));
  const reserved = readState(f.repo.layout.state).searching;
  assert.ok(reserved?.part === "wide" && reserved.probeNext, "the red core has returned the wide search's turn");
  assert.equal(await cycle(fx), "core", "the reserved probe waits while core runs beside the benchmark");
  assert.deepEqual(f.rows().at(-1), { commit: main, label: "core", rank: "culprit-search" });
  assert.equal(verified(f.repo), main);
  assert.ok(fx.units.running(BENCH_UNIT));
  assert.deepEqual(readState(f.repo.layout.state).searching, reserved);
  assert.deepEqual(probesOf(f.rows()), []);
});

test("a failed wide probe turn leaves the next stale core free to run", async t => {
  for (const verdict of ["held", "interrupted"] as const) {
    const f = await yieldFixture(t, STALE_MS + 1);
    afterMeasured(f, "core", 3, () => {
      const tip = f.repo.commit({ "c.txt": "more work" }, "main advances during core");
      f.landed.set(tip, f.clock.now.toISOString());
      f.clock.now = new Date(f.clock.now.getTime() + STALE_MS + 1);
    });
    assert.equal(await cycle(f.fx), "core");
    const run = f.fx.gate.run;
    f.fx.gate.run = (...args) => {
      const result = run(...args);
      return args[2] === "wide-probe" ? { ...result, verdict, reason: `fixture ${verdict}` } : result;
    };
    assert.equal(await cycle(f.fx), "wide");
    assert.equal(probesOf(f.rows()).length, 1);
    assert.equal(await cycle(f.fx), "core");
    assert.equal(probesOf(f.rows()).length, 1, verdict);
  }
});

/** The 12-05 shape: P breaks ts-from-java, Q fixes it, T breaks java-from-ts, then a harmless tip. */
async function twoInteropFailures(t: TestContext) {
  const repo = repository(t);
  const gate = fakeGate(repo, { all: ["build", "tests", "interop"] });
  const fx = harness(repo, gate, { now: new Date(2026, 11, 5, 2, 0) });
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  const p = repo.commit({ "RED/interop": "", "LOG/interop": interopLog({ "ts-from-java": "failed" }), "p.txt": "p\n" }, "P: breaks ts-from-java\n\nPart of #885");
  repo.commit({ "RED/interop": null, "LOG/interop": null }, "Q: fixes it forward");
  const tCommit = repo.commit({ "RED/interop": "", "LOG/interop": interopLog({ "java-from-ts": "failed" }), "t.txt": "t\n" }, "T: breaks java-from-ts\n\nPart of #1389");
  const tip = repo.commit({ "c.txt": "c\n" }, "c: harmless");
  return { repo, gate, fx, p, tCommit, tip };
}

for (const proofMode of ["disjoint", "shared", "no cached probe", "swept log"] as const) {
  test(`a standing interop culprit recorded without its identity is judged again on its own red probe, through the controller (#1413, ${proofMode})`, async t => {
    const { repo, fx, p, tCommit, tip } = await twoInteropFailures(t);
    // The record main's reader left: P named for the red at the tip, with no identity.
    const runAt = (name: string, project: string) => {
      const run = join(repo.layout.runs, name);
      mkdirSync(run, { recursive: true });
      writeFileSync(join(run, "interop.log"), interopLog({ [project]: "failed" }));
      return run;
    };
    const seeded = readState(repo.layout.state);
    const standing = { commit: p, part: "core" as const, steps: ["interop"], run: runAt("seed-red", "java-from-ts"),
      found_at: new Date(2026, 11, 5).toISOString(), revert: null, reason: `the revert of ${p.slice(0, 12)} does not apply`, found_on: tip };
    seeded.culprits.push(standing);
    const proof = runAt("seed-proof", proofMode === "shared" ? "java-from-ts" : "ts-from-java");
    if (proofMode === "swept log") rmSync(join(proof, "interop.log"));
    if (proofMode !== "no cached probe") seeded.probes.push({ key: probeKey(p, []), step: "interop", verdict: "red", run: proof, at: new Date(2026, 11, 5).toISOString() });
    writeState(repo.layout.state, seeded);
    const queued = fx.submitted.length, tasks = seeded.tasks.length;
    await cycle(fx);
    const state = readState(repo.layout.state);
    const told = fx.lines.filter(line => line.startsWith("TASK for an issue:") && line.includes(`${p.slice(0, 12)} is no culprit`));
    assert.deepEqual(fx.withdrawn, [], "a re-judge withdraws nothing");
    assert.ok(!fx.told.some(issue => issue.n === 885), "nor tells the culprit's issue anything");
    if (proofMode === "disjoint") {
      assert.equal(told.length, 1, fx.lines.join("\n"));
      assert.match(told[0]!, /#885 was reopened when it was found/);
      assert.ok(state.tasks.some(task => task.line === told[0]!.slice("TASK for an issue: ".length)), "the task line is in state");
      assert.deepEqual(state.culprits.map(c => c.commit), [tCommit], "the aimed search then names the commit that broke the tip's project");
      assert.deepEqual(fx.submitted.slice(queued).map(entry => repo.git.subject(entry.commit)), [`Revert "T: breaks java-from-ts"`],
        "the only queued revert is the search's own, of T");
      return;
    }
    assert.deepEqual(told, []);
    assert.equal(fx.submitted.length, queued, "nothing is queued: the step is awaited");
    assert.equal(state.tasks.length, tasks, "and no task line is written");
    assert.ok(fx.lines.some(line => line.includes(`awaiting the fix forward of ${p.slice(0, 12)} on interop`)), fx.lines.join("\n"));
    assert.deepEqual(state.culprits, [proofMode === "shared" ? { ...standing, failures: { interop: [JSON.stringify(["failed", "java-from-ts"])] } } : standing],
      proofMode === "shared" ? "a shared project completes the record" : "unavailable proof leaves the record as it was");
  });
}

test("a controller stopped as it withdraws a standing culprit keeps the clearance and its task line together", async t => {
  const { repo, fx, p, tip } = await twoInteropFailures(t);
  const runAt = (name: string, project: string) => {
    const run = join(repo.layout.runs, name);
    mkdirSync(run, { recursive: true });
    writeFileSync(join(run, "interop.log"), interopLog({ [project]: "failed" }));
    return run;
  };
  const seeded = readState(repo.layout.state);
  seeded.culprits.push({ commit: p, part: "core", steps: ["interop"], run: runAt("seed-red", "java-from-ts"),
    found_at: new Date(2026, 11, 5).toISOString(), revert: null, found_on: tip });
  seeded.probes.push({ key: probeKey(p, []), step: "interop", verdict: "red", run: runAt("seed-proof", "ts-from-java"), at: new Date(2026, 11, 5).toISOString() });
  writeState(repo.layout.state, seeded);
  // The state on disk at every step the controller logs: the first that drops the culprit must carry its task.
  const writes: State[] = [];
  const log = fx.log;
  fx.log = line => { log(line); writes.push(readState(repo.layout.state)); };
  await cycle(fx);
  const cleared = writes.find(state => !state.culprits.some(c => c.commit === p));
  assert.ok(cleared, `${writes.length} state snapshot(s) observed`);
  assert.ok(cleared.tasks.some(task => task.line.includes(`${p.slice(0, 12)} is no culprit`) && task.line.includes("#885")),
    "the write that clears the culprit also holds the task line naming its reopened issue");
});

test("a search interrupted before #1413 replays its saved interop receipt with the identity its run holds", async t => {
  const { repo, gate, tCommit, tip } = await twoInteropFailures(t);
  const measured = gate.run(tip, ["build", "tests", "interop"], "core");
  const state = readState(repo.layout.state), at = new Date(2026, 11, 5, 3).toISOString();
  state.core.last_run = { commit: tip, run: measured.run, at, verdict: "red", failed: ["interop"] };
  // A legacy receipt: the first probe at the pin, saved with no failure identity.
  const slot = `${JSON.stringify([tip, [], ["interop"], true, null])}:1`;
  state.searching = { part: "core", commit: tip, run: measured.run, start: tip,
    probes: { [slot]: { base: tip, reverts: [], steps: ["interop"], verdict: "red", failed: ["interop"], run: measured.run } } };
  writeState(repo.layout.state, state);
  const main = repo.commit({ "landing.txt": "unrelated\n" }, "new main");
  gate.measured.length = 0;
  const fx = measuredInline(harness(repo, gate, { now: new Date(2026, 11, 5, 4), reachEach: (_base, _tip, commits) =>
    commits.map(commit => commit === main ? { catalogue: ["interop"], reached: [] } : null) }), main);
  assert.equal(await cycle(fx), "core");
  const finished = readState(repo.layout.state);
  assert.ok(!fx.lines.some(line => line.includes("no failure identity for interop")), fx.lines.join("\n"));
  assert.deepEqual(gate.measured.filter(m => m.label === "core-probe" && (m.commit === main || m.commit === tip)), [],
    "the receipt answers the pin's first probe; nothing measures main or the tip again");
  // The search proves T at its pin and builds the revert on the unrelated landing.
  const probed = gate.measured.filter(m => m.label === "core-probe").map(m => m.commit);
  assert.ok(probed.includes(tCommit) && probed.includes(repo.git.run(["rev-parse", `${tCommit}^`])), fx.lines.join("\n"));
  assert.deepEqual(finished.culprits.map(c => c.commit), [tCommit]);
  assert.equal(repo.git.commit(`${fx.submitted[0]!.commit}^`), main);
});

test("a probe whose interop run skipped the target project proves nothing about it, through the controller", async t => {
  const repo = repository(t);
  const gate = fakeGate(repo, { all: ["build", "tests", "interop"] });
  const fx = harness(repo, gate, { now: new Date(2026, 11, 5, 2, 0) });
  repo.commit({ "src.txt": "base\n" }, "good");
  await cycle(fx);
  // As wide-probe-6e80ebef5c63-20261205T155918Z: red on ts-from-java, winui-hello skipped.
  const a = repo.commit({ "RED/interop": "", "LOG/interop": interopLog({ "ts-from-java": "failed", "winui-hello": "skipped" }) }, "A");
  // As wide-fd85afd3229b-20261203T200715Z: winui-hello FAILED.
  const b = repo.commit({ "LOG/interop": interopLog({ "ts-from-java": "ok", "winui-hello": "failed" }) }, "B");
  await cycle(fx);
  const state = readState(repo.layout.state);
  assert.deepEqual(state.culprits, [], "the child is not proved by a parent that never ran winui-hello");
  assert.deepEqual(fx.submitted, []);
  assert.ok(fx.lines.some(line => line.startsWith("TASK for an issue:") && line.includes(`One of ${a.slice(0, 12)}, ${b.slice(0, 12)} turned interop red`)), fx.lines.join("\n"));
});

test("the controller's gate and benchmark build supervisors each reclaim with the capability the controller names", () => {
  const paths = fullCheckLayout("/home/u/.cache"), seen: [string, string | null | undefined][] = [];
  const named = (diskReclaim: string | null) => {
    seen.length = 0;
    const gates = controllerGates(paths, "/controller", () => {}, diskReclaim, (gatePaths, _controller, _log, options) => {
      seen.push([gatePaths.tree, options?.diskReclaim]);
      return {} as ReturnType<typeof import("./measure.ts").pinnedGate>;
    });
    assert.ok(gates.gate && gates.buildBench);
    return [...seen];
  };
  // The capability reaches the benchmark build's supervisor too, not only the measurement unit's.
  assert.deepEqual(named(MACHINE_DISK_RECLAIM), [[paths.tree, MACHINE_DISK_RECLAIM], [paths.bench, MACHINE_DISK_RECLAIM]]);
  assert.deepEqual(named(null), [[paths.tree, null], [paths.bench, null]]);
});

test("under the sprint cadence a newer main waits six hours for its core, a red's confirmation and the core after it do not", async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["tests"], wide: [] });
  const fx = harness(repo, gate, { schedule: { nightly: "03:00", cadence: SPRINT_CADENCE } });
  let now = new Date(2026, 10, 6, 12, 0);
  fx.now = () => now;
  const cores = () => gate.measured.filter(p => p.label === "core").map(p => p.commit);
  const first = repo.commit({ "src.txt": "good" }, "good");
  await cycle(fx);
  assert.deepEqual(cores(), [first]);

  const second = repo.commit({ "src.txt": "second" }, "second main commit");
  now = new Date(2026, 10, 6, 17, 59);
  await cycle(fx);
  assert.deepEqual(cores(), [first], "no core on the second main commit before six hours");
  const until = new Date(2026, 10, 6, 18, 0).toISOString();
  const waits = fx.lines.filter(line => line.startsWith("core on newer main waits for the cadence"));
  assert.equal(waits.length, 1);
  assert.ok(waits[0]!.includes(until), waits.join("\n"));
  assert.ok(readState(repo.layout.state).core.waiting?.includes(until));
  await cycle(fx);
  assert.equal(fx.lines.filter(line => line.startsWith("core on newer main waits for the cadence")).length, 1, "the wait is logged once");

  now = new Date(2026, 10, 6, 18, 0);
  await cycle(fx);
  assert.deepEqual(cores(), [first, second]);
  assert.equal(readState(repo.layout.state).core.waiting, undefined, "the wait ends with the core");

  // A red core at the next start: its search finds it flaky, so a confirmation is owed at once.
  const red = repo.commit({ "RED/tests": "broken" }, "tests go red");
  const run = gate.run.bind(gate);
  gate.run = (commit, steps, label, ...rest) => {
    const observed = run(commit, steps, label, ...rest);
    return commit === red && label === "core-probe" ? { commit, run: observed.run, verdict: "green", steps: { tests: "PASS" }, reasons: {} } : observed;
  };
  now = new Date(2026, 10, 7, 0, 0);
  await cycle(fx);
  assert.deepEqual(cores(), [first, second, red]);
  assert.deepEqual(readState(repo.layout.state).core.confirmation, { commit: red, reason: "flaky" });
  now = new Date(2026, 10, 7, 0, 10);
  await cycle(fx);
  assert.deepEqual(cores(), [first, second, red, red], "the confirmation runs ten minutes after the red core started");

  // The core on the fix forward after a red is not delayed either.
  const fixed = repo.commit({ "RED/tests": null }, "fix tests forward");
  now = new Date(2026, 10, 7, 0, 20);
  await cycle(fx);
  assert.deepEqual(cores(), [first, second, red, red, fixed]);
});

test("a core measured in parts is taken before a newer main, at once and once, and moves verified", async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["tests"], wide: [] });
  const fx = harness(repo, gate, { schedule: { nightly: "03:00", cadence: SPRINT_CADENCE } });
  let now = new Date(2026, 10, 6, 12, 0);
  fx.now = () => now;
  const cores = () => gate.measured.filter(p => p.label === "core").map(p => p.commit);
  const receipt = (commit: string) => { const file = partsReceipt(repo.layout, commit); mkdirSync(dirname(file), { recursive: true }); writeFileSync(file, "{}"); return file; };
  const first = repo.commit({ "src.txt": "good" }, "good");
  await cycle(fx);
  const inParts = repo.commit({ "src.txt": "second" }, "measured in parts");
  repo.commit({ "src.txt": "third" }, "newer main");
  now = new Date(2026, 10, 6, 13, 0);
  await cycle(fx);
  assert.deepEqual(cores(), [first], "without a receipt the newer main waits for the cadence");

  // A receipt whose commit is not one of main's moves nothing.
  const stray = receipt("d".repeat(40));
  await cycle(fx);
  assert.deepEqual(cores(), [first]);
  assert.equal(repo.git.commit("refs/heads/verified"), first);
  rmSync(stray);

  const file = receipt(inParts);
  await cycle(fx);
  assert.deepEqual(cores(), [first, inParts]);
  assert.equal(repo.git.commit("refs/heads/verified"), inParts);
  assert.equal(existsSync(file), false, "a finished core has used the receipt up");
  await cycle(fx);
  assert.deepEqual(cores(), [first, inParts], "the newer main waits for the cadence again");
});

test("a red core measured in parts moves nothing and is not taken again", async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["tests"], wide: [] });
  const fx = harness(repo, gate);
  const first = repo.commit({ "src.txt": "good" }, "good");
  await cycle(fx);
  const red = repo.commit({ "RED/tests": "broken" }, "tests go red");
  const fixed = repo.commit({ "RED/tests": null }, "fix tests forward");
  const file = partsReceipt(repo.layout, red);
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, "{}");
  await cycle(fx);
  assert.equal(repo.git.commit("refs/heads/verified"), first);
  assert.equal(existsSync(file), false);
  for (let i = 0; i < 3; i++) await cycle(fx);
  assert.deepEqual(gate.measured.filter(p => p.label === "core").map(p => p.commit), [first, red, fixed]);
  assert.equal(repo.git.commit("refs/heads/verified"), fixed);
});

test("under the sprint cadence the core before the nightly benchmarks starts in their lead window", async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["tests"], wide: [] });
  const fx = harness(repo, gate, { schedule: { nightly: "03:00", cadence: SPRINT_CADENCE } });
  let now = new Date(2026, 10, 6, 22, 0);
  fx.now = () => now;
  const cores = () => gate.measured.filter(p => p.label === "core").map(p => p.commit);
  const first = repo.commit({ "src.txt": "good" }, "good");
  await cycle(fx);
  const second = repo.commit({ "src.txt": "second" }, "second main commit");
  now = new Date(2026, 10, 7, 0, 59);
  await cycle(fx);
  assert.deepEqual(cores(), [first]);
  assert.ok(readState(repo.layout.state).core.waiting?.includes(new Date(2026, 10, 7, 1, 0).toISOString()));
  now = new Date(2026, 10, 7, 1, 0);
  await cycle(fx);
  assert.deepEqual(cores(), [first, second], "two hours before the slot, three hours after the last core");
});

test("under the sprint cadence the stale-verified rank comes only beyond six hours", async t => {
  for (const offset of [-1, 1]) {
    const repo = repository(t), gate = fakeGate(repo);
    const first = commitAt(repo, "2026-01-01T00:00:00Z", "old verified");
    repo.git.run(["update-ref", "refs/heads/verified", first]);
    const oldest = commitAt(repo, "2026-11-06T10:00:00Z", "oldest unverified");
    const candidate = commitAt(repo, "2026-11-06T11:00:00Z", "newer candidate");
    const fx = harness(repo, gate, { now: new Date(Date.parse("2026-11-06T16:00:00Z") + offset), schedule: { nightly: "03:00", cadence: SPRINT_CADENCE },
      landedTimes: () => new Map([[oldest, "2026-11-06T10:00:00Z"], [candidate, "2026-11-06T11:00:00Z"]]) });
    assert.equal(await cycle(fx), "core");
    assert.equal(gate.measured.at(-1)!.rank, offset > 0 ? "culprit-search" : "full-check", `boundary offset ${offset} ms`);
    if (offset > 0) assert.ok(fx.lines.some(line => /beyond 21600 s/.test(line)));
  }
});

test("the shipped schedule uses the sprint cadence", () => {
  assert.deepEqual(parseOptions([]).schedule.cadence, CADENCE);
  assert.deepEqual(CADENCE, SPRINT_CADENCE);
});

const TOOLING_TESTS = { "tooling/a.test.ts": "a", "tooling/b.test.ts": "b", "tooling/c.test.ts": "c" };

test("a core runs the tooling files its range reaches, none leaves the step out, and the daily mark runs every file", async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["build", "tooling"], wide: [] });
  let reach: string[] | "all" = "all", now = new Date(2026, 10, 6, 12, 0);
  const asked: string[][] = [];
  const fx = harness(repo, gate, { toolingReach: (base, tip) => { asked.push([base, tip]); return reach; } });
  fx.now = () => now;
  const last = () => gate.measured.filter(p => p.label === "core").at(-1)!;
  const first = repo.commit({ ...TOOLING_TESTS, "src.txt": "good" }, "good");
  await cycle(fx);
  assert.deepEqual([last().steps, last().tooling], [["build", "tooling"], undefined]);
  assert.deepEqual(asked, [], "the first core runs every file without asking");
  let state = readState(repo.layout.state);
  assert.equal(state.core.tooling_complete?.commit, first);
  assert.equal(state.core.last_green?.tooling?.mode, "complete");

  reach = ["tooling/a.test.ts"];
  const compiler = repo.commit({ "compiler/x.rs": "x" }, "compiler change");
  now = new Date(2026, 10, 6, 13, 0);
  await cycle(fx);
  assert.deepEqual([last().commit, last().steps, last().tooling], [compiler, ["build", "tooling"], ["tooling/a.test.ts"]]);
  assert.deepEqual(asked.at(-1), [first, compiler]);
  state = readState(repo.layout.state);
  assert.deepEqual(state.core.last_green?.tooling, { mode: "reached", base: first, ran: 1, left_out: 2, complete: first });
  assert.equal(state.core.tooling_complete?.commit, first, "a reached-only green keeps the last complete one");
  assert.equal(verified(repo), compiler, "verified advances on a reached-only run");
  assert.ok(fx.lines.includes(`core tooling: 1 file(s) reached since ${first.slice(0, 12)}, 2 left out; every file last green at ${first.slice(0, 12)}`), fx.lines.join("\n"));

  reach = [];
  const other = repo.commit({ "compiler/y.rs": "y" }, "another compiler change");
  now = new Date(2026, 10, 6, 14, 0);
  await cycle(fx);
  assert.deepEqual([last().commit, last().steps], [other, ["build"]], "no reached file leaves the step out");
  state = readState(repo.layout.state);
  assert.deepEqual(state.core.last_green?.tooling, { mode: "reached", base: compiler, ran: 0, left_out: 3, complete: first });
  assert.equal(state.core.last_green?.failed.length, 0);

  const morning = repo.commit({ "compiler/z.rs": "z" }, "after the daily mark");
  now = new Date(2026, 10, 7, 3, 30);
  await cycle(fx);
  assert.deepEqual([last().commit, last().steps, last().tooling], [morning, ["build", "tooling"], undefined]);
  state = readState(repo.layout.state);
  assert.equal(state.core.tooling_complete?.commit, morning);
  assert.match(state.core.last_green?.tooling?.mode === "complete" ? state.core.last_green.tooling.why : "", /^the first core after the daily mark /);
  const status = statusText(fullCheckStatus(state, { main: morning, verified: morning, unverified: [], landedAt: () => "", controller: null, count: null, now }));
  assert.ok(status.includes("      tooling: every file (the first core after the daily mark"), status);
});

test("a failed tooling selection or a last green core that is not an ancestor runs every file", async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["build", "tooling"], wide: [] });
  let fail = true;
  const fx = harness(repo, gate, { toolingReach: () => { if (fail) throw new Error("selection unavailable"); return ["tooling/a.test.ts"]; } });
  let now = new Date(2026, 10, 6, 12, 0);
  fx.now = () => now;
  const last = () => gate.measured.filter(p => p.label === "core").at(-1)!;
  repo.commit({ ...TOOLING_TESTS, "src.txt": "good" }, "good");
  await cycle(fx);
  const second = repo.commit({ "compiler/x.rs": "x" }, "compiler change");
  now = new Date(2026, 10, 6, 13, 0);
  await cycle(fx);
  assert.deepEqual([last().commit, last().steps, last().tooling], [second, ["build", "tooling"], undefined]);
  assert.match(fx.lines.find(line => line.startsWith("core tooling:")  && line.includes("failed")) ?? "", /reach selection since .* failed: Error: selection unavailable/);

  fail = false;
  const side = repo.git.run(["commit-tree", `${second}^{tree}`, "-m", "not on main"]);
  const state = readState(repo.layout.state);
  state.core.last_green = { ...state.core.last_green!, commit: side };
  writeState(repo.layout.state, state);
  const third = repo.commit({ "compiler/y.rs": "y" }, "another compiler change");
  now = new Date(2026, 10, 6, 14, 0);
  await cycle(fx);
  assert.deepEqual([last().commit, last().tooling], [third, undefined]);
  assert.ok(fx.lines.includes(`core tooling: every file (the last green core ${side.slice(0, 12)} is not an ancestor)`), fx.lines.join("\n"));
});

test("a tooling red is searched from the last green core that ran every file, and the core after it runs every file", async t => {
  const repo = repository(t), gate = fakeGate(repo, { all: ["build", "tooling"], wide: [] });
  const fx = harness(repo, gate, { toolingReach: () => ["tooling/a.test.ts"] });
  let now = new Date(2026, 10, 6, 12, 0);
  fx.now = () => now;
  const complete = repo.commit({ ...TOOLING_TESTS, "src.txt": "good" }, "good");
  await cycle(fx);
  const reached = repo.commit({ "compiler/x.rs": "x" }, "compiler change");
  now = new Date(2026, 10, 6, 13, 0);
  await cycle(fx);
  assert.equal(readState(repo.layout.state).core.last_green?.tooling?.mode, "reached");
  const red = repo.commit({ "RED/tooling": "broken" }, "tooling goes red");
  now = new Date(2026, 10, 6, 14, 0);
  await cycle(fx);
  const probes = gate.measured.filter(p => p.label === "core-probe").map(p => p.commit);
  assert.ok(probes.includes(reached), `the search measures ${reached.slice(0, 12)}, past the reached-only green: ${probes.join(" ")}`);
  const culprit = readState(repo.layout.state).culprits[0];
  assert.equal(culprit?.commit, red);
  assert.ok(!probes.includes(complete));
  const fixed = repo.commit({ "RED/tooling": null }, "fix forward");
  now = new Date(2026, 10, 6, 15, 0);
  await cycle(fx);
  const core = gate.measured.filter(p => p.label === "core").at(-1)!;
  assert.deepEqual([core.commit, core.tooling], [fixed, undefined], "the core after a tooling red runs every file");
});
