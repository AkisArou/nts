// The admission replay (admission-replay.ts) over two synthetic runs: the
// second's wait, held by the per-token figure the line counted, starts on the
// full-width forecast the first run's history gives.
import assert from "node:assert/strict";
import { test } from "node:test";
import { describeReplay, replayWaits, type ReplayRun } from "./admission-replay.ts";

const GiB = 2 ** 30;
const step = (name: string, start: number, wall: number, fields: Partial<ReplayRun["steps"][number]> = {}) =>
  ({ name, start, wall, slots: 8, peak: GiB, forecast: GiB, elastic: true, peakTokens: 8, ...fields });

test("a wait the counted figure held starts on the forecast the runs before it give, and the report names both", () => {
  const first: ReplayRun = { run: "core-a", started: 0, rank: "full-check", slots: 24, frontends: 24, peakBytes: 2 * GiB,
    steps: [step("test262-jvm", 1000, 100, { peak: GiB, forecast: 3 * GiB, peakTokens: 8 })], starts: [], states: [] };
  // test262-jvm counted 3 GiB (a per-token peak of a three-token run, times eight); it holds 0.5 GiB as jvm waits 60 s.
  const second: ReplayRun = { run: "core-b", started: 10_000_000, rank: "full-check", slots: 24, frontends: 24, peakBytes: 3 * GiB,
    steps: [step("test262-jvm", 10_000_000, 600, { peak: 0.9 * GiB, forecast: 3 * GiB }), step("jvm", 10_100_000, 100, { peak: 0.3 * GiB })],
    starts: [{ step: "test262-jvm", at: 10_000_000, waited: 0 }, { step: "jvm", at: 10_100_000, waited: 60 }],
    states: [{ step: "jvm", after: 0, availableBytes: 6 * GiB, keptBytes: 0, growthBytes: 2.5 * GiB }] };
  const report = replayWaits([second, first]);
  assert.equal(report.waits, 1);
  assert.deepEqual(report.admitted, { counted: 0, forecast: 1 }, "3.5 GiB of room by the counted figure; 5.5 GiB by the forecast");
  assert.deepEqual(report.savedS, { counted: 0, forecast: 60 });
  assert.deepEqual(report.bounded, { counted: 0, forecast: 0 }, "the recorded peaks at once leave 4.7 GiB");
  assert.equal(report.below.forecast, 0);
  assert.match(describeReplay(report), /\| stepForecast \| 1 \| 60 \| 0 \(0 where the counted figure was not\) \| 0 \|/);
});
