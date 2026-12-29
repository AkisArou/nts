import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { afterEviction, chooseVictim, evictableEntry, evictionDue, evictOne, EVICTED_DIR, EVICTIONS_MAX, EVICT_MARK_BYTES, EVICT_SETTLE_MS, EVICT_SUSTAIN_MS,
  LANDING_WAIT_MS, landingWait, newerWatcher, PRESSURE_FULL_MAX, takeEviction, watchEvictions, watchStart, type EvictionReading } from "./eviction.ts";
import { decideStart, LINE_RULE_VERSION, LOG_DIR, processIdentity, START_FLOOR_BYTES, STARTED_DIR, STARTED_VERSION, startedGrowth, startedProblem, writeStarted, YOUNG_MS,
  type AdmissionObservation, type StartedJob, type Waiter } from "./live-admission.ts";
import { durableRecord } from "./durable-record.ts";
import { testScratch } from "./test-scratch.ts";
import { ownMemory } from "./test-memory.ts";
import { hostObservations } from "./host-observations.ts";
import { waitFor } from "./test-wait.ts";
import { fileLockDeadline, lockFileSync } from "../differential/file-lock.ts";

const GiB = 2 ** 30;
const me = processIdentity(process.pid)!;
const job = (id: string, rank: StartedJob["rank"], since: number, evictable = true): StartedJob => ({ version: STARTED_VERSION, id, rank, what: id, key: "k", owner: me,
  measure: { cgroup: `/jobs/${id}` }, drain: true, peakBytes: GiB, toCome: null, since: new Date(since).toISOString(),
  ...(evictable ? { evictable: { scope: `nts-job-${id}.scope`, evictions: 0 } } : {}) });

test("an eviction is due once memory stays below the mark for EVICT_SUSTAIN_MS, or at once at the pressure bound below the start floor, and not while settling", () => {
  const low = EVICT_MARK_BYTES - 1;
  let watch = watchStart();
  const at = (now: number, availableBytes: number, memoryFullAvg10 = 0) => { const due = evictionDue(watch, { now, availableBytes, memoryFullAvg10 }); watch = due.watch; return due.why; };
  assert.equal(at(0, low), null, "a first low reading waits");
  assert.equal(at(EVICT_SUSTAIN_MS - 1, low), null);
  assert.match(at(EVICT_SUSTAIN_MS, low)!, /below the 3\.0 GiB mark for 3 s/);
  assert.equal(at(EVICT_SUSTAIN_MS + 1, EVICT_MARK_BYTES), null, "back at the mark ends the low");
  assert.equal(at(EVICT_SUSTAIN_MS + 2, low), null, "a new low counts from its own start");
  assert.match(at(EVICT_SUSTAIN_MS + 3, START_FLOOR_BYTES - 1, PRESSURE_FULL_MAX)!, /memory pressure .* below the 4\.0 GiB start floor/, "pressure at its bound below the floor is due at once");
  watch = { lowSince: null, landingSince: null, settledAt: 100_000 };
  assert.equal(at(99_999, 0, 50), null, "nothing is due while the last eviction settles");
  assert.notEqual(at(100_000, 0, 50), null);
});

test("a machine still short when the last eviction settles, EVICT_SETTLE_MS later, stops the next job at once; one that recovered meanwhile starts its sustain again", () => {
  const low = EVICT_MARK_BYTES - 1;
  assert.equal(EVICT_SETTLE_MS, 5_000);
  let watch = watchStart();
  const at = (now: number, availableBytes: number) => { const due = evictionDue(watch, { now, availableBytes, memoryFullAvg10: 0 }); watch = due.watch; return due.why; };
  at(0, low);
  assert.notEqual(at(EVICT_SUSTAIN_MS, low), null, "the first eviction");
  watch = afterEviction(watch, EVICT_SUSTAIN_MS);
  const settled = EVICT_SUSTAIN_MS + EVICT_SETTLE_MS;
  assert.equal(at(settled - 1, low), null, "settling");
  assert.match(at(settled, low)!, /below the 3\.0 GiB mark for 8 s/, "still short: the next one at once, with no new sustain");
  // Control: back above the mark while settling, a new low waits its own sustain.
  watch = afterEviction(watchStart(), 0);
  at(0, low);
  at(1_000, EVICT_MARK_BYTES);
  at(2_500, low);
  assert.equal(at(EVICT_SETTLE_MS, low), null, "2.5 s low after a recovery is not yet sustained...");
  assert.notEqual(at(2_500 + EVICT_SUSTAIN_MS, low), null, "...until its own EVICT_SUSTAIN_MS");
});

test("a landing's step first in line that the line holds for room LANDING_WAIT_MS is due, pressure or not; not behind another, when it would start, or for its own young growth", () => {
  const landing: Waiter = { id: "records", rank: "landing", arrived: 1, ...me, what: "records of gate run x" };
  const agent: Waiter = { id: "build", rank: "agent", arrived: 0, ...me, what: "an agent build" };
  const short: AdmissionObservation = { availableBytes: 3.5 * GiB, memoryFullAvg10: 0, growth: [] };
  assert.deepEqual(landingWait([agent, landing], short), { id: "records", what: "records of gate run x" }, "first in line, below its floor");
  // Controls: each wait eviction does not answer.
  assert.deepEqual(landingWait([agent, landing], { ...short, memoryFullAvg10: PRESSURE_FULL_MAX })?.id, "records", "pressure beside it changes nothing");
  assert.equal(landingWait([agent, landing], { ...short, availableBytes: START_FLOOR_BYTES }), null, "it would start");
  assert.equal(landingWait([agent], short), null, "no landing waits");
  // Control: 10 GiB available, held only by the landing's own young run's growth: the memory is there, and the wait ends within YOUNG_MS.
  const ownGrowth: AdmissionObservation = { availableBytes: 10 * GiB, memoryFullAvg10: 0,
    growth: [{ id: "run", what: "gate run of the landing", rank: "landing", bytes: 8 * GiB }] };
  assert.equal(decideStart(landing, [agent, landing], ownGrowth).start, false, "the line holds it for room");
  assert.equal(landingWait([agent, landing], ownGrowth), null, "but memory is not short now: nothing is evicted");
  const first: Waiter = { ...landing, id: "tests", arrived: 0 };
  assert.equal(landingWait([first, landing], short)?.id, "tests", "only the head's wait counts");
  let watch = watchStart();
  const at = (now: number, wait: EvictionReading["landingWait"], availableBytes = 3.5 * GiB) => {
    const due = evictionDue(watch, { now, availableBytes, memoryFullAvg10: 0, landingWait: wait }); watch = due.watch; return due.why; };
  const records = { id: "records", what: "records of gate run x" };
  assert.equal(at(0, records), null);
  assert.equal(at(LANDING_WAIT_MS - 1, records), null);
  assert.match(at(LANDING_WAIT_MS, records)!, /the landing's records of gate run x has waited 30 s for room, first in line, with 3\.5 GiB available/);
  // The wait keeps its start across an eviction: once it settles, the next job goes at once if the landing still waits.
  watch = afterEviction(watch, LANDING_WAIT_MS);
  assert.equal(at(LANDING_WAIT_MS + EVICT_SETTLE_MS - 1, records), null);
  assert.notEqual(at(LANDING_WAIT_MS + EVICT_SETTLE_MS, records), null);
  // Control: another step at the head, or a head that starts, counts from its own start.
  assert.equal(at(LANDING_WAIT_MS + EVICT_SETTLE_MS + 1, { id: "tooling", what: "tooling" }), null, "a new head waits its own 30 s");
  assert.equal(at(LANDING_WAIT_MS + EVICT_SETTLE_MS + 2, null), null);
  assert.equal(watch.landingSince, null);
});

test("a landing's wait evicts nothing when only landing jobs or measurements hold the memory; an agent's job beside them is stopped", t => {
  const dir = testScratch(t, "eviction-landing-wait");
  writeStarted(dir, job("landing-run", "landing", 1, false));
  writeStarted(dir, job("bench", "full-check", 2, false));
  const reading = { now: 0, availableBytes: 3.5 * GiB, memoryFullAvg10: 0 }, why = "the landing's records has waited 30 s for room";
  const killed: string[] = [];
  const kill = (scope: string) => { killed.push(scope); return null; };
  assert.equal(evictOne({ dir, why, reading, kill, report: () => {}, wallNow: () => 0 }), "none");
  assert.deepEqual(killed, [], "the landing's own run and a measurement under the CPU lock are never stopped");
  // Control: an agent's admit.ts job beside them is.
  writeStarted(dir, job("agent-build", "agent", 3));
  assert.equal((evictOne({ dir, why, reading, kill, report: () => {}, wallNow: () => 0 }) as StartedJob).id, "agent-build");
  assert.deepEqual(killed, ["nts-job-agent-build.scope"]);
});

test("the victim is the newest evictable job of the full check, then of agents; never a landing's, a culprit search's or an unmarked one", () => {
  const jobs = [job("agent-old", "agent", 1), job("agent-new", "agent", 3), job("bench", "full-check", 2, false), job("fc", "full-check", 1),
    job("landing", "landing", 9), job("culprit", "culprit-search", 9)];
  assert.equal(chooseVictim(jobs)?.id, "fc", "the full check's ordinary work first");
  assert.equal(chooseVictim(jobs.filter(j => j.id !== "fc"))?.id, "agent-new", "then the newest agent job");
  assert.equal(chooseVictim([job("landing", "landing", 9), job("culprit", "culprit-search", 9), job("bench", "full-check", 2, false)]), null);
});

test("the newest job is the one that started last, not the one that joined the line last", () => {
  const minute = 60_000;
  // The first to arrive waited 90 minutes and started a moment ago; the later arrival started at once, an hour ago.
  const waited = { ...job("waited", "agent", 90 * minute), place: { arrived: 0, pid: me.pid, id: "waited" } };
  const prompt = { ...job("prompt", "agent", 30 * minute), place: { arrived: 30 * minute, pid: me.pid, id: "prompt" } };
  assert.equal(chooseVictim([prompt, waited])?.id, "waited");
  // A stamp without milliseconds, from an older writer, orders by its time, not its text.
  assert.equal(chooseVictim([{ ...prompt, since: "1970-01-01T01:00:00Z" }, { ...waited, since: "1970-01-01T01:00:00.500Z" }])?.id, "waited");
});

test("an evictable entry names its job scope and eviction count, under a cgroup measure", () => {
  assert.equal(startedProblem(job("a", "agent", 1)), null);
  assert.match(startedProblem({ ...job("a", "agent", 1), evictable: { scope: "user@1000.service", evictions: 0 } })!, /^evictable/);
  assert.match(startedProblem({ ...job("a", "agent", 1), measure: { tree: 1 }, drain: undefined })!, /^evictable/);
});

test("one eviction marks and kills the chosen job's scope under the line's lock, and its run is evicted only if it ended by SIGKILL", t => {
  const dir = testScratch(t, "eviction-one");
  for (const entry of [job("older", "agent", 1), job("newer", "agent", 2)]) writeStarted(dir, entry);
  const killed: string[] = [], lines: string[] = [];
  const reading = { now: 0, availableBytes: 2 * GiB, memoryFullAvg10: 1 };
  const victim = evictOne({ dir, why: "test low", reading, kill: scope => { killed.push(scope); return null; }, report: line => lines.push(line), wallNow: () => 5_000 });
  assert.equal((victim as StartedJob).id, "newer");
  assert.deepEqual(killed, ["nts-job-newer.scope"], "killed by its scope's name");
  assert.ok(existsSync(join(dir, EVICTED_DIR, "newer.json")));
  const logged = readdirSync(join(dir, LOG_DIR)).flatMap(day => readFileSync(join(dir, LOG_DIR, day), "utf8").trim().split("\n").map(row => JSON.parse(row)));
  assert.deepEqual(logged.map(row => [row.kind, row.id, row.scope, row.why]), [["evicted", "newer", "nts-job-newer.scope", "test low"]]);
  assert.equal(takeEviction(dir, "newer", "SIGKILL"), true);
  assert.equal(existsSync(join(dir, EVICTED_DIR, "newer.json")), false, "the marker is taken");
  durableRecord(join(dir, EVICTED_DIR, "older.json"), { id: "older" });
  assert.equal(takeEviction(dir, "older", null), false, "a run that ended of itself as the marker came is not evicted");
  assert.equal(existsSync(join(dir, EVICTED_DIR, "older.json")), false);
  const failed = evictOne({ dir, why: "test low", reading, kill: () => "no such unit", report: line => lines.push(line), wallNow: () => 5_000 });
  assert.equal(failed, null, "a kill that failed evicts nothing");
  assert.equal(existsSync(join(dir, EVICTED_DIR, "newer.json")), false, "and leaves no marker");
});

test("an eviction kills the job's slice, with every unit its command started beside its scope; an older copy's entry, its scope", t => {
  // 12-29: jobs nts-1850-jD and jD2 ran gate steps in units of the job's slice beside its scope; only the
  // scope was killed, the slice never emptied, and admit.ts did not run them again.
  const dir = testScratch(t, "eviction-slice"), killed: string[] = [];
  const reading = { now: 0, availableBytes: 2 * GiB, memoryFullAvg10: 0 }, kill = (unit: string) => { killed.push(unit); return null; };
  const sliced: StartedJob = { ...job("sliced", "agent", 2), evictable: { scope: "nts-job-sliced.scope", slice: "nts-ragentjob-rsliced0.slice", evictions: 0 } };
  writeStarted(dir, sliced);
  assert.equal((evictOne({ dir, why: "test low", reading, kill, report: () => {}, wallNow: () => 5_000 }) as StartedJob).id, "sliced");
  assert.deepEqual(killed, ["nts-ragentjob-rsliced0.slice"], "the slice, whole");
  const logged = readdirSync(join(dir, LOG_DIR)).flatMap(day => readFileSync(join(dir, LOG_DIR, day), "utf8").trim().split("\n").map(row => JSON.parse(row)));
  assert.deepEqual(logged.filter(row => row.kind === "evicted").map(row => [row.scope, row.slice]), [["nts-job-sliced.scope", "nts-ragentjob-rsliced0.slice"]]);
  // Control: an entry an older admit.ts wrote names no slice, and is killed by its scope as before.
  writeStarted(dir, job("older", "agent", 3));
  evictOne({ dir, why: "test low", reading, kill, report: () => {}, wallNow: () => 5_000 });
  assert.deepEqual(killed, ["nts-ragentjob-rsliced0.slice", "nts-job-older.scope"]);
  assert.match(startedProblem({ ...sliced, evictable: { ...sliced.evictable!, slice: "user@1000.service" } })!, /^evictable/, "a slice that is no nts slice is refused");
});

test("a job evicted EVICTIONS_MAX times starts by the same rule as every job, holds nobody behind it, and is never named evictable again", () => {
  const slice = "nts-ragentjob-ra.slice";
  assert.deepEqual(evictableEntry("agent", false, 0, "nts-job-a.scope", slice), { evictable: { scope: "nts-job-a.scope", slice, evictions: 0 } });
  assert.deepEqual(evictableEntry("agent", false, EVICTIONS_MAX - 1, "nts-job-a.scope", slice), { evictable: { scope: "nts-job-a.scope", slice, evictions: EVICTIONS_MAX - 1 } });
  assert.deepEqual(evictableEntry("agent", false, EVICTIONS_MAX, "nts-job-a.scope", slice), {}, "evicted twice: not evicted again until it ends");
  assert.deepEqual(evictableEntry("full-check", true, 0, "nts-job-a.scope", slice), {}, "a measurement under the CPU lock is never evictable");
  for (const rank of ["landing", "culprit-search"] as const) assert.deepEqual(evictableEntry(rank, false, 0, "nts-job-a.scope", slice), {}, rank);
  // 12-29 08:14Z: a twice-evicted job with a 19.5 GiB forecast at the head, 10.8 GiB free, 13 jobs behind it.
  const waiter = (id: string, arrived: number): Waiter => ({ id, rank: "agent", arrived, ...me, what: id, rule: LINE_RULE_VERSION });
  const twice = waiter("1850 jB, evicted twice, forecast 19 GiB", 1), next = waiter("next", 2), line = [twice, next];
  const idle: AdmissionObservation = { availableBytes: 10 * GiB, memoryFullAvg10: 0, growth: [] };
  const head = decideStart(twice, line, idle);
  assert.deepEqual([head.start, head.floorBytes], [true, START_FLOOR_BYTES], "10 GiB available and nothing young: it starts at the start floor");
  // Once it has started it is no waiter: the next one starts if the room left after its young growth covers the floor.
  const started = (toCome: number): AdmissionObservation => ({ ...idle, growth: [{ id: twice.id, what: twice.what, rank: "agent", bytes: toCome }] });
  assert.equal(decideStart(next, [next], started(5 * GiB)).start, true, "5 GiB to come leaves 5 GiB of room: the next starts");
  const held = decideStart(next, [next], started(19 * GiB));
  assert.equal(held.start, false, "control: its 19 GiB still to come leaves no room");
  assert.match(held.reason!, /below the 4\.0 GiB start floor/);
  // Control: while it waits at the head (below the floor), the next waits behind it, as every waiter does.
  const short: AdmissionObservation = { ...idle, availableBytes: START_FLOOR_BYTES - 1 };
  assert.equal(decideStart(twice, line, short).start, false);
  assert.match(decideStart(next, line, short).reason!, /1 ahead of it/);
});
test("a gate run's own nested jobs are never evicted: only a top-level evictable job is, and with it everything in its scope", t => {
  const dir = testScratch(t, "eviction-nested");
  const run: StartedJob = { ...job("gate-run", "agent", 1, false), key: null, toCome: 4 * GiB, peakBytes: null };
  writeStarted(dir, run);
  // A gate step's own admit.ts job claims its growth inside the run; it is no entry of the register.
  durableRecord(join(dir, STARTED_DIR, `${run.id}.children`, "step-job.json"), { version: 1, owner: me, what: "cargo test of a gate step", key: "cargo-test",
    measure: { cgroup: "/jobs/gate-run/step" }, peakBytes: 8 * GiB });
  const kills: string[] = [], evict = () => evictOne({ dir, why: "test low", reading: { now: 0, availableBytes: GiB, memoryFullAvg10: 0 },
    kill: scope => { kills.push(scope); return null; }, report: () => {}, wallNow: () => 0 });
  assert.equal(evict(), "none", "a gate run and its nested job are not evictable");
  assert.deepEqual(kills, []);
  writeStarted(dir, job("agent-job", "agent", 2));
  assert.equal((evict() as StartedJob).id, "agent-job");
  assert.deepEqual(kills, ["nts-job-agent-job.scope"]);
});

test("a job of any rank, a landing's too, counts its growth only while younger than YOUNG_MS", t => {
  const dir = testScratch(t, "eviction-young");
  const at = Date.parse("2026-12-29T12:00:00Z");
  writeStarted(dir, { ...job("young", "agent", at - YOUNG_MS + 1), peakBytes: 5 * GiB });
  writeStarted(dir, { ...job("old", "agent", at - YOUNG_MS), peakBytes: 7 * GiB });
  writeStarted(dir, { ...job("landing-young", "landing", at - YOUNG_MS + 1, false), peakBytes: 3 * GiB });
  writeStarted(dir, { ...job("landing-old", "landing", at - YOUNG_MS, false), peakBytes: 9 * GiB });
  const growth = new Map(startedGrowth(dir, { cgroupCharge: () => 0, processCharge: () => 0, wallNow: () => at }, () => true).map(row => [row.id, row.bytes]));
  assert.deepEqual([growth.get("young"), growth.get("old"), growth.get("landing-young"), growth.get("landing-old")], [5 * GiB, 0, 3 * GiB, 0]);
});

test("an older copy leaves the eviction watch to a live copy of a newer rule, which takes it; a copy of the same rule leaves the holder be", async t => {
  const env = ownMemory(join(testScratch(t, "eviction-watch-rule"), "memory")), dir = env.NTS_MEMORY_LEDGER, host = hostObservations(env);
  const taken = () => { const lock = lockFileSync(join(dir, "watch.lock"), "the test's look at the watch", fileLockDeadline()); lock?.release(); return lock === null; };
  const said: string[] = [], older = LINE_RULE_VERSION - 1;
  const watchers = [watchEvictions(dir, host, line => said.push(line), undefined, older)];
  try {
    await waitFor("the older copy to take the watch", taken);
    // Control: a live copy of the same rule is no reason to leave.
    watchers.push(watchEvictions(dir, host, () => {}, undefined, older));
    assert.equal(newerWatcher(dir, older), null);
    watchers.push(watchEvictions(dir, host, () => {}, undefined, LINE_RULE_VERSION));
    assert.equal(newerWatcher(dir, older)?.rule, LINE_RULE_VERSION);
    await waitFor("the older copy to leave the watch", () => said.some(line => line.includes(`(rule ${older}) leaves the eviction watch to pid ${process.pid}'s (rule ${LINE_RULE_VERSION})`)));
    await waitFor("the newer copy to take it", taken);
  } finally { for (const watcher of watchers) watcher.stop(); }
  assert.equal(newerWatcher(dir, older), null, "a stopped copy is no longer among the watchers");
});

// 12-29: 29 evictions for pressure alone, with 3.8 to 13.5 GiB available,
// threw away 172 minutes of work; 07:51:42 to 07:56:12Z stopped eleven jobs.
test("pressure alone never evicts: at its bound with 10 GiB available the job is kept; the same pressure below the start floor evicts at once", () => {
  const reading = (availableBytes: number) => ({ now: 0, availableBytes, memoryFullAvg10: 2 * PRESSURE_FULL_MAX });
  assert.equal(evictionDue(watchStart(), reading(10 * GiB)).why, null, "10 GiB available: kept");
  assert.equal(evictionDue(watchStart(), reading(START_FLOOR_BYTES)).why, null, "at the floor: kept");
  assert.match(evictionDue(watchStart(), reading(START_FLOOR_BYTES - 1)).why!, /memory pressure \(full avg10 10%\)/, "the control: below the floor, at once");
  // After an eviction the reading sees the memory it freed: a stale average evicts nothing more.
  const settled = afterEviction(watchStart(), 0);
  assert.equal(evictionDue(settled, { ...reading(9 * GiB), now: EVICT_SETTLE_MS }).why, null);
});
