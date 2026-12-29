import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { chooseVictim, evictableEntry, evictionDue, evictOne, EVICTED_DIR, EVICTIONS_MAX, EVICT_MARK_BYTES, EVICT_SUSTAIN_MS, takeEviction, watchStart } from "./eviction.ts";
import { ADMISSION_RULE, decideStart, LOG_DIR, PRESSURE_FULL_MAX, processIdentity, START_FLOOR_BYTES, STARTED_DIR, STARTED_VERSION, startedGrowth, startedProblem, writeStarted, YOUNG_MS,
  type AdmissionObservation, type StartedJob, type Waiter } from "./live-admission.ts";
import { durableRecord } from "./durable-record.ts";
import { testScratch } from "./test-scratch.ts";

const GiB = 2 ** 30;
const me = processIdentity(process.pid)!;
const job = (id: string, rank: StartedJob["rank"], since: number, evictable = true): StartedJob => ({ version: STARTED_VERSION, id, rank, what: id, key: "k", owner: me,
  measure: { cgroup: `/jobs/${id}` }, drain: true, peakBytes: GiB, toCome: null, since: new Date(since).toISOString(),
  ...(evictable ? { evictable: { scope: `nts-job-${id}.scope`, evictions: 0 } } : {}) });

test("an eviction is due once memory stays below the mark for EVICT_SUSTAIN_MS, or at once at the pressure bound, and not while settling", () => {
  const low = EVICT_MARK_BYTES - 1;
  let watch = watchStart();
  const at = (now: number, availableBytes: number, memoryFullAvg10 = 0) => { const due = evictionDue(watch, { now, availableBytes, memoryFullAvg10 }); watch = due.watch; return due.why; };
  assert.equal(at(0, low), null, "a first low reading waits");
  assert.equal(at(EVICT_SUSTAIN_MS - 1, low), null);
  assert.match(at(EVICT_SUSTAIN_MS, low)!, /below the 3\.0 GiB mark for 3 s/);
  assert.equal(at(EVICT_SUSTAIN_MS + 1, EVICT_MARK_BYTES), null, "back at the mark ends the low");
  assert.equal(at(EVICT_SUSTAIN_MS + 2, low), null, "a new low counts from its own start");
  assert.match(at(EVICT_SUSTAIN_MS + 3, 20 * GiB, PRESSURE_FULL_MAX)!, /memory pressure/, "pressure at its bound is due at once");
  watch = { lowSince: null, settledAt: 100_000 };
  assert.equal(at(99_999, 0, 50), null, "nothing is due while the last eviction settles");
  assert.notEqual(at(100_000, 0, 50), null);
});

test("the victim is the newest evictable job of the full check, then of agents; never a landing's, a culprit search's or an unmarked one", () => {
  const jobs = [job("agent-old", "agent", 1), job("agent-new", "agent", 3), job("bench", "full-check", 2, false), job("fc", "full-check", 1),
    job("landing", "landing", 9), job("culprit", "culprit-search", 9)];
  assert.equal(chooseVictim(jobs)?.id, "fc", "the full check's ordinary work first");
  assert.equal(chooseVictim(jobs.filter(j => j.id !== "fc"))?.id, "agent-new", "then the newest agent job");
  assert.equal(chooseVictim([job("landing", "landing", 9), job("culprit", "culprit-search", 9), job("bench", "full-check", 2, false)]), null);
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

test("a job evicted EVICTIONS_MAX times starts only when its own forecast fits, and is never named evictable again", () => {
  assert.deepEqual(evictableEntry("agent", false, 0, "nts-job-a.scope"), { evictable: { scope: "nts-job-a.scope", evictions: 0 } });
  assert.deepEqual(evictableEntry("agent", false, EVICTIONS_MAX - 1, "nts-job-a.scope"), { evictable: { scope: "nts-job-a.scope", evictions: EVICTIONS_MAX - 1 } });
  assert.deepEqual(evictableEntry("agent", false, EVICTIONS_MAX, "nts-job-a.scope"), {}, "evicted twice: not evicted again until it ends");
  assert.deepEqual(evictableEntry("full-check", true, 0, "nts-job-a.scope"), {}, "a measurement under the CPU lock is never evictable");
  for (const rank of ["landing", "culprit-search"] as const) assert.deepEqual(evictableEntry(rank, false, 0, "nts-job-a.scope"), {}, rank);
  const observation: AdmissionObservation = { availableBytes: 20 * GiB, memoryFullAvg10: 0, landingChargeBytes: null, landingP90Bytes: 0,
    landingPeaks: { whole: 0, legacy: 0, wholeBytes: 0, legacyBytes: 0 }, landingProtectionBytes: 0,
    growth: [{ id: "a", what: "a", rank: "agent", bytes: 6 * GiB }] };
  const self = (fields: Partial<Waiter> = {}): Waiter => ({ id: "s", rank: "agent", arrived: 1, ...me, what: "s", ...fields });
  assert.equal(decideStart(self(), [], observation).start, true, "14 GiB of room is past the start floor");
  assert.equal(decideStart(self({ strict: { peakBytes: 14 * GiB } }), [], observation).start, true, "and holds a 14 GiB forecast");
  const big = decideStart(self({ strict: { peakBytes: 15 * GiB } }), [], observation);
  assert.equal(big.start, false);
  assert.match(big.reason!, /below its own 15\.0 GiB forecast/);
  assert.equal(decideStart(self({ strict: { peakBytes: null } }), [], { ...observation, availableBytes: 6 * GiB + START_FLOOR_BYTES }).start, true, "never measured: the start floor");
  // A forecast no room this machine offers can hold: alone, it starts at the start floor rather than hold its rank forever.
  const alone = { ...observation, growth: [{ id: "landing", what: "landing", rank: "landing" as const, bytes: 6 * GiB }, { id: "probe", what: "probe", rank: "culprit-search" as const, bytes: 0 }] };
  const huge = decideStart(self({ strict: { peakBytes: 40 * GiB } }), [], alone);
  assert.deepEqual([huge.start, huge.floorBytes], [true, START_FLOOR_BYTES], "no other agent's or full check's job runs");
  const beside = decideStart(self({ strict: { peakBytes: 40 * GiB } }), [], { ...alone, growth: [...alone.growth, { id: "old", what: "old", rank: "full-check", bytes: 0 }] });
  assert.deepEqual([beside.start, beside.floorBytes], [false, 40 * GiB], "an old full-check job, counting nothing, still runs beside it");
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

test("under the young rule a job counts its growth only while younger than YOUNG_MS; a landing's always", t => {
  const dir = testScratch(t, "eviction-young");
  const at = Date.parse("2026-12-29T12:00:00Z");
  writeStarted(dir, { ...job("young", "agent", at - YOUNG_MS + 1), peakBytes: 5 * GiB });
  writeStarted(dir, { ...job("old", "agent", at - YOUNG_MS), peakBytes: 7 * GiB });
  writeStarted(dir, { ...job("landing-old", "landing", at - 10 * YOUNG_MS, false), peakBytes: 9 * GiB });
  const growth = new Map(startedGrowth(dir, { cgroupCharge: () => 0, processCharge: () => 0, wallNow: () => at }, () => true).map(row => [row.id, row.bytes]));
  assert.equal(ADMISSION_RULE, "young");
  assert.deepEqual([growth.get("young"), growth.get("old"), growth.get("landing-old")], [5 * GiB, 0, 9 * GiB]);
});
