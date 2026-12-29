// Live memory admission (live-admission.ts): the start decision as a pure
// function over injected observations, the line's files with a dead waiter,
// a waiter held behind a live higher-rank one, and the started jobs'
// register whose growth still to come holds later starts (the overlap guard,
// #1199). Nothing here reads the machine's memory or sets a slice: every
// observation is injected or comes from the test's own capability (ownMemory).
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { test, type TestContext } from "node:test";
import { randomUUID } from "node:crypto";
import {
  admitLive, alive, decideStart, enterLine, placeOf, jobGrowth, landingHeadroom, landingP90, landingPeaks, leaveStarted, LINE_ENV, liveObservation, lockLine, processIdentity,
  readLine, readStarted, recordRunPeak, OWN_RUN_AGE_MS, OWN_RUN_MARGIN, jobAge, RUN_PEAK_BASIS, RunPeakSampler, START_FLOOR_BYTES, PRESSURE_FULL_MAX, JOB_ENV, LOG_DIR, STARTED_VERSION, startedGrowth, startedJobCoversProcess, rankGroup, rankParentGroup,
  appendLog, countedGrowth, gib, landingForecast, describeLandingForecast, LANDING_MIN_SAMPLES, LANDING_PEAK_SAMPLES, apportion, gateRunEntry, gateRunWaiting, largestPart, nestedRunForecast, nestedRunForecaster, publishRunGrowth, startedProblem, recentRustTestForecastMisses, writeSampledPeak, writeStarted, STARTED_DIR, type AdmissionObservation, type AdmittedGrowth, type LandingPeaks, type JointAdmission, type StartedJob, type Waiter,
  claimNestedGrowth, effectiveJobGrowth, lineDir, newJobId, parentClaim, SameKeyNesting,
  diskPauseHook, LINE_PARENT_FILE, outermostJob, readDiskPauses, removeLineParent, writeLineParent,
} from "./live-admission.ts";
import { readProcessStat } from "../differential/process-stat/main.ts";
import { parseShown, rankSliceProperties, reconcileRankSlices, sliceChanges } from "./rank-slices.ts";
import { rankMemoryLowDropIns } from "./rank-slice-drop-ins.ts";
import { mkdirSync } from "node:fs";
import type { HostObservationFixture, HostObservations } from "./host-observations.ts";
import { COST_HISTORY_NAME, historyFile, machinePeaks, partsToCome, stepsGrowth, readCostHistory, shareHistory, stepForecast, writeCostHistory } from "./step-scheduling.ts";
import { describeStatus, lineStatus } from "./admit.ts";
import { admitJob, keyForecast, recordJobPeak } from "./job-admission.ts";
import { observedRun } from "../landing/run-observations-fixture.ts";
import { FAIL_FAST_STOP } from "./fail-fast.ts";
import { releaseWaker } from "../landing/release-wake.ts";
import { killCause } from "./scopes/step-scope.ts";
import { CgroupObservations, hostObservations, parseMemoryProtection, parseUnreclaimed } from "./host-observations.ts";
import { MeasurementBusy, measurementAdmission, measurementQueue } from "./measurement-admission.ts";
import { assignTestValues, fixtureEnvironment, testEnvironmentHandoff } from "./test-environment.ts";
import { ownMemory } from "./test-memory.ts";
import { testScratch } from "./test-scratch.ts";
import { spawnTest, waitFor } from "./test-wait.ts";
import { RANK_SLICE, RANK_SLICES } from "./ranks.ts";
import { gateEnvironment } from "./canonical-environment.ts";
import { FIXTURE_ENVIRONMENT } from "./cache-environment.ts";
import { DiskCapacity } from "./disk-capacity.ts";
import { generatedJavaScript } from "./generated-javascript.ts";
import { hostEnvironment } from "./host-environment.ts";
import { copyModuleClosure } from "./module-closure-fixture.ts";
import { gitArguments } from "./git-arguments/main.ts";
import { fixtureInput } from "./reader-inputs/main.ts";
import { removable } from "./run-temporary.ts";
import { startTestUnit, testUserManager } from "./test-unit.ts";
import { toolingSliceArgs } from "./tooling-slice.ts";
import { fixtureToolingSlice } from "./tooling-slice-fixture.ts";
import { oracleWorkspaceFixture } from "../differential/oracle-workspace-fixture.ts";

const GiB = 2 ** 30;
const me = processIdentity(process.pid)!;
const waiter = (id: string, rank: Waiter["rank"], arrived: number, fields: Partial<Waiter> = {}): Waiter => ({ id, rank, arrived, ...me, what: id, ...fields });
/** A log of `whole` whole-landing peaks (and `legacy` unmarked rows) whose estimate is `bytes`. */
const logPeaks = (bytes: number, whole = LANDING_PEAK_SAMPLES, legacy = 0, legacyBytes = 0): LandingPeaks => ({ whole, legacy, wholeBytes: bytes, legacyBytes });
const machine = (fields: Partial<AdmissionObservation> = {}): AdmissionObservation =>
  ({ availableBytes: 16 * GiB, memoryFullAvg10: 0, landingChargeBytes: null, landingP90Bytes: 10 * GiB, landingProtectionBytes: 0, growth: [], ...fields,
    landingPeaks: fields.landingPeaks ?? logPeaks(fields.landingP90Bytes ?? 10 * GiB) });

test("a job starts at the start floor and not below it; nothing knows its size", () => {
  const self = waiter("self", "agent", 1);
  assert.equal(decideStart(self, [self], machine({ availableBytes: START_FLOOR_BYTES })).start, true, "exactly the floor starts");
  const below = decideStart(self, [self], machine({ availableBytes: START_FLOOR_BYTES - 1 }));
  assert.equal(below.start, false);
  assert.match(below.reason!, /below the 4\.0 GiB start floor/);
});

test("memory pressure at the threshold holds every start; just under it does not", () => {
  const self = waiter("self", "landing", 1);
  assert.equal(decideStart(self, [], machine({ memoryFullAvg10: PRESSURE_FULL_MAX - 0.01 })).start, true);
  const held = decideStart(self, [], machine({ memoryFullAvg10: PRESSURE_FULL_MAX }));
  assert.equal(held.start, false);
  assert.match(held.reason!, /memory pressure \(full avg10 5%\)/);
});

test("a running landing's uncharged headroom is kept from every other rank, never from the landing itself", () => {
  const running = machine({ availableBytes: 9 * GiB, landingChargeBytes: 4 * GiB, landingP90Bytes: 10 * GiB });
  const agent = decideStart(waiter("a", "agent", 1), [], running);
  assert.equal(agent.headroomBytes, 6 * GiB, "p90 less what the landing's slice holds");
  assert.equal(agent.roomBytes, 3 * GiB);
  assert.equal(agent.start, false, "3 GiB of room is below the floor");
  const landing = decideStart(waiter("l", "landing", 1), [], running);
  assert.equal(landing.headroomBytes, 0);
  assert.equal(landing.start, true, "the landing can start without outstanding landing growth");
  assert.equal(landingHeadroom(machine({ landingChargeBytes: 12 * GiB }), []), 0, "a landing past its p90 keeps nothing more");
  assert.equal(landingHeadroom(machine(), []), 0, "no landing runs or waits");
  assert.equal(landingHeadroom(machine(), [waiter("l", "landing", 1)]), 10 * GiB, "a waiting landing keeps its whole p90");
});

test("rank comes before arrival, and arrival orders a rank", () => {
  const room = machine({ availableBytes: 30 * GiB });
  const early = waiter("early-agent", "agent", 1), late = waiter("late-landing", "landing", 50), later = waiter("later-agent", "agent", 2);
  const line = [early, late, later];
  assert.equal(decideStart(late, line, room).start, true, "a landing that arrived last is first");
  const behind = decideStart(early, line, room);
  assert.equal(behind.start, false);
  assert.equal(behind.ahead, 1);
  assert.equal(behind.head?.id, "late-landing");
  assert.match(behind.reason!, /1 ahead of it, first late-landing \(landing\)/);
  assert.equal(decideStart(later, [early, later], room).head?.id, "early-agent", "the earlier agent is ahead within the rank");
  assert.equal(decideStart(early, [early, later], room).start, true);
  const fullCheck = decideStart(waiter("records", "full-check", 0), [early], room);
  assert.equal(fullCheck.start, false, "the full check's work waits behind an agent that arrived later");
});

test("a resume keeps its start's place among equal arrivals: its start's pid and id order it, not the resuming process's", () => {
  // Agent launchers 4000 and 4001 joined in the same millisecond; 4000 started first, then its build (child 4020) waited for disk and resumes.
  const room = machine({ availableBytes: 10 * GiB, growth: [] });
  const second = waiter("launcher-4001", "agent", 1000, { pid: 4001 });
  const resume = waiter("launcher-4000", "agent", 1000, { pid: 4020, resumes: "build-4000", placed: { pid: 4000 } });
  assert.deepEqual(placeOf(resume), { arrived: 1000, pid: 4000, id: "launcher-4000" });
  assert.equal(decideStart(resume, [second, resume], room).start, true, "the resume is first, at its start's place");
  assert.equal(decideStart(second, [second, resume], room).head?.id, "launcher-4000", "the later of the two waits behind it");
  // Control: ordered by the resuming process's own pid, the resume falls behind the launcher it was ahead of.
  const unplaced: Waiter = { ...resume, placed: undefined };
  assert.equal(decideStart(unplaced, [second, unplaced], room).head?.id, "launcher-4001");
});

test("the landing p90 is the largest peak until five are measured, then a p90 of the newest twenty", () => {
  assert.equal(landingP90([]), 0);
  assert.equal(landingP90([3, 7, 5]), 7);
  assert.equal(landingP90([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]), 9);
  assert.equal(landingP90([100, ...Array.from({ length: 20 }, (_, i) => i + 1)]), 18, "only the newest twenty count");
});

test("a reader drops a dead waiter and its file, and a live older one holds the line", async t => {
  const dir = testScratch(t, "live-admission-line");
  const sleeper = spawn("tail", ["-f", "/dev/null"], { stdio: "ignore" });
  t.after(() => { sleeper.kill(); });
  await once(sleeper, "spawn");
  const holder = processIdentity(sleeper.pid!)!;
  const dead = waiter("dead", "landing", 1, { start: "0" });
  const live = waiter("live", "agent", 2, holder);
  const self = waiter("self", "agent", 3);
  enterLine(dir, dead); enterLine(dir, live); enterLine(dir, self);
  assert.equal(alive(dead), false, "a start time the process does not have names another process");
  const line = readLine(dir, alive);
  assert.deepEqual(line.map(w => w.id), ["live", "self"]);
  assert.equal(readdirSync(join(dir, "waiters")).filter(name => name.includes("dead")).length, 0, "the dead waiter's file is removed");
  writeFileSync(join(dir, "waiters", "foreign.json"), "not json");
  assert.deepEqual(readLine(dir, alive).map(w => w.id), ["live", "self"], "an unreadable file is skipped");
  const decision = decideStart(self, line, machine({ availableBytes: 30 * GiB }));
  assert.equal(decision.start, false, "the older live waiter is first, whatever the room");
  assert.equal(decision.head?.id, "live");
});

test("a waiter starts only once the higher-rank waiter ahead of it has gone, and records its start", async t => {
  const dir = testScratch(t, "live-admission-wait");
  const host = hostObservations(ownMemory(join(dir, "memory")));
  const sleeper = spawn("tail", ["-f", "/dev/null"], { stdio: "ignore" });
  t.after(() => { sleeper.kill(); });
  await once(sleeper, "spawn");
  enterLine(dir, waiter("landing", "landing", 0, processIdentity(sleeper.pid!)!));
  let decisions = 0, started = false;
  const lines: string[] = [];
  const admitted = admitLive({ rank: "agent", what: "an agent's build", dir, host, self: me, alive, key: "agent-build", everyMs: 5, report: line => lines.push(line),
    observe: () => { decisions++; return machine({ availableBytes: 30 * GiB }); } }).then(start => { started = true; return start; });
  await waitFor("three decisions behind the landing", () => decisions >= 3);
  assert.equal(started, false);
  assert.match(lines[0]!, /an agent's build waits \(agent\): 1 ahead of it, first landing \(landing\)/);
  assert.equal(readLine(dir, alive).length, 2, "the agent's own waiter is in the line while it waits");
  sleeper.kill();
  const start = await admitted;
  assert.equal(readLine(dir, alive).length, 0, "it left the line as it started, and the landing's dead file went");
  assert.ok(start.waitedMs >= 0 && start.decision.start);
  const log = readFileSync(join(dir, LOG_DIR, readdirSync(join(dir, LOG_DIR))[0]!), "utf8").trim().split("\n").map(line => JSON.parse(line));
  assert.equal(log.length, 1);
  assert.equal(log[0].kind, "start");
  assert.equal(log[0].key, "agent-build", "the start names the job's key");
  assert.equal(log[0].rank, "agent");
});

test("a withdrawn waiter leaves the line", async t => {
  const dir = testScratch(t, "live-admission-withdraw");
  const host = hostObservations(ownMemory(join(dir, "memory")));
  const abort = new AbortController();
  let decisions = 0;
  const waiting = admitLive({ rank: "agent", what: "a job", dir, host, self: me, alive, everyMs: 5, signal: abort.signal, report: () => {},
    observe: () => { decisions++; return machine({ availableBytes: GiB }); } });
  await waitFor("a decision below the floor", () => decisions >= 2);
  assert.equal(readLine(dir, alive).length, 1);
  abort.abort(new Error("withdrawn"));
  await assert.rejects(waiting, /withdrawn/);
  assert.equal(readLine(dir, alive).length, 0);
});

// 2026-12-13: a historical benchmark count's tooling (927c10eec4d8) raised the
// landing's MemoryLow to 16775118848 with no landing running, and the line kept
// that room from every lower rank until the next landing. The line reads the
// raise from files as a job goes to wait and once its start is recorded; a
// manager that takes its bound to answer must hold no job, and no reading is
// made under the line's lock.
test("a line reads the landing's protection from files as a job waits and starts, never from the manager and never under its lock", async t => {
  const dir = testScratch(t, "live-admission-protection"), stale = 16775118848;
  const host = hostObservations(ownMemory(join(dir, "memory")));
  const controlEnv = { XDG_RUNTIME_DIR: join(dir, "runtime"), XDG_CONFIG_HOME: join(dir, "config") };
  const dropIn = join(controlEnv.XDG_RUNTIME_DIR, "systemd/user.control", `${RANK_SLICES.landing}.d`);
  mkdirSync(dropIn, { recursive: true });
  writeFileSync(join(dropIn, "50-MemoryLow.conf"), `[Slice]\nMemoryLow=${stale}\n`);
  // A manager that would hold its caller far past the test's bound, and says so.
  const bin = join(dir, "bin"), asked = join(dir, "manager-asked");
  mkdirSync(bin);
  writeFileSync(join(bin, "systemctl"), `#!/bin/sh\necho "$*" >> ${JSON.stringify(asked)}\nsleep 30\n`, { mode: 0o755 });
  const path = process.env.PATH;
  process.env.PATH = `${bin}:${path}`;
  t.after(() => { process.env.PATH = path; });
  const checks: { job: string; raised: boolean; lockFree: boolean }[] = [];
  const job = (what: string, waits: number) => {
    let decisions = 0;
    return admitLive({ rank: "agent", what, dir, host, self: me, alive, everyMs: 5, report: () => {}, controlEnv,
      observe: () => machine({ availableBytes: ++decisions <= waits ? GiB : 30 * GiB }),
      protectionCheck: (name, _now, raised) => {
        const lock = lockLine(dir);
        lock?.release();
        checks.push({ job: name, raised: raised(), lockFree: lock !== null });
      } });
  };
  const [first, second] = await Promise.all([job("an agent's build", 2), job("an agent's test", 0)]);
  assert.ok(first.decision.start && second.decision.start);
  assert.equal(existsSync(asked), false, "the line never asked the manager, so no job waited on it");
  const raisedAt = { job: "an agent's build", raised: true, lockFree: true };
  assert.deepEqual(checks.filter(({ job }) => job === "an agent's build"), [raisedAt, raisedAt, raisedAt],
    "the raise read from the inactive landing slice's drop-in at each wait and at the start, outside the line's lock");
  assert.ok(checks.some(({ job }) => job === "an agent's test"), "the job behind it read the raise too");
  assert.ok(checks.every(({ raised, lockFree }) => raised && lockFree), JSON.stringify(checks));

  // Control: with the drop-in released, the same wait and start read nothing raised.
  writeFileSync(join(dropIn, "50-MemoryLow.conf"), "[Slice]\nMemoryLow=0\n");
  checks.length = 0;
  await job("an agent's build", 1);
  const released = { job: "an agent's build", raised: false, lockFree: true };
  assert.deepEqual(checks, [released, released]);
});

// The machine ledger's row at 2026-12-13T02:02:00.851Z: an agent job started at
// once with 8654522032 bytes of room beside the stale 16775118848-byte raise and
// no landing checking. A line with room starts every job like it, so the start
// itself wakes the landing service, once its start is recorded and the job has
// left the line.
test("a job that starts at once beside a stale raise wakes the landing service after its start is recorded", async t => {
  const dir = testScratch(t, "live-admission-immediate-wake"), stale = 16775118848;
  const host = hostObservations(ownMemory(join(dir, "memory")));
  const controlEnv = { XDG_RUNTIME_DIR: join(dir, "runtime"), XDG_CONFIG_HOME: join(dir, "config") };
  const dropIn = join(controlEnv.XDG_RUNTIME_DIR, "systemd/user.control", `${RANK_SLICES.landing}.d`);
  mkdirSync(dropIn, { recursive: true });
  writeFileSync(join(dropIn, "50-MemoryLow.conf"), `[Slice]\nMemoryLow=${stale}\n`);
  const home = join(dir, "landing");
  mkdirSync(home);
  const row = machine({ availableBytes: 25722900480, memoryFullAvg10: 0.76, landingP90Bytes: 17532084224, landingProtectionBytes: stale,
    growth: [{ id: "41585f85-73f9-4df5-a060-42e798d6c6f5", what: "1105 replay remaining arms with accepted host tooling", rank: "agent", bytes: 293259600 }] });
  const wakes: { what: string; recorded: boolean; inLine: number }[] = [];
  const job = (what: string) => {
    const waker = releaseWaker(home, 60_000, name => {
      const logs = existsSync(join(dir, LOG_DIR)) ? readdirSync(join(dir, LOG_DIR)) : [];
      const recorded = logs.some(file => readFileSync(join(dir, LOG_DIR, file), "utf8").includes(`"what":${JSON.stringify(name)}`));
      wakes.push({ what: name, recorded, inLine: readLine(dir, alive).length });
    });
    return admitLive({ rank: "agent", what, dir, host, self: me, alive, everyMs: 5, report: () => {}, controlEnv, observe: () => row, protectionCheck: waker });
  };
  const start = await job("landing selection of f95c4c010138 (--owed-tests)");
  assert.ok(start.decision.start && start.waitedMs >= 0);
  assert.equal(start.decision.roomBytes, 8654522032, "the ledger row's room, so the job never waits");
  assert.deepEqual(wakes, [{ what: "landing selection of f95c4c010138 (--owed-tests)", recorded: true, inLine: 0 }],
    "the immediate start woke the service once, after recording its start and leaving the line");

  // Control: a landing checking holds its own protection, and a released one wakes nothing.
  writeFileSync(join(home, "checking.json"), "{}");
  await job("a second start while a landing checks");
  rmSync(join(home, "checking.json"));
  writeFileSync(join(dropIn, "50-MemoryLow.conf"), "[Slice]\nMemoryLow=0\n");
  await job("a third start after the release");
  assert.equal(wakes.length, 1, JSON.stringify(wakes));
});

test("the landing headroom reads the newest twenty landing peaks however many days back they lie", t => {
  const dir = testScratch(t, "live-admission-old-peaks"), log = join(dir, LOG_DIR);
  mkdirSync(log, { recursive: true });
  const peak = (bytes: number, rank = "landing", whole = true) => JSON.stringify({ version: 1, kind: "run-peak", rank, what: "run", basis: RUN_PEAK_BASIS, peak_bytes: bytes, whole_landing: whole, at: "x" });
  writeFileSync(join(log, "2026-11-20.jsonl"), [peak(5 * GiB), peak(6 * GiB)].join("\n") + "\n");
  writeFileSync(join(log, "2026-11-26.jsonl"), JSON.stringify({ version: 1, kind: "start", id: "a" }) + "\n");
  writeFileSync(join(log, "2026-11-27.jsonl"), peak(9 * GiB, "agent") + "\n");
  assert.deepEqual(landingPeaks(dir), [5 * GiB, 6 * GiB], "two days with no landing keep the older peaks");
  writeFileSync(join(log, "2026-11-28.jsonl"), Array.from({ length: 25 }, (_, i) => peak((i + 1) * GiB)).join("\n") + "\n");
  const whole = Array.from({ length: 20 }, (_, i) => (i + 6) * GiB);
  assert.deepEqual(landingPeaks(dir), whole, "only the newest twenty");
  writeFileSync(join(log, "2026-11-29.jsonl"), Array(20).fill(peak(GiB, "landing", false)).join("\n") + "\n");
  assert.deepEqual(landingPeaks(dir), whole, "twenty more recent partial peaks cannot evict a whole peak");
  assert.equal(landingP90(landingPeaks(dir)), 23 * GiB);
});

test("the landing's run peaks in the line's log size its headroom; other ranks' do not", t => {
  const dir = testScratch(t, "live-admission-peaks");
  recordRunPeak(dir, "landing", "landing run", 9 * GiB, 11 * GiB, () => {}, true);
  recordRunPeak(dir, "agent", "agent run", 20 * GiB, null, () => {}, true);
  recordRunPeak(dir, "landing", "landing run", 7 * GiB, 17 * GiB, () => {}, true);
  assert.deepEqual(landingPeaks(dir), [9 * GiB, 7 * GiB], "the basis's peaks, never the cache-inclusive memory.peak beside them");
  assert.equal(landingP90(landingPeaks(dir)), 9 * GiB);
});

test("a landing peak on any other basis is excluded by its basis: the trial's first, cache-inclusive memory.peak record never sizes the headroom", t => {
  const dir = testScratch(t, "live-admission-basis"), log = join(dir, LOG_DIR);
  mkdirSync(log, { recursive: true });
  // As the trial's first landing wrote it (2026-11-28, 13:22:54Z): memory.peak, no basis.
  const first = { version: 1, kind: "run-peak", rank: "landing", what: "gate run first", peak_bytes: 17_453_801_472, whole_landing: true, at: "2026-11-28T13:22:54.000Z" };
  writeFileSync(join(log, "2026-11-28.jsonl"), [JSON.stringify(first), JSON.stringify({ ...first, basis: "memory.peak" })].join("\n") + "\n");
  assert.deepEqual(landingPeaks(dir), [], "no peak on the basis yet");
  assert.equal(landingP90(landingPeaks(dir)), 0);
  recordRunPeak(dir, "landing", "landing run", 7 * GiB, 17 * GiB, () => {}, true);
  assert.deepEqual(landingPeaks(dir), [7 * GiB]);
  const records = readFileSync(join(log, readdirSync(log).sort().at(-1)!), "utf8").trim().split("\n").map(line => JSON.parse(line));
  assert.deepEqual(records.filter(r => r.basis === RUN_PEAK_BASIS).map(r => [r.peak_bytes, r.cgroup_peak_bytes]), [[7 * GiB, 17 * GiB]]);
});

// memory.stat as the kernel writes it (a landing slice's, 2026-11-28), with its cache.
const STAT = (anon: number, kernel: number, shmem: number, file = 5 * GiB) =>
  `anon ${anon}\nfile ${file}\nkernel ${kernel}\nkernel_stack 1048576\npagetables 2097152\nsec_pagetables 0\npercpu 0\nsock 0\nvmalloc 0\nshmem ${shmem}\nfile_mapped 0\nfile_dirty 0\nfile_writeback 0\n` +
  `active_anon ${anon}\ninactive_anon 0\nactive_file ${file}\ninactive_file 0\nslab_reclaimable 1048576\nslab_unreclaimable 1048576\nslab 2097152\n`;

test("the p90's basis is memory.stat's anon, kernel and shmem: page cache is left out, and a missing field is named", () => {
  assert.equal(parseUnreclaimed(STAT(6 * GiB, GiB / 2, GiB / 4)), 6.75 * GiB);
  assert.equal(parseUnreclaimed(STAT(6 * GiB, GiB / 2, GiB / 4, 20 * GiB)), 6.75 * GiB, "however much cache it holds");
  assert.throws(() => parseUnreclaimed("anon 1\nfile 2\n"), /memory\.stat has no kernel/);
});

// A host whose landing slice holds a process and `stat`, whose cgroups' memory
// pressure is `full`, and whose machine's is `machineFull`.
function landingHost(state: { stat: string; full: number; machineFull: number; fail?: boolean; low?: string; populated?: boolean }) {
  const own = "/user.slice/user-1000.slice/user@1000.service/app.slice/x.scope";
  const reading = (full: number, total: number) => ({ identity: "x", resources: { memory: { some: { avg10: full * 2, totalUsec: total * 2 }, full: { avg10: full, totalUsec: total } } } });
  const host = {
    ownCgroup: () => own,
    memory: () => ({ availableBytes: 20 * GiB, totalBytes: 32 * GiB }),
    machinePressure: () => reading(state.machineFull, 9),
    cgroupPressure: () => { if (state.fail) throw new Error("gone"); return reading(state.full, 1000 * state.full); },
    cgroupText: (_group: string, file: string) => { if (state.fail || file !== "memory.stat") throw new Error("gone"); return state.stat; },
    cgroupMemoryLow: () => parseMemoryProtection(state.low ?? "0"),
    cgroupChildren: () => [rankGroup({ ownCgroup: () => own }, "landing")],
    landingCharge: () => state.populated === false ? null : parseUnreclaimed(state.stat),
    cgroupCharge: () => { throw new Error("the charge is not the p90's basis"); },
  } as unknown as HostObservations;
  return host;
}

test("a running landing's holding is subtracted on the p90's own basis", t => {
  const dir = testScratch(t, "live-admission-held-basis");
  recordRunPeak(dir, "landing", "landing run", 10 * GiB, 18 * GiB, () => {}, true);
  const observation = liveObservation(landingHost({ stat: STAT(3 * GiB, GiB / 2, GiB / 2, 8 * GiB), full: 0, machineFull: 0 }), dir, () => []);
  assert.equal(observation.landingChargeBytes, 4 * GiB, "anon + kernel + shmem, not memory.current");
  assert.equal(landingHeadroom(observation, []), 6 * GiB);
});

test("legacy protection stays in force until five whole landings can size it", async t => {
  const dir = testScratch(t, "live-admission-peak-cutover"), log = join(dir, LOG_DIR);
  const host = landingHost({ stat: STAT(GiB, 0, 0), full: 0, machineFull: 0 });
  const protection = () => liveObservation(host, dir, () => []).landingP90Bytes;
  const sample = (bytes: number, whole: boolean) => recordRunPeak(dir, "landing", "landing run", bytes, null, undefined, whole);
  mkdirSync(log, { recursive: true });
  writeFileSync(join(log, "2026-11-28.jsonl"), [12, 11, 10, 9, 8].map(gib => JSON.stringify({
    version: 1, kind: "run-peak", rank: "landing", basis: RUN_PEAK_BASIS, peak_bytes: gib * GiB, at: "2026-11-28T13:22:54.000Z",
  })).join("\n") + "\n");
  sample(40 * GiB, false);
  assert.deepEqual(landingPeaks(dir), []);
  assert.equal(protection(), 12 * GiB, "zero whole landings use the previous rule for the legacy rows");
  for (const gib of [7, 8, 9, 10]) sample(gib * GiB, true);
  assert.equal(protection(), 12 * GiB, "four whole landings preserve the transition floor");
  const f = observedRun(join(dir, "missing-reading"));
  f.effects.host = () => ({
    wallNow: () => 0, ownCgroup: host.ownCgroup,
    cgroupText: () => { throw new Error("landing slice memory.stat unavailable"); },
  });
  const ran = await f.execute(["clippy"], { owned: { [LINE_ENV]: dir } });
  assert.equal(ran.state, "green");
  assert.match(f.files.readFileSync(join(f.run, "landing-peak.log"), "utf8"), /landing peak sampler failed \(\d+ missed, first error landing slice memory\.stat unavailable\)/);
  assert.equal(landingPeaks(dir).length, 4, "a landing without a reading does not advance the cut-over");
  assert.equal(protection(), 12 * GiB, "a sampling failure preserves the transition floor");
  sample(11 * GiB, true);
  assert.equal(protection(), 11 * GiB, "five whole landings size protection on their own");
});

test("the landing owner records complete and partial peaks, with one max across retries", async t => {
  const dir = testScratch(t, "live-admission-landing-owner");
  const state = { stat: STAT(0, 0, 0), full: 0, machineFull: 0 };
  const host = landingHost(state), group = rankGroup(host, "landing");
  for (const [name, verdict, gib] of [["green", "green", 9], ["early", "red", 2], ["last", "red", 8], ["retried", "green", 10], ["held", "held", 12]] as const) {
    const f = observedRun(join(dir, name));
    f.effects.host = () => ({
      wallNow: () => 0, ownCgroup: host.ownCgroup,
      cgroupText: (path, file) => { assert.equal(path, group); return host.cgroupText(path, file); },
    });
    let attempts = 0;
    f.effects.candidate = async (_node, request) => {
      if (request.command[0] !== "sh") {
        if (name === "green") {
          state.stat = STAT(8 * GiB, GiB / 2, GiB / 2);
          f.tickLandingPeak();
          state.stat = STAT(0, 0, 0);
        }
        return f.candidate.build(request);
      }
      attempts++;
      state.stat = STAT((attempts === 1 && name !== "green" ? gib : 1) * GiB, 0, 0);
      f.tickLandingPeak();
      state.stat = STAT(0, 0, 0);
      if (name === "early" || name === "last") return f.candidate.runner(request, [
        { name: "clippy", verdict: name === "early" ? "FAIL" : "PASS" },
        name === "early" ? { name: "outcomes", verdict: "NOT RUN", stopped: true } : { name: "outcomes", verdict: "FAIL" },
      ], { interrupted: FAIL_FAST_STOP, fail_fast: true });
      if ((name === "retried" && attempts === 1) || name === "held") return f.candidate.runner(request, [
        { name: "clippy", verdict: "PASS" },
        { name: "outcomes", verdict: "INSTRUMENT", instrument: { kind: "memory-pressure" } },
      ]);
      return f.candidate.runner(request);
    };
    const steps = name === "green" ? ["build", "clippy", "outcomes"] : ["clippy", "outcomes"];
    const ran = await f.execute(steps, { attempts: 2, owned: { [LINE_ENV]: dir } });
    assert.equal(ran.state, verdict, name);
    assert.equal(attempts, name === "retried" || name === "held" ? 2 : 1, name);
    assert.throws(f.tickLandingPeak, /unexpected effect: landing peak tick/);
  }
  const log = join(dir, LOG_DIR);
  const rows = readdirSync(log).flatMap(day => readFileSync(join(log, day), "utf8").trim().split("\n").map(line => JSON.parse(line)));
  assert.deepEqual(rows.map(row => [row.whole_landing, row.peak_bytes]), [
    [true, 9 * GiB], [false, 2 * GiB], [true, 8 * GiB], [true, 10 * GiB], [false, 12 * GiB],
  ]);
  assert.deepEqual(landingPeaks(dir), [9 * GiB, 8 * GiB, 10 * GiB]);
});

test("a landing run samples its rank slice's most held and most stalled, and writes landing-pressure at its start and end; another rank's samples its own group and writes none", t => {
  const dir = testScratch(t, "live-admission-sampler");
  const state = { stat: STAT(2 * GiB, GiB / 2, 0), full: 0.5, machineFull: 1.5, fail: false };
  const host = landingHost(state);
  const landing = new RunPeakSampler(host, "landing", "/the/run.slice");
  assert.equal(landing.group, rankGroup(host, "landing"), "the slice the headroom subtracts");
  assert.equal(landing.peakBytes(), null, "nothing before a reading");
  landing.sample(); landing.pressure(dir, "run-1", "start", () => {});
  state.stat = STAT(5 * GiB, GiB, 0); state.full = 7; landing.sample();
  state.stat = STAT(3 * GiB, GiB, 0); state.full = 2; landing.sample();
  state.fail = true; landing.sample();
  assert.equal(landing.peakBytes(), 6 * GiB, "the most it held; a failed reading keeps the last");
  state.fail = false; landing.pressure(dir, "run-1", "end", () => {});
  const records = readdirSync(join(dir, LOG_DIR)).flatMap(day => readFileSync(join(dir, LOG_DIR, day), "utf8").trim().split("\n").map(line => JSON.parse(line)))
    .filter(r => r.kind === "landing-pressure");
  assert.deepEqual(records.map(r => [r.id, r.phase, r.cgroup, r.slice.full_avg10, r.slice.full_total_usec, r.machine.full_avg10, r.slice_full_avg10_max]),
    [["run-1", "start", landing.group, 0.5, 500, 1.5, undefined], ["run-1", "end", landing.group, 2, 2000, 1.5, 7]]);
  assert.equal(landing.heldBytes(), 4 * GiB, "what it held at its last good reading");
  const agent = new RunPeakSampler(host, "agent", "/the/run.slice");
  assert.equal(agent.markPeak(), null, "no reading, no mark");
  assert.equal(agent.group, "/the/run.slice");
  agent.sample(); agent.pressure(dir, "run-2", "start", () => {});
  assert.equal(agent.peakBytes(), 3 * GiB + GiB);
  assert.equal(readdirSync(join(dir, LOG_DIR)).flatMap(day => readFileSync(join(dir, LOG_DIR, day), "utf8").trim().split("\n")).filter(line => line.includes("run-2")).length, 0);
});

test("a fixture's live pressure reads its own cgroups from the kernel and the machine only from its owned reading", t => {
  const root = testScratch(t, "live-admission-owned-psi");
  const owned = { identity: "owned-machine", resources: Object.fromEntries((["cpu", "memory", "io"] as const).map(name => [name, { some: { avg10: 42, totalUsec: 7 }, full: { avg10: 42, totalUsec: 7 } }])) } as never;
  const host = hostObservations(ownMemory(join(root, "memory"), { pressure: { kind: "live", machine: owned } }));
  assert.equal(host.machinePressure().identity, "owned-machine");
  assert.equal(liveObservation(host, join(root, "ledger"), () => []).memoryFullAvg10, 42, "admission reads the owned machine, whatever the host's PSI");
  const group = host.ownCgroup();
  assert.match(host.cgroupPressure(group).identity, /^\/sys\/fs\/cgroup\//, "its own cgroup is the kernel's");
  const defaulted = hostObservations(ownMemory(join(root, "defaulted"), { pressure: { kind: "live" } }));
  assert.equal(defaulted.machinePressure().resources.memory.full.avg10, 0, "a live fixture that names no machine reading is given an empty owned one");
  const capability = join(root, "bare.json");
  writeFileSync(capability, JSON.stringify({ ...JSON.parse(readFileSync(ownMemory(join(root, "bare")).NTS_HOST_OBSERVATIONS, "utf8")), pressure: { kind: "live" } }));
  assert.throws(() => hostObservations({ NTS_HOST_OBSERVATIONS: capability }), /pressure\.machine/, "no capability reaches the host's PSI");
});

test("the rank slices: weights by rank, the landing and nts.slice protected to the p90, and no rank capped", () => {
  const wanted = rankSliceProperties(10 * GiB + 1);
  const p90 = String(10 * GiB + 2 ** 20);
  assert.deepEqual(wanted[RANK_SLICE], { MemoryLow: p90, MemoryHigh: "infinity" });
  assert.deepEqual(wanted[RANK_SLICES.landing], { CPUWeight: "1000", MemoryLow: p90, MemoryHigh: "infinity" });
  assert.deepEqual(wanted[RANK_SLICES.agent], { CPUWeight: "100", MemoryLow: "0", MemoryHigh: "infinity" }, "a lower rank is reclaimed first under pressure, never capped");
  assert.equal(wanted[RANK_SLICES["full-check"]]!.CPUWeight, "10");
  for (const rank of ["agent", "full-check", "culprit-search"] as const) assert.equal(rankSliceProperties(30 * GiB)[RANK_SLICES[rank]]!.MemoryHigh, "infinity", `${rank} is never capped, whatever the landing p90`);
  const released = rankSliceProperties(0);
  for (const slice of [RANK_SLICE, ...Object.values(RANK_SLICES)]) assert.equal(released[slice]!.MemoryLow, "0", `${slice}: no landing runs, so nts.slice has no protection to spread`);
  const shown = parseShown(`Id=nts.slice\nCPUWeight=[not set]\nMemoryLow=0\nMemoryHigh=infinity\n\nId=${RANK_SLICES.landing}\nCPUWeight=1000\nMemoryLow=${p90}\nMemoryHigh=infinity\n`, Object.keys(wanted));
  const changes = sliceChanges(wanted, shown);
  assert.deepEqual(changes.get(RANK_SLICE), [`MemoryLow=${p90}`]);
  assert.equal(changes.has(RANK_SLICES.landing), false, "a slice that already carries its properties is not written");
  assert.deepEqual(changes.get(RANK_SLICES.agent), ["CPUWeight=100", "MemoryLow=0", "MemoryHigh=infinity"], "a slice the manager does not show yet");
});

test("a step killed with no cgroup limit reached was killed by the machine running out; any limit that could have reached keeps it the step's", () => {
  const before = [0, 4];
  assert.equal(killCause({ oom: 0, oom_kill: 0, own_oom: 0 }, before, before), null, "nothing killed");
  assert.equal(killCause({ oom: 1, oom_kill: 2, own_oom: 1 }, before, before), "own", "at its own runaway bound");
  assert.equal(killCause({ oom: 1, oom_kill: 1, own_oom: 0 }, before, before), "inside", "a case's cap within it");
  assert.equal(killCause({ oom: 0, oom_kill: 1, own_oom: 0 }, before, [0, 5]), "ancestor", "a cgroup above it reached its own limit meanwhile");
  assert.equal(killCause({ oom: 0, oom_kill: 1, own_oom: 0 }, before, [0, null]), "ancestor", "an unread limit is never taken for none");
  assert.equal(killCause({ oom: 0, oom_kill: 1, own_oom: 0 }, before, [0]), "ancestor", "its ancestry changed");
  assert.equal(killCause({ oom: 0, oom_kill: 3, own_oom: 0 }, before, before), "machine", "a limit that exists but was not reached is no cause");
});

// ---------------------------------------------------------------------------
// The started jobs' register and their growth still to come (#1199).
// ---------------------------------------------------------------------------

const growing = (id: string, rank: Waiter["rank"], bytes: number): AdmittedGrowth => ({ id, what: id, rank, bytes });

test("a landing counts its own rank's growth and other ranks account for the landing through headroom", () => {
  const growth = [growing("agent-build", "agent", 6 * GiB), growing("culprit", "culprit-search", 3 * GiB), growing("records", "full-check", 20 * GiB), growing("landing-run", "landing", 30 * GiB)];
  const observation = machine({ availableBytes: 14 * GiB, landingP90Bytes: 0, growth });
  const agent = decideStart(waiter("a", "agent", 1), [], observation);
  assert.equal(agent.growthBytes, 9 * GiB, "its own rank's and the culprit search's; a lower rank's is reclaimed first, a landing's is its headroom");
  assert.equal(agent.roomBytes, 5 * GiB);
  assert.equal(agent.start, true);
  assert.equal(agent.largestGrowth?.id, "agent-build");
  const culprit = decideStart(waiter("c", "culprit-search", 1), [], observation);
  assert.equal(culprit.growthBytes, 3 * GiB, "a higher rank is not held by an agent's growth");
  const landing = decideStart(waiter("l", "landing", 1), [], observation);
  assert.deepEqual([landing.growthBytes, landing.start], [30 * GiB, false]);
  const background = decideStart(waiter("b", "full-check", 1), [], observation);
  assert.equal(background.growthBytes, 29 * GiB);
  assert.equal(background.start, false);
  assert.match(background.reason!, /29\.0 GiB still to come for 3 started jobs, most for records \(20\.0 GiB\)/);
  assert.deepEqual(countedGrowth("full-check", growth).map(job => job.id), ["records", "agent-build", "culprit"], "the largest first");
});

test("the December 1 landing holds its OOM tooling start and admits the healthy retry", () => {
  // The 20:41:08.699Z and 21:07:00.473Z tooling starts in the machine line.
  // Both attempts selected 57 roots at width eight.
  const peak = 9_985_741_760 + 512 * 2 ** 20;
  // All landing charge is attributed to the tests for a lower bound on outstanding growth.
  const landingChargeBytes = 705_769_472;
  const testsGrowth = partsToCome([{ peak, charge: landingChargeBytes }]);
  const landing = growing("gate run a870f4dc8954-1796157635173", "landing", testsGrowth);
  const observation = machine({
    availableBytes: 8_976_171_008, memoryFullAvg10: 0.03, landingChargeBytes, landingP90Bytes: 13_239_701_504, growth: [landing],
  });
  const tooling = waiter("tooling", "landing", 1);
  const held = decideStart(tooling, [], observation);
  assert.equal(held.start, false);
  assert.equal(held.roomBytes, -840_672_192);
  assert.match(held.reason!, /9\.1 GiB still to come for 1 started job, most for gate run a870f4dc8954-1796157635173/);
  assert.equal(decideStart(tooling, [], { ...observation, growth: [] }).start, true);

  const retry = machine({
    availableBytes: 17_364_172_800, memoryFullAvg10: 0.58, landingChargeBytes: 753_967_104,
    landingP90Bytes: 13_239_701_504, growth: [growing("healthy retry", "landing", partsToCome([{ peak, charge: 0 }]))],
  });
  assert.equal(decideStart(tooling, [], retry).roomBytes, 6_841_560_128);
  assert.equal(decideStart(tooling, [], retry).start, true, "admit even before tests receive any of the charge");
});

// The 2026-12-17T12:14:58Z `admit.ts --status` (scratch coordinator/admit-status-1217T1215.txt,
// SHA-256 ecaf183a...c3): the landing's `records` step at the head for 541 s with 21.7 GiB
// available, behind its own run's 20.8 GiB of summed step forecasts (tests and tooling).
const SNAPSHOT_1217 = {
  availableBytes: Math.round(21.7 * GiB), protection: Math.round(14.3 * GiB), landingSlice: Math.round(1.7 * GiB),
  landingRun: Math.round(20.8 * GiB), agent1511: Math.round(5.1 * GiB), fullCheckCore: Math.round(20.9 * GiB),
};
function snapshot1217(fields: Partial<AdmissionObservation> = {}) {
  const at = SNAPSHOT_1217;
  const observation = machine({
    availableBytes: at.availableBytes, landingChargeBytes: at.landingSlice, landingP90Bytes: at.protection, landingProtectionBytes: at.protection,
    growth: [growing("gate run c22990477936-1797509016699", "landing", at.landingRun), growing("1511 typescript records", "agent", at.agent1511),
      growing("full check run core-2ed9160a746b", "full-check", at.fullCheckCore)],
    ...fields,
  });
  const records = waiter("records", "landing", 1);
  const waiting = [records, waiter("1478-round2-core", "agent", 2), waiter("typescript-c", "agent", 3), waiter("1661 reviewed compiler pin", "agent", 4),
    waiter("record-oracles", "full-check", 5), waiter("hourly count", "full-check", 6)];
  return { observation, records, waiting };
}

test("the December 17 snapshot: the landing's records step starts within its envelope, and no lower-rank decision changes", () => {
  const { observation, records, waiting } = snapshot1217();
  const at = SNAPSHOT_1217;
  const started = decideStart(records, waiting, observation);
  assert.equal(started.start, true);
  assert.equal(started.growthBytes, at.protection - at.landingSlice, "the envelope less what the slice holds");
  assert.equal(started.roomBytes, at.availableBytes - (at.protection - at.landingSlice));
  assert.equal(gib(started.roomBytes), "9.1 GiB");
  assert.deepEqual(started.landing, { sumBytes: at.landingRun, envelopeBytes: at.protection, noEnvelope: null, chargeBytes: at.landingSlice,
    countedBytes: at.protection - at.landingSlice, decided: "envelope", kernelBytes: at.protection, logBytes: at.protection, source: "log", peaks: logPeaks(at.protection), eligiblePeaks: LANDING_PEAK_SAMPLES });
  // The counterfactual: the same reading without an envelope is the 541 s wait.
  const unbounded = { ...observation, landingPeaks: logPeaks(0, 0) };
  const waited = decideStart(records, waiting, unbounded);
  assert.equal(waited.start, false);
  assert.equal(gib(waited.roomBytes), "921.6 MiB");
  assert.match(waited.reason!, /20\.8 GiB still to come for 1 started job, most for gate run c22990477936-1797509016699 \(20\.8 GiB\); no landing envelope \(0 landing peaks in the log \(0 whole, 0 legacy\), fewer than the 5 an envelope needs\)\) is below the 4\.0 GiB start floor/);
  // Every lower-rank waiter decides exactly as it did: the envelope is a landing start's alone.
  for (const self of waiting.slice(1)) {
    assert.deepEqual(decideStart(self, waiting, observation), decideStart(self, waiting, unbounded), self.what);
    assert.equal(decideStart(self, waiting, observation).landing, null);
  }
  // With the landing step started, its run's growth takes the step's forecast; the line behind it still holds.
  const after = { ...observation, growth: [...observation.growth.slice(1), growing("gate run c22990477936-1797509016699", "landing", at.landingRun + Math.round(1.5 * GiB))] };
  const behind = waiting.slice(1);
  const agent = decideStart(behind[1]!, behind, after);
  assert.equal(agent.start, false, "an agent job is still held");
  assert.match(agent.reason!, /^1 ahead of it, first 1478-round2-core \(agent\)$/);
  const background = decideStart(behind[3]!, behind, after);
  assert.equal(background.start, false);
  assert.equal(background.headroomBytes, at.protection - at.landingSlice, "other ranks keep the same landing figure as headroom");
  assert.equal(background.growthBytes, at.agent1511 + at.fullCheckCore, "lower ranks count their own and higher ranks' growth, as before");
  for (const self of behind) assert.deepEqual(decideStart(self, behind, after), decideStart(self, behind, { ...after, landingPeaks: logPeaks(0, 0) }), self.what);
});

test("a landing start counts no envelope until the log holds enough landing peaks for a p90", () => {
  const { observation, records, waiting } = snapshot1217();
  const short = decideStart(records, waiting, { ...observation, landingPeaks: logPeaks(SNAPSHOT_1217.protection, LANDING_MIN_SAMPLES - 1) });
  assert.equal(short.start, false);
  assert.equal(short.growthBytes, SNAPSHOT_1217.landingRun, "one peak short of the minimum: the full sum");
  assert.equal(short.landing?.decided, "sum");
  assert.match(short.landing!.noEnvelope!, /^4 landing peaks in the log \(4 whole, 0 legacy\), fewer than the 5 an envelope needs$/);
  const enough = decideStart(records, waiting, { ...observation, landingPeaks: logPeaks(SNAPSHOT_1217.protection, LANDING_MIN_SAMPLES) });
  assert.deepEqual([enough.start, enough.landing?.decided], [true, "envelope"]);
  const unprotected = decideStart(records, waiting, { ...observation, landingP90Bytes: 0, landingProtectionBytes: 0 });
  assert.deepEqual([unprotected.start, unprotected.growthBytes, unprotected.landing?.noEnvelope], [false, SNAPSHOT_1217.landingRun, "no landing protection"]);
});

test("a landing start's envelope bounds only growth still to come: never below nothing, and refuted once the slice passes it", () => {
  const self = waiter("step", "landing", 1), envelope = 14 * GiB;
  const at = (landingChargeBytes: number, run: number) => decideStart(self, [], machine({ availableBytes: 8 * GiB, landingChargeBytes,
    landingP90Bytes: envelope, landingProtectionBytes: envelope, growth: [growing("landing-run", "landing", run)] }));
  const near = at(envelope - GiB / 2, 6 * GiB);
  assert.deepEqual([near.growthBytes, near.landing?.decided, near.start], [GiB / 2, "envelope", true], "min(sum, envelope less charge)");
  const full = at(envelope, 6 * GiB);
  assert.deepEqual([full.growthBytes, full.landing?.decided, full.roomBytes], [0, "envelope", 8 * GiB], "an envelope met to the byte leaves nothing to come");
  const past = at(envelope + 1, 6 * GiB);
  assert.deepEqual([past.growthBytes, past.landing?.decided, past.start], [6 * GiB, "sum", false], "a slice past its envelope has refuted it: the sum counts");
  assert.match(past.landing!.noEnvelope!, /^the landing holds 14\.0 GiB, past its 14\.0 GiB envelope$/);
  const within = at(GiB, 3 * GiB);
  assert.deepEqual([within.growthBytes, within.landing?.decided], [3 * GiB, "sum"], "a sum inside the envelope counts whole: the same rank's forecast is never dropped");
  assert.equal(describeLandingForecast(within.landing!), "3.0 GiB to come by the sum of its started jobs' forecasts; its envelope 14.0 GiB (the log's p90 of 20 whole-landing peaks and the landing slice's memory.low) less the 1.0 GiB it holds");
  assert.equal(describeLandingForecast(near.landing!), "512.0 MiB to come by its envelope 14.0 GiB (the log's p90 of 20 whole-landing peaks and the landing slice's memory.low) less the 13.5 GiB it holds, below the 6.0 GiB its started jobs' forecasts sum to");
});

test("a landing forecast names which reading of the protection is its envelope, and the other where it differs", () => {
  // The machine line's 2026-12-04T05:41:49.767Z landing start (live/2026-12-04.jsonl): the kernel's
  // memory.low 17,663,262,720 bytes beside the log's p90 of 17,663,004,672.
  const kernel = 17_663_262_720, log = 17_663_004_672;
  const forecast = (kernelBytes: number, logBytes: number) => landingForecast(machine({ landingChargeBytes: 135_618_560,
    landingProtectionBytes: kernelBytes, landingP90Bytes: logBytes, growth: [growing("landing-run", "landing", 20 * GiB)] }));
  const byKernel = forecast(kernel, log);
  assert.deepEqual([byKernel.envelopeBytes, byKernel.source, byKernel.kernelBytes, byKernel.logBytes], [kernel, "kernel", kernel, log]);
  assert.match(describeLandingForecast(byKernel), /by its envelope 16\.5 GiB \(the landing slice's memory\.low; the log's p90 of 20 whole-landing peaks is 16\.4 GiB\) less the 129\.3 MiB it holds/);
  const byLog = forecast(log, kernel);
  assert.deepEqual([byLog.envelopeBytes, byLog.source], [kernel, "log"]);
  assert.match(describeLandingForecast(byLog), /by its envelope 16\.5 GiB \(the log's p90 of 20 whole-landing peaks; the landing slice's memory\.low is 16\.4 GiB\)/);
  assert.match(describeLandingForecast(forecast(0, log)), /by its envelope 16\.4 GiB \(the log's p90 of 20 whole-landing peaks\) less/, "no kernel reading to name");
});

test("a landing within its envelope still waits while what is available is below the floor", () => {
  const { observation, records, waiting } = snapshot1217();
  const counted = SNAPSHOT_1217.protection - SNAPSHOT_1217.landingSlice;
  const below = decideStart(records, waiting, { ...observation, availableBytes: counted + START_FLOOR_BYTES - 1 });
  assert.equal(below.start, false);
  assert.equal(below.landing?.decided, "envelope");
  assert.equal(below.roomBytes, START_FLOOR_BYTES - 1);
  assert.match(below.reason!, /still to come for the landing by its envelope 14\.3 GiB \(the log's p90 of 20 whole-landing peaks and the landing slice's memory\.low\) less the 1\.7 GiB it holds, below the 20\.8 GiB its 1 started job forecast, most for gate run c22990477936-1797509016699 \(20\.8 GiB\)\) is below the 4\.0 GiB start floor$/);
  assert.equal(decideStart(records, waiting, { ...observation, availableBytes: counted + START_FLOOR_BYTES }).start, true, "exactly the floor starts");
  assert.equal(decideStart(records, waiting, { ...observation, memoryFullAvg10: PRESSURE_FULL_MAX }).start, false, "pressure still holds it");
});

test("a landing forecast reads its envelope's samples from the line's log", t => {
  const dir = testScratch(t, "landing-envelope-samples");
  const observe = () => liveObservation(hostObservations(ownMemory(join(dir, "memory"))), dir, () => [growing("landing-run", "landing", 20 * GiB)]);
  for (let n = 0; n < LANDING_MIN_SAMPLES - 1; n++) recordRunPeak(dir, "landing", `landing ${n}`, 14 * GiB, null, () => {}, true);
  assert.deepEqual([observe().landingPeaks, landingForecast(observe()).decided], [logPeaks(14 * GiB, LANDING_MIN_SAMPLES - 1), "sum"]);
  recordRunPeak(dir, "landing", "landing 4", 14 * GiB, null, () => {}, true);
  recordRunPeak(dir, "landing", "a partial run", 30 * GiB, null, () => {}, false);
  assert.deepEqual(observe().landingPeaks, logPeaks(14 * GiB, LANDING_MIN_SAMPLES), "only whole landings are whole peaks");
  assert.deepEqual([landingForecast(observe()).envelopeBytes, landingForecast(observe()).decided], [14 * GiB, "envelope"]);
});

test("the legacy rows that floor a short whole-landing history count as the envelope's peaks: the December 17 step starts on four whole landings", t => {
  const dir = testScratch(t, "landing-envelope-legacy"), log = join(dir, LOG_DIR);
  const at = SNAPSHOT_1217;
  mkdirSync(log, { recursive: true });
  // Unmarked rows, as landings before the whole-landing mark wrote them.
  writeFileSync(join(log, "2026-11-28.jsonl"), [14.3, 12, 11].map(size => JSON.stringify({
    version: 1, kind: "run-peak", rank: "landing", basis: RUN_PEAK_BASIS, peak_bytes: Math.round(size * GiB), at: "2026-11-28T13:22:54.000Z",
  })).join("\n") + "\n");
  for (const size of [9, 10, 11, 12]) recordRunPeak(dir, "landing", "landing run", size * GiB, null, () => {}, true);
  const host = hostObservations(ownMemory(join(dir, "memory")));
  const read = liveObservation(host, dir, () => []);
  assert.deepEqual([read.landingP90Bytes, read.landingPeaks], [Math.round(14.3 * GiB), logPeaks(12 * GiB, 4, 3, Math.round(14.3 * GiB))], "the transition floor and the peaks behind it");
  const { observation, records, waiting } = snapshot1217({ landingP90Bytes: read.landingP90Bytes, landingPeaks: read.landingPeaks });
  const started = decideStart(records, waiting, observation);
  assert.deepEqual([started.start, gib(started.roomBytes), started.landing?.decided], [true, "9.1 GiB", "envelope"]);
  assert.equal(at.protection, read.landingP90Bytes);
  // Control: four whole landings and nothing else are fewer peaks than a p90 needs.
  const bare = testScratch(t, "landing-envelope-four");
  for (const size of [9, 10, 11, 12]) recordRunPeak(bare, "landing", "landing run", size * GiB, null, () => {}, true);
  const four = liveObservation(hostObservations(ownMemory(join(bare, "memory"))), bare, () => []);
  assert.deepEqual(four.landingPeaks, logPeaks(12 * GiB, 4));
  assert.equal(decideStart(records, waiting, { ...observation, landingPeaks: four.landingPeaks }).start, false);
});

test("a legacy-only history's reading names the legacy estimate alone: the November 28 landing selection", t => {
  // The landing peaks before live/2026-11-28.jsonl:2502's 22:06:16.785Z landing selection, oldest
  // first: five unmarked rows and no whole landing.
  const legacy = [16_126_390_272, 15_636_168_704, 14_474_280_960, 16_209_379_328, 3_578_224_640];
  const dir = testScratch(t, "landing-envelope-november-28"), log = join(dir, LOG_DIR);
  mkdirSync(log, { recursive: true });
  writeFileSync(join(log, "2026-11-28.jsonl"), legacy.map(peak => JSON.stringify({
    version: 1, kind: "run-peak", rank: "landing", basis: RUN_PEAK_BASIS, peak_bytes: peak, at: "2026-11-28T13:22:54.000Z",
  })).join("\n") + "\n");
  const read = liveObservation(hostObservations(ownMemory(join(dir, "memory"))), dir, () => [growing("landing-run", "landing", 20 * GiB)]);
  assert.deepEqual([read.landingP90Bytes, read.landingPeaks], [16_209_379_328, logPeaks(0, 0, 5, 16_209_379_328)], "the log estimate the start recorded");
  const forecast = landingForecast(read);
  assert.deepEqual([forecast.envelopeBytes, forecast.eligiblePeaks], [16_209_379_328, 5]);
  const text = describeLandingForecast(forecast);
  assert.match(text, /its envelope 15\.1 GiB \(the log's p90 of 5 legacy peaks; 5 peaks in all make it eligible\)/);
  assert.doesNotMatch(text, /whole-landing/, "no estimate is named for a population with no peaks");
});

test("a short history's reading names the estimate that supplied it, not the p90 of both populations: the November 29 landing selection", t => {
  // The landing peaks before live/2026-11-29.jsonl:17734's landing selection, oldest first: twenty
  // unmarked rows and four whole landings.
  const legacy = [3_634_192_384, 5_079_453_696, 12_297_486_336, 3_551_383_552, 11_443_322_880, 11_505_709_056, 11_836_342_272, 12_689_403_904,
    9_284_280_320, 11_755_028_480, 4_632_813_568, 13_207_695_360, 5_583_147_008, 9_593_868_288, 8_744_239_104, 13_157_965_824,
    3_739_320_320, 13_516_001_280, 3_150_938_112, 3_202_220_032];
  const whole = [3_277_164_544, 13_403_492_352, 3_889_573_888, 12_634_607_616];
  const dir = testScratch(t, "landing-envelope-november-29"), log = join(dir, LOG_DIR);
  mkdirSync(log, { recursive: true });
  writeFileSync(join(log, "2026-11-28.jsonl"), legacy.map(peak => JSON.stringify({
    version: 1, kind: "run-peak", rank: "landing", basis: RUN_PEAK_BASIS, peak_bytes: peak, at: "2026-11-28T13:22:54.000Z",
  })).join("\n") + "\n");
  for (const peak of whole) recordRunPeak(dir, "landing", "landing run", peak, null, () => {}, true);
  const read = liveObservation(hostObservations(ownMemory(join(dir, "memory"))), dir, () => [growing("landing-run", "landing", 20 * GiB)]);
  assert.deepEqual([read.landingP90Bytes, read.landingPeaks], [13_403_492_352, logPeaks(13_403_492_352, 4, 20, 13_157_965_824)],
    "the protection is the four whole landings' largest, above the legacy rows' p90");
  assert.equal(landingP90([...legacy, ...whole]), 13_207_695_360, "the p90 of all 24 differs from what the protection reads");
  const forecast = landingForecast(read);
  assert.deepEqual([forecast.envelopeBytes, forecast.source, forecast.eligiblePeaks], [13_403_492_352, "log", 24]);
  assert.match(describeLandingForecast(forecast),
    /its envelope 12\.5 GiB \(the log's largest of 4 whole-landing peaks, above the p90 of 20 legacy peaks at 12\.3 GiB; 24 peaks in all make it eligible\)/);
  // The legacy rows supplying it instead: three of them larger, so their p90 leads.
  const lead = testScratch(t, "landing-envelope-legacy-lead");
  mkdirSync(join(lead, LOG_DIR), { recursive: true });
  writeFileSync(join(lead, LOG_DIR, "2026-11-28.jsonl"), [...legacy.slice(3), 20 * GiB, 20 * GiB, 20 * GiB].map(peak => JSON.stringify({
    version: 1, kind: "run-peak", rank: "landing", basis: RUN_PEAK_BASIS, peak_bytes: peak, at: "2026-11-28T13:22:54.000Z",
  })).join("\n") + "\n");
  for (const peak of whole) recordRunPeak(lead, "landing", "landing run", peak, null, () => {}, true);
  const led = landingForecast(liveObservation(hostObservations(ownMemory(join(lead, "memory"))), lead, () => [growing("landing-run", "landing", 20 * GiB)]));
  assert.equal(led.envelopeBytes, led.peaks.legacyBytes);
  assert.match(describeLandingForecast(led), /\(the log's p90 of 20 legacy peaks, above the largest of 4 whole-landing peaks at 12\.5 GiB; 24 peaks in all make it eligible\)/);
});

test("the machine line counts Rust forecast misses over the last day", t => {
  const dir = testScratch(t, "rust-forecast-miss");
  const row = { kind: "rust-test-forecast-miss" as const, width: 1, targets: ["compiler/tests/integration.rs"],
    forecast_bytes: GiB, actual_bytes: 2 * GiB };
  appendLog(dir, { ...row, at: "2026-12-01T22:44:59Z" });
  appendLog(dir, { ...row, at: "2026-12-01T22:45:00Z" });
  appendLog(dir, { ...row, at: "2026-12-02T22:44:59Z" });
  appendLog(dir, { kind: "oom-retry", at: "2026-12-02T22:45:00Z" });
  assert.equal(recentRustTestForecastMisses(dir, Date.parse("2026-12-01T22:45:00Z")), 2);
});

test("a drained landing step clears even subthreshold growth at once and admits the next step at the floor", t => {
  const dir = testScratch(t, "drained-landing-growth");
  const MiB = 2 ** 20;
  const run: StartedJob = {
    version: STARTED_VERSION, id: "landing-run", rank: "landing", what: "landing gate", key: null,
    owner: me, measure: { cgroup: "/fixture/landing" }, peakBytes: null, toCome: 96 * MiB, since: "2026-12-01T20:41:08Z",
  };
  writeStarted(dir, run);
  const landing = waiter("next-step", "landing", 1);
  const decide = () => decideStart(landing, [], machine({
    availableBytes: START_FLOOR_BYTES, landingChargeBytes: GiB,
    growth: startedGrowth(dir, { cgroupCharge: () => 0, processCharge: () => 0, wallNow: () => 0 }, () => true),
  }));
  const at = (toCome: number) => ({ ...run, toCome });
  assert.equal(publishRunGrowth(dir, at(24 * MiB), at(96 * MiB), false) !== null, true, "one large sampled change publishes");
  assert.equal(publishRunGrowth(dir, at(8 * MiB), at(24 * MiB), false) !== null, false, "small samples stay batched");
  assert.equal(publishRunGrowth(dir, at(0), at(24 * MiB), false) !== null, false, "a periodic sample still obeys the threshold");
  assert.equal(decide().growthBytes, 24 * MiB);
  assert.equal(decide().start, false);
  assert.equal(publishRunGrowth(dir, at(0), at(24 * MiB), true) !== null, true, "one write retires the drained step's growth");
  assert.equal(readStarted(dir)[0]?.toCome, 0);
  assert.equal(decide().start, true);
  assert.equal(publishRunGrowth(dir, at(0), at(0), true) !== null, false, "nothing is written when another drain leaves the total unchanged");
  leaveStarted(dir, run.id);
  assert.equal(decide().start, true, "with no started landing job, the floor admits");
});

test("everyone behind a head held by growth is held too: the head counts no more growth than they do", () => {
  const growth = [growing("survey", "agent", 10 * GiB)];
  const head = waiter("head", "agent", 1), behind = waiter("behind", "full-check", 2);
  const observation = machine({ availableBytes: 12 * GiB, landingP90Bytes: 0, growth });
  assert.equal(decideStart(head, [head, behind], observation).start, false);
  assert.equal(decideStart(behind, [behind], observation).start, false, "alone, the lower rank counts at least as much");
});

test("a job that has run OWN_RUN_AGE_MS counts at most the most it held, plus the margin, less its charge; before that its key's peak", () => {
  const MiB = 2 ** 20, job = { peakBytes: 6 * GiB, toCome: null, sampledPeak: 1400 * MiB };
  // bench-session on 12-29: a 6.1 GiB key, 1.4 GiB at most in 3.5 hours, 0.2 GiB now.
  assert.equal(jobGrowth(job, 200 * MiB, OWN_RUN_AGE_MS - 1), 6 * GiB - 200 * MiB, "young: its key's peak less its charge");
  assert.equal(jobGrowth(job, 200 * MiB, OWN_RUN_AGE_MS), Math.ceil((1 + OWN_RUN_MARGIN) * 1400 * MiB) - 200 * MiB, "its own run's most, plus the margin");
  assert.equal(jobGrowth(job, 200 * MiB), 6 * GiB - 200 * MiB, "an age not given is a young job's");
  // Never above its key's peak less its charge, and never below zero.
  assert.equal(jobGrowth({ ...job, sampledPeak: 5 * GiB + 512 * MiB }, 5 * GiB, 2 * OWN_RUN_AGE_MS), GiB);
  assert.equal(jobGrowth({ ...job, sampledPeak: undefined }, 0, 2 * OWN_RUN_AGE_MS), 0, "a long run that never held anything counts nothing more");
  // Controls: a refuted peak, an unmeasured key and a published figure keep their rules at any age.
  assert.equal(jobGrowth({ peakBytes: 10 * GiB, toCome: null, sampledPeak: 12 * GiB }, 4 * GiB, 2 * OWN_RUN_AGE_MS), 8 * GiB);
  assert.equal(jobGrowth({ peakBytes: null, toCome: null }, 4 * GiB, 2 * OWN_RUN_AGE_MS), GiB);
  assert.equal(jobGrowth({ peakBytes: 10 * GiB, toCome: 2 * GiB }, 0, 2 * OWN_RUN_AGE_MS), 2 * GiB);
  // The register's age is its registration's: since, against the host's wall clock.
  assert.equal(jobAge({ since: new Date(0).toISOString() }, OWN_RUN_AGE_MS), OWN_RUN_AGE_MS);
  assert.equal(jobAge({ since: new Date(OWN_RUN_AGE_MS).toISOString() }, 0), 0, "a clock behind the stamp is no age");
});

test("a started job's growth is its measured peak less its charge; never measured, a quarter of its charge; published, its holder's figure", () => {
  assert.equal(jobGrowth({ peakBytes: 10 * GiB, toCome: null }, 3 * GiB), 7 * GiB);
  assert.equal(jobGrowth({ peakBytes: 10 * GiB, toCome: null }, 11 * GiB), 11 * GiB / 4, "past its peak, it has refuted it: never measured");
  assert.equal(jobGrowth({ peakBytes: null, toCome: null }, 4 * GiB), GiB, "no history: a quarter of what it holds");
  assert.equal(jobGrowth({ peakBytes: 10 * GiB, toCome: 2 * GiB }, 0), 2 * GiB, "a gate run's own figure stands");
  // A gate run's figure over its running steps (step-scheduling.ts's partsToCome).
  assert.equal(partsToCome([{ peak: undefined, charge: GiB }]), GiB / 4, "a step never measured: its live margin");
  assert.equal(partsToCome([{ peak: 8 * GiB, charge: 3 * GiB }]), 5 * GiB, "a measured step: its peak less its charge");
  assert.equal(partsToCome([{ peak: 8 * GiB, charge: 9 * GiB }, { peak: undefined, charge: 2 * GiB }]), 9 * GiB / 4 + GiB / 2,
    "summed over the steps; a step past its peak counts as never measured");
});

/** The machine's PSI as an owned capability reads it, at `full` avg10. */
const psi = (full: number) => {
  const resource = (avg10: number) => ({ some: { avg10, totalUsec: 0 }, full: { avg10, totalUsec: 0 } });
  return { identity: "machine", resources: { cpu: resource(0), memory: resource(full), io: resource(0) } };
};
const reading = (availableBytes: number, full = 0) => ({ availableKiB: availableBytes / 1024,
  pressure: { kind: "fixed" as const, ownGroup: "/fixture-runner", machine: psi(full), default: psi(0) } });
type Job = { what: string; rank: Waiter["rank"]; peak: number | null; used: number; toCome?: number };

/** Each started job is measured as a cgroup of its own, whose charge the test sets by name. */
const groupOf = (what: string) => `/jobs/${what.replace(/[^a-z0-9]+/gi, "-")}`;
const charges = (used: ReadonlyMap<string, number>) => ({
  cgroupCharge: (group: string) => [...used].find(([what]) => groupOf(what) === group)?.[1] ?? 0,
  processCharge: () => 0,
  wallNow: () => 0,
});

/** The line in `memory`'s owned directory: the machine as the owned reading says, the started jobs' charges as `used` says. */
function line(memory: string, used: Map<string, number>, initial: Parameters<typeof ownMemory>[1] = reading(64 * GiB)) {
  const env = ownMemory(memory, initial), dir = env.NTS_MEMORY_LEDGER, host = hostObservations(env);
  const growth = () => startedGrowth(dir, charges(used));
  /** Waits in the line for `job` and registers it once it starts; resolves to its release. */
  const start = async (job: Job, options: { report?: (line: string) => void; signal?: AbortSignal; joint?: JointAdmission } = {}) => {
    used.set(job.what, job.used);
    const id = randomUUID();
    const entry: StartedJob = { version: STARTED_VERSION, id, rank: job.rank, what: job.what, key: null, owner: me, measure: { cgroup: groupOf(job.what) },
      peakBytes: job.peak, toCome: job.toCome ?? null, since: new Date().toISOString() };
    await admitLive({ rank: job.rank, what: job.what, dir, host, id, everyMs: 5, report: options.report ?? (() => {}), commit: () => writeStarted(dir, entry),
      observe: () => liveObservation(host, dir, growth), ...(options.signal ? { signal: options.signal } : {}), ...(options.joint ? { joint: options.joint } : {}) });
    return { id, entry, release: () => leaveStarted(dir, id) };
  };
  return { env, dir, host, growth, start, read: (fields: Parameters<typeof ownMemory>[1]) => ownMemory(memory, fields) };
}

/** Starts each job with the room to start. */
async function startAll(t: TestContext, l: ReturnType<typeof line>, jobs: readonly Job[]) {
  const held: { release(): void }[] = [];
  for (const job of jobs) { const started = await l.start(job); t.after(() => started.release()); held.push(started); }
  return held;
}

/**
 * Whether `job` waits in `l` on the reading it holds now: it is withdrawn
 * once it is seen waiting, or released once it starts.
 */
async function waitsOrStarts(l: ReturnType<typeof line>, job: Job) {
  const abort = new AbortController(), lines: string[] = [];
  const outcome = l.start(job, { signal: abort.signal, report: line => lines.push(line) }).then(held => { held.release(); return "starts" as const; }, () => "withdrawn" as const);
  const seen = await Promise.race([outcome, waitFor(`${job.what} to wait or start`, () => lines.some(line => line.includes(`${job.what} waits`))).then(() => "waits" as const)]);
  abort.abort(new Error("the replay has seen it"));
  await outcome;
  return { seen, lines };
}

const logRecords = (dir: string) => readdirSync(join(dir, LOG_DIR)).flatMap(day => readFileSync(join(dir, LOG_DIR, day), "utf8").trim().split("\n").map(line => JSON.parse(line)));

test("nested growth shares the parent's admission and serializes sibling changes", async t => {
  const root = testScratch(t, "nested-growth"), memory = join(root, "memory");
  const group = hostObservations({}).ownCgroup();
  const env = ownMemory(memory, { ...reading(8 * GiB), resident: { kind: "fixed", defaultBytes: GiB } });
  const dir = env.NTS_MEMORY_LEDGER, host = hostObservations(env), id = newJobId(dir);
  const parent: StartedJob = { version: STARTED_VERSION, id, rank: "agent", what: "parent", key: "test-parent",
    owner: me, measure: { cgroup: group }, peakBytes: 6 * GiB, toCome: null, since: new Date().toISOString() };
  writeStarted(dir, parent);
  const view = () => {
    assert.deepEqual(readStarted(dir).map(entry => entry.id), [id]);
    assert.deepEqual(readLine(dir, alive), []);
    const { bytes, excess } = effectiveJobGrowth(dir, parent, host, GiB);
    return [bytes / GiB, excess / GiB];
  };
  for (const order of [[0, 1], [1, 0]]) {
    const [first, second] = await Promise.all([6, 3].map(need =>
      claimNestedGrowth(dir, id, host, { what: "child " + need, toCome: need * GiB })));
    assert.ok(first && second);
    assert.deepEqual(view(), [9, 4]);
    const claims = [first, second];
    await claims[order[0]!]!.release();
    assert.deepEqual(view(), order[0] === 0 ? [5, 0] : [6, 1]);
    await claims[order[1]!]!.release();
    assert.deepEqual(view(), [5, 0]);
  }
  leaveStarted(dir, id);
});

// #1802: on 12-25 a corpus HIR comparison wrapped in `admit.ts --key
// hir-compare` recorded its children's summed forecasts as its key's peak,
// and each run's children then forecast that sum: 1.2, 5.1, 20.6, 82.9 and
// 331.8 GiB on a 31 GiB machine, which held the line for up to 48 minutes.
/** `count` idle child processes of this test, each its own process tree, and their end. */
function idleChildren(t: TestContext, count: number): number[] {
  const children = Array.from({ length: count }, () => spawn(process.execPath, ["-e", "process.stdin.resume()"], { stdio: ["pipe", "ignore", "ignore"] }));
  t.after(async () => { await Promise.all(children.map(child => { const ended = once(child, "exit"); child.stdin!.end(); return ended; })); });
  return children.map(child => child.pid!);
}

test("a parent's recorded peak is what it measured, never its nested children's summed forecasts", async t => {
  const root = testScratch(t, "nested-forecast-not-recorded");
  // Every process charges 1 GiB: the parent's tree holds itself and its four children.
  const env: NodeJS.ProcessEnv = { ...ownMemory(join(root, "memory"), { resident: { kind: "fixed", defaultBytes: GiB } }) };
  assert.equal(recordJobPeak("probe-case", 8 * GiB, env, hostObservations(env)), undefined);
  const children = idleChildren(t, 4);
  const outer = await admitJob({ key: "probe-corpus", what: "probe corpus" }, { env, report: () => {} });
  const nested = await Promise.all(children.map((pid, at) => admitJob({ key: "probe-case", what: `probe case ${at}` }, { env, measure: { tree: pid }, report: () => {} })));
  const misses = logRecords(lineDir(env)).filter(record => record.kind === "nested-forecast-miss" && record.id === outer.id);
  for (const job of nested) { job.release(); await job.closed; }
  outer.release(); await outer.closed;
  const demand = Math.max(...misses.map(record => record.peak_bytes as number));
  assert.ok(demand >= 4 * 7 * GiB, `the four children's forecasts exceed the parent's: ${gib(demand)}, logged as a forecast miss`);
  const recorded = readCostHistory(historyFile(env)).jobs.get("probe-corpus")?.observations.map(row => row.peak);
  assert.equal(recorded?.length, 1);
  assert.ok(recorded![0]! < 8 * GiB, `the parent records what its sampler measured (${gib(recorded![0]!)}), not the ${gib(demand)} its children forecast`);
  assert.ok((keyForecast("probe-corpus", env, hostObservations(env)).peakBytes ?? Infinity) < 8 * GiB, "so its next run forecasts what it held");
});

/** An idle child of this test with an idle child of its own: the pids of both, and their end. */
async function idleFamily(t: TestContext): Promise<{ child: number; grandchild: number }> {
  const child = spawn(process.execPath, ["-e", `const c=require("node:child_process").spawn(process.execPath,["-e","process.stdin.resume()"],{stdio:["pipe","ignore","ignore"]});
process.stdout.write(c.pid+"\\n");process.stdin.on("end",()=>c.stdin.end());process.stdin.resume();`], { stdio: ["pipe", "pipe", "ignore"] });
  t.after(async () => { const ended = once(child, "exit"); child.stdin!.end(); await ended; });
  const [line] = await once(child.stdout!, "data") as [Buffer];
  return { child: child.pid!, grandchild: Number(String(line).trim()) };
}

test("one job of its parent's key inside it is the parent's own work, however deep; a concurrent sibling of that key is refused by name", async t => {
  const root = testScratch(t, "same-key-nesting");
  const memory = ownMemory(join(root, "memory"), { resident: { kind: "fixed", defaultBytes: GiB } });
  const env: NodeJS.ProcessEnv = { ...memory };
  assert.equal(recordJobPeak("hir-compare", 2 * GiB, env, hostObservations(env)), undefined);
  const family = await idleFamily(t);
  const [sibling] = idleChildren(t, 1);
  const outer = await admitJob({ key: "hir-compare", what: "corpus wrapper" }, { env, report: () => {} });
  const dir = lineDir(env), host = hostObservations(env);
  const growth = () => effectiveJobGrowth(dir, readStarted(dir).find(job => job.id === outer.id)!, host, 0);
  try {
    // An entry executing itself again, and that run's own re-entry: one job going deeper, claiming nothing.
    const reentry = await admitJob({ key: "hir-compare", what: "hir-compare runtime/node/fs" }, { env, measure: { tree: family.child }, report: () => {} });
    const deeper = await admitJob({ key: "hir-compare", what: "its own re-entry" }, { env, measure: { tree: family.grandchild }, report: () => {} });
    assert.deepEqual([reentry.inherited, deeper.inherited], [true, true]);
    assert.equal(growth().excess, 0, "the parent's forecast covers its own work");
    await assert.rejects(admitJob({ key: "hir-compare", what: "hir-compare runtime/node/os" }, { env, measure: { tree: sibling! }, report: () => {} }),
      (error: Error) => error instanceof SameKeyNesting
        && error.message === `hir-compare runtime/node/os: --key hir-compare would be a second concurrent job of key hir-compare inside started job ${outer.id} (corpus wrapper), `
          + "beside hir-compare runtime/node/fs; a key's peak describes one job of it: give the outer job a key of its own");
    // admit.ts refuses it the same way, with admit's own status.
    const refused = spawnTest(process.execPath, [fileURLToPath(new URL("./admit.ts", import.meta.url)), "--key", "hir-compare", "--what", "nested admit", "--", "true"],
      { env: { ...fixtureEnvironment(t, memory), [JOB_ENV]: outer.id }, encoding: "utf8" });
    assert.equal(refused.status, 125, refused.stderr);
    assert.match(refused.stderr, /nested admit: --key hir-compare would be a second concurrent job of key hir-compare inside started job \S+ \(corpus wrapper\), beside hir-compare runtime\/node\/fs/);
    // A job of another key still runs beside it.
    const other = await admitJob({ key: "hir-bodies", what: "bodies" }, { env, measure: { tree: sibling! }, report: () => {} });
    assert.equal(other.inherited, true);
    for (const job of [other, deeper, reentry]) { job.release(); await job.closed; }
    // One at a time is one job at a time: the next case runs once the last has ended.
    const next = await admitJob({ key: "hir-compare", what: "hir-compare runtime/node/os" }, { env, measure: { tree: sibling! }, report: () => {} });
    assert.equal(next.inherited, true);
    next.release(); await next.closed;
  } finally { outer.release(); await outer.closed; }
  assert.deepEqual(logRecords(dir).filter(record => record.kind === "nested-forecast-miss" && record.id === outer.id), [], "its own work is no forecast miss");
  const peaks = readCostHistory(historyFile(env)).jobs.get("hir-compare")!.observations.map(row => row.peak);
  assert.equal(peaks.length, 2);
  // Its tree held this process, the family's two, the sibling and the refused admit.ts, at 1 GiB each.
  assert.ok(peaks[1]! <= 5 * GiB, `the wrapper records what it held (${gib(peaks[1]!)}), never its children's forecasts`);
});

test("a peak above the machine's memory is refused at record, ignored by a forecast and named by --status", t => {
  const root = testScratch(t, "impossible-peak");
  const env: NodeJS.ProcessEnv = { ...ownMemory(join(root, "memory"), { availableKiB: 8 * 1024 * 1024, totalKiB: 16 * 1024 * 1024 }) };
  const line = lineDir(env), own = historyFile(env), other = join(root, "other", "gate-costs", COST_HISTORY_NAME);
  mkdirSync(join(root, "other"), { recursive: true });
  // Rows an older revision recorded: a measured 2 GiB, then a 40 GiB forecast.
  assert.equal(writeCostHistory(own, { jobs: [{ key: "hir-compare", peak: 2 * GiB }, { key: "hir-compare", peak: 40 * GiB }] }), undefined);
  assert.equal(writeCostHistory(other, { jobs: [{ key: "local-gate", peak: 30 * GiB }, { key: "hir-compare", peak: 3 * GiB }] }), undefined);
  for (const file of [own, other]) assert.equal(shareHistory(line, file), undefined);
  assert.deepEqual(keyForecast("hir-compare", env, hostObservations(env)), { peakBytes: 2 * GiB, borrowed: [] }, "the tree's own possible peak, not its impossible one");
  assert.deepEqual(keyForecast("local-gate", env, hostObservations(env)), { peakBytes: null, borrowed: [] }, "a borrowed impossible peak is no forecast either");
  const before = readFileSync(own, "utf8");
  assert.equal(recordJobPeak("hir-compare", 17 * GiB, env, hostObservations(env)), "17.0 GiB is above the machine's 16.0 GiB: no job can have held it");
  assert.equal(readFileSync(own, "utf8"), before, "a refused peak writes nothing");
  assert.equal(recordJobPeak("hir-compare", 16 * GiB, env, hostObservations(env)), undefined, "the machine's whole memory is possible");
  const status = lineStatus(env, null);
  assert.deepEqual(status.impossible_peaks.sort((a, b) => a.peak_bytes - b.peak_bytes), [
    { history: other, key: "local-gate", peak_bytes: 30 * GiB }, { history: own, key: "hir-compare", peak_bytes: 40 * GiB }]);
  assert.match(describeStatus(status), /impossible peaks ignored \(above the machine's 16\.0 GiB\) \(2\):\n    (local-gate 30\.0 GiB|hir-compare 40\.0 GiB) in /);
});

test("parent claims name a missing, foreign, stale, dead, or non-ancestor start", t => {
  const root = testScratch(t, "nested-identity"), dir = join(root, "line"), other = join(root, "other");
  const id = newJobId(dir);
  const reason = (line: string, value: string | undefined) => parentClaim(line, value).reason;
  assert.match(reason(dir, undefined)!, /missing/);
  assert.match(reason(other, id)!, /foreign line/);
  assert.match(reason(dir, id)!, /stale/);
  const job: StartedJob = { version: STARTED_VERSION, id, rank: "agent", what: "parent", key: "test-parent", owner: me,
    measure: { cgroup: "/unrelated-job.slice" }, peakBytes: null, toCome: null, since: new Date().toISOString() };
  writeStarted(dir, job);
  assert.match(reason(dir, id)!, /not an ancestor/);
  writeStarted(dir, { ...job, owner: { ...me, start: "not-current" } });
  assert.match(reason(dir, id)!, /dead parent/);
});

test("overlapping gate, oracle and census measures fold at each level", async t => {
  const root = testScratch(t, "nested-meter-tree"), memory = ownMemory(join(root, "memory"), reading(8 * GiB));
  const dir = memory.NTS_MEMORY_LEDGER, host = hostObservations(memory), id = newJobId(dir);
  const { slice, group } = fixtureToolingSlice(t);
  const unit = "nts-1101-meters-" + randomUUID(), ready = join(root, "ready"), finish = join(root, "finish");
  const env = fixtureEnvironment(t, memory);
  const payload = generatedJavaScript(`
import {existsSync} from "node:fs";
import {spawn} from "node:child_process";
import {once} from "node:events";
import {durableRecord} from ${JSON.stringify(new URL("./durable-record.ts", import.meta.url).href)};
import {waitFor} from ${JSON.stringify(new URL("./test-wait.ts", import.meta.url).href)};
const workers = [0,1].map(() => spawn(process.execPath, ["-e", "process.stdin.resume()"], {stdio:["pipe","ignore","ignore"]}));
const exits = workers.map(worker => once(worker,"exit"));
durableRecord(${JSON.stringify(ready)}, {oracle:process.pid, workers:workers.map(worker=>worker.pid)});
await waitFor("meter tree release",()=>existsSync(${JSON.stringify(finish)}));
for(const worker of workers)worker.stdin.end();
await Promise.all(exits);
`);
  const child = startTestUnit(["--unit=" + unit, "--collect", "--wait", "--pipe", "--quiet", ...toolingSliceArgs({ NTS_TOOLING_SLICE: slice }, "agent"),
    process.execPath, "--input-type=module", "-e", payload], { env });
  const parent: StartedJob = { version: STARTED_VERSION, id, rank: "agent", what: "parent", key: "meter-root",
    owner: me, measure: { cgroup: "/" }, peakBytes: 2 * GiB, toCome: null, since: new Date().toISOString() };
  writeStarted(dir, parent);
  const claims: NonNullable<Awaited<ReturnType<typeof claimNestedGrowth>>>[] = [];
  const claim = async (what: string, measure: NonNullable<Parameters<typeof claimNestedGrowth>[3]["measure"]>, need: number) => {
    const active = await claimNestedGrowth(dir, id, host, { what, measure, toCome: need * GiB });
    assert.ok(active);
    claims.push(active);
    return active;
  };
  const remaining = () => effectiveJobGrowth(dir, parent, host, 0).bytes / GiB;
  try {
    await waitFor("oracle and workers in the gate step's scope", () => existsSync(ready), { stopped: child.stopped });
    const { oracle, workers: [first, second] } = JSON.parse(readFileSync(ready, "utf8"));
    await claim("gate step", { cgroup: group }, 4);
    await claim("oracle entry", { tree: oracle }, 6);
    assert.equal(remaining(), 6);
    await claim("census worker", { tree: first }, 9);
    assert.equal(remaining(), 9);
    await claim("same census meter", { tree: first }, 3);
    assert.equal(remaining(), 9);
    const sibling = await claim("disjoint worker", { tree: second }, 5);
    assert.equal(remaining(), 14);
    await sibling.release();
    assert.equal(remaining(), 9);
    writeFileSync(finish, "");
    const result = await child.ended;
    assert.equal(result.status, 0, result.stdout + result.stderr);
  } finally {
    await Promise.all(claims.map(active => active.release()));
    leaveStarted(dir, id);
    testUserManager("systemctl", ["stop", unit], { env });
    await child.ended;
  }
});

test("a departed owner leaves its populated slice charged until it drains", async t => {
  const root = testScratch(t, "nested-orphan"), memory = ownMemory(join(root, "memory"), {
    ...reading(8 * GiB), resident: { kind: "fixed", defaultBytes: GiB },
  });
  const dir = memory.NTS_MEMORY_LEDGER, host = hostObservations(memory), id = newJobId(dir);
  const { slice, group } = fixtureToolingSlice(t);
  const unit = "nts-1101-orphan-" + randomUUID();
  const ready = join(root, "ready"), finish = join(root, "finish");
  const admission = new URL("./live-admission.ts", import.meta.url).href;
  const publish = generatedJavaScript(`
import {processIdentity,STARTED_VERSION,writeStarted,claimNestedGrowth} from ${JSON.stringify(admission)};
import {hostObservations} from ${JSON.stringify(new URL("./host-observations.ts", import.meta.url).href)};
const dir=${JSON.stringify(dir)},id=${JSON.stringify(id)};
writeStarted(dir,{version:STARTED_VERSION,id,rank:"agent",what:"orphaned job",key:"orphan-probe",
  owner:processIdentity(process.pid),measure:{cgroup:${JSON.stringify(group)}},drain:true,
  peakBytes:6*2**30,toCome:null,since:new Date().toISOString()});
await claimNestedGrowth(dir,id,hostObservations(),{what:"interrupted nested claim",toCome:8*2**30});
`);
  const payload = generatedJavaScript(`
import assert from "node:assert/strict";
import {existsSync,writeFileSync} from "node:fs";
import {spawnTest,waitFor} from ${JSON.stringify(new URL("./test-wait.ts", import.meta.url).href)};
const published=spawnTest(process.execPath,["--input-type=module","-e",${JSON.stringify(publish)}],{env:${testEnvironmentHandoff()},encoding:"utf8"});
assert.equal(published.status,0,published.stdout+published.stderr);
writeFileSync(${JSON.stringify(ready)},"");
await waitFor("orphaned work's release",()=>existsSync(${JSON.stringify(finish)}));
`);
  const env = fixtureEnvironment(t, memory);
  const child = startTestUnit(["--unit=" + unit, "--collect", "--wait", "--pipe", "--quiet", ...toolingSliceArgs({ NTS_TOOLING_SLICE: slice }, "agent"),
    ...Object.entries(memory).map(([name,value]) => `--setenv=${name}=${value}`),
    process.execPath, "--input-type=module", "-e", payload], { env });
  try {
    await waitFor("owner exits while its scope still runs", () => existsSync(ready), { stopped: child.stopped });
    assert.match(parentClaim(dir, id).reason!, /dead parent/);
    assert.deepEqual(startedGrowth(dir, host).map(({ id, bytes }) => [id, bytes]), [[id, 8 * GiB]]);
    writeFileSync(finish, "");
    const result = await child.ended;
    assert.equal(result.status, 0, result.stdout + result.stderr);
    await waitFor("the bound cgroup drains", () => readStarted(dir).length === 0);
  } finally {
    testUserManager("systemctl", ["stop", unit], { env });
    await child.ended;
  }
});

test("an oracle entry's cold capture uses its holder while unrelated jobs wait in FIFO order", async t => {
  if (process.platform !== "linux") { t.skip("Linux machine line and capture scope"); return; }
  const root = testScratch(t, "oracle-holder"), tree = join(root, "tree");
  const { slice } = fixtureToolingSlice(t);
  const launcher = fixtureEnvironment(t);
  const entry = join(tree, "tooling/gate/canonical-environment.ts");
  mkdirSync(tree);
  copyModuleClosure([fixtureInput(new URL("./canonical-environment.ts", import.meta.url), { dataNamespaces: {} })], tree);
  const { cache } = oracleWorkspaceFixture(t, tree, { mode: "private", coldInstall: true });

  const memoryDir = join(root, "memory"), available = 8 * GiB;
  const diskHeld = { freeBytes: 0, freeInodes: 2 ** 30 };
  const diskFree = { freeBytes: 2 ** 40, freeInodes: 2 ** 30 };
  const memory = ownMemory(memoryDir, { ...reading(available), disk: diskHeld });
  const dir = memory.NTS_MEMORY_LEDGER, host = hostObservations(memory);
  const capacity = new DiskCapacity({ env: memory, host });
  const key = "oracle-entry-tooling-gate-canonical-environment", history = historyFile(memory);
  assert.equal(writeCostHistory(history, { jobs: [{ key, peak: 7 * GiB }] }), undefined);
  const capture = join(root, "capture.json"), build = join(root, "build"), ready = join(root, "ready.json"), finish = join(root, "finish");
  const payload = join(root, "payload.mjs"), preload = join(root, "capture.mjs");
  const wait = JSON.stringify(new URL("./test-wait.ts", import.meta.url).href);
  const record = JSON.stringify(new URL("./durable-record.ts", import.meta.url).href);
  writeFileSync(preload, generatedJavaScript(`
import { existsSync } from "node:fs";
import { waitFor } from ${wait};
import { durableRecord } from ${record};
if (process.argv[2] === "--build" && process.argv[1]?.endsWith("/oracle-dependencies.ts")) {
  durableRecord(${JSON.stringify(capture)}, { pid: process.pid, job: process.env.NTS_MACHINE_JOB });
  await waitFor("capture charge sampled", () => existsSync(${JSON.stringify(build)}));
}
`));
  writeFileSync(payload, generatedJavaScript(`
import { existsSync } from "node:fs";
import { waitFor } from ${wait};
import { durableRecord } from ${record};
const capability = JSON.parse(process.env.NTS_ORACLE_DEPENDENCIES);
durableRecord(${JSON.stringify(ready)}, { job: process.env.NTS_MACHINE_JOB, sealed: Boolean(capability.seal) });
await waitFor("oracle payload release", () => existsSync(${JSON.stringify(finish)}));
`));
  const planned = gateEnvironment(hostEnvironment(launcher), { run: join(root, "run"), oracleRoot: tree, owned: {
    ...memory, ...cache.owned, [FIXTURE_ENVIRONMENT]: "1", NTS_TOOLING_SLICE: slice,
    NODE_OPTIONS: "--import=" + pathToFileURL(preload).href,
  } });
  const unit = "nts-oracle-holder-" + randomUUID();
  const command = [process.execPath, entry, "--oracle", payload];
  const running = startTestUnit([`--unit=${unit}`, "--collect", "--wait", "--pipe", "-p", "LimitCORE=0",
    ...toolingSliceArgs({ NTS_TOOLING_SLICE: slice }, "agent"),
    `--working-directory=${tree}`,
    ...Object.entries(planned.env).flatMap(([name, value]) => value === undefined ? [] : [`--setenv=${name}=${value}`]),
    "--", ...command], { env: launcher });
  const abort = new AbortController();
  const contenders: Promise<unknown>[] = [], order: string[] = [];
  const waiting = () => readLine(dir, alive);
  const options = { stopped: running.stopped };
  const queue = async (what: string, peakBytes: number) => {
    const pending = admitLive({ dir, host, rank: "agent", what, arrived: contenders.length, signal: abort.signal, everyMs: 5, report: () => {},
      forecast: { peakBytes, borrowed: [] },
      commit: () => { order.push(what); } });
    contenders.push(pending.catch(() => {}));
    await waitFor(what + " in line", () => waiting().some(job => job.what === what), options);
  };
  try {
    await waitFor("oracle capture's disk barrier", () => capacity.diskWaits().some(wait => wait.what === "oracle dependency capture"), options);
    const [holder] = readStarted(dir);
    assert.ok(holder);
    assert.equal(holder.key, key);
    assert.deepEqual(holder.measure, { tree: holder.owner.pid });
    assert.equal(startedJobCoversProcess(dir, holder.id, process.pid), false, "an unrelated process cannot borrow a live token");
    const parentBytes = 192 * 2 ** 20, captureBytes = 768 * 2 ** 20;
    ownMemory(memoryDir, { availableKiB: available / 1024, resident: {
      kind: "fixed", defaultBytes: 0, processes: { [holder.owner.pid]: parentBytes },
    } });
    await queue("earlier unrelated request", 4 * GiB);
    await queue("later unrelated request", GiB);
    const [head] = waiting();
    assert.ok(head);
    const held = decideStart(head, waiting(), liveObservation(host, dir));
    assert.equal(held.roomBytes, available - (7 * GiB - parentBytes));
    assert.equal(held.start, false);

    ownMemory(memoryDir, { availableKiB: available / 1024, disk: diskFree, wallClock: { kind: "fixed", now: contenders.length } });
    const captureWaiter = () => waiting().find(job => job.what === "oracle dependency capture");
    await waitFor("capture starts or re-enters the machine line", () => existsSync(capture) || captureWaiter() !== undefined, options);
    assert.equal(captureWaiter()?.pid, undefined,
      `capture re-entered the line behind ${waiting()[0]?.what} while holder pid ${holder.owner.pid} still blocked it`);
    const child = JSON.parse(readFileSync(capture, "utf8"));
    assert.equal(child.job, holder.id);
    assert.notEqual(child.pid, holder.owner.pid);
    assert.deepEqual(readStarted(dir).map(job => job.id), [holder.id]);
    ownMemory(memoryDir, { availableKiB: available / 1024, resident: {
      kind: "fixed", defaultBytes: 0, processes: { [holder.owner.pid]: parentBytes, [child.pid]: captureBytes },
    } });
    const wholePeak = parentBytes + captureBytes;
    await waitFor("holder's sampler includes capture charge", () => readStarted(dir)[0]?.sampledPeak === wholePeak, options);
    assert.deepEqual(order, []);
    writeFileSync(build, "");
    await waitFor("sealed oracle payload", () => existsSync(ready), options);
    assert.deepEqual(JSON.parse(readFileSync(ready, "utf8")), { job: holder.id, sealed: true });
    assert.deepEqual(waiting().map(job => job.what), ["earlier unrelated request", "later unrelated request"]);
    writeFileSync(finish, "");
    const result = await running.ended;
    assert.equal(result.status, 0, result.stdout + result.stderr);
    await Promise.all(contenders);
    assert.deepEqual(order, ["earlier unrelated request", "later unrelated request"]);
    assert.deepEqual(readStarted(dir), []);
    const costs = readCostHistory(history);
    assert.equal(costs.jobs.get(key)?.observations.at(-1)?.peak, wholePeak);
    assert.equal(costs.jobs.has("oracle-dependency-capture"), false);
    assert.deepEqual(logRecords(dir).filter(event => event.kind === "start").map(event => event.key ?? event.what),
      [key, "earlier unrelated request", "later unrelated request"]);

    const stale = spawnTest(command[0]!, command.slice(1), { cwd: tree, encoding: "utf8",
      env: { ...planned.env, [JOB_ENV]: holder.id } });
    assert.equal(stale.status, 0, stale.stdout + stale.stderr);
    assert.match(stale.stderr, /NTS_MACHINE_JOB .*stale or unknown start.*waiting in its own line/);
    assert.deepEqual(readStarted(dir), []);
  } finally {
    abort.abort();
    await Promise.all(contenders);
    testUserManager("systemctl", ["stop", unit], { env: launcher });
    await running.ended;
    removable(root);
  }
});

// The admitted jobs of the trial's counterfactual at 2026-11-29T07:14:20.299Z
// (~/.cache/nts-scratch/1144/trial-report/ledger.jsonl.gz, request 0a60dc74):
// each one's measured peak and its charge then. The trial recorded forecasts,
// each 1.25 times the measured peak it was sized from; these are those peaks.
const peakOf = (forecast: number) => Math.floor(forecast / 1.25);
const AT_07_14: readonly Job[] = [
  { what: "992 before-native-1", rank: "agent", peak: peakOf(7846494208), used: 1445888 },
  { what: "gate run 1108/survey/run", rank: "agent", peak: peakOf(26881773568), used: 12958474096 },
  { what: "inner loop: the tests", rank: "agent", peak: peakOf(3714056192), used: 622845952 },
  { what: "measurement bench-session", rank: "full-check", peak: peakOf(8359247872), used: 27533312 },
];
const toCome = (jobs: readonly Job[]) => jobs.map(job => [job.what, job.peak! - job.used]);

test("the trial's OOM replayed: #1167's start at 07:14:20Z waits for the started jobs' growth, and so does a second heavy start at 07:15:02Z", async t => {
  const root = testScratch(t, "live-admission-oom-replay"), memory = join(root, "memory");
  const used = new Map<string, number>(), l = line(memory, used);
  await startAll(t, l, AT_07_14);
  assert.deepEqual(l.growth().map(job => [job.what, job.bytes]).sort(), toCome(AT_07_14).sort(), "each one's measured peak less its charge");
  // 07:14:20.039Z: the line saw 4,802,867,200 bytes of MemAvailable and 0.43% full avg10.
  l.read(reading(4802867200, 0.43));
  const whole: Job = { what: "gate run 1167/runs/whole-first", rank: "agent", peak: null, used: 0 };
  const first = await waitsOrStarts(l, whole);
  assert.equal(first.seen, "waits", "the second heavy start waits");
  assert.match(first.lines.find(line => line.includes(`${whole.what} waits`))!,
    /still to come for 3 started jobs, most for gate run 1108\/survey\/run \(8\.0 GiB\)/, "the full check's bench, of a lower rank, is not counted");
  const counted = AT_07_14.filter(job => job.rank === "agent").reduce((sum, job) => sum + job.peak! - job.used, 0);
  assert.ok(4802867200 >= START_FLOOR_BYTES && 4802867200 - counted < START_FLOOR_BYTES, "the rule before #1199 started it; only the growth holds it");

  // Replayed as it happened: the run started; at 07:15:02.139Z its next step
  // (9 GiB measured) waited at 4,995,805,184 bytes available, with the charges
  // of the 07:15:02.252Z counterfactual (request e4c696dc).
  l.read(reading(64 * GiB));
  const run = await l.start({ ...whole, toCome: 0 });
  t.after(() => run.release());
  for (const [what, bytes] of [[whole.what, 171134976], ["992 before-native-1", 102326272], ["gate run 1108/survey/run", 9741792280], ["measurement bench-session", 58699776]] as const) used.set(what, bytes);
  l.read(reading(4995805184, 0.22));
  // A step start is the run's own decision in the line, committing its new figure.
  const step: Job = { what: "tests of gate run 1167/runs/whole-first", rank: "agent", peak: null, used: 0 };
  const second = await waitsOrStarts(l, step);
  assert.equal(second.seen, "waits", "its heavy step waits too");
  assert.match(second.lines.find(line => line.includes(`${step.what} waits`))!, /most for gate run 1108\/survey\/run \(11\.0 GiB\)/, "the survey, which had given back, has more to come");
  assert.equal(readLine(l.dir, alive).length, 0, "the withdrawn start left the line");
});

test("a light start beside one heavy job still starts, and says what it counted", async t => {
  const root = testScratch(t, "live-admission-light-start"), memory = join(root, "memory");
  const used = new Map<string, number>(), l = line(memory, used);
  const survey = AT_07_14[1]!;
  await startAll(t, l, [survey]);
  // 20 GiB available: 8.0 GiB still to come for the survey leaves 12 GiB of room.
  l.read(reading(20 * GiB));
  const light = await l.start({ what: "oracle dependency capture", rank: "agent", peak: GiB / 2, used: 0 });
  t.after(() => light.release());
  const record = logRecords(l.dir).find(row => row.kind === "start" && row.what === "oracle dependency capture")!;
  assert.deepEqual([record.growth_bytes, record.growth.map((job: AdmittedGrowth) => job.what)], [survey.peak! - survey.used, [survey.what]], "the start says what it counted");
  assert.equal(record.room_bytes, 20 * GiB - (survey.peak! - survey.used));
  assert.deepEqual(readStarted(l.dir).map(job => job.what).sort(), [survey.what, "oracle dependency capture"].sort(), "both are registered while they run");
});

test("a job that holds its measured peak stops counting, and one that ends counts nothing", async t => {
  const root = testScratch(t, "live-admission-at-peak"), memory = join(root, "memory");
  const used = new Map<string, number>(), l = line(memory, used);
  const survey = AT_07_14[1]!, native = AT_07_14[0]!;
  const [, nativeHeld] = await startAll(t, l, [survey, native]);
  l.read(reading(4802867200, 0.43));
  const whole: Job = { what: "gate run 1167/runs/whole-first", rank: "agent", peak: null, used: 0 };
  assert.equal((await waitsOrStarts(l, whole)).seen, "waits");
  used.set(survey.what, survey.peak!);
  assert.equal(l.growth().find(job => job.what === survey.what)?.bytes, 0, "at its measured peak, nothing more to come");
  used.set(survey.what, survey.peak! + GiB);
  assert.equal(l.growth().find(job => job.what === survey.what)?.bytes, Math.ceil((survey.peak! + GiB) / 4), "past it, it has refuted its peak: a quarter of what it holds");
  assert.equal((await waitsOrStarts(l, whole)).seen, "waits", "the other heavy job still has 5.8 GiB to come");
  used.set(survey.what, survey.peak!);
  nativeHeld!.release();
  assert.deepEqual(l.growth().map(job => job.what), [survey.what], "an ended job has gone from the line's count");
  const started = await l.start(whole);
  t.after(() => started.release());
});

test("a started job whose owner has gone is dropped from the register, and holds nobody", async t => {
  const root = testScratch(t, "live-admission-dead-owner"), memory = join(root, "memory");
  const used = new Map<string, number>(), l = line(memory, used);
  const ghost: StartedJob = { version: STARTED_VERSION, id: "ghost", rank: "agent", what: "crashed build", key: "crashed", owner: { ...me, start: "0" },
    measure: { cgroup: groupOf("crashed build") }, peakBytes: 40 * GiB, toCome: null, since: new Date().toISOString() };
  writeStarted(l.dir, ghost);
  assert.deepEqual(l.growth(), [], "its 40 GiB to come is not counted");
  assert.deepEqual(readdirSync(join(l.dir, "started")).filter(name => name.startsWith("ghost")), [], "its file is removed");
});

test("a burst's second heavy start sees the first ahead until its registration, then counts it: one start at a time under the line's lock", async t => {
  const root = testScratch(t, "live-admission-burst"), memory = join(root, "memory");
  const used = new Map<string, number>(), l = line(memory, used, reading(15 * GiB));
  // The line's lock held: A's line lets it start, and its registration cannot be written yet.
  const lock = lockLine(l.dir)!;
  const a = l.start({ what: "first heavy run", rank: "agent", peak: Math.floor(12.8 * GiB), used: 0 });
  await waitFor("A in the line", () => readLine(l.dir, alive).some(waiter => waiter.what === "first heavy run"));
  // B arrives a second later by the owned wall clock, so it is behind A in the line.
  l.read({ ...reading(15 * GiB), wallClock: { kind: "fixed", now: 1000 } });
  const abort = new AbortController(), lines: string[] = [];
  const outcome = l.start({ what: "second heavy run", rank: "agent", peak: Math.floor(12.8 * GiB), used: 0 }, { report: line => lines.push(line), signal: abort.signal })
    .then(held => { held.release(); return "started" as const; }, () => "withdrawn" as const);
  await waitFor("B to wait behind A", () => lines.some(line => line.includes("1 ahead of it, first first heavy run")));
  assert.deepEqual(readStarted(l.dir), [], "A has started in the line but is not registered yet; it holds its place");
  lock.release();
  const first = await a;
  t.after(() => first.release());
  assert.equal(readLine(l.dir, alive).some(waiter => waiter.what === "first heavy run"), false, "registered, A has left the line");
  await waitFor("B to count A's growth", () => lines.some(line => /still to come for 1 started job, most for first heavy run \(12\.8 GiB\)/.test(line)));
  abort.abort(new Error("seen"));
  assert.equal(await outcome, "withdrawn", "B never started into A's memory");
  assert.deepEqual(logRecords(l.dir).filter(row => row.kind === "start").map(row => row.what), ["first heavy run"], "A's start is recorded once it is registered, B's never");
});

test("a newer arrival ordered ahead of a started job (the same rank, an earlier stamp) still counts it: the line decides again under its lock", async t => {
  const root = testScratch(t, "live-admission-ordered-ahead"), memory = join(root, "memory");
  const used = new Map<string, number>(), l = line(memory, used, { ...reading(15 * GiB), wallClock: { kind: "fixed", now: 1000 } });
  const lock = lockLine(l.dir)!;
  const ask = (what: string) => {
    const lines: string[] = [], abort = new AbortController();
    const outcome = l.start({ what, rank: "agent", peak: Math.floor(12.8 * GiB), used: 0 }, { report: line => lines.push(line), signal: abort.signal })
      .then(held => { t.after(() => held.release()); return "started" as const; }, () => "withdrawn" as const);
    return { what, lines, abort, outcome };
  };
  // A alone is the head: its line lets it start, and its registration waits for the lock.
  const a = ask("first heavy run");
  await waitFor("A in the line", () => readLine(l.dir, alive).some(waiter => waiter.what === "first heavy run"));
  // B arrives later with an earlier stamp: it sorts ahead of A, so its line does not see A ahead, and A is not counted yet.
  l.read({ ...reading(15 * GiB), wallClock: { kind: "fixed", now: 0 } });
  const b = ask("second heavy run");
  await waitFor("B in the line, ahead of A", () => readLine(l.dir, alive)[0]?.what === "second heavy run");
  assert.ok(![a, b].some(job => job.lines.some(line => line.includes(" waits "))), "outside the lock both lines let them start");
  lock.release();
  await waitFor("one of them registered", () => readStarted(l.dir).length === 1);
  const registered = readStarted(l.dir)[0]!.what, other = registered === a.what ? b : a;
  await waitFor("the other to count the registered one's growth", () => other.lines.some(line => line.includes(`most for ${registered} (12.8 GiB)`)));
  assert.equal(readStarted(l.dir).length, 1, "decided again under the lock, the other never starts into its memory");
  other.abort.abort(new Error("seen"));
  assert.equal(await other.outcome, "withdrawn");
  assert.equal(await (other === a ? b : a).outcome, "started");
});

test("a measurement waits for its CPUs outside the line, keeping its place, and holds nobody behind it while it does", async t => {
  const root = testScratch(t, "live-admission-joint"), memory = join(root, "memory");
  const used = new Map<string, number>(), l = line(memory, used, reading(30 * GiB));
  let ready = false, free = false, tries = 0, asked = 0;
  const joint: JointAdmission = { ready: () => { asked++; return ready; }, acquire: () => { tries++; return free; } };
  const measured = l.start({ what: "a measurement", rank: "agent", peak: null, used: 0 }, { joint });
  await waitFor("its CPUs asked about more than once", () => asked >= 3);
  assert.equal(readLine(l.dir, alive).length, 0, "while its CPUs are not ready it is not in the line");
  const behind = await l.start({ what: "a full check's records", rank: "full-check", peak: null, used: 0 });
  t.after(() => behind.release());
  ready = true;
  const arrivals = new Set<number>();
  await waitFor("its CPUs asked for again after the line let it start", () => {
    for (const waiter of readLine(l.dir, alive)) if (waiter.what === "a measurement") arrivals.add(waiter.arrived);
    return tries >= 3;
  });
  assert.ok(arrivals.size <= 1, "it keeps its first arrival");
  free = true;
  const held = await measured;
  t.after(() => held.release());
  assert.equal(logRecords(l.dir).filter(row => row.kind === "start" && row.what === "a measurement").length, 1, "one start, recorded once registered");
});

function measurementLine(t: TestContext) {
  const root = testScratch(t, "live-admission-measurement");
  const { dir, host } = line(join(root, "memory"), new Map());
  const lock = join(root, "cpu-lock"), previous = process.env[LINE_ENV];
  assignTestValues(process.env, { [LINE_ENV]: dir });
  t.after(() => assignTestValues(process.env, { [LINE_ENV]: previous }));
  const measurement = (priority: Waiter["rank"], wait = true) => {
    const joint = measurementAdmission({ lock, priority, wait, quiet: false, report: () => {} });
    t.after(() => joint.close());
    return joint;
  };
  return { dir, host, lock, measurement };
}

test("a landing measurement retains priority while the agent holds the line lock", async t => {
  const { dir, host, measurement } = measurementLine(t);
  const agent = measurement("agent"), landing = measurement("landing");
  const order: string[] = [];
  const observation = machine({ availableBytes: 30 * GiB });
  let room = machine({ availableBytes: GiB });
  // Stage an agent that saw itself first before the landing published its ticket.
  const optimistic = lockLine(dir)!;
  try { assert.equal(agent.ready(), true); } finally { optimistic.release(); }

  const memoryWait = Promise.withResolvers<void>(), lockWait = Promise.withResolvers<void>();
  const sawBusy = Promise.withResolvers<void>(), agentWait = Promise.withResolvers<void>();
  const abort = new AbortController();
  let waits = 0, agentWaited = false;
  let agentStart: ReturnType<typeof admitLive> | undefined;
  const landingStart = admitLive({ rank: "landing", what: "landing", dir, host, joint: landing, signal: abort.signal,
    observe: () => room, report: () => {}, commit: () => order.push("landing"), wait: () => {
      switch (++waits) {
        case 1: return memoryWait.promise;
        case 2: sawBusy.resolve(); return lockWait.promise;
        default: assert.fail("the landing should start after the line lock is released");
      }
    } });
  try {
    assert.deepEqual(readLine(dir, alive).map(entry => entry.what), ["landing"]);
    const agentWaiter = waiter("agent", "agent", 0);
    const commit = lockLine(dir)!;
    try {
      room = observation;
      memoryWait.resolve();
      await Promise.race([sawBusy.promise, landingStart.then(() => assert.fail("the landing must encounter the held line lock"))]);

      // Reproduce the pending start from an agent that already passed its
      // optimistic CPU check. Main withdraws the landing before this read.
      if (decideStart(agentWaiter, readLine(dir, alive), observation).start) {
        assert.equal(agent.acquire(), true);
        order.push("agent");
        agent.close();
      }
    } finally { commit.release(); }

    if (order.length === 0) {
      // The landing is still parked after publishing its ticket. Drive the
      // real agent transaction and observe its CPU check before waking it.
      const readiness: boolean[] = [];
      agentStart = admitLive({ rank: "agent", what: "agent", dir, host, signal: abort.signal,
        joint: { ready: () => { const ready = agent.ready(); readiness.push(ready); return ready; },
          acquire: () => { assert.equal(order[0], "landing"); return agent.acquire(); } },
        observe: () => observation, report: () => {}, commit: () => order.push("agent"), wait: () => {
          assert.equal(agentWaited, false, "the agent waits once for the landing");
          agentWaited = true;
          return agentWait.promise;
        } });
      assert.deepEqual(readiness, [false], "the locked CPU check sees the newly published landing ticket");
      assert.deepEqual(readLine(dir, alive).map(entry => entry.what), ["landing"], "only the ready landing is in the line");
    }

    lockWait.resolve();
    await landingStart;
    landing.close();
    agentWait.resolve();
    await agentStart;
    assert.deepEqual(order, ["landing", "agent"], "mutex acquisition order");
  } finally {
    abort.abort();
    memoryWait.resolve();
    lockWait.resolve();
    agentWait.resolve();
    await Promise.allSettled([landingStart, agentStart]);
  }
});

test("a measurement can publish its ticket only while holding its line lock", t => {
  const { dir, lock, measurement } = measurementLine(t);
  const joint = measurement("agent");
  const tickets = measurementQueue(lock, dir);
  assert.throws(() => joint.ready(), /does not hold the machine's line/);
  assert.equal(existsSync(tickets), false);
  const held = lockLine(dir)!;
  try { assert.equal(joint.ready(), true); } finally { held.release(); }
  assert.equal(readdirSync(tickets).length, 1);
  assert.throws(() => joint.acquire(), /does not hold the machine's line/);
  assert.equal(existsSync(lock), false);
});

test("a no-wait CPU refusal releases the line lock and withdraws a memory waiter", async t => {
  const { dir, host, lock, measurement } = measurementLine(t);
  const joint = measurement("agent", false), holder = measurement("landing");
  const waiting = Promise.withResolvers<void>();
  const abort = new AbortController();
  const start = admitLive({ rank: "agent", what: "agent", dir, host, joint, signal: abort.signal,
    observe: () => machine({ availableBytes: GiB }), report: () => {}, wait: () => waiting.promise });
  try {
    assert.deepEqual(readLine(dir, alive).map(entry => entry.what), ["agent"]);
    const held = lockLine(dir)!;
    try {
      assert.equal(holder.ready(), true);
      assert.equal(holder.acquire(), true);
    } finally { held.release(); }
    const refused = assert.rejects(start, MeasurementBusy);
    waiting.resolve();
    await refused;
    assert.deepEqual(readLine(dir, alive), []);
    const released = lockLine(dir);
    assert.ok(released, "readiness threw without leaking the line lock");
    released.release();
    assert.equal(readFileSync(join(lock, "pid"), "utf8").trim(), String(process.pid), "the actual holder keeps its mutex");
  } finally {
    abort.abort();
    waiting.resolve();
    await start.catch(() => {});
  }
});

test("a gate run's published figure is what the line counts for it, and a new figure replaces it", async t => {
  const root = testScratch(t, "live-admission-run-to-come"), memory = join(root, "memory");
  const used = new Map<string, number>(), l = line(memory, used);
  const run = await l.start({ what: "gate run with a new step", rank: "agent", peak: 40 * GiB, used: GiB, toCome: GiB / 4 });
  t.after(() => run.release());
  assert.deepEqual(l.growth().map(job => job.bytes), [GiB / 4], "its own figure, not its key's peak less its charge");
  l.read(reading(5 * GiB));
  const beside = await l.start({ what: "an agent's tests", rank: "agent", peak: null, used: 0 });
  t.after(() => beside.release());
  writeStarted(l.dir, { ...run.entry, toCome: 3 * GiB });
  assert.equal(l.growth().find(job => job.what === "gate run with a new step")!.bytes, 3 * GiB);
});


test("a sampler's most-so-far beside a started entry is read with it, goes with it, and a late one after the job left is swept", t => {
  const dir = testScratch(t, "live-admission-sampled");
  const entry: StartedJob = { version: STARTED_VERSION, id: "job", rank: "agent", what: "a job", key: "fixture-job", owner: me, measure: { tree: process.pid },
    peakBytes: null, toCome: null, since: new Date().toISOString() };
  writeStarted(dir, entry);
  assert.equal(readStarted(dir)[0]!.sampledPeak, undefined, "nothing sampled yet");
  writeSampledPeak(dir, "job", 192 * 2 ** 20);
  assert.equal(readStarted(dir)[0]!.sampledPeak, 192 * 2 ** 20, "read with its entry");
  assert.equal(JSON.parse(readFileSync(join(dir, STARTED_DIR, "job.json"), "utf8")).sampledPeak, undefined, "never written in the entry, which only its holder writes");
  leaveStarted(dir, "job");
  assert.equal(existsSync(join(dir, STARTED_DIR, "job.peak")), false, "it goes with its entry");
  writeSampledPeak(dir, "job", 256 * 2 ** 20);
  assert.deepEqual(readStarted(dir), [], "a sampler's write after its job left names no job");
  assert.equal(existsSync(join(dir, STARTED_DIR, "job.peak")), false, "and is swept");
});

// ---------------------------------------------------------------------------
// A nested line keeps the landing's protection, and a started job past its
// forecast counts what it showed (the global OOMs of 21:19-21:23Z 12-03, #1357).
// ---------------------------------------------------------------------------

/** Five whole landings at `bytes` in `dir`'s log: its own p90. */
const landingHistory = (dir: string, bytes: number) => { for (let i = 0; i < 5; i++) recordRunPeak(dir, "landing", "landing run", bytes, null, () => {}, true); };
const tenth = (tenths: number) => Math.round(tenths * GiB / 10);

test("a full-check run's own line keeps the checking landing's kernel protection: the core's steps beside #1351's landing wait", t => {
  // As runs/core-731beeb08de0-20261203T210838Z/ledger logged it at 21:15:21Z:
  // the run's own line holds no landing peak, its landing slice held 0.6 GiB,
  // and its own gate run had 4.1 GiB still to come. The landing service had
  // raised the slice's memory.low to the machine line's 16.3 GiB p90.
  const ledger = testScratch(t, "live-admission-nested-landing");
  const state = { stat: STAT(tenth(6), 0, 0), full: 0, machineFull: 0, low: String(tenth(163)) };
  const host = { ...landingHost(state), memory: () => ({ availableBytes: tenth(216), totalBytes: 32 * GiB }) } as HostObservations;
  const core = [growing("gate run core-731beeb08de0", "culprit-search", tenth(41))];
  const step = waiter("gate-inputs", "culprit-search", 1);
  const observation = liveObservation(host, ledger, () => core);
  const held = decideStart(step, [], observation);
  assert.equal(held.start, false, "17.5 GiB without the landing; 1.8 GiB with it, below the floor");
  assert.equal(held.headroomBytes, tenth(163) - tenth(6), "the protection less what the landing's slice holds");
  assert.deepEqual([observation.landingP90Bytes, observation.landingProtectionBytes], [0, tenth(163)], "the run's own log has no landing; the kernel names its protection");
  // 21:18:51Z: the core's build started with 7.0 GiB available while the landing held 11.8 GiB.
  state.stat = STAT(tenth(118), 0, 0);
  const build = decideStart(waiter("build", "culprit-search", 2), [], liveObservation({ ...host, memory: () => ({ availableBytes: tenth(70), totalBytes: 32 * GiB }) },
    ledger, () => [growing("gate run core-731beeb08de0", "culprit-search", tenth(27))]));
  assert.equal(build.start, false);
  assert.ok(build.roomBytes < 0, "the landing's remaining 4.5 GiB and the core's 2.7 GiB exceed what was available");
  // Control: the same machine with no landing checking (memory.low released to zero) starts the step.
  state.low = "0"; state.stat = STAT(tenth(6), 0, 0);
  const control = decideStart(step, [], liveObservation(host, ledger, () => core));
  assert.deepEqual([control.headroomBytes, control.start], [0, true]);
  // The landing itself is never held by its own protection.
  state.low = String(tenth(163));
  assert.equal(decideStart(waiter("landing-step", "landing", 3), [], liveObservation(host, ledger, () => core)).start, true);
});

test("the kernel's and the line's readings of the landing's protection: the larger counts, never their sum", t => {
  const dir = testScratch(t, "live-admission-protection-max");
  landingHistory(dir, 16 * GiB);
  const state: { stat: string; full: number; machineFull: number; low: string; populated?: boolean } = { stat: STAT(GiB, 0, 0), full: 0, machineFull: 0, low: String(16 * GiB) };
  const host = landingHost(state);
  const headroom = () => landingHeadroom(liveObservation(host, dir, () => []), []);
  assert.equal(headroom(), 15 * GiB, "both present and equal: counted once");
  state.low = String(12 * GiB);
  assert.equal(headroom(), 15 * GiB, "the line's own p90 when larger");
  state.low = String(20 * GiB);
  assert.equal(headroom(), 19 * GiB, "the kernel's when larger");
  state.low = "0";
  assert.equal(headroom(), 15 * GiB, "a failed raise never takes the line's own headroom away");
  state.populated = false;
  assert.equal(headroom(), 0, "no landing seen and none protected: nothing kept");
  assert.equal(landingHeadroom(liveObservation(host, dir, () => []), [waiter("l", "landing", 1)]), 16 * GiB, "a waiting landing keeps its whole p90");
  state.low = "max";
  assert.equal(liveObservation(host, dir, () => []).landingProtectionBytes, Number.MAX_SAFE_INTEGER, "the kernel's `max`");
  state.low = "lots";
  const unread = liveObservation(host, dir, () => []);
  assert.deepEqual([unread.landingProtectionBytes, unread.landingP90Bytes], [0, 16 * GiB]);
  assert.match(unread.landingUnread!, /memory protection is not a size: "lots"/, "an unreadable protection is named");
});

test("the machine line counts kernel protection even for an idle landing slice", t => {
  const dir = testScratch(t, "live-admission-stale-protection"), bytes = 17989369856;
  const landing = rankGroup({ ownCgroup: () => "/fixture-runner" }, "landing");
  const memory = ownMemory(dir, {
    availableKiB: 8 * 2 ** 20,
    resident: { kind: "fixed", defaultBytes: 0, cgroups: { [landing]: 0 } },
    protection: { default: bytes },
  });
  const observation = liveObservation(hostObservations(memory), memory.NTS_MEMORY_LEDGER);
  assert.equal(observation.landingChargeBytes, null);
  const decision = decideStart(waiter("agent", "agent", 1), [], observation);
  assert.deepEqual([decision.start, decision.headroomBytes], [false, bytes]);
});

for (const writer of ["hidden", "late", "repeated"] as const) {
  test(`rank slice release verifies the ${writer} runtime writer against both layers and the kernel`, t => {
    const root = testScratch(t, "rank-slices-release"), bytes = 17989369856;
    const env = { XDG_CONFIG_HOME: join(root, "config"), XDG_RUNTIME_DIR: join(root, "runtime") };
    const runner = { ownCgroup: () => "/fixture-runner" };
    const parent = rankParentGroup(runner), landing = rankGroup(runner, "landing");
    const groups = new Map([[RANK_SLICE, parent], [RANK_SLICES.landing, landing]]);
    const dir = join(root, "memory");
    const memory = ownMemory(dir, { resident: { kind: "fixed", defaultBytes: 0, cgroups: { [parent]: 0, [landing]: 0 } } });
    const host = hostObservations(memory), shown = rankSliceProperties(0), cgroups: Record<string, number> = {};
    const setKernel = (unit: string, value: string) => {
      shown[unit]!.MemoryLow = value;
      cgroups[groups.get(unit)!] = Number(value);
      ownMemory(dir, { protection: { default: 0, cgroups } });
    };
    const writeLayer = (unit: string, layer: string, value: string) => {
      const dropInDir = join(layer, "systemd/user.control", `${unit}.d`);
      mkdirSync(dropInDir, { recursive: true });
      writeFileSync(join(dropInDir, "50-MemoryLow.conf"), `[Slice]\nMemoryLow=${value}\n`);
    };
    const dropIns = (unit: string) => rankMemoryLowDropIns(unit, env);
    for (const unit of groups.keys()) {
      const low = writer === "hidden" && unit === RANK_SLICES.landing ? "0" : String(bytes);
      writeLayer(unit, env.XDG_CONFIG_HOME, low);
      writeLayer(unit, env.XDG_RUNTIME_DIR, writer === "hidden" ? String(bytes) : "0");
      setKernel(unit, low);
    }

    let reads = 0, rewrites = 0;
    const run = ([command, ...args]: string[]) => {
      if (command === "show") {
        reads++;
        const stdout = Object.entries(shown).map(([unit, props]) => [
          `Id=${unit}`, `ControlGroup=${groups.get(unit) ?? ""}`, ...Object.entries(props).map(([name, value]) => `${name}=${value}`),
        ].join("\n")).join("\n\n");
        return { status: 0, stdout, stderr: "" };
      }
      const runtime = args[0] === "--runtime";
      const [unit, assignment] = runtime ? args.slice(1) : args;
      assert.ok(unit && assignment);
      const [name, value] = assignment.split("=");
      assert.equal(name, "MemoryLow");
      assert.equal(value, "0");
      writeLayer(unit, runtime ? env.XDG_RUNTIME_DIR : env.XDG_CONFIG_HOME, value);
      setKernel(unit, value);
      // Reproduce the historical writer after the last setter has applied and
      // before it replies. Runtime is already zero on the initial pass.
      if (unit === RANK_SLICES.landing && ((reads === 1 && !runtime && writer !== "hidden") ||
          (reads === 2 && runtime && writer === "repeated"))) {
        rewrites++;
        for (const slice of groups.keys()) {
          writeLayer(slice, env.XDG_RUNTIME_DIR, String(bytes));
          setKernel(slice, String(bytes));
        }
      }
      return { status: 0, stdout: "", stderr: "" };
    };
    const release = () => reconcileRankSlices(0, run, dropIns, host.cgroupMemoryLow);
    if (writer === "repeated") {
      assert.throws(release, /release did not settle: .*runtime drop-in .*50-MemoryLow.conf.*memory\.low=17989369856/);
      assert.equal(rewrites, 2, "one retry before the service reports the surviving write");
      return;
    }

    assert.deepEqual(release(), [...groups.keys()]);
    assert.equal(rewrites, writer === "late" ? 1 : 0);
    for (const [unit, group] of groups) {
      assert.equal(host.cgroupMemoryLow(group), 0);
      const layers = dropIns(unit);
      assert.deepEqual(layers.map(({ layer, value }) => [layer, value]), [["persistent", "0"], ["runtime", "0"]]);
      // Reload the manager from the control files and apply the reloaded
      // property to the owned kernel. Persistent takes precedence by name.
      const loaded = layers.find(layer => layer.layer === "persistent") ?? layers[0];
      setKernel(unit, loaded!.value);
      assert.equal(host.cgroupMemoryLow(group), 0);
    }
    assert.deepEqual(release(), [], "a subsequent idle reconciliation writes nothing");
  });
}

test("a started job past its key's peak counts what it has shown it holds, and the jobs beside it wait; a landing is not held", t => {
  // admit-status.txt at 21:23:34Z: the core held 12.4 GiB after 17.4 GiB at
  // most so far, against its key's single 13.5 GiB sample.
  const dir = testScratch(t, "live-admission-refuted-peak");
  const core: StartedJob = { version: STARTED_VERSION, id: "core-731beeb08de0", rank: "culprit-search", what: "full check run core-731beeb08de0", key: "full-check-core",
    owner: me, measure: { cgroup: "/fixture/core" }, peakBytes: tenth(135), toCome: null, since: "2026-12-03T21:08:54Z" };
  writeStarted(dir, core);
  const charge = { cgroupCharge: () => tenth(124), processCharge: () => 0, wallNow: () => 0 };
  const observe = () => machine({ availableBytes: tenth(85), growth: startedGrowth(dir, charge, () => true) });
  // Control: within its peak, the key's peak less the charge.
  writeSampledPeak(dir, core.id, tenth(130));
  assert.equal(startedGrowth(dir, charge, () => true)[0]!.bytes, tenth(135) - tenth(124));
  assert.equal(decideStart(waiter("agent", "agent", 1), [], observe()).start, true, "7.4 GiB of room");
  writeSampledPeak(dir, core.id, tenth(174));
  assert.equal(startedGrowth(dir, charge, () => true)[0]!.bytes, tenth(174) - tenth(124), "the most it held less its charge, not 1.1 GiB");
  const agent = decideStart(waiter("agent", "agent", 1), [], observe());
  assert.equal(agent.start, false);
  assert.ok(agent.roomBytes < START_FLOOR_BYTES && observe().availableBytes - agent.growthBytes - agent.headroomBytes === agent.roomBytes);
  assert.equal(decideStart(waiter("landing", "landing", 1), [], observe()).start, true, "a landing counts only landing growth");
  // Holding past its peak now, it counts as never measured: a quarter of its charge.
  assert.equal(jobGrowth({ ...core, sampledPeak: tenth(140) }, tenth(140)), Math.ceil(tenth(140) / 4));
});

test("a job started again under the same key never inherits its earlier run's most held", t => {
  const dir = testScratch(t, "live-admission-sampled-restart");
  const run = (id: string): StartedJob => ({ version: STARTED_VERSION, id, rank: "culprit-search", what: "full check run", key: "full-check-core",
    owner: me, measure: { cgroup: "/fixture/core" }, peakBytes: 10 * GiB, toCome: null, since: new Date().toISOString() });
  const charge = { cgroupCharge: () => 2 * GiB, processCharge: () => 0, wallNow: () => 0 };
  writeStarted(dir, run("first"));
  writeSampledPeak(dir, "first", 15 * GiB);
  assert.equal(startedGrowth(dir, charge, () => true)[0]!.bytes, 13 * GiB);
  leaveStarted(dir, "first");
  writeSampledPeak(dir, "first", 16 * GiB);
  writeStarted(dir, run("second"));
  const [second] = readStarted(dir);
  assert.deepEqual([second!.id, second!.sampledPeak], ["second", undefined], "its own start's id names its sampler's figure");
  assert.equal(startedGrowth(dir, charge, () => true)[0]!.bytes, 8 * GiB, "its key's peak less its charge");
});

test("a fixture's line keeps its own landing protection, never the host's, whatever its resident kind", t => {
  // A fixture with live resident sampling once read the host's landing slice
  // memory.low: while a real landing ran, 16.4 GiB, above the fixture's whole
  // 8 GiB, so selection-memory.test.ts's selection never started (#1357).
  const root = testScratch(t, "live-admission-owned-protection");
  const decide = (name: string, resident: HostObservationFixture["resident"], bytes: number) => {
    const host = hostObservations(ownMemory(join(root, name), { availableKiB: 8 * 2 ** 20, resident, protection: { default: bytes } }));
    const observation = liveObservation(host, join(root, name, "line"), () => []);
    return { observation, decision: decideStart(waiter("agent", "agent", 1), [], observation) };
  };
  // Fixed resident: the fixture names the landing slice among its own cgroups.
  const landing = rankGroup({ ownCgroup: () => "/fixture-runner" }, "landing");
  const fixed = { kind: "fixed" as const, defaultBytes: 0, cgroups: { [landing]: 0 }, members: { [landing]: { pids: [], unnamed: 0 } } };
  assert.equal(decide("fixed-protected", fixed, 16 * GiB).observation.landingProtectionBytes, 16 * GiB, "the fixture's own figure");
  assert.equal(decide("fixed-protected", fixed, 16 * GiB).decision.start, false, "above its whole room, it waits");
  assert.equal(decide("fixed-open", fixed, 0).decision.start, true);
  // Live resident: the landing slice is the host's, its protection still the fixture's.
  const live = { kind: "live" as const };
  const probe = hostObservations(ownMemory(join(root, "probe"), { resident: live }));
  const hostHasLanding = probe.cgroupChildren(rankParentGroup(probe)).includes(rankGroup(probe, "landing"));
  const owned = decide("live-protected", live, 16 * GiB), open = decide("live-open", live, 0);
  assert.equal(owned.observation.landingProtectionBytes, hostHasLanding ? 16 * GiB : 0, "the fixture's own figure on the host's slice");
  assert.equal(open.observation.landingProtectionBytes, 0, "whatever the host's landing holds");
  assert.equal(open.decision.start, true, "the host's landing protection never holds a fixture");
  // A capability that names no protection fails by name; the line's own p90 still stands.
  const capability = ownMemory(join(root, "bare"), { resident: fixed });
  writeFileSync(capability.NTS_HOST_OBSERVATIONS!, JSON.stringify({ ...JSON.parse(readFileSync(capability.NTS_HOST_OBSERVATIONS!, "utf8")), protection: undefined }));
  const bare = liveObservation(hostObservations(capability), join(root, "bare", "line"), () => []);
  assert.equal(bare.landingProtectionBytes, 0);
  assert.match(bare.landingUnread!, /host observation protection is missing/);
});

test("a live-resident fixture's line uses its owned landing charge beside a populated landing", t => {
  const dir = testScratch(t, "live-admission-owned-charge");
  const runner = { ownCgroup: () => "/fixture-runner" };
  const parent = rankParentGroup(runner), landing = rankGroup(runner, "landing"), child = `${landing}/check.scope`;
  const stat = STAT(5 * GiB, GiB / 2, GiB / 2, 8 * GiB);
  let present = true, members = "0\n";
  const cgroups = new CgroupObservations({
    inode: () => "1",
    children: group => group === parent && present ? [RANK_SLICES.landing] : group === landing ? ["check.scope"] : [],
    text: (group, file) => {
      if (file === "cgroup.procs") return group === child ? members : "";
      assert.deepEqual([group, file], [landing, "memory.stat"]);
      return stat;
    },
  });
  const capability = ownMemory(dir, { availableKiB: 8 * 2 ** 20, resident: { kind: "live" }, protection: { default: 8 * GiB }, landingChargeBytes: 2 * GiB });
  const host = { ...hostObservations(capability), ...runner,
    // Model the generic live-resident reads so this control also exercises main's path.
    cgroupChildren: cgroups.children.bind(cgroups), cgroupPopulation: cgroups.population.bind(cgroups), cgroupText: cgroups.text.bind(cgroups),
  };
  const observe = () => liveObservation(host, capability.NTS_MEMORY_LEDGER, () => []);
  const observation = observe(), decision = decideStart(waiter("agent", "agent", 1), [], observation);
  assert.deepEqual([decision.start, decision.headroomBytes], [false, 6 * GiB]);
  assert.equal(observation.landingChargeBytes, 2 * GiB);
  assert.equal(observation.landingUnread, undefined);

  // The live adapter keeps the former computation, including unnamed members in descendants.
  const live = hostObservations({}, undefined, cgroups);
  const population = host.cgroupPopulation(landing);
  assert.deepEqual(population, { pids: [], unnamed: 1 });
  assert.equal(live.landingCharge(landing), parseUnreclaimed(host.cgroupText(landing, "memory.stat")));
  assert.equal(live.landingCharge(landing), 6 * GiB);
  members = "";
  assert.equal(live.landingCharge(landing), null, "an empty landing slice");
  present = false;
  assert.equal(live.landingCharge(landing), null, "an absent landing slice");
  assert.equal(observe().landingChargeBytes, 2 * GiB, "owned charge survives a host landing's departure");

  ownMemory(dir, { availableKiB: 8 * 2 ** 20 });
  assert.equal(observe().landingChargeBytes, 2 * GiB, "memory updates keep the owned charge");
  ownMemory(dir, { landingChargeBytes: null });
  const absent = observe();
  assert.equal(absent.landingChargeBytes, null);
  assert.equal(absent.landingUnread, undefined, "explicit null is a reading");
  const file = capability.NTS_HOST_OBSERVATIONS, packet = JSON.parse(readFileSync(file, "utf8"));
  for (const resident of [packet.resident, { kind: "fixed", defaultBytes: 0 }]) {
    for (const landingChargeBytes of [undefined, "not bytes", -1, 0.5]) {
      writeFileSync(file, JSON.stringify({ ...packet, resident, landingChargeBytes }));
      const unread = observe();
      assert.equal(unread.landingChargeBytes, null);
      assert.match(unread.landingUnread!, /host observation landingChargeBytes is missing or invalid/);
    }
  }
});

// The 12-05 landing of e01ce058d5eb in the machine's line
// (~/.cache/nts-gate/admission-trial/live/2026-12-05.jsonl, lines 7427 and
// 7428). tooling, which the landing tree never measured (a landing narrows it,
// and a narrowed step's observations stay out of its history), started at
// 09:30:51.363Z beside its gate run's 11,221,705,288 bytes still to come.
// example-refusals asked 0.3 s later and counted the same figure: the new
// step's quarter of its charge of about nothing. Its eventual peak was
// 10.803 GiB. The full check's whole tooling runs had measured it per token;
// these are that history's token peaks (~/.cache/nts-full-check/target/gate-costs,
// read 2026-12-10).
const DECEMBER_5 = {
  runToCome: 11_221_705_288, p90: 18_250_346_496, protection: 18_250_465_280,
  tooling: { availableBytes: 18_129_539_072, landingChargeBytes: 770_732_032, room: 6_907_833_784 },
  next: { availableBytes: 17_810_362_368, landingChargeBytes: 936_099_840, room: 6_588_657_080 },
  toolingPeak: Math.round(10.803 * GiB), fullCheckTooling: [799_344_348, 799_059_771, 537_276_637, 783_418_047, 703_642_400],
};
/** tooling's slots (step-table.mjs): an elastic step's forecast is its token peak times them. */
const TOOLING_WIDTH = 15;

async function replayDecember5(t: TestContext, history: "full-check" | "none") {
  const root = testScratch(t, `december-5-${history}`), env = ownMemory(join(root, "memory")), dir = env.NTS_MEMORY_LEDGER;
  const tree = (name: string, observed: Parameters<typeof writeCostHistory>[1]) => {
    const file = join(root, name, "gate-costs", COST_HISTORY_NAME);
    mkdirSync(join(root, name), { recursive: true });
    assert.equal(writeCostHistory(file, observed), undefined);
    assert.equal(shareHistory(dir, file), undefined);
    return file;
  };
  // The landing tree: its whole steps measured, tooling never.
  const landing = tree("landing", { steps: [{ name: "records", memory: { unit: "step", peak: 1_451_036_728 } }] });
  const fullCheck = history === "full-check"
    ? tree("full-check", { steps: DECEMBER_5.fullCheckTooling.map(peak => ({ name: "tooling", memory: { unit: "token" as const, peak } })) }) : null;
  // What run.mjs's admissionForecast makes of tooling.
  const found = machinePeaks(landing, readCostHistory(landing), dir).step("tooling", { unit: "token", width: TOOLING_WIDTH });
  const forecast = { peakBytes: found === undefined ? null : found.peak, borrowed: found?.borrowed ?? [] };
  // The landing's gate run, registered with its running steps' growth.
  const run: StartedJob = { version: STARTED_VERSION, id: "gate-run", rank: "landing", what: "gate run e01ce058d5eb-1796462948491", key: null,
    owner: me, measure: { cgroup: "/fixture/landing-run" }, peakBytes: null, toCome: DECEMBER_5.runToCome, since: "2026-12-05T09:30:42.429Z" };
  writeStarted(dir, run);
  const growth = () => startedGrowth(dir, { cgroupCharge: () => 0, processCharge: () => 0, wallNow: () => 0 }, () => true);
  const observe = (at: typeof DECEMBER_5.tooling) => machine({ availableBytes: at.availableBytes, landingChargeBytes: at.landingChargeBytes,
    landingP90Bytes: DECEMBER_5.p90, landingProtectionBytes: DECEMBER_5.protection, growth: growth() });
  const host = hostObservations(env);
  // tooling's start commits the run's growth with tooling in it, at a charge of nothing yet.
  const started = await admitLive({ rank: "landing", what: "tooling of gate run e01ce058d5eb-1796462948491", dir, host, self: me, alive: () => true,
    report: () => {}, forecast, observe: () => observe(DECEMBER_5.tooling),
    commit: () => writeStarted(dir, { ...run, toCome: DECEMBER_5.runToCome + partsToCome([{ peak: forecast.peakBytes ?? undefined, charge: 0 }]),
      ...(forecast.borrowed.length ? { borrowed: { tooling: forecast.borrowed } } : {}) }) });
  const next = decideStart(waiter("example-refusals", "landing", 1), [], observe(DECEMBER_5.next));
  const [record] = logRecords(dir).filter(row => row.kind === "start");
  return { started, next, record, fullCheck, forecast, status: lineStatus(env, null) };
}

test("the December 5 tooling start, replayed with the full check's history: its forecast comes from that history and holds the next start", async t => {
  const { started, next, record, fullCheck, forecast, status } = await replayDecember5(t, "full-check");
  assert.equal(started.decision.roomBytes, DECEMBER_5.tooling.room, "tooling's own start saw what the ledger saw: its own size is never charged");
  assert.deepEqual(forecast, { peakBytes: 799_344_348 * TOOLING_WIDTH, borrowed: [fullCheck] });
  assert.ok(forecast.peakBytes! >= DECEMBER_5.toolingPeak, "the borrowed forecast covers the peak tooling reached");
  assert.deepEqual(record.forecast, { peak_bytes: forecast.peakBytes, borrowed: [fullCheck] }, "the start record names where its forecast came from");
  assert.equal(next.landing?.sumBytes, DECEMBER_5.runToCome + forecast.peakBytes!);
  assert.equal(next.growthBytes, DECEMBER_5.protection - DECEMBER_5.next.landingChargeBytes, "the sum passes the landing's envelope, which bounds it");
  assert.equal(next.start, false, "example-refusals waits for tooling's growth");
  assert.match(next.reason!, /still to come for the landing by its envelope 17\.0 GiB \(the landing slice's memory\.low; the log's p90 of 20 whole-landing peaks is 17\.0 GiB\) less the 892\.7 MiB it holds, below the 21\.6 GiB its 1 started job forecast, most for gate run e01ce058d5eb-1796462948491 .* below the 4\.0 GiB start floor/);
  assert.deepEqual(next.largestGrowth?.borrowed, { tooling: [fullCheck] }, "what holds it names the history");
  assert.deepEqual(status.started.map(row => [row.what, row.borrowed]), [["gate run e01ce058d5eb-1796462948491", { tooling: [fullCheck] }]], "--status names it");
  assert.ok(!("unavailable" in status.landing_forecast), JSON.stringify(status.landing_forecast));
  assert.deepEqual([status.landing_forecast.sumBytes, status.landing_forecast.decided, status.landing_forecast.noEnvelope],
    [DECEMBER_5.runToCome + forecast.peakBytes!, "sum", "0 landing peaks in the log (0 whole, 0 legacy), fewer than the 5 an envelope needs"], "--status names the landing's forecast and what decided it");
});

test("the December 5 tooling start, replayed with no history anywhere: the quarter rule, as the ledger recorded it", async t => {
  const { started, next, record, forecast, status } = await replayDecember5(t, "none");
  assert.equal(started.decision.roomBytes, DECEMBER_5.tooling.room);
  assert.deepEqual(forecast, { peakBytes: null, borrowed: [] });
  assert.deepEqual(record.forecast, { peak_bytes: null, borrowed: [] });
  assert.equal(next.growthBytes, DECEMBER_5.runToCome, "a quarter of tooling's charge of nothing: the ledger's unchanged figure");
  assert.equal(next.landing?.decided, "sum", "within the envelope, the sum counts whole");
  assert.equal(next.roomBytes, DECEMBER_5.next.room, "line 7428's room, to the byte");
  assert.equal(next.start, true);
  assert.equal(next.largestGrowth?.borrowed, undefined);
  assert.deepEqual(status.started.map(row => row.borrowed), [null]);
});

// The core run core-b7eb6ecc434f-20261218T031742Z at 04:03:52Z (#1678): its
// jvm step waited 62 s with 17.5 GiB available, the run's eleven running
// elastic steps counted 14.3 GiB still to come. Each step's kept runs, whole
// GiB at the tokens it held at most, oldest first, as the full check's runs
// of 12-10..12-18 recorded them; and what each held at most in this run.
const AT_0404 = {
  availableBytes: 17.5 * GiB, width: { "test262-builtins-cases": 4 } as Record<string, number>,
  kept: {
    "test262-builtins-cases": [[0.51, 4], [0.59, 4], [0.51, 4], [0.54, 2], [0.60, 4]],
    "test262-jvm": [[0.87, 8], [0.83, 6], [0.56, 6], [0.76, 3], [0.88, 8]],
    "test262-llvm": [[1.38, 8], [1.45, 8], [1.44, 8], [1.45, 7], [1.50, 8]],
    "typescript-jvm": [[1.49, 8], [1.39, 8], [1.50, 8], [1.33, 8], [1.53, 8]],
    "c-compiles": [[3.43, 8], [3.44, 8], [3.34, 8], [3.30, 8], [3.88, 8]],
    "jvm-verifies": [[3.00, 8], [3.27, 8], [3.47, 8], [2.43, 7], [3.49, 8]],
    llvm: [[0.29, 8], [0.30, 7], [0.24, 4], [0.25, 4], [0.35, 8]],
    "llvm-rc": [[0.30, 8], [0.29, 8], [0.24, 4], [0.26, 3], [0.29, 8]],
    examples: [[0.42, 8], [0.30, 8], [0.33, 4], [0.28, 3], [0.33, 8]],
    rc: [[0.32, 8], [0.28, 8], [0.25, 4], [0.27, 3], [0.37, 8]],
    blockers: [[2.64, 8], [2.02, 5], [2.91, 8], [1.38, 3], [3.02, 8]],
  } as Record<string, [number, number][]>,
  recorded: { "test262-builtins-cases": 0.54, "test262-jvm": 0.60, "test262-llvm": 1.42, "typescript-jvm": 1.37, "c-compiles": 3.54, "jvm-verifies": 3.58,
    llvm: 0.47, "llvm-rc": 0.25, examples: 0.25, rc: 0.26, blockers: 2.67 } as Record<string, number>,
};

/** The run's growth still to come at 04:03:52Z from a history of AT_0404's kept runs, with their tokens or (as a v9 history kept them) without. */
function run0404(t: TestContext, withTokens: boolean) {
  const file = join(testScratch(t, `run-0404-${withTokens}`), COST_HISTORY_NAME);
  for (const [name, rows] of Object.entries(AT_0404.kept)) for (const [whole, tokens] of rows) {
    assert.equal(writeCostHistory(file, { steps: [{ name, memory: { unit: "token", peak: Math.ceil(whole * GiB / tokens), ...(withTokens ? { tokens } : {}) } }] }), undefined);
  }
  const history = readCostHistory(file);
  const forecasts = Object.keys(AT_0404.kept).map(name => stepForecast(history, name, { unit: "token", width: AT_0404.width[name] ?? 8 })!);
  // What the steps held then, 5.7 GiB in all (the counted 20.0 GiB less the 14.3 GiB still to come), each in proportion to its recorded peak.
  const recorded = Object.values(AT_0404.recorded).reduce((sum, bytes) => sum + bytes, 0);
  const charges = Object.keys(AT_0404.kept).map(name => Math.round(AT_0404.recorded[name]! * 5.7 / recorded * GiB));
  const charge = charges.reduce((sum, bytes) => sum + bytes, 0), level = forecasts.reduce((sum, bytes) => sum + bytes, 0);
  return { toCome: partsToCome(forecasts.map((peak, index) => ({ peak, charge: charges[index]! }))), charge, level };
}

const RUN_0404 = "gate run /home/akisarou/.cache/nts-full-check/runs/core-b7eb6ecc434f-20261218T031742Z";
const observe0404 = (toCome: number, availableBytes = AT_0404.availableBytes) =>
  machine({ availableBytes, landingP90Bytes: 0, landingPeaks: logPeaks(0, 0), growth: [{ id: "run", what: RUN_0404, rank: "culprit-search", bytes: toCome }] });

test("the 04:04 core run: jvm starts on its running steps' full-width forecasts, where per-token forecasts held it", t => {
  const jvm = waiter("jvm", "culprit-search", 1);
  const whole = run0404(t, true), perToken = run0404(t, false);
  assert.equal(gib(perToken.level), "20.0 GiB", "a v9 history: each step's per-token peak times its width, as the line counted it");
  assert.equal(gib(perToken.toCome), "14.3 GiB", "the wait's own figure");
  const held = decideStart(jvm, [jvm], observe0404(perToken.toCome));
  assert.equal(held.start, false);
  assert.equal(gib(held.roomBytes), "3.2 GiB");
  assert.equal(gib(whole.level), "16.3 GiB", "a run at full width is each step's evidence");
  const started = decideStart(jvm, [jvm], observe0404(whole.toCome));
  assert.equal(started.start, true);
  assert.equal(gib(started.roomBytes), "6.9 GiB");
});

test("the 04:04 core run: a start whose running steps' recorded peaks would have breached the floor still waits", t => {
  const jvm = waiter("jvm", "culprit-search", 1), whole = run0404(t, true);
  const recorded = Object.values(AT_0404.recorded).reduce((sum, bytes) => sum + bytes * GiB, 0);
  // Every running step at the most it held in this run at once, from what they held then.
  const breaching = recorded - whole.charge + START_FLOOR_BYTES - GiB;
  const decision = decideStart(jvm, [jvm], observe0404(whole.toCome, breaching));
  assert.equal(decision.start, false, `${gib(breaching)} available is less than the recorded peaks' ${gib(recorded - whole.charge)} still to come and the floor`);
  assert.ok(whole.level >= recorded, "the full-width forecasts cover the peaks this run recorded");
});

test("a full-check run in the machine's line counts the smaller of its key's peak less its charge and what its own line counts with the step it waits to start", t => {
  // 04:04:45Z: the run holds 5.4 GiB of its key's 21.6 GiB peak; agents wait with 18.1 GiB available.
  const whole = run0404(t, true), jvmForecast = Math.round(0.35 * GiB), keyPeak = Math.round(21.6 * GiB), held = Math.round(5.4 * GiB);
  const inner = [{ growth: whole.toCome, run: true, waiting: jvmForecast }, { growth: 0, run: false, waiting: undefined }];
  const nested = nestedRunForecast(inner, keyPeak, held);
  assert.equal(nested.decided, "sum");
  assert.equal(nested.toCome, whole.toCome + jvmForecast, "its own line's growth and the step it waits to start");
  const agent = waiter("hir-compare runtime/node/console", "agent", 2);
  const culprit = (toCome: number | null) => machine({ availableBytes: 18.1 * GiB, landingP90Bytes: 0, landingPeaks: logPeaks(0, 0),
    growth: [{ id: "core", what: "full check run core-b7eb6ecc434f", rank: "culprit-search", bytes: jobGrowth({ peakBytes: keyPeak, toCome }, held) }] });
  assert.equal(decideStart(agent, [agent], culprit(null)).start, false, "by its key's peak alone, as on 12-18");
  assert.equal(decideStart(agent, [agent], culprit(nested.toCome)).start, true);
  // The envelope bounds the sum, and is refuted once the run holds more than its key's peak.
  assert.deepEqual(nestedRunForecast([{ growth: 20 * GiB, run: true, waiting: GiB }], keyPeak, held),
    { toCome: keyPeak - held, sumBytes: 21 * GiB, envelopeBytes: keyPeak - held, decided: "envelope", why: "its key's peak less what it holds is the smaller" });
  assert.equal(nestedRunForecast([{ growth: 3 * GiB, run: true, waiting: 0 }], keyPeak, 22 * GiB).toCome, 3 * GiB, "past its key's peak: its own line's figure");
  assert.equal(nestedRunForecast([{ growth: 3 * GiB, run: true, waiting: 0 }], null, 2 * GiB).toCome, 3 * GiB, "a key never measured: its own line's figure");
  // A run that overran its key and fell back stays refuted: a 22 GiB key, a 24 GiB high-water mark, 18 GiB held now and 8 GiB due in its own line.
  const fellBack = nestedRunForecast([{ growth: 7 * GiB, run: true, waiting: GiB }], 22 * GiB, 18 * GiB, 24 * GiB);
  assert.deepEqual([fellBack.toCome, fellBack.decided, fellBack.why], [8 * GiB, "sum", "it has held more than its key's peak"]);
  const overran = (toCome: number) => machine({ availableBytes: 10 * GiB, landingP90Bytes: 0, landingPeaks: logPeaks(0, 0),
    growth: [{ id: "core", what: "full check run core-4ae5dfd9518b", rank: "culprit-search", bytes: jobGrowth({ peakBytes: 22 * GiB, toCome, sampledPeak: 24 * GiB }, 18 * GiB) }] });
  assert.equal(decideStart(agent, [agent], overran(fellBack.toCome!)).start, false, "8 GiB still to come leaves 2 GiB of 10: the agent waits");
  assert.equal(decideStart(agent, [agent], overran(nestedRunForecast([{ growth: 7 * GiB, run: true, waiting: GiB }], 22 * GiB, 18 * GiB).toCome!)).start, true,
    "the control: refuted by what it holds now alone, the stale 4 GiB envelope would have let the agent start");
  // The controller and the worker sample independently: a controller reading of 24 GiB the worker missed (it saw 20 GiB) still refutes the key after the run falls to 18 GiB.
  const forecaster = nestedRunForecaster(22 * GiB), due = [{ growth: 7 * GiB, run: true, waiting: GiB }];
  assert.equal(forecaster(due, 20 * GiB, 20 * GiB).decided, "envelope", "under its key: 2 GiB is the smaller");
  assert.equal(forecaster(due, 24 * GiB, 20 * GiB).why, "it has held more than its key's peak");
  const after = forecaster(due, 18 * GiB, 20 * GiB);
  assert.deepEqual([after.toCome, after.decided], [8 * GiB, "sum"], "the controller's own 24 GiB reading is kept across its samples");
  assert.equal(nestedRunForecaster(22 * GiB)(due, 18 * GiB, 20 * GiB).toCome, 4 * GiB, "the control: a forecaster that never saw the 24 GiB reading caps it at 4 GiB");
  assert.equal(decideStart(agent, [agent], overran(after.toCome!)).start, false);
  // Without what its gate run waits to start, its key's figure stands: a step waiting unseen would let lower ranks take its room.
  for (const [jobs, why] of [[[], "no gate run is registered in its own line"], [[{ growth: GiB, run: true, waiting: undefined }], "its gate run publishes no waiting step (it still prepares, or predates it)"],
    [[{ growth: GiB, run: true, waiting: null }], "its gate run waits to start a step never measured"]] as const) {
    const forecast = nestedRunForecast(jobs, keyPeak, held);
    assert.deepEqual([forecast.toCome, forecast.decided, forecast.why], [null, "key", why]);
  }
});

test("a gate run says nothing waits until it has prepared: an oracle capture blocked before its first step keeps the key's figure", () => {
  // core-probe-a1c0eec49f08-20261215T082324Z: its culprit-search capture waited 46 s in the run's own line, forecast at 587,333,632 bytes, before any step.
  assert.equal(gateRunWaiting(true, null), undefined, "preparing: no waiting step is said");
  assert.equal(gateRunWaiting(false, null), 0);
  assert.equal(gateRunWaiting(false, { forecast: 587_333_632 }), 587_333_632);
  assert.equal(gateRunWaiting(false, { forecast: undefined }), null);
  const keyPeak = Math.round(21.6 * GiB), held = Math.round(0.6 * GiB);
  const probe = (waiting: number | null | undefined) => nestedRunForecast([{ growth: 0, run: true, waiting }], keyPeak, held);
  assert.deepEqual([probe(gateRunWaiting(true, null)).toCome, probe(gateRunWaiting(true, null)).decided], [null, "key"]);
  // At 18.65 GiB available with 14.4 GiB kept for the landing, an agent behind the probe:
  const agent = waiter("hir-compare runtime/node/stream", "agent", 2);
  const behind = (toCome: number | null) => machine({ availableBytes: Math.round(18.65 * GiB), landingP90Bytes: 0, landingPeaks: logPeaks(0, 0),
    landingProtectionBytes: Math.round(14.4 * GiB),
    growth: [{ id: "probe", what: "full check run core-probe-a1c0eec49f08", rank: "culprit-search", bytes: jobGrowth({ peakBytes: keyPeak, toCome }, held) }] });
  assert.equal(decideStart(agent, [agent], behind(probe(0).toCome)).start, true, "the defect's control: waiting 0 while the capture waits unseen leaves the agent 4.25 GiB");
  assert.equal(decideStart(agent, [agent], behind(probe(gateRunWaiting(true, null)).toCome)).start, false, "the key's figure holds the agent behind the capture");
});

test("a started entry's waiting step is a byte count, null or absent; any other value names it, and the run's own line never counts it", t => {
  const dir = testScratch(t, "started-waiting");
  const entry: StartedJob = { version: STARTED_VERSION, id: "run", rank: "full-check", what: "gate run x", key: null, owner: me, measure: { cgroup: "/fixture/run" },
    peakBytes: null, toCome: 2 * GiB, waiting: 3 * GiB, since: "2026-12-18T04:03:52Z" };
  assert.equal(startedProblem(entry), null);
  assert.equal(startedProblem({ ...entry, waiting: null }), null);
  const { waiting: _, ...older } = entry;
  assert.equal(startedProblem(older), null, "a runner that predates it");
  assert.equal(startedProblem({ ...entry, waiting: -1 }), "waiting: -1 is not a byte count");
  assert.equal(startedProblem({ ...entry, waiting: "3G" }), 'waiting: "3G" is not a byte count');
  writeStarted(dir, { ...entry, waiting: -1 });
  assert.deepEqual(readStarted(dir, () => true), [], "a malformed entry is no started job");
  writeStarted(dir, entry);
  assert.deepEqual(startedGrowth(dir, { cgroupCharge: () => 0, processCharge: () => 0, wallNow: () => 0 }, () => true).map(job => job.bytes), [2 * GiB], "its own line counts its toCome alone");
});

// The core run core-1267d9908184-20261220T143046Z at 14:41:36Z (#1728): its
// native-counts start waited with 18.2 GiB available and 29.7 GiB still to
// come for the run's running steps -- tests, program-oracles and tooling, which
// had just started at its 15.8 GiB forecast (its ledger's start record). The
// log printed only the run, which read as the run counting itself. The split
// of the other 13.9 GiB between tests (forecast 11.1 GiB) and program-oracles
// (4.1 GiB) is at charges no log kept; this one sums to the logged figure.
const RUN_1267 = "gate run /home/akisarou/.cache/nts-full-check/runs/core-1267d9908184-20261220T143046Z";
const AT_1441_STEPS = [{ name: "tests", peak: tenth(111), charge: tenth(10) }, { name: "program-oracles", peak: tenth(41), charge: tenth(3) },
  { name: "tooling", peak: tenth(158), charge: 0 }];
const noLanding = (fields: Partial<AdmissionObservation>) => machine({ landingP90Bytes: 0, landingPeaks: logPeaks(0, 0), ...fields });
const runEntry1267 = (fields: Partial<StartedJob> = {}): StartedJob => ({ version: STARTED_VERSION, id: "core-1267d", rank: "culprit-search", what: RUN_1267, key: null,
  owner: me, measure: { cgroup: "/fixture/core-1267d" }, peakBytes: null, toCome: 0, since: "2026-12-20T14:30:59.488Z", ...fields });
const lineGrowth = (dir: string) => startedGrowth(dir, { cgroupCharge: () => 0, processCharge: () => 0, wallNow: () => 0 }, () => true);

test("the 14:41:36 core-1267d wait names the sibling step it waits behind, by the run's entry as its runner publishes it", t => {
  const dir = testScratch(t, "wait-names-step"), nativeCounts = waiter(`native-counts of ${RUN_1267}`, "culprit-search", 1);
  const growth = stepsGrowth(AT_1441_STEPS);
  assert.equal(gib(growth.toCome), "29.7 GiB", "the logged figure");
  assert.deepEqual(Object.values(growth.parts).reduce((sum, bytes) => sum + bytes, 0), growth.toCome, "the parts sum to the run's figure");
  writeStarted(dir, gateRunEntry(runEntry1267(), growth, null, {}));
  const decision = decideStart(nativeCounts, [nativeCounts], noLanding({ availableBytes: tenth(182), growth: lineGrowth(dir) }));
  assert.equal(decision.start, false, "the siblings' growth is real: tooling held 15.8 GiB in the run before");
  assert.equal(decision.reason, `-11.5 GiB of room (18.2 GiB available, 29.7 GiB still to come for 1 started job, most for ${RUN_1267} (29.7 GiB; its largest step: tooling, 15.8 GiB)) is below the 4.0 GiB start floor`);
  // The control: an entry from a runner that predates parts reads as the log printed it, and the decision's arithmetic is the same.
  writeStarted(dir, { ...runEntry1267(), toCome: growth.toCome });
  const older = decideStart(nativeCounts, [nativeCounts], noLanding({ availableBytes: tenth(182), growth: lineGrowth(dir) }));
  assert.equal(older.reason, `-11.5 GiB of room (18.2 GiB available, 29.7 GiB still to come for 1 started job, most for ${RUN_1267} (29.7 GiB)) is below the 4.0 GiB start floor`);
  assert.deepEqual([older.start, older.roomBytes, older.growthBytes], [decision.start, decision.roomBytes, decision.growthBytes], "parts only name; nothing counts them");
});

test("a gate run's entry carries its growth by step, what waits in its line and what it borrowed; a step at nothing still to come is no part", () => {
  const growth = stepsGrowth([...AT_1441_STEPS, { name: "gate-inputs", peak: tenth(23), charge: tenth(25) }, { name: "clippy", peak: tenth(28), charge: tenth(28) }]);
  assert.equal(growth.parts.clippy, undefined, "at its peak: nothing still to come");
  assert.equal(growth.parts["gate-inputs"], Math.ceil(0.25 * tenth(25)), "past its peak: a quarter of what it holds, as jobGrowth counts it");
  const entry = gateRunEntry(runEntry1267({ waiting: 5, parts: { old: 1 }, borrowed: { old: ["x"] } }), growth, 7, { tooling: ["/h"] });
  assert.deepEqual([entry.toCome, entry.parts, entry.waiting, entry.borrowed], [growth.toCome, growth.parts, 7, { tooling: ["/h"] }]);
  assert.equal(startedProblem(entry), null);
  const preparing = gateRunEntry(runEntry1267({ waiting: 5 }), { toCome: 0, parts: {} }, undefined, {});
  assert.deepEqual(["waiting" in preparing, "parts" in preparing, "borrowed" in preparing], [false, false, false], "absent while it prepares and holds nothing to come");
  assert.deepEqual(largestPart(entry.parts), { name: "tooling", bytes: tenth(158) });
  assert.deepEqual(largestPart({ b: GiB, a: GiB, c: 0 }), { name: "a", bytes: GiB }, "a tie goes to the first name");
  assert.equal(largestPart({ a: 0 }), undefined);
});

test("a started entry's parts are step names with byte counts summing within its toCome, and its decided is a nested forecast's; anything else names it", t => {
  const dir = testScratch(t, "started-parts"), entry = runEntry1267({ toCome: 3 * GiB, parts: { tooling: 2 * GiB, tests: GiB } });
  assert.equal(startedProblem(entry), null);
  const { parts: _, ...older } = entry;
  assert.equal(startedProblem(older), null, "a runner that predates it");
  for (const [parts, why] of [
    [{ Tooling: GiB }, 'parts: "Tooling" is not a step name'], [{ "a_b": GiB }, 'parts: "a_b" is not a step name'], [{ "": GiB }, 'parts: "" is not a step name'],
    [{ tooling: -1 }, "parts: tooling: -1 is not a byte count"], [{ tooling: 1.5 }, "parts: tooling: 1.5 is not a byte count"],
    [{ tooling: "1G" }, 'parts: tooling: "1G" is not a byte count'], [{ tooling: Number.MAX_VALUE }, `parts: tooling: ${Number.MAX_VALUE} is not a byte count`],
    [{ tooling: 2 * GiB, tests: 2 * GiB }, `parts: they sum to ${4 * GiB}, above the entry's toCome ${3 * GiB}`], [[GiB], "parts: not an object"],
  ] as const) assert.equal(startedProblem({ ...entry, parts: parts as never }), why);
  assert.equal(startedProblem({ ...entry, toCome: null }), "parts: they sum to 3221225472, above the entry's toCome null");
  const nested = { ...runEntry1267({ key: "full-check-core", toCome: 22 * GiB }), decided: "envelope" as const };
  assert.equal(startedProblem(nested), null);
  assert.equal(startedProblem({ ...nested, toCome: null, decided: "key" }), null);
  assert.equal(startedProblem({ ...nested, decided: "key" }), `decided: key with toCome ${22 * GiB}`);
  assert.equal(startedProblem({ ...nested, toCome: null }), "decided: envelope with toCome null");
  assert.equal(startedProblem({ ...nested, decided: "peak" as never }), 'decided: "peak" is none of key, sum, envelope');
  writeStarted(dir, { ...entry, parts: { tooling: -1 } });
  assert.deepEqual(readStarted(dir, () => true), [], "a malformed entry is no started job");
});

test("an agent held behind a full-check run bounded by its envelope is told the figure is its key's peak less what it holds", t => {
  // 14:49Z: the culprit-search core held 2.4 GiB of its key's 24.6 GiB peak; its own line's sum was larger.
  const dir = testScratch(t, "nested-envelope"), what = "full check run /home/akisarou/.cache/nts-full-check/runs/core-1267d9908184-20261220T143046Z";
  const forecast = nestedRunForecast([{ growth: tenth(297), run: true, waiting: tenth(65) }], tenth(246), tenth(24));
  assert.equal(forecast.decided, "envelope");
  const agent = waiter("1663 C HIR runtime/node/querystring", "agent", 2);
  const decide = (decided: StartedJob["decided"]) => {
    writeStarted(dir, runEntry1267({ id: "controller", what, key: "full-check-core", measure: { tree: process.pid }, peakBytes: tenth(246), toCome: forecast.toCome, decided }));
    return decideStart(agent, [agent], noLanding({ availableBytes: tenth(201), growth: lineGrowth(dir) }));
  };
  const envelope = decide("envelope");
  assert.match(envelope.reason!, new RegExp(`most for ${what} \\(22\\.2 GiB: its key's peak less what it holds\\)\\) is below the 4\\.0 GiB start floor$`));
  const summed = decide("sum");
  assert.match(summed.reason!, new RegExp(`most for ${what} \\(22\\.2 GiB\\)\\) is below`), "the control: a sum names no envelope");
  assert.equal(summed.roomBytes, envelope.roomBytes, "decided only names; the room is the same");
});

test("--status names a gate run's largest step and a nested run's deciding figure", t => {
  const root = testScratch(t, "status-parts"), env = ownMemory(join(root, "memory")), dir = env.NTS_MEMORY_LEDGER;
  writeStarted(dir, gateRunEntry(runEntry1267(), stepsGrowth(AT_1441_STEPS), 0, {}));
  writeStarted(dir, runEntry1267({ id: "controller", what: "full check run core-1267d", key: "full-check-core", peakBytes: tenth(246), toCome: tenth(222), decided: "envelope",
    since: "2026-12-20T14:30:59.000Z" }));
  writeStarted(dir, runEntry1267({ id: "plain", what: "an older runner's gate run", toCome: GiB, since: "2026-12-20T14:31:00.000Z" }));
  const status = lineStatus(env, null);
  assert.deepEqual(status.started.map(row => [row.what, row.largest_part, row.decided]), [
    ["full check run core-1267d", null, "envelope"], [RUN_1267, { name: "tooling", bytes: tenth(158) }, null], ["an older runner's gate run", null, null]]);
  const text = describeStatus(status);
  assert.match(text, /29\.7 GiB to come; its largest step: tooling, 15\.8 GiB {2}pid \d+ {2}since 14:30:59 {2}gate run \S+core-1267d9908184/);
  assert.match(text, /22\.2 GiB to come: its key's peak less what it holds {2}pid \d+ {2}since 14:30:59 {2}full check run core-1267d/);
  assert.match(text, /1\.0 GiB to come {2}pid \d+ {2}since 14:31:00 {2}an older runner's gate run/, "the control: an entry without them reads as before");
});

test("a change of the run's largest step names the new one at once, at the figure the batching published, so the start floor decides as before", t => {
  // native-counts waits behind tooling and program-oracles with 5,120 MiB available, no landing and low pressure.
  const dir = testScratch(t, "largest-moves"), MiB = 2 ** 20, nativeCounts = waiter(`native-counts of ${RUN_1267}`, "culprit-search", 1);
  const sampled = (tooling: number, oracles: number) => gateRunEntry(runEntry1267(),
    stepsGrowth([{ name: "tooling", peak: tooling * MiB, charge: 0 }, { name: "program-oracles", peak: oracles * MiB, charge: 0 }]), 0, {});
  const decide = () => decideStart(nativeCounts, [nativeCounts], noLanding({ availableBytes: 5120 * MiB, growth: lineGrowth(dir) }));
  const first = sampled(528, 512);
  writeStarted(dir, first);
  assert.match(decide().reason!, /its largest step: tooling, 528\.0 MiB\)\) is below/);
  // 480/520 MiB: the largest step moves while the total falls 40 MiB, within a batch.
  const moved = publishRunGrowth(dir, sampled(480, 520), first, false);
  assert.ok(moved, "the largest step moved: written at once");
  assert.equal(moved.toCome, 1040 * MiB, "at the published figure");
  assert.deepEqual(moved.parts, { tooling: 480 * MiB, "program-oracles": 520 * MiB }, "the new split, within it");
  assert.equal(startedProblem(moved), null);
  const held = decide();
  assert.equal(held.start, false, "1,040 MiB still counts: 4,080 MiB of room is below the floor, as the batching decided");
  assert.equal(held.roomBytes, 4080 * MiB);
  assert.match(held.reason!, /1\.0 GiB still to come for 1 started job, most for .* \(1\.0 GiB; its largest step: program-oracles, 520\.0 MiB\)\) is below the 4\.0 GiB start floor$/);
  // The control at the floor: a sample past the batch publishes its total, and the same step starts.
  const past = publishRunGrowth(dir, sampled(460, 515), moved, false);
  assert.equal(past?.toCome, 975 * MiB, "65 MiB less: published as before");
  assert.deepEqual([decide().start, decide().roomBytes], [true, 4145 * MiB]);
  // A larger total within a batch: the parts are split within the published figure, in proportion, and keep their order.
  const grown = publishRunGrowth(dir, sampled(500, 520), past!, false);
  assert.equal(grown, null, "the same largest step and a small change stay batched");
  const swapped = publishRunGrowth(dir, sampled(530, 500), past!, false)!;
  assert.equal(swapped.toCome, 975 * MiB);
  // program-oracles takes its share rounded down (500/1,030 of 975 MiB); tooling, the largest, the rest of the figure.
  assert.deepEqual(swapped.parts, { tooling: 975 * MiB - 496_292_038, "program-oracles": 496_292_038 });
  assert.equal(startedProblem(swapped), null, "within its toCome");
  assert.deepEqual([decide().start, decide().roomBytes], [true, 4145 * MiB], "it still starts: the figure did not move");
  assert.deepEqual(largestPart(readStarted(dir, () => true)[0]!.parts), { name: "tooling", bytes: 526_069_562 });
});

test("a split rounded within the published figure keeps the sampled largest step, and the same sample writes nothing again", t => {
  // core-1267d's three siblings at their recorded peaks: program-oracles published alone at 6,295,552 bytes, then
  // tooling 8 bytes above its two siblings, all within the 64 MiB batch. Scaled to the figure, every share rounds down
  // to 2,098,517 bytes; the byte rounding leaves is tooling's, so the wait names it.
  const dir = testScratch(t, "rounded-tie"), MiB = 2 ** 20, nativeCounts = waiter(`native-counts of ${RUN_1267}`, "culprit-search", 1);
  const sampled = (tooling: number, oracles: number, tests: number) => gateRunEntry(runEntry1267(), stepsGrowth([
    { name: "tooling", peak: tooling, charge: 0 }, { name: "program-oracles", peak: oracles, charge: 0 }, { name: "tests", peak: tests, charge: 0 },
  ]), 0, {});
  const decide = () => decideStart(nativeCounts, [nativeCounts], noLanding({ availableBytes: 4100 * MiB, growth: lineGrowth(dir) }));
  const published = sampled(0, 6_295_552, 0);
  assert.deepEqual([published.toCome, published.parts], [6_295_552, { "program-oracles": 6_295_552 }]);
  writeStarted(dir, published);
  const sample = sampled(20_971_528, 20_971_520, 20_971_520);
  assert.ok(Math.abs(sample.toCome! - published.toCome!) < 64 * MiB, "within a batch");
  const held = publishRunGrowth(dir, sample, published, false);
  assert.ok(held, "the largest step moved: written at once");
  assert.equal(held.toCome, 6_295_552, "at the published figure");
  assert.deepEqual(held.parts, { tooling: 2_098_518, "program-oracles": 2_098_517, tests: 2_098_517 });
  assert.equal(startedProblem(held), null);
  assert.deepEqual(largestPart(readStarted(dir, () => true)[0]!.parts), { name: "tooling", bytes: 2_098_518 });
  const decision = decide();
  assert.equal(decision.start, false, "6,295,552 bytes still count: the room is below the floor");
  assert.match(decision.reason!, /its largest step: tooling, 2\.0 MiB\)\) is below the 4\.0 GiB start floor$/);
  // The same sample again, and one within the batch that keeps tooling largest: the entry already names it.
  assert.equal(publishRunGrowth(dir, sample, held, false), null, "nothing to write");
  assert.equal(publishRunGrowth(dir, sampled(20_971_530, 20_971_520, 20_971_520), held, false), null);
  // Control: program-oracles largest again names it at once, at the same figure.
  const back = publishRunGrowth(dir, sampled(20_971_520, 20_971_528, 20_971_520), held, false);
  assert.deepEqual(largestPart(back?.parts), { name: "program-oracles", bytes: 2_098_518 });
  assert.equal(back?.toCome, 6_295_552);
  // At a published figure of nothing, the split it would write is empty, as published: nothing to write, sample after sample.
  const drained = sampled(0, 0, 0);
  writeStarted(dir, drained);
  for (const _ of [1, 2]) assert.equal(publishRunGrowth(dir, sampled(MiB, 0, 0), drained, false), null);
  assert.equal(readStarted(dir, () => true)[0]!.parts, undefined);
});

test("apportion keeps the largest part and the figure, and drops a part scaled to nothing", () => {
  assert.deepEqual(apportion({ a: 3, b: 3, c: 3 }, 2), { a: 2 }, "a tie keeps the one largestPart names");
  assert.deepEqual(apportion({ a: 10, b: 1 }, 5), { a: 5 });
  assert.deepEqual(apportion({ a: 10, b: 1 }, 0), {});
  assert.deepEqual(apportion({ a: 10, b: 1 }, 11), { a: 10, b: 1 }, "within the figure: unchanged");
  assert.deepEqual(apportion({}, 5), {});
});

// ---------------------------------------------------------------------------
// A started job's disk wait (#1787): on 12-24 a full-check run waited 4403 s
// for disk with 17.6 GiB still to come by its key, and every agent waited
// behind that figure with memory idle.
// ---------------------------------------------------------------------------

/** This process and each of its ancestors, as /proc names them now. */
function chainOf(pid = process.pid): number[] {
  const chain: number[] = [];
  for (let current = pid; current > 0 && !chain.includes(current);) {
    chain.push(current);
    const stat = readProcessStat(current);
    if (!stat?.live || stat.parent === current) break;
    current = stat.parent;
  }
  return chain;
}

/** A process no wait of this test runs under: never one of its ancestors. */
const BESIDE = 2 ** 22 + 7;

/**
 * A line whose machine has `available` and whose own cgroup, which the
 * started jobs here measure, holds `members` (this process's chain by
 * default: a wait in it is then all the job does).
 */
function pauseLine(t: TestContext, name: string, available: number, members: number[] = chainOf()) {
  const root = testScratch(t, name), memory = join(root, "memory"), group = hostObservations({}).ownCgroup();
  const used = new Map<string, number>();
  const l = line(memory, used, { ...reading(available), resident: { kind: "fixed", defaultBytes: 0, members: { [group]: members } } });
  return { root, memory, group, used, l };
}

/** The 12-24 run as the machine's line held it: a culprit search's full-check run, 17.6 GiB to come by its key, measured by its slice. */
const fullCheckRun = (dir: string, group: string, fields: Partial<StartedJob> = {}): StartedJob => ({ version: STARTED_VERSION, id: newJobId(dir), rank: "culprit-search",
  what: "full check run core-e8804c0494f3", key: "full-check-core", owner: me, measure: { cgroup: group }, peakBytes: Math.round(17.6 * GiB), toCome: null,
  since: new Date(1000).toISOString(), place: { arrived: 1000, pid: me.pid, id: "run-start" }, ...fields });

const agentJob = (what: string): Job => ({ what, rank: "agent", peak: 2 * GiB, used: 0 });

test("a started job waiting for disk holds back its growth: an agent that fits starts, and --status names the wait; waiting on memory it holds the room as before", async t => {
  const { group, l } = pauseLine(t, "disk-pause-card", 18 * GiB);
  const run = fullCheckRun(l.dir, group);
  writeStarted(l.dir, run);
  t.after(() => leaveStarted(l.dir, run.id));
  // Control: the run waiting on memory, or on nothing, holds its figure.
  const control = await waitsOrStarts(l, agentJob("agent build before the pause"));
  assert.equal(control.seen, "waits");
  assert.match(control.lines.join("\n"), /most for full check run core-e8804c0494f3 \(17\.6 GiB\)/);

  const said: string[] = [];
  const hook = diskPauseHook({ ...l.env, [JOB_ENV]: run.id }, l.host, line => said.push(line), { everyMs: 5 })!;
  await hook.refused({ what: "the release build", since: new Date(2000).toISOString() });
  assert.deepEqual(said, ["memory: full check run core-e8804c0494f3 holds back its growth in the line while the release build waits for disk"]);
  const paused = l.growth().find(job => job.id === run.id)!;
  assert.deepEqual([paused.bytes, paused.diskPause], [0, { what: "the release build", since: new Date(2000).toISOString(), heldBytes: Math.round(17.6 * GiB) }]);
  const status = lineStatus(l.env, null);
  assert.deepEqual(status.started.find(job => job.id === run.id)?.disk_pause, { what: "the release build", since: new Date(2000).toISOString(), held_bytes: Math.round(17.6 * GiB) });
  assert.match(describeStatus(status), /waits for disk: the release build since 00:00:02; its 17\.6 GiB held back/);

  const agent = await l.start(agentJob("agent build during the pause"));
  t.after(() => agent.release());
  await hook.end();
  assert.equal(l.growth().find(job => job.id === run.id)?.bytes, Math.round(17.6 * GiB), "a withdrawn pause counts the run again");
  assert.deepEqual(readDiskPauses(l.dir, run.id), []);
});

test("a disk pause resumes through the line at the job's rank and arrival: ahead of later arrivals, behind the memory an agent took meanwhile", async t => {
  const { group, l } = pauseLine(t, "disk-pause-resume", 18 * GiB);
  const run = fullCheckRun(l.dir, group);
  writeStarted(l.dir, run);
  t.after(() => leaveStarted(l.dir, run.id));
  const said: string[] = [];
  const hook = diskPauseHook({ ...l.env, [JOB_ENV]: run.id }, l.host, line => said.push(line), { everyMs: 5 })!;
  await hook.refused({ what: "the release build", since: new Date(2000).toISOString() });
  const agent = await l.start(agentJob("agent build during the pause"));
  // The agent took 15 GiB; two jobs arrive after the run: a culprit probe and an agent.
  l.read({ ...reading(3 * GiB), wallClock: { kind: "fixed", now: 5000 } });
  const later = [{ what: "later culprit probe", rank: "culprit-search" as const, peak: GiB, used: 0 }, agentJob("later agent build")].map(job => {
    const abort = new AbortController(), lines: string[] = [];
    const outcome = l.start(job, { signal: abort.signal, report: line => lines.push(line) }).then(held => { held.release(); return "started" as const; }, () => "withdrawn" as const);
    return { job, abort, lines, outcome };
  });
  await waitFor("both later arrivals in the line", () => readLine(l.dir, alive).length === 2);

  let resumed = false;
  const resume = hook.admitted().then(paused => { resumed = paused; });
  await waitFor("the resume at the head of the line", () => readLine(l.dir, alive)[0]?.resumes === run.id);
  const head = readLine(l.dir, alive)[0]!;
  assert.deepEqual([head.rank, head.arrived, head.id, head.placed, head.pid, head.entered], ["culprit-search", 1000, "run-start", { pid: me.pid }, me.pid, 5000],
    "the run's rank and its start's place, in the fields every reader orders by; its own process for liveness; its own entry");
  assert.equal(readDiskPauses(l.dir, run.id).length, 1, "the pause stays while the resume waits");
  assert.equal(l.growth().find(job => job.id === run.id)?.bytes, 0, "a queued resume charges no start");
  const status = lineStatus(l.env, null);
  assert.deepEqual(status.line.map(waiter => [waiter.resumes, waiter.arrived, waiter.waited_s]), [[run.id, new Date(1000).toISOString(), 0], [null, new Date(5000).toISOString(), 0], [null, new Date(5000).toISOString(), 0]],
    "the resume's wait counts from its own entry, not its start's place: the disk wait is shown as the disk wait");
  assert.match(describeStatus(status), new RegExp(`resumes ${run.id} after its disk wait, at its arrival 00:00:01`));
  await waitFor("the resume to wait for the memory the agent holds", () => said.some(line => /resuming full check run core-e8804c0494f3 waits \(culprit-search\): .* below the 4\.0 GiB start floor/.test(line)));
  await waitFor("the later arrivals held behind it", () => later.every(({ lines }) => lines.some(line => line.includes("ahead of it, first the release build, resuming full check run core-e8804c0494f3 (culprit-search)"))));
  assert.equal(resumed, false);

  agent.release();
  l.read({ ...reading(18 * GiB), wallClock: { kind: "fixed", now: 5000 } });
  await resume;
  assert.equal(resumed, true);
  assert.deepEqual(logRecords(l.dir).filter(row => row.kind === "start").map(row => row.what).slice(-1), ["the release build, resuming full check run core-e8804c0494f3"],
    "the run's resume is the last start: neither later arrival started before or with it");
  assert.equal(logRecords(l.dir).filter(row => row.kind === "start").at(-1)!.growth_bytes, 0, "its own 17.6 GiB is not counted against its own resume");
  assert.deepEqual(readDiskPauses(l.dir, run.id), [], "the pause went in the resume's start");
  assert.equal(l.growth().find(job => job.id === run.id)?.bytes, Math.round(17.6 * GiB), "every start after it counts the run again");
  for (const waiting of later) { waiting.abort.abort(new Error("seen")); assert.equal(await waiting.outcome, "withdrawn", `${waiting.job.what} never started ahead of the run`); }
});

test("a landing in the line goes ahead of a resume after a disk wait", async t => {
  const { group, l } = pauseLine(t, "disk-pause-landing", 2 * GiB);
  const run = fullCheckRun(l.dir, group);
  writeStarted(l.dir, run);
  t.after(() => leaveStarted(l.dir, run.id));
  const hook = diskPauseHook({ ...l.env, [JOB_ENV]: run.id }, l.host, () => {}, { everyMs: 5 })!;
  await hook.refused({ what: "the release build", since: new Date(2000).toISOString() });
  l.read({ ...reading(2 * GiB), wallClock: { kind: "fixed", now: 5000 } });
  const abort = new AbortController();
  const landing = l.start({ what: "landing build", rank: "landing", peak: 8 * GiB, used: 0 }, { signal: abort.signal }).then(held => { held.release(); return "started"; }, () => "withdrawn");
  await waitFor("the landing in the line", () => readLine(l.dir, alive).length === 1);
  const resumeAbort = new AbortController();
  const resume = hook.admitted(resumeAbort.signal).then(() => "resumed", () => "withdrawn");
  await waitFor("the resume in the line", () => readLine(l.dir, alive).length === 2);
  assert.deepEqual(readLine(l.dir, alive).map(waiter => [waiter.rank, waiter.resumes ?? null]), [["landing", null], ["culprit-search", run.id]]);
  abort.abort(new Error("seen")); resumeAbort.abort(new Error("seen"));
  assert.deepEqual([await landing, await resume], ["withdrawn", "withdrawn"]);
});

test("two queued resumes charge no start ahead of them: the older starts at its arrival, and the younger then counts it as a job that started", async t => {
  // Two agent builds on one target filesystem both waited for disk with 3 GiB available, then memory came back to 10 GiB; each is forecast 8 GiB.
  const { group, l } = pauseLine(t, "disk-pause-two-resumes", 3 * GiB);
  const build = (what: string, arrived: number): StartedJob => ({ ...fullCheckRun(l.dir, group), rank: "agent", what, key: "pinned-build", peakBytes: 8 * GiB,
    since: new Date(arrived).toISOString(), place: { arrived, pid: me.pid, id: what } });
  const older = build("older agent build", 1000), younger = build("younger agent build", 2000);
  for (const job of [older, younger]) { writeStarted(l.dir, job); t.after(() => leaveStarted(l.dir, job.id)); }
  const said = new Map<string, string[]>([[older.id, []], [younger.id, []]]);
  const hooks = [older, younger].map(job => diskPauseHook({ ...l.env, [JOB_ENV]: job.id }, l.host, line => said.get(job.id)!.push(line), { everyMs: 5 })!);
  for (const [i, hook] of hooks.entries()) await hook.refused({ what: `the ${["older", "younger"][i]} release build`, since: new Date(3000).toISOString() });
  const aborts = [new AbortController(), new AbortController()];
  const outcomes = hooks.map((hook, i) => hook.admitted(aborts[i]!.signal).then(() => "resumed" as const, () => "withdrawn" as const));
  await waitFor("both resumes in the line", () => readLine(l.dir, alive).filter(waiter => waiter.resumes !== undefined).length === 2);
  assert.deepEqual(readLine(l.dir, alive).map(waiter => [waiter.resumes, waiter.arrived]), [[older.id, 1000], [younger.id, 2000]]);
  assert.deepEqual([older, younger].map(job => l.growth().find(row => row.id === job.id)?.bytes), [0, 0], "queued resumes charge nothing");
  l.read({ ...reading(10 * GiB), wallClock: { kind: "fixed", now: 5000 } });
  assert.equal(await outcomes[0], "resumed", "the older resume starts on the 10 GiB: the younger, still queued, charges it nothing");
  assert.equal(logRecords(l.dir).filter(row => row.kind === "start").at(-1)!.growth_bytes, 0);
  // Control: once the older one has started, its growth is a started job's, and the younger counts it.
  assert.equal(l.growth().find(row => row.id === older.id)?.bytes, 8 * GiB);
  await waitFor("the younger resume held by the older one's growth", () => said.get(younger.id)!.some(line => /2\.0 GiB of room \(10\.0 GiB available, 8\.0 GiB still to come for 1 started job, most for older agent build/.test(line)));
  aborts[1]!.abort(new Error("seen"));
  assert.equal(await outcomes[1], "withdrawn");
  await hooks[1]!.end();
  assert.deepEqual(readDiskPauses(l.dir, younger.id), [], "a withdrawn resume leaves its pause to the hook's end");
});

test("a disk wait beside other work in its job pauses nothing: the job's growth stays counted and the agent waits", async t => {
  const { group, l } = pauseLine(t, "disk-pause-beside", 18 * GiB, [...chainOf(), BESIDE]);
  const run = fullCheckRun(l.dir, group);
  writeStarted(l.dir, run);
  t.after(() => leaveStarted(l.dir, run.id));
  const said: string[] = [];
  const hook = diskPauseHook({ ...l.env, [JOB_ENV]: run.id }, l.host, line => said.push(line), { everyMs: 5 })!;
  await hook.refused({ what: "the release build", since: new Date(2000).toISOString() });
  await hook.refused({ what: "the release build", since: new Date(2000).toISOString() });
  assert.deepEqual(said, [`memory: full check run core-e8804c0494f3 keeps its growth counted while the release build waits for disk: process ${BESIDE} runs in it beside the wait`], "said once");
  assert.deepEqual(readDiskPauses(l.dir, run.id), []);
  assert.equal((await waitsOrStarts(l, agentJob("agent build"))).seen, "waits");
  assert.equal(await hook.admitted(), false, "nothing paused, nothing to resume");
  // A gate run is never paused as a whole: its growth is its steps'.
  const gate: StartedJob = { ...fullCheckRun(l.dir, group), what: "gate run landing", key: null, toCome: 6 * GiB };
  writeStarted(l.dir, gate);
  t.after(() => leaveStarted(l.dir, gate.id));
  const inGate = diskPauseHook({ ...l.env, [JOB_ENV]: gate.id }, l.host, line => said.push(line))!;
  await inGate.refused({ what: "the doctests Rust test build", since: new Date(2000).toISOString() });
  assert.deepEqual(readDiskPauses(l.dir, gate.id), []);
  assert.match(said.at(-1)!, /gate run landing keeps its growth counted .* a gate run's growth is its steps'/);
});

test("a disk pause whose waiting process has gone expires, and goes with its job", async t => {
  const { group, l } = pauseLine(t, "disk-pause-dead", 18 * GiB);
  const run = fullCheckRun(l.dir, group);
  writeStarted(l.dir, run);
  const folder = join(l.dir, STARTED_DIR, `${run.id}.disk`);
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, "gone.json"), JSON.stringify({ version: 1, owner: { ...me, start: "0" }, what: "the release build", since: new Date(2000).toISOString() }));
  assert.equal(l.growth().find(job => job.id === run.id)?.bytes, Math.round(17.6 * GiB), "a dead waiter holds nothing back");
  assert.deepEqual(readdirSync(folder), [], "its file is removed");
  writeFileSync(join(folder, "live.json"), JSON.stringify({ version: 1, owner: me, what: "the release build", since: new Date(2000).toISOString() }));
  assert.equal(l.growth().find(job => job.id === run.id)?.bytes, 0);
  leaveStarted(l.dir, run.id);
  assert.equal(existsSync(folder), false, "the job's pauses leave with it");
});

/** The run's own line as measure-command.ts makes it: an inner line that names the run's machine-line entry, with the candidate's release build job in it. */
function nestedRun(t: TestContext, name: string, available: number) {
  const fixture = pauseLine(t, name, available), { root, group, l } = fixture;
  const run = fullCheckRun(l.dir, group, { id: randomUUID() });
  writeStarted(l.dir, run);
  t.after(() => leaveStarted(l.dir, run.id));
  const inner = join(root, "run-ledger");
  writeLineParent(inner, { line: l.dir, id: run.id });
  const build: StartedJob = { ...fullCheckRun(inner, group), what: "pinned compiler preparation e8804c0494f3", key: "pinned-build", peakBytes: 16 * GiB };
  writeStarted(inner, build);
  t.after(() => leaveStarted(inner, build.id));
  return { ...fixture, run, inner, build, env: { ...l.env, [LINE_ENV]: inner, [JOB_ENV]: build.id } };
}

test("a disk wait in a run's own line pauses the run's entry in the machine's line and resumes it there; an agent that started meanwhile counts against the resume", async t => {
  const { l, run, inner, build, env } = nestedRun(t, "disk-pause-nested", 18 * GiB);
  assert.deepEqual(outermostJob(env)?.job.id, run.id);
  const said: string[] = [];
  const hook = diskPauseHook(env, l.host, line => said.push(line), { everyMs: 5 })!;
  await hook.refused({ what: "the release build", since: new Date(2000).toISOString() });
  assert.equal(readDiskPauses(l.dir, run.id).length, 1, "the machine's entry is paused");
  assert.deepEqual(readDiskPauses(inner, build.id), [], "the inner entry is not");
  const agent = await l.start(agentJob("agent build during the pause"));
  l.read({ ...reading(3 * GiB), wallClock: { kind: "fixed", now: 5000 } });
  const abort = new AbortController(), lines: string[] = [];
  const laterAgent = l.start(agentJob("later agent build"), { signal: abort.signal, report: line => lines.push(line) }).then(held => { held.release(); return "started"; }, () => "withdrawn");
  let resumed = false;
  const resume = hook.admitted().then(paused => { resumed = paused; });
  await waitFor("the resume in the machine's line", () => readLine(l.dir, alive).some(waiter => waiter.resumes === run.id));
  assert.deepEqual(readLine(inner, alive), [], "nothing waits in the run's own line");
  await waitFor("the resume to wait for the agent's memory", () => said.some(line => line.includes("waits (culprit-search)") && line.includes("below the 4.0 GiB start floor")));
  await waitFor("the later agent behind it", () => lines.some(line => line.includes("ahead of it, first the release build, resuming full check run core-e8804c0494f3")));
  assert.equal(resumed, false);
  agent.release();
  l.read({ ...reading(18 * GiB), wallClock: { kind: "fixed", now: 5000 } });
  await resume;
  assert.equal(resumed, true);
  abort.abort(new Error("seen"));
  assert.equal(await laterAgent, "withdrawn");
});

test("a run's own line that names a gone, replaced or foreign entry stops the walk at the inner entry, which the wait pauses", async t => {
  const { l, group, run, inner, build, env } = nestedRun(t, "disk-pause-stale-parent", 18 * GiB);
  // The controller crashed: its entry's owner has gone.
  writeStarted(l.dir, { ...run, owner: { ...me, start: "0" } });
  assert.equal(outermostJob(env)?.job.id, build.id, "a dead outer entry does not claim");
  // A new run replaced it under a new id; the file still names the old one.
  const next = fullCheckRun(l.dir, group, { id: randomUUID() });
  writeStarted(l.dir, next);
  t.after(() => leaveStarted(l.dir, next.id));
  assert.equal(outermostJob(env)?.job.id, build.id, "a replaced outer entry does not claim");
  // A file naming an entry of another line's identity, or naming nothing readable.
  writeLineParent(inner, { line: join(l.dir, "..", "elsewhere"), id: next.id });
  assert.equal(outermostJob(env)?.job.id, build.id);
  writeFileSync(join(inner, LINE_PARENT_FILE), "{");
  assert.equal(outermostJob(env)?.job.id, build.id);
  const hook = diskPauseHook(env, l.host, () => {}, { everyMs: 5 })!;
  await hook.refused({ what: "the release build", since: new Date(2000).toISOString() });
  assert.equal(readDiskPauses(inner, build.id).length, 1, "the inner entry is paused in its own line");
  await hook.end();
  assert.deepEqual(readDiskPauses(inner, build.id), []);
  removeLineParent(inner);
  assert.equal(existsSync(join(inner, LINE_PARENT_FILE)), false);
});

test("the disk loop reads the disk again after its resume: a disk that filled while it waited for memory pauses the job again at the same arrival", async t => {
  const { root, memory, group, l } = pauseLine(t, "disk-pause-refill", 3 * GiB);
  const run = fullCheckRun(l.dir, group);
  writeStarted(l.dir, run);
  t.after(() => leaveStarted(l.dir, run.id));
  const packet = join(root, "disk-capacity.json");
  writeFileSync(packet, JSON.stringify({ version: 1, pool: null }) + "\n");
  // One owned reading holds the machine's memory and the disk: each write states both.
  const machine = { free: 39 * GiB, available: 3 * GiB };
  const write = () => { ownMemory(memory, { ...reading(machine.available), disk: { freeBytes: machine.free, freeInodes: 100 }, wallClock: { kind: "fixed", now: 5000 } }); };
  const setFree = (bytes: number) => { machine.free = bytes; write(); };
  setFree(39 * GiB);
  const capacity = new DiskCapacity({ env: { ...l.env, NTS_DISK_CAPACITY: packet, [JOB_ENV]: run.id }, pool: null });
  const pauses: number[] = [], resumes: number[] = [];
  // Reclamation is paced over the whole admission: a resume does not start its pace again.
  let reclaims = 0;
  capacity.reclaim = () => { reclaims++; return null; };
  let phase = 0;
  const reading_ = capacity.reading.bind(capacity);
  capacity.reading = path => {
    const paused = readDiskPauses(l.dir, run.id).length;
    // Each time the wait has paused the run, the disk frees.
    if (paused && pauses.length === phase) { pauses.push(paused); setFree(41 * GiB); }
    return reading_(path);
  };
  const said: string[] = [];
  await capacity.admit(join(root, "target"), "the release build", { everyMs: 1, report: line => {
    said.push(line);
    const resume = readLine(l.dir, alive).find(waiter => waiter.resumes === run.id);
    if (!resume || !line.includes("resuming") || !line.includes(" waits (")) return;
    resumes.push(resume.arrived);
    // The first resume waits for memory while the disk fills again; then both free.
    if (phase === 0) setFree(39 * GiB);
    phase++;
    machine.available = 18 * GiB;
    write();
  } });
  assert.deepEqual(pauses, [1, 1], "paused, then paused again once the resumed run read the disk filled");
  assert.deepEqual(resumes, [1000], "the first resume waited at the run's own arrival");
  assert.equal(reclaims, 1, "one reclamation: the refusal after the resume is within the first one's pace");
  assert.equal(said.filter(line => line.startsWith("disk: the release build waits for disk")).length, 2, "two disk waits");
  assert.equal(logRecords(l.dir).filter(row => row.kind === "start" && row.what === "the release build, resuming full check run core-e8804c0494f3").length, 2, "two resumes through the line");
  assert.deepEqual(readDiskPauses(l.dir, run.id), [], "nothing left paused");
  assert.deepEqual(capacity.diskWaits(), []);
});

// ---------------------------------------------------------------------------
// Mixed revisions: the machine's line has readers on older pool branches.
// ---------------------------------------------------------------------------

/** main just before disk pauses: the line reader of every branch cut before them. */
const PRE_PAUSE_MAIN = "864aa2d3c98d9044e4ef4d0ec5eccf175d643382";
type LineReader = Pick<typeof import("./live-admission.ts"), "admitLive" | "decideStart" | "readLine" | "readStarted" | "startedGrowth">;

/** main's own live-admission.ts at PRE_PAUSE_MAIN, staged with its module closure. */
async function olderReader(t: TestContext): Promise<LineReader> {
  const root = testScratch(t, "older-line-reader"), source = join(root, "source"), stage = join(root, "stage");
  mkdirSync(source);
  const repository = fileURLToPath(new URL("../..", import.meta.url));
  const archive = execFileSync("git", gitArguments(["archive", PRE_PAUSE_MAIN, "tooling"]), { cwd: repository, maxBuffer: 2 ** 30 });
  execFileSync("tar", ["-x", "-C", source], { input: archive });
  copyModuleClosure(["tooling/gate/live-admission.ts"], stage, { sourceRoot: source });
  return await import(pathToFileURL(join(stage, "tooling/gate/live-admission.ts")).href) as LineReader;
}

test("mixed revisions: an older reader counts a paused job in full, agrees on the head across distinct arrivals, keeps a resume that shares its job's id, and never over-commits", async t => {
  const older = await olderReader(t);
  const { group, l } = pauseLine(t, "mixed-revision-line", 18 * GiB);
  // The resume's id is its start's place id, here the started entry's own id, as admit.ts and measure-command.ts register it.
  const base = fullCheckRun(l.dir, group);
  const run: StartedJob = { ...base, place: { arrived: 1000, pid: me.pid, id: base.id } };
  writeStarted(l.dir, run);
  t.after(() => leaveStarted(l.dir, run.id));
  const hook = diskPauseHook({ ...l.env, [JOB_ENV]: run.id }, l.host, () => {}, { everyMs: 5 })!;
  await hook.refused({ what: "the release build", since: new Date(2000).toISOString() });
  const agent = waiter("agent-build", "agent", 5000);
  // What each reader observes: the same machine (the current reading's, since the older one reads the
  // landing's kernel protection from the host's slices, which this fixture does not have), and the register as that reader reads it.
  const olderObservation = () => ({ ...liveObservation(l.host, l.dir), growth: older.startedGrowth(l.dir, l.host) });

  // 1. The older reader counts the paused forecast in full and waits; this reader starts. The older one never sees more room.
  const before = older.decideStart(agent, [agent], olderObservation()), now = decideStart(agent, [agent], liveObservation(l.host, l.dir));
  assert.deepEqual([before.start, Math.round(before.roomBytes / 2 ** 20)], [false, Math.round((18 - 17.6) * 1024)], "the older reader sees 0.4 GiB of room");
  assert.equal(now.start, true);
  assert.ok(before.roomBytes <= now.roomBytes, "an older reader is only ever more conservative");

  // 2. Distinct arrivals: the resume at the run's place (1000), an older reader's agent at 5000. Both readers name the resume as head.
  l.read({ ...reading(3 * GiB), wallClock: { kind: "fixed", now: 5000 } });
  const resumeAbort = new AbortController();
  const resume = hook.admitted(resumeAbort.signal).then(() => "resumed" as const, () => "withdrawn" as const);
  await waitFor("the resume in the line", () => readLine(l.dir, alive).some(row => row.resumes === run.id));
  const id = randomUUID(), olderLines: string[] = [];
  const olderAgent = older.admitLive({ rank: "agent", what: "older agent build", dir: l.dir, host: l.host, id, everyMs: 5, report: line => olderLines.push(line), observe: olderObservation,
    commit: () => writeStarted(l.dir, { version: STARTED_VERSION, id, rank: "agent", what: "older agent build", key: null, owner: me, measure: { cgroup: groupOf("older agent build") },
      peakBytes: 2 * GiB, toCome: null, since: new Date(5000).toISOString() }) }).then(() => "started" as const);
  t.after(() => leaveStarted(l.dir, id));
  await waitFor("the older agent in the line", () => readLine(l.dir, alive).length === 2);
  const seenOlder = older.readLine(l.dir, alive), seenNow = readLine(l.dir, alive);
  assert.deepEqual(seenOlder.map(row => row.id), [run.id, id], "the older reader keeps the resume, whose id is its started job's, at the head");
  assert.deepEqual(seenNow.map(row => row.id), [run.id, id]);
  assert.deepEqual(older.readStarted(l.dir).filter(job => job.id === run.id).length, 1, "the started entry is read once beside the waiter that shares its id");
  const olderAgentWaiter = seenOlder[1]!;
  assert.equal(older.decideStart(olderAgentWaiter, seenOlder, olderObservation()).head?.id, run.id);
  assert.equal(decideStart(olderAgentWaiter, seenNow, liveObservation(l.host, l.dir)).head?.id, run.id);
  await waitFor("the older agent held behind the resume", () => olderLines.some(line => line.includes("ahead of it, first the release build, resuming")));

  // Memory recovers: the resume starts first and commits (its pause goes); then the older agent counts the run's growth again.
  l.read({ ...reading(30 * GiB), wallClock: { kind: "fixed", now: 6000 } });
  assert.equal(await resume, "resumed");
  assert.equal(await olderAgent, "started");
  const starts = logRecords(l.dir).filter(row => row.kind === "start").map(row => [row.id, row.growth_bytes]);
  assert.deepEqual(starts, [[run.id, 0], [id, Math.round(17.6 * GiB)]], "the resume first, at its id; the older agent then counts the resumed run in full");
  assert.deepEqual(readDiskPauses(l.dir, run.id), []);
  await hook.end();
});

test("mixed revisions: on an exact tie of arrival an older reader orders a resume by its own pid, and the two readers' starts still never over-commit", async t => {
  const older = await olderReader(t);
  // Launchers 4000 and 4001 joined at 1000; 4000's build (child 4020) waited for disk with its 8 GiB forecast paused, and resumes.
  const second = waiter("launcher-4001", "agent", 1000, { pid: 4001 });
  const resume = waiter("launcher-4000", "agent", 1000, { pid: 4020, resumes: "launcher-4000", placed: { pid: 4000 }, entered: 9000 });
  const line = [second, resume];
  const paused = { id: "launcher-4000", what: "agent build 4000", rank: "agent" as const, bytes: 0, diskPause: { what: "its build", since: "1970-01-01T00:00:02.000Z", heldBytes: 8 * GiB } };
  // The older reader reads no pause: it counts the 8 GiB forecast.
  const olderGrowth = [{ id: paused.id, what: paused.what, rank: paused.rank, bytes: 8 * GiB }];
  for (const available of [3, 12]) {
    const decisions = {
      older: older.decideStart(second, line, machine({ availableBytes: available * GiB, growth: olderGrowth })),
      now: decideStart(second, line, machine({ availableBytes: available * GiB, growth: [paused] })),
      resume: decideStart(resume, line, machine({ availableBytes: available * GiB, growth: [paused] })),
    };
    if (available === 3) { assert.deepEqual([decisions.older.start, decisions.now.start, decisions.resume.start], [false, false, false], "at 3 GiB nothing starts"); continue; }
    // The remaining tie: the older reader puts launcher 4001 (pid 4001 < 4020) first and starts it at 4 GiB of room; this reader puts the resume first.
    assert.deepEqual([decisions.older.start, decisions.older.head, decisions.older.roomBytes], [true, null, 4 * GiB]);
    assert.equal(decisions.now.head?.id, "launcher-4000");
    assert.equal(decisions.resume.start, true);
  }
  // The older reader's start registers launcher 4001's 9 GiB forecast under the lock; the resume then counts it and waits: 3 GiB of room.
  const after = decideStart(resume, [resume], machine({ availableBytes: 12 * GiB, growth: [paused, { id: "launcher-4001", what: "agent build 4001", rank: "agent", bytes: 9 * GiB }] }));
  assert.deepEqual([after.start, after.roomBytes], [false, 3 * GiB], "no over-commit: the resume waits for the room the older reader's start took");
});
