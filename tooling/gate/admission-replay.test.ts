// The admission replay (admission-replay.ts) over synthetic runs: the logged
// growth is the baseline both arms keep, the logged state through the line's
// decision is the control, and a wait the current forecast starts only at
// some splits of the steps' unrecorded charges is unclassifiable.
import assert from "node:assert/strict";
import { test } from "node:test";
import { describeReplay, growthBounds, replayWaits, type ReplayRun, type ReplayState } from "./admission-replay.ts";

const GiB = 2 ** 30, MiB = 2 ** 20;
const step = (name: string, start: number, wall: number, fields: Partial<ReplayRun["steps"][number]> = {}) =>
  ({ name, start, wall, slots: 8, peak: GiB, forecast: GiB, forecastFromLine: true, elastic: true, peakTokens: 8, ...fields });
const state = (step: string, availableBytes: number, growthBytes: number, fields: Partial<ReplayState> = {}): ReplayState =>
  ({ step, after: 0, roomBytes: availableBytes - growthBytes, availableBytes, keptBytes: 0, growthBytes, gateGrowthBytes: growthBytes, roundingBytes: 0, figuresRoundingBytes: 0, ...fields });
// A first run whose test262-jvm held 1 GiB at its full eight tokens: the current forecast for it is then 1 GiB.
const first: ReplayRun = { run: "core-a", started: 0, rank: "full-check", slots: 24, frontends: 24, peakBytes: 2 * GiB,
  steps: [step("test262-jvm", 1000, 100, { peak: GiB, forecast: 3 * GiB, peakTokens: 8 })], starts: [], states: [] };
const mib = (bytes: number) => Math.round(bytes / MiB);

test("a wait the counted figure held starts on the forecast the runs before it give, at every split of charges its logged growth allows", () => {
  // test262-jvm counted 3 GiB (a per-token peak of a three-token run, times eight) and held at most 0.9 GiB; jvm waits 60 s with 2.5 GiB still to come.
  const second: ReplayRun = { run: "core-b", started: 10_000_000, rank: "full-check", slots: 24, frontends: 24, peakBytes: 3 * GiB,
    steps: [step("test262-jvm", 10_000_000, 600, { peak: 0.9 * GiB, forecast: 3 * GiB }), step("jvm", 10_100_000, 100, { peak: 0.3 * GiB, elastic: false })],
    starts: [{ step: "test262-jvm", at: 10_000_000, waited: 0 }, { step: "jvm", at: 10_100_000, waited: 60 }],
    states: [state("jvm", 6 * GiB, 2.5 * GiB)] };
  const report = replayWaits([second, first]);
  assert.equal(report.waits, 1);
  assert.deepEqual(report.control, { waits: 0, states: 0, rounding: 0 }, "the logged 3.5 GiB of room: the control refuses, as the line did");
  assert.deepEqual(report.forecast, { waits: 1, savedS: 60, unclassifiable: 0 }, "it held 0.5 GiB, so 0.5 GiB still to come by the 1 GiB forecast: 5.4 GiB of room");
  assert.equal(report.bounded, 0, "the recorded peaks at once leave over 2 GiB");
  assert.deepEqual(report.states, { replayed: 1, notRoom: 0, unattributed: 0, unexplained: 0, searchExceeded: 0 });
  assert.match(describeReplay(report), /\| stepForecast \| 1 \| 60 \| 0 \| 0 \(0 where the counted figure was not\) \|/);
});

test("the logged growth is kept: a share its running steps' forecasts cannot reach is unclassifiable, never a start", () => {
  // core-dd062aca8f83-20261217T080758Z's first types wait: 17.8 GiB available, 11.5 GiB kept, 5.8 GiB still to come, 440.3 MiB of room;
  // its running steps' forecasts total 1.975 GiB, so no split of their charges gives 5.8 GiB.
  const run: ReplayRun = { run: "core-dd062aca8f83", started: 20_000_000, rank: "full-check", slots: 24, frontends: 24, peakBytes: 10 * GiB,
    steps: [step("rust-inputs", 20_000_000, 600, { elastic: false, forecast: GiB, peak: 1.2 * GiB }), step("dex", 20_000_000, 600, { elastic: false, forecast: 0.975 * GiB, peak: 0.9 * GiB }),
      step("types", 20_200_000, 100, { elastic: false })],
    starts: [{ step: "types", at: 20_200_000, waited: 29 }],
    states: [state("types", 17.8 * GiB, 5.8 * GiB, { keptBytes: 11.5 * GiB, roomBytes: 440.3 * MiB, roundingBytes: 0.05 * GiB })] };
  const report = replayWaits([run]);
  assert.deepEqual(report.states, { replayed: 0, notRoom: 0, unattributed: 0, unexplained: 1, searchExceeded: 0 });
  assert.deepEqual([report.control.waits, report.forecast.waits, report.forecast.unclassifiable], [0, 0, 0], "neither arm starts what the log refused");
  // The same state with an unmeasured step whose refuted growth explains the share: both arms keep the logged figure, and both refuse.
  const explained: ReplayRun = { ...run, steps: [...run.steps, step("tests", 20_000_000, 600, { elastic: false, forecast: null, peak: 16 * GiB })] };
  const again = replayWaits([explained]);
  assert.deepEqual([again.states.replayed, again.control.waits, again.forecast.waits, again.forecast.unclassifiable], [1, 0, 0, 0]);
  // Logged at 3.9 GiB of room, its rounded figures give 4.0: the control starts it, within their rounding.
  const edge = replayWaits([{ ...explained, states: [state("types", 9.8 * GiB, 5.8 * GiB, { roomBytes: 3.9 * GiB, roundingBytes: 0.05 * GiB, figuresRoundingBytes: 0.15 * GiB })] }]);
  assert.deepEqual(edge.control, { waits: 1, states: 1, rounding: 1 });
  // A state that waited with room above the floor waited for pressure or a higher rank: not replayed.
  const pressure = replayWaits([{ ...explained, states: [state("types", 20 * GiB, 5.8 * GiB, { keptBytes: 9 * GiB, roomBytes: 5.2 * GiB })] }]);
  assert.deepEqual([pressure.states.notRoom, pressure.forecast.waits], [1, 0]);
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
  const between = replayWaits([run(5.5 * GiB), first]);
  assert.deepEqual(between.forecast, { waits: 0, savedS: 0, unclassifiable: 1 }, "5 GiB of room at the best split, 3.5 GiB at the worst");
  assert.deepEqual(replayWaits([run(6.2 * GiB), first]).forecast, { waits: 1, savedS: 30, unclassifiable: 0 }, "the worst split still leaves the floor");
});
