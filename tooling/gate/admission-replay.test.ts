// The admission replay (admission-replay.ts) over synthetic runs: the logged
// growth is the baseline both arms keep, every logged size is the interval its
// print allows with the room below the floor as its message says, the counted
// figure is the control, and a wait the current forecast starts only at some
// of those intervals' values or of the steps' unrecorded charges is
// unclassifiable.
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { describeReplay, growthBounds, readRun, replayWaits, type ReplayRun, type ReplayState } from "./admission-replay.ts";
import { testScratch } from "./test-scratch.ts";

const GiB = 2 ** 30, MiB = 2 ** 20, PRINT = 0.05 * GiB;
const step = (name: string, start: number, wall: number, fields: Partial<ReplayRun["steps"][number]> = {}) =>
  ({ name, start, wall, slots: 8, peak: GiB, forecast: GiB, forecastFromLine: true, elastic: true, peakTokens: 8, ...fields });
/** A state logged to a tenth of a GiB, its gate run the only started job. */
const state = (step: string, availableBytes: number, growthBytes: number, fields: Partial<ReplayState> = {}): ReplayState =>
  ({ step, after: 0, roomBytes: availableBytes - growthBytes, roomRoundingBytes: PRINT, availableBytes, keptBytes: 0, growthBytes,
    figuresRoundingBytes: 2 * PRINT, gateGrowthBytes: growthBytes, roundingBytes: PRINT, ...fields });
// A first run whose test262-jvm held 1 GiB at its full eight tokens: the current forecast for it is then 1 GiB.
const first: ReplayRun = { run: "core-a", started: 0, rank: "full-check", slots: 24, frontends: 24, peakBytes: 2 * GiB,
  steps: [step("test262-jvm", 1000, 100, { peak: GiB, forecast: 3 * GiB, peakTokens: 8 })], starts: [], states: [] };
const mib = (bytes: number) => Math.round(bytes / MiB);
// test262-jvm counted 3 GiB (a per-token peak of a three-token run, times eight) and held at most 0.9 GiB; jvm waits 60 s with 2.5 GiB still to come.
const second = (available: number): ReplayRun => ({ run: "core-b", started: 10_000_000, rank: "full-check", slots: 24, frontends: 24, peakBytes: 3 * GiB,
  steps: [step("test262-jvm", 10_000_000, 600, { peak: 0.9 * GiB, forecast: 3 * GiB }), step("jvm", 10_100_000, 100, { peak: 0.3 * GiB, elastic: false })],
  starts: [{ step: "test262-jvm", at: 10_000_000, waited: 0 }, { step: "jvm", at: 10_100_000, waited: 60 }],
  states: [state("jvm", available, 2.5 * GiB)] });

test("a wait the counted figure held starts on the forecast the runs before it give, at every split of charges and every value its prints allow", () => {
  const report = replayWaits([second(6 * GiB), first]);
  assert.equal(report.waits, 1);
  assert.deepEqual(report.control, { waits: 0, states: 0 }, "the counted figure leaves the room the line saw: it starts nothing");
  assert.deepEqual(report.forecast, { waits: 1, savedS: 60, unclassifiable: 0 }, "it held 0.4 to 0.6 GiB, so at most 0.7 GiB still to come by the 1 GiB forecast: over 5.2 GiB of room");
  assert.equal(report.bounded, 0, "the recorded peaks at once leave over 2 GiB");
  assert.deepEqual(report.states, { replayed: 1, unattributed: 0, unexplained: 0, searchExceeded: 0 });
  assert.match(describeReplay(report), /\| stepForecast \| 1 \| 60 \| 0 \| 0 \(0 where the counted figure was not\) \|/);
});

test("a started wait's overlap is bounded by its steps' recorded peaks summed, never by the joint peak its original schedule kept", () => {
  // jvm, started a minute earlier, would have held its 3.5 GiB beside test262-jvm's 0.9 GiB: 4.4 GiB at once, though the original run peaked at 3 GiB.
  const run = second(6 * GiB), steps = run.steps.map(row => row.name === "jvm" ? { ...row, peak: 3.5 * GiB } : row);
  const report = replayWaits([{ ...run, steps }, first]);
  assert.deepEqual([report.forecast.waits, report.bounded], [1, 1], "3.45 GiB of room and 2.45 GiB counted, less 4.0 GiB still to take: under 2 GiB");
});

test("a start the printed figures give but their rounding does not is unclassifiable", () => {
  // Printed 4.6 GiB available, 2.5 GiB still to come, 2.1 GiB of room: at the printed figures the forecast leaves 4.1 GiB;
  // at 2.05 GiB of room, 2.45 GiB counted then, and 0.6 GiB counted now within a publish step, 3.8 GiB.
  assert.deepEqual(replayWaits([second(4.6 * GiB), first]).forecast, { waits: 0, savedS: 0, unclassifiable: 1 });
  // core-4ae5dfd9518b-20261215T010321Z's examples wait printed 16.3 GiB available, 12.5 GiB still to come, 3.8 GiB of room: the room is anywhere from 3.75 GiB.
  const examples = { ...second(16.3 * GiB), states: [state("jvm", 16.3 * GiB, 12.5 * GiB)] };
  const steps = [step("test262-jvm", 10_000_000, 600, { peak: 13 * GiB, forecast: 15 * GiB }), step("jvm", 10_100_000, 100, { peak: 0.3 * GiB, elastic: false })];
  const kept = (current: number) => replayWaits([{ ...examples, steps }, { ...first, steps: [step("test262-jvm", 1000, 100, { peak: current, forecast: 15 * GiB, peakTokens: 8 })] }]).forecast;
  assert.deepEqual(kept(14.75 * GiB), { waits: 0, savedS: 0, unclassifiable: 1 }, "0.25 GiB less: enough at the printed 3.8 GiB, not at 3.75 GiB");
  assert.deepEqual(kept(14.4 * GiB), { waits: 1, savedS: 60, unclassifiable: 0 }, "0.6 GiB less is enough at every value");
});

test("the logged growth is kept: a share its running steps' forecasts cannot reach is unclassifiable, never a start", () => {
  // core-dd062aca8f83-20261217T080758Z's first types wait: 17.8 GiB available, 11.5 GiB kept, 5.8 GiB still to come, 440.3 MiB of room;
  // its running steps' forecasts total 1.975 GiB, so no split of their charges gives 5.8 GiB.
  const run: ReplayRun = { run: "core-dd062aca8f83", started: 20_000_000, rank: "full-check", slots: 24, frontends: 24, peakBytes: 10 * GiB,
    steps: [step("rust-inputs", 20_000_000, 600, { elastic: false, forecast: GiB, peak: 1.2 * GiB }), step("dex", 20_000_000, 600, { elastic: false, forecast: 0.975 * GiB, peak: 0.9 * GiB }),
      step("types", 20_200_000, 100, { elastic: false })],
    starts: [{ step: "types", at: 20_200_000, waited: 29 }],
    states: [state("types", 17.8 * GiB, 5.8 * GiB, { keptBytes: 11.5 * GiB, roomBytes: 440.3 * MiB, roomRoundingBytes: 0.05 * MiB, figuresRoundingBytes: 3 * PRINT })] };
  const report = replayWaits([run]);
  assert.deepEqual(report.states, { replayed: 0, unattributed: 0, unexplained: 1, searchExceeded: 0 });
  assert.deepEqual([report.control.waits, report.forecast.waits, report.forecast.unclassifiable], [0, 0, 0], "neither arm starts what the log refused");
  // The same state with an unmeasured step whose refuted growth explains the share: both arms keep the logged figure, and both refuse.
  const explained: ReplayRun = { ...run, steps: [...run.steps, step("tests", 20_000_000, 600, { elastic: false, forecast: null, peak: 16 * GiB })] };
  const again = replayWaits([explained]);
  assert.deepEqual([again.states.replayed, again.control.waits, again.forecast.waits, again.forecast.unclassifiable], [1, 0, 0, 0]);
  // A message whose room prints as the floor said the room was below it: it is replayed, and the control does not start it.
  const edge = replayWaits([{ ...explained, states: [state("types", 9.8 * GiB, 5.8 * GiB, { roomBytes: 4 * GiB })] }]);
  assert.deepEqual([edge.states.replayed, edge.control.states], [1, 0]);
  // Figures that cannot give a room below the floor contradict the message: the control's only starts.
  const contradiction = replayWaits([{ ...explained, states: [state("types", 10.5 * GiB, 5.8 * GiB, { roomBytes: 3.9 * GiB })] }]);
  assert.deepEqual([contradiction.states.replayed, contradiction.control], [0, { waits: 1, states: 1 }]);
});

test("a step that may have held past its new forecast makes the wait unclassifiable unless every split starts it", () => {
  // test262-jvm counted 3 GiB, now forecast 1 GiB, and held up to 2 GiB; a fixed step counted 2 GiB beside it. Their share is 2.5 GiB.
  const bounds = growthBounds([{ counted: 3 * GiB, current: GiB, most: 2 * GiB }, { counted: 2 * GiB, current: 2 * GiB, most: 2 * GiB }], 2.5 * GiB, 0);
  assert.deepEqual(bounds && [mib(bounds.min), mib(bounds.max)], [512, 2048],
    "at 0.5 GiB held below its new forecast it adds 0.5 GiB; at 2 GiB, refuted by it, a quarter of that with the fixed step's 1.5 GiB");
  assert.equal(growthBounds([{ counted: 3 * GiB, current: GiB, most: 2 * GiB }], 0.5 * GiB, 0), null, "no charge up to 2 GiB leaves 0.5 GiB of a 3 GiB forecast");
  const run = (available: number): ReplayRun => ({ run: "core-c", started: 10_000_000, rank: "full-check", slots: 24, frontends: 24, peakBytes: 4 * GiB,
    steps: [step("test262-jvm", 10_000_000, 600, { peak: 2 * GiB, forecast: 3 * GiB }), step("c-compiles", 10_000_000, 600, { elastic: false, forecast: 2 * GiB, peak: 2 * GiB }),
      step("jvm", 10_100_000, 100, { elastic: false })],
    starts: [{ step: "jvm", at: 10_100_000, waited: 30 }], states: [state("jvm", available, 2.5 * GiB)] });
  assert.deepEqual(replayWaits([run(5.5 * GiB), first]).forecast, { waits: 0, savedS: 0, unclassifiable: 1 }, "5 GiB of room at the best split, 3.5 GiB at the worst");
  assert.deepEqual(replayWaits([run(6.5 * GiB), first]).forecast, { waits: 1, savedS: 30, unclassifiable: 0 }, "the worst split still leaves the floor");
});

test("a run's log is read as the line printed it: a room that prints as the floor is a refusal below it, and a pressure wait is no room state", t => {
  const dir = testScratch(t, "replay-read"), run = "core-15ad38f66639-20261218T093630Z", gate = `/runs/${run}`;
  mkdirSync(join(dir, "ledger", "live"), { recursive: true });
  writeFileSync(join(dir, "summary.json"), JSON.stringify({ started: "2026-12-18T09:36:30Z", memory: { priority: "culprit-search", peak_bytes: 20 * GiB },
    steps: [{ name: "test262-llvm", started_at: "2026-12-18T10:00:00Z", wall: 100, slots: 8, elastic: true, peak_tokens: 8,
      memory: { peak_bytes: GiB, measured_peak_bytes: 2 * GiB } }] }));
  writeFileSync(join(dir, "ledger", "live", "2026-12-18.jsonl"), JSON.stringify({ kind: "start", what: `test262-llvm of gate run ${gate}`, at: "2026-12-18T10:00:00Z",
    waited_s: 12, forecast: { peak_bytes: 1.5 * GiB } }) + "\n");
  writeFileSync(join(dir, "full-check.log"), [
    `  memory: test262-llvm of gate run ${gate} waits (culprit-search): 4.0 GiB of room (19.5 GiB available, 15.5 GiB still to come for 1 started job, most for gate run ${gate} (15.5 GiB)) is below the 4.0 GiB start floor`,
    `  memory: test262-llvm of gate run ${gate} still waits after 5 s (culprit-search): 3.6 GiB of room (17.0 GiB available, 1.2 GiB kept for the landing, 12.2 GiB still to come for 2 started jobs, most for gate run ${gate} (10.0 GiB)) is below the 4.0 GiB start floor`,
    `  memory: test262-llvm of gate run ${gate} still waits after 9 s (culprit-search): memory pressure (full avg10 7%) is at or above 5%`].join("\n") + "\n");
  const read = readRun(dir, run)!;
  assert.deepEqual(read.steps.map(row => [row.forecast, row.forecastFromLine]), [[1.5 * GiB, true]], "admission's own forecast, not the runaway bound's");
  assert.deepEqual(read.states.map(row => [row.after, mib(row.roomBytes), mib(row.roomRoundingBytes), mib(row.availableBytes), mib(row.keptBytes), mib(row.growthBytes),
    mib(row.figuresRoundingBytes), row.gateGrowthBytes === null ? null : mib(row.gateGrowthBytes), mib(row.roundingBytes)]),
  [[0, 4096, 51, 19968, 0, 15872, 102, 15872, 51], [5, 3686, 51, 17408, 1229, 12493, 154, 10240, 51]]);
});

// core-1267d9908184-20261220T143046Z (#1728): native-counts waited 543 s from
// 14:41:36Z behind its run's running steps, the two states its log printed
// (full-check.log lines 607 and 625) verbatim, and as a runner that names its
// largest step prints them.
const RUN_1267 = "core-1267d9908184-20261220T143046Z", GATE_1267 = `/home/akisarou/.cache/nts-full-check/runs/${RUN_1267}`;
const WAITS_1267 = [
  `  memory: native-counts of gate run ${GATE_1267} waits (culprit-search): -11.5 GiB of room (18.2 GiB available, 29.7 GiB still to come for 1 started job, most for gate run ${GATE_1267} (29.7 GiB)) is below the 4.0 GiB start floor`,
  `  memory: native-counts of gate run ${GATE_1267} still waits after 300 s (culprit-search): 659.9 MiB of room (9.3 GiB available, 8.6 GiB still to come for 1 started job, most for gate run ${GATE_1267} (8.6 GiB)) is below the 4.0 GiB start floor`];
const NAMED_1267 = [WAITS_1267[0]!.replace("(29.7 GiB))", "(29.7 GiB; its largest step: tooling, 15.8 GiB))"),
  WAITS_1267[1]!.replace("(8.6 GiB))", "(8.6 GiB; its largest step: tooling, 5.0 GiB))")];

function run1267(t: TestContext, log: readonly string[], name: string) {
  const dir = testScratch(t, name);
  mkdirSync(join(dir, "ledger", "live"), { recursive: true });
  const at = (clock: string) => `2026-12-20T${clock}Z`;
  writeFileSync(join(dir, "summary.json"), JSON.stringify({ started: at("14:30:46"), memory: { priority: "culprit-search", peak_bytes: 24.6 * GiB },
    steps: [["program-oracles", "14:33:14", 1044, 3.9], ["tests", "14:34:02", 585, 10.3], ["tooling", "14:41:35", 603, null], ["native-counts", "14:50:38", 61, null]]
      .map(([name, started, wall, peak]) => ({ name, started_at: at(started as string), wall, slots: 8, elastic: false,
        memory: { peak_bytes: peak === null ? null : (peak as number) * GiB, measured_peak_bytes: null } })) }));
  // The run's own line's start records: what admission counted for each step, and how long its start waited.
  writeFileSync(join(dir, "ledger", "live", "2026-12-20.jsonl"), [["program-oracles", "14:33:14", 0, 4.1], ["tests", "14:34:02", 0, 11.1], ["tooling", "14:41:35", 453, 15.8],
    ["native-counts", "14:50:38", 543, 6.5]].map(([step, clock, waited, forecast]) => JSON.stringify({ kind: "start", what: `${step} of gate run ${GATE_1267}`,
    at: at(clock as string), waited_s: waited, forecast: { peak_bytes: Math.round((forecast as number) * GiB) } })).join("\n") + "\n");
  writeFileSync(join(dir, "full-check.log"), log.join("\n") + "\n");
  return readRun(dir, RUN_1267)!;
}

test("the 14:41:36 core-1267d wait replays as the line decided it: its running steps' growth holds native-counts, printed with or without its largest step", t => {
  const printed = run1267(t, WAITS_1267, "replay-1267-printed"), named = run1267(t, NAMED_1267, "replay-1267-named");
  assert.deepEqual(named.states, printed.states, "a wait naming its largest step reads as the figures it printed before");
  assert.deepEqual(printed.states.map(row => [row.after, mib(row.roomBytes), mib(row.availableBytes), mib(row.growthBytes), row.gateGrowthBytes === null ? null : mib(row.gateGrowthBytes)]),
    [[0, -11776, 18637, 30413, 30413], [300, 660, 9523, 8806, 8806]], "the whole of what was still to come is the run's own steps'");
  const report = replayWaits([printed]);
  assert.deepEqual([report.waits, report.waitedS], [2, 453 + 543]);
  assert.deepEqual(report.control, { waits: 0, states: 0 }, "the counted figures leave the room the line saw: nothing starts");
  assert.deepEqual(report.states, { replayed: 2, unattributed: 0, unexplained: 0, searchExceeded: 0 }, "both states are the running steps' forecasts at charges up to their peaks");
  assert.deepEqual(report.forecast, { waits: 0, savedS: 0, unclassifiable: 0 }, "native-counts waits at every split: its siblings' growth is still to come");
});
