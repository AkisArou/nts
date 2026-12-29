// node --test tooling/full-check/schedule.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";
import { dueNightly, lastNightly, nextNightly, parseTimes, wideDecision, wideMemoryWaiter, WIDE_MIN_GAP_MS, NIGHTLY_IDLE_WAIT_MS, STEADY_CADENCE, SPRINT_CADENCE, coreGapWait, nightlyMayStart, type Schedule } from "./schedule.ts";

const schedule: Schedule = { nightly: "03:00", cadence: STEADY_CADENCE };
const at = (day: number, hour: number, minute = 0) => new Date(2026, 10, day, hour, minute);
const decision = (last: Parameters<typeof wideDecision>[0]['last'], now: Date, verified = "new", busy: string | null = null) =>
  wideDecision({ schedule, last, now, verified, busy, since: last?.at ?? now.toISOString() });

test("changed verified starts at the four-hour boundary without a clock slot", () => {
  assert.equal(WIDE_MIN_GAP_MS, 4 * 3_600_000);
  const last = { commit: "old", at: at(6, 9, 17).toISOString(),ended_at:at(6,9,40).toISOString(),verdict:'green' as const };
  assert.match(decision(last, at(6, 13, 16)).waiting!, /minimum wide gap/);
  assert.deepEqual(decision(last, at(6, 13, 17)), { due: "advanced", waiting: null });
  assert.deepEqual(decision(last, at(6, 14), "old"), { due: null, waiting: null });
  assert.deepEqual(wideDecision({ schedule, now: at(6, 14), verified: null, busy: null, since: at(6, 14).toISOString() }), { due: null, waiting: "nothing is verified yet" });
});

test("landings and higher-priority waiters defer a start without consuming it", () => {
  const last = { commit: "old", at: at(6, 8).toISOString() }, now = at(6, 12, 7);
  for (const busy of ["landing queued", "landing running", "agent job waits in the machine's line"]) {
    assert.deepEqual(decision(last, now, "newest", busy), { due: "advanced", waiting: busy });
  }
  assert.deepEqual(decision(last, now, "newest"), { due: "advanced", waiting: null });
  assert.equal(wideMemoryWaiter([{ rank: "full-check", what: "peer" }]), null, "the full check's own work in the line defers nothing");
  for (const rank of ["landing", "agent"] as const) {
    assert.equal(wideMemoryWaiter([{ rank, what: "proof" }]), `${rank} job waits in the machine's line: proof`);
  }
});

test("nightly crosses the gap and repeats an unchanged commit, still waiting for idleness", () => {
  const last = { commit: "same", at: at(6, 2, 59).toISOString() };
  assert.deepEqual(decision(last, at(6, 3), "same"), { due: "nightly", waiting: null });
  assert.deepEqual(decision(last, at(6, 3), "same", "landing queued"), { due: "nightly", waiting: "landing queued" });
  const restarted = { commit: "same", at: at(6, 3).toISOString(),ended_at:at(6,3,20).toISOString(),verdict:'green' as const };
  assert.deepEqual(decision(restarted, at(6, 4), "same"), { due: null, waiting: null });
  assert.deepEqual(decision(restarted, at(7, 3), "same"), { due: "nightly", waiting: null });
  assert.deepEqual(decision(undefined, at(6, 12)), { due: "advanced", waiting: null });
});

test("nightly waits at most two hours for idle; daytime never bypasses a waiter", () => {
  assert.equal(NIGHTLY_IDLE_WAIT_MS, 2 * 3_600_000);
  const last = { commit: "same", at: at(5, 22).toISOString() };
  for (const busy of ["landing queued", "landing running", "agent job waits in the machine's line"]) {
    assert.deepEqual(decision(last, at(6, 4, 59), "same", busy), { due: "nightly", waiting: busy });
    assert.deepEqual(decision(last, at(6, 5), "same", busy), { due: "nightly", waiting: null });
    assert.deepEqual(decision({ commit: "old", at: at(6, 5).toISOString() }, at(6, 22), "new", busy), { due: "advanced", waiting: busy });
  }
});

test("an initial wide deferral keeps its scheduling origin across restart and reaches the nightly deadline", () => {
  const since = at(5, 12).toISOString(), busy = "agent memory request waits";
  assert.deepEqual(wideDecision({ schedule, since, now: at(5, 22), verified: "new", busy }), { due: "advanced", waiting: busy });
  assert.deepEqual(wideDecision({ schedule, since, now: at(6, 5), verified: "new", busy }), { due: "nightly", waiting: null });
});

test("missed nights coalesce into one attempt and completion answers it on restart", () => {
  const last = { commit: "same", at: at(3, 3).toISOString() }, now = at(6, 12);
  assert.deepEqual(decision(last, now, "same"), { due: "nightly", waiting: null });
  assert.deepEqual(decision({ commit: "same", at: now.toISOString(),ended_at:now.toISOString(),verdict:'green' }, now, "same"), { due: null, waiting: null });
});

test('a same-verified green or red run straddling the nightly slot answers the night by its end',()=>{
  const now=at(6,3,29),start=at(6,2,48).toISOString();
  for(const verdict of ['green','red'] as const){
    const last={commit:'same',at:start,ended_at:now.toISOString(),verdict};
    assert.deepEqual(decision(last,now,'same'),{due:null,waiting:null},verdict);
    assert.deepEqual(decision({...last,ended_at:at(6,3).toISOString()},now,'same'),{due:null,waiting:null},'exact slot');
    assert.deepEqual(dueNightly(schedule,at(5,3),now),at(6,3),'benchmark eligibility remains independent');
    assert.equal(last.at,start,'completion does not replace the gap origin');
  }
});

test('held straddling or incomplete end evidence leaves one nightly rerun due',()=>{
  const now=at(6,3,29),last={commit:'same',at:at(6,2,48).toISOString(),ended_at:now.toISOString(),verdict:'green' as const};
  for(const incomplete of [
    {...last,verdict:'held' as const},{...last,verdict:undefined},{...last,ended_at:undefined},
    {...last,ended_at:'invalid'},{...last,ended_at:at(6,2,47).toISOString()},{...last,ended_at:at(6,3,30).toISOString()},
  ])assert.deepEqual(decision(incomplete,now,'same'),{due:'nightly',waiting:null});
  const rerun={...last,at:at(6,3,5).toISOString(),verdict:'held' as const};
  assert.deepEqual(decision(rerun,now,'same'),{due:null,waiting:null},'a held post-slot rerun answers the night');
});

test('a post-slot start answers the night for held and legacy records without valid end facts',()=>{
  const now=at(6,3,29),last={commit:'same',at:at(6,3,5).toISOString()};
  for(const record of [last,{...last,verdict:'held' as const},{...last,ended_at:'invalid',verdict:'green' as const}])
    assert.deepEqual(decision(record,now,'same'),{due:null,waiting:null});
  assert.deepEqual(decision({...last,at:at(6,2,48).toISOString()},now,'same'),{due:'nightly',waiting:null},'legacy records use their start alone');
});

test('a moved verified retains the start-based minimum gap and nightly eligibility',()=>{
  const now=at(6,3,29),last={commit:'old',at:at(6,3,5).toISOString(),ended_at:now.toISOString(),verdict:'green' as const};
  assert.match(decision(last,at(6,7,4),'new').waiting!,/minimum wide gap/);
  assert.deepEqual(decision(last,at(6,7,5),'new'),{due:'advanced',waiting:null});
  assert.deepEqual(decision({...last,at:at(6,2,48).toISOString()},now,'new'),{due:'nightly',waiting:null},'the existing nightly path still runs moved verified');
});

test("the benchmarks answer the nightly slot once, independently of daytime wide runs", () => {
  assert.deepEqual(lastNightly(schedule, at(6, 2, 59)), at(5, 3));
  assert.deepEqual(lastNightly(schedule, at(6, 3)), at(6, 3));
  assert.deepEqual(nextNightly(schedule, at(30, 3)), new Date(2026, 11, 1, 3), "into the next month");
  assert.deepEqual(dueNightly(schedule, at(6, 2), at(6, 10, 30)), at(6, 3));
  assert.equal(dueNightly(schedule, at(6, 3, 5), at(6, 23)), null, "answered tonight");
  assert.deepEqual(dueNightly(schedule, at(4, 3, 5), at(6, 12)), at(6, 3), "away two nights: one night, the latest");
});

test("times of day are checked, sorted and deduplicated", () => {
  assert.deepEqual(parseTimes("22:00, 10:00,10:00"), ["10:00", "22:00"]);
  assert.throws(() => parseTimes("9:00"), /not a time of day/);
  assert.throws(() => parseTimes("24:00"), /not a time of day/);
});


test('a hard wide exclusion survives the nightly deadline without consuming a start',()=>{
  const waiting='benchmark measurement: owned benchmark';
  const options={schedule:{nightly:'03:00'},verified:'same',last:{commit:'same',at:'2026-11-05T12:00:00Z'},since:'2026-11-05T12:00:00Z',now:new Date('2026-11-06T12:00:00Z'),busy:'ordinary queue',hardBusy:waiting};
  assert.deepEqual(wideDecision(options),{due:'nightly',waiting});
  assert.deepEqual(wideDecision({...options,hardBusy:null}),{due:'nightly',waiting:null});
  assert.equal(options.last.at,'2026-11-05T12:00:00Z');
});

test("the core cadence spaces core starts and opens the nightly lead window", () => {
  const sprint: Schedule = { nightly: "03:00", cadence: SPRINT_CADENCE };
  assert.equal(coreGapWait(schedule, at(6, 9), at(6, 10)), null, "the steady cadence never waits");
  assert.equal(coreGapWait(sprint, undefined, at(6, 10)), null);
  assert.deepEqual(coreGapWait(sprint, at(6, 9), at(6, 12)), at(6, 15));
  assert.equal(coreGapWait(sprint, at(6, 9), at(6, 15)), null);
  // Started before the window two hours before the slot: the window frees it.
  assert.deepEqual(coreGapWait(sprint, at(6, 22), at(7, 0, 30)), at(7, 1));
  assert.equal(coreGapWait(sprint, at(6, 22), at(7, 1, 30)), null);
  // Started inside the window: the window has served, and the gap holds.
  assert.deepEqual(coreGapWait(sprint, at(7, 1, 30), at(7, 2)), at(7, 7, 30));
});

test("the sprint starts a nightly benchmark within three hours of its slot, the steady cadence at any hour", () => {
  const sprint: Schedule = { nightly: "03:00", cadence: SPRINT_CADENCE };
  for (const [now, may] of [[at(7, 2, 59), false], [at(7, 3), true], [at(7, 5, 59), true], [at(7, 6), false], [at(7, 14), false]] as const) {
    assert.equal(nightlyMayStart(sprint, now), may, now.toISOString());
    assert.equal(nightlyMayStart(schedule, now), true);
  }
  assert.equal(SPRINT_CADENCE.wideOff, true);
  assert.deepEqual(Object.keys(STEADY_CADENCE), ["coreMinGapMs", "staleVerifiedMs"], "ending the sprint ends both");
});
