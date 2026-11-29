// The axis boundary accepts every stop kind a module's run can raise, and
// keeps its disposition: an unanswered user manager stays a retried
// instrument (gate/user-manager.ts), never a lost module or a generic hold.
import assert from "node:assert/strict";
import { test } from "node:test";
import { axisFailure, axisRow, nodeFiles } from "./compiled-axis-rows.mjs";
import { instrumentPolicy, ToolingInstrumentError } from "../gate/step-result.ts";

test("an axis stop by the user manager is read as itself, and an unknown kind is refused", () => {
  const stop = { version: 1, module: "fs", kind: "unmeasured", cause: { kind: "user-manager", reason: "systemd user bus unreachable: busctl --user call (2 attempts)" } };
  const row = axisRow(stop);
  assert.deepEqual(row, { unmeasured: stop.cause.reason, kind: "user-manager", completedFailures: 0 });
  const failure = axisFailure(row);
  assert.ok(failure instanceof ToolingInstrumentError);assert.equal(failure.kind, "user-manager");
  assert.deepEqual(instrumentPolicy(failure.kind), { verdict: "INSTRUMENT", disposition: "retry" });
  // The control: the same row with a kind nothing raises.
  assert.throws(() => axisRow({ ...stop, cause: { ...stop.cause, kind: "unclassified" } }), /invalid axis stop/);
});

test("a Node file the user manager stopped is not measured by that cause", () => {
  const report = (kind: string) => ({ version: 1, module: "fs", expected: 2, rows: [{ name: "a.js", kind: "pass" }, { name: "b.js", kind: "not-measured" }],
    tally: { pass: 1, fail: 0, skip: 0, "n/a": 0, "not-measured": 1 }, supervision: [{ name: "b.js", kind, reason: "systemd user bus unreachable" }] });
  const files = nodeFiles(report("user-manager"));
  assert.equal(files.rows.find((row: { name: string; reason?: string }) => row.name === "b.js")?.reason, "user-manager");
  assert.throws(() => nodeFiles(report("unclassified")), /invalid Node supervision observation/);
});
