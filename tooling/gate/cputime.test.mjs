// How compile-time.mjs reads perf, on outputs captured from this box.
//
//   node --test tooling/gate/cputime.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { PERF_ARGS, countedLaunch, counterProblem, cpuOf, parsePerf, joinCountedMeasurement, parseUserEvents, readCountedMeasurement } from "./cputime.mjs";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { testScratch } from "./test-scratch.ts";

// `nts hir --prepared runtime/node/events`, twice, each counted by two perfs
// attached to the same process: one with PERF_ARGS (raw), one as the first
// version of this file ran it (scaled). 2026-10-07, a quiet box.
const RUN1_RAW = `# started on Wed Oct  7 12:58:18 2026

437435671,,cpu_atom/instructions/u,58433178,0.00,,
281214548494,,cpu_core/instructions/u,18815227346,99.00,,
`;
const RUN1_SCALED = `# started on Wed Oct  7 12:58:18 2026

141289805520,,cpu_atom/instructions/u,58433178,0.00,,
282087897482,,cpu_core/instructions/u,18815227346,99.00,,
`;
const RUN6_RAW = `# started on Wed Oct  7 13:00:01 2026

193545757,,cpu_atom/instructions/u,42558845,0.00,,
281466913576,,cpu_core/instructions/u,17719993461,99.00,,
`;
// A process pinned to the fast cores: the slow kind never ran.
const NOT_COUNTED = `<not counted>,,cpu_atom/instructions/u,0,0.00,,
49614068601,,cpu_core/instructions/u,3141914869,100.00,,
`;

test("the raw count is the sum of the core kinds' counts", () => {
  assert.equal(parsePerf(RUN1_RAW), 437435671 + 281214548494);
  assert.equal(parsePerf(RUN6_RAW), 193545757 + 281466913576);
  // Two runs of the same work agree to within 0.01%.
  assert.ok(Math.abs(parsePerf(RUN1_RAW) / parsePerf(RUN6_RAW) - 1) < 1e-4);
});

test("a kind the process never ran on adds nothing", () => {
  assert.equal(parsePerf(NOT_COUNTED), 49614068601);
});

test("no count line is no count", () => {
  assert.equal(parsePerf(""), null);
  assert.equal(parsePerf("<not supported>,,instructions:u,0,100.00,,\n"), null);
});

test("counts are taken raw: the scaled ones cannot be undone", () => {
  assert.ok(PERF_ARGS.includes("--no-scale"));
  assert.ok(!PERF_ARGS.includes("--no-inherit"));
  assert.ok(PERF_ARGS.includes("--no-big-num"));
  // What the first version did with the scaled output of run 1: undo each
  // line's scaling by its printed share, and add a line whose share printed as
  // 0.00 whole. The slow kind ran under half a percent of the run, so its
  // line was the whole run's work extrapolated, and the module read 1.49x.
  const undo = (text) => text.split("\n").map((l) => l.split(",")).filter((f) => /instructions/.test(f[2] ?? ""))
    .reduce((s, f) => s + (Number(f[4]) > 0 ? (Number(f[0]) * Number(f[4])) / 100 : Number(f[0])), 0);
  assert.ok(undo(RUN1_SCALED) / parsePerf(RUN1_RAW) > 1.4);
});

const RECEIPT_ID = "cbdff758-1f24-4186-983d-8fe52c28c611";
/** @param {string} id */
const perfHeader = id => ` Performance counter stats for '/run/phase-child --counted ${id} /run/count.wait4-${id}.json -- sh':\n\n`;
// Instructions and footers from #1448's delayed and normal perf traces. The
// wait4 receipt is a separate observation of the workload.
const DELAYED = perfHeader(RECEIPT_ID) + `23207576 cpu_atom/instructions/u (10.93%)
217936408 cpu_core/instructions/u (89.07%)
0.000000000 seconds user
0.000000000 seconds sys
`;
const NORMAL = perfHeader(RECEIPT_ID) + `241143705 cpu_atom/instructions/u
<not counted> cpu_core/instructions/u (0.00%)
0.028208000 seconds user
0.002916000 seconds sys
`;
const WAITED = {version: 1, cpu_measure: "wait4-rusage-v1", receipt: RECEIPT_ID,
  pid: 3057457, waited_pid: 3057457, wall_s: 0.036873807,
  user_s: 0.028208, sys_s: 0.002916, exit: 0, signal: 0, exec_errno: 0};

test("the preflight's joined row uses wait4 even when perf loses its CPU footer", () => {
  for (const [raw, instructions] of [[DELAYED, 241143984], [NORMAL, 241143705]]) {
    const row = joinCountedMeasurement(String(raw), WAITED, RECEIPT_ID, 0);
    assert.equal(row.instructions, instructions);
    assert.equal(row.cpu_s, WAITED.user_s + WAITED.sys_s);
    assert.equal(counterProblem(row), null);
  }
});

test("a measured zero passes while a missing or mismatched wait stays unmeasured", () => {
  const zero = joinCountedMeasurement(NORMAL, { ...WAITED, user_s: 0, sys_s: 0 }, RECEIPT_ID, 0);
  assert.equal(zero.cpu_s, 0);
  assert.equal(counterProblem(zero), null);
  assert.match(counterProblem(joinCountedMeasurement(NORMAL, undefined, RECEIPT_ID, 0)) ?? "", /no waited-command CPU measurement/);
  for (const receipt of [{ ...WAITED, pid: WAITED.pid + 1 }, { ...WAITED, receipt: "previous-launch" }]) {
    assert.match(counterProblem(joinCountedMeasurement(NORMAL, receipt, RECEIPT_ID, 0)) ?? "", /receipt identity mismatch/);
  }
  for (const receipt of [{ ...WAITED, exit: 42 }, { ...WAITED, exit: -1, signal: 15 }]) {
    assert.match(counterProblem(joinCountedMeasurement(DELAYED, receipt, RECEIPT_ID, 0)) ?? "", /receipt status mismatch/);
  }
  const failedExec = { ...WAITED, pid: 0, waited_pid: 0, exit: -1, exec_errno: 2 };
  assert.match(counterProblem(joinCountedMeasurement(DELAYED, failedExec, RECEIPT_ID, 0)) ?? "", /failed to exec/);
});

test("retained calibration rejects counter bytes from a different launch", t => {
  const counter = join(testScratch(t, "count-receipt"), "count.perf");
  const usage = `${counter}.wait4-${RECEIPT_ID}.json`;
  writeFileSync(counter, DELAYED);
  assert.match(counterProblem(readCountedMeasurement(counter, usage, 0)) ?? "", /no waited-command CPU measurement/);
  writeFileSync(usage, JSON.stringify(WAITED));
  assert.deepEqual(readCountedMeasurement(counter, usage, 0), joinCountedMeasurement(DELAYED, WAITED, RECEIPT_ID, 0));
  assert.throws(() => readCountedMeasurement(counter, `${counter}.wrong.json`, 0), /does not belong/);

  const secondId = "839ea66d-8dd1-4de5-8e21-42c246d39923";
  const secondUsage = `${counter}.wait4-${secondId}.json`;
  const secondRaw = perfHeader(secondId) + "58345785 instructions:u\n";
  writeFileSync(secondUsage, JSON.stringify({ ...WAITED, receipt: secondId }));
  writeFileSync(counter, secondRaw);
  assert.equal(counterProblem(readCountedMeasurement(counter, secondUsage, 0)), null);
  for (const raw of [secondRaw, "58345785 instructions:u\n", DELAYED + secondRaw]) {
    writeFileSync(counter, raw);
    assert.match(counterProblem(readCountedMeasurement(counter, usage, 0)) ?? "", /perf counter launch identity mismatch/);
  }
});

test("extra user counters keep inheritance and pin before counting starts", () => {
  const legacy = countedLaunch("nts",["hir"]);
  assert.equal(legacy.command,"timeout");
  assert.deepEqual(legacy.args.slice(-PERF_ARGS.length),PERF_ARGS);
  const extra = countedLaunch("nts",["hir"],{cpu:4,events:["cycles","branch-misses"]});
  assert.equal(extra.command,"taskset"); assert.deepEqual(extra.args.slice(0,3),["-c","4","timeout"]);
  assert.ok(extra.args.includes("instructions:u,cycles:u,branch-misses:u"));
  assert.ok(!extra.args.includes("--no-inherit")); assert.ok(extra.args.includes("--no-scale"));
  assert.throws(()=>countedLaunch("nts",[],{events:["cycles"]}));
  assert.throws(()=>countedLaunch("nts",[],{cpu:4,events:["instructions"]}));
});

test("pinned metrics reject empty, duplicate, unsupported and multiplexed values", () => {
  const text = "123,,cpu_core/instructions/u,999,100.00,,\n<not counted>,,cpu_atom/instructions/u,0,0.00,,\n456,,cpu_core/cycles/u,999,100.00,,\n0,,cpu_core/branch-misses/u,999,100.00,,\n";
  const parsed = parseUserEvents(text,["instructions","cycles","branch-misses"]);
  assert.equal(parsed.instructions.value,123); assert.equal(parsed.cycles.value,456); assert.equal(parsed["branch-misses"].value,0);
  assert.deepEqual(parsed.instructions.inactive,["cpu_atom/instructions/u"]);
  for (const bad of [text.replace("123,,",",,"),text.replace("456,,","<not supported>,,"),text.replaceAll("100.00","98.00"),text+"456,,cpu_core/cycles/u,999,100.00,,\n"])
    assert.throws(()=>parseUserEvents(bad,["instructions","cycles"]));
  assert.throws(()=>parseUserEvents(text.replace("<not counted>","12"),["instructions"]));
  assert.throws(()=>parseUserEvents("<not counted>,,cpu_atom/cycles/u,0,0.00,,",["cycles"]));
});

test("human extra events retain implicit full running time", () => {
  const raw = ` <not counted> cpu_atom/instructions/u (0.00%)
 50914920 cpu_core/instructions/u
 <not counted> cpu_atom/cycles/u (0.00%)
 74890938 cpu_core/cycles/u
 0.014955945 seconds time elapsed
 0.014926000 seconds user
 0.000000000 seconds sys
 `;
  const events = parseUserEvents(raw,["instructions","cycles"]);
  assert.equal(events.cycles.value,74890938); assert.equal(events.cycles.running_percent,100);
  assert.throws(()=>parseUserEvents(raw.replace("74890938 cpu_core/cycles/u","74890938 cpu_core/cycles/u (98.00%)"),["cycles"]));
  for(const suffix of ["(n/a%)","(98.00%) trailing","(99.00%"])
    assert.throws(()=>parseUserEvents(raw.replace("74890938 cpu_core/cycles/u","74890938 cpu_core/cycles/u "+suffix),["cycles"]));
  assert.equal(parseUserEvents("7 cpu_core/branch-misses/u # 0.12% of all branches",["branch-misses"])["branch-misses"].running_percent,100);
});

test("a CPU sample is its process's own user plus system time, or null when the record cannot say", () => {
  /** @param {number} utime @param {number} stime */
  const record = (utime, stime) => {
    const fields = Array(52).fill("0"); fields[0] = "R"; fields[11] = String(utime); fields[12] = String(stime); fields[13] = "1000"; fields[19] = "9";
    return `41 (a name with ) in it) ${fields.join(" ")}`;
  };
  const one = cpuOf(41, () => record(5, 10)), two = cpuOf(41, () => record(10, 20));
  assert.ok(one !== null && one > 0); assert.equal(two, 2 * one, "reaped children's time is not the process's own");
  assert.ok((cpuOf(process.pid) ?? -1) >= 0);
  assert.equal(cpuOf(2 ** 22 + 1), null, "a gone process");
  // A short read during exit is no sample, never NaN.
  assert.equal(cpuOf(41, () => "41 (exiting) R"), null);
  assert.equal(cpuOf(41, () => { throw Object.assign(new Error("denied"), { code: "EACCES" }); }), null);
});
