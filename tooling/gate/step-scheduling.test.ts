import {fixedMembersUnitCommand} from './test-cgroup-members.ts';
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {STEP_CPU_MEASURE,GNU_CPU_MEASURE} from './step-time.ts';
import {fixtureEnvironment} from "./test-environment.ts";
import assert from "node:assert/strict";
import {copyModuleClosure} from "./module-closure-fixture.ts";
import {oracleWorkspaceFixture} from "../differential/oracle-workspace-fixture.ts";
import {mock, test} from "node:test";
import fs from "node:fs";
import childProcess from "node:child_process";
import {syncBuiltinESMExports} from "node:module";
import {fileLockDeadline, lockFileSync} from "../differential/file-lock.ts";
import {readProcessStat, unreadableIsAbsent} from "../differential/process-stat/main.ts";
import {existsSync,mkdirSync,readdirSync,readFileSync,statSync,symlinkSync,writeFileSync,rmSync} from "node:fs";
import {join, dirname} from "node:path";

import {fileURLToPath, pathToFileURL} from "node:url";
import {gateEnvironment} from './canonical-environment.ts';
import {hostEnvironment} from './host-environment.ts';
import {removable} from "./run-temporary.ts";
import {ownedSliceTeardown,registerOwnedTeardown} from "./owned-slice-teardown-fixture.ts";
import {spawnTest} from "./test-wait.ts";
import {spawnTestUnit} from "./test-unit.ts";
import {createHash, randomUUID} from "node:crypto";
import {startFixtureSlice} from "./tooling-slice-fixture.ts";
import {admissionPeaks,COST_HISTORY_NAME,COST_HISTORY_VERSION,HISTORIES_DIR,LEGACY_HISTORIES_DIR,historyFile as schedulingHistoryFile, inheritedStepWork, jobPeak, KEPT_PEAKS, machinePeaks, measuredPeak, orderStepStarts, readCostHistory, readPreviousStepCpu, registerLock, stepCpu,
  nextPeakSample, runawayBound, shareHistory, sharedHistories, snapshotCostHistory, stepForecast, stepPeak, rustTestAdmissionPeak, rustTestChargePad, rustTestForecast, tokenPeakObservation, unmeasuredLimit, usableWidth, writeCostHistory, type RustTestCharge} from "./step-scheduling.ts";
import {admitJob, keyForecast, keyPeak, recordJobPeak, startedEntry} from "./job-admission.ts";
import {hostObservations} from "./host-observations.ts";
import {spawn} from "node:child_process";
import {testScratch, newTestScratch} from "./test-scratch.ts";
import {ownMemory, type OwnMemory} from "./test-memory.ts";
import {oomRank,OOM_SCORE} from "./ranks.ts";
import {LINE_DIR, lineDir, lineView, LOG_DIR, type LogRecord, type StartedJob, type Waiter} from "./live-admission.ts";

// Scheduling vectors are fixture-owned CPU observations of the current measure.
const fixtureBaseline=(text:string)=>text.split('\n').map(line=>line&&!line.startsWith('#')&&line.split('\t').length===4?line+'\t'+STEP_CPU_MEASURE:line).join('\n');

test("equal and missing estimates have a deterministic name tie-break", () => {
  const names = ["typescript-c", "tests", "blockers", "integrity"];
  const expected = ["blockers", "integrity", "tests", "typescript-c"];
  for (const input of [names, [...names].reverse()]) {
    assert.deepEqual(orderStepStarts(input, () => 60), expected);
    assert.deepEqual(orderStepStarts(input, () => NaN), expected);
  }
  assert.deepEqual(orderStepStarts(names, name => ({ "typescript-c": 1000, tests: 900 } as Record<string, number>)[name] ?? 100),
    ["typescript-c", "tests", "blockers", "integrity"]);
});

test("the steps a fail-fast run starts first come ahead of longer ones, longest first among themselves", () => {
  const seconds = (name: string) => ({ tests: 3000, tooling: 1600, records: 25, clippy: 20, rustfmt: 8 } as Record<string, number>)[name] ?? NaN;
  const names = ["rustfmt", "tests", "clippy", "tooling", "records"];
  assert.deepEqual(orderStepStarts(names, seconds), ["tests", "tooling", "records", "clippy", "rustfmt"], "without it, the longest first");
  const quick = (name: string) => ["records", "clippy", "rustfmt"].includes(name);
  for (const input of [names, [...names].reverse()])
    assert.deepEqual(orderStepStarts(input, seconds, quick), ["records", "clippy", "rustfmt", "tests", "tooling"]);
});

test('Rust forecasts use the common stages and the selected binaries at the current grant',t=>{
  const file=join(testScratch(t,'rust-unit-costs'),COST_HISTORY_NAME);
  const [small,large,medium]=['core/a.rs','core/b.rs','core/c.rs'] as const;
  const targets=[small,large,medium];
  const forecast=(selection:readonly string[],width=8)=>rustTestForecast(readCostHistory(file),selection,width);
  const sample=(name:string,cpu:number,mib:number)=>({name,cpu,peak:mib*MiB});
  assert.equal(writeCostHistory(file,{rustTests:{units:[sample('workspace',100,200),sample('native',40,100),
    sample(small,20,150),sample(large,800,800),sample(medium,300,400)],width:{planned:3,achieved:2}}}),undefined);
  const whole=forecast(targets),narrow=forecast([small]);
  assert.equal(whole.cpu,1260);
  assert.equal(readCostHistory(file).rustTests?.widths.get(3),2,'the earlier achieved width remains in history');
  assert.equal(whole.width,3);
  assert.equal(whole.peak,1350*MiB,'the replays that run together, at their measured peaks');
  assert.equal(forecast(targets,2).peak,1200*MiB,'a smaller current grant runs only the top two replays at once');
  assert.equal(narrow.cpu,160);
  assert.equal(narrow.width,1);
  assert.equal(narrow.peak,200*MiB,'the common workspace stage dominates this selection');
  assert.equal(writeCostHistory(file,{rustTests:{units:[sample(small,5,50),sample('workspace',10,80),sample('native',12,30)],
    width:{planned:1,achieved:1}}}),undefined);
  assert.deepEqual(forecast(targets),whole,'one small replay does not replace the other targets or the whole forecast');
  assert.deepEqual(forecast([small]),narrow,'unselected large replays cannot size the single-target run');
  const partial=forecast([small,'core/new.rs']);
  assert.deepEqual(partial.missing,['core/new.rs']);
  assert.equal(partial.peak,undefined,'a selection with an unmeasured unit has no measured peak');
});

test("Rust admission forecasts joint charge at the chosen width and calibrates its pad from earlier rows", t => {
  const dir = testScratch(t, "rust-charge-history");
  const file = join(dir, COST_HISTORY_NAME), v8 = join(dir, "steps-v8.json");
  const a = "core/a.rs", b = "core/b.rs", c = "core/c.rs", d = "core/d.rs";
  const targets = [a, b, c];
  const rows: RustTestCharge[] = [
    { run: "initial", targets, width: 2, peak: 9_869_151_776, forecast: null, train: true },
    { run: "subset", targets: [a, b], width: 2, peak: 9_784_727_160, forecast: null, train: true },
    { run: "known-miss", targets: [a, b], width: 2, peak: 10_174_080_024, forecast: 9_784_727_160, train: true },
    { run: "before-activation", targets, width: 2, peak: 9_985_741_760, forecast: null, train: true },
    { run: "wider", targets, width: 3, peak: 12 * GiB, forecast: null, train: true },
    { run: "failed", targets, width: 2, peak: 20 * GiB, forecast: 10 * GiB, train: false },
  ];
  assert.equal(rustTestChargePad(rows.slice(0, 2)), 0);
  assert.equal(rustTestChargePad(rows), 512 * MiB);
  const units = Object.fromEntries([...targets, d, "workspace", "native"].map(name => [name, { cpu: [1], peaks: [name.endsWith(".rs") ? 8 * GiB : GiB] }]));
  const legacy = JSON.stringify({ version: 8, cpu_measure: STEP_CPU_MEASURE, steps: {}, jobs: {}, rustTests: { units, widths: {} } });
  writeFileSync(v8, legacy);
  const live = { ...rows[3]!, forecast: 16 * GiB };
  assert.equal(writeCostHistory(file, { rustTestCharge: live }), undefined, "candidate runner writes while the old service still owns the landing");
  const before = readCostHistory(file);
  assert.equal(before.rustTestArchiveSeeded, undefined);
  assert.deepEqual(before.rustTestCharges, [live]);
  assert.equal(rustTestChargePad(before.rustTestCharges!), 0);
  assert.equal(writeCostHistory(file, { seedRustTestCharges: rows }), undefined);
  const history = readCostHistory(file);
  assert.equal(history.rustTestArchiveSeeded, true);
  const estimate = (selection: string[], width: number) => rustTestAdmissionPeak(history, selection, rustTestForecast(history, selection, width));
  assert.equal(estimate(targets, 2), 9_985_741_760 + 512 * MiB, "use the prior concurrent step peak");
  assert.equal(estimate([a, b], 2), 10_174_080_024 + 512 * MiB, "prefer the exact workload");
  assert.equal(estimate([a, c], 2), 9_985_741_760 + 512 * MiB, "use a covering workload at the same width");
  assert.equal(estimate([a, d], 2), 16 * GiB, "unseen inventory uses the old envelope");
  assert.equal(estimate(targets, 1), 8 * GiB, "an unmeasured width uses the old envelope");
  assert.equal(rustTestForecast(history, targets, 2).peak, 16 * GiB, "the runaway bound retains the kernel peak envelope");
  const merged = rows.map(row => row.run === live.run ? live : row);
  assert.deepEqual(history.rustTestCharges, merged, "the live forecast survives the archive import without duplicating its run");
  assert.equal(writeCostHistory(file, { seedRustTestCharges: [] }), undefined);
  assert.deepEqual(readCostHistory(file).rustTestCharges, merged, "a late seed cannot overwrite current history");
  assert.equal(readFileSync(v8, "utf8"), legacy, "an older runner's history is left intact");
});

// The #1678 shape: test262-jvm's workers all start at once, so what it holds
// barely grows with its tokens. A run that peaked at three tokens (705 MiB,
// 235 MiB a token) scaled to eight forecast 1.84 GiB; eight held 880 MiB.
test("an elastic step forecasts its largest whole peak once a kept run held its full width, and per token times the width only without one", t => {
  const dir = testScratch(t, "elastic-forecast"), file = join(dir, COST_HISTORY_NAME), MiB = 2 ** 20, GiB = 2 ** 30, width = 8;
  const shape = { unit: "token", width } as const, run = (peak: number, tokens?: number) =>
    assert.equal(writeCostHistory(file, { steps: [{ name: "test262-jvm", memory: { unit: "token", peak, ...(tokens === undefined ? {} : { tokens }) } }] }), undefined);
  run(235 * MiB, 3);
  assert.equal(stepForecast(readCostHistory(file), "test262-jvm", shape), 235 * MiB * width, "no run held eight: its per-token peak times eight, as before");
  run(110 * MiB, 8);
  const history = readCostHistory(file);
  assert.deepEqual(history.steps.get("test262-jvm")?.memory, { unit: "token", peaks: [235 * MiB, 110 * MiB], tokens: [3, 8] });
  assert.equal(stepForecast(history, "test262-jvm", shape), 880 * MiB, "a run at full width is direct evidence: the largest whole peak, 880 MiB over 705 MiB");
  assert.equal(stepForecast(history, "test262-jvm", { unit: "token", width: 12 }), 235 * MiB * 12, "no run held twelve: scaled again");
  assert.equal(stepForecast(history, "test262-jvm", { unit: "step" }), undefined, "peaks of another unit say nothing");
  // The runaway bound reads the same forecast: twice the full-width whole peak, at least a block.
  assert.equal(runawayBound(stepForecast(history, "test262-jvm", shape), 30 * GiB), 1760 * MiB);
  assert.equal(runawayBound(stepForecast(readCostHistory(file), "test262-jvm", { unit: "token", width: 12 }), 30 * GiB), 2 * 235 * MiB * 12, "scaled: twice the scaled forecast, as before");
  assert.equal(runawayBound(100 * MiB, 30 * GiB), GiB, "at least a block");
  assert.equal(runawayBound(undefined, 30 * GiB), unmeasuredLimit(30 * GiB), "never measured: the widest step's share");
  assert.equal(runawayBound(20 * GiB, 30 * GiB), 30 * GiB, "never past what the machine could give");
});

test("an elastic step's peak keeps the tokens of its own sample, not the most it held later, and qualifies as full width only at that sample", t => {
  const file = join(testScratch(t, "peak-tokens"), COST_HISTORY_NAME), MiB = 2 ** 20, width = 8;
  // A test262-jvm run peaks at 3 GiB holding three tokens; the pool grants it eight later, when it holds 2 GiB.
  let mark: ReturnType<typeof nextPeakSample> | undefined, mostTokens = 0;
  for (const [bytes, tokens] of [[GiBish(1), 2], [GiBish(3), 3], [GiBish(2.5), 5], [GiBish(2), 8], [GiBish(3), 8], [GiBish(0.5), 1]] as const) {
    mark = nextPeakSample(mark, bytes, tokens); mostTokens = Math.max(mostTokens, tokens);
  }
  assert.deepEqual(mark, { bytes: GiBish(3), tokens: 3 }, "the mark's tokens are its own sample's; an equal later sample at eight does not replace it");
  assert.equal(mostTokens, 8, "the most it ever held, kept apart as telemetry");
  const observed = tokenPeakObservation(mark!);
  assert.deepEqual(observed, { unit: "token", peak: GiBish(1), tokens: 3 });
  assert.equal(writeCostHistory(file, { steps: [{ name: "test262-jvm", memory: observed }] }), undefined);
  assert.equal(stepForecast(readCostHistory(file), "test262-jvm", { unit: "token", width }), GiBish(8), "no full-width evidence: per token times eight");
  // Paired with the most tokens instead, the same run would have qualified at eight and forecast 3 GiB.
  assert.equal(writeCostHistory(file, { steps: [{ name: "test262-jvm", memory: tokenPeakObservation({ bytes: GiBish(2), tokens: 8 }) }] }), undefined);
  assert.equal(stepForecast(readCostHistory(file), "test262-jvm", { unit: "token", width }), GiBish(3), "a later run at eight at its own peak: the largest whole peak, the three-token run's included");
  assert.deepEqual(tokenPeakObservation({ bytes: 100 * MiB, tokens: 0 }), { unit: "token", peak: 100 * MiB, tokens: 1 }, "a last sample after its tokens went back counts one");
});

test("a v9 history reads as v10's predecessor and forecasts exactly as before; its file stays the older runners'", t => {
  const dir = testScratch(t, "v9-history"), MiB = 2 ** 20, width = 8;
  const v9 = join(dir, "steps-v9.json"), current = join(dir, COST_HISTORY_NAME);
  const legacy = JSON.stringify({ version: 9, cpu_measure: STEP_CPU_MEASURE, steps: {
    "test262-jvm": { memory: { unit: "token", peaks: [235 * MiB, 110 * MiB] } }, format: { cpu: 12, memory: { unit: "step", peaks: [GiBish(1)] } } }, jobs: {} }) + "\n";
  writeFileSync(v9, legacy);
  const before = readCostHistory(current);
  assert.equal(stepForecast(before, "test262-jvm", { unit: "token", width }), stepPeak(before, "test262-jvm", "token")! * width,
    "tokens it never kept: today's per-token peak times the width, exactly");
  assert.equal(stepForecast(before, "format", { unit: "step" }), GiBish(1));
  // One full-width run joins it: from then on the whole peaks observed are the evidence, and the older peaks, whose tokens are unknown, are not scaled again.
  assert.equal(writeCostHistory(current, { steps: [{ name: "test262-jvm", memory: { unit: "token", peak: 100 * MiB, tokens: 8 } }] }), undefined);
  const after = readCostHistory(current);
  assert.deepEqual(after.steps.get("test262-jvm")?.memory?.tokens, [null, null, 8]);
  assert.equal(stepForecast(after, "test262-jvm", { unit: "token", width }), 800 * MiB, "the full-width run's 800 MiB, not the v9 extrapolation's 1,880 MiB");
  assert.equal(stepForecast(after, "test262-jvm", { unit: "token", width: 12 }), 235 * MiB * 12, "no run held twelve: the largest per-token peak, the v9 rows' included, times twelve");
  assert.equal(JSON.parse(readFileSync(current, "utf8")).version, 10);
  assert.equal(readFileSync(v9, "utf8"), legacy, "the v9 file is left to the runners that still write it");
  // A v10 token row's tokens must stand beside its peaks, one each.
  writeFileSync(current, JSON.stringify({ version: 10, cpu_measure: STEP_CPU_MEASURE, steps: { "test262-jvm": { memory: { unit: "token", peaks: [MiB, MiB], tokens: [8] } } }, jobs: {} }));
  assert.equal(readCostHistory(current, () => {}).invalidHistory, "invalid scheduling history in " + current);
  writeFileSync(current, JSON.stringify({ version: 10, cpu_measure: STEP_CPU_MEASURE, steps: { format: { memory: { unit: "step", peaks: [MiB], tokens: [8] } } }, jobs: {} }));
  assert.equal(readCostHistory(current, () => {}).invalidHistory, "invalid scheduling history in " + current, "a whole step keeps no tokens");
});
const GiBish = (n: number) => n * 2 ** 30;

test("a malformed v8 history names its file and cannot be overwritten by migration", t => {
  const dir = testScratch(t, "invalid-v8-costs");
  const v8 = join(dir, "steps-v8.json"), current = join(dir, COST_HISTORY_NAME);
  writeFileSync(v8, JSON.stringify({ version: 8, steps: [], jobs: {} }));
  const diagnostics: string[] = [];
  assert.equal(readCostHistory(current, line => diagnostics.push(line)).invalidHistory, "invalid scheduling history in " + v8);
  assert.deepEqual(diagnostics, ["invalid scheduling history in " + v8]);
  assert.equal(writeCostHistory(current, { seedRustTestCharges: [] }), "invalid scheduling history in " + v8);
  assert.equal(existsSync(current), false);
});

test("completed CPU history survives small runs and corrupt or failed cache writes are harmless", t => {
  const own = testScratch(t, "step-scheduling-history");
  const previous = join(own, "summary.json"), file = join(own, "costs/steps.json");
  writeFileSync(previous, JSON.stringify({ schema: 1, environment: { canonical: true }, steps: [
    { name: "typescript-c", verdict: "PASS", cpu_measure:STEP_CPU_MEASURE, wall: 1067, cpu: 2663 }, { name: "blockers", verdict: "NOT RUN", wall: 900, cpu: 900 },
  ] }));
  const seed = readPreviousStepCpu(previous);
  assert.deepEqual([...seed], [["typescript-c", 2663]]);
  const cpu = () => [...stepCpu(readCostHistory(file))];
  assert.equal(writeCostHistory(file, { steps: [{ name: "rustfmt", verdict: "PASS", cpu_measure:STEP_CPU_MEASURE,cpu: 2 }] }, seed), undefined);
  assert.deepEqual(cpu(), [["rustfmt", 2], ["typescript-c", 2663]]);
  assert.equal(writeCostHistory(file, { steps: [{ name: "typescript-c", verdict: "PASS", cpu_measure:STEP_CPU_MEASURE,cpu: 600 },
    { name: "blockers", verdict: "FAIL", cpu: 1 }] }), undefined);
  assert.deepEqual(cpu(), [["rustfmt", 2], ["typescript-c", 600]]);
  writeFileSync(file, JSON.stringify({ version: 2, steps: { "typescript-c": 1067 } }));
  assert.deepEqual(cpu(), [], "legacy rusage CPU cannot seed the new instrument");
  writeFileSync(file, JSON.stringify({ version: 1, steps: { "typescript-c": 1067 } }));
  assert.equal(readCostHistory(file).steps.size, 0, "a wall-time history from before is not read as work");
  writeFileSync(file, "partial{"); assert.equal(readCostHistory(file).steps.size, 0);
  const blocked = join(own, "not-a-directory"); writeFileSync(blocked, "preserve");
  assert.equal(typeof writeCostHistory(join(blocked, "steps.json"), {}), "string");
  assert.equal(readFileSync(blocked, "utf8"), "preserve");
  assert.equal(typeof writeCostHistory(join(own, "removed", "costs", "steps.json"), { jobs: [{key:"agree",peak:1}] }), "string",
    "a history whose directory's parent has gone is not made again: a test's removed scratch stays removed");
  writeFileSync(previous, JSON.stringify({ schema: 1, environment: { canonical: false }, steps: [
    { name: "typescript-c", verdict: "PASS", cpu: 1 },
  ] }));
  assert.equal(readPreviousStepCpu(previous).size, 0);
});

test("a key's last few peaks are kept, per unit, and one small run does not lower its measured peak", t => {
  const file = join(testScratch(t, "step-scheduling-peaks"), "costs/steps.json");
  const MiB = 2 ** 20;
  const run = (peak: number) => assert.equal(writeCostHistory(file, { steps: [{ name: "format", verdict: "PASS", cpu_measure:STEP_CPU_MEASURE,cpu: 10, memory: { unit: "step", peak } }],
    jobs: [{key:"agree",peak:peak/2}] }), undefined);
  for (const peak of [800, 1000, 900, 950, 990, 100]) run(peak * MiB);
  const history = readCostHistory(file);
  assert.deepEqual(history.steps.get("format"), { cpu: 10, memory: { unit: "step", peaks: [1000, 900, 950, 990, 100].map(peak => peak * MiB) } },
    `the last ${KEPT_PEAKS} peaks, oldest first, beside the CPU seconds`);
  assert.deepEqual(history.jobs.get("agree"), {basis:"job",observations:[500,450,475,495,50].map(peak=>({peak:peak*MiB,width:1}))});
  assert.equal(stepPeak(history, "format", "step"), 1000 * MiB, "the largest: the small last run lowers nothing");
  assert.equal(stepPeak(history, "format", "token"), undefined, "peaks of another unit say nothing");
  assert.equal(jobPeak(history, "agree", MACHINE), 500 * MiB);
  assert.equal(jobPeak(history, "never-ran", MACHINE), undefined);
  assert.equal(measuredPeak([MiB, 3 * MiB, 2 * MiB]), 3 * MiB);
  // A row an older sizing bound to worker samples keeps its basis; a whole peak joins it.
  writeFileSync(file, JSON.stringify({ version: COST_HISTORY_VERSION, cpu_measure: STEP_CPU_MEASURE, steps: {}, jobs: { census: { basis: "worker", observations: [{ peak: 800 * MiB, width: 4 }] } } }));
  assert.equal(writeCostHistory(file, { jobs: [{ key: "census", peak: 900 * MiB }] }), undefined);
  assert.deepEqual(readCostHistory(file).jobs.get("census"), { basis: "worker", observations: [{ peak: 800 * MiB, width: 4 }, { peak: 900 * MiB, width: 1 }] });
  assert.equal(jobPeak(readCostHistory(file), "census", MACHINE), 900 * MiB, "every sample is a whole peak, whatever width an older sizing recorded");
  // A step that changed unit (fixed, now elastic) starts its peaks again.
  assert.equal(writeCostHistory(file, { steps: [{ name: "format", memory: { unit: "token", peak: 64 * MiB } }] }), undefined);
  assert.deepEqual(readCostHistory(file).steps.get("format"), { memory: { unit: "token", peaks: [64 * MiB], tokens: [null] } },
    "a token row keeps the tokens beside each peak, null where they were not said");
  writeFileSync(file, JSON.stringify({ version: 3, steps: { format: { memory: { unit: "step", peaks: [] } } }, jobs: {} }));
  assert.equal(readCostHistory(file).steps.size, 0, "a key with no peaks is not a history");
});

test("an old row's disk peaks load and never reach scheduling, and the next write drops them", t => {
  const dir = join(testScratch(t, "step-scheduling-disk"), "costs"), file = join(dir, COST_HISTORY_NAME), MiB = 2 ** 20, GiB = 2 ** 30;
  mkdirSync(dir, { recursive: true });
  // As a v7 runner from before statfs admission wrote it.
  writeFileSync(file, JSON.stringify({ version: 7, cpu_measure: STEP_CPU_MEASURE, jobs: {}, steps: {
    "rust-inputs": { cpu: 30, memory: { unit: "step", peaks: [800 * MiB] }, disk: { unit: "step", peaks: [5 * GiB, 6 * GiB] } },
    "disk-only": { disk: { unit: "step", peaks: [GiB] } },
    format: { cpu: 10 } } }));
  const history = readCostHistory(file, line => assert.fail(line));
  assert.deepEqual(history.steps.get("rust-inputs"), { cpu: 30, memory: { unit: "step", peaks: [800 * MiB] } }, "its other costs load; its disk peaks do not");
  assert.equal(history.steps.has("disk-only"), false, "a row with only disk peaks has nothing to schedule by");
  assert.deepEqual(history.steps.get("format"), { cpu: 10 }, "the rest of the history stays");
  assert.equal(stepPeak(history, "rust-inputs", "step"), 800 * MiB, "its memory peak is read as before");
  assert.equal(writeCostHistory(file, { steps: [{ name: "format", verdict: "PASS", cpu: 11 }] }), undefined);
  const written = JSON.parse(readFileSync(file, "utf8"));
  assert.equal(written.version, COST_HISTORY_VERSION);
  assert.equal(JSON.stringify(written).includes('"disk"'), false, "the next write drops every disk peak");
});

test("current history imports v5's rows and jobs while it is absent, and never after its first publication", t => {
  const dir = join(testScratch(t, "step-scheduling-v5"), "costs"), MiB = 2 ** 20;
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "steps-v5.json"), JSON.stringify({ version: 5, cpu_measure: STEP_CPU_MEASURE, steps: { format: { cpu: 10, memory: { unit: "step", peaks: [MiB] } } },
    jobs: { agree: { basis: "worker", observations: [{ peak: MiB, width: 2 }] } } }));
  const file = join(dir, COST_HISTORY_NAME);
  const imported = readCostHistory(file, line => assert.fail(line));
  assert.deepEqual(imported.steps.get("format"), { cpu: 10, memory: { unit: "step", peaks: [MiB] } });
  assert.deepEqual(imported.jobs.get("agree"), { basis: "worker", observations: [{ peak: MiB, width: 2 }] }, "v5 jobs keep their basis and width");
  assert.equal(writeCostHistory(file, { steps: [{ name: "format", memory: { unit: "step", peak: 2 * MiB } }] }), undefined);
  writeFileSync(join(dir, "steps-v5.json"), JSON.stringify({ version: 5, cpu_measure: STEP_CPU_MEASURE, steps: {}, jobs: {} }));
  assert.deepEqual(readCostHistory(file).steps.get("format"), { cpu: 10, memory: { unit: "step", peaks: [MiB, 2 * MiB] } }, "published, the current history is read alone");
  // An older runner's phase peaks are read past, and the next write drops them.
  const current = JSON.parse(readFileSync(file, "utf8"));
  current.steps.format.phases = { only: [MiB] };
  writeFileSync(file, JSON.stringify(current));
  assert.deepEqual(readCostHistory(file).steps.get("format"), { cpu: 10, memory: { unit: "step", peaks: [MiB, 2 * MiB] } });
  writeFileSync(join(dir, "steps-v5.json"), JSON.stringify({ version: 5, cpu_measure: STEP_CPU_MEASURE, steps: { format: { disk: { unit: "step", peaks: [MiB] } } }, jobs: {} }));
  rmSync(file);
  assert.equal(readCostHistory(file, () => {}).steps.size, 0, "a v5 row never had disk peaks: one that does is no history");
});

test("a split step's measured work is shared among its successors, never copied to each", () => {
  const successors = { "typescript-cases": { steps: ["typescript-c", "typescript-llvm", "typescript-jvm"] }, retired: { steps: [] } };
  const baseline = new Map([["typescript-c", 3000], ["typescript-llvm", 2000], ["typescript-jvm", 1000]]);
  const proportional = inheritedStepWork(new Map([["typescript-cases", 6000], ["retired", 500]]), name => baseline.get(name), successors);
  assert.deepEqual([...proportional].sort(), [["typescript-c", 3000], ["typescript-jvm", 1000], ["typescript-llvm", 2000]]);
  const equal = inheritedStepWork(new Map([["typescript-cases", 6000]]), name => name === "typescript-jvm" ? undefined : baseline.get(name), successors);
  assert.deepEqual([...equal].sort(), [["typescript-c", 2000], ["typescript-jvm", 2000], ["typescript-llvm", 2000]]);
  const measured = inheritedStepWork(new Map([["typescript-cases", 6000], ["typescript-c", 2663]]), name => baseline.get(name), successors);
  assert.deepEqual([...measured].sort(), [["typescript-jvm", 1000], ["typescript-llvm", 2000]], "a successor's own completed run wins");
  assert.equal(inheritedStepWork(new Map(), name => baseline.get(name), successors).size, 0);
  const merge = { "old-a": { steps: ["merged"] }, "old-b": { steps: ["merged"] } };
  assert.equal(inheritedStepWork(new Map([["old-a", 10], ["old-b", 20]]), () => undefined, merge).size, 0,
    "two measured predecessors of one step may be a merge or a rename chain, so neither is inherited");
  assert.deepEqual([...inheritedStepWork(new Map([["old-a", 10]]), () => undefined, merge)], [["merged", 10]]);
});

test("a step's usable width counts the frontend cap, so a capped step is not ranked as if it ran at full width", () => {
  const steps: Record<string, { slots: number; fe?: boolean }> = { frontend: { slots: 8, fe: true }, other: { slots: 2 } };
  const budget = { slots: 24, frontends: 2 };
  assert.equal(usableWidth(steps.frontend!, budget), 2);
  assert.equal(usableWidth(steps.other!, budget), 2);
  assert.equal(usableWidth({ slots: 8, fe: true }, { slots: 24, frontends: 24 }), 8);
  assert.equal(usableWidth({}, budget), 1);
  const work: Record<string, number> = { frontend: 800, other: 400 };
  assert.deepEqual(orderStepStarts(["other", "frontend"], name => work[name]! / usableWidth(steps[name]!, budget)), ["frontend", "other"]);
});

test("measured CPU work starts TypeScript at full width against a competing fixed grant", t => {
  const own = newTestScratch("step-scheduling-run");t.after(() => {removable(own);rmSync(own, {recursive:true,force:true});});
  const root = join(own, "repo"), gate = join(root, "tooling/gate"), target = join(own, "target"), run = join(own, "gate-run");
  mkdirSync(gate, { recursive: true }); mkdirSync(join(target, "gate-costs"), { recursive: true });
  const source = fileURLToPath(new URL("./", import.meta.url));
  copyModuleClosure(["tooling/gate/run.mjs"],root);
  const {cache}=oracleWorkspaceFixture(t,root,{mode:'private',coldInstall:true});
  const baseline = fixtureBaseline("tests\t900\t10000\t8\ntypescript-c\t1\t1\t8\ntypescript-oracles\t1\t1\t8\n");
  writeFileSync(join(gate, "times.tsv"), baseline);
  // The run's history is the test's own, as its memory is.
  const memory = gateFixtureMemory(join(own, "memory"), root, {
    cpu: { kind: "fixed", default: { usageUsec: 5_000_000, userUsec: 4_000_000, systemUsec: 1_000_000 } },
    resident: { kind: "fixed", defaultBytes: 256 * MiB },
  }), historyFile = schedulingHistoryFile(memory);
  mkdirSync(memory.NTS_GATE_COSTS_DIR);
  assert.equal(writeCostHistory(historyFile,{steps:[
    {name:"typescript-c",verdict:"PASS",cpu_measure:STEP_CPU_MEASURE,cpu:8000},
    {name:"typescript-oracles",verdict:"PASS",cpu_measure:STEP_CPU_MEASURE,cpu:16000}],
    rustTests:{units:["workspace","compiler/core/src/lib.rs","native"].map(name=>({name,cpu:25,peak:128*2**20}))}}),undefined);
  const listed = spawnTest("sh", [join(source, "all.sh"), "--list"], { encoding: "utf8" });
  assert.equal(listed.status, 0, listed.stderr);
  const observed = join(own, "starts.jsonl");
  writeGateFixtureScript(join(gate, "all.sh"), `#!/bin/sh
if [ "$1" = --list ]; then
cat <<'NAMES'
${listed.stdout.trim()}
NAMES
else
  node --input-type=module -e 'import {appendFileSync} from "node:fs";import {createTypeScriptOracleResults,openTypeScriptOracleResults} from ${JSON.stringify(new URL("../census/typescript-oracle-results.ts",import.meta.url).href)};import {typeScriptOracleDirectory} from ${JSON.stringify(new URL("../census/typescript-oracle-capture.ts",import.meta.url).href)};import {join} from "node:path";if(process.env.NTS_GATE_STEP==="typescript-oracles")createTypeScriptOracleResults(join(typeScriptOracleDirectory(),"results"),"a".repeat(64)).publish();if(process.env.NTS_GATE_STEP==="typescript-c"&&openTypeScriptOracleResults(JSON.parse(process.env.NTS_TYPESCRIPT_ORACLE),"a".repeat(64)).count!==0)throw Error("fixture oracle publication differs");appendFileSync(${JSON.stringify(observed)},JSON.stringify({step:process.env.NTS_GATE_STEP,slots:Number(process.env.NTS_GATE_JOBS)})+"\\n");'
fi
`);
  const compiler = join(own, "nts"); writeFileSync(compiler, "controlled compiler identity\n");
  // Publishing the fixture's empty reference must never reuse an outer
  // TypeScript producer's capture directory.
  const planned = gateEnvironment(hostEnvironment(process.env), { run, oracleRoot:root, owned: { ...cache.owned,
    NTS_GATE_STEPS: "tests typescript-c", NTS_GATE_SLOTS: "12", NTS_RUST_TARGETS:"compiler/core/src/lib.rs",
    ...memory, CARGO_TARGET_DIR: target, NTS_BIN: compiler,
  } });
  assert.equal(JSON.parse(planned.env.NTS_ORACLE_DEPENDENCIES!).directory,join(run,"tmp/oracle-dependencies"));
  const actual = spawnTest(process.execPath, [join(gate, "run.mjs")], { cwd: root, env: planned.env, encoding: "utf8" });
  assert.equal(actual.status, 0, actual.stdout + actual.stderr);
  const summary = JSON.parse(readFileSync(join(run, "summary.json"), "utf8")) as {
    environment?: { canonical?: boolean }; steps: { name: string; slots: number; cpu?: number }[];
  };
  assert.equal(summary.steps.find(step => step.name === "typescript-oracles")?.slots, 8, "the shared producer starts its whole pool of workers");
  assert.equal(summary.steps.find(step => step.name === "typescript-c")?.slots, 8, "the census starts its whole pool of workers");
  const starts = readFileSync(observed, "utf8").trim().split("\n").map(line => JSON.parse(line) as { step: string; slots: number });
  assert.deepEqual(starts.map(row => row.step).sort(), ["tests", "typescript-c", "typescript-oracles"]);
  const admissions = [...actual.stderr.matchAll(/^-- ([a-z-]+) started /gm)].map(match => match[1]);
  assert.deepEqual(admissions, ["typescript-oracles", "tests", "typescript-c"], "measured CPU work takes precedence over the committed baseline");
  assert.match(actual.stderr, /Rust test forecast miss: width 1, forecast 134217728 B, actual 268435456 B, targets compiler\/core\/src\/lib\.rs/);
  assert.equal(readFileSync(join(gate, "times.tsv"), "utf8"), baseline, "scheduling must never rewrite timing-verdict baselines");
  // Only a canonical run writes the history (run.mjs); this test's run is
  // canonical alone and not inside a gate, whose variables make it an experiment.
  const measured = summary.steps.find(step => step.name === "typescript-c")?.cpu;
  const written = summary.environment?.canonical === true && typeof measured === "number" && measured > 0;
  assert.equal(JSON.parse(readFileSync(historyFile, "utf8")).version,COST_HISTORY_VERSION);
  assert.equal(stepCpu(readCostHistory(historyFile)).get("typescript-c"), written ? measured : 8000,
    "a canonical run records the step's measured CPU; any other run leaves the history as it was");
  const charge = readCostHistory(historyFile).rustTestCharges?.at(-1);
  assert.deepEqual(charge, written ? {
    run, targets: ["compiler/core/src/lib.rs"], width: 1, peak: 256 * MiB, forecast: 128 * MiB, train: true,
  } : undefined);
});

// #1857's landing started clippy thirteenth, after 9 minutes behind the long
// steps' forecasts, and refused it after 16 minutes for two lints.
test("a fail-fast run starts its quick checks before its long steps, and a lint's refusal names its place", t => {
  const own = newTestScratch("step-scheduling-fail-fast");t.after(() => {removable(own);rmSync(own, {recursive:true,force:true});});
  const root = join(own, "repo"), gate = join(root, "tooling/gate"), target = join(own, "target"), run = join(own, "gate-run");
  mkdirSync(gate, { recursive: true }); mkdirSync(join(target, "gate-costs"), { recursive: true });
  const source = fileURLToPath(new URL("./", import.meta.url));
  copyModuleClosure(["tooling/gate/run.mjs"],root);
  const {cache}=oracleWorkspaceFixture(t,root,{mode:'private',coldInstall:true});
  writeFileSync(join(gate, "times.tsv"), fixtureBaseline("tests\t900\t10000\t8\nclippy\t20\t30\t4\nrustfmt\t5\t5\t1\n"));
  const memory = gateFixtureMemory(join(own, "memory"), root, {
    cpu: { kind: "fixed", default: { usageUsec: 5_000_000, userUsec: 4_000_000, systemUsec: 1_000_000 } },
    resident: { kind: "fixed", defaultBytes: 256 * MiB },
  }), historyFile = schedulingHistoryFile(memory);
  mkdirSync(memory.NTS_GATE_COSTS_DIR);
  assert.equal(writeCostHistory(historyFile,{steps:[],
    rustTests:{units:["workspace","compiler/core/src/lib.rs","native"].map(name=>({name,cpu:25,peak:128*2**20}))}}),undefined);
  const listed = spawnTest("sh", [join(source, "all.sh"), "--list"], { encoding: "utf8" });
  assert.equal(listed.status, 0, listed.stderr);
  // Clippy's own rendered output: the header, then its place.
  writeGateFixtureScript(join(gate, "all.sh"), `#!/bin/sh
if [ "$1" = --list ]; then
cat <<'NAMES'
${listed.stdout.trim()}
NAMES
elif [ "$NTS_GATE_STEP" = clippy ]; then
  printf '%s\\n' 'error: this function has too many lines (102/100)' '   --> compiler/core/src/lower/calls.rs:120:5' 'error: could not compile \`nts-core\` (lib) due to 1 previous error'
  exit 1
fi
`);
  const compiler = join(own, "nts"); writeFileSync(compiler, "controlled compiler identity\n");
  const planned = gateEnvironment(hostEnvironment(process.env), { run, oracleRoot:root, owned: { ...cache.owned,
    NTS_GATE_STEPS: "tests clippy rustfmt", NTS_GATE_SLOTS: "12", NTS_GATE_FAIL_FAST: "1", NTS_RUST_TARGETS:"compiler/core/src/lib.rs",
    ...memory, CARGO_TARGET_DIR: target, NTS_BIN: compiler,
  } });
  const actual = spawnTest(process.execPath, [join(gate, "run.mjs")], { cwd: root, env: planned.env, encoding: "utf8" });
  assert.equal(actual.status, 1, actual.stdout + actual.stderr);
  const admissions = [...actual.stderr.matchAll(/^-- ([a-z-]+) started /gm)].map(match => match[1]);
  assert.deepEqual(admissions.slice(0, 2), ["clippy", "rustfmt"], "the quick checks start first, the longer of them first");
  const summary = JSON.parse(readFileSync(join(run, "summary.json"), "utf8")) as { steps: { name: string; verdict: string; reason?: string }[] };
  assert.deepEqual(summary.steps.find(step => step.name === "clippy"), { ...summary.steps.find(step => step.name === "clippy"), verdict: "FAIL",
    reason: "exit 1; first at compiler/core/src/lower/calls.rs:120:5: error: this function has too many lines (102/100)" });
});

const GiB = 2 ** 30, MiB = 2 ** 20;
/** A machine larger than any peak these histories hold: no row is impossible on it. */
const MACHINE = 1024 * GiB;
type MemoryRow = {
  slots: number; min?: number; elastic?: boolean; after?: string[]; bound: number;
  /** GiB the step was measured to hold (one token's, for an elastic step), as its history in the test's own target says; none, and it has no history. */
  peak?: number;
};
type MemoryStep = { name: string; verdict: string; reason?: string; started_at: string; wall: number; memory_peak_bytes: number | null; log: string;
  instrument?: { kind: string };
  memory: { peak_bytes: number | null; measured_peak_bytes: number | null; bound_bytes: number; killed: number | null } };

// Wait for a file, or capture the fixture's admission line before releasing format.
const UNTIL = `import { existsSync, mkdirSync, watch } from "node:fs";
import { dirname } from "node:path";
import { durableRecord } from ${JSON.stringify(new URL("./durable-record.ts", import.meta.url).href)};
import { waitFor } from ${JSON.stringify(new URL("./test-wait.ts", import.meta.url).href)};
import { lineView } from ${JSON.stringify(new URL("./live-admission.ts", import.meta.url).href)};
const [path, receipt] = process.argv.slice(2);
if (receipt) {
  const name = "records of gate run " + process.env.NTS_GATE_RUN_DIR;
  await waitFor("records on the fixture admission line", () => {
    const { waiting, started } = lineView(path);
    const waiter = waiting.find(row => row.what === name);
    if (!waiter) return false;
    durableRecord(receipt, { waiter, started });
    return true;
  });
} else await new Promise(resolve => {
  const dir = dirname(path);
  mkdirSync(dir, { recursive: true });
  const check = () => { if (existsSync(path)) { watcher.close(); resolve(); } };
  const watcher = watch(dir, check);
  check();
});
`;

type MemoryFixture = {
  steps: string; rows: Record<string, MemoryRow>; times: string;
  /** A shell script every step runs, given the step's name and the fixture's directory. */
  payload: string;
  availableKiB: number;
  /** The machine's size, 32 GiB unless given. */
  totalKiB?: number;
  /** Only kernel wiring controls opt into actual resident sampling. */
  liveResident?:boolean;
  /** Values the launcher's code owns beyond the fixture's. */
  owned?: Record<string, string>;
  /** The run's place in the line, as its launcher's code gives it. */
  priority?: "landing" | "agent" | "full-check";
  /** Runs before the runner starts, with the fixture's directory and memory. */
  before?: (own: string, memory: OwnMemory) => void;
  /** A private runner acknowledges this actual charge through the fixture's FIFO. */
  acknowledgeCharge?: number;
  /** Fail only the staged terminal owner, after the actual cleanup request. */
  lateCleanup?:'broker'|'diagnostics';
  reportOrder?:'before'|'after';
};

/**
 * A real runner over `steps` in a scratch repository: the real step table with
 * `rows` in place of those steps' own, every step running `payload`, on a
 * 32 GiB machine with `availableKiB` of it available, read from a file the
 * test writes, a line of the run's own, and a history of its own in which
 * each row's step was measured to hold what the row says.
 */
function memoryRun(t: { after: (fn: () => void | Promise<void>) => void }, { steps, rows, times, payload, availableKiB, totalKiB = 32 * 2 ** 20, liveResident=false,owned = {}, priority, before, acknowledgeCharge, lateCleanup,reportOrder }: MemoryFixture) {
  const own = newTestScratch("step-scheduling-memory"), unit = `nts-test-step-memory-${randomUUID()}`;
  let env: NodeJS.ProcessEnv | undefined, slice: string | undefined;
  // One ordered teardown, registered before anything it undoes: the unit,
  // then the slice that owns everything the run started, the run
  // temporary's backstop included (#1586), then the scratch. A test that
  // runs several fixtures joins their teardowns in one hook.
  registerOwnedTeardown(t, ownedSliceTeardown({ env: () => env, slice: () => slice, units: () => [unit], runs: () => [join(own, "home/.cache/gate-run")], scratch: own }));
  env = fixtureEnvironment(t, { NTS_MACHINE_JOB: undefined, NTS_TOOLING_SLICE: undefined, NTS_MEMORY_PRIORITY: undefined });
  // Give the fixture its own slice inside any enclosing kernel limits.
  ({ slice } = startFixtureSlice());
  const root = join(own, "repo"), gate = join(root, "tooling/gate"), target = join(own, "target"), run = join(own, "home/.cache/gate-run");
  mkdirSync(gate, { recursive: true }); mkdirSync(join(target, "gate-costs"), { recursive: true });
  const source = fileURLToPath(new URL("./", import.meta.url));
  for (const name of copyModuleClosure(["tooling/gate/run.mjs"],root)) {
    const destination = join(root, name), original = join(source, "../..", name);
    mkdirSync(dirname(destination), { recursive: true });
    if (name === "tooling/gate/run.mjs") {
      let source = readFileSync(original, "utf8");
      if(lateCleanup){
        const report="registerCommandCloser('gate run report '+RUN_DIR,{",resources="registerCommandCloser('gate run resources '+RUN_DIR,{",end='mkdirSync(RUN_DIR, { recursive: true });';
        assert.ok(source.includes(report)&&source.includes(resources)&&source.includes(end),'cleanup control follows the actual registered owners');
        if(lateCleanup==='broker')source=source.replace(report,"const realBrokerClose=tok.close;tok.close=()=>{realBrokerClose();throw Error('late broker cleanup control');};\n"+report);
        else{
          const diagnostics='try{diagnostics?.close();}';assert.ok(source.includes(diagnostics));
          source=source.replace(diagnostics,"try{diagnostics?.close();throw Error('late diagnostics cleanup control');}");
        }
        if(reportOrder==='before'){
          const first=source.indexOf(report),second=source.indexOf(resources),last=source.indexOf(end,second);
          source=source.slice(0,first)+source.slice(second,last)+source.slice(first,second)+source.slice(last);
        }
      }
      if (acknowledgeCharge !== undefined) {
        const observation = "r.peak = nextPeakSample(r.peak, r.charge, r.elastic ? tok.held.get(name) ?? 0 : r.slots);";
        assert.ok(source.includes(observation), "the barrier follows the real charge observation");
        source = source.replace(observation, observation
          + ` if (!r.chargeAcknowledged && r.charge >= ${acknowledgeCharge}) { r.chargeAcknowledged = true; writeFileSync(${JSON.stringify(join(own, "charge-observed"))}, "observed"); }`);
      }
      writeFileSync(destination, source);
    }
    else if (name === "tooling/gate/step-table.mjs") {
      writeFileSync(destination, `import { STEPS as REAL, stepTableProblem } from ${JSON.stringify(pathToFileURL(original).href)};
const rows = ${JSON.stringify(Object.fromEntries(Object.entries(rows).map(([name, { peak: _, ...row }]) => [name, row])))};
export const STEPS = REAL.map(row => Object.hasOwn(rows, row.name) ? { name: row.name, ...rows[row.name] } : row);
export { stepTableProblem };
`);
    }
  }
  symlinkSync(join(source, "token.sh"), join(gate, "token.sh"));
  writeFileSync(join(gate, "times.tsv"), fixtureBaseline(times));
  writeFileSync(join(gate, "until.mjs"), UNTIL);
  writeFileSync(join(gate, "payload.sh"), payload);
  const listed = spawnTest("sh", [join(source, "all.sh"), "--list"], { encoding: "utf8" });
  assert.equal(listed.status, 0, listed.stderr);
  writeGateFixtureScript(join(gate, "all.sh"), `#!/bin/sh
if [ "$1" = --list ]; then
cat <<'NAMES'
${listed.stdout.trim()}
NAMES
else
  exec sh "$(dirname "$0")/payload.sh" "$2" ${JSON.stringify(own)}
fi
`);
  const memory = gateFixtureMemory(join(own, "memory"),root, { availableKiB, totalKiB,resident:liveResident?{kind:"live"}:{kind:"fixed",defaultBytes:2**20} });
  const history = schedulingHistoryFile(memory);
  mkdirSync(memory.NTS_GATE_COSTS_DIR);
  writeFileSync(history, JSON.stringify({ version: 3, jobs: {}, steps: Object.fromEntries(Object.entries(rows).flatMap(([name, row]) => row.peak === undefined ? []
    : [[name, { memory: { unit: row.elastic ? "token" : "step", peaks: [Math.floor(row.peak * GiB)] } }]])) }) + "\n");
  before?.(own, memory);
  const planned = gateEnvironment({ ...hostEnvironment(env), HOME: join(own, "home") }, { run, owned: {
    NTS_GATE_STEPS: steps, NTS_GATE_SLOTS: "10", ...memory, NTS_TOOLING_SLICE: slice, CARGO_TARGET_DIR: target, ...(priority ? { NTS_MEMORY_PRIORITY: priority } : {}), ...owned,
  } });
  const setenv = Object.entries(planned.env).filter((pair): pair is [string, string] => pair[1] !== undefined).map(([key, value]) => `--setenv=${key}=${value}`);
  const result = spawnTestUnit([`--unit=${unit}`, `--slice=${slice}`, "--collect", "--wait", "--pipe", "--quiet",
    "--property=LimitCORE=0", "--property=CPUAffinity=0-3 6-31", "--property=TimeoutStopSec=5s",
    `--working-directory=${root}`, ...setenv, ...fixedMembersUnitCommand([process.execPath, join(gate, "run.mjs")])], { env });
  assert.ok(existsSync(join(run, "summary.json")), result.stdout + result.stderr);
  const summary = JSON.parse(readFileSync(join(run, "summary.json"), "utf8")) as {
    verdict: string; steps: MemoryStep[];scope_cleanup:{state:string;reason?:string};
    memory: { priority: string; job: string | null; peak_bytes: number; unmeasured: string[]; steps_killed: number };
  };
  const step = (name: string) => summary.steps.find(row => row.name === name)!;
  return { own,run,result, summary, step, output: result.stdout + result.stderr, history,line:memory.NTS_MEMORY_LEDGER, canonical: (summary as { environment?: { canonical?: boolean } }).environment?.canonical === true };
}

test('an observed run uses the ordinary measured peak and leaves ordinary history byte-identical',t=>{
  const fixture:MemoryFixture={steps:'format',rows:{format:{slots:1,peak:1.5,bound:60}},times:'format\t1\t1\t1\n',payload:':',availableKiB:16*2**20};
  const ordinary=memoryRun(t,fixture);
  let source='',snapshot='',before:Buffer|undefined;
  const traced=memoryRun(t,{...fixture,before:(own,memory)=>{
    source=schedulingHistoryFile(memory);before=readFileSync(source);
    snapshot=join(own,'observation-costs',COST_HISTORY_NAME);snapshotCostHistory(source,snapshot);
    assert.deepEqual(readFileSync(snapshot),before);
    memory.NTS_GATE_COSTS_DIR=dirname(snapshot);
  }});
  for(const actual of [ordinary,traced]){assert.equal(actual.result.status,0,actual.output);assert.equal(actual.summary.verdict,'green');}
  const measured=(value:ReturnType<typeof memoryRun>)=>({peak:value.step('format').memory.measured_peak_bytes,bound:value.step('format').memory.bound_bytes});
  assert.deepEqual(measured(traced),measured(ordinary));assert.equal(measured(traced).peak,Math.floor(1.5*GiB));
  assert.deepEqual(readFileSync(source),before,'the traced runner writes only its copied history');
  assert.equal(writeCostHistory(snapshot,{steps:[{name:'format',memory:{unit:'step',peak:8*GiB}}]}),undefined);
  assert.deepEqual(readFileSync(source),before,'even observer-inflated samples cannot change the ordinary history');
});

for(const lateCleanup of ['broker','diagnostics'] as const)test(`a late ${lateCleanup} cleanup failure is in the published summary before the tree lock ends`,t=>{
  const fixture:MemoryFixture={steps:'clippy',rows:{clippy:{slots:1,peak:1,bound:60}},times:'clippy\t1\t1\t1\n',payload:':',availableKiB:24*2**20,lateCleanup};
  const before=memoryRun(t,{...fixture,reportOrder:'before'});
  assert.equal(before.result.status,2,before.output);assert.equal(before.step('clippy').verdict,'PASS',before.output);
  assert.equal(before.summary.verdict,'green','publishing before cleanup hides its failure');
  assert.equal(before.summary.scope_cleanup.state,'complete');
  const after=memoryRun(t,{...fixture,reportOrder:'after'});
  assert.equal(after.result.status,2,after.output);assert.equal(after.step('clippy').verdict,'PASS',after.output);
  assert.equal(after.summary.verdict,'red');
  assert.equal(after.summary.scope_cleanup.state,'error');assert.match(after.summary.scope_cleanup.reason!,new RegExp('late '+lateCleanup+' cleanup control'));
  assert.deepEqual(lineView(after.line),{waiting:[],started:[]},'the error does not bypass leaving the line and the register');
});

test("a step whose start the run's own growth still to come holds waits in the line until it ends", t => {
  // 8.5 GiB available and the 4 GiB start floor: format, measured at 5 GiB,
  // starts with nothing to come beside it; then its 5 GiB still to come
  // leaves 3.5 GiB of room, below the floor, so records waits in the line
  // until format has ended and its growth with it.
  const { own, run, result, summary, output, line } = memoryRun(t, {
    steps: "format records", priority: "landing", availableKiB: 8.5 * 2 ** 20,
    rows: { format: { slots: 1, peak: 5, bound: 60 }, records: { slots: 1, peak: 1, bound: 60 } },
    times: "format\t100\t200\t1\nrecords\t100\t100\t1\n",
    payload: `
case $1 in
  # Keep format running until records waits in the run's line.
  format) exec node "$(dirname "$0")/until.mjs" "$2/memory/line" "$2/records-wait.json" ;;
esac
` });
  assert.equal(result.status, 0, output);
  assert.equal(summary.verdict, "green");
  assert.match(output, /memory: records of gate run .* waits \(landing\): .* still to come for 1 started job, most for gate run .* below the 4\.0 GiB start floor/);
  const held = JSON.parse(readFileSync(join(own, "records-wait.json"), "utf8")) as { waiter: Waiter; started: StartedJob[] };
  assert.equal(held.waiter.what, `records of gate run ${run}`);
  assert.deepEqual(held.started.map(job => [job.id, job.what, job.rank]), [[summary.memory.job, `gate run ${run}`, "landing"]]);
  assert.ok((held.started[0]?.toCome ?? 0) > 4.5 * GiB, "format's forecast holds this records waiter");
  const logs = join(line, LOG_DIR);
  const starts = readdirSync(logs).sort().flatMap(name => readFileSync(join(logs, name), "utf8").trim().split("\n"))
    .map(row => JSON.parse(row) as LogRecord).filter(row => row.kind === "start");
  assert.deepEqual(starts.map(start => [start.what, start.growth_bytes]), [[`format of gate run ${run}`, 0], [held.waiter.what, 0]],
    "format starts on its own and records starts only after format's growth is gone");
  assert.equal(starts[1]?.id, held.waiter.id, "the admitted records start is the waiter observed during format");
  assert.deepEqual(lineView(line), { waiting: [], started: [] }, "the run left the line and the register");
});

test("a step's charged peak is measured for its next run, and a step never measured is named", t => {
  // format holds 300 MiB: a child it started holds them as its main process
  // ends, and the run samples what still runs then. records was never measured here.
  const { result, summary, step, output, history, canonical } = memoryRun(t, {
    liveResident:true, steps: "format records", availableKiB: 16 * 2 ** 20,
    rows: { format: { slots: 1, peak: 0.1, bound: 120 }, records: { slots: 1, after: ["format"], bound: 120 } },
    times: "format\t100\t200\t1\nrecords\t100\t100\t1\n",
    payload: `
own=$2
case $1 in
  format)
    python3 -c 'import signal, sys; held = bytes([1]) * (300 * 2 ** 20); open(sys.argv[1], "w").close(); signal.pause()' "$own/held" &
    exec node "$(dirname "$0")/until.mjs" "$own/held" ;;
  records) echo "job $NTS_MACHINE_JOB" ;;
esac
` });
  assert.equal(result.status, 0, output);
  assert.equal(summary.verdict, "green", "a step past its measured peak is measured again, never failed");
  const format = step("format"), records = step("records");
  assert.ok(format.memory.peak_bytes! >= 300 * MiB, `format's peak, on the history's basis: ${format.memory.peak_bytes}`);
  assert.deepEqual([format.memory.measured_peak_bytes, records.memory.measured_peak_bytes], [Math.floor(0.1 * GiB), null]);
  assert.equal(records.memory.bound_bytes, unmeasuredLimit(32 * GiB - 2 * GiB) - unmeasuredLimit(32 * GiB - 2 * GiB) % 4096, "never measured: the widest step's share bounds it");
  assert.deepEqual(summary.memory.unmeasured, ["records"]);
  assert.ok(readFileSync(records.log, "utf8").split("\n").includes(`job ${summary.memory.job}`), "a step's tools run inside the run's started job");
  if (!canonical) return;
  // The next run in this target is measured by what this one held.
  const kept = readCostHistory(history).steps.get("format")!.memory!;
  assert.equal(kept.peaks.length, 2);
  assert.equal(kept.peaks[1], format.memory.peak_bytes);
  assert.ok(measuredPeak(kept.peaks) >= 300 * MiB);
  assert.equal(readCostHistory(history).steps.get("records")!.memory!.unit, "step", "records is measured now");
});

test("a narrow census step with no history passes a case that fits one worker's own cap", t => {
  // A 6 GiB machine and ten slots: format was never measured here, so its
  // runaway bound is the widest step's share, half of the 4 GiB the run could
  // have. Its one case, run alone as a serial census case, holds 750 MiB,
  // which fits a worker's own 1 GiB cap: the census aggregate is never below
  // that cap, so the case passes here as in a tree whose history knew it.
  const { result, summary, step, output } = memoryRun(t, {
    liveResident:true, steps: "format", availableKiB: 6 * 2 ** 20, totalKiB: 6 * 2 ** 20,
    rows: { format: { slots: 1, bound: 300 } },
    owned: { NTS_CENSUS_MEMORY_CAP_KB: String(2 ** 20) },
    times: "format\t100\t20\t1\n",
    payload: `
case $1 in
  format) exec node "$(dirname "$0")/census-case.ts" ;;
esac
`,
    before: own => {
      writeFileSync(join(own, "repo/tooling/gate/census-case.ts"), `import { compileSync, serialRun } from ${JSON.stringify(new URL("../census/worker-memory.ts", import.meta.url).href)};
const cap = Number(process.env.NTS_CENSUS_MEMORY_CAP_KB);
await serialRun({ memoryCapKb: cap });
const held = compileSync({ memoryCapKb: cap }, "python3", ["-c", "held = bytes([1]) * (750 * 2 ** 20); print(len(held))"], { encoding: "utf8" });
if (held.status !== 0 || held.memoryKilled) throw new Error("the case did not run to its end: " + held.stderr);
`);
    },
  });
  assert.equal(result.status, 0, output);
  assert.equal(summary.verdict, "green", JSON.stringify(step("format")));
  assert.equal(step("format").memory.measured_peak_bytes, null);
});

test("an unmeasured step is bounded at the widest step's share, half of what the machine could give the run; a measured one at twice its peak", t => {
  // 32 GiB, 30 of them the run could ever have: an unmeasured step's runaway
  // bound is 15; format, measured at 3 GiB, is bounded at 6.
  const { result, summary, step, output } = memoryRun(t, {
    steps: "format records", availableKiB: 20 * 2 ** 20,
    rows: { format: { slots: 8, min: 1, peak: 3, bound: 60 }, records: { slots: 1, bound: 60 } },
    times: "format\t100\t20\t1\nrecords\t100\t20\t1\n",
    payload: ":\n",
  });
  assert.equal(result.status, 0, output);
  assert.equal(summary.verdict, "green");
  assert.equal(step("format").memory.bound_bytes, 6 * GiB);
  assert.equal(step("records").memory.bound_bytes, 15 * GiB);
});

// A step's slice bounds only a runaway (run.mjs, "Memory"). Each fake step
// below fills real memory, so each test's sizes are small; the kernel
// enforces every bound.
const fill = (gibibytes: number, chunks: number) => `exec node -e 'const held = []; for (let i = 0; i < ${chunks}; i++) held.push(Buffer.alloc(Math.round(${gibibytes} * 2 ** 30 / ${chunks}), 1)); console.log(held.length)'`;

for (const priority of ["landing", "agent", "full-check"] as const) test(`a run on a private ${priority} line carries its enclosing OOM score into its production step scope`, t => {
  const { result, summary, step, output } = memoryRun(t, {
    steps: "format", priority, availableKiB: 16 * 2 ** 20,
    rows: { format: { slots: 1, peak: 0.25, bound: 120 } },
    times: "format\t100\t20\t1\n",
    payload: 'echo "oom_score_adj $(cat /proc/self/oom_score_adj)"\n',
  });
  assert.equal(result.status, 0, output);
  assert.equal(summary.memory.priority, priority);
  assert.equal(step("format").verdict, "PASS", output);
  assert.equal(Number(/^oom_score_adj (\d+)$/m.exec(readFileSync(step("format").log, "utf8"))?.[1]), OOM_SCORE[oomRank("agent")]);
});

test("a step that fills past its measured peak, under its runaway bound, is never throttled and passes", t => {
  // format was measured at 768 MiB and fills 1 GiB at once: under its runaway
  // bound (twice its peak, at least a block) nothing holds it.
  const { result, step, output } = memoryRun(t, {
    liveResident:true, acknowledgeCharge:GiB, steps: "format", availableKiB: 16 * 2 ** 20,
    rows: { format: { slots: 1, peak: 0.75, bound: 120 } },
    times: "format\t100\t20\t1\n",
    before:own=>{assert.equal(spawnTest("mkfifo",[join(own,"charge-observed")],{encoding:"utf8"}).status,0);},
    payload: `\ncase $1 in\n  format) echo "oom_score_adj $(cat /proc/self/oom_score_adj)"; exec node -e 'const fs=require("node:fs"),held=Buffer.alloc(2**30,1);fs.readFileSync(process.argv[1]);console.log(held.length)' "$2/charge-observed" ;;\nesac\n`,
  });
  assert.equal(result.status, 0, output);
  const format = step("format");
  assert.equal(format.verdict, "PASS", JSON.stringify(format));
  assert.ok(format.memory.peak_bytes! >= GiB && format.memory.bound_bytes > format.memory.peak_bytes!, JSON.stringify(format.memory));
  assert.equal(format.memory.killed, 0);
  assert.equal(Number(/^oom_score_adj (\d+)$/m.exec(readFileSync(format.log, "utf8"))?.[1]), OOM_SCORE[oomRank("agent")]);
});

test("a step past its runaway bound is killed there and held as memory pressure, never a FAIL", t => {
  // format, measured at 256 MiB, is bounded at a block, 1 GiB. It fills
  // 2 GiB at once and the kernel kills it at its bound.
  const { result, summary, step, output } = memoryRun(t, {
    liveResident:true, steps: "format", availableKiB: 6 * 2 ** 20, totalKiB: 6 * 2 ** 20,
    rows: { format: { slots: 1, peak: 0.25, bound: 120 } },
    times: "format\t100\t20\t1\n",
    payload: `\ncase $1 in\n  format) ${fill(2, 1)} ;;\nesac\n`,
  });
  assert.notEqual(result.status, 0, output);
  const format = step("format");
  assert.equal(format.verdict, "INSTRUMENT", JSON.stringify(format));
  assert.equal(format.instrument?.kind, "memory-pressure");
  assert.match(format.reason ?? "", /^memory: the kernel killed \d+ process\(es\) of the step at its runaway bound of 1\.0 GiB/);
  assert.ok(format.memory.killed! > 0, JSON.stringify(format.memory));
  assert.equal(summary.memory.steps_killed, 1);
  assert.notEqual(summary.verdict, "green");
});
test('the CPU instrument migration keeps memory peaks but resets legacy CPU and summary seeds',t=>{
  const root=testScratch(t,'cpu-epoch'),file=join(root,'steps.json'),summary=join(root,'summary.json');
  const memory={unit:'step',peaks:[1000]};
  writeFileSync(file,JSON.stringify({version:3,steps:{format:{cpu:0.17,memory}},jobs:{probe:{unit:'worker',peaks:[500]}}}));
  assert.deepEqual(readCostHistory(file).steps.get('format'),{memory});
  assert.equal(readCostHistory(file).jobs.has('probe'),false,'legacy jobs have no recoverable width or sizing basis');
  writeFileSync(summary,JSON.stringify({schema:1,environment:{canonical:true},steps:[{name:'format',verdict:'PASS',cpu:0.17,cpu_measure:GNU_CPU_MEASURE}]}));
  assert.equal(readPreviousStepCpu(summary).size,0);
  assert.equal(writeCostHistory(file,{steps:[{name:'format',verdict:'PASS',cpu:9,cpu_measure:GNU_CPU_MEASURE}]}),undefined);
  assert.equal(stepCpu(readCostHistory(file)).size,0);
  assert.equal(writeCostHistory(file,{steps:[{name:'format',verdict:'PASS',cpu:4,cpu_measure:STEP_CPU_MEASURE}]}),undefined);
  assert.equal(stepCpu(readCostHistory(file)).get('format'),4);
  assert.deepEqual(readCostHistory(file).steps.get('format')!.memory,memory);
  assert.equal(JSON.parse(readFileSync(file,'utf8')).version,COST_HISTORY_VERSION);
});

test('the runner never classifies an accounting switch as a CPU regression',t=>{
  for(const measure of [GNU_CPU_MEASURE,STEP_CPU_MEASURE]){
    const {result,summary,output}=memoryRun(t,{steps:'format',availableKiB:16*2**20,
      rows:{format:{slots:1,peak:1,bound:60}},times:`format\t100\t1\t1\t${measure}\n`,payload:'exit 0',owned:{NTS_GATE_TIME_STRICT:'1'},
      before:(_own,memory)=>{const packet=JSON.parse(readFileSync(memory.NTS_HOST_OBSERVATIONS,'utf8'));packet.cpu={kind:'fixed',default:{usageUsec:100_000_000,userUsec:90_000_000,systemUsec:10_000_000}};writeFileSync(memory.NTS_HOST_OBSERVATIONS,JSON.stringify(packet));}});
    assert.equal(result.status,measure===STEP_CPU_MEASURE?1:0,output);
    assert.equal(summary.verdict,measure===STEP_CPU_MEASURE?'red':'green');
  }
});

// ---------------------------------------------------------------------------
// The machine's histories: admission's fallback for a key its tree never measured.
// ---------------------------------------------------------------------------

/** A tree's history under `root/name`, holding `observed`, named in `line` when `line` is given. */
function treeHistory(root: string, name: string, observed: Parameters<typeof writeCostHistory>[1], line?: string): string {
  const file = join(root, name, "gate-costs", COST_HISTORY_NAME);
  mkdirSync(join(root, name), { recursive: true });
  assert.equal(writeCostHistory(file, observed), undefined);
  if (line !== undefined) assert.equal(shareHistory(line, file), undefined);
  return file;
}

test("admission takes a key's peak from its own tree first, else the largest any named history measured, else none", t => {
  const root = testScratch(t, "admission-peaks"), line = join(root, "line");
  const own = treeHistory(root, "landing", { steps: [{ name: "format", memory: { unit: "step", peak: GiB } }], jobs: [{ key: "build", peak: GiB }] }, line);
  const small = treeHistory(root, "pool-1", { steps: [{ name: "format", memory: { unit: "step", peak: 3 * GiB } }, { name: "tooling", memory: { unit: "token", peak: 500 * MiB } }],
    jobs: [{ key: "census", peak: 2 * GiB }] }, line);
  const large = treeHistory(root, "full-check", { steps: [{ name: "tooling", memory: { unit: "token", peak: 700 * MiB } }, { name: "tooling", memory: { unit: "token", peak: 600 * MiB } }],
    jobs: [{ key: "census", peak: 3 * GiB }] }, line);
  const view = machinePeaks(own, readCostHistory(own), line);
  assert.deepEqual(view.step("format", { unit: "step" }), { peak: GiB, borrowed: [] }, "the tree's own peak, though another tree measured more");
  assert.deepEqual(view.job("build", MACHINE), { peak: GiB, borrowed: [] });
  assert.deepEqual(view.step("tooling", { unit: "token", width: 1 }), { peak: 700 * MiB, borrowed: [large] }, "never measured here: the machine's largest, named");
  assert.deepEqual(view.job("census", MACHINE), { peak: 3 * GiB, borrowed: [large] });
  assert.equal(view.step("tooling", { unit: "step" }), undefined, "a peak of another unit says nothing");
  assert.equal(view.step("records", { unit: "step" }), undefined, "no history anywhere: none, and the line counts a quarter of its charge");
  assert.equal(view.job("never-ran", MACHINE), undefined);
  assert.equal(stepPeak(readCostHistory(own), "tooling", "token"), undefined, "the tree's own history, which the runaway bound reads, is unchanged");
  assert.deepEqual(sharedHistories(line, own).map(row => row.file).sort(), [large, small].sort(), "the tree's own history is not among the others");
  assert.deepEqual(admissionPeaks(readCostHistory(own), []).step("tooling", { unit: "token", width: 1 }), undefined, "with nothing named, as before");
  // A removed tree goes from the register; a history of another version stays named and unread.
  rmSync(join(root, "pool-1"), { recursive: true });
  writeFileSync(large, JSON.stringify({ version: COST_HISTORY_VERSION + 1 }) + "\n");
  assert.deepEqual(sharedHistories(line, own), []);
  assert.equal(readdirSync(join(line, HISTORIES_DIR)).length, 2, "the removed tree's entry went; the unreadable one is kept");
});

test("Rust test units the tree never measured take the machine's largest, and say where from", t => {
  const root = testScratch(t, "admission-rust-units"), line = join(root, "line");
  const unit = (name: string, peak: number) => ({ name, cpu: 1, peak });
  const own = join(root, "pool", "gate-costs", COST_HISTORY_NAME), other = join(root, "landing", "gate-costs", COST_HISTORY_NAME);
  for (const file of [own, other]) mkdirSync(dirname(dirname(file)), { recursive: true });
  assert.equal(writeCostHistory(own, { rustTests: { units: [unit("workspace", GiB), unit("native", GiB)] } }), undefined);
  assert.equal(writeCostHistory(other, { rustTests: { units: [unit("workspace", 4 * GiB), unit("core/a.rs", 2 * GiB)] } }), undefined);
  assert.equal(shareHistory(line, other), undefined);
  const history = readCostHistory(own), view = machinePeaks(own, history, line);
  assert.equal(rustTestForecast(history, ["core/a.rs"], 1).peak, undefined, "the tree alone never measured core/a.rs");
  assert.equal(rustTestForecast(view.rustTests, ["core/a.rs"], 1).peak, 2 * GiB, "its own common stages, the borrowed replay");
  assert.deepEqual(view.rustTestsBorrowed(["core/a.rs"]), [other]);
  assert.deepEqual(view.rustTestsBorrowed([]), [], "its own units borrow nothing");
});

test("a job key's forecast comes from its line's histories, and a fixture's own line names none of the machine's", t => {
  const root = testScratch(t, "admission-key-forecast");
  const memory = ownMemory(join(root, "memory"));
  assert.notEqual(lineDir(memory), LINE_DIR, "a fixture's line is its own");
  // Another line, standing for the machine's, names a history that measured the key.
  const machine = join(root, "machine-line");
  const other = treeHistory(root, "other", { jobs: [{ key: "census", peak: 3 * GiB }] }, machine);
  assert.deepEqual(keyForecast("census", memory, hostObservations(memory)), { peakBytes: null, borrowed: [] }, "the fixture's line names nothing: as before");
  assert.equal(keyPeak("census", memory, hostObservations(memory)), null);
  assert.equal(shareHistory(lineDir(memory), other), undefined);
  assert.deepEqual(keyForecast("census", memory, hostObservations(memory)), { peakBytes: 3 * GiB, borrowed: [other] });
  const entry = startedEntry("id", { key: "census", what: "a census" }, "agent", { tree: process.pid }, keyForecast("census", memory, hostObservations(memory)));
  assert.deepEqual([entry.peakBytes, entry.borrowed], [3 * GiB, { census: [other] }]);
  // Its own measurement wins from then on, and names its history in its line.
  assert.equal(recordJobPeak("census", GiB, memory, hostObservations(memory)), undefined);
  assert.deepEqual(keyForecast("census", memory, hostObservations(memory)), { peakBytes: GiB, borrowed: [] });
  assert.equal(startedEntry("id", { key: "census", what: "a census" }, "agent", { tree: process.pid }, keyForecast("census", memory, hostObservations(memory))).borrowed, undefined);
  assert.deepEqual(sharedHistories(lineDir(memory)).map(row => row.file).sort(), [other, schedulingHistoryFile(memory)].sort());
});

test("naming a history again changes nothing, and concurrent namings of one history and of two leave whole entries", async t => {
  const root = testScratch(t, "shared-histories-race");
  const files = [treeHistory(root, "a", { jobs: [{ key: "race", peak: GiB }] }), treeHistory(root, "b", { jobs: [{ key: "race", peak: 2 * GiB }] })];
  const once = join(root, "once");
  assert.equal(shareHistory(once, files[0]!), undefined);
  const [entry] = readdirSync(join(once, HISTORIES_DIR)), before = statSync(join(once, HISTORIES_DIR, entry!));
  assert.equal(shareHistory(once, files[0]!), undefined);
  assert.equal(statSync(join(once, HISTORIES_DIR, entry!)).ino, before.ino, "named again: the entry is the same file");
  // Four writers name one history twice over and two histories into the same
  // fresh lines at once, while a reader lists the entries.
  const LINES = 100, lines = Array.from({ length: LINES }, (_, at) => join(root, "lines", String(at)));
  const script = join(root, "share.mjs");
  writeFileSync(script, `import { shareHistory } from ${JSON.stringify(new URL("./step-scheduling.ts", import.meta.url).href)};
const [file, ...lines] = process.argv.slice(2);
for (const line of lines) { const warning = shareHistory(line, file); if (warning) { console.error(warning); process.exit(1); } }
`);
  const writers = [files[0]!, files[0]!, files[1]!, files[1]!].map(file => spawn(process.execPath, [script, file, ...lines], { stdio: ["ignore", "ignore", "pipe"] }));
  const exits = writers.map(child => new Promise<[number | null, string]>(resolve => {
    let stderr = "";
    child.stderr!.on("data", chunk => { stderr += chunk; });
    child.on("close", code => resolve([code, stderr]));
  }));
  let reads = 0, running = true;
  void Promise.all(exits).then(() => { running = false; });
  while (running) {
    for (const line of lines) {
      for (const row of sharedHistories(line)) assert.ok(files.includes(row.file), `a reader sees whole entries: ${row.file}`);
      reads++;
    }
    await new Promise(resolve => setImmediate(resolve));
  }
  for (const [code, stderr] of await Promise.all(exits)) assert.equal(code, 0, stderr);
  assert.ok(reads > 0);
  for (const line of lines) {
    assert.deepEqual(readdirSync(join(line, HISTORIES_DIR)).length, 2, "one entry per history, nothing left half-written");
    assert.deepEqual(sharedHistories(line).map(row => row.file).sort(), [...files].sort());
  }
});

/** Runs `body` with `name` of a builtin module (`target`) replaced by `replacement` for every module's imports too, restored after. */
function withBuiltin<T extends object, K extends keyof T & string>(target: T, name: K, replacement: (original: T[K]) => T[K], body: () => void | Promise<void>): Promise<void> {
  const replaced = mock.method(target, name, replacement(target[name]) as never);
  syncBuiltinESMExports();
  return Promise.resolve().then(body).finally(() => { replaced.mock.restore(); syncBuiltinESMExports(); });
}
const withFs = <K extends "existsSync" | "readFileSync" | "openSync">(name: K, replacement: (original: typeof fs[K]) => typeof fs[K], body: () => void | Promise<void>) =>
  withBuiltin(fs, name, replacement, body);

test("a job started inside another uses its history to forecast under the live parent", async t => {
  const root = testScratch(t, "nested-admission-reads");
  const memory = ownMemory(join(root, "memory"));
  treeHistory(root, "other", { jobs: [{ key: "census", peak: 3 * GiB }] }, lineDir(memory));
  assert.equal(recordJobPeak("census", GiB, memory, hostObservations(memory)), undefined);
  const env: NodeJS.ProcessEnv = { ...memory };
  const outer = await admitJob({ key: "outer-job", what: "outer job" }, { env });
  try {
    const nested = await admitJob({ key: "census", what: "a nested census" }, { env });
    try {
      assert.deepEqual([nested.id, nested.inherited], [outer.id, true]);
      assert.deepEqual(lineView(lineDir(env)).started.map(job => job.id), [outer.id]);
      assert.deepEqual(lineView(lineDir(env)).waiting, []);
      assert.equal(keyForecast("census", env, hostObservations(env)).peakBytes, GiB);
    } finally { nested.release(); await nested.closed; }
    await assert.rejects(admitJob({ key: "Not A Key", what: "a nested census" }, { env }), TypeError, "a bad key still fails nested");
  } finally { outer.release(); await outer.closed; }
});

test("a reader that sees a tree's history directory gone keeps the entry the tree names again before its removal", async t => {
  const root = testScratch(t, "shared-histories-first-write");
  const line = join(root, "line");
  // The tree named its history, then went (its pool tree was removed); its path comes back.
  const file = treeHistory(root, "pool-7", { jobs: [{ key: "census", peak: GiB }] }, line);
  rmSync(join(root, "pool-7"), { recursive: true });
  const [entry] = readdirSync(join(line, HISTORIES_DIR));
  let wrote = false, writing = false;
  await withFs("existsSync", original => (path: fs.PathLike) => {
    if (!wrote && !writing && path === dirname(file)) {
      // The reader has looked and seen no directory. Now, before it removes
      // anything, the tree's first write lands and names its history.
      const seen = original(path);
      writing = true;
      try {
        mkdirSync(join(root, "pool-7"), { recursive: true });
        assert.equal(writeCostHistory(file, { jobs: [{ key: "census", peak: 2 * GiB }] }), undefined);
        assert.equal(shareHistory(line, file), undefined);
      } finally { writing = false; wrote = true; }
      return seen;
    }
    return original(path);
  }, () => { assert.deepEqual(sharedHistories(line), [], "the reader saw the directory gone"); });
  assert.ok(wrote, "the first write ran between the reader's look and its removal");
  assert.ok(existsSync(join(line, HISTORIES_DIR, entry!)), "the entry the tree named is kept");
  assert.deepEqual(sharedHistories(line).map(row => row.file), [file], "and the next reader borrows from it");
});

test("naming and removal recheck the entry under the lock: a later version's entry is neither rewritten nor removed", async t => {
  const root = testScratch(t, "shared-histories-versions");
  const line = join(root, "line");
  const file = treeHistory(root, "pool-5", { jobs: [{ key: "census", peak: GiB }] }, line);
  const [name] = readdirSync(join(line, HISTORIES_DIR));
  const entry = join(line, HISTORIES_DIR, name!), later = JSON.stringify({ version: 2, path: file }) + "\n";
  // Naming: a later revision has named this history at its own version.
  writeFileSync(entry, later);
  assert.equal(shareHistory(line, file), undefined);
  assert.equal(readFileSync(entry, "utf8"), later, "naming keeps a later version's entry");
  assert.deepEqual(sharedHistories(line), [], "this revision cannot read it");
  assert.equal(readFileSync(entry, "utf8"), later, "and its reader keeps it");
  // Control: a malformed entry is named again by its history's writer.
  writeFileSync(entry, "{");
  assert.equal(shareHistory(line, file), undefined);
  assert.deepEqual(sharedHistories(line).map(row => row.file), [file], "a malformed entry is replaced");
  // Removal: the reader reads this version's entry and sees the directory gone.
  // Before it takes the lock, a later revision's tree comes back at the path,
  // names its history at version 2, and goes again.
  rmSync(join(root, "pool-5"), { recursive: true });
  let raced = false;
  await withFs("existsSync", original => (path: fs.PathLike) => {
    const seen = original(path);
    if (!raced && path === dirname(file)) {
      raced = true;
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(entry, later);
      rmSync(join(root, "pool-5"), { recursive: true });
    }
    return seen;
  }, () => { assert.deepEqual(sharedHistories(line), []); });
  assert.ok(raced, "the later revision named the history between the reader's read and its removal");
  assert.equal(existsSync(entry) && readFileSync(entry, "utf8"), later, "removal keeps the entry a later version wrote since the read");
  // Control: this version's entry, its directory still gone, is removed.
  writeFileSync(entry, JSON.stringify({ version: 1, path: file }) + "\n");
  assert.deepEqual(sharedHistories(line), []);
  assert.ok(!existsSync(entry), "this version's entry for a gone directory is removed");
});

test("a history is named while it exists, and removal tries its own line's lock once", async t => {
  const root = testScratch(t, "shared-histories-lock");
  const memory = ownMemory(join(root, "memory")), line = lineDir(memory);
  const unwritten = join(root, "fresh", "gate-costs", COST_HISTORY_NAME);
  assert.equal(shareHistory(line, unwritten), undefined, "no directory yet: nothing to name, and no warning");
  assert.deepEqual(readdirSync(join(line, HISTORIES_DIR)), [], "a history without its directory is not in the register");
  // A cold full-check target: its launcher makes the history's directory before the run writes anything.
  mkdirSync(dirname(unwritten), { recursive: true });
  assert.equal(shareHistory(line, unwritten), undefined, "an empty directory: nothing to name, and no warning");
  assert.deepEqual(readdirSync(join(line, HISTORIES_DIR)), [], "a directory holding no history is not in the register");
  // Control: the run's first write names it.
  assert.equal(writeCostHistory(unwritten, { jobs: [{ key: "census", peak: GiB }] }), undefined);
  assert.equal(shareHistory(line, unwritten), undefined);
  assert.deepEqual(sharedHistories(line).map(row => row.file), [unwritten], "the written history is named");
  rmSync(join(root, "fresh"), { recursive: true });
  assert.deepEqual(sharedHistories(line), [], "and dropped once its tree has gone");
  // Two lines, each with a removed tree's entry. Line A's register lock is held.
  const other = join(root, "other-line");
  const gone = treeHistory(root, "gone", { jobs: [{ key: "census", peak: GiB }] }, line);
  assert.equal(shareHistory(other, gone), undefined);
  rmSync(join(root, "gone"), { recursive: true });
  const locks: string[] = [];
  await withFs("openSync", original => ((path: fs.PathLike, ...rest: unknown[]) => {
    if (typeof path === "string" && path.endsWith(".lock")) locks.push(path);
    return (original as (...args: unknown[]) => number)(path, ...rest);
  }) as typeof fs.openSync, async () => {
    const held = lockFileSync(registerLock(line), "the test's hold", fileLockDeadline(), false);
    assert.ok(held, "the test holds line A's register lock");
    try {
      const tries: string[][] = [];
      await withBuiltin(childProcess, "spawnSync", original => ((command: string, args: readonly string[], ...rest: unknown[]) => {
        tries.push([...args]);
        return (original as (...values: unknown[]) => unknown)(command, args, ...rest);
      }) as typeof childProcess.spawnSync, () => { assert.deepEqual(sharedHistories(line), []); });
      assert.equal(tries.length, 1, "the reader tries the lock once");
      assert.ok(tries[0]!.includes("-n") && !tries[0]!.includes("-w"), `and never waits for it: ${tries[0]!.join(" ")}`);
      assert.equal(readdirSync(join(line, HISTORIES_DIR)).length, 1, "lock held elsewhere: the entry is kept for a later reader");
      assert.deepEqual(sharedHistories(other), []);
      assert.deepEqual(readdirSync(join(other, HISTORIES_DIR)), [], "another line's lock is its own: its removed tree's entry went");
    } finally { held.release(); }
    assert.deepEqual(sharedHistories(line), []);
    assert.deepEqual(readdirSync(join(line, HISTORIES_DIR)), [], "the lock released: the removed tree's entry goes");
  });
  assert.ok(locks.length > 0);
  for (const lock of locks) assert.ok(lock === registerLock(line) || lock === registerLock(other), `only the fixture's lines are locked: ${lock}`);
  assert.ok(!locks.includes(registerLock(LINE_DIR)), "the machine's register lock is never taken");
});

test("a directory holding only a predecessor history is named at once, and its peaks are borrowed through it", t => {
  const root = testScratch(t, "shared-histories-predecessor");
  const line = join(root, "line");
  const own = treeHistory(root, "landing", { jobs: [{ key: "build", peak: GiB }] });
  // A full-check run's --history directory with an older runner's steps-v8.json and no current file.
  const dir = join(root, "slot-15", "gate-costs"), file = join(dir, COST_HISTORY_NAME);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "steps-v8.json"), JSON.stringify({ version: 8, cpu_measure: STEP_CPU_MEASURE, steps: {},
    jobs: { "bench-host-columns": { basis: "job", observations: [{ peak: 790_728_704, width: 1 }] } } }));
  assert.equal(existsSync(file), false);
  assert.equal(shareHistory(line, file), undefined, "the early naming, before the run writes its current file");
  assert.deepEqual(machinePeaks(own, readCostHistory(own), line).job("bench-host-columns", MACHINE), { peak: 790_728_704, borrowed: [file] });
  // Controls: the same naming with the directory absent, or present and empty, names nothing.
  const absent = join(root, "slot-16", "gate-costs", COST_HISTORY_NAME);
  assert.equal(shareHistory(line, absent), undefined);
  const cold = join(root, "slot-17", "gate-costs", COST_HISTORY_NAME);
  mkdirSync(dirname(cold), { recursive: true });
  assert.equal(shareHistory(line, cold), undefined);
  assert.deepEqual(sharedHistories(line).map(row => row.file), [file]);
  assert.equal(readdirSync(join(line, HISTORIES_DIR)).length, 1);
});

test("the legacy register is borrowed from read-only: a gone history and one the locked register names are skipped, nothing there is written", t => {
  const root = testScratch(t, "shared-histories-legacy");
  const line = join(root, "line"), legacy = join(line, LEGACY_HISTORIES_DIR);
  mkdirSync(legacy, { recursive: true });
  // An entry as revisions before the lock wrote it.
  const v1 = (file: string) => {
    const entry = join(legacy, `${createHash("sha256").update(file).digest("hex").slice(0, 32)}.json`);
    writeFileSync(entry, JSON.stringify({ version: 1, path: file }) + "\n");
    return entry;
  };
  const own = treeHistory(root, "landing", { jobs: [{ key: "build", peak: GiB }] });
  const live = treeHistory(root, "full-check", { steps: [{ name: "tooling", memory: { unit: "token", peak: 872_880_573 } }] });
  const twice = treeHistory(root, "pool-2", { jobs: [{ key: "census", peak: 3 * GiB }] });
  const gone = treeHistory(root, "pool-3", { jobs: [{ key: "census", peak: 4 * GiB }] });
  for (const file of [own, live, twice, gone]) v1(file);
  rmSync(join(root, "pool-3"), { recursive: true });
  assert.equal(shareHistory(line, twice), undefined, "a tree on this revision names its history in the locked register only");
  const snapshot = () => readdirSync(legacy).sort().map(name => [name, readFileSync(join(legacy, name), "utf8"), statSync(join(legacy, name)).mtimeMs]);
  const before = snapshot();
  const shared = sharedHistories(line, own);
  assert.deepEqual(shared.map(row => row.file), [twice, live], "the locked register first, then the legacy one; each history once, the tree's own and a gone one left out");
  assert.deepEqual(machinePeaks(own, readCostHistory(own), line).step("tooling", { unit: "token", width: 1 }), { peak: 872_880_573, borrowed: [live] }, "a legacy history still lends its peak");
  assert.deepEqual(snapshot(), before, "the legacy register is untouched: the gone tree's entry is left for older revisions to clean");
  assert.deepEqual(readdirSync(join(line, HISTORIES_DIR)).length, 1);
});

/** True when a flock request on `lock` waits in the kernel (/proc/locks marks a blocked request with "->"). */
function flockWaits(lock: string): boolean {
  const inode = String(statSync(lock).ino);
  return readFileSync("/proc/locks", "utf8").split("\n").some(row => {
    const fields = row.trim().split(/\s+/);
    return fields[1] === "->" && fields[2] === "FLOCK" && fields[6]?.split(":")[2] === inode;
  });
}
/** True when process `pid` has ended (a zombie not yet reaped counts) or is gone. */
function ended(pid: number): boolean {
  return !readProcessStat(pid, undefined, unreadableIsAbsent)?.live;
}

test("a writer that names a history while a reader removes its entry under the lock waits for the lock, and its entry stands", async t => {
  const root = testScratch(t, "shared-histories-writer-lock");
  const line = join(root, "line");
  // A reclaimed pool slot: its entry stands, its directory has gone.
  const file = treeHistory(root, "pool-9", { jobs: [{ key: "census", peak: GiB }] }, line);
  rmSync(join(root, "pool-9"), { recursive: true });
  const [entry] = readdirSync(join(line, HISTORIES_DIR));
  const script = join(root, "share.mjs");
  writeFileSync(script, `import { shareHistory } from ${JSON.stringify(new URL("./step-scheduling.ts", import.meta.url).href)};
const warning = shareHistory(process.argv[2], process.argv[3]);
if (warning) { console.error(warning); process.exit(1); }
`);
  let looks = 0, waited = false, stderr = "", exit: Promise<number | null> | undefined;
  await withFs("existsSync", original => (path: fs.PathLike) => {
    if (path !== dirname(file) || ++looks !== 2) return original(path);
    // The reader's second look, under the register's lock: the directory is
    // gone. The slot is then recreated, and its writer names the history in a
    // process of its own while the reader still holds the lock.
    const seen = original(path);
    mkdirSync(join(root, "pool-9"), { recursive: true });
    assert.equal(writeCostHistory(file, { jobs: [{ key: "census", peak: 2 * GiB }] }), undefined);
    const writer = spawn(process.execPath, [script, line, file], { stdio: ["ignore", "ignore", "pipe"] });
    writer.stderr!.on("data", chunk => { stderr += chunk; });
    exit = new Promise(resolve => writer.on("close", resolve));
    const pid = writer.pid!;
    // The reader holds the lock until the writer waits on it, or has ended without waiting.
    while (!(waited = flockWaits(registerLock(line))) && !ended(pid));
    return seen;
  }, () => { assert.deepEqual(sharedHistories(line), [], "the reader saw the directory gone twice, and removed the entry"); });
  assert.equal(looks, 2, "the reader looked again under the lock");
  assert.equal(await exit, 0, stderr);
  assert.ok(existsSync(join(line, HISTORIES_DIR, entry!)), "the writer named the history after the reader's removal");
  assert.deepEqual(sharedHistories(line).map(row => row.file), [file]);
  assert.ok(waited, "the writer waited for the reader's lock");
});

test("a step its tree never measured starts with another tree's peak in the run's growth, named, and its runaway bound stays its own", t => {
  // records never measured format: another tree in the line measured it at 5
  // GiB. With 8.5 GiB available, format starts beside nothing; its borrowed 5
  // GiB still to come then holds records below the floor until it ends. Its
  // runaway bound is still the unmeasured share: a borrowed peak sizes no MemoryMax.
  let other = "";
  const { own, run, result, summary, step, output, line, history, canonical } = memoryRun(t, {
    steps: "format records", priority: "landing", availableKiB: 8.5 * 2 ** 20,
    rows: { format: { slots: 1, bound: 60 }, records: { slots: 1, peak: 1, bound: 60 } },
    times: "format\t100\t200\t1\nrecords\t100\t100\t1\n",
    payload: `
case $1 in
  format) exec node "$(dirname "$0")/until.mjs" "$2/memory/line" "$2/records-wait.json" ;;
esac
`,
    before: (fixture, memory) => { other = treeHistory(fixture, "other", { steps: [{ name: "format", memory: { unit: "step", peak: 5 * GiB } }] }, memory.NTS_MEMORY_LEDGER); },
  });
  assert.equal(result.status, 0, output);
  assert.equal(summary.verdict, "green");
  const held = JSON.parse(readFileSync(join(own, "records-wait.json"), "utf8")) as { waiter: Waiter; started: StartedJob[] };
  assert.equal(held.waiter.what, `records of gate run ${run}`);
  assert.ok((held.started[0]?.toCome ?? 0) > 4.5 * GiB, "format's borrowed forecast holds records");
  assert.deepEqual(held.started[0]?.borrowed, { format: [other] }, "the run's entry names the history format's peak came from");
  const starts = readdirSync(join(line, LOG_DIR)).sort().flatMap(name => readFileSync(join(line, LOG_DIR, name), "utf8").trim().split("\n"))
    .map(row => JSON.parse(row) as LogRecord).filter(row => row.kind === "start");
  assert.deepEqual(starts.map(start => [start.what, start.forecast]), [
    [`format of gate run ${run}`, { peak_bytes: 5 * GiB, borrowed: [other] }],
    [held.waiter.what, { peak_bytes: GiB, borrowed: [] }],
  ], "each start's record says its forecast and where it came from");
  assert.deepEqual([step("format").memory.measured_peak_bytes, step("format").memory.bound_bytes], [null, 15 * GiB], "the tree's own history sizes its runaway bound");
  if (canonical) assert.ok(sharedHistories(line).some(row => row.file === history), "the run named its history in its line once written");
});
