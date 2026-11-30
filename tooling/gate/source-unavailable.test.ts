import assert from "node:assert/strict";
import test from "node:test";
import {backendExamples} from "../differential/backend-examples.ts";
import {decodeCheck, Outcome} from "../differential/check-report.ts";
import type {DecodedCheck} from "../differential/check-report-types.ts";

const agrees = decodeCheck("legacy", 0, "checked 29 cases across 1 function(s)\nagreed on every case");
const unavailable = {...agrees, outcome: Outcome.UNAVAILABLE, checked: 0, expected: 29, unavailable: 29};
const partial = {...agrees, outcome: Outcome.PARTIAL, checked: 28, expected: 29, declined: 1};
const run = (rows: [string, DecodedCheck][], floor = 1) => {
  const stdout: string[] = [], stderr: string[] = [];
  const result = backendExamples(rows, {backend: "llvm", floor, ceiling: 23, label: "control"},
    line => stdout.push(line), line => stderr.push(line));
  return {...result, stdout: stdout.join("\n"), stderr: stderr.join("\n")};
};

test("backend policy separates named unavailable populations from defects and partial coverage", () => {
  const accepted = run([["control", agrees], ["calls", unavailable]]);
  assert.equal(accepted.status, 0);
  assert.match(accepted.stdout, /1 of 1 examples agree/);
  assert.match(accepted.stdout, /1 Node populations measured without compiled bindings/);
  assert.equal(accepted.failures, undefined);
  for (const outcome of [Outcome.DISAGREES, Outcome.ABORTED, Outcome.BACKEND_DECLINED]) {
    const changed = run([["control", agrees], ["calls", {...unavailable, outcome}]]);
    assert.equal(changed.status, 1);
    assert.match(changed.stderr, /not allowed by name: calls/);
    assert.match(changed.stderr, /requires exact agreement/);
  }
  const unknown = run([["control", agrees], ["unexpected", unavailable]]);
  assert.equal(unknown.status, 1);
  assert.match(unknown.stderr, /unrecorded unavailable source bindings: unexpected/);
  const held = run([["control", agrees], ["calls", {...unavailable, outcome: Outcome.NOT_MEASURED}]]);
  assert.equal(held.status, 1);
  assert.match(held.stdout, /could not be measured/);
  const partials = (count: number): [string, DecodedCheck][] => Array.from({length: count}, (_, at) => [`p${at}`, partial]);
  assert.equal(run(partials(23)).status, 0);
  const exceeded = run(partials(24));
  assert.equal(exceeded.status, 1);
  assert.match(exceeded.stderr, /24 example\(s\).*ceiling is 23/);
  assert.match(exceeded.stderr, /ceiling catches lost coverage/);
  assert.equal(exceeded.failures, undefined);
});

test("a recorded timeout has an identity when the aggregate guards pass", () => {
  const timeout = {stage: "compile", reason: "run-local timing"} as const;
  const timedOut = {...agrees, outcome: Outcome.TIMEOUT, timeout};
  const rows: [string, DecodedCheck][] = [["control", agrees], ["timed", timedOut]];
  const result = run(rows);
  assert.equal(result.status, 1);
  assert.deepEqual(result.failures, [["timeout", "tests/programs/timed", "llvm", "compile"]]);
  const shortfall = run(rows, 2);
  assert.equal(shortfall.status, 1);
  assert.match(shortfall.stderr, /fell from 2 to 1/);
  assert.equal(shortfall.failures, undefined);
  assert.equal(run([...partialsForBreach(), ["timed", timedOut]]).failures, undefined);
  assert.equal(run([["control", agrees], ["typed-array-aliasing", timedOut]]).failures, undefined);
});

test("a newly compared wrong answer cannot account for a separate floor breach", () => {
  const bare = decodeCheck("legacy", 0, "nothing to check");
  const wrong = decodeCheck("json-v1", 1, JSON.stringify({
    version: 1, status: "disagrees",
    counts: {functions: 1, expected: 1, compared: 1, unavailable: 0, runtime_declined: 0,
      timeouts: 0, approximated: 0, disagreements: 1, aborts: 0},
    oracle: {expected: 1, received: 1, complete: true}, refusals: [], aborts: [], error: null,
    disagreements: [{compiled: "f 0 3", node: "f 0 2"}],
  }));
  const prior: [string, DecodedCheck][] = [["a", agrees], ["b", agrees], ["c", agrees]];
  const first = run([...prior, ["x", wrong]], 3);
  const combined = run([["a", bare], ["b", agrees], ["c", agrees], ["x", wrong]], 3);
  const mismatch = ["disagrees", "tests/programs/x", "llvm", JSON.stringify(["f 0 3", "f 0 2"])];
  assert.equal(run([...prior, ["x", bare]], 3).status, 0);
  assert.equal(first.status, 1);
  assert.deepEqual(first.failures, [mismatch]);
  assert.equal(combined.status, 1);
  assert.equal(combined.completedFailures, 1);
  assert.match(combined.stderr, /fell from 3 to 2/);
  assert.equal(combined.failures, undefined);
  const reverted = run([["a", bare], ["b", agrees], ["c", agrees], ["x", bare]], 3);
  assert.equal(reverted.status, 1);
  assert.match(reverted.stderr, /fell from 3 to 2/);
  assert.equal(reverted.failures, undefined);
});

function partialsForBreach(): [string, DecodedCheck][] {
  return Array.from({length: 24}, (_, at) => [`p${at}`, partial]);
}
