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
import { test } from "node:test";
import {
  admitLive, decideStart, enterLine, landingHeadroom, landingP90, landingPeaks, readLine, recordRunPeak, START_FLOOR_BYTES, PRESSURE_FULL_MAX,
  TRIAL_LOG_DIR, SETTLE_MS, TrialFollow, type AdmissionObservation, type Waiter,
} from "./live-admission.ts";
import { keepRankSlices, parseShown, rankSliceProperties, RANK_SLICES_KEPT_MS, sliceChanges } from "./rank-slices.ts";
import { mkdirSync } from "node:fs";
import type { HostObservations } from "./host-observations.ts";
import { alive, processIdentity, reserve } from "./memory-ledger.ts";
import { killCause } from "./scopes/step-scope.ts";
import { hostObservations } from "./host-observations.ts";
import { ownMemory } from "./test-memory.ts";
import { testScratch } from "./test-scratch.ts";
import { waitFor } from "./test-wait.ts";
import { RANK_SLICE, RANK_SLICES } from "./ranks.ts";

const GiB = 2 ** 30;
const me = processIdentity(process.pid)!;
const waiter = (id: string, rank: Waiter["rank"], arrived: number, fields: Partial<Waiter> = {}): Waiter => ({ id, rank, arrived, ...me, what: id, ...fields });
const machine = (fields: Partial<AdmissionObservation> = {}): AdmissionObservation =>
  ({ availableBytes: 16 * GiB, memoryFullAvg10: 0, landingChargeBytes: null, landingP90Bytes: 10 * GiB, ...fields });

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
  const admitted = admitLive({ rank: "agent", what: "an agent's build", dir, host, self: me, alive, askedBytes: 6 * GiB, everyMs: 5, report: line => lines.push(line),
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
  const waiting = admitLive({ rank: "agent", what: "a job", dir, host, self: me, alive, everyMs: 5, signal: abort.signal, report: () => {},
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
  const peak = (bytes: number, rank = "landing") => JSON.stringify({ version: 1, kind: "run-peak", rank, what: "run", peak_bytes: bytes, at: "x" });
  writeFileSync(join(log, "2026-11-20.jsonl"), [peak(5 * GiB), peak(6 * GiB)].join("\n") + "\n");
  writeFileSync(join(log, "2026-11-26.jsonl"), JSON.stringify({ version: 1, kind: "start", id: "a" }) + "\n");
  writeFileSync(join(log, "2026-11-27.jsonl"), peak(9 * GiB, "agent") + "\n");
  assert.deepEqual(landingPeaks(dir), [5 * GiB, 6 * GiB], "two days with no landing keep the older peaks");
  writeFileSync(join(log, "2026-11-28.jsonl"), Array.from({ length: 25 }, (_, i) => peak((i + 1) * GiB)).join("\n") + "\n");
  assert.deepEqual(landingPeaks(dir), Array.from({ length: 20 }, (_, i) => (i + 6) * GiB), "only the newest twenty");
});

test("the landing's run peaks in the trial log size its headroom; other ranks' do not", t => {
  const dir = testScratch(t, "live-admission-peaks");
  recordRunPeak(dir, "landing", "landing run", 9 * GiB, () => {});
  recordRunPeak(dir, "agent", "agent run", 20 * GiB, () => {});
  recordRunPeak(dir, "landing", "landing run", 7 * GiB, () => {});
  assert.deepEqual(landingPeaks(dir), [9 * GiB, 7 * GiB]);
  assert.equal(landingP90(landingPeaks(dir)), 9 * GiB);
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
  assert.deepEqual(log.map(record => record.kind), ["start", "counterfactual"]);
  assert.equal(log[0].id, reservation.id, "a start's id is the entry it admits, which its follow names");
  assert.equal(log[1].ledger, "would wait");
  assert.equal(log[1].request.bytes, 12 * GiB);
  assert.equal(log[1].request.fits, false, "the ledger's own reading: it could not fit even were every admitted job to end");
  assert.equal(log[1].machine.available_bytes, 6 * GiB);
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

test("the rank slices: weights by rank, the landing and nts.slice protected to the p90, lower ranks reclaimed above the rest", () => {
  const wanted = rankSliceProperties(10 * GiB + 1, 32 * GiB);
  const p90 = String(10 * GiB + 2 ** 20);
  assert.deepEqual(wanted[RANK_SLICE], { MemoryLow: p90, MemoryHigh: "infinity" });
  assert.deepEqual(wanted[RANK_SLICES.landing], { CPUWeight: "1000", MemoryLow: p90, MemoryHigh: "infinity" });
  assert.deepEqual(wanted[RANK_SLICES.agent], { CPUWeight: "100", MemoryLow: "0", MemoryHigh: String(18 * GiB) }, "MemTotal - p90 - floor, rounded up to the MiB");
  assert.equal(wanted[RANK_SLICES["full-check"]]!.CPUWeight, "10");
  assert.equal(rankSliceProperties(30 * GiB, 32 * GiB)[RANK_SLICES.agent]!.MemoryHigh, String(START_FLOOR_BYTES), "never below the start floor");
  const shown = parseShown(`Id=nts.slice\nCPUWeight=[not set]\nMemoryLow=0\nMemoryHigh=infinity\n\nId=${RANK_SLICES.landing}\nCPUWeight=1000\nMemoryLow=${p90}\nMemoryHigh=infinity\n`, Object.keys(wanted));
  const changes = sliceChanges(wanted, shown);
  assert.deepEqual(changes.get(RANK_SLICE), [`MemoryLow=${p90}`]);
  assert.equal(changes.has(RANK_SLICES.landing), false, "a slice that already carries its properties is not written");
  assert.deepEqual(changes.get(RANK_SLICES.agent), ["CPUWeight=100", "MemoryLow=0", `MemoryHigh=${18 * GiB}`], "a slice the manager does not show yet");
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

test("a process trusts the rank slices it set for the same p90 and machine, and reads them again after ten minutes or a change", () => {
  const calls: number[] = [];
  const ensure = (p90: number) => { calls.push(p90); return []; };
  assert.deepEqual(keepRankSlices(7 * GiB, 32 * GiB, 0, ensure), []);
  assert.equal(keepRankSlices(7 * GiB, 32 * GiB, RANK_SLICES_KEPT_MS - 1, ensure), null);
  assert.deepEqual(keepRankSlices(8 * GiB, 32 * GiB, RANK_SLICES_KEPT_MS - 1, ensure), [], "a new p90");
  assert.deepEqual(keepRankSlices(8 * GiB, 32 * GiB, 2 * RANK_SLICES_KEPT_MS, ensure), [], "ten minutes on");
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
