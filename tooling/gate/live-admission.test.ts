// Live memory admission (live-admission.ts): the start decision as a pure
// function over injected observations, the line's files with a dead waiter,
// a waiter held behind a live higher-rank one, and the ledger in the trial:
// admitting at once while recording what it would have held. Nothing here
// reads the machine's memory or sets a slice: every observation is injected
// or comes from the test's own capability (ownMemory).
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import {
  admitLive, decideStart, enterLine, landingHeadroom, landingP90, landingPeaks, liveObservation, readLine, recordRunPeak, RUN_PEAK_BASIS, RunPeakSampler,
  START_FLOOR_BYTES, PRESSURE_FULL_MAX, TRIAL_LOG_DIR, SETTLE_MS, TrialFollow, rankGroup, countedGrowth, type AdmissionObservation, type AdmittedGrowth, type Waiter,
} from "./live-admission.ts";
import { keepRankSlices, parseShown, rankSliceProperties, RANK_SLICES_KEPT_MS, sliceChanges } from "./rank-slices.ts";
import { mkdirSync } from "node:fs";
import type { HostObservations } from "./host-observations.ts";
import { partsToCome, RESERVATION_PER_PEAK } from "./step-scheduling.ts";
import { alive, ledgerGrowth, LEDGER_ENV, lockLedger, processIdentity, readLedger, reserve, type JointAdmission, type Reservation } from "./memory-ledger.ts";
import { observedRun } from "../landing/run-observations-fixture.ts";
import { FAIL_FAST_STOP } from "./fail-fast.ts";
import { killCause } from "./scopes/step-scope.ts";
import { hostObservations, parseUnreclaimed } from "./host-observations.ts";
import { ownMemory } from "./test-memory.ts";
import { declareOwnMembers } from "./test-cgroup-members.ts";
import { testScratch } from "./test-scratch.ts";
import { waitFor } from "./test-wait.ts";
import { RANK_SLICE, RANK_SLICES } from "./ranks.ts";

const GiB = 2 ** 30;
const me = processIdentity(process.pid)!;
const waiter = (id: string, rank: Waiter["rank"], arrived: number, fields: Partial<Waiter> = {}): Waiter => ({ id, rank, arrived, ...me, what: id, ...fields });
const machine = (fields: Partial<AdmissionObservation> = {}): AdmissionObservation =>
  ({ availableBytes: 16 * GiB, memoryFullAvg10: 0, landingChargeBytes: null, landingP90Bytes: 10 * GiB, growth: [], ...fields });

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
  assert.equal(landing.start, true, "the landing's own start subtracts nothing");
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
  const admitted = admitLive({ rank: "agent", what: "an agent's build", dir, host, self: me, alive, askedBytes: 6 * GiB, everyMs: 5, report: line => lines.push(line), growth: () => [],
    observe: () => { decisions++; return machine({ availableBytes: 30 * GiB }); } }).then(start => { started = true; return start; });
  await waitFor("three decisions behind the landing", () => decisions >= 3);
  assert.equal(started, false);
  assert.match(lines[0]!, /an agent's build waits \(agent\): 1 ahead of it, first landing \(landing\)/);
  assert.equal(readLine(dir, alive).length, 2, "the agent's own waiter is in the line while it waits");
  sleeper.kill();
  const start = await admitted;
  assert.equal(readLine(dir, alive).length, 0, "it left the line as it started, and the landing's dead file went");
  assert.ok(start.waitedMs >= 0 && start.decision.start);
  const log = readFileSync(join(dir, TRIAL_LOG_DIR, readdirSync(join(dir, TRIAL_LOG_DIR))[0]!), "utf8").trim().split("\n").map(line => JSON.parse(line));
  assert.equal(log.length, 1);
  assert.equal(log[0].kind, "start");
  assert.equal(log[0].asked_bytes, 6 * GiB, "the trial's size class is what the ledger would have reserved");
  assert.equal(log[0].rank, "agent");
});

test("a withdrawn waiter leaves the line", async t => {
  const dir = testScratch(t, "live-admission-withdraw");
  const host = hostObservations(ownMemory(join(dir, "memory")));
  const abort = new AbortController();
  let decisions = 0;
  const waiting = admitLive({ rank: "agent", what: "a job", dir, host, self: me, alive, everyMs: 5, signal: abort.signal, report: () => {}, growth: () => [],
    observe: () => { decisions++; return machine({ availableBytes: GiB }); } });
  await waitFor("a decision below the floor", () => decisions >= 2);
  assert.equal(readLine(dir, alive).length, 1);
  abort.abort(new Error("withdrawn"));
  await assert.rejects(waiting, /withdrawn/);
  assert.equal(readLine(dir, alive).length, 0);
});

test("the landing headroom reads the newest twenty landing peaks however many days back they lie", t => {
  const dir = testScratch(t, "live-admission-old-peaks"), log = join(dir, TRIAL_LOG_DIR);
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

test("the landing's run peaks in the trial log size its headroom; other ranks' do not", t => {
  const dir = testScratch(t, "live-admission-peaks");
  recordRunPeak(dir, "landing", "landing run", 9 * GiB, 11 * GiB, () => {}, true);
  recordRunPeak(dir, "agent", "agent run", 20 * GiB, null, () => {}, true);
  recordRunPeak(dir, "landing", "landing run", 7 * GiB, 17 * GiB, () => {}, true);
  assert.deepEqual(landingPeaks(dir), [9 * GiB, 7 * GiB], "the basis's peaks, never the cache-inclusive memory.peak beside them");
  assert.equal(landingP90(landingPeaks(dir)), 9 * GiB);
});

test("a landing peak on any other basis is excluded by its basis: the trial's first, cache-inclusive memory.peak record never sizes the headroom", t => {
  const dir = testScratch(t, "live-admission-basis"), log = join(dir, TRIAL_LOG_DIR);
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
function landingHost(state: { stat: string; full: number; machineFull: number; fail?: boolean }) {
  const own = "/user.slice/user-1000.slice/user@1000.service/app.slice/x.scope";
  const reading = (full: number, total: number) => ({ identity: "x", resources: { memory: { some: { avg10: full * 2, totalUsec: total * 2 }, full: { avg10: full, totalUsec: total } } } });
  const host = {
    ownCgroup: () => own,
    memory: () => ({ availableBytes: 20 * GiB, totalBytes: 32 * GiB }),
    machinePressure: () => reading(state.machineFull, 9),
    cgroupPressure: () => { if (state.fail) throw new Error("gone"); return reading(state.full, 1000 * state.full); },
    cgroupText: (_group: string, file: string) => { if (state.fail || file !== "memory.stat") throw new Error("gone"); return state.stat; },
    cgroupChildren: () => [rankGroup({ ownCgroup: () => own }, "landing")],
    cgroupPopulation: () => ({ pids: [1], unnamed: 0 }),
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
  const dir = testScratch(t, "live-admission-peak-cutover"), log = join(dir, TRIAL_LOG_DIR);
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
  const ran = await f.execute(["clippy"], { owned: { [LEDGER_ENV]: dir } });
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
    const ran = await f.execute(steps, { attempts: 2, owned: { [LEDGER_ENV]: dir } });
    assert.equal(ran.state, verdict, name);
    assert.equal(attempts, name === "retried" || name === "held" ? 2 : 1, name);
    assert.throws(f.tickLandingPeak, /unexpected effect: landing peak tick/);
  }
  const log = join(dir, TRIAL_LOG_DIR);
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
  const records = readdirSync(join(dir, TRIAL_LOG_DIR)).flatMap(day => readFileSync(join(dir, TRIAL_LOG_DIR, day), "utf8").trim().split("\n").map(line => JSON.parse(line)))
    .filter(r => r.kind === "landing-pressure");
  assert.deepEqual(records.map(r => [r.id, r.phase, r.cgroup, r.slice.full_avg10, r.slice.full_total_usec, r.machine.full_avg10, r.slice_full_avg10_max]),
    [["run-1", "start", landing.group, 0.5, 500, 1.5, undefined], ["run-1", "end", landing.group, 2, 2000, 1.5, 7]]);
  const agent = new RunPeakSampler(host, "agent", "/the/run.slice");
  assert.equal(agent.group, "/the/run.slice");
  agent.sample(); agent.pressure(dir, "run-2", "start", () => {});
  assert.equal(agent.peakBytes(), 3 * GiB + GiB);
  assert.equal(readdirSync(join(dir, TRIAL_LOG_DIR)).flatMap(day => readFileSync(join(dir, TRIAL_LOG_DIR, day), "utf8").trim().split("\n")).filter(line => line.includes("run-2")).length, 0);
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

test("in the trial the machine's ledger admits at once and records that it would have held the job", async t => {
  const root = testScratch(t, "live-admission-ledger");
  // 6 GiB available: room for the line's 4 GiB floor, not for a 12 GiB reservation and the ledger's 2 GiB floor.
  const env = ownMemory(join(root, "memory"), { availableKiB: 6 * 2 ** 20 }), dir = env.NTS_MEMORY_LEDGER;
  const reservation = await reserve({ bytes: 12 * GiB, what: "a large build", priority: "agent" }, { env, dir, admission: "live", report: () => {}, used: () => 0 });
  t.after(() => reservation.release());
  assert.equal(reservation.active(), true, "admitted without waiting for the ledger's room");
  const days = readdirSync(join(dir, TRIAL_LOG_DIR));
  const log = days.flatMap(day => readFileSync(join(dir, TRIAL_LOG_DIR, day), "utf8").trim().split("\n").map(line => JSON.parse(line)));
  assert.deepEqual(log.map(record => record.kind), ["counterfactual", "start"], "a start is recorded once its entry is admitted");
  assert.equal(log[1].id, reservation.id, "a start's id is the entry it admits, which its follow names");
  assert.equal(log[0].ledger, "would wait");
  assert.equal(log[0].request.bytes, 12 * GiB);
  assert.equal(log[0].request.fits, false, "the ledger's own reading: it could not fit even were every admitted job to end");
  assert.equal(log[0].machine.available_bytes, 6 * GiB);
});

test("a ledger in a test's own directory keeps its queue unless the trial is asked for", async t => {
  const root = testScratch(t, "live-admission-ledger-queue");
  const env = ownMemory(join(root, "memory"), { availableKiB: 6 * 2 ** 20 }), dir = env.NTS_MEMORY_LEDGER;
  const abort = new AbortController();
  const lines: string[] = [];
  const waiting = reserve({ bytes: 12 * GiB, what: "a large build", priority: "agent" }, { env, dir, report: line => lines.push(line), signal: abort.signal, everyMs: 5, used: () => 0 });
  await waitFor("the ledger's own wait", () => lines.some(line => line.includes("waits for 12.0 GiB")));
  abort.abort(new Error("withdrawn"));
  await assert.rejects(waiting, "the ledger's own wait is withdrawn");
  assert.equal(readLine(dir, alive).length, 0, "nothing joined the live line");
});

test("the rank slices: weights by rank, the landing and nts.slice protected to the p90, and no rank capped", () => {
  const wanted = rankSliceProperties(10 * GiB + 1);
  const p90 = String(10 * GiB + 2 ** 20);
  assert.deepEqual(wanted[RANK_SLICE], { MemoryLow: p90, MemoryHigh: "infinity" });
  assert.deepEqual(wanted[RANK_SLICES.landing], { CPUWeight: "1000", MemoryLow: p90, MemoryHigh: "infinity" });
  assert.deepEqual(wanted[RANK_SLICES.agent], { CPUWeight: "100", MemoryLow: "0", MemoryHigh: "infinity" }, "a lower rank is reclaimed first under pressure, never capped");
  assert.equal(wanted[RANK_SLICES["full-check"]]!.CPUWeight, "10");
  for (const rank of ["agent", "full-check", "culprit-search"] as const) assert.equal(rankSliceProperties(30 * GiB)[RANK_SLICES[rank]]!.MemoryHigh, "infinity", `${rank} is never capped, whatever the landing p90`);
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

test("a started job's follow writes its settled sample once a minute has passed, and its end with its cgroup's stall and kills", t => {
  const dir = testScratch(t, "live-admission-follow");
  let now = 1000, available = 7 * GiB, stall = 1_000_000, kills = 1, identity = "scope:1";
  const pressure = (some: number) => ({ identity, resources: { memory: { some: { avg10: 0, totalUsec: some }, full: { avg10: 0, totalUsec: some / 2 } } } });
  const host = { now: () => now, memory: () => ({ availableBytes: available, totalBytes: 32 * GiB }),
    machinePressure: () => ({ identity: "machine", resources: { memory: { full: { avg10: 0.5, totalUsec: 0 } } } }),
    cgroupPressure: () => pressure(stall), cgroupText: () => `low 0\nhigh 3\nmax 0\noom 0\noom_kill ${kills}\n` } as unknown as HostObservations;
  const follow = new TrialFollow(dir, "job-1", host, { report: () => {} });
  const records = () => readdirSync(join(dir, TRIAL_LOG_DIR)).flatMap(day => readFileSync(join(dir, TRIAL_LOG_DIR, day), "utf8").trim().split("\n").map(line => JSON.parse(line)));
  follow.observe("/job.scope");
  now += SETTLE_MS - 1; follow.tick();
  assert.throws(() => records(), /ENOENT/, "nothing before a minute");
  now += 1; available = 5 * GiB; follow.tick(); follow.tick();
  assert.deepEqual(records().map(r => [r.kind, r.id, r.available_bytes, r.memory_full_avg10]), [["settled", "job-1", 5 * GiB, 0.5]], "once");
  stall = 4_000_000; kills = 3; follow.observe("/job.scope");
  follow.end(6 * GiB); follow.end(7 * GiB);
  const end = records().filter(r => r.kind === "end");
  assert.equal(end.length, 1);
  assert.deepEqual([end[0].id, end[0].peak_bytes, end[0].cgroup, end[0].stall_some_s, end[0].stall_full_s, end[0].oom_kill], ["job-1", 6 * GiB, "/job.scope", 3, 1.5, 2]);
  // A job that moves into a scope of its own is counted from that scope's first reading.
  const moved = new TrialFollow(dir, "job-2", host, { settle: false, report: () => {} });
  moved.observe("/admit.scope"); identity = "scope:2"; stall = 500_000; moved.observe("/job.scope"); stall = 700_000; moved.observe("/job.scope");
  moved.end(GiB);
  assert.equal(records().find(r => r.kind === "end" && r.id === "job-2").stall_some_s, 0.2);
  now += 10 * SETTLE_MS; moved.tick();
  assert.equal(records().filter(r => r.kind === "settled").length, 1, "a follow told not to settle never does");
});

test("a process trusts the rank slices it set for the same p90, and reads them again after ten minutes or a change", () => {
  const calls: number[] = [];
  const ensure = (p90: number) => { calls.push(p90); return []; };
  assert.deepEqual(keepRankSlices(7 * GiB, 0, ensure), []);
  assert.equal(keepRankSlices(7 * GiB, RANK_SLICES_KEPT_MS - 1, ensure), null);
  assert.deepEqual(keepRankSlices(8 * GiB, RANK_SLICES_KEPT_MS - 1, ensure), [], "a new p90");
  assert.deepEqual(keepRankSlices(8 * GiB, 2 * RANK_SLICES_KEPT_MS, ensure), [], "ten minutes on");
  assert.deepEqual(calls, [7 * GiB, 8 * GiB, 8 * GiB]);
});

test("a growth waiting in the live line is withdrawn by its reservation's release", async t => {
  const root = testScratch(t, "live-admission-growth");
  const memory = join(root, "memory"), env = ownMemory(memory, { availableKiB: 6 * 2 ** 20 }), dir = env.NTS_MEMORY_LEDGER;
  const reservation = await reserve({ bytes: GiB, what: "a gate run", priority: "agent" }, { env, dir, admission: "live", report: () => {}, used: () => 0, everyMs: 5 });
  ownMemory(memory, { availableKiB: 2 * 2 ** 20 });
  const growing = reservation.grow(GiB);
  await waitFor("the growth to wait in the line", () => readLine(dir, alive).length === 1);
  await assert.rejects(reservation.grow(GiB), /already waits to grow/, "one growth at a time, from the moment it waits in the line");
  reservation.release();
  await assert.rejects(growing, /released while it waited to grow/);
  assert.equal(readLine(dir, alive).length, 0);
});

// ---------------------------------------------------------------------------
// The growth still to come of admitted jobs (#1199).
// ---------------------------------------------------------------------------

const growing = (id: string, rank: Waiter["rank"], bytes: number): AdmittedGrowth => ({ id, what: id, rank, bytes });

test("a start counts the growth still to come of admitted jobs at its rank or higher, a landing's only as its headroom", () => {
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
  assert.deepEqual([landing.growthBytes, landing.start], [0, true], "a landing is never held by any admitted job's growth");
  const background = decideStart(waiter("b", "full-check", 1), [], observation);
  assert.equal(background.growthBytes, 29 * GiB);
  assert.equal(background.start, false);
  assert.match(background.reason!, /29\.0 GiB still to come for 3 started jobs, most for records \(20\.0 GiB\)/);
  assert.deepEqual(countedGrowth("full-check", growth).map(job => job.id), ["records", "agent-build", "culprit"], "the largest first");
});

test("everyone behind a head held by growth is held too: the head counts no more growth than they do", () => {
  const growth = [growing("survey", "agent", 10 * GiB)];
  const head = waiter("head", "agent", 1), behind = waiter("behind", "full-check", 2);
  const observation = machine({ availableBytes: 12 * GiB, landingP90Bytes: 0, growth });
  assert.equal(decideStart(head, [head, behind], observation).start, false);
  assert.equal(decideStart(behind, [behind], observation).start, false, "alone, the lower rank counts at least as much");
});

/** The machine's PSI as an owned capability reads it, at `full` avg10. */
const psi = (full: number) => {
  const resource = (avg10: number) => ({ some: { avg10, totalUsec: 0 }, full: { avg10, totalUsec: 0 } });
  return { identity: "machine", resources: { cpu: resource(0), memory: resource(full), io: resource(0) } };
};
const reading = (availableBytes: number, full = 0) => ({ availableKiB: availableBytes / 1024,
  pressure: { kind: "fixed" as const, ownGroup: "/fixture-runner", machine: psi(full), default: psi(0) } });
type Job = { what: string; priority: Waiter["rank"]; bytes: number; used: number };

/** Admits each job in `dir`'s ledger, live, with the room to start; `used` is what each holds, by name. */
async function admitAll(t: TestContext, memory: string, used: Map<string, number>, jobs: readonly Job[]) {
  const env = ownMemory(memory, reading(64 * GiB)), dir = env.NTS_MEMORY_LEDGER;
  const held: Reservation[] = [];
  for (const job of jobs) {
    used.set(job.what, job.used);
    const reservation = await reserve({ bytes: job.bytes, what: job.what, priority: job.priority }, { env, dir, admission: "live", report: () => {}, used: entry => used.get(entry.what) ?? 0, everyMs: 5 });
    t.after(() => reservation.release());
    held.push(reservation);
  }
  return { env, dir, held };
}

/**
 * Whether a live request of `what` waits on the reading its memory holds
 * now: `ask` makes it, telling `report` its lines; it is withdrawn once it is
 * seen waiting, or returned to the caller's release once it starts.
 */
async function waitsOrStarts(what: string, ask: (signal: AbortSignal, report: (line: string) => void) => Promise<{ release(): void }>) {
  const abort = new AbortController(), lines: string[] = [];
  const outcome = ask(abort.signal, line => lines.push(line)).then(held => { held.release(); return "starts" as const; }, () => "withdrawn" as const);
  const seen = await Promise.race([outcome, waitFor(`${what} to wait or start`, () => lines.some(line => line.includes(`${what} waits`))).then(() => "waits" as const)]);
  abort.abort(new Error("the replay has seen it"));
  await outcome;
  return { seen, lines };
}

const trialRecords = (dir: string) => readdirSync(join(dir, TRIAL_LOG_DIR)).flatMap(day => readFileSync(join(dir, TRIAL_LOG_DIR, day), "utf8").trim().split("\n").map(line => JSON.parse(line)));

// The admitted jobs of the trial's counterfactual at 2026-11-29T07:14:20.299Z
// (~/.cache/nts-scratch/1144/trial-report/ledger.jsonl.gz, request 0a60dc74):
// each one's forecast and its charge then.
const AT_07_14: readonly Job[] = [
  { what: "992 before-native-1", priority: "agent", bytes: 7846494208, used: 1445888 },
  { what: "gate run 1108/survey/run", priority: "agent", bytes: 26881773568, used: 12958474096 },
  { what: "inner loop: the tests", priority: "agent", bytes: 3714056192, used: 622845952 },
  { what: "measurement bench-session", priority: "full-check", bytes: 8359247872, used: 27533312 },
];

/** A forecast's measured peak, as ledgerGrowth reads it: the forecast without the reservation's margin. */
const peakOf = (bytes: number) => Math.floor(bytes / RESERVATION_PER_PEAK);
const toCome = (jobs: readonly Job[]) => jobs.map(job => [job.what, peakOf(job.bytes) - job.used]);

test("the trial's OOM replayed: #1167's start at 07:14:20Z and its 9 GiB growth at 07:15:02Z wait for the started jobs' growth", async t => {
  const root = testScratch(t, "live-admission-oom-replay"), memory = join(root, "memory");
  const used = new Map<string, number>(), charge = (entry: { what: string }) => used.get(entry.what) ?? 0;
  const { env, dir } = await admitAll(t, memory, used, AT_07_14);
  const host = hostObservations(env);
  const read = () => ledgerGrowth(dir, host, charge).map(job => [job.what, job.bytes]).sort();
  assert.deepEqual(read(), toCome(AT_07_14).sort(), "each one's measured peak less its charge");
  // 07:14:20.039Z: the line saw 4,802,867,200 bytes of MemAvailable and 0.43% full avg10.
  ownMemory(memory, reading(4802867200, 0.43));
  const whole = "gate run 1167/runs/whole-first";
  const start = await waitsOrStarts(whole, (signal, report) =>
    reserve({ bytes: GiB, what: whole, priority: "agent" }, { env, dir, admission: "live", report, signal, used: charge, everyMs: 5 }));
  assert.equal(start.seen, "waits", "the second heavy start waits");
  assert.match(start.lines.find(line => line.includes(`${whole} waits`))!,
    /still to come for 3 started jobs, most for gate run 1108\/survey\/run \(8\.0 GiB\)/, "the full check's bench, of a lower rank, is not counted");
  const counted = AT_07_14.filter(job => job.priority === "agent").reduce((sum, job) => sum + peakOf(job.bytes) - job.used, 0);
  assert.ok(4802867200 >= START_FLOOR_BYTES && 4802867200 - counted < START_FLOOR_BYTES, "the rule before #1199 started it; only the growth holds it");

  // Replayed as it happened: the run started, and at 07:15:02.139Z asked to
  // grow by 9 GiB at 4,995,805,184 bytes available, with the charges of the
  // 07:15:02.252Z counterfactual (request e4c696dc).
  ownMemory(memory, reading(64 * GiB));
  used.set(whole, 0);
  const runLines: string[] = [];
  const run = await reserve({ bytes: GiB, what: whole, priority: "agent" }, { env, dir, admission: "live", report: line => runLines.push(line), used: charge, everyMs: 5 });
  t.after(() => run.release());
  for (const [what, bytes] of [[whole, 171134976], ["992 before-native-1", 102326272], ["gate run 1108/survey/run", 9741792280], ["measurement bench-session", 58699776]] as const) used.set(what, bytes);
  ownMemory(memory, reading(4995805184, 0.22));
  const withdraw = new AbortController();
  const grown = run.grow(9 * GiB, { signal: withdraw.signal }).then(() => "grew" as const, () => "withdrawn" as const);
  const seen = await Promise.race([grown, waitFor("its growth to wait", () => runLines.some(line => line.includes(`${whole} (growth) waits`))).then(() => "waits" as const)]);
  withdraw.abort(new Error("the replay has seen it"));
  assert.equal(seen, "waits", "its growth waits too");
  assert.match(runLines.find(line => line.includes("(growth) waits"))!, /most for gate run 1108\/survey\/run \(11\.0 GiB\)/, "the survey, which had given back, has more to come");
  assert.equal(await grown, "withdrawn");
  assert.equal(readLine(dir, alive).length, 0, "the withdrawn growth left the line");
});

test("a light start beside one heavy job still starts", async t => {
  const root = testScratch(t, "live-admission-light-start"), memory = join(root, "memory");
  const used = new Map<string, number>(), charge = (entry: { what: string }) => used.get(entry.what) ?? 0;
  const survey = AT_07_14[1]!;
  const { env, dir } = await admitAll(t, memory, used, [survey]);
  // 20 GiB available: 8.0 GiB still to come for the survey leaves 12 GiB of room.
  ownMemory(memory, reading(20 * GiB));
  const light = await reserve({ bytes: GiB / 2, what: "oracle dependency capture", priority: "agent" }, { env, dir, admission: "live", report: () => {}, used: charge, everyMs: 5 });
  t.after(() => light.release());
  assert.equal(light.active(), true);
  const record = trialRecords(dir).find(row => row.kind === "start" && row.what === "oracle dependency capture")!;
  assert.deepEqual([record.growth_bytes, record.growth.map((job: AdmittedGrowth) => job.what)], [peakOf(survey.bytes) - survey.used, [survey.what]], "the start says what it counted");
  assert.equal(record.room_bytes, 20 * GiB - (peakOf(survey.bytes) - survey.used));
});

test("the growth is the forecast's measured peak, not its reservation margin: where the forecast would hold a start, the peak lets it go", async t => {
  const root = testScratch(t, "live-admission-peak-not-forecast"), memory = join(root, "memory");
  const used = new Map<string, number>(), charge = (entry: { what: string }) => used.get(entry.what) ?? 0;
  const survey = { ...AT_07_14[1]!, used: 20_000_000_000 };
  const { env, dir } = await admitAll(t, memory, used, [survey]);
  const available = 6 * GiB;
  assert.deepEqual(ledgerGrowth(dir, hostObservations(env), charge).map(job => job.bytes), [peakOf(survey.bytes) - survey.used]);
  assert.ok(available - (survey.bytes - survey.used) < START_FLOOR_BYTES, "counting the whole forecast would hold it: the reservation's margin on top of the floor's");
  assert.ok(available - (peakOf(survey.bytes) - survey.used) >= START_FLOOR_BYTES);
  ownMemory(memory, reading(available));
  const started = await reserve({ bytes: GiB, what: "a test run", priority: "agent" }, { env, dir, admission: "live", report: () => {}, used: charge, everyMs: 5 });
  t.after(() => started.release());
  assert.equal(started.active(), true, "the floor is the one margin");
});

test("a job that holds its measured peak stops counting, and one that ends counts nothing", async t => {
  const root = testScratch(t, "live-admission-at-forecast"), memory = join(root, "memory");
  const used = new Map<string, number>(), charge = (entry: { what: string }) => used.get(entry.what) ?? 0;
  const survey = AT_07_14[1]!, native = AT_07_14[0]!;
  const { env, dir, held } = await admitAll(t, memory, used, [survey, native]);
  const host = hostObservations(env);
  ownMemory(memory, reading(4802867200, 0.43));
  const what = "gate run 1167/runs/whole-first";
  const ask = (signal: AbortSignal, report: (line: string) => void) => reserve({ bytes: GiB, what, priority: "agent" }, { env, dir, admission: "live", report, signal, used: charge, everyMs: 5 });
  assert.equal((await waitsOrStarts(what, ask)).seen, "waits");
  used.set(survey.what, peakOf(survey.bytes));
  assert.deepEqual(ledgerGrowth(dir, host, charge).find(job => job.what === survey.what)?.bytes, 0, "at its measured peak, nothing more to come");
  used.set(survey.what, peakOf(survey.bytes) + GiB);
  assert.deepEqual(ledgerGrowth(dir, host, charge).find(job => job.what === survey.what)?.bytes, 0, "past it, never less than nothing");
  assert.equal((await waitsOrStarts(what, ask)).seen, "waits", "the other heavy job still has 5.8 GiB to come");
  held[1]!.release(); await held[1]!.closed;
  assert.deepEqual(ledgerGrowth(dir, host, charge).map(job => job.what), [survey.what], "an ended job has gone from the line's count");
  const started = await ask(new AbortController().signal, () => {});
  t.after(() => started.release());
  assert.equal(started.active(), true, "with the survey past its peak and the other ended, the start goes");
});

test("a job with no history, or a declared size, counts only its live use's margin; a drawing job and its owner count once", async t => {
  const root = testScratch(t, "live-admission-growth-kinds"), memory = join(root, "memory");
  const used = new Map<string, number>(), charge = (entry: { what: string }) => used.get(entry.what) ?? 0;
  const env = ownMemory(memory, reading(64 * GiB)), dir = env.NTS_MEMORY_LEDGER, host = hostObservations(env);
  // The owner's measure is this process's cgroup: the owned observations say it holds this process.
  declareOwnMembers(env, [process.pid]);
  const options = { env, dir, admission: "live" as const, report: () => {}, used: charge, everyMs: 5 };
  used.set("live job", 4 * GiB); used.set("declared job", 4 * GiB); used.set("owner", 2 * GiB); used.set("drawing", GiB);
  const live = await reserve({ bytes: 0, what: "live job", liveUse: true }, options);
  const declared = await reserve({ bytes: 30 * GiB, what: "declared job", declared: true }, options);
  const owner = await reserve({ bytes: 10 * GiB, what: "owner" }, options);
  const drawing = await reserve({ bytes: 4 * GiB, what: "drawing", drawsOn: owner.id }, options);
  for (const held of [live, declared, owner, drawing]) t.after(() => held.release());
  const growth = new Map(ledgerGrowth(dir, host, charge).map(job => [job.what, job.bytes]));
  assert.equal(growth.get("live job"), GiB, "its live use's margin: a quarter of 4 GiB");
  assert.equal(growth.get("declared job"), GiB, "a declared 30 GiB is not trusted as a forecast");
  assert.equal(growth.get("drawing"), peakOf(4 * GiB) - GiB, "the peak of the 4 GiB drawn on the owner, less the 1 GiB held");
  assert.equal(growth.get("owner"), peakOf(6 * GiB) - 2 * GiB, "the peak of 10 GiB less the 4 GiB it lent, less the 2 GiB it holds");
  assert.ok(Math.abs(growth.get("owner")! + growth.get("drawing")! - (peakOf(10 * GiB) - 3 * GiB)) <= 1, "together: the owner's peak less all they hold, once");
});

test("a started job keeps its place in the line until its entry is admitted: a burst's second heavy start sees it ahead, then counts it", async t => {
  const root = testScratch(t, "live-admission-burst"), memory = join(root, "memory");
  const used = new Map<string, number>(), charge = (entry: { what: string }) => used.get(entry.what) ?? 0;
  const env = ownMemory(memory, reading(15 * GiB)), dir = env.NTS_MEMORY_LEDGER;
  const options = { env, dir, admission: "live" as const, used: charge, everyMs: 5 };
  // The ledger's lock held: A's line lets it start, and its entry cannot be admitted yet.
  const lock = lockLedger(dir)!;
  const a = reserve({ bytes: 16 * GiB, what: "first heavy run", priority: "agent" }, { ...options, report: () => {} });
  await waitFor("A in the line", () => readLine(dir, alive).some(waiter => waiter.what === "first heavy run"));
  // B arrives a second later by the owned wall clock, so it is behind A in the line.
  ownMemory(memory, { ...reading(15 * GiB), wallClock: { kind: "fixed", now: 1000 } });
  const abort = new AbortController(), lines: string[] = [];
  const b = reserve({ bytes: 16 * GiB, what: "second heavy run", priority: "agent" }, { ...options, report: line => lines.push(line), signal: abort.signal });
  const outcome = b.then(held => { held.release(); return "started" as const; }, () => "withdrawn" as const);
  await waitFor("B to wait behind A", () => lines.some(line => line.includes("1 ahead of it, first first heavy run")));
  assert.equal(readLedger(dir).admitted.length, 0, "A has started in the line but is not counted yet; it holds its place");
  lock.release();
  const first = await a;
  t.after(() => first.release());
  assert.equal(readLine(dir, alive).some(waiter => waiter.what === "first heavy run"), false, "admitted, A has left the line");
  await waitFor("B to count A's growth", () => lines.some(line => /still to come for 1 started job, most for first heavy run \(12\.8 GiB\)/.test(line)));
  abort.abort(new Error("seen"));
  assert.equal(await outcome, "withdrawn", "B never started into A's memory");
  const starts = trialRecords(dir).filter(row => row.kind === "start");
  assert.deepEqual(starts.map(row => row.what), ["first heavy run"], "A's start is recorded once it is admitted, B's never");
});

test("a measurement waits for its CPUs outside the line, keeping its place, and holds nobody behind it while it does", async t => {
  const root = testScratch(t, "live-admission-joint"), memory = join(root, "memory");
  const env = ownMemory(memory, reading(30 * GiB)), dir = env.NTS_MEMORY_LEDGER;
  const options = { env, dir, admission: "live" as const, report: () => {}, used: () => 0, everyMs: 5 };
  let ready = false, free = false, tries = 0, asked = 0;
  const joint: JointAdmission = { ready: () => { asked++; return ready; }, acquire: () => { tries++; return free; } };
  const measured = reserve({ bytes: GiB, what: "a measurement", priority: "agent" }, { ...options, joint });
  await waitFor("its CPUs asked about more than once", () => asked >= 3);
  assert.equal(readLine(dir, alive).length, 0, "while its CPUs are not ready it is not in the line");
  const behind = await reserve({ bytes: GiB, what: "a full check's records", priority: "full-check" }, options);
  t.after(() => behind.release());
  assert.equal(behind.active(), true, "a lower rank starts while the measurement waits for CPUs");
  ready = true;
  const arrivals = new Set<number>();
  await waitFor("its CPUs taken again after the line let it start", () => {
    for (const waiter of readLine(dir, alive)) if (waiter.what === "a measurement") arrivals.add(waiter.arrived);
    return tries >= 3;
  });
  assert.ok(arrivals.size <= 1, "each time it enters the line again, it keeps its first arrival");
  free = true;
  const held = await measured;
  t.after(() => held.release());
  assert.equal(held.active(), true);
  assert.equal(trialRecords(dir).filter(row => row.kind === "start" && row.what === "a measurement").length, 1, "one start, recorded once admitted");
});

test("a gate run's growth still to come is what it publishes from its steps: a share-sized step counts only its margin", async t => {
  // The rule, over a run's parts (step-scheduling.ts's partsToCome).
  assert.equal(partsToCome([{ basis: "share", grant: 14 * GiB, charge: GiB }], 14 * GiB), GiB / 4, "a share of the machine is no forecast: its live margin");
  assert.equal(partsToCome([{ basis: "largest", grant: 6 * GiB, charge: 2 * GiB }], 6 * GiB), GiB / 2);
  assert.equal(partsToCome([{ basis: "measured", grant: 10 * GiB, charge: 3 * GiB }], 10 * GiB), peakOf(10 * GiB) - 3 * GiB, "a measured step: its peak less its charge");
  assert.equal(partsToCome([{ basis: "measured", grant: 10 * GiB, charge: 11 * GiB }], 10 * GiB), 0, "past its peak, nothing");
  assert.equal(partsToCome([{ basis: "measured", grant: 10 * GiB, charge: 3 * GiB }, { basis: "share", grant: 14 * GiB, charge: GiB }], 26 * GiB),
    peakOf(10 * GiB) - 3 * GiB + GiB / 4 + peakOf(2 * GiB), "and the peak of what it holds unspent for steps about to start");
  // The ledger counts the run's own figure, not its share-sized bytes.
  const root = testScratch(t, "live-admission-run-to-come"), memory = join(root, "memory");
  const env = ownMemory(memory, reading(64 * GiB)), dir = env.NTS_MEMORY_LEDGER, host = hostObservations(env);
  const used = new Map([["gate run with a new step", GiB]]), charge = (entry: { what: string }) => used.get(entry.what) ?? 0;
  const options = { env, dir, admission: "live" as const, report: () => {}, used: charge, everyMs: 5 };
  const run = await reserve({ bytes: 14 * GiB, what: "gate run with a new step", priority: "agent", toCome: GiB / 4 }, options);
  t.after(() => run.release());
  assert.deepEqual(ledgerGrowth(dir, host, charge).map(job => job.bytes), [GiB / 4]);
  ownMemory(memory, reading(5 * GiB));
  const beside = await reserve({ bytes: GiB, what: "an agent's tests", priority: "agent" }, options);
  t.after(() => beside.release());
  assert.equal(beside.active(), true, "14 GiB of share does not hold a start at 5 GiB available");
  ownMemory(memory, reading(64 * GiB));
  await run.grow(4 * GiB);
  assert.equal(ledgerGrowth(dir, host, charge).find(job => job.what === "gate run with a new step")!.bytes, GiB / 4 + peakOf(4 * GiB), "an admitted growth counts its peak until the run publishes again");
  assert.equal(await run.toCome(3 * GiB, run.bytes), true);
  assert.equal(ledgerGrowth(dir, host, charge).find(job => job.what === "gate run with a new step")!.bytes, 3 * GiB);
});

test("a run's figure computed before a growth never overwrites the peak that growth added, so a start behind the growth counts it", async t => {
  const root = testScratch(t, "live-admission-stale-to-come"), memory = join(root, "memory");
  const env = ownMemory(memory, reading(64 * GiB)), dir = env.NTS_MEMORY_LEDGER, host = hostObservations(env);
  const used = new Map([["gate run", GiB]]), charge = (entry: { what: string }) => used.get(entry.what) ?? 0;
  const options = { env, dir, admission: "live" as const, report: () => {}, used: charge, everyMs: 5 };
  const run = await reserve({ bytes: 4 * GiB, what: "gate run", priority: "agent", toCome: GiB }, options);
  t.after(() => run.release());
  // The runner samples before its growth: its figure does not hold the growth.
  const before = run.bytes, stale = GiB;
  // The lock is held while the growth and the stale write both wait for it; the growth gets it first.
  const lock = lockLedger(dir)!;
  const grown = run.grow(8 * GiB);
  lock.release();
  await grown;
  assert.equal(ledgerGrowth(dir, host, charge)[0]!.bytes, GiB + peakOf(8 * GiB), "the growth added its peak");
  assert.equal(await run.toCome(stale, before), false, "computed for the bytes before the growth, it is not written");
  assert.equal(ledgerGrowth(dir, host, charge)[0]!.bytes, GiB + peakOf(8 * GiB), "and the growth's peak stays counted");
  // A start that waited behind the growth: room for the floor beside the stale figure, not beside the growth's peak.
  ownMemory(memory, reading(START_FLOOR_BYTES + GiB + GiB / 2));
  const lines: string[] = [], abort = new AbortController();
  const next = reserve({ bytes: GiB, what: "the next start", priority: "agent" }, { ...options, report: line => lines.push(line), signal: abort.signal })
    .then(held => { held.release(); return "started" as const; }, () => "withdrawn" as const);
  await waitFor("the next start to count the growth", () => lines.some(line => line.includes("most for gate run")));
  abort.abort(new Error("seen"));
  assert.equal(await next, "withdrawn");
  // Computed against the bytes it holds now, the run's figure is written.
  assert.equal(await run.toCome(2 * GiB, run.bytes), true);
  assert.equal(ledgerGrowth(dir, host, charge)[0]!.bytes, 2 * GiB);
});

test("a newer arrival ordered ahead of a started job (the same rank, an earlier stamp) still counts it: the line decides again under the ledger's lock", async t => {
  const root = testScratch(t, "live-admission-ordered-ahead"), memory = join(root, "memory");
  const env = ownMemory(memory, { ...reading(15 * GiB), wallClock: { kind: "fixed", now: 1000 } }), dir = env.NTS_MEMORY_LEDGER;
  const options = { env, dir, admission: "live" as const, used: () => 0, everyMs: 5 };
  const lock = lockLedger(dir)!;
  const ask = (what: string) => {
    const lines: string[] = [], abort = new AbortController();
    const held = reserve({ bytes: 16 * GiB, what, priority: "agent" }, { ...options, report: line => lines.push(line), signal: abort.signal });
    const outcome = held.then(reservation => { t.after(() => reservation.release()); return "admitted" as const; }, () => "withdrawn" as const);
    return { what, lines, abort, outcome };
  };
  // A alone is the head: its line lets it start, and its admission waits for the lock.
  const a = ask("first heavy run");
  await waitFor("A in the line", () => readLine(dir, alive).some(waiter => waiter.what === "first heavy run"));
  // B arrives later with an earlier stamp: it sorts ahead of A, so its line does not see A ahead, and A is not counted yet.
  ownMemory(memory, { ...reading(15 * GiB), wallClock: { kind: "fixed", now: 0 } });
  const b = ask("second heavy run");
  await waitFor("B in the line, ahead of A", () => readLine(dir, alive)[0]?.what === "second heavy run");
  // A line's first decision runs in the same turn that writes its waiter's file,
  // and a wait is reported in that turn: seen in the line, each has decided.
  assert.ok(![a, b].some(job => job.lines.some(line => line.includes(" waits "))), "outside the lock both lines let them start");
  lock.release();
  await waitFor("one of them admitted", () => readLedger(dir).admitted.length === 1);
  const admitted = readLedger(dir).admitted[0]!.what, other = admitted === a.what ? b : a;
  await waitFor("the other to count the admitted one's growth", () => other.lines.some(line => line.includes(`most for ${admitted} (12.8 GiB)`)));
  assert.equal(readLedger(dir).admitted.length, 1, "decided again under the lock, the other never starts into its memory");
  other.abort.abort(new Error("seen"));
  assert.equal(await other.outcome, "withdrawn");
  assert.equal(await (other === a ? b : a).outcome, "admitted");
});
